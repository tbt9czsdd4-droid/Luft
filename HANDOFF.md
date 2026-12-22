# Handoff: 2026-12-22, M19.1 done

## State
- Milestone: **M19: Learn from Your Games**, planned and approved by the user. M19.1 is done, M19.2 is next.
- Latest release: **v0.1.12** (M18), published.
- Build and tests: green. **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## What landed in M19.1
- `crates/core/src/report.rs`: `game_report(tree, evals)` returns a `GameReport` with one `SideReport` per side (`accuracy: Option<f64>`, `inaccuracies`, `mistakes`, `blunders`).
- `crates/app/src/eval_graph.rs`: `project_game_report(tree, analysis)`; it shares the evaluation lookup `main_line_evals` with the graph.
- `NodeAnnotations::marked_mistake` is now the one definition of a marked move for the `M` key, graph, and report.
- Nothing is visible in the UI yet.

## Not yet released
- M19.1, and complete stderr lines in engine exit errors (`crates/engine/src/process.rs`).

## Verification
- `fmt`, `clippy`, and all tests pass. No manual check: the task has no UI.
- `cargo clippy --all-targets` covers only `crates/app` (the default member). Run on `luft-core`, it reports three older errors in `crates/core/tests/pgn_fixtures.rs`; left alone.

## Next
- **M19.2**: report strip above the eval graph. No open user decisions; the choices for M19 are in `DECISIONS.md`.
- Hints: a side without moves has `accuracy: None`. A custom start position without its own evaluation gives no report, for example after saving and reopening such a game. Counts come from the marks, so they are zero if a game is fully evaluated but was never annotated.

## Open issues and gotchas
- For UI checks without a compositor: build with `--features dev-mcp`, then run with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>` and a temporary `LUFT_CONFIG`; the MCP tool `take_screenshot` works there.
- Tests must not search the real computer: `UiController::with_sinks` uses `NoEngineFinder`; script one with `with_engine_finder`.
- GitHub's macOS runners can be out of capacity: a CI job that ends as `cancelled` after 15 minutes without starting is not a test failure; rerun it.
- Release builds are slow (fat LTO). For quick local ones, set `CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.
- The Windows and macOS parts of the engine search (M18.8) were never tried by hand; only CI covers them.
- Deferred post-v1 ideas: Polyglot `.bin` book explorer, M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR, file drop once Slint supports it.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo run --release -- tests/fixtures/lichess_study.pgn`
