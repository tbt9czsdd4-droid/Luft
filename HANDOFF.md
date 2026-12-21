# Handoff: 2026-12-21, M17.5 done (earlier analysis kept on revisited nodes)

## State
- Milestone: **M17: Safe & Instant**, `M17.1`-`M17.5` complete, only `M17.6` open. **M18: Everyday Comfort** follows after the milestone gate.
- Release baseline: **v0.1.10** (M16 complete). M17.1-M17.5 are committed but not released.
- Build and tests: green. **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## What landed in M17.5
- **`crates/app/src/analysis.rs`**: for alpha-beta engines, a new search of an already analysed node collects in `AnalysisCache::catching_up`. `get()` (rows, arrows, eval bar, graph) keeps the earlier entry until the new search is as deep in every line, or completes. A stopped or lost search that has not caught up is dropped.
- **`main.rs`** `sync_analysis_view`: the header shows `catching up · depth 12 of 24 · 1.2M n/s` meanwhile.
- Unchanged: MCTS, `searchmoves`, threat searches, and the `clear()` calls on engine switch, eval-affecting options, and `MultiPV`.

## Verification
- Automated: new cache tests in `analysis.rs`, and `headless_revisited_node_keeps_earlier_analysis_until_the_new_search_catches_up` in `main.rs`.
- Live (`live_engine_latency`, release, Stockfish, 3 threads): 10 revisited nodes never lost their arrows; navigation to first arrow 0.45 ms median; warm 40-ply batch 4.1 s; 0 idle wakeups.
- **Pending:** the user's manual checks in a real window:
  - M17.5: `cargo run --release`, open a game, press `Space`, wait for depth ~25, press Right, wait a few seconds, press Left. Lines, arrows, bar, and graph appear at once and stay; the header reads "catching up" until the old depth is reached.
  - M17.4: navigation feel, whole-game analysis with Follow.

## Next
- **M17.6** (leaner release profile). No open blockers. Measure binary size, clean build time, and `perf_stress_benchmark` before and after. It is the last M17 task: afterwards run the milestone gate (`Done when:` line) and wait for the user's review.

## Open issues and gotchas
- Flaky under load: `process::tests::handshake_sends_advertised_options_and_flushes_queued_commands` (engine) can miss the mock's stderr banner, which arrives on a separate reader thread.
- Deferred post-v1 ideas: Polyglot `.bin` book explorer, M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo test --release -p luft --bin luft live_engine_latency -- --ignored --nocapture`
- `cargo run --release`
