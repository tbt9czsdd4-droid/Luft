//! One running engine profile: process link, search state machine, and event draining.
//!
//! Lives on the UI thread and never blocks: the engine process runs on its own worker thread
//! ([`EngineProcess`]); [`EngineSession::drain`] only empties the event channel (bounded per call)
//! and forwards the state machine's commands and analysis into an [`AnalysisCache`].

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::Duration;

use anyhow::{Result, bail};
use luft_engine::{
    BatchCoordinator, BatchEvent, BatchState, EngineError, EngineEvent, EngineIdentity,
    EngineProcess, EngineSpec, EngineWaker, SearchAction, SearchConfig, SearchEnd, SearchMachine,
    SearchRequest, SearchState, UciLogEntry, VerboseTarget, probe_engine,
};

use crate::analysis::AnalysisCache;
use crate::config::EngineProfile;

/// Most events handled per [`EngineSession::drain`] call, so a flood never stalls the UI.
pub const MAX_EVENTS_PER_DRAIN: usize = 20_000;

/// Sending side of an engine connection (a real [`EngineProcess`], or a recorder in tests).
pub trait EngineLink: Send {
    fn send_line(&self, line: String) -> Result<(), EngineError>;

    /// Enable or disable raw UCI I/O capture on the underlying engine process.
    fn set_io_logging(&self, _enabled: bool) {}
}

impl EngineLink for EngineProcess {
    fn send_line(&self, line: String) -> Result<(), EngineError> {
        Self::send_line(self, line)
    }

    fn set_io_logging(&self, enabled: bool) {
        Self::set_io_logging(self, enabled);
    }
}

/// What a [`EngineSession::drain`] (or command) changed.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct DrainReport {
    /// Some node's analysis changed.
    pub analysis_changed: bool,
    /// Engine identity, state, or health changed.
    pub status_changed: bool,
    /// A new search started (its results replace what was shown before).
    pub search_started: bool,
    /// The newest search reported at least one line, or ended.
    pub result_received: bool,
    /// The wanted search ended by itself, at its limit.
    pub search_completed: bool,
    /// Engine events handled.
    pub events_handled: usize,
    /// The per-drain limit was reached: more events may be waiting.
    pub more_pending: bool,
    /// User-facing problems (crash, start failure, `info string ERROR`).
    pub errors: Vec<String>,
    /// Batch analysis lifecycle, progress, and position-completion events.
    pub batch_events: Vec<BatchEvent>,
    /// Raw UCI I/O lines captured while engine I/O logging is enabled.
    pub io_logs: Vec<UciLogEntry>,
}

/// A launched engine profile.
pub struct EngineSession {
    profile_id: String,
    profile_name: String,
    link: Box<dyn EngineLink>,
    events: Receiver<EngineEvent>,
    machine: SearchMachine,
    batch: Option<BatchCoordinator>,
    identity: Option<EngineIdentity>,
    last_stderr: Option<String>,
    failure: Option<String>,
}

impl EngineSession {
    /// Launches `profile` with raw I/O logging disabled (returns at once; handshake runs in background).
    pub fn spawn(profile: &EngineProfile) -> Result<Self> {
        Self::spawn_with(profile, false, None)
    }

    /// Launches `profile` with optional raw UCI I/O capture (`io_logging`), poking `waker`
    /// whenever [`Self::drain`] has something to do.
    pub fn spawn_with(
        profile: &EngineProfile,
        io_logging: bool,
        waker: Option<EngineWaker>,
    ) -> Result<Self> {
        if profile.path.as_os_str().is_empty() {
            bail!(
                "Engine profile \"{}\" has no path — set its executable in Preferences → Engines",
                profile.display_name()
            );
        }
        let mut spec = EngineSpec::new(profile.path.clone(), profile.args.clone());
        spec.options = profile.uci_option_values();
        spec.kind_override = profile.kind.forced_kind();
        spec.io_logging = io_logging;
        let (process, events) = EngineProcess::spawn_with_waker(spec, waker)?;
        Ok(Self::with_link(profile, Box::new(process), events))
    }

