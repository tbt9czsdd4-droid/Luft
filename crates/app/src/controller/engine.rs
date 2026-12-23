//! Engine lifecycle, output draining, and throttled repaints.

use std::time::{Duration, Instant};

use anyhow::Result;
use luft::{
    Action, AnalysisCache, AnimationPolicy, DrainReport, ENGINE_REPAINT_INTERVAL, EngineProbeKey,
    EngineProfile, EngineSession, MAX_EVENTS_PER_DRAIN, MAX_MCTS_LINES, PreferenceUpdate,
    UciOptionValue, inferred_engine_kind, nibbler_default_for_option,
};
use luft_core::EngineKind;
use luft_engine::{BatchEvent, BatchOutcome, SearchLimit, SearchRequest, WakePriority};
use slint::{Timer, TimerMode};

use super::engine_options::uci_option_i64;
use crate::ui::MainWindow;
use crate::{
    BannerAction, BatchBackend, EngineDrain, EngineProbeState, LineCount, LineSetting, UiController,
};

impl UiController {
    pub(super) fn spawn_engine_session(&self, profile: &EngineProfile) -> Result<EngineSession> {
        let io_logging = self.state.engine_io_logging();
        match &self.engine_factory {
            Some(factory) => {
                let session = factory(profile)?;
                session.set_io_logging(io_logging);
                Ok(session)
            }
            None => EngineSession::spawn_with(profile, io_logging, self.engine_waker.clone()),
        }
    }

    /// The number of lines of the running engine. `None` when idle, during the handshake before
    /// options arrive, or for an alpha-beta engine without `MultiPV`.
    pub(super) fn active_line_count(&self) -> Option<LineCount> {
        let session = self.engine.as_ref()?;
        let profile = self.config.config().engine_by_id(session.profile_id())?;
        let identity = self.discovered_identity_for_profile(profile)?;
        if identity.kind == EngineKind::Mcts {
            return Some(LineCount {
                setting: LineSetting::MctsLines,
                current: i64::from(self.state.analysis_config().mcts_lines),
                min: 1,
                max: i64::from(MAX_MCTS_LINES),
            });
        }
        identity.option("MultiPV")?;
        let (def, lo, hi) = self.spin_bounds_for(profile, "MultiPV");
        let nib = nibbler_default_for_option(&identity, profile, "MultiPV")
            .and_then(|s| s.parse::<i64>().ok());
        let current = uci_option_i64(&profile.uci_options, "MultiPV")
            .or(nib)
            .or(def)
            .unwrap_or(1)
            .clamp(lo, hi);
        Some(LineCount {
            setting: LineSetting::MultiPv(profile.id.clone()),
            current,
            min: lo,
            max: hi,
        })
    }

    /// `MultiPV` of the running alpha-beta engine.
    pub(super) fn active_multipv(&self) -> Option<usize> {
        let lines = self.active_line_count()?;
        match lines.setting {
            LineSetting::MultiPv(_) => usize::try_from(lines.current).ok(),
            LineSetting::MctsLines => None,
        }
    }

    /// Changes the number of lines of the running engine by `delta` (`+1` / `-1`) and saves it.
    pub(super) fn step_line_count(&mut self, delta: i64, window: &MainWindow) {
        let Some(lines) = self.active_line_count() else {
            return;
        };
        let next = lines
            .current
            .saturating_add(delta)
            .clamp(lines.min, lines.max);
        if next == lines.current {
            return;
        }
        match lines.setting {
            LineSetting::MultiPv(profile_id) => {
                let value = Some(UciOptionValue::Int(next));
                self.set_engine_option(profile_id, "MultiPV", value, window);
            }
            LineSetting::MctsLines => {
                let next = u32::try_from(next).unwrap_or(1);
                let update = PreferenceUpdate::MctsLines(next);
                self.dispatch(window, Action::UpdatePreference(update));
            }
        }
    }

