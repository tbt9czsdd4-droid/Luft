# Handoff: 2026-12-27, M22.12 done

## Next task
**M22.10** (straight to the board) in `ROADMAP.md`: make "sure" trustworthy, then load sure boards without the board editor. Then M22.15 (unreliable test), M22.14 (new `README.md`, Smart Paste in front), and the release.

- **New weights** (run `e1`): the user accepted them although they narrowly miss the conditions; details under M22.12 in `DECISIONS.md`.
- **Start values:** `target/vision-test/m22.12.txt`, with one line per picture in `m22.12.tsv`. Wrong but rated sure: 5 for `choosing`, 1 drawn page.
- **Main problem:** covered or cut boards rated sure, 81 of 336 (real ones 0 of 14). Covered squares look empty.
- **The final group is used up**, so no more `--final`. Its pictures (`~/Pictures/luft-test-sets`, `target/vision-test/final`) stay private: never look at them, train with them, or set limits by them.
- Known weakness: old book pages ("Future growth" in `ROADMAP.md`).
- Start `board_test.py` only with `uv run tools/train_vision/board_test.py`, not with the Python of the training.
- After new weights, the reference values in `crates/vision/src/cnn.rs` must come from `run_lvis_numpy`, never from Rust.
- The wording and place of the message after loading ("Review", side to move) need the user's yes.

**Postponed by the user (2026-12-27):** the Windows check of M22.4 and the release. Bring them up in M22.14. Then, each after a yes:
1. Set the version to 0.3.0 (proposed), push `main`, and run `gh workflow run release.yml`, which builds all packages without a release.
2. The user tries it on Windows: `target/check-m22.4/luft-check-m22.4.zip`.
3. After CI and the Windows check, push the tag.

## State
- M22.1 to M22.9 and M22.11 to M22.13 are pushed to `main`, without a tag or release. Ask before every push. CI: Linux and Windows passed; macOS never got a runner, so M22 is untested there.
- Tests: 586 passed.
- Release 0.2.0 is on GitHub. `~/.local/bin/luft` is the same build, without M22.
- For the next release, the version is in `Cargo.toml`, `Cargo.lock`, and `assets/macos/Info.plist`. No free macOS runner: `gh run rerun <id> --failed`.

## Tools
- `scripts/check-fast.sh`: formatting, Clippy, and all tests side by side. For `check.sh` and plain `cargo test`, set `LUFT_ASSETS_DIR=$PWD/assets`.
- `tools/ui` (see its `README.md`): drive the app without a display.

## Gotchas
- `headless_low_nibbler_area_shows_moves_instead_of_the_graph` often fails when all tests run at once (M22.15).
- `target/` is a Btrfs subvolume and grows fast: delete what you put there, but not `target/` itself and not with `cargo clean`. Keep scripts in `tools/`, without personal paths.
- For checks by eye, have a release build and test files ready in `target/check-<task>`.
- Ask before deleting anything outside the project.
- After a Slint update, check the menu keys (M20.15 in `DECISIONS.md`).
- Tests that open or save a file need a config in a temporary folder and must not search for real engines (`NoEngineFinder`).
- UI scripts must open copies of `tests/fixtures`: Ctrl+S overwrites the opened file.
- Not tried by hand on macOS: engine search, saving, native menu, copied files.
- Deferred: narrow-panel stats elision, Polyglot opening books (M16).
