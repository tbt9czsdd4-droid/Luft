# Handoff: 2026-12-23, M20.5 done, next: plan the Nibbler layout

## State
- **M20: Fix and Slim Down:** M20.1 to M20.5 are done, M20.6 to M20.13 open.
- **Release v0.1.14 is not published:** `main` is pushed up to `84ae1aa`, without a tag. CI passed on Linux and Windows; macOS never got a machine. The user asked for the release, then stopped: ask before going on. Then `gh run rerun 51242766238`, and when all three pass, push an annotated tag `v0.1.14` on `84ae1aa`; that publishes it.
- Tests: green (497 passed, 8 ignored). Always pass `LUFT_ASSETS_DIR=$PWD/assets`; otherwise the installed copy in `~/.local/share/luft/assets` (no `icons/`) is used.

## Next: write milestone M21, Nibbler layout
The user wants two window layouts, switchable in the settings: **Classic** (today's) and **Nibbler**, with the move tree and eval graph at the bottom. Only plan it, no code.

1. References: https://github.com/rooklift/nibbler (`files/src/nibbler.html`, `nibbler.css`) and https://lczero.org/play/gui/nibbler/ (window: `step050.png`). In Nibbler, status, engine lines, and graph are right of the board; the FEN field and the moves (running text, variations in brackets) fill the width below. The user wants the graph down there too.
2. In Luft, everything right of the board is one column (`move-panel` in `crates/app/ui/main.slint`). Its parts must become components that both layouts can place.
3. Show mockups side by side (the user decides by eye) and ask:
   - Graph beside or above the moves? Running text or today's two columns?
   - Where do comments, NAG buttons, navigation, report, opening name, messages, and retry card go?
   - Which config key? Is the height of the bottom area saved, like `[window].panel_width`?
   - Before or after the rest of M20? Suggestion: after, as M20.8 rewrites the same file.
4. Write M21 into `ROADMAP.md` in the form of M20, the user's choices into `DECISIONS.md`, and commit like `de18fc5`.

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
