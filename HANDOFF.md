# Handoff: 2026-12-23, release 0.2.0

## Next task
None planned: M21 is accepted by the user, and `ROADMAP.md` has no milestone after it. Ask the user what comes next.

## Release 0.2.0 (user, 2026-12-23)
- The user asked for this release. It is the first one after v0.1.13; 0.1.14 never got a tag.
- Order: push `main`, wait until CI has passed on all three systems, then push the tag `v0.2.0`. `.github/workflows/release.yml` builds and publishes.
- Check with `gh release view v0.2.0`. If it does not exist, look at `gh run list`: GitHub sometimes has no free macOS runner; then start the job again (`gh run rerun <id> --failed`).

## State
- The user's installed copy (`~/.local/bin/luft`) is the release build of 0.2.0; its assets are the same as in the project.
- For the next release, the version is in `Cargo.toml`, `Cargo.lock`, and `assets/macos/Info.plist`.
- Tests: 526 passed, 8 ignored. Always pass `LUFT_ASSETS_DIR=$PWD/assets`; otherwise the installed copy in `~/.local/share/luft/assets` is used.

## Tools in `target/` (not in git)
- `m20.10/check.sh`: formatting, Clippy, and all tests side by side (30 s).
- `m21.7/pictures.py [name part]`, then `compose.py`: the pictures of the README (15 s); `check_readme.py`: shortcuts, links, and names in the README against the code; `gate.py`, inside `m20.9/nested.sh`: start time and wakeups (60 s).
- `m20.10/menus.py`: `App` drives the app without a display; builds are in `m20.10/bin`, `luft-dev-m21.6` is current. Buttons have no labels there: `press_at` in `m21.7/drive.py` finds them by position.
- `m21.2/layout.py <scratch folder> <before> <after> [name part]`: Classic in two builds, compared to the pixel (40 s).
- `m21.6/shots.py`, `m21.6/bench/`, `m21.5/sheet.py`: Nibbler in four sizes, speed, sheet of pictures.

## Gotchas
- The user wants a finished release build whenever there is something to check by eye (3 minutes).
- `scripts/install-linux.sh` first deletes the installed `assets` folder. Ask before anything outside the project is deleted: if only the program changed, copy just that.
- After a Slint update, check the menu keys (M20.15 in `DECISIONS.md`).
- Tests that open or save a file need a config in a temporary folder, because this writes `recent_files`. Tests must not search the real computer for engines (`NoEngineFinder`).
- UI scripts must open copies of `tests/fixtures`: Ctrl+S overwrites the opened file.
- Not tried by hand on Windows and macOS: engine search, saving, native menu and its arrow keys; on Windows also the hidden console window of engines.
- `/tmp` is a RAM disk: put large builds into `target/`, and delete them after the task.
- Deferred: narrow-panel stats elision, scoresheet OCR.
