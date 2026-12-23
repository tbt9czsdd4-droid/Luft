# Handoff: 2026-12-23, M20.12 done, next: M20.13

## First: ask the user about the check of M20.11
Settings are saved in a new way; nothing should look different. The release version is built.
1. `LUFT_ASSETS_DIR=$PWD/assets target/release/luft`
2. Preferences (Ctrl+,): change a few things under General, Board, and Analysis; each takes effect at once.
3. View menu: switch the arrows off. Preferences → Analysis still shows them as on, because the menu counts for this session only.
4. Restart: the choices from Preferences are kept, the arrows are back.

Once confirmed, note it in `DECISIONS.md` (M20.11) and remove this section.

## State
- **M20: Fix and Slim Down:** all done except M20.13, the last one. After it comes the milestone gate (`AGENTS.md`).
- **M21: Nibbler Layout** is planned and starts after the user's review of M20. Tasks: `ROADMAP.md`; choices and findings: `DECISIONS.md` ("M21 plan", "M21 prototype"). Prototype: `target/m21-prototype/` (not in git).
- **No release before M21 (user):** v0.1.14 is skipped, no tag. `README.md` is rewritten first (M21.6). `main` is pushed up to M20.10.
- Tests: 504 passed, 8 ignored. Always pass `LUFT_ASSETS_DIR=$PWD/assets`; otherwise the installed copy in `~/.local/share/luft/assets` is used.

## Next: M20.13, small comforts
- **Ask the user first** where recent files are stored (proposal: the last eight in `config.toml`).
- The warning about skipped games must not disappear by itself.
- Settings are saved with `ConfigStore::update` (`DECISIONS.md`, M20.11).

## Tools in `target/m20.10` (not in git)
- `check.sh`: formatting, Clippy, and all tests side by side, about 30 s.
- Random comparison: old code into `old/` (`git archive`), `build.sh old`, `sync-new.sh`, then `run.sh` for both and `compare.sh`. Clock times in the engine log always differ.
- `menus.py`, `prefs.py` (engines), `prefs-pages.py` (other pages; give the page 0, 1, or 3 and run them side by side), each with `<scratch folder>`, compare `bin/luft-dev-before` and `bin/luft-dev-after`, both built with `--features dev-mcp`. Not during a build: under load they report false differences.

## Gotchas
- The user wants a finished release build whenever there is something to check by eye.
- Known bug for M21.1: in a wide side panel, the curve of the eval graph does not match its dots.
- Untested on Windows: no console window when an engine starts (M20.2). Untested on Windows and macOS: engine search (M18.8), saving (M20.3), native menu (M20.9), gap above the cards.
- UI scripts must open copies of `tests/fixtures`: Ctrl+S in the app overwrites the opened file.
- UI checks: `--features dev-mcp`, run with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>` and a temporary `LUFT_CONFIG`; JSON-RPC at `http://127.0.0.1:<port>/mcp`.
- File dialogs there: see `App` in `menus.py` (fake `zenity`).
- Real renderer: `SLINT_BACKEND=winit` in a nested `kwin_wayland --virtual`; give `dbus-run-session` a `--config-file` without service directories.
- `/tmp` is a RAM disk: put large builds into `target/`.
- Tests must not search the real computer for engines (`NoEngineFinder`).
- Windows checks fixtures out with CRLF.
- Deferred: narrow-panel stats elision, scoresheet OCR.

## How to run
- Simple full check: `./scripts/check.sh`.
- `cargo run --release -- tests/fixtures/lichess_study.pgn`
