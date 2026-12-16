# Handoff: 2026-12-16, after M3.4

## State
- Milestone: **M3 Engine core (4/6 tasks done)**
- Last task commit: `M3.4` UCI process manager in `crates/engine/src/process.rs`
- Build and tests: green (`./scripts/check.sh` and `cargo check --features dev-mcp -p luft` pass with zero warnings; 111/111 offline tests green, 2 `#[ignore]` live engine tests)

## Done in M3.4
- `EngineProcess::spawn(EngineSpec) -> (EngineProcess, Receiver<EngineEvent>)` (re-exported from `luft_engine`): worker thread owns the child; stdout/stderr reader threads tag messages with a spawn **generation** so output from a dead process is ignored.
- `EngineSpec`: program, args, `options: Vec<(String, String)>` (empty value = button), `kind_override`, `quit_timeout` (2 s), `handshake_timeout` (30 s per step), `max_auto_restarts` (2).
- Handshake: `uci` -> collect `id`/`option` (parsed `UciOption`s) -> `setoption` only for advertised options (case-insensitive, advertised spelling; others listed in `EngineIdentity::skipped_options`) -> `isready` -> `EngineEvent::Ready { identity, restarts }`. Commands sent before `readyok` are queued and flushed after it.
- `--show-hidden` is appended when the program file name or the `id name` matches `lc0`/`leela` (relaunch once, silently, if only `id name` revealed it). Ceres never gets it.
- Crash = unexpected stdout EOF -> `Crashed { exit_code, restarting }`; auto-restart only if the crash happened after `readyok` and fewer than `max_auto_restarts` crashes (counter resets after 60 s healthy uptime or manual `restart()`). Startup/handshake failures -> `EngineEvent::Error` (no restart).
- `shutdown()` / `Drop`: `stop` + `quit`, kill after `quit_timeout`; readers joined only after a clean exit. Final `EngineEvent::Exited(ShutdownReport)`.
- Raw traffic logged at `debug` (`uci >>`, `uci <<`, `uci stderr <<`).
- Tests: 7 mock-engine (`sh -c`) tests incl. crash/restart limit, Lc0 relaunch, quit-timeout kill, handshake timeout; live `#[ignore]` test passed against Stockfish 19 + Lc0 v0.33 (also via a non-`lc0` symlink name), no orphan processes.

## Next
- Task: **M3.5** Search state machine (`Idle`, `Running`, `Changing`, `Ending`) with `running`/`desired` coalescing, full-history `position ... moves ...`, deferred `setoption`, Nibbler analysis defaults, limits, stale-info/bound filtering, deterministic unit tests.
- First step: Make it a pure state machine (no threads) in `crates/engine/src/search.rs` that consumes `EngineEvent`/`EngineLine` and returns commands to send; drive it with scripted events in tests. Re-issue the desired search on `Ready { restarts > 0 }`. Convert scores with `UciEval::to_white_pov` using the searched position's side to move. Consult Nibbler `90_engine.js` (`ROADMAP.md` references) first.

## Open issues and gotchas
- Keep `--spike-draw` and `--spike-engine` (and `spike.rs`) working until superseded in M3.6/M4/M6.
- Provisional shortcuts reviewed in `M9.1`; re-verify `MenuItem.shortcut` vs `TextInput` focus in M5/M6.
- `AGENTS.md` is at ~1,195 words: condense older Decisions-log entries before adding new ones.
- Live tests: `LUFT_TEST_LC0=/path/to/lc0 LUFT_TEST_LC0_WEIGHTS=... cargo test -p luft-engine -- --ignored`.

## Waiting on the user
- None; no blockers for **M3.5**.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft`
