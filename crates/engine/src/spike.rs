//! Temporary M0.4 engine I/O spike.
//!
//! Spawns a UCI engine process on a dedicated worker thread (with separate
//! stdout/stderr reader threads so pipes never block), completes the
//! `uci`/`isready` handshake, streams `info` lines over an `mpsc` channel, and
//! enforces clean shutdown (`stop` + `quit`, falling back to `kill` after a
//! timeout).

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use thiserror::Error;

/// Default timeout to wait for clean exit after sending `quit` before killing.
pub const DEFAULT_QUIT_TIMEOUT: Duration = Duration::from_secs(2);

/// Default UCI position command for the M0.4 spike.
pub const DEFAULT_POSITION_COMMAND: &str = "position startpos";

/// Default UCI search command for the M0.4 spike.
pub const DEFAULT_SEARCH_COMMAND: &str = "go infinite";

/// Configuration for spawning an engine in the M0.4 spike.
#[derive(Debug, Clone)]
pub struct SpikeEngineConfig {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub startup_options: Vec<(String, String)>,
    pub position_command: String,
    pub search_command: String,
    pub quit_timeout: Duration,
}

impl SpikeEngineConfig {
    pub fn new(program: impl Into<PathBuf>, args: Vec<String>) -> Self {
        Self {
            program: program.into(),
            args,
            startup_options: Vec::new(),
            position_command: DEFAULT_POSITION_COMMAND.to_string(),
            search_command: DEFAULT_SEARCH_COMMAND.to_string(),
            quit_timeout: DEFAULT_QUIT_TIMEOUT,
        }
    }
}

/// Summary captured from the `uci` / `isready` handshake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpikeHandshake {
    pub id_name: Option<String>,
    pub id_author: Option<String>,
    pub option_names: Vec<String>,
    pub uciok_ms: u128,
    pub readyok_ms: u128,
}

impl SpikeHandshake {
    /// Returns true if an option with `name` (case-insensitive) was advertised.
    pub fn has_option(&self, name: &str) -> bool {
        self.option_names
            .iter()
            .any(|opt| opt.eq_ignore_ascii_case(name))
    }
}

/// Events emitted by the spike engine worker thread to the UI or caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpikeEngineEvent {
    Spawned {
        pid: u32,
    },
    Ready(SpikeHandshake),
    Info(String),
    BestMove(String),
    Stderr(String),
    Exited {
        clean: bool,
        exit_code: Option<i32>,
        shutdown_ms: u128,
    },
    Error(String),
}

/// Outcome of shutting down a spike engine worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShutdownReport {
    pub clean: bool,
    pub exit_code: Option<i32>,
    pub shutdown_ms: u128,
}

