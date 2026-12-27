# Handoff: 2026-12-27, M22.13 done, M22.12 in progress

## Next task
**M22.12** (more varied training pieces) in `ROADMAP.md`: code written, weights not accepted yet, nothing committed. Then M22.10.

- **New:** `tools/train_vision/piece_families.py` (families that share stem and head, and figures that nobody can name), colours and shades in `piece_sources.py`, video buttons and see-through overlays in `board_synth.py`.
- **Start values** (weights of M22.8): `target/vision-test/m22.11.txt`. `choosing` 84.8%, so more than 88.8% is needed; trained sets 98.0%; real screenshots 51 of 52; wrong but rated sure: 14 for `choosing`.
- **Runs** (`target/vision-test/try-*.txt`): `c1`, only whole boards: 85.3%, real 47. `d1`, both steps: 88.2%, real 49, rated sure 6; not accepted. The last run goes on from `runs/d1-squares.lvis` with the overlays.
- The final group (`~/Pictures/luft-test-sets`) is private and not scored. Do not look at it or at `target/vision-test/final`. Run `--final` only once, with the old and the new weights, when a run meets all conditions.
- Start `board_test.py` only with `uv run tools/train_vision/board_test.py`, not with the Python of the training.
- Accepted weights go to `assets/models/chess_piece_cnn_v1.lvis`; also update `assets/models/LICENSE` and `tools/train_vision/README.md`.

**For M22.10:** covered or cut boards are rated sure too often (79 of 336). See M22.8 in `DECISIONS.md`. New README pictures: there are 16 piece sets now.

**Postponed by the user (2026-12-27), so do not push:** the Windows check of M22.4 and the release. Bring them up in M22.10. Then, each after a yes:
1. Set the version to 0.3.0 (proposed), push `main`, and run `gh workflow run release.yml`, which builds all packages without a release.
2. The user tries it on Windows: `target/check-m22.4/luft-check-m22.4.zip`.
3. After CI and the Windows check, push the tag.

## State
- M22.1 to M22.9, M22.11, and M22.13 are committed but not pushed.
- Tests: 586 passed.
- Release 0.2.0 is on GitHub. `~/.local/bin/luft` is the same build, without M22.
- For the next release, the version is in `Cargo.toml`, `Cargo.lock`, and `assets/macos/Info.plist`. No free macOS runner: `gh run rerun <id> --failed`.

## Tools
- `scripts/check-fast.sh`: formatting, Clippy, and all tests side by side. For `check.sh` and plain `cargo test`, set `LUFT_ASSETS_DIR=$PWD/assets`.
- `tools/ui` (see its `README.md`): drive the app without a display.

## Gotchas
- `headless_low_nibbler_area_shows_moves_instead_of_the_graph` often fails when all tests run at once, and passes alone.
- `target/` grows fast. Delete what you put there, but not `target/` itself and not with `cargo clean`: it is a Btrfs subvolume. Keep scripts in `tools/`, without personal paths.
- For checks by eye, have a release build and test files ready in `target/check-<task>`.
- Ask before deleting anything outside the project.
- After a Slint update, check the menu keys (M20.15 in `DECISIONS.md`).
- Tests that open or save a file need a config in a temporary folder and must not search for real engines (`NoEngineFinder`).
- UI scripts must open copies of `tests/fixtures`: Ctrl+S overwrites the opened file.
- Not tried by hand on macOS: engine search, saving, native menu, copied files.
- Deferred: narrow-panel stats elision, Polyglot opening books (M16).
