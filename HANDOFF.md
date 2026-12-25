# Handoff: 2026-12-25, after release 0.2.0

## Next task
None planned: M21 is accepted, 0.2.0 is released, and `ROADMAP.md` has no milestone after it. Ask the user what comes next. Ideas so far: try 0.2.0 by hand on Windows and macOS; a browser for local Polyglot opening books (deferred in M16).

## State
- Release 0.2.0 is on GitHub for all three systems (2026-12-23), and CI has passed. The user's installed copy (`~/.local/bin/luft`) is the same build.
- Clean-up of 2026-12-25: the compiler output in `target/` is deleted, and the useful scripts are now in `tools/ui` (see its `README.md`). The first build after this takes 1.5 minutes.
- Open questions to the user: delete the old `target/m20.*` and `target/m21*` folders (pictures, logs, used-up scripts), `tools/train_vision/.venv` (6.6 GB, `uv sync` brings it back), and the old packages in `dist/`; less debug information in dev builds (about half the size).
- For the next release, the version is in `Cargo.toml`, `Cargo.lock`, and `assets/macos/Info.plist`. Push `main`, wait for CI, then push the tag. GitHub sometimes has no free macOS runner; then start the job again (`gh run rerun <id> --failed`).
- Tests: 526 passed, 8 ignored.

## Tools
- `scripts/check-fast.sh`: formatting, Clippy, and all tests side by side, with the assets of the project. For `check.sh` and plain `cargo test`, set `LUFT_ASSETS_DIR=$PWD/assets`; otherwise the installed copy in `~/.local/share/luft/assets` is used.
- `tools/ui`: drive the app without a display, compare two builds to the pixel, make the README pictures, check the README, measure start time and speed. Buttons have no labels there: `press_at` in `drive.py` finds them by position.

## Gotchas
- `target/` grows fast. At the end of a task, delete what you put there. Never keep scripts there: put them into `tools/`, without personal paths (the repository is public).
- The user wants a finished release build whenever there is something to check by eye (3 minutes).
- `scripts/install-linux.sh` first deletes the installed `assets` folder. Ask before anything outside the project is deleted: if only the program changed, copy just that.
- After a Slint update, check the menu keys (M20.15 in `DECISIONS.md`).
- Tests that open or save a file need a config in a temporary folder, because this writes `recent_files`. Tests must not search the real computer for engines (`NoEngineFinder`).
- UI scripts must open copies of `tests/fixtures`: Ctrl+S overwrites the opened file.
- Not tried by hand on Windows and macOS: engine search, saving, native menu and its arrow keys; on Windows also the hidden console window of engines.
- `/tmp` is a RAM disk: put large builds into `target/`.
- Deferred: narrow-panel stats elision, scoresheet OCR.