    /// A session over an existing link and event channel (used by `spawn` and tests).
    pub fn with_link(
        profile: &EngineProfile,
        link: Box<dyn EngineLink>,
        events: Receiver<EngineEvent>,
    ) -> Self {
        let config = SearchConfig {
            analysis_defaults: profile.nibbler_defaults,
            profile_options: profile.uci_option_values(),
            ..SearchConfig::default()
        };
        Self {
            profile_id: profile.id.clone(),
            profile_name: profile.display_name().to_owned(),
            link,
            events,
            machine: SearchMachine::new(config),
            batch: None,
            identity: None,
            last_stderr: None,
            failure: None,
        }
    }

    /// Enable or disable raw UCI I/O log capture on this running engine session.
    pub fn set_io_logging(&self, enabled: bool) {
        self.link.set_io_logging(enabled);
    }

    pub fn profile_id(&self) -> &str {
        &self.profile_id
    }

    /// Update the fallback display name when the profile is renamed in Preferences.
    pub fn set_profile_name(&mut self, name: String) {
        self.profile_name = name;
    }

    /// Engine `id name` once known, else the profile name.
    pub fn display_name(&self) -> &str {
        self.identity
            .as_ref()
            .and_then(|identity| identity.name.as_deref())
            .unwrap_or(&self.profile_name)
    }

    /// Engine identity once ready (name, kind, advertised UCI options).
    pub fn identity(&self) -> Option<&EngineIdentity> {
        self.identity.as_ref()
    }

    /// Why the engine stopped working, if it did (it will not recover by itself).
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    pub fn is_ready(&self) -> bool {
        self.machine.is_ready()
    }

    pub fn state(&self) -> SearchState {
        self.machine.state()
    }

    /// True while a whole-game [`BatchCoordinator`] is attached to this session.
    pub fn is_batch_active(&self) -> bool {
        self.batch.is_some()
    }

