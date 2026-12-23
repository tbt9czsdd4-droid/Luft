# Handoff: 2026-12-23, M21.6 built on a branch; the user's check by eye is open

## Next task
**M21.6**, last step: the user looks at `target/release/luft` (branch `graph-beside-board`): eval graph beside the board, above the accuracy panel, and a larger board. If the user likes it, merge the branch into `main`. If not, `main` only gets the finding in `DECISIONS.md` and the ticked task; ask before deleting the branch.

Then **M21.7**: `README.md` (new: `+`/`-` with Lc0), the release question, and the milestone's `Done when:` line (startup time and idle wakeups not measured since M20).

## State
- **No release before M21 (user):** v0.1.14 is skipped, no tag. `README.md` comes first (M21.7). `main` is pushed up to M20.10; push only when the user asks.
- The user's installed copy (`~/.local/bin/luft`) is the release build of M20.15; `target/release/luft` is M21.6. Both call themselves 0.1.14. The user's window is 1625 x 1202 with a dragged `bottom_height`, so the larger board needs a double-click on the gap.
- Tests: 526 passed, 8 ignored. Always pass `LUFT_ASSETS_DIR=$PWD/assets`; otherwise the installed copy in `~/.local/share/luft/assets` is used.

## Tools in `target/` (not in git)
- `m20.10/check.sh`: formatting, Clippy, and all tests side by side (30 s).
- `m20.10/menus.py`: `App` drives the app without a display, with a fake `zenity`; builds are in `m20.10/bin`: `luft-dev-m21.6` is the newest. `GROUPS` and `SUBMENUS` still have the old File and View menus.
- `m21.2/layout.py <scratch folder> <before> <after> [name part]`: Classic in two builds, compared to the pixel.
- `m21.6/shots.py <scratch folder> <tag> new [name part]`: Nibbler in a long game with Stockfish and Lc0, four sizes (15 s). `m21.6/faults.sh <0-2>`: breaks the layout, tests must fail. `m21.6/bench/`: steps and engine updates, `build.sh old|new`. `m21.5/sheet.py`: labelled sheet of pictures.
- `m21.5/states.py`, `m21.4/nibbler.py`, `m21.4/text.py`, `m21.3/steps.py`: more states, sizes, running text, menu.
- `m20.13/arrows.py`, `recent.py <scratch folder>`: menu keys; Open Recent and messages. Not during a build.
- `m20.9/nested.sh`: nested KWin.

## Gotchas
- The user wants a finished release build whenever there is something to check by eye (3 minutes).
- `scripts/install-linux.sh` first deletes the installed `assets` folder. Ask before anything outside the project is deleted: if only the program changed, copy just that.
- After a Slint update, check the menu keys (M20.15 in `DECISIONS.md`).
- Tests that open or save a file need a config in a temporary folder, because this writes `recent_files`.
- Untested on Windows: no console window when an engine starts (M20.2), `--help` in a console (M20.13). Untested on Windows and macOS: engine search, saving, native menu and its arrow keys, gap above the cards.
- UI scripts must open copies of `tests/fixtures`: Ctrl+S overwrites the opened file.
- UI checks: `--features dev-mcp`, run with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>` and a temporary `LUFT_CONFIG`.
- `/tmp` is a RAM disk: put large builds into `target/`, and delete them after the task; keep only the program.
- Tests must not search the real computer for engines (`NoEngineFinder`).
- Deferred: narrow-panel stats elision, scoresheet OCR.
