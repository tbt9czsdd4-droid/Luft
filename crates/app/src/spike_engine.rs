//! Temporary M0.4 engine I/O spike (`--spike-engine <path> [-- <engine-args...>]`).
//!
//! Spawns a UCI engine via `luft_engine::spike` on a worker thread, drains
//! events on a throttled 150 ms Slint `Timer`, updates the temporary HUD label
//! at most once per tick, and shuts the engine down cleanly when the window closes.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use luft_engine::spike::{
    ShutdownReport, SpikeEngineConfig, SpikeEngineEvent, SpikeEngineHandle, SpikeHandshake,
};
use slint::{ComponentHandle, SharedString, Timer, TimerMode};

use crate::ui::MainWindow;

const ENGINE_DRAIN_INTERVAL: Duration = Duration::from_millis(150);

/// Parsed CLI flags for the M0 bootstrap spikes.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct CliOptions {
    pub spike_draw: bool,
    pub spike_engine: Option<SpikeEngineCli>,
}

/// CLI configuration for `--spike-engine`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpikeEngineCli {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub startup_options: Vec<(String, String)>,
    pub search_command: Option<String>,
}

/// Parse temporary M0 spike CLI flags.
///
/// Supports:
/// - `--spike-draw`
/// - `--spike-engine <path>`
/// - `--engine-option <name>=<value>` (repeatable)
/// - `--engine-go <uci go command>` (defaults to `go infinite`)
/// - `-- <engine args...>` (all remaining arguments forwarded to the engine binary)
pub fn parse_cli_args<I>(args: I) -> Result<CliOptions>
where
    I: IntoIterator<Item = String>,
{
    let mut opts = CliOptions::default();
    let mut engine_program: Option<PathBuf> = None;
    let mut engine_args: Vec<String> = Vec::new();
    let mut startup_options: Vec<(String, String)> = Vec::new();
    let mut search_command: Option<String> = None;

    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--spike-draw" => opts.spike_draw = true,
            "--spike-engine" => {
                let path = iter
                    .next()
                    .context("missing engine binary path after `--spike-engine`")?;
                engine_program = Some(PathBuf::from(path));
            }
            "--engine-option" => {
                let raw = iter
                    .next()
                    .context("missing `name=value` after `--engine-option`")?;
                let (name, value) = raw.split_once('=').with_context(|| {
                    format!("`--engine-option` expects `name=value`, got `{raw}`")
                })?;
                let name = name.trim();
                if name.is_empty() {
                    bail!("`--engine-option` name must not be empty");
                }
                startup_options.push((name.to_string(), value.to_string()));
            }
            "--engine-go" => {
                let go_cmd = iter
                    .next()
                    .context("missing UCI `go ...` command after `--engine-go`")?;
                search_command = Some(go_cmd);
            }
            "--" => {
                engine_args.extend(iter);
                break;
            }
            other => {
                bail!("unrecognized argument `{other}` (pass engine flags after `--`)");
            }
        }
    }

    if let Some(program) = engine_program {
        opts.spike_engine = Some(SpikeEngineCli {
            program,
            args: engine_args,
            startup_options,
            search_command,
        });
    } else if !startup_options.is_empty() || search_command.is_some() || !engine_args.is_empty() {
        bail!("engine flags require `--spike-engine <path>`");
    }

    Ok(opts)
}

#[derive(Debug, Default)]
struct SpikeEngineViewState {
    pid: Option<u32>,
    handshake: Option<SpikeHandshake>,
    total_info_lines: u64,
    last_tick_drained: u64,
    latest_info: String,
    latest_stderr: Option<String>,
    bestmove: Option<String>,
    error: Option<String>,
    exited: Option<ShutdownReport>,
}

impl SpikeEngineViewState {
    fn apply(&mut self, event: SpikeEngineEvent) {
        match event {
            SpikeEngineEvent::Spawned { pid } => {
                self.pid = Some(pid);
            }
            SpikeEngineEvent::Ready(hs) => {
                self.handshake = Some(hs);
            }
            SpikeEngineEvent::Info(line) => {
                self.total_info_lines += 1;
                self.last_tick_drained += 1;
                self.latest_info = line;
            }
            SpikeEngineEvent::BestMove(line) => {
                self.bestmove = Some(line);
            }
            SpikeEngineEvent::Stderr(line) => {
                self.latest_stderr = Some(line);
            }
            SpikeEngineEvent::Exited {
                clean,
                exit_code,
                shutdown_ms,
            } => {
                self.exited = Some(ShutdownReport {
                    clean,
                    exit_code,
                    shutdown_ms,
                });
            }
            SpikeEngineEvent::Error(err) => {
                self.error = Some(err);
            }
        }
    }

    fn header_text(&self, program_display: &str) -> SharedString {
        if let Some(ref err) = self.error {
            return SharedString::from(format!("M0.4 engine spike | ERROR: {err}"));
        }
        if let Some(ref hs) = self.handshake {
            let name = hs.id_name.as_deref().unwrap_or(program_display);
            let hidden_tag = if hs.has_option("LogLiveStats") {
                " | LogLiveStats:yes"
            } else {
                ""
            };
            let exit_tag = if let Some(ref ex) = self.exited {
                format!(" | exited(clean={}, code={:?})", ex.clean, ex.exit_code)
            } else {
                String::new()
            };
            SharedString::from(format!(
                "M0.4 engine | {name} | opts: {} | uciok: {} ms | readyok: {} ms | infos: {} (+{}/tick){hidden_tag}{exit_tag}",
                hs.option_names.len(),
                hs.uciok_ms,
                hs.readyok_ms,
                self.total_info_lines,
                self.last_tick_drained,
            ))
        } else {
            let pid_part = self
                .pid
                .map_or_else(String::new, |pid| format!(" (pid {pid})"));
            SharedString::from(format!(
                "M0.4 engine | starting `{program_display}`{pid_part} — waiting for uciok/readyok..."
            ))
        }
    }

