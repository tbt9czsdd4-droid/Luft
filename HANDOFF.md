# Handoff: 2026-12-22, M19.2 done

## State
- Milestone: **M19: Learn from Your Games**, planned and approved by the user. M19.1 and M19.2 are done, M19.3 is next.
- Latest release: **v0.1.12** (M18), published.
- Build and tests: green. **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## What landed
- M19.1: `crates/core/src/report.rs`, `game_report(tree, evals)`: accuracy and mistake counts per side. `NodeAnnotations::marked_mistake` is the one definition of a marked move for the `M` key, graph, and report.
- M19.2: `EvalGraphView::report`, computed with the graph; `sync_report_strip` in `controller/analysis_view.rs`; `SideReportRow` in `ui/main.slint`.

## Not yet released
- M19.1, M19.2, and complete stderr lines in engine exit errors (`crates/engine/src/process.rs`).

## Verification
- `fmt`, `clippy`, and all tests pass. Checked by headless screenshot at 640x420 and 1020x700 with a 260 px panel.
- **Not yet confirmed by the user:** the look of the strip. Run `cargo run -- tests/fixtures/lichess_game.pgn`; above the graph it shows White 99% and Black 76% with one `?!`, `?`, and `??` each for Black.
- At the minimum window height (420 px) the strip leaves no room for the move list while a status message is shown.
- `cargo clippy --all-targets` covers only `crates/app`. Run on `luft-core`, it reports three older errors in `crates/core/tests/pgn_fixtures.rs`; left alone.

## Next
- **M19.3**: retry session logic, without UI. No open user decisions; the choices for M19 are in `DECISIONS.md`.
- Hint: a custom start position without its own evaluation gives no report, and a game that was evaluated but never annotated has zero counts.

## Open issues and gotchas
- For UI checks without a compositor: build with `--features dev-mcp`, then run with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>` and a temporary `LUFT_CONFIG`; the MCP tool `take_screenshot` works there.
- Tests must not search the real computer: `UiController::with_sinks` uses `NoEngineFinder`; script one with `with_engine_finder`.
- GitHub's macOS runners can be out of capacity: a CI job that ends as `cancelled` after 15 minutes without starting is not a test failure; rerun it.
- Release builds are slow (fat LTO). For quick local ones, set `CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.
- The Windows and macOS parts of the engine search (M18.8) were never tried by hand; only CI covers them.
- Deferred post-v1 ideas: Polyglot `.bin` book explorer, M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR, file drop once Slint supports it.

## How to run
- Fastest full test run: build with `cargo test --workspace --no-run`, then start the crates (and each `luft-vision` test file) in parallel.
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo run --release -- tests/fixtures/lichess_study.pgn`
