//! UCI engine process manager.
//!
//! [`EngineProcess::spawn`] starts a worker thread that owns the engine child process, with
//! separate stdout/stderr reader threads so pipes never block. The worker performs the
//! `uci` / `setoption` / `isready` handshake, forwards parsed output as [`EngineEvent`]s over an
//! `mpsc` channel, restarts crashed engines (bounded), and shuts down with `stop` + `quit`,
//! killing the process if it has not exited after [`DEFAULT_QUIT_TIMEOUT`].
//!
//! The owner (UI thread) never blocks: commands are queued on a channel and events are drained
//! with `try_recv`, prompted by the optional [`EngineWaker`] instead of polling. Raw UCI traffic is logged at `debug` level.

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use luft_core::{EngineKind, detect_engine_kind};
use thiserror::Error;

use crate::parse::{EngineLine, UciOption, parse_line};
use crate::wake::{EngineWaker, EventSender, WakeEvent, WakePriority};

/// Time to wait for the engine to exit after `quit` before killing it.
pub const DEFAULT_QUIT_TIMEOUT: Duration = Duration::from_secs(2);
/// Time allowed for each handshake step (`uci` -> `uciok`, `isready` -> `readyok`).
pub const DEFAULT_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
/// Automatic restarts allowed after crashes before giving up (manual restart resets it).
pub const DEFAULT_MAX_AUTO_RESTARTS: u32 = 2;
/// Uptime after `readyok` after which earlier crashes no longer count towards the limit.
pub const CRASH_COUNTER_RESET: Duration = Duration::from_secs(60);
/// Longest wait for stderr to close once stdout has. Normally both close together at exit; the
/// limit matters only if a helper process of the engine keeps stderr open.
const STDERR_DRAIN_TIMEOUT: Duration = Duration::from_millis(500);
/// Lc0 command-line flag exposing hidden options such as `VerboseMoveStats`.
pub const SHOW_HIDDEN_FLAG: &str = "--show-hidden";

/// How to launch and configure one engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// `setoption` pairs sent after `uciok`; an empty value sends a button press.
    /// Options the engine does not advertise are skipped (see [`EngineIdentity::skipped_options`]).
    pub options: Vec<(String, String)>,
    /// Forced engine kind, or `None` to detect it from `id name`.
    pub kind_override: Option<EngineKind>,
    /// Emit raw [`EngineEvent::IoLog`] lines for the in-app engine I/O debug viewer.
    pub io_logging: bool,
    pub quit_timeout: Duration,
    pub handshake_timeout: Duration,
    pub max_auto_restarts: u32,
}

impl EngineSpec {
    #[must_use]
    pub fn new(program: impl Into<PathBuf>, args: Vec<String>) -> Self {
        Self {
            program: program.into(),
            args,
            options: Vec::new(),
            kind_override: None,
            io_logging: false,
            quit_timeout: DEFAULT_QUIT_TIMEOUT,
            handshake_timeout: DEFAULT_HANDSHAKE_TIMEOUT,
            max_auto_restarts: DEFAULT_MAX_AUTO_RESTARTS,
        }
    }
}

/// Direction of a raw UCI traffic line captured for the engine I/O debug viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UciLogDirection {
    /// Command sent from Luft to the engine (`>>`).
    ToEngine,
    /// Line received from engine stdout (`<<`).
    FromEngine,
    /// Non-empty line received from engine stderr (`stderr`).
    Stderr,
    /// Process lifecycle note (spawn, relaunch, crash, timeout, shutdown).
    System,
}

/// One raw UCI traffic line emitted when engine I/O logging is enabled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UciLogEntry {
    pub direction: UciLogDirection,
    pub line: String,
}

/// What the engine reported about itself during the handshake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineIdentity {
    pub pid: u32,
    pub name: Option<String>,
    pub author: Option<String>,
    pub kind: EngineKind,
    pub options: Vec<UciOption>,
    /// Whether the process was launched with [`SHOW_HIDDEN_FLAG`].
    pub show_hidden: bool,
    /// Requested options the engine does not advertise (not sent).
    pub skipped_options: Vec<String>,
}

impl EngineIdentity {
    /// Advertised option with `name` (case-insensitive), if any.
    #[must_use]
    pub fn option(&self, name: &str) -> Option<&UciOption> {
        self.options
            .iter()
            .find(|o| o.name.eq_ignore_ascii_case(name))
    }
}

/// Outcome of stopping an engine process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShutdownReport {
    /// The process exited on its own (no kill needed).
    pub clean: bool,
    pub exit_code: Option<i32>,
    pub elapsed: Duration,
}

/// Errors from the engine process manager.
#[derive(Debug, Error)]
pub enum EngineError {
    #[error("failed to start engine worker thread: {0}")]
    WorkerThread(#[source] std::io::Error),
    #[error(
        "could not start engine `{program}`: {}",
        format_spawn_io_error(source)
    )]
    Spawn {
        program: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("engine {0} pipe unavailable")]
    Pipe(&'static str),
    #[error("failed to send `{command}` to engine: {source}")]
    Write {
        command: String,
        #[source]
        source: std::io::Error,
    },
    #[error("{}", format_handshake_timeout(command, *timeout))]
    HandshakeTimeout {
        command: &'static str,
        timeout: Duration,
    },
    #[error("{}", format_exited_before_uciok(stderr.as_deref()))]
    ExitedBeforeUciOk { stderr: Option<String> },
    #[error("engine worker has stopped")]
    WorkerGone,
}

fn format_spawn_io_error(err: &std::io::Error) -> String {
    match err.kind() {
        ErrorKind::NotFound => "executable not found (check path in Preferences → Engines)".into(),
        ErrorKind::PermissionDenied => {
            "permission denied (make sure the file is executable)".into()
        }
        ErrorKind::IsADirectory => "path points to a folder, not an engine executable".into(),
        _ => err.to_string(),
    }
}

fn format_handshake_timeout(command: &'static str, timeout: Duration) -> String {
    let secs = timeout.as_secs_f32();
    match command {
        "uci" => format!(
            "engine did not answer `uci` within {secs} s — check that it is a valid UCI engine"
        ),
        "isready" => format!(
            "engine did not answer `isready` within {secs} s — large weights or hash tables may be stalling startup"
        ),
        _ => format!("engine did not answer `{command}` within {secs} s"),
    }
}

fn format_exited_before_uciok(stderr: Option<&str>) -> String {
    match stderr.map(str::trim).filter(|s| !s.is_empty()) {
        Some(detail) => format!("engine exited before answering `uciok`: {detail}"),
        None => "engine exited before answering `uciok`".to_owned(),
    }
}

