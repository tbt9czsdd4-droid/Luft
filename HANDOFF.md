# Handoff: 2026-12-22, M19.4 done

## State
- Milestone: **M19: Learn from Your Games**, planned and approved by the user. M19.1 to M19.4 are done, M19.5 is next and the last task.
- Latest release: **v0.1.12** (M18), published.
- Build and tests: green. **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## What landed (M19.4)
- Start with the Retry button in the report strip or `R` (`Action::RetryBottomSide`). Card: `project_retry_card` in `crates/app/src/retry.rs`, `RetryPanel` in `ui/main.slint`, synced in `controller/retry.rs`.
- `RetrySession::redirect` decides what each action does during a session; `answer_from_board` in `state.rs` turns board moves into `AnswerRetry`.
- The engine pauses during a session; position, move filter, and threat come back on `Esc`.

## Not yet released
- M19.1 to M19.4, and complete stderr lines in engine exit errors (`crates/engine/src/process.rs`).

## Visual checks
- M19.4: the user confirmed the retry card and answers in the real window (2026-12-22). Game for it: `tests/fixtures/retry_check.pgn` (3 mistakes per side).
- The installed `~/.local/bin/luft` is older and has no retry; run `target/release/luft` for visual checks.
- Known limit: at the minimum window height (420 px) the report strip leaves no room for the move list while a status message is shown.

## Next
- **M19.5**: accept other good moves with one short `searchmoves` search. No open user decisions.
- `sync_engine` stops every search while `state.retry()` is set; the comparison search needs its own way in. `answer` judges at once, so a "checking" status is needed in `RetryStatus`.
- `RetryStatus::Found` already carries its own line for answers other than the best move; the card text "is the best move!" must change for those.
- `RetrySession::new` skips mistakes without a known best move; the card must say when only the known best move is accepted.
- Then the milestone gate: check the "Done when" line, summarise, and wait for the user's review.

## Open issues and gotchas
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
