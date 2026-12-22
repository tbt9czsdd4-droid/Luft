# Handoff: 2026-12-22, M18.7 complete

## State
- Milestone: **M18: Everyday Comfort**, `M18.1`-`M18.7` done, `M18.8` next (the last task, then the milestone gate).
- Latest release: **v0.1.11** (M17). Everything since is committed locally, not pushed.
- Build and tests: green. **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## What landed in M18.7
- `luft game.pgn`: `crates/app/src/cli.rs` (arguments), `Action::OpenPgnFile`, `FileIoRequest::ReadPgnFile`, `open_startup_file` in `controller/import.rs`.
- Linux: `MimeType` and `Exec=luft %f` in `assets/desktop/luft.desktop`; `install-linux.sh` keeps `%f` when it writes the absolute path.
- macOS "Open With" and file drop are not supported by Slint/winit; reasons are in `DECISIONS.md`, user instructions in the README.

## Verification
- `fmt`, `clippy`, and all tests pass.
- The real binary, run headlessly, was checked by screenshot or log with a single game, a multi-game file, a missing, broken, and empty file, a folder, non-PGN files, and a broken config.
- The installer was run into a temporary prefix: `gio mime` lists Luft for PGN files.
- **Open, for the user:** double-click or "Open With" in the real file manager after reinstalling.
- **Not tested:** Windows "Open with", and any launch with a file on macOS. AppKit may itself treat a file argument as an open request and show an error dialog.

## Next
- **M18.8** (one-click engine setup). Before implementing, confirm the placement and wording of the offer with the user, as the milestone scope asks. Search and `Threads`/`Hash` detection must stay off the UI thread, and nothing may be added or launched without a click.

## Open issues and gotchas
- For UI checks without a compositor: build with `--features dev-mcp`, then run with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>` and a temporary `LUFT_CONFIG`; the MCP tool `take_screenshot` works there.
- Flaky under load, both in `crates/engine` `process::tests`: `handshake_sends_advertised_options_and_flushes_queued_commands` and `probe_engine_discovers_options_and_relaunches_lc0_with_show_hidden`. The mock's stderr arrives on a separate reader thread and can be missed. Run the engine tests alone. The probe case may also drop the stderr text from a real error message; worth a small fix.
- GitHub's macOS runners can be out of capacity: a CI job that ends as `cancelled` after 15 minutes without starting is not a test failure; rerun it.
- Release builds are slow (fat LTO). For quick local ones, set `CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.
- Deferred post-v1 ideas: Polyglot `.bin` book explorer, M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR, file drop once Slint supports it.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo run --release -- tests/fixtures/lichess_study.pgn`