    fn info_text(&self) -> SharedString {
        if !self.latest_info.is_empty() {
            SharedString::from(self.latest_info.as_str())
        } else if let Some(ref bm) = self.bestmove {
            SharedString::from(bm.as_str())
        } else if let Some(ref err_line) = self.latest_stderr {
            SharedString::from(format!("[stderr] {err_line}"))
        } else {
            SharedString::from("waiting for engine info lines...")
        }
    }
}

/// Keeps the M0.4 spike timer and engine worker alive until the UI exits, then
/// shuts the engine down cleanly on drop.
pub struct SpikeEngineGuard {
    _timer: Timer,
    handle: Option<SpikeEngineHandle>,
    program_display: String,
    state: Rc<RefCell<SpikeEngineViewState>>,
}

impl Drop for SpikeEngineGuard {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            let report = handle.shutdown();
            let state = self.state.borrow();
            eprintln!(
                "M0.4 spike shutdown ({}): clean={}, exit_code={:?}, shutdown_ms={}, total_info_lines={}",
                self.program_display,
                report.clean,
                report.exit_code,
                report.shutdown_ms,
                state.total_info_lines
            );
        }
    }
}

/// Attach the M0.4 engine spike to `window` without blocking the UI thread.
pub fn attach(window: &MainWindow, cli: &SpikeEngineCli) -> Result<SpikeEngineGuard> {
    window.set_spike_engine_enabled(true);

    let program_display = cli.program.display().to_string();
    let mut config = SpikeEngineConfig::new(&cli.program, cli.args.clone());
    config.startup_options = cli.startup_options.clone();
    if let Some(ref go_cmd) = cli.search_command {
        config.search_command = go_cmd.clone();
    }

    let (handle, rx) = SpikeEngineHandle::spawn(config)
        .with_context(|| format!("failed to start engine spike for `{program_display}`"))?;

    let state = Rc::new(RefCell::new(SpikeEngineViewState::default()));
    window.set_spike_engine_header(state.borrow().header_text(&program_display));
    window.set_spike_engine_info(state.borrow().info_text());

    let timer = Timer::default();
    let win_weak = window.as_weak();
    let state_timer = Rc::clone(&state);
    let program_for_timer = program_display.clone();

    timer.start(TimerMode::Repeated, ENGINE_DRAIN_INTERVAL, move || {
        let Some(win) = win_weak.upgrade() else {
            return;
        };

        let mut st = state_timer.borrow_mut();
        st.last_tick_drained = 0;
        let mut changed = false;

        while let Ok(event) = rx.try_recv() {
            st.apply(event);
            changed = true;
        }

        if changed {
            win.set_spike_engine_header(st.header_text(&program_for_timer));
            win.set_spike_engine_info(st.info_text());
        }
    });

    Ok(SpikeEngineGuard {
        _timer: timer,
        handle: Some(handle),
        program_display,
        state,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_and_spike_cli_args() {
        let empty = parse_cli_args(Vec::<String>::new()).expect("empty args parse");
        assert!(!empty.spike_draw);
        assert!(empty.spike_engine.is_none());

        let parsed = parse_cli_args(
            [
                "--spike-draw",
                "--spike-engine",
                "/opt/lc0",
                "--engine-option",
                "VerboseMoveStats=true",
                "--engine-go",
                "go nodes 1000",
                "--",
                "--show-hidden",
                "--weights=/tmp/net.pb.gz",
            ]
            .into_iter()
            .map(String::from),
        )
        .expect("spike args parse");

        assert!(parsed.spike_draw);
        let eng = parsed.spike_engine.expect("engine config present");
        assert_eq!(eng.program, PathBuf::from("/opt/lc0"));
        assert_eq!(
            eng.startup_options,
            vec![("VerboseMoveStats".to_string(), "true".to_string())]
        );
        assert_eq!(eng.search_command.as_deref(), Some("go nodes 1000"));
        assert_eq!(
            eng.args,
            vec![
                "--show-hidden".to_string(),
                "--weights=/tmp/net.pb.gz".to_string()
            ]
        );
    }

    #[test]
    fn rejects_invalid_engine_cli_flags() {
        assert!(parse_cli_args(["--spike-engine".to_string()]).is_err());
        assert!(parse_cli_args(["--engine-option".to_string(), "NoEquals".to_string()]).is_err());
        assert!(parse_cli_args(["--".to_string(), "--show-hidden".to_string()]).is_err());
    }

    #[test]
    fn view_state_coalesces_batch_info_updates() {
        let mut st = SpikeEngineViewState::default();
        st.apply(SpikeEngineEvent::Spawned { pid: 42 });
        st.apply(SpikeEngineEvent::Ready(SpikeHandshake {
            id_name: Some("Lc0 v0.31".to_string()),
            id_author: Some("The LCZero Authors".to_string()),
            option_names: vec!["WeightsFile".into(), "LogLiveStats".into()],
            uciok_ms: 12,
            readyok_ms: 450,
        }));
        st.apply(SpikeEngineEvent::Info(
            "info depth 1 nodes 10 pv e2e4".into(),
        ));
        st.apply(SpikeEngineEvent::Info(
            "info depth 2 nodes 80 pv d2d4".into(),
        ));

        let header = st.header_text("lc0");
        assert!(header.contains("Lc0 v0.31"));
        assert!(header.contains("opts: 2"));
        assert!(header.contains("infos: 2 (+2/tick)"));
        assert!(header.contains("LogLiveStats:yes"));
        assert_eq!(st.info_text().as_str(), "info depth 2 nodes 80 pv d2d4");
    }
}