    /// Short state text: `starting`, `analysing`, `analysing game`, `cancelling`, `stopping`,
    /// `idle`, or `failed`.
    pub fn state_label(&self) -> &'static str {
        if self.failure.is_some() {
            return "failed";
        }
        if !self.machine.is_ready() {
            return "starting";
        }
        if let Some(batch) = &self.batch {
            return match batch.state() {
                BatchState::Cancelling => "cancelling",
                BatchState::WaitingForEngine => "starting",
                BatchState::Running | BatchState::Finished => "analysing game",
            };
        }
        match self.machine.state() {
            SearchState::Running => "analysing",
            SearchState::Changing => "switching",
            SearchState::Ending => "stopping",
            SearchState::Idle => "idle",
        }
    }

    /// Attaches and starts a [`BatchCoordinator`] on this warm engine session (avoiding a
    /// process/weights reload).
    pub fn start_batch(
        &mut self,
        mut coordinator: BatchCoordinator,
        cache: &mut AnalysisCache,
    ) -> DrainReport {
        let mut report = DrainReport::default();
        let step = coordinator.start(&mut self.machine);
        self.execute(step.search_actions, cache, &mut report);
        report.batch_events.extend(step.events);
        if !coordinator.is_finished() {
            self.batch = Some(coordinator);
        }
        report.status_changed = true;
        self.fail_batch_if_session_failed(&mut report);
        report
    }

    /// Requests graceful cancellation of the attached [`BatchCoordinator`], if any.
    pub fn cancel_batch(&mut self, cache: &mut AnalysisCache) -> DrainReport {
        let mut report = DrainReport::default();
        if let Some(mut batch) = self.batch.take() {
            let step = batch.cancel(&mut self.machine);
            self.execute(step.search_actions, cache, &mut report);
            report.batch_events.extend(step.events);
            if !batch.is_finished() {
                self.batch = Some(batch);
            }
            report.status_changed = true;
        }
        self.fail_batch_if_session_failed(&mut report);
        report
    }

    /// Requests a search (`None` stops).
    pub fn set_desired(
        &mut self,
        request: Option<SearchRequest>,
        cache: &mut AnalysisCache,
    ) -> DrainReport {
        let mut report = DrainReport::default();
        let actions = self.machine.set_desired(request);
        self.execute(actions, cache, &mut report);
        report
    }

    /// Sends `ucinewgame` before the next search.
    pub fn new_game(&mut self, cache: &mut AnalysisCache) -> DrainReport {
        let mut report = DrainReport::default();
        let actions = self.machine.new_game();
        self.execute(actions, cache, &mut report);
        report
    }

    /// Sets a UCI option live (held until `bestmove` when a search is running, restarting it after).
    pub fn set_option(
        &mut self,
        name: &str,
        value: &str,
        cache: &mut AnalysisCache,
    ) -> DrainReport {
        let mut report = DrainReport::default();
        let actions = self.machine.set_option(name, value);
        self.execute(actions, cache, &mut report);
        report
    }

    /// Handles pending engine events (at most [`MAX_EVENTS_PER_DRAIN`]).
    pub fn drain(&mut self, cache: &mut AnalysisCache) -> DrainReport {
        let mut report = DrainReport {
            more_pending: true,
            ..DrainReport::default()
        };
        for _ in 0..MAX_EVENTS_PER_DRAIN {
            let event = match self.events.try_recv() {
                Ok(event) => event,
                Err(TryRecvError::Empty) => {
                    report.more_pending = false;
                    break;
                }
                Err(TryRecvError::Disconnected) => {
                    report.more_pending = false;
                    if self.failure.is_none() {
                        self.fail("Engine worker stopped unexpectedly".to_owned(), &mut report);
                    }
                    self.fail_batch_if_session_failed(&mut report);
                    break;
                }
            };
            report.events_handled += 1;
            if let EngineEvent::IoLog(entry) = event {
                report.io_logs.push(entry);
                continue;
            }
            self.observe(&event, cache, &mut report);
            let actions = self.machine.handle_event(&event);
            if let Some(mut batch) = self.batch.take() {
                let step = batch.on_engine_event(&mut self.machine, &event, &actions);
                self.execute(actions, cache, &mut report);
                self.execute(step.search_actions, cache, &mut report);
                report.batch_events.extend(step.events);
                if !batch.is_finished() {
                    self.batch = Some(batch);
                }
                self.fail_batch_if_session_failed(&mut report);
            } else {
                self.execute(actions, cache, &mut report);
            }
        }
        report
    }

    fn fail_batch_if_session_failed(&mut self, report: &mut DrainReport) {
        if let Some(reason) = self.failure.clone()
            && let Some(mut batch) = self.batch.take()
        {
            let step = batch.fail(&mut self.machine, reason);
            report.batch_events.extend(step.events);
        }
    }

    /// Shuts the engine down on a background thread (quitting may take up to 2 s).
    pub fn shutdown_in_background(self) {
        let link = self.link;
        let spawned = std::thread::Builder::new()
            .name("luft-engine-shutdown".into())
            .spawn(move || drop(link));
        if let Err(err) = spawned {
            eprintln!("luft: could not shut the engine down in the background: {err}");
        }
    }

    fn observe(
        &mut self,
        event: &EngineEvent,
        cache: &mut AnalysisCache,
        report: &mut DrainReport,
    ) {
        match event {
            EngineEvent::Ready { identity, .. } => {
                cache.set_kind(identity.kind);
                self.identity = Some(identity.clone());
                self.last_stderr = None;
                report.status_changed = true;
            }
            EngineEvent::Stderr(line) => {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    self.last_stderr = Some(truncate_detail(trimmed, 160));
                }
            }
            EngineEvent::Crashed {
                exit_code,
                restarting,
            } => {
                let code = exit_code.map_or_else(|| "signal".to_owned(), |c| c.to_string());
                let base = format!("{} crashed (exit {code})", self.display_name());
                let message = match self.last_stderr.take() {
                    Some(detail) => format!("{base}: {detail}"),
                    None => base,
                };
                if *restarting {
                    report.errors.push(format!("{message}; restarting"));
                    report.status_changed = true;
                } else {
                    self.fail(message, report);
                }
            }
            EngineEvent::Error(err) => {
                let base = format!("{}: {err}", self.display_name());
                let message = match self.last_stderr.take() {
                    Some(detail) if !base.contains(&detail) => format!("{base} ({detail})"),
                    _ => base,
                };
                self.fail(message, report);
            }
            EngineEvent::Exited(_) => report.status_changed = true,
            EngineEvent::Line(_) | EngineEvent::IoLog(_) => {}
        }
    }

    fn fail(&mut self, message: String, report: &mut DrainReport) {
        report.errors.push(message.clone());
        report.status_changed = true;
        self.failure = Some(message);
    }

    fn execute(
        &mut self,
        actions: Vec<SearchAction>,
        cache: &mut AnalysisCache,
        report: &mut DrainReport,
    ) {
        for action in actions {
            match action {
                SearchAction::Send(line) => {
                    if self.link.send_line(line).is_err() && self.failure.is_none() {
                        self.fail("Engine worker stopped unexpectedly".to_owned(), report);
                    }
                }
                SearchAction::EngineError(text) => {
                    report
                        .errors
                        .push(format!("{}: {text}", self.display_name()));
                }
                SearchAction::Started { .. } | SearchAction::Ended { .. } => {
                    cache.apply(&action);
                    report.analysis_changed = true;
                    report.status_changed = true;
                    let started = matches!(action, SearchAction::Started { .. });
                    report.search_started |= started;
                    report.result_received = !started;
                    report.search_completed = matches!(
                        action,
                        SearchAction::Ended {
                            end: SearchEnd::Completed { .. },
                            ..
                        }
                    );
                }
                SearchAction::Info(_) | SearchAction::VerboseStats(_) => {
                    let changed = cache.apply(&action).is_some();
                    report.analysis_changed |= changed;
                    report.result_received |= changed && reports_a_move(&action);
                }
            }
        }
    }
}

