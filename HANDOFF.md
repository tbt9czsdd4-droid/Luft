# Handoff: 2026-12-23, M21.5 done and confirmed; next is M21.6 on a branch

## Next task
**M21.6** of **M21: Nibbler Layout**: trial of the eval graph beside the board, on the new branch `graph-beside-board`. `ROADMAP.md` has the steps. Draft and pictures first, then ask the user. The accuracy panel of M21.5 is the model: `ReportPanel`, `report-beside-board`, and `strip-report-height` in `main.slint`, and the test `headless_nibbler_report_is_beside_the_board_where_the_buttons_stay_in_view`.

`LowerCard::has_graph` finds the graph by its cursor's colour; beside the board, the engine's dot and the focused comment field have the same one.

Then **M21.7**: `README.md` (new: `+`/`-` with Lc0), the release question, and the milestone's `Done when:` line (startup time and idle wakeups not measured since M20).

## State
- **No release before M21 (user):** v0.1.14 is skipped, no tag. `README.md` comes first (M21.7). `main` is pushed up to M20.10; push only when the user asks.
- The user's installed copy (`~/.local/bin/luft`) is the release build of M20.15; `target/release/luft` is M21.5. Both call themselves 0.1.14.
- Tests: 524 passed, 8 ignored. Always pass `LUFT_ASSETS_DIR=$PWD/assets`; otherwise the installed copy in `~/.local/share/luft/assets` is used.

## Tools in `target/` (not in git)
- `m20.10/check.sh`: formatting, Clippy, and all tests side by side.
- `m20.10/menus.py`: `App` drives the app without a display, with a fake `zenity`; builds are in `m20.10/bin`: `luft-dev-m21.5b` is the newest. `GROUPS` and `SUBMENUS` still have the old File and View menus.
- `m21.2/layout.py <scratch folder> <before> <after> [name part]`: Classic in two builds, compared to the pixel (40 s).
- `m21.5/stockfish.py`, `states.py`, `lc0.py <scratch folder> <tag>`: the real Stockfish and Lc0. `sheet.py`: labelled sheet of pictures. `m21.5b/report.py <scratch folder> <tag>`: Stockfish and retry at three sizes.
- `m21.4/nibbler.py <scratch folder> <tag> [name part]`: fake engine, five sizes (15 s). `m21.4/text.py <scratch folder> <tag>`: clicks, menu, wheel, dragging in the running text. `m21.3/steps.py`: menu, Preferences.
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
