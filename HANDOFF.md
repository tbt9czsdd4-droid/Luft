# Handoff: 2026-12-27, M22.14 done, M22 complete

## Next task
**The user reviews M22 and decides on the release.** No new milestone before that; after it, "Future growth" in `ROADMAP.md` has the ideas.

Release, each step after a yes:
1. Set the version to 0.3.0 (proposed) in `Cargo.toml`, `Cargo.lock`, and `assets/macos/Info.plist`; push `main`; run `gh workflow run release.yml`, which builds all packages without a release.
2. The user tries the Windows package (copied files of M22.4 above all). `target/check-m22.4/luft-check-m22.4.zip` is too old for this.
3. After CI and the Windows check, push the tag. `README.md` says "about 16 MB": compare with the new packages.

## Milestone check of M22 (2026-12-27)
- Paste: all 42 cases give the expected result.
- Boards fully right: 88.6% of `choosing`; 82.9% of the final group, 96.6% without its three unusual sets (measured once, in M22.12).
- Wrong but sure: 0 for normal boards, 2 of 336 covered ones (accepted by the user).
- Real screenshots: 96.2%. Time per picture: 127 ms, slowest 193.
- Start 22 ms and 16 wakeups in 8 s at rest, both as in 0.2.0.
- Not tried: Windows by hand, and macOS at all.

## State
- Pushed up to `af73689` (M22.15); the commits after it are local. Ask before every push. CI run 52156724685: Linux and Windows passed; macOS was still waiting for a runner.
- Tests: 594 passed.
- Release 0.2.0 is on GitHub. `~/.local/bin/luft` is the same build, without M22.
- No free macOS runner: `gh run rerun <id> --failed`.

## Tools
- `scripts/check-fast.sh`: formatting, Clippy, and all tests side by side. For `check.sh` and plain `cargo test`, set `LUFT_ASSETS_DIR=$PWD/assets`.
- `tools/ui` (see its `README.md`): drive the app without a display; pictures for `README.md`.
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
