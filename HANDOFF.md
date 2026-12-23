# Handoff: 2026-12-23, M21 planned, next: M20.6

## State
- **M20: Fix and Slim Down:** M20.1 to M20.5 are done, M20.6 to M20.13 open.
- **M21: Nibbler Layout** is planned and starts after M20. The user chose variant B: the eval graph above the moves, both below the board. Tasks: `ROADMAP.md`; choices and findings: `DECISIONS.md` ("M21 plan", "M21 prototype"). Pictures and prototype patch: `target/m21-prototype/` (not in git).
- **Release v0.1.14 is not published:** `main` is pushed up to `84ae1aa`, without a tag. CI passed on Linux and Windows; macOS never got a machine. The user asked for the release, then stopped: ask before going on. Then `gh run rerun 51242766238`, and when all three pass, push an annotated tag `v0.1.14` on `84ae1aa`; that publishes it.
- Tests: green at M20.5 (497 passed, 8 ignored); only documents changed since. Always pass `LUFT_ASSETS_DIR=$PWD/assets`; otherwise the installed copy in `~/.local/share/luft/assets` (no `icons/`) is used.

## Next: M20.6, shared UI parts
- Convert only the engine log and the board editor; Preferences and the main window follow in M20.7 and M20.8.
- Nothing may look different, so compare screenshots of every window before and after. With the engine off, two headless runs of the same state are identical to the pixel: `magick compare -metric AE` must report 0.
- Ask before any visible change.
- Known bug, not for M20: in a wide side panel, the curve of the eval graph does not match its dots (M21.1).

## Gotchas
- Untested on Windows: no console window when an engine starts (M20.2). Untested on Windows and macOS: engine search (M18.8), saving (M20.3), gap above the cards.
- UI checks: build with `--features dev-mcp`, run with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>` and a temporary `LUFT_CONFIG`; JSON-RPC at `http://127.0.0.1:<port>/mcp`. Rows exist only once scrolled into view.
- File dialogs there: unset `DISPLAY` and `WAYLAND_DISPLAY`, point `DBUS_SESSION_BUS_ADDRESS` nowhere, put a fake `zenity` that prints a path first in `PATH`.
- For the real renderer: `SLINT_BACKEND=winit` in a nested `kwin_wayland --virtual`; give `dbus-run-session` a `--config-file` without service directories, or portals crash.
- M20.13: the warning about skipped games must not disappear.
- `/tmp` is a RAM disk: put large builds into `target/`.
- Tests must not search the real computer for engines (`NoEngineFinder`). `EngineRig` (`tests/mod.rs`) scripts one.
- Windows checks fixtures out with CRLF: tests must not search them for `\n`.
- macOS CI job `cancelled` with 0 steps: rerun it.
- Quick release builds: `CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.
- Deferred ideas: narrow-panel stats elision, scoresheet OCR.

## How to run
- Fast full check: `cargo test --workspace --no-run`, then all test binaries and Clippy in parallel. Simple: `./scripts/check.sh`.
- `cargo run --release -- tests/fixtures/lichess_study.pgn`
