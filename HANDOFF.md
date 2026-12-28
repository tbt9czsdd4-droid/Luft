# Handoff: 2026-12-28, shorter README

## Next task
**The user looks at the new `README.md`** (M22.16, committed but not pushed). GitHub shows it after the next push; ask first.

After that, **the user tries 0.3.0 on Windows** (after the next dual boot; copied files of M22.4 above all). Then ask what comes next: no milestone is planned, "Future growth" in `ROADMAP.md` has the ideas.

## Milestone check of M22 (2026-12-27)
- Paste: all 42 cases give the expected result.
- Boards fully right: 88.6% of `choosing`; 82.9% of the final group, 96.6% without its three unusual sets (measured once, in M22.12).
- Wrong but sure: 0 for normal boards, 2 of 336 covered ones (accepted by the user).
- Real screenshots: 96.2%. Time per picture: 127 ms, slowest 193.
- Start 22 ms and 16 wakeups in 8 s at rest, both as in 0.2.0.
- Not tried by hand: Windows and macOS.

## State
- Release 0.3.0 is on GitHub, tag `v0.3.0` on `a510c54`; CI passed on Linux, Windows, and macOS. Later commits are local. Ask before every push.
- Tests: 594 passed. M22.16 changed no Rust code.
- `~/.local/bin/luft` is the released Linux package 0.3.0, so `gate.py` compares with it.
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