/// Events delivered to the owner of an [`EngineProcess`].
#[derive(Debug)]
pub enum EngineEvent {
    /// Handshake finished (`readyok`); `restarts` counts restarts before this one.
    Ready {
        identity: EngineIdentity,
        restarts: u32,
    },
    /// Any engine stdout line not consumed by the handshake (info, bestmove, ...).
    Line(EngineLine),
    /// A non-empty engine stderr line.
    Stderr(String),
    /// Raw UCI traffic or lifecycle note emitted only while I/O logging is enabled.
    IoLog(UciLogEntry),
    /// The engine exited unexpectedly; `restarting` says whether a restart is under way.
    Crashed {
        exit_code: Option<i32>,
        restarting: bool,
    },
    /// Startup or handshake failure; the engine is not running afterwards.
    Error(EngineError),
    /// Final event after [`EngineProcess::shutdown`].
    Exited(ShutdownReport),
}

impl WakeEvent for EngineEvent {
    fn wake_priority(&self) -> WakePriority {
        match self {
            // The next `go` waits for the owner's answer to these.
            Self::Ready { .. }
            | Self::Line(EngineLine::BestMove { .. })
            | Self::Crashed { .. }
            | Self::Error(_)
            | Self::Exited(_) => WakePriority::Urgent,
            Self::Line(_) | Self::Stderr(_) | Self::IoLog(_) => WakePriority::Routine,
        }
    }
}

enum ControlCommand {
    Send(String),
    Restart,
    Shutdown,
}

enum WorkerMsg {
    Control(ControlCommand),
    Stdout { generation: u64, line: String },
    StdoutEof { generation: u64 },
    Stderr { generation: u64, line: String },
}

/// Handle to an engine worker thread. Dropping it shuts the engine down.
pub struct EngineProcess {
    tx: Sender<WorkerMsg>,
    io_logging: Arc<AtomicBool>,
    worker: Option<JoinHandle<ShutdownReport>>,
}

impl EngineProcess {
    /// Starts the worker thread, which spawns the engine and runs the handshake.
    /// Never blocks on the engine; failures arrive as [`EngineEvent::Error`].
    pub fn spawn(spec: EngineSpec) -> Result<(Self, Receiver<EngineEvent>), EngineError> {
        Self::spawn_with_waker(spec, None)
    }

    /// Like [`Self::spawn`], poking `waker` whenever events are waiting on the receiver.
    pub fn spawn_with_waker(
        spec: EngineSpec,
        waker: Option<EngineWaker>,
    ) -> Result<(Self, Receiver<EngineEvent>), EngineError> {
        let (event_tx, event_rx) = mpsc::channel();
        let event_tx = EventSender::new(event_tx, waker);
        let (tx, rx) = mpsc::channel();
        let io_logging = Arc::new(AtomicBool::new(spec.io_logging));
        let worker_io_logging = Arc::clone(&io_logging);
        let worker_tx = tx.clone();
        let worker = thread::Builder::new()
            .name("luft-engine".into())
            .spawn(move || Worker::new(spec, worker_tx, event_tx, worker_io_logging).run(&rx))
            .map_err(EngineError::WorkerThread)?;
        Ok((
            Self {
                tx,
                io_logging,
                worker: Some(worker),
            },
            event_rx,
        ))
    }

    /// Enables or disables raw [`EngineEvent::IoLog`] capture on the live worker thread.
    pub fn set_io_logging(&self, enabled: bool) {
        self.io_logging.store(enabled, Ordering::Relaxed);
    }

    /// Whether raw [`EngineEvent::IoLog`] capture is currently enabled.
    #[must_use]
    pub fn io_logging(&self) -> bool {
        self.io_logging.load(Ordering::Relaxed)
    }

    /// Sends a raw UCI command. Commands sent before `readyok` are queued until then.
    pub fn send_line(&self, line: impl Into<String>) -> Result<(), EngineError> {
        self.control(ControlCommand::Send(line.into()))
    }

    /// Sends `setoption name <name> [value <value>]` (see [`setoption_command`]).
    pub fn set_option(&self, name: &str, value: &str) -> Result<(), EngineError> {
        self.send_line(setoption_command(name, value))
    }

    /// Stops the current process (if any) and starts a fresh one, resetting the crash counter.
    pub fn restart(&self) -> Result<(), EngineError> {
        self.control(ControlCommand::Restart)
    }

    /// Quits the engine (`stop`, `quit`, kill after the quit timeout) and joins the worker.
    pub fn shutdown(mut self) -> ShutdownReport {
        self.shutdown_inner()
    }

    fn control(&self, command: ControlCommand) -> Result<(), EngineError> {
        self.tx
            .send(WorkerMsg::Control(command))
            .map_err(|_| EngineError::WorkerGone)
    }

    fn shutdown_inner(&mut self) -> ShutdownReport {
        let _ = self.tx.send(WorkerMsg::Control(ControlCommand::Shutdown));
        let fallback = ShutdownReport {
            clean: false,
            exit_code: None,
            elapsed: Duration::ZERO,
        };
        self.worker
            .take()
            .map_or(fallback, |worker| worker.join().unwrap_or(fallback))
    }
}

impl Drop for EngineProcess {
    fn drop(&mut self) {
        if self.worker.is_some() {
            let _ = self.shutdown_inner();
        }
    }
}

/// Probes an engine binary with a quick `uci` -> `uciok` handshake (no `isready`) and shuts it
/// down cleanly, returning its [`EngineIdentity`] and advertised [`UciOption`]s.
///
/// If Lc0 is detected by binary filename or `id name`, automatically launches (or relaunches once)
/// with [`SHOW_HIDDEN_FLAG`] so hidden options such as `VerboseMoveStats` are discovered.
///
/// Blocking: call from a background thread, never on the UI thread.
pub fn probe_engine(spec: &EngineSpec) -> Result<EngineIdentity, EngineError> {
    let mut show_hidden =
        spec.args.iter().any(|a| a == SHOW_HIDDEN_FLAG) || program_looks_like_lc0(&spec.program);
    let identity = probe_once(spec, show_hidden)?;
    if !show_hidden && identity.name.as_deref().is_some_and(is_lc0_name) {
        log::debug!("Lc0 detected during probe; re-probing with {SHOW_HIDDEN_FLAG}");
        show_hidden = true;
        return probe_once(spec, show_hidden);
    }
    Ok(identity)
}