    /// Makes the engine search follow `AppState` (analysis on/off, displayed node).
    pub(crate) fn sync_engine(&mut self, window: &MainWindow) {
        if self.active_batch.is_some() {
            if self.state.show_threat() {
                self.state.apply(Action::ClearThreat);
                self.analysis.clear_threat();
                self.sync_menu(window);
                self.set_banner(
                    window,
                    "Whole-game analysis is running — cancel it first to show threats.",
                    false,
                );
            }
            if self.state.analysis_enabled() {
                self.state.apply(Action::SetAnalysis(false));
                self.sync_menu(window);
                self.set_banner(
                    window,
                    "Whole-game analysis is running — cancel it first to start interactive analysis.",
                    false,
                );
            }
            self.sync_analysis_view(window);
            self.sync_engine_arrows(window);
            self.sync_eval_bar(window);
            self.sync_eval_graph(window);
            return;
        }
        // "Show Threat" runs the engine on its own, even while continuous analysis is off. A retry
        // session pauses both and only runs its own short searches.
        let retrying = self.state.retry().is_some();
        if !retrying {
            self.stop_retry_engine();
        }
        let wants_search = if retrying {
            self.awaits_retry_search()
        } else {
            self.state.analysis_enabled() || self.state.show_threat()
        };
        if wants_search && self.engine.is_none() {
            self.start_engine(window);
            if self.engine.is_none() && retrying {
                self.go_on_without_retry_engine(window);
                return;
            }
        }
        let request = if !wants_search {
            None
        } else if retrying {
            self.retry_search_request()
        } else {
            self.search_request()
        };
        if let Some((session, analysis)) = self.engine_and_analysis() {
            let report = session.set_desired(request, analysis);
            self.handle_engine_report(&report, window);
        }
        self.sync_analysis_view(window);
        self.sync_engine_arrows(window);
        self.sync_eval_bar(window);
        self.sync_eval_graph(window);
    }

    /// The running engine and the cache for its results.
    pub(super) fn engine_and_analysis(
        &mut self,
    ) -> Option<(&mut EngineSession, &mut AnalysisCache)> {
        let session = self.engine.as_mut()?;
        let analysis = self.retry_analysis.as_mut().unwrap_or(&mut self.analysis);
        Some((session, analysis))
    }

    fn start_engine(&mut self, window: &MainWindow) {
        let Some(profile) = self.config.config().active_engine_profile() else {
            self.report_missing_engine(window);
            return;
        };
        let started = self.spawn_engine_session(profile).map_err(|err| {
            let msg = format!("{err:#}");
            let action = if msg.contains("has no path")
                || msg.contains("executable not found")
                || msg.contains("permission denied")
                || msg.contains("path points to a folder")
            {
                BannerAction::OpenEnginesPreferences
            } else {
                BannerAction::OpenEngineIoLog
            };
            (msg, action)
        });
        match started {
            Ok(session) => {
                if self.state.retry().is_some() {
                    self.retry_analysis = Some(AnalysisCache::new());
                } else {
                    self.analysis.clear();
                }
                self.engine = Some(session);
                self.sync_engine_log_window(false);
            }
            Err((msg, action)) => {
                eprintln!("luft: {msg}");
                self.set_banner_with_action(window, &msg, true, action);
                self.state.apply(Action::SetAnalysis(false));
                self.sync_menu(window);
            }
        }
    }

    /// Search for the displayed node with the session profile's effective node limit: the
    /// transient null-move threat search while "Show Threat" is on, otherwise the normal search
    /// with the active `searchmoves` Focus/Exclude filter (`None` if game over, all legal moves
    /// are excluded, or the threat cannot be searched).
    fn search_request(&self) -> Option<SearchRequest> {
        let session = self.engine.as_ref()?;
        let config = self.config.config();
        let node_limit = config
            .engine_by_id(session.profile_id())
            .and_then(|profile| config.effective_node_limit_for(profile));
        let tree = self.state.tree();
        let node = self.state.current_node_id();
        let limit = SearchLimit::from_node_limit(node_limit);
        let result = if self.state.show_threat() {
            SearchRequest::for_threat(tree, node, limit)
        } else {
            match self
                .state
                .search_focus()
                .allowed_moves(self.state.current_position())
            {
                None => SearchRequest::for_node(tree, node, limit),
                Some(allowed) => {
                    SearchRequest::for_node_with_searchmoves(tree, node, limit, allowed)
                }
            }
        };
        result.unwrap_or_else(|err| {
            eprintln!("luft: cannot analyse this node: {err}");
            None
        })
    }

