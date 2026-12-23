# Handoff: 2026-12-23, M21.2 done; next is M21.3

## Next task
**M21.3** of **M21: Nibbler Layout**: the layout itself and its two settings. Tasks: `ROADMAP.md`; choices and findings: `DECISIONS.md` ("M21 plan", "M21 prototype", "M21.2"). In `main.slint`, `game-area` (opening name, moves, report, graph) lies over `game-slot`; make their geometry depend on the layout. Prototype: `target/m21-prototype/` (not in git; keep it).

The user confirmed M21.1. M21.2 changes nothing visible (compared with pictures); no answer from the user is needed.

## State
- **No release before M21 (user):** v0.1.14 is skipped, no tag. `README.md` is rewritten first (M21.6). `main` is pushed up to M20.10; push only when the user asks.
- The user's installed copy (`~/.local/bin/luft`) is the release build of M20.15; `target/release/luft` is M21.2. Both call themselves 0.1.14.
- Tests: 513 passed, 8 ignored. Always pass `LUFT_ASSETS_DIR=$PWD/assets`; otherwise the installed copy in `~/.local/share/luft/assets` is used.

## Tools in `target/` (not in git; old build output deleted on 2026-12-23)
- `m20.10/check.sh`: formatting, Clippy, and all tests side by side.
- `m20.10/menus.py`: `App` drives the app without a display, with a fake `zenity`; builds are in `m20.10/bin`: `luft-dev-m21.2` is the "before" for M21.3; `m20.13` (with M20.15) is older. `GROUPS` still has the old File menu.
- `m21.2/layout.py <scratch folder> <before> <after> [name part]`: two builds through the same steps at four window sizes, compared to the pixel, with sheets to look at (40 s). `m21.1/graph.py`: the graph alone.
- `m20.13/arrows.py`, `recent.py <scratch folder>`: menu keys; Open Recent and messages. Not during a build.
- `m20.9/nested.sh`: nested KWin.

## Gotchas
- The user wants a finished release build whenever there is something to check by eye.
- `scripts/install-linux.sh` first deletes the installed `assets` folder. The user wants to be asked before anything outside the project is deleted, so compare first: if only the program changed, copy just that.
- After a Slint update, check the menu keys (M20.15 in `DECISIONS.md`).
- Tests that open or save a file need a config in a temporary folder, because this now writes `recent_files`.
- Untested on Windows: no console window when an engine starts (M20.2), `--help` in a console (M20.13). Untested on Windows and macOS: engine search, saving, native menu and its arrow keys, gap above the cards.
- UI scripts must open copies of `tests/fixtures`: Ctrl+S overwrites the opened file.
- UI checks: `--features dev-mcp`, run with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>` and a temporary `LUFT_CONFIG`.
- `/tmp` is a RAM disk: put large builds into `target/` (`CARGO_TARGET_DIR=$PWD/target/<task>/dev`, about 5 GB, 45 s), and delete them after the task; keep only the program.
- Tests must not search the real computer for engines (`NoEngineFinder`).
- Deferred: narrow-panel stats elision, scoresheet OCR.
