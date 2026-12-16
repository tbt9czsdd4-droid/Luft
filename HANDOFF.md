# Handoff: 2026-12-16, after M0.3

## State
- Milestone: M0 Bootstrap and spikes (3/4 tasks done)
- Last commit: `M0.3` input & drawing spike (`--spike-draw`) with right-drag capture and 20 `Path` arrows at 10 Hz
- Build and tests: green (`./scripts/check.sh` passes; 9/9 tests green; `dev-mcp` clippy + headless MCP interaction test green)

## Done this session
- Added temporary spike module `crates/app/src/spike_draw.rs` isolated behind `--spike-draw` (default `cargo run -p luft` remains a clean static board shell).
- Extended `crates/app/ui/main.slint` with presentational `BoardArrow` (`Path` in `800×800` viewbox) layers (`user-drawings` beneath `engine-arrows`), right-button `TouchArea` (`pointer-event`), and spike HUD strip gated on `spike-draw-enabled`.
- Updated `crates/app/build.rs` to enable `with_debug_info(true)` automatically under `#[cfg(feature = "dev-mcp")]` so Slint MCP element lookup and pointer injection work out of the box.
- Verified via headless `dev-mcp`: 10 Hz timer cadence stayed at `100.1 ms` with `66–159 µs` per-tick generation (max `191 µs` debug); right-button drag, right-click circle, and left-click clear all rendered and updated cleanly without double move events.
- Recorded M0.3 spike findings in `AGENTS.md`.

## Next
- Task: M0.4 Engine I/O spike: spawn Stockfish and Lc0 from `crates/engine` on a worker thread, complete `uci`/`isready` handshake (including `--show-hidden` check for Lc0), stream throttled `info` lines into a Slint label, confirm clean shutdown, and log findings in `AGENTS.md`.
- First step: Confirm Stockfish and Lc0 binary paths (and Lc0 weights file path) on this Linux machine, then isolate the engine spike behind a temporary CLI flag (e.g. `--spike-engine <path> [args...]`) while keeping default unit tests deterministic and offline.

## Open issues and gotchas
- `lc0` is installed on this Linux machine but was noted as not yet on `PATH`; locate/confirm its path and weights file before running live Lc0 verification in M0.4 (and keep real-engine tests `#[ignore]`).
- Remember M0.4 is the final task of M0: after completing it, run the M0 `Done when:` gate checks and pause for user review before starting M1.

## Waiting on the user
- Before running the live Lc0 verification in M0.4, confirm (or locate) the `lc0` binary path and weights file if not discoverable on disk.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft` (clean board shell)
- `cargo run -p luft -- --spike-draw` (M0.3 input & 10 Hz arrow spike)
- `SLINT_BACKEND=headless SLINT_MCP_PORT=18766 cargo run -p luft --features dev-mcp -- --spike-draw`
