# Handoff: 2026-12-22, M19.6 done, milestone review open

## State
- Milestone: **M19: Learn from Your Games**. All tasks are done; the milestone gate waits for the user's review. No next milestone is planned yet.
- Latest release: **v0.1.12** (M18), published.
- Build and tests: green. **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## What landed (M19.5, M19.6)
- An answer stays on the board while it is checked, a correct one until the next mistake or `Esc` (requested by the user): `RetrySession::shown_answer`, drawn as a `BoardPreview` by `UiController::retry_preview`. The game does not change.
- `RetrySession::wanted_search` (`crates/app/src/retry.rs`) names the search a session needs; `controller/retry.rs` builds it and hands back the result, `sync_engine` runs it.
- `SearchRequest::min_multipv` (`crates/engine/src/search.rs`) raises `MultiPV` for one search; `SearchMachine` sets it back.
- `UiController::retry_analysis` is present while an engine runs only for the session; it is shut down with it.

## Not yet released
- M19.1 to M19.6, and complete stderr lines in engine exit errors (`crates/engine/src/process.rs`).

## Visual checks
- M19.5: the user confirmed the visual check in the real window (2026-12-22). Game for it: `tests/fixtures/retry_check.pgn`.
- M19.6: checked in the real app without a display (Stockfish, Lc0). **The user has not looked at it yet:** run `target/release/luft tests/fixtures/retry_check.pgn`, press `F`, `R`. Pawn d7-d5 stays for about 1 s, then goes back; queen d8-e7 stays, without an arrow, until `Space`; `Space` again shows a solution with an arrow; `Esc` returns to the start position.
- The installed `~/.local/bin/luft` is older and has no retry.
- Known limit: at the minimum window height (420 px) the report strip leaves no room for the move list while a status message is shown.

## Next
- The user checks M19.6. Then: a release (v0.1.13), or planning the next milestone.

## Open issues and gotchas
- `luft` has no `--version`: unknown options only warn, and the window opens.
- `cargo clippy --all-targets` covers only `crates/app`. On `luft-core` it reports three older errors in `crates/core/tests/pgn_fixtures.rs`.
- For UI checks without a compositor: build with `--features dev-mcp`, then run with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>` and a temporary `LUFT_CONFIG`; the MCP tools `take_screenshot`, `dispatch_key_event`, and `drag_element` work there.
- Tests must not search the real computer: `UiController::with_sinks` uses `NoEngineFinder`; script one with `with_engine_finder`.
- GitHub's macOS runners can be out of capacity: a CI job `cancelled` after 15 minutes without starting is not a test failure; rerun it.
- Release builds are slow (fat LTO). For quick local ones, set `CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.
- The Windows and macOS parts of the engine search (M18.8) were never tried by hand.
- Deferred ideas: Polyglot book explorer, M9.5 move sounds, narrow-panel stats elision, 3D boards, scoresheet OCR, file drop.

## How to run
- Fastest full test run: build with `cargo test --workspace --no-run`, then start the crates (and each `luft-vision` test file) in parallel.
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo run --release -- tests/fixtures/lichess_study.pgn`
