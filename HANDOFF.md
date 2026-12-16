# Handoff: 2026-12-16, after M0.4 (M0 complete)

## State
- Milestone: M0 Bootstrap and spikes (4/4 tasks done — **at M0 milestone gate**)
- Last commit: `M0.4` worker-thread UCI engine I/O spike (`--spike-engine`) verified against Stockfish 19 and Lc0 v0.33.0-rc0 (RTX 5080)
- Build and tests: green (`./scripts/check.sh` passes; 16/16 offline tests green, 1 `#[ignore]` live engine test passes; `dev-mcp` clippy + headless MCP checks green)

## Done this session
- Added temporary worker-thread UCI engine spike in `crates/engine/src/spike.rs` (using `thiserror` and `log`): spawns engine with args, drains stdout/stderr on dedicated reader threads into one `mpsc` channel, completes `uci`/`isready` handshake + optional `setoption`, streams `info` lines, and shuts down cleanly via `stop` + `quit` (2 s timeout before `kill`, zero orphan processes).
- Added deterministic offline unit tests in `crates/engine/src/spike.rs` (option parsing, missing binary, mock UCI engine handshake/streaming/clean quit, hung-engine kill fallback) plus an opt-in `#[ignore]` live test covering Stockfish and Lc0 (`--show-hidden` check).
- Wired temporary `--spike-engine <path> [--engine-option name=value]... [-- <engine-args...>]` CLI and 150 ms batched Slint `Timer` drain in `crates/app/src/spike_engine.rs` and `crates/app/ui/main.slint`, keeping default `cargo run -p luft` a clean static board shell.
- Verified live headless Slint `dev-mcp` runs against `/usr/bin/stockfish` and `/home/patrick/chess/lc0/build/release/lc0` (`--show-hidden` + `/home/patrick/chess/nets/BT4-1024x15x32h-swa-6147500-policytune-332.pb.gz`), confirming `LogLiveStats` requires `--show-hidden` (94 vs 68 options), throttled UI updates under 22–44 `info` lines/tick, and clean exit with zero orphans.
- Recorded M0.4 findings in `AGENTS.md` and ticked M0.4 in `ROADMAP.md`.

## Next
- **Milestone gate:** Wait for user review of M0 before starting M1.
- Next task after approval: **M1.1** Implement position state and game tree in `crates/core` (Chess960-ready move model with `shakmaty`, stable `NodeId` arena, adding moves, creating/promoting/deleting variations, node comments, NAGs, drawing slots, and thorough unit tests).

## Open issues and gotchas
- Local engine test paths on this machine: Stockfish at `/usr/bin/stockfish`; Lc0 at `/home/patrick/chess/lc0/build/release/lc0`; weights at `/home/patrick/chess/nets/BT4-1024x15x32h-swa-6147500-policytune-332.pb.gz`.
- Temporary M0 spike modules (`crates/app/src/spike_draw.rs`, `crates/app/src/spike_engine.rs`, `crates/engine/src/spike.rs`) remain isolated behind CLI flags and can be retired as M1/M3/M4 land real implementations.

## Waiting on the user
- M0 milestone gate review and go-ahead to begin M1 (`M1.1`).

## How to run
- `./scripts/check.sh`
- `cargo run -p luft` (clean board shell)
- `cargo run -p luft -- --spike-engine /usr/bin/stockfish --engine-option UCI_ShowWDL=true`
- `cargo run -p luft -- --spike-engine /home/patrick/chess/lc0/build/release/lc0 --engine-option VerboseMoveStats=true --engine-option LogLiveStats=true --engine-option UCI_ShowWDL=true --engine-option ScoreType=WDL_mu -- --show-hidden --weights=/home/patrick/chess/nets/BT4-1024x15x32h-swa-6147500-policytune-332.pb.gz`
- `cargo test -p luft-engine -- --ignored --nocapture`