/// Whether an analysis action carries a move to show, not just counters.
fn reports_a_move(action: &SearchAction) -> bool {
    match action {
        SearchAction::Info(info) => !info.info.pv.is_empty(),
        SearchAction::VerboseStats(verbose) => {
            matches!(verbose.stats.target, VerboseTarget::Move(_))
        }
        _ => false,
    }
}

fn truncate_detail(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

/// Timeout for a background Preferences UCI options probe (`uci` -> `uciok`).
pub const ENGINE_PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// Cache key identifying an engine binary + CLI args pair for UCI option discovery.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EngineProbeKey {
    pub path: PathBuf,
    pub args: Vec<String>,
}

impl EngineProbeKey {
    #[must_use]
    pub fn from_profile(profile: &EngineProfile) -> Self {
        Self {
            path: profile.path.clone(),
            args: profile.args.clone(),
        }
    }
}

/// Completion event from a background UCI option probe.
#[derive(Debug)]
pub struct EngineProbeEvent {
    pub key: EngineProbeKey,
    pub result: std::result::Result<EngineIdentity, String>,
}

/// Non-blocking manager for background `uci` handshake probes used by Preferences -> Engines.
pub struct EngineProbeWorker {
    tx: Sender<EngineProbeEvent>,
    rx: Receiver<EngineProbeEvent>,
}

impl Default for EngineProbeWorker {
    fn default() -> Self {
        Self::new()
    }
}

