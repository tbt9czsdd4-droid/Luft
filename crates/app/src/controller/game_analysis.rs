//! Whole-game batch analysis.

use luft::{
    Action, BatchAnnotationTracker, BatchLimitKind, DEPTH_PRESETS, EngineKindOverride,
    EngineProbeKey, MOVETIME_PRESETS, NODES_PRESETS, direction_to_index,
    format_batch_outcome_message, format_error_tally, sides_to_index,
};
use luft_core::{AutoAnnotateSummary, EngineKind};
use luft_engine::{
    BatchCoordinator, BatchEvent, BatchProgress, BatchRunner, EngineSpec, SearchConfig,
};
use slint::{ModelRc, SharedString, VecModel};

use crate::ui::{BatchEngineChoice, MainWindow};
use crate::{
    ActiveBatch, BannerAction, BatchBackend, EngineProbeState, EngineRefresh, UiController,
};

fn shutdown_batch_runner_in_background(runner: BatchRunner) {
    let spawned = std::thread::Builder::new()
        .name("luft-batch-shutdown".into())
        .spawn(move || runner.shutdown());
    if let Err(err) = spawned {
        eprintln!("luft: could not shut batch runner down in background: {err}");
    }
}

impl UiController {
    pub(crate) fn sync_game_analysis_dialog(&mut self, window: &MainWindow, trigger_probe: bool) {
        let open = self.state.game_analysis_open();
        window.set_game_analysis_open(open);
        if !open {
            return;
        }

        self.game_analysis_form
            .ensure_engine_selected(self.config.config());
        let selected_profile = self
            .config
            .config()
            .engine_by_id(&self.game_analysis_form.engine_id)
            .cloned();

        if trigger_probe
            && let Some(profile) = &selected_profile
            && !profile.path.as_os_str().is_empty()
            && self.discovered_identity_for_profile(profile).is_none()
        {
            let key = EngineProbeKey::from_profile(profile);
            if !self.probe_cache.contains_key(&key) {
                self.probe_cache
                    .insert(key.clone(), EngineProbeState::Probing);
                self.engine_probes.start_probe(key);
                self.sync_background_poll_timer();
            }
        }

        let known_kind = selected_profile
            .as_ref()
            .and_then(|p| self.known_kind_for_profile(p));
        self.game_analysis_form.clamp_limit_for_kind(known_kind);

        let engines: Vec<BatchEngineChoice> = self
            .config
            .config()
            .engines
            .iter()
            .map(|profile| {
                let missing_path = profile.path.as_os_str().is_empty();
                let badge = if profile.kind == EngineKindOverride::Auto {
                    match self.known_kind_for_profile(profile) {
                        Some(EngineKind::AlphaBeta) => "Auto · Alpha-Beta".to_owned(),
                        Some(EngineKind::Mcts) => "Auto · MCTS".to_owned(),
                        None => profile.kind.title().to_owned(),
                    }
                } else {
                    profile.kind.title().to_owned()
                };
                BatchEngineChoice {
                    id: SharedString::from(profile.id.as_str()),
                    title: SharedString::from(profile.display_name()),
                    badge: SharedString::from(badge),
                    selected: profile.id == self.game_analysis_form.engine_id,
                    missing_path,
                }
            })
            .collect();
        window.set_game_analysis_engines(ModelRc::new(VecModel::from(engines)));

        let preview = self.game_analysis_form.preview(
            self.state.tree(),
            selected_profile.as_ref(),
            known_kind,
            self.active_batch.is_some(),
        );

        let (limit_label, limit_placeholder, presets): (&str, &str, Vec<SharedString>) =
            match self.game_analysis_form.limit_kind {
                BatchLimitKind::MoveTime => (
                    "Seconds per move",
                    "e.g. 1, 0.5, 500ms",
                    MOVETIME_PRESETS
                        .iter()
                        .map(|(lbl, _)| SharedString::from(*lbl))
                        .collect(),
                ),
                BatchLimitKind::Depth => (
                    "Search depth (plies)",
                    "e.g. 16",
                    DEPTH_PRESETS
                        .iter()
                        .map(|(lbl, _)| SharedString::from(*lbl))
                        .collect(),
                ),
                BatchLimitKind::Nodes => (
                    "Nodes per position",
                    "e.g. 10k, 100k, 1M",
                    NODES_PRESETS
                        .iter()
                        .map(|(lbl, _)| SharedString::from(*lbl))
                        .collect(),
                ),
            };

        window.set_game_analysis_subtitle(SharedString::from(preview.subtitle));
        window.set_game_analysis_limit_kind(self.game_analysis_form.limit_kind.index());
        window.set_game_analysis_hide_depth(preview.hide_depth);
        window.set_game_analysis_limit_label(SharedString::from(limit_label));
        window.set_game_analysis_limit_placeholder(SharedString::from(limit_placeholder));
        let limit_text = self.game_analysis_form.active_limit_text();
        if window.get_game_analysis_limit_text().as_str() != limit_text {
            window.set_game_analysis_limit_text(SharedString::from(limit_text));
        }
        window.set_game_analysis_limit_presets(ModelRc::new(VecModel::from(presets)));
        window.set_game_analysis_limit_preset_index(self.game_analysis_form.active_preset_index());
        window.set_game_analysis_sides_index(sides_to_index(self.game_analysis_form.sides));
        window.set_game_analysis_full_game(self.game_analysis_form.full_game);
        if window.get_game_analysis_start_move().as_str()
            != self.game_analysis_form.start_move_text.as_str()
        {
            window.set_game_analysis_start_move(SharedString::from(
                self.game_analysis_form.start_move_text.as_str(),
            ));
        }
        if window.get_game_analysis_end_move().as_str()
            != self.game_analysis_form.end_move_text.as_str()
        {
            window.set_game_analysis_end_move(SharedString::from(
                self.game_analysis_form.end_move_text.as_str(),
            ));
        }
        window.set_game_analysis_start_placeholder(SharedString::from(
            preview.first_move.to_string(),
        ));
        window.set_game_analysis_end_placeholder(SharedString::from(preview.last_move.to_string()));
        window.set_game_analysis_direction_index(direction_to_index(
            self.game_analysis_form.direction,
        ));
        window.set_game_analysis_auto_dir_label(SharedString::from(preview.auto_direction_label));
        window.set_game_analysis_follow_board(self.game_analysis_form.follow_board);
        window.set_game_analysis_emit_eval(self.game_analysis_form.emit_eval);
        window.set_game_analysis_emit_nags(self.game_analysis_form.emit_nags);
        window.set_game_analysis_emit_notes(self.game_analysis_form.emit_notes);
        window.set_game_analysis_emit_variations(self.game_analysis_form.emit_variations);
        window.set_game_analysis_summary(SharedString::from(preview.summary_text));
        window.set_game_analysis_error(SharedString::from(preview.error_text));
        window.set_game_analysis_can_start(preview.can_start);
    }

