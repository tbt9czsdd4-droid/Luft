# Handoff: 2026-12-23, M21 finished; waiting for the user

## Next task
None before the user has decided:
1. **Review of M21** (milestone gate). The results are in `DECISIONS.md`, "M21 gate".
2. **Release:** yes or no, and the version. `Cargo.toml` says 0.1.14, which is skipped and never gets a tag, so the number must go up (proposal: 0.2.0). Steps: set the version in `Cargo.toml`, `cargo build` (updates `Cargo.lock`), commit, push `main`, wait for CI, then push the tag `v<version>`; `.github/workflows/release.yml` builds and publishes. Push only when the user asks.
3. The merged branch `graph-beside-board` still exists; ask before deleting it.

There is no milestone after M21 in `ROADMAP.md`.

## State
- `main` is pushed up to M20.10. CI passed there on Linux and Windows. The macOS job found no free runner twice, so nothing after v0.1.13 has been tested on macOS; the release needs such a runner too.
- `README.md` is new, with new pictures. It gives the download size of the next release (16 MB); v0.1.13 has 19 MB.
- The user's installed copy (`~/.local/bin/luft`) is the release build of M20.15; `target/release/luft` is M21.6, the current code. Both call themselves 0.1.14.
- Tests: 526 passed, 8 ignored. Always pass `LUFT_ASSETS_DIR=$PWD/assets`; otherwise the installed copy in `~/.local/share/luft/assets` is used.

## Tools in `target/` (not in git)
- `m20.10/check.sh`: formatting, Clippy, and all tests side by side (30 s).
- `m21.7/pictures.py [name part]`, then `compose.py`: the pictures of the README (15 s); `check_readme.py`: shortcuts, links, and names in the README against the code; `gate.py`, inside `m20.9/nested.sh`: start time and wakeups (60 s).
- `m20.10/menus.py`: `App` drives the app without a display; builds are in `m20.10/bin`, `luft-dev-m21.6` is current. Buttons have no labels there: `press_at` in `m21.7/drive.py` finds them by position.
- `m21.2/layout.py <scratch folder> <before> <after> [name part]`: Classic in two builds, compared to the pixel (40 s).
- `m21.6/shots.py`, `m21.6/bench/`, `m21.5/sheet.py`: Nibbler in four sizes, speed, sheet of pictures.

## Gotchas
- The user wants a finished release build whenever there is something to check by eye (3 minutes).
- `scripts/install-linux.sh` first deletes the installed `assets` folder. Ask before anything outside the project is deleted.
- After a Slint update, check the menu keys (M20.15 in `DECISIONS.md`).
- Tests that open or save a file need a config in a temporary folder, because this writes `recent_files`. Tests must not search the real computer for engines (`NoEngineFinder`).
- UI scripts must open copies of `tests/fixtures`: Ctrl+S overwrites the opened file.
- Not tried by hand on Windows and macOS: engine search, saving, native menu and its arrow keys; on Windows also the hidden console window of engines.
- `/tmp` is a RAM disk: put large builds into `target/`, and delete them after the task.
- Deferred: narrow-panel stats elision, scoresheet OCR.
