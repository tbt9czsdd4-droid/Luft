# Handoff: 2026-12-23, M21.5 done, its look not yet confirmed; next is M21.6

## Next task
First ask the user whether both layouts passed their check by eye (M21.5 ends with it) and fix what they found. They were asked to look at: `target/release/luft`, View -> Layout, with and without an engine, a long comment, a retry session, the lower area dragged down, a small window.

Then **M21.6** of **M21: Nibbler Layout**: rewrite `README.md`, then ask about the release. It is the last task of M21, so the milestone's `Done when:` line follows: startup time and idle wakeups were not measured since M20, stepping was measured in M21.4, engine updates in M21.5 (`DECISIONS.md`).

## State
- **No release before M21 (user):** v0.1.14 is skipped, no tag. `README.md` is rewritten first (M21.6). `main` is pushed up to M20.10; push only when the user asks.
- The user's installed copy (`~/.local/bin/luft`) is the release build of M20.15; `target/release/luft` is M21.5. Both call themselves 0.1.14.
- Tests: 522 passed, 8 ignored. Always pass `LUFT_ASSETS_DIR=$PWD/assets`; otherwise the installed copy in `~/.local/share/luft/assets` is used.

## Tools in `target/` (not in git)
- `m20.10/check.sh`: formatting, Clippy, and all tests side by side.
- `m20.10/menus.py`: `App` drives the app without a display, with a fake `zenity`; builds are in `m20.10/bin`: `luft-dev-m21.5` is the newest. `GROUPS` and `SUBMENUS` still have the old File and View menus.
- `m21.2/layout.py <scratch folder> <before> <after> [name part]`: Classic in two builds, compared to the pixel (40 s).
- `m21.5/stockfish.py`, `states.py <scratch folder> <tag>`: Nibbler with the real Stockfish. `sheet.py`: labelled sheet of pictures.
- `m21.4/nibbler.py <scratch folder> <tag> [name part]`: the same layout with a fake engine at five sizes (15 s). `m21.4/text.py <scratch folder> <tag>`: clicks, menu, wheel, dragging in the running text. `m21.3/steps.py`: menu, Preferences.
- `m20.13/arrows.py`, `recent.py <scratch folder>`: menu keys; Open Recent and messages. Not during a build.
- `m20.9/nested.sh`: nested KWin.

## Gotchas
- The user wants a finished release build whenever there is something to check by eye (2.5 minutes).
- `scripts/install-linux.sh` first deletes the installed `assets` folder. Ask before anything outside the project is deleted: if only the program changed, copy just that.
- After a Slint update, check the menu keys (M20.15 in `DECISIONS.md`).
- Tests that open or save a file need a config in a temporary folder, because this writes `recent_files`.
- Untested on Windows: no console window when an engine starts (M20.2), `--help` in a console (M20.13). Untested on Windows and macOS: engine search, saving, native menu and its arrow keys, gap above the cards.
- UI scripts must open copies of `tests/fixtures`: Ctrl+S overwrites the opened file.
- UI checks: `--features dev-mcp`, run with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>` and a temporary `LUFT_CONFIG`.
- `/tmp` is a RAM disk: put large builds into `target/`, and delete them after the task; keep only the program.
- Tests must not search the real computer for engines (`NoEngineFinder`).
- Deferred: narrow-panel stats elision, scoresheet OCR.