    pub(crate) fn sync_batch_progress(&self, window: &MainWindow) {
        let Some(batch) = &self.active_batch else {
            window.set_batch_running(false);
            window.set_batch_cancelling(false);
            window.set_batch_title(SharedString::new());
            window.set_batch_progress(0.0);
            window.set_batch_detail(SharedString::new());
            window.set_batch_tally(SharedString::new());
            return;
        };
        window.set_batch_running(true);
        window.set_batch_cancelling(batch.cancelling);
        let title = if batch.cancelling {
            format!("Cancelling · {}", batch.engine_name)
        } else {
            format!("Analysing game · {}", batch.engine_name)
        };
        #[allow(clippy::cast_possible_truncation)]
        let progress = if batch.tracker.is_none() {
            0.0_f32
        } else {
            batch.progress.fraction() as f32
        };
        let detail = if batch.tracker.is_none() {
            "Starting engine…".to_owned()
        } else {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let pct = (batch.progress.fraction() * 100.0).round() as u32;
            format!(
                "{} / {} positions ({pct}%)",
                batch.progress.completed, batch.progress.total
            )
        };
        window.set_batch_title(SharedString::from(title));
        window.set_batch_progress(progress);
        window.set_batch_detail(SharedString::from(detail));
        window.set_batch_tally(SharedString::from(format_error_tally(&batch.summary)));
        window.set_batch_follow_board(batch.follow_board);
    }