/// Errors returned synchronously while setting up the spike engine worker.
#[derive(Debug, Error)]
pub enum SpikeEngineError {
    #[error("failed to spawn worker thread for engine `{program}`: {source}")]
    WorkerThreadSpawn {
        program: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

enum WorkerMsg {
    StdoutLine(String),
    StdoutEof,
    StderrLine(String),
    Shutdown,
}

/// Handle to a running M0.4 spike engine worker thread.
///
/// Dropping the handle triggers a clean shutdown so no child processes leak.
pub struct SpikeEngineHandle {
    worker_tx: Sender<WorkerMsg>,
    worker_thread: Option<JoinHandle<ShutdownReport>>,
}

impl SpikeEngineHandle {
    /// Spawn a worker thread that launches the engine, runs `uci`/`isready`,
    /// and begins streaming `info` lines. Never blocks the calling thread.
    pub fn spawn(
        config: SpikeEngineConfig,
    ) -> Result<(Self, Receiver<SpikeEngineEvent>), SpikeEngineError> {
        let (event_tx, event_rx) = mpsc::channel();
        let (worker_tx, worker_rx) = mpsc::channel();
        let worker_tx_for_readers = worker_tx.clone();
        let program_for_err = config.program.clone();

        let worker_thread = thread::Builder::new()
            .name("luft-engine-spike".to_string())
            .spawn(move || run_worker(config, worker_tx_for_readers, worker_rx, event_tx))
            .map_err(|source| SpikeEngineError::WorkerThreadSpawn {
                program: program_for_err,
                source,
            })?;

        Ok((
            Self {
                worker_tx,
                worker_thread: Some(worker_thread),
            },
            event_rx,
        ))
    }

    /// Request graceful shutdown (`stop` + `quit`, falling back to `kill` after
    /// `quit_timeout`) and wait for the worker thread to exit.
    pub fn shutdown(mut self) -> ShutdownReport {
        self.shutdown_inner()
    }

    fn shutdown_inner(&mut self) -> ShutdownReport {
        let _ = self.worker_tx.send(WorkerMsg::Shutdown);
        if let Some(handle) = self.worker_thread.take() {
            match handle.join() {
                Ok(report) => report,
                Err(_) => ShutdownReport {
                    clean: false,
                    exit_code: None,
                    shutdown_ms: 0,
                },
            }
        } else {
            ShutdownReport {
                clean: true,
                exit_code: Some(0),
                shutdown_ms: 0,
            }
        }
    }
}

impl Drop for SpikeEngineHandle {
    fn drop(&mut self) {
        if self.worker_thread.is_some() {
            let _ = self.shutdown_inner();
        }
    }
}

/// Extract `<name>` from a UCI `option name <name> type <kind> ...` line.
pub fn parse_uci_option_name(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("option name ")?;
    let (name, _) = rest.split_once(" type ")?;
    let trimmed = name.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn send_uci_line(stdin: &mut ChildStdin, line: &str) -> std::io::Result<()> {
    log::debug!("uci >> {line}");
    writeln!(stdin, "{line}")?;
    stdin.flush()
}

fn spawn_line_reader<R: std::io::Read + Send + 'static>(
    name: &'static str,
    reader: R,
    tx: Sender<WorkerMsg>,
    is_stdout: bool,
) -> Option<JoinHandle<()>> {
    thread::Builder::new()
        .name(name.to_string())
        .spawn(move || {
            let mut buf = BufReader::new(reader);
            let mut line = String::new();
            loop {
                line.clear();
                match buf.read_line(&mut line) {
                    Ok(0) => {
                        if is_stdout {
                            let _ = tx.send(WorkerMsg::StdoutEof);
                        }
                        break;
                    }
                    Ok(_) => {
                        let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
                        let msg = if is_stdout {
                            WorkerMsg::StdoutLine(trimmed)
                        } else {
                            WorkerMsg::StderrLine(trimmed)
                        };
                        if tx.send(msg).is_err() {
                            break;
                        }
                    }
                    Err(err) => {
                        log::debug!("engine pipe read error ({name}): {err}");
                        if is_stdout {
                            let _ = tx.send(WorkerMsg::StdoutEof);
                        }
                        break;
                    }
                }
            }
        })
        .ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    WaitUciOk,
    WaitReadyOk,
    Searching,
}

fn run_worker(
    config: SpikeEngineConfig,
    worker_tx: Sender<WorkerMsg>,
    worker_rx: Receiver<WorkerMsg>,
    event_tx: Sender<SpikeEngineEvent>,
) -> ShutdownReport {
    let mut cmd = Command::new(&config.program);
    cmd.args(&config.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => {
            let _ = event_tx.send(SpikeEngineEvent::Error(format!(
                "failed to spawn `{}`: {err}",
                config.program.display()
            )));
            return ShutdownReport {
                clean: false,
                exit_code: None,
                shutdown_ms: 0,
            };
        }
    };

    let pid = child.id();
    let _ = event_tx.send(SpikeEngineEvent::Spawned { pid });

    let Some(mut stdin) = child.stdin.take() else {
        let _ = event_tx.send(SpikeEngineEvent::Error(
            "engine stdin pipe unavailable".to_string(),
        ));
        return terminate_child(child, None, false, config.quit_timeout, &event_tx);
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = event_tx.send(SpikeEngineEvent::Error(
            "engine stdout pipe unavailable".to_string(),
        ));
        return terminate_child(child, Some(stdin), false, config.quit_timeout, &event_tx);
    };
    let Some(stderr) = child.stderr.take() else {
        let _ = event_tx.send(SpikeEngineEvent::Error(
            "engine stderr pipe unavailable".to_string(),
        ));
        return terminate_child(child, Some(stdin), false, config.quit_timeout, &event_tx);
    };

    let stdout_thread = spawn_line_reader("luft-engine-stdout", stdout, worker_tx.clone(), true);
    let stderr_thread = spawn_line_reader("luft-engine-stderr", stderr, worker_tx, false);

    let uci_started_at = Instant::now();
    if let Err(err) = send_uci_line(&mut stdin, "uci") {
        let _ = event_tx.send(SpikeEngineEvent::Error(format!(
            "failed to send `uci`: {err}"
        )));
        let report = terminate_child(child, Some(stdin), false, config.quit_timeout, &event_tx);
        join_readers(stdout_thread, stderr_thread);
        return report;
    }

    let mut phase = Phase::WaitUciOk;
    let mut id_name: Option<String> = None;
    let mut id_author: Option<String> = None;
    let mut option_names: Vec<String> = Vec::new();
    let mut uciok_ms: u128 = 0;
    let mut isready_started_at: Option<Instant> = None;

    let report = loop {
        let Ok(msg) = worker_rx.recv() else {
            break terminate_child(
                child,
                Some(stdin),
                phase == Phase::Searching,
                config.quit_timeout,
                &event_tx,
            );
        };

        match msg {
            WorkerMsg::Shutdown => {
                break terminate_child(
                    child,
                    Some(stdin),
                    phase == Phase::Searching,
                    config.quit_timeout,
                    &event_tx,
                );
            }
            WorkerMsg::StderrLine(line) => {
                log::debug!("uci stderr << {line}");
                if !line.is_empty() {
                    let _ = event_tx.send(SpikeEngineEvent::Stderr(line));
                }
            }
            WorkerMsg::StdoutEof => {
                let start = Instant::now();
                let status = child.wait().ok();
                let exit_code = status.and_then(|s| s.code());
                let clean = status.is_some_and(|s| s.success());
                let shutdown_ms = start.elapsed().as_millis();
                let _ = event_tx.send(SpikeEngineEvent::Exited {
                    clean,
                    exit_code,
                    shutdown_ms,
                });
                break ShutdownReport {
                    clean,
                    exit_code,
                    shutdown_ms,
                };
            }
            WorkerMsg::StdoutLine(line) => {
                log::debug!("uci << {line}");
                match phase {
                    Phase::WaitUciOk => {
                        if let Some(name) = line.strip_prefix("id name ") {
                            id_name = Some(name.trim().to_string());
                        } else if let Some(author) = line.strip_prefix("id author ") {
                            id_author = Some(author.trim().to_string());
                        } else if let Some(opt_name) = parse_uci_option_name(&line) {
                            option_names.push(opt_name.to_string());
                        } else if line.trim() == "uciok" {
                            uciok_ms = uci_started_at.elapsed().as_millis();

                            let mut write_failed = false;
                            for (name, value) in &config.startup_options {
                                let cmd_line = format!("setoption name {name} value {value}");
                                if let Err(err) = send_uci_line(&mut stdin, &cmd_line) {
                                    let _ = event_tx.send(SpikeEngineEvent::Error(format!(
                                        "failed to send `{cmd_line}`: {err}"
                                    )));
                                    write_failed = true;
                                    break;
                                }
                            }
                            if write_failed {
                                break terminate_child(
                                    child,
                                    Some(stdin),
                                    false,
                                    config.quit_timeout,
                                    &event_tx,
                                );
                            }

                            isready_started_at = Some(Instant::now());
                            if let Err(err) = send_uci_line(&mut stdin, "isready") {
                                let _ = event_tx.send(SpikeEngineEvent::Error(format!(
                                    "failed to send `isready`: {err}"
                                )));
                                break terminate_child(
                                    child,
                                    Some(stdin),
                                    false,
                                    config.quit_timeout,
                                    &event_tx,
                                );
                            }
                            phase = Phase::WaitReadyOk;
                        }
                    }
                    Phase::WaitReadyOk => {
                        if line.trim() == "readyok" {
                            let readyok_ms = isready_started_at
                                .map_or(0, |started| started.elapsed().as_millis());
                            let _ = event_tx.send(SpikeEngineEvent::Ready(SpikeHandshake {
                                id_name: id_name.clone(),
                                id_author: id_author.clone(),
                                option_names: option_names.clone(),
                                uciok_ms,
                                readyok_ms,
                            }));

                            if let Err(err) = send_uci_line(&mut stdin, &config.position_command)
                                .and_then(|()| send_uci_line(&mut stdin, &config.search_command))
                            {
                                let _ = event_tx.send(SpikeEngineEvent::Error(format!(
                                    "failed to start search: {err}"
                                )));
                                break terminate_child(
                                    child,
                                    Some(stdin),
                                    false,
                                    config.quit_timeout,
                                    &event_tx,
                                );
                            }
                            phase = Phase::Searching;
                        } else if line.starts_with("info ") {
                            let _ = event_tx.send(SpikeEngineEvent::Info(line));
                        }
                    }
                    Phase::Searching => {
                        if line.starts_with("info ") {
                            let _ = event_tx.send(SpikeEngineEvent::Info(line));
                        } else if line.starts_with("bestmove ") {
                            let _ = event_tx.send(SpikeEngineEvent::BestMove(line));
                        }
                    }
                }
            }
        }
    };

    // Only block joining reader threads after a clean exit; if we had to force-kill
    // the child, a grandchild process could still hold stdout/stderr open.
    if report.clean {
        join_readers(stdout_thread, stderr_thread);
    }
    report
}

fn terminate_child(
    mut child: Child,
    mut stdin: Option<ChildStdin>,
    was_searching: bool,
    quit_timeout: Duration,
    event_tx: &Sender<SpikeEngineEvent>,
) -> ShutdownReport {
    let start = Instant::now();

    if let Some(ref mut writer) = stdin {
        if was_searching {
            let _ = send_uci_line(writer, "stop");
        }
        let _ = send_uci_line(writer, "quit");
    }
    // Close stdin so engines waiting on EOF also notice shutdown.
    drop(stdin);

    let poll_interval = Duration::from_millis(15);
    let (exited_cleanly, exit_code) = loop {
        match child.try_wait() {
            Ok(Some(status)) => break (true, status.code()),
            Ok(None) => {
                if start.elapsed() >= quit_timeout {
                    log::debug!(
                        "engine did not exit within {} ms after `quit`; killing process",
                        quit_timeout.as_millis()
                    );
                    let _ = child.kill();
                    let code = child.wait().ok().and_then(|status| status.code());
                    break (false, code);
                }
                thread::sleep(poll_interval);
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break (false, None);
            }
        }
    };

    let shutdown_ms = start.elapsed().as_millis();
    let _ = event_tx.send(SpikeEngineEvent::Exited {
        clean: exited_cleanly,
        exit_code,
        shutdown_ms,
    });

    ShutdownReport {
        clean: exited_cleanly,
        exit_code,
        shutdown_ms,
    }
}

fn join_readers(stdout_thread: Option<JoinHandle<()>>, stderr_thread: Option<JoinHandle<()>>) {
    if let Some(handle) = stdout_thread {
        let _ = handle.join();
    }
    if let Some(handle) = stderr_thread {
        let _ = handle.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_uci_option_names_with_spaces() {
        assert_eq!(
            parse_uci_option_name("option name UCI_ShowWDL type check default false"),
            Some("UCI_ShowWDL")
        );
        assert_eq!(
            parse_uci_option_name("option name Move Overhead type spin default 10 min 0 max 5000"),
            Some("Move Overhead")
        );
        assert_eq!(parse_uci_option_name("info depth 12 score cp 34"), None);
    }

    #[test]
    fn missing_binary_emits_error_and_returns_unclean_report() {
        let config = SpikeEngineConfig::new("/nonexistent/luft-missing-engine", Vec::new());
        let (handle, rx) = SpikeEngineHandle::spawn(config).expect("worker thread spawns");
        let first = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("error event expected");
        assert!(matches!(first, SpikeEngineEvent::Error(_)));

        let report = handle.shutdown();
        assert!(!report.clean);
    }

    #[cfg(unix)]
    #[test]
    fn mock_uci_engine_completes_handshake_streams_info_and_exits_cleanly() {
        let script = r#"
            while IFS= read -r line; do
                case "$line" in
                    uci)
                        printf 'id name MockEngine 1.0\n'
                        printf 'id author Luft Test\n'
                        printf 'option name Hash type spin default 16 min 1 max 1024\n'
                        printf 'option name VerboseMoveStats type check default false\n'
                        printf 'uciok\n'
                        ;;
                    isready)
                        printf 'mock stderr banner\n' >&2
                        printf 'readyok\n'
                        ;;
                    go*)
                        printf 'info depth 1 seldepth 1 multipv 1 score cp 25 nodes 100 pv e2e4\n'
                        printf 'info depth 2 seldepth 3 multipv 1 score cp 30 nodes 500 pv e2e4 e7e5\n'
                        ;;
                    stop)
                        printf 'bestmove e2e4\n'
                        ;;
                    quit)
                        exit 0
                        ;;
                esac
            done
        "#;

        let mut config = SpikeEngineConfig::new("sh", vec!["-c".to_string(), script.to_string()]);
        config
            .startup_options
            .push(("VerboseMoveStats".to_string(), "true".to_string()));

        let (handle, rx) = SpikeEngineHandle::spawn(config).expect("worker spawns");

        let mut handshake: Option<SpikeHandshake> = None;
        let mut info_lines = Vec::new();
        let mut stderr_lines = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(3);

        while Instant::now() < deadline && info_lines.len() < 2 {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(SpikeEngineEvent::Ready(hs)) => handshake = Some(hs),
                Ok(SpikeEngineEvent::Info(line)) => info_lines.push(line),
                Ok(SpikeEngineEvent::Stderr(line)) => stderr_lines.push(line),
                Ok(_) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }

        let hs = handshake.expect("received ready handshake");
        assert_eq!(hs.id_name.as_deref(), Some("MockEngine 1.0"));
        assert_eq!(hs.id_author.as_deref(), Some("Luft Test"));
        assert_eq!(hs.option_names.len(), 2);
        assert!(hs.has_option("VerboseMoveStats"));
        assert_eq!(info_lines.len(), 2);
        assert!(info_lines[1].contains("pv e2e4 e7e5"));
        assert!(
            stderr_lines
                .iter()
                .any(|l| l.contains("mock stderr banner"))
        );

        let report = handle.shutdown();
        assert!(report.clean, "expected clean quit exit: {report:?}");
        assert_eq!(report.exit_code, Some(0));
    }

    #[cfg(unix)]
    #[test]
    fn hung_engine_is_killed_after_quit_timeout() {
        let script = r#"
            while IFS= read -r line; do
                case "$line" in
                    uci) printf 'id name HungEngine\nuciok\n' ;;
                    isready) printf 'readyok\n' ;;
                    go*) printf 'info depth 1 score cp 0 pv d2d4\n' ;;
                    quit) exec sleep 30 ;;
                esac
            done
        "#;

        let mut config = SpikeEngineConfig::new("sh", vec!["-c".to_string(), script.to_string()]);
        config.quit_timeout = Duration::from_millis(150);

        let (handle, rx) = SpikeEngineHandle::spawn(config).expect("worker spawns");

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut saw_info = false;
        while Instant::now() < deadline && !saw_info {
            if let Ok(SpikeEngineEvent::Info(_)) = rx.recv_timeout(Duration::from_millis(100)) {
                saw_info = true;
            }
        }
        assert!(saw_info, "expected at least one info line before shutdown");

        let report = handle.shutdown();
        assert!(!report.clean, "hung engine must be force-killed");
        assert!(report.shutdown_ms >= 140);
        assert!(report.shutdown_ms < 2000);
    }

    /// Live smoke test against local Stockfish and Lc0 binaries (opt-in via `--ignored`).
    #[test]
    #[ignore = "requires local Stockfish and Lc0 binaries + weights"]
    fn live_stockfish_and_lc0_handshake_stream_and_shutdown() {
        let stockfish_path =
            std::env::var("LUFT_TEST_STOCKFISH").unwrap_or_else(|_| "/usr/bin/stockfish".into());
        let lc0_path = std::env::var("LUFT_TEST_LC0")
            .unwrap_or_else(|_| "/home/patrick/chess/lc0/build/release/lc0".into());
        let lc0_weights = std::env::var("LUFT_TEST_LC0_WEIGHTS").unwrap_or_else(|_| {
            "/home/patrick/chess/nets/BT4-1024x15x32h-swa-6147500-policytune-332.pb.gz".into()
        });

        // 1. Stockfish
        let mut sf_cfg = SpikeEngineConfig::new(&stockfish_path, Vec::new());
        sf_cfg
            .startup_options
            .push(("UCI_ShowWDL".into(), "true".into()));
        let (sf_hs, sf_infos, sf_report) = run_live_check(sf_cfg, Duration::from_secs(10));
        assert!(
            sf_hs
                .id_name
                .as_deref()
                .is_some_and(|n| n.contains("Stockfish")),
            "unexpected Stockfish id: {:?}",
            sf_hs.id_name
        );
        assert!(!sf_infos.is_empty(), "Stockfish emitted no info lines");
        assert!(sf_report.clean, "Stockfish shutdown was not clean");

        // 2. Lc0 WITHOUT --show-hidden vs WITH --show-hidden
        let lc0_plain_cfg =
            SpikeEngineConfig::new(&lc0_path, vec![format!("--weights={lc0_weights}")]);
        let (lc0_plain_hs, _, lc0_plain_report) =
            run_live_check(lc0_plain_cfg, Duration::from_secs(20));
        assert!(lc0_plain_report.clean);

        let mut lc0_hidden_cfg = SpikeEngineConfig::new(
            &lc0_path,
            vec!["--show-hidden".into(), format!("--weights={lc0_weights}")],
        );
        lc0_hidden_cfg.startup_options = vec![
            ("VerboseMoveStats".into(), "true".into()),
            ("LogLiveStats".into(), "true".into()),
            ("UCI_ShowWDL".into(), "true".into()),
            ("ScoreType".into(), "WDL_mu".into()),
        ];
        let (lc0_hidden_hs, lc0_infos, lc0_hidden_report) =
            run_live_check(lc0_hidden_cfg, Duration::from_secs(20));
        assert!(
            lc0_hidden_hs.option_names.len() > lc0_plain_hs.option_names.len(),
            "expected --show-hidden to expose more options ({} vs {})",
            lc0_hidden_hs.option_names.len(),
            lc0_plain_hs.option_names.len()
        );
        assert!(lc0_hidden_hs.has_option("LogLiveStats"));
        assert!(lc0_hidden_hs.has_option("VerboseMoveStats"));
        assert!(lc0_hidden_hs.has_option("UCI_ShowWDL"));
        assert!(!lc0_infos.is_empty(), "Lc0 emitted no info lines");
        assert!(lc0_hidden_report.clean, "Lc0 shutdown was not clean");

        eprintln!(
            "STOCKFISH: name={:?}, opts={}, uciok={}ms, readyok={}ms, infos={}, shutdown={}ms (clean={})",
            sf_hs.id_name,
            sf_hs.option_names.len(),
            sf_hs.uciok_ms,
            sf_hs.readyok_ms,
            sf_infos.len(),
            sf_report.shutdown_ms,
            sf_report.clean
        );
        eprintln!(
            "LC0 plain: name={:?}, opts={}, uciok={}ms, readyok={}ms, shutdown={}ms",
            lc0_plain_hs.id_name,
            lc0_plain_hs.option_names.len(),
            lc0_plain_hs.uciok_ms,
            lc0_plain_hs.readyok_ms,
            lc0_plain_report.shutdown_ms
        );
        eprintln!(
            "LC0 --show-hidden: name={:?}, opts={}, uciok={}ms, readyok={}ms, infos={}, shutdown={}ms (clean={})",
            lc0_hidden_hs.id_name,
            lc0_hidden_hs.option_names.len(),
            lc0_hidden_hs.uciok_ms,
            lc0_hidden_hs.readyok_ms,
            lc0_infos.len(),
            lc0_hidden_report.shutdown_ms,
            lc0_hidden_report.clean
        );
    }

    fn run_live_check(
        config: SpikeEngineConfig,
        timeout: Duration,
    ) -> (SpikeHandshake, Vec<String>, ShutdownReport) {
        let (handle, rx) = SpikeEngineHandle::spawn(config).expect("worker spawns");
        let deadline = Instant::now() + timeout;
        let mut handshake = None;
        let mut infos = Vec::new();

        while Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(SpikeEngineEvent::Ready(hs)) => handshake = Some(hs),
                Ok(SpikeEngineEvent::Info(line)) => {
                    infos.push(line);
                    if infos.len() >= 5 {
                        break;
                    }
                }
                Ok(SpikeEngineEvent::Error(err)) => panic!("engine error: {err}"),
                Ok(_) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }

        let report = handle.shutdown();
        let hs = handshake.expect("did not receive Ready handshake before timeout");
        (hs, infos, report)
    }
}