fn probe_once(spec: &EngineSpec, show_hidden: bool) -> Result<EngineIdentity, EngineError> {
    let mut args = spec.args.clone();
    if show_hidden && !args.iter().any(|a| a == SHOW_HIDDEN_FLAG) {
        args.push(SHOW_HIDDEN_FLAG.to_owned());
    }
    log::debug!(
        "probing engine `{}` with args {args:?}",
        spec.program.display()
    );
    let mut child = spawn_engine(&spec.program, &args)?;
    let pid = child.id();
    let (Some(mut stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(EngineError::Pipe("stdio"));
    };

    let (tx, rx) = mpsc::channel();
    let readers = spawn_readers(stdout, stderr, &tx, 0);
    drop(tx);

    if let Err(err) = write_line(&mut stdin, "uci") {
        // The process already died; the stdout EOF below reports it together with its stderr.
        log::debug!("{err}");
    }

    let deadline = Instant::now() + spec.handshake_timeout;
    let mut name = None;
    let mut author = None;
    let mut options = Vec::new();
    let mut last_stderr: Option<String> = None;
    let result = loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(remaining) {
            Ok(WorkerMsg::Stdout { line, .. }) => {
                log::debug!("uci probe << {line}");
                match parse_line(&line) {
                    EngineLine::IdName(n) => name = Some(n),
                    EngineLine::IdAuthor(a) => author = Some(a),
                    EngineLine::Option(opt) => options.push(opt),
                    EngineLine::UciOk => {
                        break Ok(EngineIdentity {
                            pid,
                            name: name.clone(),
                            author: author.clone(),
                            kind: detect_engine_kind(
                                name.as_deref().unwrap_or_default(),
                                spec.kind_override,
                            ),
                            options,
                            show_hidden,
                            skipped_options: Vec::new(),
                        });
                    }
                    _ => {}
                }
            }
            Ok(WorkerMsg::Stderr { line, .. }) => {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    log::debug!("uci probe stderr << {trimmed}");
                    last_stderr = Some(trimmed.to_owned());
                }
            }
            Ok(WorkerMsg::StdoutEof { .. }) | Err(RecvTimeoutError::Disconnected) => {
                break Err(EngineError::ExitedBeforeUciOk {
                    stderr: last_stderr,
                });
            }
            Err(RecvTimeoutError::Timeout) => {
                break Err(EngineError::HandshakeTimeout {
                    command: "uci",
                    timeout: spec.handshake_timeout,
                });
            }
            Ok(WorkerMsg::Control(_)) => {}
        }
    };

    terminate(child, Some(stdin), readers, spec.quit_timeout);
    result
}

/// Starts the engine with stdin, stdout, and stderr piped to Luft.
fn spawn_engine(program: &Path, args: &[String]) -> Result<Child, EngineError> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Engines are console programs, and Luft has no console they could share: Windows would open
    // a console window for each of them.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.spawn().map_err(|source| EngineError::Spawn {
        program: program.to_owned(),
        source,
    })
}

/// Formats a `setoption` command; an empty `value` presses a button option.
#[must_use]
pub fn setoption_command(name: &str, value: &str) -> String {
    if value.is_empty() {
        format!("setoption name {name}")
    } else {
        format!("setoption name {name} value {value}")
    }
}

/// Whether `name` (an `id name` or program file name) identifies Lc0, which accepts
/// [`SHOW_HIDDEN_FLAG`].
#[must_use]
pub fn is_lc0_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("lc0") || name.contains("leela")
}

fn program_looks_like_lc0(program: &Path) -> bool {
    program
        .file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(is_lc0_name)
}

// ---------------------------------------------------------------------------------------------
// Worker

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    WaitUciOk,
    WaitReadyOk,
    Ready,
}

/// One running engine process.
struct Session {
    generation: u64,
    child: Child,
    stdin: ChildStdin,
    readers: Vec<JoinHandle<()>>,
    phase: Phase,
    deadline: Instant,
    ready_at: Option<Instant>,
    name: Option<String>,
    author: Option<String>,
    options: Vec<UciOption>,
}

enum Flow {
    Continue,
    Stop(ShutdownReport),
}

struct Worker {
    spec: EngineSpec,
    tx: Sender<WorkerMsg>,
    events: EventSender<EngineEvent>,
    io_logging: Arc<AtomicBool>,
    generation: u64,
    show_hidden: bool,
    crashes: u32,
    restarts: u32,
    pending: Vec<String>,
    /// Options skipped at `uciok`, reported in the following `Ready` event.
    skipped_cache: Vec<String>,
    session: Option<Session>,
}

impl Worker {
    fn new(
        spec: EngineSpec,
        tx: Sender<WorkerMsg>,
        events: EventSender<EngineEvent>,
        io_logging: Arc<AtomicBool>,
    ) -> Self {
        let show_hidden = spec.args.iter().any(|a| a == SHOW_HIDDEN_FLAG)
            || program_looks_like_lc0(&spec.program);
        Self {
            spec,
            tx,
            events,
            io_logging,
            generation: 0,
            show_hidden,
            crashes: 0,
            restarts: 0,
            pending: Vec::new(),
            skipped_cache: Vec::new(),
            session: None,
        }
    }

    fn emit(&self, event: EngineEvent) {
        self.events.send(event);
    }

    fn emit_log(&self, direction: UciLogDirection, line: impl Into<String>) {
        if self.io_logging.load(Ordering::Relaxed) {
            self.emit(EngineEvent::IoLog(UciLogEntry {
                direction,
                line: line.into(),
            }));
        }
    }

    fn write_logged(&self, stdin: &mut ChildStdin, line: &str) -> Result<(), EngineError> {
        write_line(stdin, line)?;
        self.emit_log(UciLogDirection::ToEngine, line);
        Ok(())
    }

    fn run(mut self, rx: &Receiver<WorkerMsg>) -> ShutdownReport {
        self.start_session();
        loop {
            let deadline = self
                .session
                .as_ref()
                .filter(|s| s.phase != Phase::Ready)
                .map(|s| s.deadline);
            let msg = match deadline {
                Some(deadline) => {
                    match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                        Ok(msg) => msg,
                        Err(RecvTimeoutError::Timeout) => {
                            self.handshake_timed_out();
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => return self.shutdown(),
                    }
                }
                None => match rx.recv() {
                    Ok(msg) => msg,
                    Err(_) => return self.shutdown(),
                },
            };
            if let Flow::Stop(report) = self.handle(msg) {
                return report;
            }
        }
    }