    pub(crate) fn start_game_analysis(&mut self, window: &MainWindow) {
        if self.active_batch.is_some() {
            self.sync_game_analysis_dialog(window, false);
            return;
        }
        self.game_analysis_form
            .ensure_engine_selected(self.config.config());
        let Some(profile) = self
            .config
            .config()
            .engine_by_id(&self.game_analysis_form.engine_id)
            .cloned()
        else {
            self.sync_game_analysis_dialog(window, false);
            return;
        };
        let known_kind = self.known_kind_for_profile(&profile);
        let preview =
            self.game_analysis_form
                .preview(self.state.tree(), Some(&profile), known_kind, false);
        if !preview.can_start {
            self.sync_game_analysis_dialog(window, false);
            return;
        }
        let (batch_options, annotate_options) =
            match self.game_analysis_form.build_options(known_kind) {
                Ok(pair) => pair,
                Err(_) => {
                    self.sync_game_analysis_dialog(window, false);
                    return;
                }
            };

        self.dispatch(window, Action::StopRetry);

        // Close dialog and pause any active interactive analysis / move filters.
        self.state.apply(Action::CloseGameAnalysis);
        self.state.apply(Action::ClearSearchFocus);
        self.state.apply(Action::ClearThreat);
        self.analysis.clear_restricted();
        self.analysis.clear_threat();
        self.sync_game_analysis_dialog(window, false);
        if self.state.analysis_enabled() {
            self.state.apply(Action::SetAnalysis(false));
        }

        let use_warm_session = self
            .engine
            .as_ref()
            .is_some_and(|s| s.profile_id() == profile.id && s.failure().is_none())
            || (self.engine.is_none()
                && self
                    .config
                    .config()
                    .active_engine_profile()
                    .is_some_and(|p| p.id == profile.id));

        if use_warm_session {
            if self.engine.is_none() {
                match self.spawn_engine_session(&profile) {
                    Ok(session) => {
                        self.analysis.clear();
                        self.engine = Some(session);
                    }
                    Err(err) => {
                        let msg = format!("Failed to start engine for game analysis: {err:#}");
                        eprintln!("luft: {msg}");
                        self.set_banner_with_action(
                            window,
                            &msg,
                            true,
                            BannerAction::OpenEnginesPreferences,
                        );
                        self.sync_menu(window);
                        return;
                    }
                }
            }
            let coordinator =
                match BatchCoordinator::for_main_line(self.state.tree(), batch_options) {
                    Ok(coord) => coord,
                    Err(err) => {
                        Self::set_status_banner(window, &err.to_string(), true);
                        self.sync_menu(window);
                        return;
                    }
                };
            let Some(session) = &mut self.engine else {
                return;
            };
            let engine_name = session.display_name().to_owned();
            let mut report = session.start_batch(coordinator, &mut self.analysis);
            let initial_events = std::mem::take(&mut report.batch_events);
            self.last_analysis_engine_name = Some(engine_name.clone());
            self.state.begin_batch_run();
            self.active_batch = Some(ActiveBatch {
                engine_name,
                backend: BatchBackend::WarmSession,
                annotate_options,
                tracker: None,
                progress: BatchProgress::default(),
                summary: AutoAnnotateSummary::default(),
                follow_board: self.game_analysis_form.follow_board,
                cancelling: false,
            });
            self.handle_engine_report(&report, window);
            self.process_batch_events(initial_events, window);
            self.paint_engine_output(window);
        } else {
            // Pause the active interactive session so two engines never compete for CPU/GPU.
            if let Some(session) = &mut self.engine {
                let report = session.set_desired(None, &mut self.analysis);
                self.handle_engine_report(&report, window);
            }
            let mut spec = EngineSpec::new(profile.path.clone(), profile.args.clone());
            spec.options = profile
                .uci_options
                .iter()
                .map(|(name, value)| (name.clone(), value.to_uci_value()))
                .collect();
            spec.kind_override = profile.kind.forced_kind();
            spec.io_logging = self.state.engine_io_logging();
            let search_config = SearchConfig {
                analysis_defaults: profile.nibbler_defaults,
                profile_option_names: profile.uci_options.keys().cloned().collect(),
                ..SearchConfig::default()
            };
            let (runner, events) = match BatchRunner::spawn(
                spec,
                search_config,
                self.state.tree(),
                batch_options,
                self.engine_waker.clone(),
            ) {
                Ok(pair) => pair,
                Err(err) => {
                    let msg = format!("Failed to start game analysis: {err}");
                    eprintln!("luft: {msg}");
                    Self::set_status_banner(window, &msg, true);
                    self.sync_menu(window);
                    return;
                }
            };
            self.analysis.clear();
            let engine_name = profile.display_name().to_owned();
            self.last_analysis_engine_name = Some(engine_name.clone());
            self.state.begin_batch_run();
            self.active_batch = Some(ActiveBatch {
                engine_name,
                backend: BatchBackend::Dedicated { runner, events },
                annotate_options,
                tracker: None,
                progress: BatchProgress::default(),
                summary: AutoAnnotateSummary::default(),
                follow_board: self.game_analysis_form.follow_board,
                cancelling: false,
            });
        }

        // Batch output always follows the normal repaint pace.
        self.engine_throttle.forget_first_result();
        Self::clear_status_banner(window);
        self.sync_batch_progress(window);
        self.sync_menu(window);
        self.sync_analysis_view(window);
        self.sync_engine_arrows(window);
        self.sync_eval_bar(window);
        self.sync_eval_graph(window);
    }

    pub(super) fn cancel_game_analysis(&mut self, window: &MainWindow) {
        let Some(batch) = &mut self.active_batch else {
            return;
        };
        if batch.cancelling {
            return;
        }
        batch.cancelling = true;
        match &batch.backend {
            BatchBackend::WarmSession => {
                if let Some(session) = &mut self.engine {
                    let mut report = session.cancel_batch(&mut self.analysis);
                    let events = std::mem::take(&mut report.batch_events);
                    self.handle_engine_report(&report, window);
                    self.process_batch_events(events, window);
                    self.paint_engine_output(window);
                }
            }
            BatchBackend::Dedicated { runner, .. } => {
                runner.cancel();
            }
        }
        self.sync_batch_progress(window);
        self.sync_analysis_view(window);
    }