    /// Shows engine errors; a failed engine is shut down and analysis switched off.
    pub(super) fn handle_engine_report(&mut self, report: &DrainReport, window: &MainWindow) {
        if !report.io_logs.is_empty() {
            let source = self
                .engine
                .as_ref()
                .map_or("Engine", EngineSession::display_name)
                .to_owned();
            if self
                .engine_io_log
                .extend(&source, report.io_logs.iter().cloned())
            {
                self.sync_engine_log_window(true);
            }
        }
        if let Some(error) = report.errors.last() {
            eprintln!("luft: {error}");
            let action = if error.contains("executable not found")
                || error.contains("permission denied")
                || error.contains("has no path")
                || error.contains("path points to a folder")
            {
                BannerAction::OpenEnginesPreferences
            } else {
                BannerAction::OpenEngineIoLog
            };
            self.set_banner_with_action(window, error, true, action);
        }
        if self.engine.as_ref().is_some_and(|s| s.failure().is_some()) {
            if let Some(session) = self.engine.take() {
                session.shutdown_in_background();
            }
            if self.retry_analysis.take().is_none() {
                self.last_analysis_engine_name = None;
            }
            self.state.apply(Action::SetAnalysis(false));
            self.sync_menu(window);
            self.sync_engine_log_window(false);
            self.go_on_without_retry_engine(window);
        }
        if self.engine.is_none() || self.active_batch.is_some() {
            self.engine_throttle.forget_first_result();
        } else if report.search_started {
            self.engine_throttle.expect_first_result();
            if let Some(waker) = &self.engine_waker {
                waker.unmute();
            }
        }
    }

    /// Handles a wakeup from an engine worker: reacts to its output at once (so the next search
    /// starts without delay) and repaints now or when the throttle allows.
    pub(crate) fn on_engine_output(&mut self, window: &MainWindow, now: Instant) {
        if let Some(waker) = &self.engine_waker {
            waker.begin_drain();
        }
        let drained = self.drain_engine(window);
        if drained.events_handled == 0 && self.engine_refresh.is_empty() {
            return;
        }
        let mut wait = ENGINE_REPAINT_INTERVAL;
        if !self.engine_refresh.is_empty() {
            let delay = self.engine_throttle.delay(now, drained.result_received);
            if delay.is_zero() || self.engine_refresh.urgent {
                self.paint_engine_output(window);
                self.engine_throttle.painted(now);
            } else if self.engine_throttle.is_awaiting_first_result()
                && !drained.search_started
                && self
                    .engine_repaint_timer
                    .as_ref()
                    .is_some_and(Timer::running)
            {
                // Output without a move must not keep pushing the fallback repaint back.
                return;
            } else {
                wait = delay;
            }
        }
        self.hold_back_engine_output(wait);
    }

    /// Paints what was held back; without any new output the engine is quiet and the timer rests.
    pub(crate) fn on_engine_repaint_due(&mut self, window: &MainWindow, now: Instant) {
        if let Some(waker) = &self.engine_waker {
            waker.begin_drain();
            waker.unmute();
        }
        let drained = self.drain_engine(window);
        if !self.engine_refresh.is_empty() {
            // Consumes a first result that is painted here.
            let _ = self.engine_throttle.delay(now, drained.result_received);
            self.paint_engine_output(window);
            self.engine_throttle.painted(now);
        }
        if drained.events_handled > 0 {
            self.hold_back_engine_output(ENGINE_REPAINT_INTERVAL);
        }
    }

    /// Schedules the next repaint in `delay` and mutes routine wakeups until then, unless the
    /// first result of a new search is still due.
    fn hold_back_engine_output(&mut self, delay: Duration) {
        if self.start_engine_repaint_timer(delay)
            && !self.engine_throttle.is_awaiting_first_result()
            && let Some(waker) = &self.engine_waker
        {
            waker.mute();
        }
    }

    /// Drains and paints engine output at once.
    #[cfg(test)]
    pub(crate) fn poll_engine(&mut self, window: &MainWindow) {
        self.drain_engine(window);
        self.paint_engine_output(window);
    }