    fn handle(&mut self, msg: WorkerMsg) -> Flow {
        let current = self.session.as_ref().map(|s| s.generation);
        match msg {
            WorkerMsg::Control(ControlCommand::Shutdown) => return Flow::Stop(self.shutdown()),
            WorkerMsg::Control(ControlCommand::Restart) => {
                self.stop_session();
                self.crashes = 0;
                self.restarts += 1;
                self.pending.clear();
                self.start_session();
            }
            WorkerMsg::Control(ControlCommand::Send(line)) => self.send_command(line),
            WorkerMsg::Stdout { generation, line } if Some(generation) == current => {
                log::debug!("uci << {line}");
                self.emit_log(UciLogDirection::FromEngine, line.as_str());
                self.handle_stdout(&line);
            }
            WorkerMsg::Stderr { generation, line } if Some(generation) == current => {
                log::debug!("uci stderr << {line}");
                if !line.trim().is_empty() {
                    self.emit_log(UciLogDirection::Stderr, line.as_str());
                    self.emit(EngineEvent::Stderr(line));
                }
            }
            WorkerMsg::StdoutEof { generation } if Some(generation) == current => {
                self.handle_crash();
            }
            // Output from a previous generation's process.
            WorkerMsg::Stdout { .. } | WorkerMsg::Stderr { .. } | WorkerMsg::StdoutEof { .. } => {}
        }
        Flow::Continue
    }

    fn send_command(&mut self, line: String) {
        let line = line.replace(['\r', '\n'], " ");
        match self.session.as_mut() {
            Some(session) if session.phase == Phase::Ready => {
                if let Err(err) = write_line(&mut session.stdin, &line) {
                    // A broken pipe means the process died; the stdout EOF triggers crash handling.
                    log::warn!("{err}");
                } else {
                    self.emit_log(UciLogDirection::ToEngine, line);
                }
            }
            Some(_) => self.pending.push(line),
            None => log::warn!("engine not running; dropped `{line}`"),
        }
    }

    fn start_session(&mut self) {
        self.generation += 1;
        match self.spawn_session() {
            Ok(session) => self.session = Some(session),
            Err(err) => {
                self.session = None;
                self.emit(EngineEvent::Error(err));
            }
        }
    }

    fn spawn_session(&self) -> Result<Session, EngineError> {
        let mut args = self.spec.args.clone();
        if self.show_hidden && !args.iter().any(|a| a == SHOW_HIDDEN_FLAG) {
            args.push(SHOW_HIDDEN_FLAG.to_owned());
        }
        log::debug!(
            "spawning engine `{}` with args {args:?}",
            self.spec.program.display()
        );
        if self.io_logging.load(Ordering::Relaxed) {
            let cmd = if args.is_empty() {
                format!("spawning {}", self.spec.program.display())
            } else {
                format!(
                    "spawning {} {}",
                    self.spec.program.display(),
                    args.join(" ")
                )
            };
            self.emit_log(UciLogDirection::System, cmd);
        }
        let mut child = spawn_engine(&self.spec.program, &args)?;

        let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let (Some(mut stdin), Some(stdout), Some(stderr)) = pipes else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(EngineError::Pipe("stdio"));
        };

        let generation = self.generation;
        let readers = spawn_readers(stdout, stderr, &self.tx, generation);

        let session_deadline = Instant::now() + self.spec.handshake_timeout;
        if let Err(err) = self.write_logged(&mut stdin, "uci") {
            // The process already died; the stdout EOF triggers crash handling with its stderr.
            log::warn!("{err}");
        }
        Ok(Session {
            generation,
            child,
            stdin,
            readers,
            phase: Phase::WaitUciOk,
            deadline: session_deadline,
            ready_at: None,
            name: None,
            author: None,
            options: Vec::new(),
        })
    }

    /// Stops the current session (if any) without emitting events.
    fn stop_session(&mut self) -> Option<ShutdownReport> {
        let session = self.session.take()?;
        Some(terminate(
            session.child,
            Some(session.stdin),
            session.readers,
            self.spec.quit_timeout,
        ))
    }

    fn shutdown(&mut self) -> ShutdownReport {
        let report = self.stop_session().unwrap_or(ShutdownReport {
            clean: true,
            exit_code: None,
            elapsed: Duration::ZERO,
        });
        self.emit(EngineEvent::Exited(report));
        report
    }

    fn handshake_timed_out(&mut self) {
        let command = match self.session.as_ref().map(|s| s.phase) {
            Some(Phase::WaitReadyOk) => "isready",
            _ => "uci",
        };
        self.stop_session();
        self.pending.clear();
        self.emit_log(
            UciLogDirection::System,
            format!(
                "handshake timed out waiting for `{command}` ({} s)",
                self.spec.handshake_timeout.as_secs_f32()
            ),
        );
        self.emit(EngineEvent::Error(EngineError::HandshakeTimeout {
            command,
            timeout: self.spec.handshake_timeout,
        }));
    }

    fn handle_crash(&mut self) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let was_ready = session.phase == Phase::Ready;
        if session
            .ready_at
            .is_some_and(|t| t.elapsed() >= CRASH_COUNTER_RESET)
        {
            self.crashes = 0;
        }
        let report = self.stop_session();
        self.pending.clear();
        let restarting = was_ready && self.crashes < self.spec.max_auto_restarts;
        log::warn!(
            "engine exited unexpectedly (code {:?}); restarting: {restarting}",
            report.and_then(|r| r.exit_code)
        );
        self.emit_log(
            UciLogDirection::System,
            format!(
                "engine exited unexpectedly (code {:?}){}",
                report.and_then(|r| r.exit_code),
                if restarting { "; restarting" } else { "" }
            ),
        );
        self.emit(EngineEvent::Crashed {
            exit_code: report.and_then(|r| r.exit_code),
            restarting,
        });
        if restarting {
            self.crashes += 1;
            self.restarts += 1;
            self.start_session();
        }
    }

    fn handle_stdout(&mut self, line: &str) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let parsed = parse_line(line);
        match (session.phase, parsed) {
            (Phase::WaitUciOk, EngineLine::IdName(name)) => session.name = Some(name),
            (Phase::WaitUciOk, EngineLine::IdAuthor(author)) => session.author = Some(author),
            (Phase::WaitUciOk, EngineLine::Option(option)) => session.options.push(option),
            (Phase::WaitUciOk, EngineLine::UciOk) => self.on_uciok(),
            (Phase::WaitReadyOk, EngineLine::ReadyOk) => self.on_readyok(),
            (_, other) => self.emit(EngineEvent::Line(other)),
        }
    }

    fn on_uciok(&mut self) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let lc0 = session.name.as_deref().is_some_and(is_lc0_name);
        if lc0 && !self.show_hidden {
            // Relaunch once with `--show-hidden` so `VerboseMoveStats` etc. are available.
            log::debug!("Lc0 detected from `id name`; relaunching with {SHOW_HIDDEN_FLAG}");
            self.emit_log(
                UciLogDirection::System,
                format!("Lc0 detected; relaunching with {SHOW_HIDDEN_FLAG}"),
            );
            self.show_hidden = true;
            self.stop_session();
            self.start_session();
            return;
        }

        let mut commands = Vec::new();
        let mut skipped = Vec::new();
        for (name, value) in &self.spec.options {
            match session
                .options
                .iter()
                .find(|o| o.name.eq_ignore_ascii_case(name))
            {
                Some(option) => commands.push(setoption_command(&option.name, value)),
                None => {
                    log::warn!("engine does not advertise option `{name}`; skipped");
                    skipped.push(name.clone());
                }
            }
        }
        commands.push("isready".to_owned());
        let io_logging = self.io_logging.load(Ordering::Relaxed);
        let mut sent_for_log = Vec::new();
        for command in &commands {
            if let Err(err) = write_line(&mut session.stdin, command) {
                log::warn!("{err}");
                break;
            }
            if io_logging {
                sent_for_log.push(command.clone());
            }
        }
        session.phase = Phase::WaitReadyOk;
        session.deadline = Instant::now() + self.spec.handshake_timeout;
        self.skipped_cache = skipped;
        for command in sent_for_log {
            self.emit_log(UciLogDirection::ToEngine, command);
        }
    }

    fn on_readyok(&mut self) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        session.phase = Phase::Ready;
        session.ready_at = Some(Instant::now());
        let identity = EngineIdentity {
            pid: session.child.id(),
            name: session.name.clone(),
            author: session.author.clone(),
            kind: detect_engine_kind(
                session.name.as_deref().unwrap_or_default(),
                self.spec.kind_override,
            ),
            options: session.options.clone(),
            show_hidden: self.show_hidden,
            skipped_options: std::mem::take(&mut self.skipped_cache),
        };
        let io_logging = self.io_logging.load(Ordering::Relaxed);
        let mut sent_for_log = Vec::new();
        for line in std::mem::take(&mut self.pending) {
            if let Err(err) = write_line(&mut session.stdin, &line) {
                log::warn!("{err}");
                break;
            }
            if io_logging {
                sent_for_log.push(line);
            }
        }
        for line in sent_for_log {
            self.emit_log(UciLogDirection::ToEngine, line);
        }
        self.emit(EngineEvent::Ready {
            identity,
            restarts: self.restarts,
        });
    }
}

