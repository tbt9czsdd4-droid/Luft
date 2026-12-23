# Handoff: 2026-12-23, M20.13 done, M20 complete: waiting for the user's review

## First: two checks by the user, then the review of M20
The release version is built: `LUFT_ASSETS_DIR=$PWD/assets target/release/luft tests/fixtures/lichess_game.pgn`

**M20.13**
1. "Opened lichess_game.pgn" disappears by itself after 6 seconds.
2. File → Open Recent lists the file, also after a restart; choosing it opens it again. "Clear Recent Files" empties the list.
3. `target/release/luft --version` and `--help` print and open no window.

**M20.11** (settings are saved in a new way; nothing should look different)
1. Preferences: change a few things under General, Board, and Analysis; each takes effect at once.
2. View menu: switch the arrows off. Preferences → Analysis still shows them as on, because the menu counts for this session only.
3. Restart: the choices from Preferences are kept, the arrows are back.

Once confirmed, note both in `DECISIONS.md`. Do not start M21 before the user has reviewed M20 (`AGENTS.md`, milestone gate; results in `DECISIONS.md`, "M20 gate").

## State
- **M21: Nibbler Layout** comes next, starting with M21.1. Tasks: `ROADMAP.md`; choices and findings: `DECISIONS.md` ("M21 plan", "M21 prototype"). Prototype: `target/m21-prototype/` (not in git).
- **No release before M21 (user):** v0.1.14 is skipped, no tag. `README.md` is rewritten first (M21.6). `main` is pushed up to M20.10.
- Tests: 511 passed, 8 ignored. Always pass `LUFT_ASSETS_DIR=$PWD/assets`; otherwise the installed copy in `~/.local/share/luft/assets` is used.

## Open question for the user
Old bug, also in M20.12: with a game loaded and a menu open, Left and Right step through the game instead of opening a submenu (Enter and the mouse work). Fix it, and in which task?

## Tools in `target/` (not in git)
- `m20.10/check.sh`: formatting, Clippy, and all tests side by side, about 30 s.
- `m20.13/recent.py <scratch folder>`: Open Recent and messages in the real app. `m20.13/start.py` in `m20.9/nested.sh`: start time.
- `m20.10/menus.py` (`App` drives the app without a display, with a fake `zenity`), `prefs.py`, `prefs-pages.py`: compare two builds in `m20.10/bin`. Not during a build. `GROUPS` in `menus.py` still has the old File menu.

## Gotchas
- The user wants a finished release build whenever there is something to check by eye.
- Tests that open or save a file need a config in a temporary folder, because this now writes `recent_files`.
- Known bug for M21.1: in a wide side panel, the curve of the eval graph does not match its dots.
- Untested on Windows: no console window when an engine starts (M20.2), `--help` in a console (M20.13). Untested on Windows and macOS: engine search, saving, native menu, gap above the cards.
- UI scripts must open copies of `tests/fixtures`: Ctrl+S in the app overwrites the opened file.
- UI checks: `--features dev-mcp`, run with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>` and a temporary `LUFT_CONFIG`.
- `/tmp` is a RAM disk: put large builds into `target/`.
- Tests must not search the real computer for engines (`NoEngineFinder`).
- Deferred: narrow-panel stats elision, scoresheet OCR.
