# Handoff: 2026-12-23, M21.3 done; next is M21.4

## Next task
**M21.4** of **M21: Nibbler Layout**: moves as running text. Tasks: `ROADMAP.md`; choices and findings: `DECISIONS.md` ("M21 plan", "M21 prototype", "M21.3"). The prototype already has it: `target/m21-prototype/prototype.patch` (`project_running_text`, `flow-scroll`; not in git, keep it).

The user was asked to look at M21.3; the answer may be open and does not block M21.4. M21.5 asks for a check of both layouts anyway. Known and planned: the retry card is cut off below the board, and the side panel runs under the lower card in small windows (both M21.5).

## State
- **No release before M21 (user):** v0.1.14 is skipped, no tag. `README.md` is rewritten first (M21.6). `main` is pushed up to M20.10; push only when the user asks.
- The user's installed copy (`~/.local/bin/luft`) is the release build of M20.15; `target/release/luft` is M21.3. Both call themselves 0.1.14.
- Tests: 515 passed, 8 ignored. Always pass `LUFT_ASSETS_DIR=$PWD/assets`; otherwise the installed copy in `~/.local/share/luft/assets` is used.

## Tools in `target/` (not in git)
- `m20.10/check.sh`: formatting, Clippy, and all tests side by side.
- `m20.10/menus.py`: `App` drives the app without a display, with a fake `zenity`; builds are in `m20.10/bin`: `luft-dev-m21.3` is the "before" for M21.4. `GROUPS` and `SUBMENUS` still have the old File and View menus.
- `m21.2/layout.py <scratch folder> <before> <after> [name part]`: Classic in two builds, compared to the pixel (40 s).
- `m21.3/nibbler.py <scratch folder> <tag> [name part]`: pictures of the Nibbler layout at five sizes (15 s). `m21.3/steps.py <scratch folder> <tag>`: menu, Preferences, dragging.
- `m20.13/arrows.py`, `recent.py <scratch folder>`: menu keys; Open Recent and messages. Not during a build.
- `m20.9/nested.sh`: nested KWin.

## Gotchas
- The user wants a finished release build whenever there is something to check by eye (2.5 minutes).
- `scripts/install-linux.sh` first deletes the installed `assets` folder. The user wants to be asked before anything outside the project is deleted, so compare first: if only the program changed, copy just that.
- After a Slint update, check the menu keys (M20.15 in `DECISIONS.md`).
- Tests that open or save a file need a config in a temporary folder, because this now writes `recent_files`.
- Untested on Windows: no console window when an engine starts (M20.2), `--help` in a console (M20.13). Untested on Windows and macOS: engine search, saving, native menu and its arrow keys, gap above the cards.
- UI scripts must open copies of `tests/fixtures`: Ctrl+S overwrites the opened file.
- UI checks: `--features dev-mcp`, run with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>` and a temporary `LUFT_CONFIG`.
- `/tmp` is a RAM disk: put large builds into `target/` (`CARGO_TARGET_DIR=$PWD/target/<task>/dev`, about 5 GB), and delete them after the task; keep only the program.
- Tests must not search the real computer for engines (`NoEngineFinder`).
- Deferred: narrow-panel stats elision, scoresheet OCR.
