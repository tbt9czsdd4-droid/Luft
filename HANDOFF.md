# Handoff: 2026-12-27, M22.11 done

## Next task
**M22.12** (more varied training pieces) in `ROADMAP.md`. Then M22.10.

- **Start values** (weights of M22.8): `target/vision-test/m22.11.txt`. `choosing` 84.8%, so more than 88.8% is needed; trained sets 98.0%; real screenshots 51 of 52; wrong but rated sure: 14 for `choosing`, 1 drawn page.
- The new final group (`~/Pictures/luft-test-sets`) is private and not scored. Whoever trains must not look at it or at `target/vision-test/final`. Never train with it or `choosing`. Run `--final` only once, at the end, with the old and the new weights.
- Start `board_test.py` only with `uv run tools/train_vision/board_test.py` (one minute), not with the Python of the training, which draws other pictures (M22.11 in `DECISIONS.md`).
- Training: `train.py` (26 minutes, 41 GB of disk space), then `train_boards.py` (5 minutes); see `tools/train_vision/README.md`.
- In the board test, "told, wrong" (side to move) must stay 0.

**For M22.10:** covered or cut boards are rated sure too often (79 of 336). See M22.8 in `DECISIONS.md`.

**Postponed by the user (2026-12-27), so do not push:** the Windows check of M22.4 and the release. Bring them up in M22.10. Then, each after a yes:
1. Set the version to 0.3.0 (proposed), push `main`, and run `gh workflow run release.yml`, which builds all packages without a release.
2. The user tries it on Windows: `target/check-m22.4/luft-check-m22.4.zip`.
3. After CI and the Windows check, push the tag.

## State
- M22.1 to M22.9 and M22.11 are committed but not pushed.
- Tests: 586 passed.
- Release 0.2.0 is on GitHub. `~/.local/bin/luft` is the same build, without M22.
- For the next release, the version is in `Cargo.toml`, `Cargo.lock`, and `assets/macos/Info.plist`. Push `main`, wait for CI, then push the tag. No free macOS runner: `gh run rerun <id> --failed`.

## Tools
- `scripts/check-fast.sh`: formatting, Clippy, and all tests side by side. For `check.sh` and plain `cargo test`, set `LUFT_ASSETS_DIR=$PWD/assets`.
- `tools/ui` (see its `README.md`): drive the app without a display. For real pasting, run a script in `nested.sh`, give the app its `WAYLAND_DISPLAY`, and wait until `wl-paste` returns the content.

## Gotchas
- `headless_low_nibbler_area_shows_moves_instead_of_the_graph` often fails when all tests run at once, and passes alone.
- `target/` grows fast. Delete what you put there, but not `target/` itself and not with `cargo clean`: it is a Btrfs subvolume. Keep scripts in `tools/`, without personal paths.
- Put plans and summaries into the reply. For checks by eye, have a release build and test files ready in `target/check-<task>`.
- Ask before deleting anything outside the project (`scripts/install-linux.sh` deletes the installed `assets`).
- After a Slint update, check the menu keys (M20.15 in `DECISIONS.md`).
- Tests that open or save a file need a config in a temporary folder and must not search for real engines (`NoEngineFinder`).
- UI scripts must open copies of `tests/fixtures`: Ctrl+S overwrites the opened file.
- Not tried by hand on macOS: engine search, saving, native menu and its arrow keys, copied files.
- Deferred: narrow-panel stats elision, Polyglot opening books (M16).
