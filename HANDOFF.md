# Handoff: 2026-12-23, M20.6 done, next: M20.7

## State
- **M20: Fix and Slim Down:** M20.1 to M20.6 are done, M20.7 to M20.13 open.
- **M20.6:** the engine log and the board editor use `crates/app/ui/shared.slint`. The user confirmed the look of both windows on 2026-12-23.
- **M21: Nibbler Layout** is planned and starts after M20. Tasks: `ROADMAP.md`; choices and findings: `DECISIONS.md` ("M21 plan", "M21 prototype"). Prototype: `target/m21-prototype/` (not in git).
- **Release v0.1.14 is not published:** `main` is pushed up to `84ae1aa`, without a tag. CI passed on Linux and Windows; macOS never got a machine. The user asked for the release, then stopped: ask before going on. Then `gh run rerun 51242766238`, and when all three pass, push an annotated tag `v0.1.14` on `84ae1aa`; that publishes it.
- Tests: 497 passed, 8 ignored. Always pass `LUFT_ASSETS_DIR=$PWD/assets`; otherwise the installed copy in `~/.local/share/luft/assets` is used.

## Next: M20.7, Preferences on the shared parts
- Rules for merging colours: `DECISIONS.md` (M20.6). Ask before any visible change.
- Would be visible, so ask: one shared dropdown (the board editor marks the selected entry in a brighter blue).
- For M20.8, ask: in the dialogs, selected text has its own blue, and a click on a text field's edge focuses it; `TextField` does neither. `auto-focus` and Enter without focus loss are missing there, too.
- Checker: `target/m20.6/harness` (not in git) renders old and new windows in one program and compares pictures, hovers, clicks, and callbacks (35 s). Its paths point to `target/m20.6/before` and `merged` (old UI, merged colours); put the state before M20.7 there and add scenarios for Preferences. `shots.py` beside it compares the real app.

## Gotchas
- Known bug for M21.1: in a wide side panel, the curve of the eval graph does not match its dots.
- Untested on Windows: no console window when an engine starts (M20.2). Untested on Windows and macOS: engine search (M18.8), saving (M20.3), gap above the cards.
- UI checks: build with `--features dev-mcp`, run with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>` and a temporary `LUFT_CONFIG`; JSON-RPC at `http://127.0.0.1:<port>/mcp`. Use a file with one game: the game picker blocks shortcuts.
- File dialogs there: unset `DISPLAY` and `WAYLAND_DISPLAY`, point `DBUS_SESSION_BUS_ADDRESS` nowhere, put a fake `zenity` that prints a path first in `PATH`.
- Real renderer: `SLINT_BACKEND=winit` in a nested `kwin_wayland --virtual`; give `dbus-run-session` a `--config-file` without service directories.
- M20.13: the warning about skipped games must not disappear.
- `/tmp` is a RAM disk: put large builds into `target/`.
- Tests must not search the real computer for engines (`NoEngineFinder`). `EngineRig` (`tests/mod.rs`) scripts one.
- Windows checks fixtures out with CRLF.
- macOS CI job `cancelled` with 0 steps: rerun it.
- Quick release builds: `CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.
- Deferred ideas: narrow-panel stats elision, scoresheet OCR.

## How to run
- Fast full check: `cargo test --workspace --no-run`, then all test binaries and Clippy in parallel. Simple: `./scripts/check.sh`.
- `cargo run --release -- tests/fixtures/lichess_study.pgn`