    pub(super) fn abort_active_batch_for_game_change(&mut self, window: &MainWindow) {
        let Some(batch) = self.active_batch.take() else {
            return;
        };
        // Its `NodeId`s belong to the old game.
        self.engine_refresh.follow_node = None;
        self.state.end_batch_run();
        match batch.backend {
            BatchBackend::WarmSession => {
                if let Some(session) = &mut self.engine {
                    let report = session.cancel_batch(&mut self.analysis);
                    self.handle_engine_report(&report, window);
                }
            }
            BatchBackend::Dedicated { runner, .. } => {
                runner.cancel();
                shutdown_batch_runner_in_background(runner);
            }
        }
        self.sync_batch_progress(window);
    }

    pub(super) fn process_batch_events(&mut self, events: Vec<BatchEvent>, window: &MainWindow) {
        let mut refresh = std::mem::take(&mut self.engine_refresh);
        let mut finished_banner: Option<(String, bool)> = None;

        for event in events {
            match event {
                BatchEvent::IoLog(entry) => {
                    let source = self
                        .active_batch
                        .as_ref()
                        .map_or("Batch", |b| b.engine_name.as_str())
                        .to_owned();
                    self.engine_io_log.push(&source, entry);
                    refresh.engine_log = true;
                    refresh.engine_log_rows = true;
                }
                BatchEvent::Search(action) => {
                    if self.analysis.apply(&action).is_some() {
                        refresh.analysis = true;
                    }
                }
                BatchEvent::Started { plan, progress } => {
                    self.analysis.set_kind(plan.kind);
                    if let Some(batch) = &mut self.active_batch {
                        batch.tracker = Some(BatchAnnotationTracker::new(
                            plan,
                            batch.annotate_options.clone(),
                        ));
                        batch.progress = progress;
                        refresh.batch_progress = true;
                        refresh.follow_node = progress.current_node.or(refresh.follow_node);
                    }
                }
                BatchEvent::Progress(progress) => {
                    if let Some(batch) = &mut self.active_batch {
                        batch.progress = progress;
                        refresh.batch_progress = true;
                        refresh.follow_node = progress.current_node.or(refresh.follow_node);
                    }
                }
                BatchEvent::PositionCompleted(result) => {
                    if let Some(batch) = &mut self.active_batch
                        && let Some(tracker) = &mut batch.tracker
                    {
                        let prev_current = self.state.current_node_id();
                        let update = self.state.apply_batch_position(tracker, &result);
                        batch.summary = update.summary;
                        if self.state.current_node_id() != prev_current {
                            // The displayed node was removed.
                            refresh.snap_board = true;
                            refresh.board = true;
                            refresh.urgent = true;
                        }
                        if update.tree_changed {
                            refresh.move_list = true;
                            refresh.window_title = true;
                            refresh.menu = true;
                        }
                    }
                    refresh.batch_progress = true;
                    refresh.analysis = true;
                }
                BatchEvent::Finished(outcome) => {
                    // Last chance to follow: the batch (and its follow setting) ends here.
                    self.follow_batch(&mut refresh);
                    refresh.urgent = true;
                    if let Some(batch) = self.active_batch.take() {
                        self.state.end_batch_run();
                        if let BatchBackend::Dedicated { runner, .. } = batch.backend {
                            shutdown_batch_runner_in_background(runner);
                        }
                        finished_banner =
                            Some(format_batch_outcome_message(&outcome, &batch.summary));
                    }
                    refresh.batch_progress = true;
                    refresh.analysis = true;
                    refresh.board = true;
                    refresh.move_list = true;
                    refresh.menu = true;
                }
            }
        }

        if let Some((msg, is_error)) = finished_banner {
            if is_error {
                self.set_banner_with_action(window, &msg, true, BannerAction::OpenEngineIoLog);
            } else {
                self.set_banner(window, &msg, false);
            }
        }
        refresh.game_analysis_dialog = true;
        self.engine_refresh = refresh;
    }

    /// Moves the displayed position to the node the running batch is at, unless the user has
    /// stopped following it.
    pub(super) fn follow_batch(&mut self, refresh: &mut EngineRefresh) {
        let Some(node) = refresh.follow_node.take() else {
            return;
        };
        if self.active_batch.as_ref().is_some_and(|b| b.follow_board)
            && self.state.follow_batch_node(node)
        {
            refresh.snap_board |= self.preview.is_some();
            self.line_hover = None;
            self.preview = None;
            refresh.board = true;
            refresh.move_list = true;
            refresh.analysis = true;
            refresh.menu = true;
        }
    }
}