    /// Handles all waiting engine and batch output, collecting stale UI parts in
    /// `engine_refresh`.
    fn drain_engine(&mut self, window: &MainWindow) -> EngineDrain {
        let mut drained = EngineDrain::default();
        let mut more_pending = false;
        let mut batch_events = Vec::new();

        if let Some((session, analysis)) = self.engine_and_analysis() {
            let had_identity = session.identity().is_some();
            let mut report = session.drain(analysis);
            batch_events.append(&mut report.batch_events);
            drained.events_handled += report.events_handled;
            drained.search_started = report.search_started;
            drained.result_received = report.result_received;
            more_pending |= report.more_pending;
            let newly_ready = if !had_identity {
                session
                    .identity()
                    .cloned()
                    .map(|id| (session.profile_id().to_owned(), id))
            } else {
                None
            };
            self.handle_engine_report(&report, window);
            if report.search_completed && self.awaits_retry_search() {
                self.finish_retry_search(window);
            }
            if let Some((profile_id, identity)) = newly_ready {
                if let Some(profile) = self.config.config().engine_by_id(&profile_id) {
                    let key = EngineProbeKey::from_profile(profile);
                    self.probe_cache
                        .insert(key, EngineProbeState::Ready(identity.clone()));
                }
                if let Some(batch) = &mut self.active_batch
                    && matches!(batch.backend, BatchBackend::WarmSession)
                    && let Some(name) = identity.name.as_deref().filter(|s| !s.is_empty())
                {
                    batch.engine_name = name.to_owned();
                    self.last_analysis_engine_name = Some(name.to_owned());
                    self.sync_batch_progress(window);
                }
                if let Some(pref) = self.preferences.as_ref().and_then(slint::Weak::upgrade) {
                    self.sync_engine_preferences(&pref, false);
                }
                if self.state.game_analysis_open() {
                    self.sync_game_analysis_dialog(window, false);
                }
            }
            // A failed engine was just dropped: show that at once.
            let engine_lost = self.engine.is_none();
            let refresh = &mut self.engine_refresh;
            refresh.urgent |= engine_lost;
            refresh.engine_preferences |= report.status_changed || engine_lost;
            refresh.status |= report.status_changed;
            refresh.engine_log |= report.status_changed;
            refresh.analysis |= report.analysis_changed || engine_lost;
        }

        if let Some(batch) = &mut self.active_batch
            && let BatchBackend::Dedicated { events, .. } = &mut batch.backend
        {
            let mut batch_pending = true;
            for _ in 0..MAX_EVENTS_PER_DRAIN {
                match events.try_recv() {
                    Ok(ev) => {
                        batch_events.push(ev);
                        drained.events_handled += 1;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        batch_pending = false;
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        batch_pending = false;
                        let already_finished = batch_events
                            .iter()
                            .any(|e| matches!(e, BatchEvent::Finished(_)));
                        if !already_finished {
                            batch_events.push(BatchEvent::Finished(BatchOutcome::Failed {
                                error: "Batch analysis worker stopped unexpectedly".to_owned(),
                                completed: batch.progress.completed,
                                total: batch.progress.total,
                            }));
                        }
                        break;
                    }
                }
            }
            more_pending |= batch_pending;
        }

        if !batch_events.is_empty() {
            self.process_batch_events(batch_events, window);
        }
        if more_pending && let Some(waker) = &self.engine_waker {
            // Continue in the next event loop iteration, after pending user input.
            waker.wake(WakePriority::Urgent);
        }
        drained
    }

    pub(crate) fn poll_engine_probes(&mut self, window: &MainWindow) {
        let events = self.engine_probes.drain_events();
        if events.is_empty() {
            return;
        }
        for event in events {
            let state = match event.result {
                Ok(identity) => EngineProbeState::Ready(identity),
                Err(err) => EngineProbeState::Failed(err),
            };
            self.probe_cache.insert(event.key, state);
        }
        if let Some(pref) = self.preferences.as_ref().and_then(slint::Weak::upgrade) {
            self.sync_engine_preferences(&pref, false);
        }
        if self.state.game_analysis_open() {
            self.sync_game_analysis_dialog(window, false);
        }
    }

