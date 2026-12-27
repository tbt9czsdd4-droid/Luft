# Handoff: 2026-12-27, M22.15 repaired, Windows run open

## Next task
**M22.15** in `ROADMAP.md` is repaired, but one check is open: the tests must pass once on Windows on GitHub. That needs a push of `main` (ask the user). When it has passed, tick M22.15 and go on with **M22.14** (new `README.md`, Smart Paste in front) and the release.

- Cause: the test expected the strip with the opening name before the names were read in the background. Now it has its own names. Details are in `DECISIONS.md` (M22.15).

**For M22.14:** pictures that are read for sure now go straight to the board; `README.md` (l. 57) still says that the board editor always opens. Known weaknesses for the honest sentence: something lying over the board, old book pages, unusual piece sets.

**Postponed by the user (2026-12-27):** the Windows check of M22.4 and the release. Bring them up in M22.14. Then, each after a yes:
1. Set the version to 0.3.0 (proposed), push `main`, and run `gh workflow run release.yml`, which builds all packages without a release.
2. The user tries it on Windows: `target/check-m22.4/luft-check-m22.4.zip` (built before M22.10).
3. After CI and the Windows check, push the tag.

## State
- Not pushed yet: `5fc9fec`, M22.10, and M22.15. Ask before every push. CI: Linux and Windows passed before; macOS never got a runner, so M22 is untested there.
- Tests: 594 passed.
- Release 0.2.0 is on GitHub. `~/.local/bin/luft` is the same build, without M22.
- For the next release, the version is in `Cargo.toml`, `Cargo.lock`, and `assets/macos/Info.plist`. No free macOS runner: `gh run rerun <id> --failed`.

## Tools
- `scripts/check-fast.sh`: formatting, Clippy, and all tests side by side. For `check.sh` and plain `cargo test`, set `LUFT_ASSETS_DIR=$PWD/assets`.
- `tools/ui` (see its `README.md`): drive the app without a display.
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