impl EngineProbeWorker {
    #[must_use]
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self { tx, rx }
    }

    /// Starts a short-lived background thread probing `key` (`uci` -> `uciok` -> `quit`).
    pub fn start_probe(&self, key: EngineProbeKey) {
        let tx = self.tx.clone();
        let spawn_key = key.clone();
        let spawned = std::thread::Builder::new()
            .name("luft-engine-probe".into())
            .spawn(move || {
                let mut spec = EngineSpec::new(spawn_key.path.clone(), spawn_key.args.clone());
                spec.handshake_timeout = ENGINE_PROBE_TIMEOUT;
                let result = probe_engine(&spec).map_err(|err| err.to_string());
                let _ = tx.send(EngineProbeEvent {
                    key: spawn_key,
                    result,
                });
            });
        if let Err(err) = spawned {
            let _ = self.tx.send(EngineProbeEvent {
                key,
                result: Err(format!("failed to start probe thread: {err}")),
            });
        }
    }

    /// Drains all completed probe results without blocking the UI thread.
    pub fn drain(&self) -> Vec<EngineProbeEvent> {
        let mut events = Vec::new();
        while let Ok(event) = self.rx.try_recv() {
            events.push(event);
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{self, Sender};
    use std::sync::{Arc, Mutex};

    use luft_core::{EngineKind, GameTree};
    use luft_engine::{SearchLimit, UciOption, UciOptionKind, parse_line};

    use super::*;
    use crate::config::UciOptionValue;

    #[derive(Clone, Default)]
    struct RecordingLink(Arc<Mutex<Vec<String>>>);

    impl RecordingLink {
        fn take(&self) -> Vec<String> {
            self.0
                .lock()
                .map(|mut v| std::mem::take(&mut *v))
                .unwrap_or_default()
        }
    }

    impl EngineLink for RecordingLink {
        fn send_line(&self, line: String) -> Result<(), EngineError> {
            self.0
                .lock()
                .map_err(|_| EngineError::WorkerGone)?
                .push(line);
            Ok(())
        }
    }

    fn profile() -> EngineProfile {
        let mut profile = EngineProfile {
            id: "sf".to_owned(),
            name: "Stockfish".to_owned(),
            path: "/opt/stockfish".into(),
            ..EngineProfile::default()
        };
        profile
            .uci_options
            .insert("Threads".to_owned(), UciOptionValue::Int(4));
        profile
    }

    fn identity() -> EngineIdentity {
        let check = |name: &str| UciOption {
            name: name.to_owned(),
            kind: UciOptionKind::Check {
                default: Some(false),
            },
        };
        EngineIdentity {
            pid: 7,
            name: Some("Stockfish 19".to_owned()),
            author: None,
            kind: EngineKind::AlphaBeta,
            options: vec![check("UCI_ShowWDL")],
            show_hidden: false,
            skipped_options: Vec::new(),
        }
    }

    fn session() -> (EngineSession, RecordingLink, Sender<EngineEvent>) {
        let link = RecordingLink::default();
        let (tx, rx) = mpsc::channel();
        let session = EngineSession::with_link(&profile(), Box::new(link.clone()), rx);
        (session, link, tx)
    }

    fn root_request() -> Option<SearchRequest> {
        let tree = GameTree::new();
        SearchRequest::for_node(&tree, tree.root(), SearchLimit::Infinite).expect("root")
    }

    #[test]
    fn spawn_requires_a_path() {
        let profile = EngineProfile {
            name: "Empty".to_owned(),
            ..EngineProfile::default()
        };
        let err = EngineSession::spawn(&profile).err().expect("no path");
        assert!(err.to_string().contains("has no path"), "{err}");
    }

    #[test]
    fn drains_events_into_commands_and_analysis() {
        let (mut session, link, tx) = session();
        let mut cache = AnalysisCache::new();
        assert_eq!(session.state_label(), "starting");
        assert_eq!(session.display_name(), "Stockfish");
        assert_eq!(
            session.set_desired(root_request(), &mut cache),
            DrainReport::default()
        );
        assert!(link.take().is_empty());

        tx.send(EngineEvent::Ready {
            identity: identity(),
            restarts: 0,
        })
        .expect("send");
        tx.send(EngineEvent::Line(parse_line(
            "info depth 3 score cp 20 pv e2e4 e7e5",
        )))
        .expect("send");
        let report = session.drain(&mut cache);
        assert!(report.analysis_changed && report.status_changed);
        assert!(report.errors.is_empty());
        // `Threads` is a profile option (sent by the process), UCI_ShowWDL a Nibbler default.
        assert_eq!(
            link.take(),
            [
                "setoption name UCI_ShowWDL value true",
                "position startpos",
                "go infinite"
            ]
        );
        assert_eq!(session.display_name(), "Stockfish 19");
        assert_eq!(session.state_label(), "analysing");
        let root = GameTree::new().root();
        assert_eq!(cache.get(root).map(|a| a.lines.len()), Some(1));

        tx.send(EngineEvent::Line(parse_line("info string ERROR: bad net")))
            .expect("send");
        assert_eq!(
            session.drain(&mut cache).errors,
            ["Stockfish 19: ERROR: bad net"]
        );

        assert_eq!(session.set_desired(None, &mut cache).errors.len(), 0);
        assert_eq!(link.take(), ["stop"]);
        assert_eq!(session.state_label(), "stopping");
    }

    #[test]
    fn crashes_without_restart_and_lost_workers_are_failures() {
        let (mut session, _link, tx) = session();
        let mut cache = AnalysisCache::new();
        tx.send(EngineEvent::Crashed {
            exit_code: Some(1),
            restarting: true,
        })
        .expect("send");
        let report = session.drain(&mut cache);
        assert_eq!(report.errors, ["Stockfish crashed (exit 1); restarting"]);
        assert_eq!(session.failure(), None);

        tx.send(EngineEvent::Crashed {
            exit_code: None,
            restarting: false,
        })
        .expect("send");
        session.drain(&mut cache);
        assert_eq!(session.failure(), Some("Stockfish crashed (exit signal)"));
        assert_eq!(session.state_label(), "failed");

        let (mut session, _link, tx) = super::tests::session();
        drop(tx);
        let report = session.drain(&mut cache);
        assert_eq!(report.errors, ["Engine worker stopped unexpectedly"]);
        assert!(session.failure().is_some());
    }

    #[test]
    fn session_runs_and_cancels_batch_while_populating_cache() {
        use luft_engine::{BatchLimit, BatchOptions, BatchOutcome};

        let (mut session, link, tx) = session();
        let mut cache = AnalysisCache::new();
        let mut tree = GameTree::new();
        let e4 = tree.add_uci_move(tree.root(), "e2e4").expect("e4");
        let e5 = tree.add_uci_move(e4, "e7e5").expect("e5");

        let opts = BatchOptions {
            limit: BatchLimit::Depth(8),
            send_new_game: true,
            ..BatchOptions::default()
        };
        let coord = BatchCoordinator::for_main_line(&tree, opts).expect("coord");
        let start_report = session.start_batch(coord, &mut cache);
        assert!(session.is_batch_active());
        assert_eq!(session.state_label(), "starting");
        assert!(start_report.batch_events.is_empty());

        // Engine becomes ready: sends analysis defaults, ucinewgame, and first backwards step (e5).
        tx.send(EngineEvent::Ready {
            identity: identity(),
            restarts: 0,
        })
        .expect("ready");
        let r1 = session.drain(&mut cache);
        assert_eq!(session.state_label(), "analysing game");
        assert!(
            r1.batch_events
                .iter()
                .any(|e| matches!(e, BatchEvent::Started { .. }))
        );
        let sent = link.take();
        assert!(sent.iter().any(|l| l == "ucinewgame"), "{sent:?}");
        assert!(
            sent.iter()
                .any(|l| l == "position startpos moves e2e4 e7e5"),
            "{sent:?}"
        );
        assert!(sent.iter().any(|l| l == "go depth 8"), "{sent:?}");

        // Complete step 0 (`e5`): populates `AnalysisCache` and advances to step 1 (`e4`).
        tx.send(EngineEvent::Line(parse_line(
            "info depth 8 multipv 1 score cp 25 pv g1f3 b8c6",
        )))
        .expect("info");
        tx.send(EngineEvent::Line(parse_line("bestmove g1f3")))
            .expect("bestmove");
        let r2 = session.drain(&mut cache);
        assert!(r2.analysis_changed);
        assert!(cache.get(e5).is_some());
        assert!(r2.batch_events.iter().any(|e| matches!(
            e,
            BatchEvent::PositionCompleted(res) if res.node == e5
        )));
        let sent2 = link.take();
        assert!(
            sent2.iter().any(|l| l == "position startpos moves e2e4"),
            "{sent2:?}"
        );

        // Cancel during step 1: sends `stop`, waits for `bestmove`, emits `Cancelled`.
        let c1 = session.cancel_batch(&mut cache);
        assert!(session.is_batch_active());
        assert_eq!(session.state_label(), "cancelling");
        assert_eq!(link.take(), ["stop"]);
        assert!(c1.batch_events.is_empty());

        tx.send(EngineEvent::Line(parse_line("bestmove e7e5")))
            .expect("bestmove");
        let c2 = session.drain(&mut cache);
        assert!(!session.is_batch_active());
        assert_eq!(session.state_label(), "idle");
        assert!(c2.batch_events.iter().any(|e| matches!(
            e,
            BatchEvent::Finished(BatchOutcome::Cancelled {
                completed: 1,
                total: 3,
            })
        )));
    }

    #[test]
    fn crash_includes_recent_stderr_detail_and_io_logs_drain_cleanly() {
        let (mut session, _link, tx) = session();
        let mut cache = AnalysisCache::new();
        tx.send(EngineEvent::IoLog(UciLogEntry {
            direction: luft_engine::UciLogDirection::ToEngine,
            line: "uci".to_owned(),
        }))
        .expect("log");
        tx.send(EngineEvent::Stderr(
            "Could not open weights file".to_owned(),
        ))
        .expect("stderr");
        tx.send(EngineEvent::Crashed {
            exit_code: Some(1),
            restarting: false,
        })
        .expect("crash");

        let report = session.drain(&mut cache);
        assert_eq!(report.io_logs.len(), 1);
        assert_eq!(report.io_logs[0].line, "uci");
        assert_eq!(
            session.failure(),
            Some("Stockfish crashed (exit 1): Could not open weights file")
        );
    }

    #[test]
    fn session_isolates_searchmoves_and_threat_results_from_normal_cache() {
        let (mut session, link, tx) = session();
        let mut cache = AnalysisCache::new();
        let tree = GameTree::new();
        let root = tree.root();

        tx.send(EngineEvent::Ready {
            identity: identity(),
            restarts: 0,
        })
        .expect("ready");
        session.drain(&mut cache);
        let _ = link.take();

        // 1. Normal search populates cache.get(root).
        let normal_req =
            SearchRequest::for_node(&tree, root, SearchLimit::Infinite).expect("normal");
        session.set_desired(normal_req, &mut cache);
        assert_eq!(link.take(), ["position startpos", "go infinite"]);
        tx.send(EngineEvent::Line(parse_line(
            "info depth 15 multipv 1 score cp 35 pv e2e4 e7e5",
        )))
        .expect("normal info");
        session.drain(&mut cache);
        let normal_before = cache.get(root).expect("normal cached").clone();
        assert_eq!(
            normal_before.best_line().map(|l| l.first_move.as_str()),
            Some("e2e4")
        );

        // 2. Switch to restricted search (`searchmoves c2c4`): normal cache stays intact.
        let rest_req =
            SearchRequest::for_node_with_searchmoves(&tree, root, SearchLimit::Infinite, ["c2c4"])
                .expect("valid");
        session.set_desired(rest_req, &mut cache);
        assert_eq!(link.take(), ["stop"]);
        tx.send(EngineEvent::Line(parse_line("bestmove e2e4")))
            .expect("stop normal");
        tx.send(EngineEvent::Line(parse_line(
            "info depth 12 multipv 1 score cp 10 pv c2c4 e7e5",
        )))
        .expect("restricted info");
        let r_rest = session.drain(&mut cache);
        assert!(r_rest.analysis_changed);
        assert_eq!(
            link.take(),
            ["position startpos", "go infinite searchmoves c2c4"]
        );
        // Normal cache lines untouched (only running flipped to false).
        assert_eq!(
            cache.get(root).and_then(|a| a.best_line()),
            normal_before.best_line()
        );
        assert_eq!(
            cache
                .restricted(root)
                .and_then(|a| a.best_line())
                .map(|l| l.first_move.as_str()),
            Some("c2c4")
        );

        // 3. Switch to threat search: sends null-move FEN, converts Black POV -> White POV,
        //    leaves normal cache untouched.
        let threat_req =
            SearchRequest::for_threat(&tree, root, SearchLimit::Infinite).expect("threat");
        session.set_desired(threat_req, &mut cache);
        assert_eq!(link.take(), ["stop"]);
        tx.send(EngineEvent::Line(parse_line("bestmove c2c4")))
            .expect("stop restricted");
        tx.send(EngineEvent::Line(parse_line(
            "info depth 10 multipv 1 score cp 40 pv e7e5 g1f3",
        )))
        .expect("threat info");
        let r_threat = session.drain(&mut cache);
        assert!(r_threat.analysis_changed);
        assert_eq!(
            link.take(),
            [
                "position fen rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR b KQkq - 0 1",
                "go infinite"
            ]
        );
        assert_eq!(
            cache.get(root).and_then(|a| a.best_line()),
            normal_before.best_line()
        );
        let threat_line = cache
            .threat(root)
            .and_then(|a| a.best_line())
            .expect("threat line");
        assert_eq!(threat_line.first_move, "e7e5");
        assert_eq!(
            threat_line.best_eval().and_then(|e| e.score),
            Some(luft_core::Score::Cp(-40))
        );
    }

    /// Live check of the whole pipeline (opt-in via `--ignored`; `LUFT_TEST_STOCKFISH`).
    #[test]
    #[ignore = "requires a local Stockfish binary"]
    fn live_stockfish_follows_navigation_without_stale_lines() {
        use std::time::{Duration, Instant};

        let path =
            std::env::var("LUFT_TEST_STOCKFISH").unwrap_or_else(|_| "/usr/bin/stockfish".into());
        let profile = EngineProfile {
            id: "sf".to_owned(),
            path: path.into(),
            ..EngineProfile::default()
        };
        let mut session = EngineSession::spawn(&profile).expect("spawn");
        let mut cache = AnalysisCache::new();
        let mut tree = GameTree::new();
        let e4 = tree.add_uci_move(tree.root(), "e2e4").expect("e4");
        let pump = |session: &mut EngineSession, cache: &mut AnalysisCache, ms: u64| {
            let until = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < until {
                let report = session.drain(cache);
                assert!(report.errors.is_empty(), "{:?}", report.errors);
                std::thread::sleep(Duration::from_millis(20));
            }
        };

        for node in [tree.root(), e4, tree.root(), e4] {
            let request = SearchRequest::for_node(&tree, node, SearchLimit::Infinite)
                .expect("valid")
                .expect("searchable");
            session.set_desired(Some(request), &mut cache);
            pump(&mut session, &mut cache, 400);
            let analysis = cache.get(node).expect("analysed");
            let best = analysis.best_line().expect("a line");
            let position = tree.node(node).expect("node").position();
            // Every move of the PV must be legal in this node's position: no stale lines.
            assert_eq!(
                crate::analysis::format_san_line(position, &best.pv, usize::MAX)
                    .split_whitespace()
                    .filter(|t| !t.ends_with('.'))
                    .count(),
                best.pv.len(),
                "PV {:?} does not belong to node {node}",
                best.pv
            );
            assert!(analysis.depth.unwrap_or(0) >= 8, "{analysis:?}");
        }
        session.set_desired(None, &mut cache);
        pump(&mut session, &mut cache, 200);
        assert_eq!(session.state(), SearchState::Idle);
    }
}
