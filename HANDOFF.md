# Handoff: 2026-12-27, M22.4 done

## Next task
Part 1 of "M22: Paste Anything" in `ROADMAP.md` (M22.1 to M22.4) is finished.

**Next for Claude: M22.5** (honest image test). The real screenshots are complete: 51 in `~/Pictures/luft-screenshots`, 24 of them the user's YouTube Shorts (11 clear, 11 hard, 2 in 3D; see `SOURCES.txt`). Only the 8 from Chess.com have FENs in `positions.txt`; read the others by eye, never with Luft, and ask about unclear ones.

**Postponed by the user (2026-12-27), so do not push:** the Windows check of M22.4 and the release. Bring them up at the release offer in M22.10. Then, each after a yes:
1. Set the version to 0.3.0 (proposed), push `main`, and run `gh workflow run release.yml`, which builds all packages without a release.
2. The user tries it on Windows: `target/check-m22.4/luft-check-m22.4.zip`.
3. After CI and the Windows check, push the tag.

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
