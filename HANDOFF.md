# Handoff: 2026-12-23, M20.10 done, next: M20.11

## First: remind the user to check M20.10
They asked for this reminder before other work. It uses their real settings, so note the Threads value first.
1. `LUFT_ASSETS_DIR=$PWD/assets cargo run --release`
2. Preferences (Ctrl+,) → Engines → "Common UCI options".
3. Threads: "+" and "−" change it by one; "−" at the smallest value brings back the grey default.
4. Hash: type a number, press Enter; the same value appears under "All UCI options".
5. Play moves, open the board editor, flip the board: all as before.

Once confirmed, note it in `DECISIONS.md` (M20.10) and remove this section.

## State
- **M20: Fix and Slim Down:** M20.1 to M20.10 and M20.14 are done, M20.11 to M20.13 open.
- **M21: Nibbler Layout** is planned and starts after M20. Tasks: `ROADMAP.md`; choices and findings: `DECISIONS.md` ("M21 plan", "M21 prototype"). Prototype: `target/m21-prototype/` (not in git).
- **Release v0.1.14 is not published:** `main` is pushed up to M20.10, without a tag. For `84ae1aa`, CI passed on Linux and Windows; macOS never got a machine. The user asked for the release, then stopped: ask before going on. Then `gh run rerun 51242766238`, and when all three pass, push an annotated tag `v0.1.14` on `84ae1aa`; that publishes it.
- Tests: 502 passed, 8 ignored. Always pass `LUFT_ASSETS_DIR=$PWD/assets`; otherwise the installed copy in `~/.local/share/luft/assets` is used.

## Next: M20.11, one path for settings
- Tools in `target/m20.10` (not in git):
  - `check.sh`: formatting, Clippy, and all tests side by side, about 45 s.
  - Random comparison: old code into `old/` (`git archive`), `build.sh old`, `sync-new.sh`, then `run.sh` for both and `compare.sh`.
  - `menus.py <scratch folder>` (menus, shortcuts, 60 s) and `prefs.py <scratch folder>` (engine options, 40 s) drive `bin/luft-dev-before` and `bin/luft-dev-after`, both built with `--features dev-mcp`.

## Gotchas
- Known bug for M21.1: in a wide side panel, the curve of the eval graph does not match its dots.
- Untested on Windows: no console window when an engine starts (M20.2). Untested on Windows and macOS: engine search (M18.8), saving (M20.3), native menu (M20.9), gap above the cards.
- UI scripts must open copies of `tests/fixtures`: Ctrl+S in the app overwrites the opened file.
- UI checks: `--features dev-mcp`, run with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>` and a temporary `LUFT_CONFIG`; JSON-RPC at `http://127.0.0.1:<port>/mcp`.
- File dialogs there: unset `DISPLAY` and `WAYLAND_DISPLAY`, point `DBUS_SESSION_BUS_ADDRESS` nowhere, put a fake `zenity` that prints a path first in `PATH`.
- Real renderer: `SLINT_BACKEND=winit` in a nested `kwin_wayland --virtual`; give `dbus-run-session` a `--config-file` without service directories.
- M20.13: the warning about skipped games must not disappear.
- `/tmp` is a RAM disk: put large builds into `target/`.
- Tests must not search the real computer for engines (`NoEngineFinder`).
- Windows checks fixtures out with CRLF.
- Deferred: narrow-panel stats elision, scoresheet OCR.

## How to run
- Fast full check: `cargo test --workspace --no-run`, then all test binaries and Clippy in parallel. Simple: `./scripts/check.sh`.
- `cargo run --release -- tests/fixtures/lichess_study.pgn`
