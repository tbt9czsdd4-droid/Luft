# Handoff: 2026-12-23, M20.3 done, v0.1.13

## State
- Milestone: **M20: Fix and Slim Down**, planned from a full code audit (`DECISIONS.md`, "M20 plan"). Done: M20.1 to M20.3, and the separate cards for board and side panel (extra task, confirmed by the user).
- M20.3: `crates/app/src/atomic_write.rs` now saves config and PGN files. Checked in the running app on Linux.
- Release: **v0.1.13** (M19) is out. Everything after it is committed but not pushed.
- Build and tests: green (491 passed, 8 ignored). **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## Next
- **M20.4**: open PGN files that contain bad games. Start at `parse_pgn_bytes` (`crates/core/src/pgn.rs`) and its callers. Behaviour: `DECISIONS.md`, "M20 plan".

## For M20
- The chess and engine code needs no cleanup. Repetition sits in `crates/app/ui/*.slint` (41% of lines) and `crates/app/src/wiring/`.
- After M20.5, offer the user a release. Pushing and tagging need their explicit request.
- Open question, for M20.13 only: where recent files are stored.

## Open issues and gotchas
- To confirm on a Windows computer: starting an engine opens no console window (M20.2, checked only under Wine), the engine search (M18.8, also untried on macOS), saving (M20.3, also on macOS), and the gap above the two cards (also on macOS).
- `cargo clippy --all-targets` covers only `crates/app` (M20.12).
- For UI checks without a compositor: build with `--features dev-mcp`, then run with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>` and a temporary `LUFT_CONFIG`. It speaks JSON-RPC at `http://127.0.0.1:<port>/mcp` (`take_screenshot`, `click_element`, `drag_element`, `dispatch_key_event`, ...). Rows further down a page exist only once they are scrolled into view. It acts like a light desktop: a window that loses its dark palette shows black menu titles or scroll bars.
- That backend uses Slint's software renderer. For the real one (FemtoVG), run the same build with `SLINT_BACKEND=winit` and `SLINT_SCALE_FACTOR` in a nested `kwin_wayland --virtual`. Give `dbus-run-session` a `--config-file` without service directories, or desktop portals start there, crash, and leave core dumps.
- `/tmp` is a RAM disk with a quota: put large comparison builds into `target/`.
- Tests must not search the real computer: `UiController::with_sinks` uses `NoEngineFinder`; script one with `with_engine_finder`. `EngineRig` (`tests/mod.rs`) is a main window with a scripted engine.
- Git on Windows checks fixtures out with CRLF: tests must not search them for `\n`. Reproduce with `git clone -c core.autocrlf=true`.
- GitHub's macOS runners can be out of capacity: a CI job `cancelled` after 15 minutes without starting is not a test failure; rerun it.
- Release builds are slow (fat LTO). For quick local ones, set `CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.
- Known limit: at the minimum window height (420 px) the report strip leaves no room for the move list.
- Deferred ideas: narrow-panel stats elision, scoresheet OCR.

## How to run
- Fastest full check (about 30 s): build with `cargo test --workspace --no-run`, then start the test binaries (each `luft-vision` test file is one) and Clippy in parallel.
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo run --release -- tests/fixtures/lichess_study.pgn`
