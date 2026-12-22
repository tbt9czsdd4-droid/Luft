# Handoff: 2026-12-22, M19.3 done

## State
- Milestone: **M19: Learn from Your Games**, planned and approved by the user. M19.1 to M19.3 are done, M19.4 is next.
- Latest release: **v0.1.12** (M18), published.
- Build and tests: green. **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## What landed (M19.3)
- `crates/app/src/retry.rs`: `RetrySession` (open mistake, status, found count). `AppState::retry()` exposes it; actions `RetryMistakes(side)`, `AnswerRetry(uci)`, `ShowRetrySolution`, `NextRetry`, `StopRetry`.
- `saved_best_line` in `crates/core/src/annotate.rs`.
- Nothing in the UI starts a session yet, so there is nothing to check by hand.

## Not yet released
- M19.1 to M19.3, and complete stderr lines in engine exit errors (`crates/engine/src/process.rs`).

## Not yet confirmed by the user
- The look of the M19.2 report strip: `cargo run -- tests/fixtures/lichess_game.pgn`; above the graph it shows White 99% and Black 76% with one `?!`, `?`, and `??` each for Black. At the minimum window height (420 px) it leaves no room for the move list while a status message is shown.

## Next
- **M19.4**: retry in the main window. No open user decisions; the choices for M19 are in `DECISIONS.md`. Consider splitting it (board input and hiding, then card and shortcuts).
- Board moves still go into the game: `click_square`, `play_ui_move`, and `choose_promotion` must answer the retry instead. Until then a board move ends the session.
- A plain left-click clears drawings, which is an edit and would end the session too.
- `Effect::SyncRetry` only redraws the board so far; the card belongs there. `begin_batch_run` ends a session without an effect.
- `StopRetry` restores the position only. View and engine state (analysis on/off, `searchmoves` filter, threat) are still to do.
- `SetAnalysis` still works during a session; `Space` must be redirected.

## Open issues and gotchas
- `cargo clippy --all-targets` covers only `crates/app`. On `luft-core` it reports three older errors in `crates/core/tests/pgn_fixtures.rs`.
- For UI checks without a compositor: build with `--features dev-mcp`, then run with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>` and a temporary `LUFT_CONFIG`; the MCP tool `take_screenshot` works there.
- Tests must not search the real computer: `UiController::with_sinks` uses `NoEngineFinder`; script one with `with_engine_finder`.
- GitHub's macOS runners can be out of capacity: a CI job `cancelled` after 15 minutes without starting is not a test failure; rerun it.
- Release builds are slow (fat LTO). For quick local ones, set `CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.
- The Windows and macOS parts of the engine search (M18.8) were never tried by hand.
- Deferred ideas: Polyglot book explorer, M9.5 move sounds, narrow-panel stats elision, 3D boards, scoresheet OCR, file drop.

## How to run
- Fastest full test run: build with `cargo test --workspace --no-run`, then start the crates (and each `luft-vision` test file) in parallel.
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo run --release -- tests/fixtures/lichess_study.pgn`