    pub(crate) fn known_kind_for_profile(&self, profile: &EngineProfile) -> Option<EngineKind> {
        let discovered = self.discovered_identity_for_profile(profile);
        inferred_engine_kind(profile, discovered.as_ref())
    }

    /// Repaints every UI part that drained engine output has made stale.
    pub(super) fn paint_engine_output(&mut self, window: &MainWindow) {
        let mut refresh = std::mem::take(&mut self.engine_refresh);
        self.follow_batch(&mut refresh);
        if refresh.engine_preferences
            && let Some(pref) = self.preferences.as_ref().and_then(slint::Weak::upgrade)
        {
            self.sync_engine_preferences(&pref, false);
        }
        if refresh.batch_progress {
            self.sync_batch_progress(window);
        }
        if refresh.board {
            let policy = if refresh.snap_board {
                AnimationPolicy::Snap
            } else {
                AnimationPolicy::AnimateSinglePly
            };
            self.reconcile_board_animation(window, policy, Instant::now());
            if refresh.analysis {
                self.sync_board_only(window);
            } else {
                self.sync_board(window);
            }
        }
        if refresh.move_list {
            if refresh.analysis {
                self.sync_move_list_only(window);
            } else {
                self.sync_move_list(window);
            }
        }
        if refresh.window_title {
            self.sync_window_title(window);
        }
        if refresh.menu {
            self.sync_menu(window);
        }
        if refresh.analysis || refresh.status {
            self.sync_analysis_view(window);
        }
        if refresh.analysis {
            self.sync_engine_arrows(window);
            self.sync_eval_bar(window);
            self.sync_eval_graph(window);
        }
        if refresh.engine_log {
            self.sync_engine_log_window(refresh.engine_log_rows);
        }
        if refresh.game_analysis_dialog && self.state.game_analysis_open() {
            self.sync_game_analysis_dialog(window, false);
        }
    }

    pub(super) fn switch_engine(&mut self, id: &str, window: &MainWindow) {
        if self.active_batch.is_some() {
            self.set_banner(
                window,
                "Whole-game analysis is running — cancel it first to switch engines.",
                false,
            );
            self.sync_engine_menu(window);
            return;
        }
        if self.config.config().engine_by_id(id).is_none() {
            self.set_banner(window, &format!("Unknown engine profile \"{id}\""), true);
            return;
        }
        if let Err(err) = self
            .config
            .update(|config| config.active_engine = Some(id.to_owned()))
        {
            eprintln!("luft: {err:#}");
            self.set_banner(window, "Failed to save the engine choice to config", true);
        }
        if self.engine.as_ref().is_some_and(|s| s.profile_id() != id)
            && let Some(session) = self.engine.take()
        {
            session.shutdown_in_background();
            self.analysis.clear();
        }
        self.sync_engine_menu(window);
        self.sync_engine(window);
        if let Some(pref) = self.preferences.as_ref().and_then(slint::Weak::upgrade) {
            self.sync_preferences(&pref, false, false);
        }
    }

    /// (Re)starts the one-shot repaint timer; `false` if there is no UI to run it.
    fn start_engine_repaint_timer(&mut self, delay: Duration) -> bool {
        let Some(host) = self.ui_host.clone() else {
            return false;
        };
        let timer = self.engine_repaint_timer.get_or_insert_with(Timer::default);
        timer.start(TimerMode::SingleShot, delay, move || {
            let Some(win) = host.main_window.upgrade() else {
                return;
            };
            let Some(ctrl_rc) = host.controller.upgrade() else {
                return;
            };
            if let Ok(mut ctrl) = ctrl_rc.try_borrow_mut() {
                ctrl.on_engine_repaint_due(&win, Instant::now());
            } else {
                // Controller busy: hand over to the handler, which retries.
                win.invoke_engine_output_ready();
            }
        });
        true
    }

    #[cfg(test)]
    pub(crate) fn is_engine_repaint_timer_running(&self) -> bool {
        self.engine_repaint_timer
            .as_ref()
            .is_some_and(Timer::running)
    }
}
