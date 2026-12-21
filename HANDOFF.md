# Handoff: 2026-12-21, M17.4 done (event-driven engine wakeups)

## State
- Milestone: **M17: Safe & Instant**, `M17.1`-`M17.4` complete, `M17.5`-`M17.6` open. **M18: Everyday Comfort** follows.
- Release baseline: **v0.1.10** (M16 complete). M17.1-M17.4 are committed but not released.
- Build and tests: green. **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## What landed in M17.4
- **`crates/engine/src/wake.rs`**: `EngineWaker` (coalesced callback, `begin_drain`/`mute`/`unmute`) and `EventSender`, used by `EngineProcess::spawn_with_waker` and `BatchRunner::spawn`. `bestmove`, ready, failures, and batch end always wake; other output is muted between repaints.
- **`crates/app/src/repaint.rs`**: `RepaintThrottle` (120 ms; the first result of a new search skips it).
- **`main.rs`**: the 150 ms poll timer and `engine_idle_flush_pending` are gone. The waker posts the Slint callback `engine-output-ready` -> `on_engine_output` (drain, then paint or hold back); the one-shot `engine_repaint_timer` -> `on_engine_repaint_due`. `drain_engine` collects stale UI parts in `EngineRefresh`; `paint_engine_output` repaints them. Batch board-following is applied only when painting.
- `poll_engine` is now a test-only helper (drain + paint at once).

## Verification
- Automated: `wake.rs`, `repaint.rs`, a mock-engine test in `process.rs`, and `headless_engine_wakeups_drive_search_and_throttled_repaints` in `main.rs`.
- Live (`live_engine_latency`, release, Stockfish, 3 threads): navigation to first arrow 0.5 ms median, excluding rendering (target < 50 ms); warm 40-ply batch at 100 ms/move 4.1 s (target < 4.6 s); 0 idle wakeups. Lc0 also passes (62 ms median).
- Real window in a virtual compositor: analysis starts, updates, and stops; main thread shows no activity at idle.
- **Pending:** the user's manual check of M17.4 (navigation feel, whole-game analysis with Follow).

## Next
- **M17.5** (keep earlier analysis when revisiting a node). No open blockers. `AnalysisCache::apply` clears alpha-beta entries on `Started`; `DrainReport::result_received` and `RepaintThrottle` decide when the first result is painted.

## Open issues and gotchas
- Flaky under load: `process::tests::handshake_sends_advertised_options_and_flushes_queued_commands` (engine) can miss the mock's stderr banner, which arrives on a separate reader thread.
- Deferred post-v1 ideas: Polyglot `.bin` book explorer, M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo test --release -p luft --bin luft live_engine_latency -- --ignored --nocapture`
- `cargo run --release`
