# Handoff: 2026-12-27, M22.4 done

## Next task
Part 1 of "M22: Paste Anything" in `ROADMAP.md` (M22.1 to M22.4) is finished. Open user decisions, in this order:
1. **Try M22.4 on Windows** (copy a `.pgn` file in the Explorer, `Ctrl+V` in Luft, then Save; test files are in `target/check-m22.4`). There is no Windows build yet: it needs a push of `main`, then `gh workflow run release.yml` builds the packages of all systems without a release. Ask before pushing.
2. **Release** after that (offered on 2026-12-27, no answer yet).
3. **About 30 real screenshots** for M22.5 (Chess.com, ChessBase, books, videos, phone), asked on 2026-12-27, no answer yet.

Then start **M22.5** (honest image test).

## State
- M22.1 to M22.4 are committed but not pushed. The user checked all four by eye on Linux.
- All 42 cases in `tests/fixtures/paste/cases.txt` give the expected result.
- Tests: 566 passed, 10 ignored. The 4 live tests (`live_smoke`) passed on 2026-12-27.
- Release 0.2.0 is on GitHub for all three systems. `~/.local/bin/luft` is the same build, without M22.
- For the next release, the version is in `Cargo.toml`, `Cargo.lock`, and `assets/macos/Info.plist`. Push `main`, wait for CI, then push the tag. If GitHub has no free macOS runner: `gh run rerun <id> --failed`.

## Tools
- `scripts/check-fast.sh`: formatting, Clippy, and all tests side by side, with the assets of the project. For `check.sh` and plain `cargo test`, set `LUFT_ASSETS_DIR=$PWD/assets`.
- `tools/ui` (see its `README.md`): drive the app without a display. To try real pasting, run a script in `nested.sh`, give the app its `WAYLAND_DISPLAY`, and wait until `wl-paste` returns the content. Files are copied with `wl-copy -t text/uri-list`. Close the game picker before the next paste, as it takes the keys.

## Gotchas
- `headless_low_nibbler_area_shows_moves_instead_of_the_graph` often fails when all tests run at once, and passes alone. Not examined yet.
- `target/` grows fast. Delete what you put there, but not `target/` itself and not with `cargo clean`: it is a Btrfs subvolume. Keep scripts in `tools/`, without personal paths (public repository).
- The user works in the terminal: put plans and summaries into the reply. For checks by eye, have a release build (3 minutes) and the test files ready, in `target/check-<task>`.
- Ask before deleting anything outside the project (`scripts/install-linux.sh` deletes the installed `assets`).
- After a Slint update, check the menu keys (M20.15 in `DECISIONS.md`).
- Tests that open or save a file need a config in a temporary folder and must not search for real engines (`NoEngineFinder`).
- UI scripts must open copies of `tests/fixtures`: Ctrl+S overwrites the opened file.
- Not tried by hand on macOS: engine search, saving, native menu and its arrow keys, copied files.
- `/tmp` is a RAM disk: put large builds into `target/`.
- Deferred: narrow-panel stats elision, Polyglot opening books (M16).