fn write_line(stdin: &mut ChildStdin, line: &str) -> Result<(), EngineError> {
    log::debug!("uci >> {line}");
    writeln!(stdin, "{line}")
        .and_then(|()| stdin.flush())
        .map_err(|source| EngineError::Write {
            command: line.to_owned(),
            source,
        })
}

/// Starts the stdout and stderr reader threads of one engine process.
///
/// [`WorkerMsg::StdoutEof`] is held back until stderr has closed too (at most
/// [`STDERR_DRAIN_TIMEOUT`]), so an exit is reported after the engine's last stderr lines.
fn spawn_readers(
    stdout: ChildStdout,
    stderr: ChildStderr,
    tx: &Sender<WorkerMsg>,
    generation: u64,
) -> Vec<JoinHandle<()>> {
    // Never carries a value: it disconnects when the stderr reader ends (or failed to start).
    let (stderr_open, stderr_closed) = mpsc::channel::<()>();
    let stderr_tx = tx.clone();
    let stderr_reader = spawn_named("luft-engine-stderr", move || {
        let _stderr_open = stderr_open;
        read_lines(stderr, |line| {
            stderr_tx
                .send(WorkerMsg::Stderr { generation, line })
                .is_ok()
        });
    });
    let stdout_tx = tx.clone();
    let stdout_reader = spawn_named("luft-engine-stdout", move || {
        let receiver_alive = read_lines(stdout, |line| {
            stdout_tx
                .send(WorkerMsg::Stdout { generation, line })
                .is_ok()
        });
        if receiver_alive {
            let _ = stderr_closed.recv_timeout(STDERR_DRAIN_TIMEOUT);
            let _ = stdout_tx.send(WorkerMsg::StdoutEof { generation });
        }
    });
    stdout_reader.into_iter().chain(stderr_reader).collect()
}

/// Passes each line to `send` until EOF (`true`) or until `send` returns `false` (`false`).
fn read_lines(pipe: impl Read, mut send: impl FnMut(String) -> bool) -> bool {
    let mut reader = BufReader::new(pipe);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => return true,
            Ok(_) => {
                let line = String::from_utf8_lossy(&buf)
                    .trim_end_matches(['\r', '\n'])
                    .to_owned();
                if !send(line) {
                    return false;
                }
            }
            Err(err) => {
                log::debug!("engine pipe read error: {err}");
                return true;
            }
        }
    }
}

fn spawn_named(name: &str, body: impl FnOnce() + Send + 'static) -> Option<JoinHandle<()>> {
    match thread::Builder::new().name(name.into()).spawn(body) {
        Ok(handle) => Some(handle),
        Err(err) => {
            log::warn!("failed to spawn {name} reader thread: {err}");
            None
        }
    }
}

