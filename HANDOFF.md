# Handoff: 2026-12-27, M22.6 done

## Next task
**M22.7** (better training pictures) in "M22: Paste Anything" of `ROADMAP.md`. It needs `uv sync --project tools/train_vision` (3.2 GB) and a long training run on the graphics card. Compare with the numbers of M22.5 in `DECISIONS.md` (same test pictures).

**Open:** the user's check by eye of M22.6 (pictures in `target/check-m22.6`): the note below "Side to move" in the board editor.

**Postponed by the user (2026-12-27), so do not push:** the Windows check of M22.4 and the release. Bring them up at the release offer in M22.10. Then, each after a yes:
1. Set the version to 0.3.0 (proposed), push `main`, and run `gh workflow run release.yml`, which builds all packages without a release.
2. The user tries it on Windows: `target/check-m22.4/luft-check-m22.4.zip`.
3. After CI and the Windows check, push the tag.

## State
- M22.1 to M22.6 are committed but not pushed.
- `uv run tools/train_vision/board_test.py` measures whole boards in about 35 s (see `tools/train_vision/README.md`). Never use `--final` before the end of M22.8, and never train with the groups `choosing` or `final`.
- In the board test, "told, wrong" (side to move, M22.6) must stay 0.
- Tests: 572 passed, 10 ignored.
- Release 0.2.0 is on GitHub for all three systems. `~/.local/bin/luft` is the same build, without M22.
- For the next release, the version is in `Cargo.toml`, `Cargo.lock`, and `assets/macos/Info.plist`. Push `main`, wait for CI, then push the tag. If GitHub has no free macOS runner: `gh run rerun <id> --failed`.

## Tools
- `scripts/check-fast.sh`: formatting, Clippy, and all tests side by side. For `check.sh` and plain `cargo test`, set `LUFT_ASSETS_DIR=$PWD/assets`.
- `tools/ui` (see its `README.md`): drive the app without a display. To try real pasting, run a script in `nested.sh`, give the app its `WAYLAND_DISPLAY`, and wait until `wl-paste` returns the content. Close the game picker before the next paste, as it takes the keys.

## Gotchas
- `headless_low_nibbler_area_shows_moves_instead_of_the_graph` often fails when all tests run at once, and passes alone. Not examined yet.
- `target/` grows fast. Delete what you put there, but not `target/` itself and not with `cargo clean`: it is a Btrfs subvolume. Keep scripts in `tools/`, without personal paths (public repository).
- The user works in the terminal: put plans and summaries into the reply. For checks by eye, have a release build and the test files ready, in `target/check-<task>`.
- Ask before deleting anything outside the project (`scripts/install-linux.sh` deletes the installed `assets`).
- After a Slint update, check the menu keys (M20.15 in `DECISIONS.md`).
- Tests that open or save a file need a config in a temporary folder and must not search for real engines (`NoEngineFinder`).
- UI scripts must open copies of `tests/fixtures`: Ctrl+S overwrites the opened file.
- Not tried by hand on macOS: engine search, saving, native menu and its arrow keys, copied files.
- `/tmp` is a RAM disk: put large builds into `target/`.
- Deferred: narrow-panel stats elision, Polyglot opening books (M16).
