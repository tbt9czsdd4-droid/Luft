# Handoff: 2026-12-28, M23 finished

## Next task
1. **The user looks at M23** (`target/release/luft target/check-accuracy-strip/game.pgn`): `L` switches the layout, and both layouts have accuracy bars, Classic in windows from about 1,100 px of width on. Pictures of Classic: `target/check-accuracy-strip/result-classic.png`.
2. The user tries 0.3.0 on Windows after the next dual boot (copied files of M22.4 above all).

No other milestone is planned; "Future growth" in `ROADMAP.md` has the ideas.

## State
- M23.1 to M23.3 are committed on `main` but not pushed. Ask before every push.
- Before the next release: name `L` in `README.md`, and take `hero.webp` and `layout-nibbler.png` again, because they show the old accuracy panel.
- Release 0.3.0 is on GitHub, tag `v0.3.0` on `a510c54`. `~/.local/bin/luft` is its Linux package, so `gate.py` compares with it.
- Tests: 596 passed. Classic against M23.2: only the bars and the start of the word "accuracy" differ.
- Known, older than M23: a key that changes a check mark (`A`, `B`, `L`) while its menu is open leaves the old mark, and Esc no longer closes that menu.
- `target/ui` is empty, so run `tools/ui/build.sh` before the UI scripts.
- No free macOS runner: `gh run rerun <id> --failed`.

## Tools
- `scripts/check-fast.sh`: formatting, Clippy, and all tests side by side. For `check.sh` and plain `cargo test`, set `LUFT_ASSETS_DIR=$PWD/assets`.
- `tools/ui` (see its `README.md`): drive the app without a display; pictures for `README.md`. Take the first one (`hero`) alone and look at it: the arrows differ a little each time.
- Board test: only `uv run tools/train_vision/board_test.py`; compare with `target/vision-test/m22.10.txt`. The final group is used up: no `--final`, and never look at its pictures (`~/Pictures/luft-test-sets`, `target/vision-test/final`), train with them, or set limits by them.

## Gotchas
- `target/` is a Btrfs subvolume and grows fast: delete what you put there, but not `target/` itself and not with `cargo clean`. Keep scripts in `tools/`, without personal paths.
- For checks by eye, have a release build and test files ready in `target/check-<task>`.
- Ask before deleting anything outside the project.
- After new weights, the reference values in `crates/vision/src/cnn.rs` must come from `run_lvis_numpy`, never from Rust.
- After a Slint update, check the menu keys (M20.15 in `DECISIONS.md`).
- Tests that check the place of the moves need their own `opening_index` or a hidden opening name.
- Tests that open or save a file need a config in a temporary folder and must not search for real engines (`NoEngineFinder`).
- UI scripts must open copies of `tests/fixtures`: Ctrl+S overwrites the opened file.
- Not tried by hand on macOS: engine search, saving, native menu, copied files.
- Deferred: narrow-panel stats elision, Polyglot opening books (M16).