/// Sends `stop` + `quit`, closes stdin, waits up to `quit_timeout`, then kills.
fn terminate(
    mut child: Child,
    stdin: Option<ChildStdin>,
    readers: Vec<JoinHandle<()>>,
    quit_timeout: Duration,
) -> ShutdownReport {
    let start = Instant::now();
    if let Some(mut stdin) = stdin {
        // Errors are expected if the process already died.
        let _ = write_line(&mut stdin, "stop");
        let _ = write_line(&mut stdin, "quit");
    }
    let poll = Duration::from_millis(10);
    let (clean, exit_code) = loop {
        match child.try_wait() {
            Ok(Some(status)) => break (true, status.code()),
            Ok(None) if start.elapsed() < quit_timeout => thread::sleep(poll),
            Ok(None) | Err(_) => {
                log::debug!(
                    "engine did not exit within {} ms after `quit`; killing",
                    quit_timeout.as_millis()
                );
                let _ = child.kill();
                break (false, child.wait().ok().and_then(|s| s.code()));
            }
        }
    };
    // After a kill a grandchild may still hold the pipes open: detach readers instead of joining.
    if clean {
        for reader in readers {
            let _ = reader.join();
        }
    }
    ShutdownReport {
        clean,
        exit_code,
        elapsed: start.elapsed(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::parse::Info;

    const WAIT: Duration = Duration::from_secs(5);

    fn next_event(rx: &Receiver<EngineEvent>) -> EngineEvent {
        rx.recv_timeout(WAIT).expect("engine event before timeout")
    }

    /// Collects events until `done` returns true for one of them (inclusive).
    fn collect_until(
        rx: &Receiver<EngineEvent>,
        done: impl Fn(&EngineEvent) -> bool,
    ) -> Vec<EngineEvent> {
        let mut events = Vec::new();
        loop {
            let event = next_event(rx);
            let stop = done(&event);
            events.push(event);
            if stop {
                return events;
            }
        }
    }

    fn is_ready(event: &EngineEvent) -> bool {
        matches!(event, EngineEvent::Ready { .. })
    }

    fn ready(event: EngineEvent) -> (EngineIdentity, u32) {
        match event {
            EngineEvent::Ready { identity, restarts } => (identity, restarts),
            other => panic!("expected Ready, got {other:?}"),
        }
    }

    #[cfg(unix)]
    fn mock_spec(script: &str) -> EngineSpec {
        EngineSpec::new("sh", vec!["-c".into(), script.into()])
    }

    #[cfg(unix)]
    const MOCK_ENGINE: &str = r#"
        while IFS= read -r line; do
            case "$line" in
                uci)
                    printf 'id name MockFish 1\nid author Luft Test\n'
                    printf 'option name Hash type spin default 16 min 1 max 1024\n'
                    printf 'option name Clear Hash type button\n'
                    printf 'uciok\n'
                    ;;
                isready) printf 'mock banner\n' >&2; printf 'readyok\n' ;;
                setoption*) printf 'info string got %s\n' "$line" ;;
                go*) printf 'info depth 1 score cp 25 pv e2e4\nbestmove e2e4\n' ;;
                crash) exit 3 ;;
                quit) exit 0 ;;
            esac
        done
    "#;

    #[test]
    fn formats_setoption_and_detects_lc0_names() {
        assert_eq!(
            setoption_command("Hash", "64"),
            "setoption name Hash value 64"
        );
        assert_eq!(
            setoption_command("Clear Hash", ""),
            "setoption name Clear Hash"
        );
        assert!(is_lc0_name("Lc0 v0.33.0-rc0"));
        assert!(is_lc0_name("Leela Chess Zero"));
        assert!(!is_lc0_name("Ceres 1.0"));
        assert!(!is_lc0_name("Stockfish 19"));
        assert!(program_looks_like_lc0(Path::new(
            "/opt/lc0/build/release/lc0"
        )));
        assert!(program_looks_like_lc0(Path::new("C:/engines/Lc0-cuda.exe")));
        assert!(!program_looks_like_lc0(Path::new("/opt/lc0/stockfish")));
    }

    #[test]
    fn missing_binary_reports_spawn_error() {
        let spec = EngineSpec::new("/nonexistent/luft-missing-engine", Vec::new());
        let (process, rx) = EngineProcess::spawn(spec).expect("worker thread");
        assert!(matches!(
            next_event(&rx),
            EngineEvent::Error(EngineError::Spawn { .. })
        ));
        assert!(process.shutdown().clean);
    }

    #[cfg(unix)]
    #[test]
    fn waker_announces_every_event_and_stays_silent_at_idle() {
        let (wake_tx, wakes) = mpsc::channel();
        let waker = EngineWaker::new(move || {
            let _ = wake_tx.send(());
        });
        let (process, rx) =
            EngineProcess::spawn_with_waker(mock_spec(MOCK_ENGINE), Some(waker.clone()))
                .expect("worker thread");

        // Receives only what a wakeup announced: an unannounced event would time out here.
        let drain_until = |done: &dyn Fn(&EngineEvent) -> bool| loop {
            wakes.recv_timeout(WAIT).expect("wakeup before timeout");
            waker.begin_drain();
            if rx.try_iter().filter(|event| done(event)).count() > 0 {
                break;
            }
        };
        drain_until(&is_ready);

        // `bestmove` gets through even while routine output is held back.
        waker.mute();
        process.send_line("go depth 1").expect("worker alive");
        drain_until(&|e| matches!(e, EngineEvent::Line(EngineLine::BestMove { .. })));
        waker.unmute();

        // An idle engine causes no wakeups at all (the stderr banner may still trickle in).
        while wakes.recv_timeout(Duration::from_millis(100)).is_ok() {
            waker.begin_drain();
            assert!(rx.try_iter().all(|e| matches!(e, EngineEvent::Stderr(_))));
        }
        assert!(wakes.recv_timeout(Duration::from_millis(200)).is_err());
        assert!(process.shutdown().clean);
    }

    #[cfg(unix)]
    #[test]
    fn handshake_sends_advertised_options_and_flushes_queued_commands() {
        let mut spec = mock_spec(MOCK_ENGINE);
        spec.options = vec![
            ("hash".into(), "32".into()),
            ("Clear Hash".into(), String::new()),
            ("Nonexistent".into(), "1".into()),
        ];
        let (process, rx) = EngineProcess::spawn(spec).expect("worker thread");
        // Sent before `readyok`: must be queued, then flushed after the handshake.
        process.send_line("go depth 1").expect("worker alive");

        let mut events = collect_until(&rx, |e| {
            matches!(e, EngineEvent::Line(EngineLine::BestMove { .. }))
        });
        // The banner comes through another pipe, so it may arrive after `bestmove`.
        let is_banner = |e: &EngineEvent| matches!(e, EngineEvent::Stderr(s) if s == "mock banner");
        if !events.iter().any(is_banner) {
            events.extend(collect_until(&rx, is_banner));
        }
        let ready_index = events.iter().position(is_ready).expect("Ready event");
        let lines: Vec<&EngineLine> = events
            .iter()
            .filter_map(|e| match e {
                EngineEvent::Line(line) => Some(line),
                _ => None,
            })
            .collect();
        assert!(lines.contains(&&EngineLine::InfoString(
            "got setoption name Hash value 32".into()
        )));
        assert!(lines.contains(&&EngineLine::InfoString(
            "got setoption name Clear Hash".into()
        )));
        assert!(
            !lines
                .iter()
                .any(|l| matches!(l, EngineLine::InfoString(s) if s.contains("Nonexistent")))
        );
        assert!(
            lines
                .iter()
                .any(|l| matches!(l, EngineLine::Info(Info { depth: Some(1), .. })))
        );

        let (identity, restarts) = ready(events.into_iter().nth(ready_index).expect("ready"));
        assert_eq!(restarts, 0);
        assert_eq!(identity.name.as_deref(), Some("MockFish 1"));
        assert_eq!(identity.author.as_deref(), Some("Luft Test"));
        assert_eq!(identity.kind, EngineKind::AlphaBeta);
        assert_eq!(identity.options.len(), 2);
        assert!(identity.option("clear hash").is_some());
        assert_eq!(identity.skipped_options, vec!["Nonexistent".to_owned()]);
        assert!(!identity.show_hidden);

        let report = process.shutdown();
        assert!(report.clean, "{report:?}");
        assert_eq!(report.exit_code, Some(0));
        let last = rx.try_iter().last();
        assert!(matches!(last, Some(EngineEvent::Exited(r)) if r.clean));
    }

    /// Closes stdout well before the final stderr line, so losing the race is certain.
    #[cfg(unix)]
    const LATE_STDERR_ENGINE: &str =
        "exec 1>&-; sleep 0.1; printf 'missing weights\\n' >&2; exit 1";

    #[cfg(unix)]
    #[test]
    fn crash_event_follows_stderr_written_after_stdout_closed() {
        let (process, rx) =
            EngineProcess::spawn(mock_spec(LATE_STDERR_ENGINE)).expect("worker thread");
        let events = collect_until(&rx, |e| matches!(e, EngineEvent::Crashed { .. }));
        assert!(
            events
                .iter()
                .any(|e| matches!(e, EngineEvent::Stderr(s) if s == "missing weights")),
            "{events:?}"
        );
        assert!(process.shutdown().clean);
    }

    #[cfg(unix)]
    #[test]
    fn probe_error_includes_stderr_written_after_stdout_closed() {
        let result = probe_engine(&mock_spec(LATE_STDERR_ENGINE));
        assert!(
            matches!(
                result,
                Err(EngineError::ExitedBeforeUciOk { stderr: Some(ref msg) })
                    if msg == "missing weights"
            ),
            "{result:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn crashed_engine_restarts_up_to_limit_then_manual_restart() {
        let mut spec = mock_spec(MOCK_ENGINE);
        spec.max_auto_restarts = 1;
        spec.kind_override = Some(EngineKind::Mcts);
        let (process, rx) = EngineProcess::spawn(spec).expect("worker thread");

        let (identity, restarts) = ready(collect_until(&rx, is_ready).pop().expect("ready"));
        assert_eq!(restarts, 0);
        assert_eq!(identity.kind, EngineKind::Mcts);
        let first_pid = identity.pid;

        process.send_line("crash").expect("worker alive");
        let events = collect_until(&rx, is_ready);
        assert!(events.iter().any(|e| matches!(
            e,
            EngineEvent::Crashed {
                exit_code: Some(3),
                restarting: true
            }
        )));
        let (identity, restarts) = ready(events.into_iter().last().expect("ready"));
        assert_eq!(restarts, 1);
        assert_ne!(identity.pid, first_pid);

        // Second crash exceeds the limit: no automatic restart.
        process.send_line("crash").expect("worker alive");
        let events = collect_until(&rx, |e| matches!(e, EngineEvent::Crashed { .. }));
        assert!(matches!(
            events.last(),
            Some(EngineEvent::Crashed {
                restarting: false,
                ..
            })
        ));
        process
            .send_line("go")
            .expect("worker alive (command dropped)");

        process.restart().expect("worker alive");
        let (_, restarts) = ready(collect_until(&rx, is_ready).pop().expect("ready"));
        assert_eq!(restarts, 2);
        assert!(process.shutdown().clean);
    }

    #[cfg(unix)]
    #[test]
    fn lc0_detected_by_name_is_relaunched_with_show_hidden() {
        let script = r#"
            if [ "$0" = "--show-hidden" ]; then hidden=1; else hidden=0; fi
            while IFS= read -r line; do
                case "$line" in
                    uci)
                        printf 'id name Lc0 v0.33 mock\n'
                        if [ "$hidden" = 1 ]; then
                            printf 'option name VerboseMoveStats type check default false\n'
                        fi
                        printf 'uciok\n'
                        ;;
                    isready) printf 'readyok\n' ;;
                    setoption*) printf 'info string got %s\n' "$line" ;;
                    quit) exit 0 ;;
                esac
            done
        "#;
        let mut spec = mock_spec(script);
        spec.options = vec![("VerboseMoveStats".into(), "true".into())];
        let (process, rx) = EngineProcess::spawn(spec).expect("worker thread");

        let events = collect_until(&rx, is_ready);
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, EngineEvent::Crashed { .. } | EngineEvent::Error(_)))
        );
        assert!(events.iter().any(|e| matches!(
            e,
            EngineEvent::Line(EngineLine::InfoString(s))
                if s == "got setoption name VerboseMoveStats value true"
        )));
        let (identity, restarts) = ready(events.into_iter().last().expect("ready"));
        assert_eq!(restarts, 0);
        assert!(identity.show_hidden);
        assert_eq!(identity.kind, EngineKind::Mcts);
        assert!(identity.option("VerboseMoveStats").is_some());
        assert!(identity.skipped_options.is_empty());
        assert!(process.shutdown().clean);
    }

    #[cfg(unix)]
    #[test]
    fn hung_engine_is_killed_after_quit_timeout() {
        let script = r#"
            while IFS= read -r line; do
                case "$line" in
                    uci) printf 'id name Hung\nuciok\n' ;;
                    isready) printf 'readyok\n' ;;
                    quit) exec sleep 30 ;;
                esac
            done
        "#;
        let mut spec = mock_spec(script);
        spec.quit_timeout = Duration::from_millis(150);
        let (process, rx) = EngineProcess::spawn(spec).expect("worker thread");
        collect_until(&rx, is_ready);

        let report = process.shutdown();
        assert!(!report.clean, "hung engine must be killed: {report:?}");
        assert!(report.elapsed >= Duration::from_millis(140));
        assert!(report.elapsed < Duration::from_secs(2));
    }

    #[cfg(unix)]
    #[test]
    fn silent_engine_times_out_during_handshake() {
        let mut spec = mock_spec("while IFS= read -r line; do :; done");
        spec.handshake_timeout = Duration::from_millis(200);
        let (process, rx) = EngineProcess::spawn(spec).expect("worker thread");
        match next_event(&rx) {
            EngineEvent::Error(EngineError::HandshakeTimeout { command, .. }) => {
                assert_eq!(command, "uci");
            }
            other => panic!("expected handshake timeout, got {other:?}"),
        }
        process
            .send_line("go")
            .expect("worker alive (command dropped)");
        assert!(process.shutdown().clean);
    }

    #[cfg(unix)]
    #[test]
    fn probe_engine_discovers_options_and_relaunches_lc0_with_show_hidden() {
        let spec = mock_spec(MOCK_ENGINE);
        let identity = probe_engine(&spec).expect("probe succeeds");
        assert_eq!(identity.name.as_deref(), Some("MockFish 1"));
        assert_eq!(identity.author.as_deref(), Some("Luft Test"));
        assert_eq!(identity.kind, EngineKind::AlphaBeta);
        assert!(identity.option("Hash").is_some());
        assert!(identity.option("Clear Hash").is_some());
        assert!(!identity.show_hidden);

        let lc0_script = r#"
            if [ "$0" = "--show-hidden" ]; then hidden=1; else hidden=0; fi
            while IFS= read -r line; do
                case "$line" in
                    uci)
                        printf 'id name Lc0 v0.33 mock\n'
                        if [ "$hidden" = 1 ]; then
                            printf 'option name VerboseMoveStats type check default false\n'
                        fi
                        printf 'option name ClearTree type button\n'
                        printf 'uciok\n'
                        ;;
                    quit) exit 0 ;;
                esac
            done
        "#;
        let lc0_identity = probe_engine(&mock_spec(lc0_script)).expect("lc0 probe succeeds");
        assert_eq!(lc0_identity.kind, EngineKind::Mcts);
        assert!(lc0_identity.show_hidden);
        assert!(lc0_identity.option("VerboseMoveStats").is_some());
        assert!(lc0_identity.option("ClearTree").is_some());

        let early_exit = probe_engine(&mock_spec("printf 'missing weights\\n' >&2; exit 1"));
        assert!(matches!(
            early_exit,
            Err(EngineError::ExitedBeforeUciOk { stderr: Some(ref msg) })
                if msg.contains("missing weights")
        ));
        assert!(
            early_exit
                .unwrap_err()
                .to_string()
                .contains("missing weights")
        );

        let mut silent = mock_spec("while IFS= read -r line; do :; done");
        silent.handshake_timeout = Duration::from_millis(150);
        silent.quit_timeout = Duration::from_millis(100);
        assert!(matches!(
            probe_engine(&silent),
            Err(EngineError::HandshakeTimeout { command: "uci", .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn io_logging_captures_raw_traffic_only_when_enabled() {
        let script = r#"
            while IFS= read -r line; do
                case "$line" in
                    uci)
                        printf 'id name MockLog\n'
                        printf 'uciok\n'
                        ;;
                    isready) printf 'readyok\n' ;;
                    go*)
                        printf 'info depth 1 score cp 12 pv e2e4\n'
                        printf 'bestmove e2e4\n'
                        ;;
                    quit) exit 0 ;;
                esac
            done
        "#;

        // Off by default: no IoLog events emitted.
        let (process, rx) = EngineProcess::spawn(mock_spec(script)).expect("spawn");
        let events = collect_until(&rx, is_ready);
        assert!(!events.iter().any(|e| matches!(e, EngineEvent::IoLog(_))));

        // Toggle on live: subsequent traffic is captured.
        process.set_io_logging(true);
        assert!(process.io_logging());
        process.send_line("go depth 1").expect("send");
        let events = collect_until(&rx, |e| {
            matches!(e, EngineEvent::Line(EngineLine::BestMove { .. }))
        });
        let logs: Vec<(UciLogDirection, String)> = events
            .iter()
            .filter_map(|e| match e {
                EngineEvent::IoLog(entry) => Some((entry.direction, entry.line.clone())),
                _ => None,
            })
            .collect();
        assert!(logs.contains(&(UciLogDirection::ToEngine, "go depth 1".into())));
        assert!(logs.contains(&(UciLogDirection::FromEngine, "bestmove e2e4".into())));
        let _ = process.shutdown();

        // Enabled at spawn: captures handshake (`uci`, `id name`, `uciok`, `isready`, `readyok`).
        let mut spec = mock_spec(script);
        spec.io_logging = true;
        let (process, rx) = EngineProcess::spawn(spec).expect("spawn");
        let events = collect_until(&rx, is_ready);
        let logs: Vec<(UciLogDirection, String)> = events
            .iter()
            .filter_map(|e| match e {
                EngineEvent::IoLog(entry) => Some((entry.direction, entry.line.clone())),
                _ => None,
            })
            .collect();
        assert!(logs.iter().any(|(d, _)| *d == UciLogDirection::System));
        assert!(logs.contains(&(UciLogDirection::ToEngine, "uci".into())));
        assert!(logs.contains(&(UciLogDirection::FromEngine, "id name MockLog".into())));
        assert!(logs.contains(&(UciLogDirection::FromEngine, "uciok".into())));
        assert!(logs.contains(&(UciLogDirection::ToEngine, "isready".into())));
        assert!(logs.contains(&(UciLogDirection::FromEngine, "readyok".into())));
        let _ = process.shutdown();
    }

    /// Live check against local engines (opt-in via `--ignored`).
    /// Paths: `LUFT_TEST_STOCKFISH`, `LUFT_TEST_LC0`, `LUFT_TEST_LC0_WEIGHTS`.
    #[test]
    #[ignore = "requires local Stockfish and Lc0 binaries + weights"]
    fn live_stockfish_and_lc0_process_manager() {
        let stockfish =
            std::env::var("LUFT_TEST_STOCKFISH").unwrap_or_else(|_| "/usr/bin/stockfish".into());
        let lc0 = std::env::var("LUFT_TEST_LC0").unwrap_or_else(|_| "lc0".into());
        let weights = std::env::var("LUFT_TEST_LC0_WEIGHTS").ok();

        let mut sf = EngineSpec::new(stockfish, Vec::new());
        sf.options = vec![("UCI_ShowWDL".into(), "true".into())];
        let mut lc0_spec = EngineSpec::new(
            lc0,
            weights
                .map(|w| vec![format!("--weights={w}")])
                .unwrap_or_default(),
        );
        lc0_spec.options = vec![
            ("VerboseMoveStats".into(), "true".into()),
            ("UCI_ShowWDL".into(), "true".into()),
            ("ContemptMode".into(), "white_side_analysis".into()),
        ];

        for (spec, kind) in [(sf, EngineKind::AlphaBeta), (lc0_spec, EngineKind::Mcts)] {
            let (process, rx) = EngineProcess::spawn(spec).expect("worker thread");
            let events = collect_until(&rx, |e| is_ready(e) || matches!(e, EngineEvent::Error(_)));
            let (identity, _) = ready(events.into_iter().last().expect("ready"));
            assert_eq!(identity.kind, kind);
            if kind == EngineKind::Mcts {
                assert!(identity.show_hidden);
                assert!(identity.option("VerboseMoveStats").is_some());
            }
            process
                .send_line("position startpos moves e2e4")
                .expect("alive");
            process.send_line("go nodes 200").expect("alive");
            let events = collect_until(&rx, |e| {
                matches!(e, EngineEvent::Line(EngineLine::BestMove { .. }))
            });
            eprintln!(
                "{:?}: {} events, skipped {:?}",
                identity.name,
                events.len(),
                identity.skipped_options
            );
            let report = process.shutdown();
            assert!(report.clean, "{report:?}");
        }
    }
}
