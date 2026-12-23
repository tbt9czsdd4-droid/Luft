# Handoff: 2026-12-23, M20.9 done, next: M20.10

## State
- **M20: Fix and Slim Down:** M20.1 to M20.9 and M20.14 are done, M20.10 to M20.13 open.
- M20.9 (menu bar from one table in `menu.rs`) looks and works as before; the user has not looked at it yet.
- **M21: Nibbler Layout** is planned and starts after M20. Tasks: `ROADMAP.md`; choices and findings: `DECISIONS.md` ("M21 plan", "M21 prototype"). Prototype: `target/m21-prototype/` (not in git).
- **Release v0.1.14 is not published:** `main` is pushed up to `84ae1aa`, without a tag. CI passed on Linux and Windows; macOS never got a machine. The user asked for the release, then stopped: ask before going on. Then `gh run rerun 51242766238`, and when all three pass, push an annotated tag `v0.1.14` on `84ae1aa`; that publishes it.
- Tests: 500 passed, 8 ignored. Always pass `LUFT_ASSETS_DIR=$PWD/assets`; otherwise the installed copy in `~/.local/share/luft/assets` is used.

## Next: M20.10, shorter wiring
- Tools in `target/m20.9` (not in git):
  - `check.sh`: formatting, Clippy, and all tests side by side, about 35 s.
  - `menus.py <scratch folder>`: drives the old and the new real app through menus, entries, and shortcuts and compares pictures, config, and files, 55 s. Before changing code, build with `--features dev-mcp` and copy `target/debug/luft` to `bin/luft-dev-before`; afterwards to `bin/luft-dev-after`.
  - `nested.sh <scratch folder> <command>`: runs a command in a nested KWin and stops it.
- `target/m20.8` compares all windows without Rust code (`build/debug/ui-compare`). Do not run `assemble.py` there: it overwrites `main.slint`.

## Gotchas
- Known bug for M21.1: in a wide side panel, the curve of the eval graph does not match its dots.
- Untested on Windows: no console window when an engine starts (M20.2). Untested on Windows and macOS: engine search (M18.8), saving (M20.3), native menu (M20.9), gap above the cards.
- UI scripts must open copies of `tests/fixtures`: Ctrl+S in the app overwrites the opened file.
- UI checks: build with `--features dev-mcp`, run with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>` and a temporary `LUFT_CONFIG`; JSON-RPC at `http://127.0.0.1:<port>/mcp`.
- File dialogs there: unset `DISPLAY` and `WAYLAND_DISPLAY`, point `DBUS_SESSION_BUS_ADDRESS` nowhere, put a fake `zenity` that prints a path first in `PATH`.
- Real renderer: `SLINT_BACKEND=winit` in a nested `kwin_wayland --virtual`; give `dbus-run-session` a `--config-file` without service directories.
- M20.13: the warning about skipped games must not disappear.
- `/tmp` is a RAM disk: put large builds into `target/`.
- Tests must not search the real computer for engines (`NoEngineFinder`).
- Windows checks fixtures out with CRLF.
- macOS CI job `cancelled` with 0 steps: rerun it.
- Deferred: narrow-panel stats elision, scoresheet OCR.

## How to run
- Fast full check: `cargo test --workspace --no-run`, then all test binaries and Clippy in parallel. Simple: `./scripts/check.sh`.
- `cargo run --release -- tests/fixtures/lichess_study.pgn`
