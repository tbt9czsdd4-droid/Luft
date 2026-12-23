# Handoff: 2026-12-23, M20 planned, v0.1.13

## State
- Milestone: **M20: Fix and Slim Down**, planned from a full code audit; the user accepted its recommendations (`DECISIONS.md`, "M20 plan"). No task is started.
- Release: **v0.1.13** (M19) is out. M19 is complete and reviewed by the user.
- Build and tests: green (479 passed, 8 ignored). **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## Next
- **M20.1**: two crashes on multi-byte characters, and lost backslashes in engine arguments.
- The audit reproduced them through `UiController`, which also suits the tests: dispatch `Action::ApplySmartPaste("https://lichess.org/study/éabc")`; put an identity with a Chinese option name into `probe_cache` and call `sync_engine_preferences`; call `invoke_engine_args_submitted` with the text the field already shows and compare `config.toml`.

## For M20
- The chess and engine code needs no cleanup. Repetition sits in `crates/app/ui/*.slint` (41% of lines) and `crates/app/src/wiring/`.
- After M20.5, offer the user a release. Pushing and tagging need their explicit request.
- Open question, for M20.13 only: where recent files are stored.

## Open issues and gotchas
- `cargo clippy --all-targets` covers only `crates/app` (M20.12).
- For UI checks without a compositor: build with `--features dev-mcp`, then run with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>` and a temporary `LUFT_CONFIG`; the MCP tools `take_screenshot`, `dispatch_key_event`, and `drag_element` work there. Its menu bar shows the light-theme bug of M20.2.
- `/tmp` is a RAM disk with a quota: put large comparison builds into `target/`.
- Tests must not search the real computer: `UiController::with_sinks` uses `NoEngineFinder`; script one with `with_engine_finder`.
- Git on Windows checks fixtures out with CRLF: tests must not search them for `\n`. Reproduce with `git clone -c core.autocrlf=true`.
- GitHub's macOS runners can be out of capacity: a CI job `cancelled` after 15 minutes without starting is not a test failure; rerun it.
- Release builds are slow (fat LTO). For quick local ones, set `CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.
- The Windows and macOS parts of the engine search (M18.8) were never tried by hand.
- Known limit: at the minimum window height (420 px) the report strip leaves no room for the move list while a status message is shown.
- Deferred ideas: narrow-panel stats elision, scoresheet OCR.

## How to run
- Fastest full test run: build with `cargo test --workspace --no-run`, then start the crates (and each `luft-vision` test file) in parallel.
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo run --release -- tests/fixtures/lichess_study.pgn`
