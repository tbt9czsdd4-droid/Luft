# Handoff: 2026-12-16, after M0.2

## State
- Milestone: M0 Bootstrap and spikes (2/4 tasks done)
- Last commit: `M0.2` minimal Slint window with static 8x8 board, bundled `cburnett` SVGs, and `dev-mcp` debug feature
- Build and tests: green (`./scripts/check.sh` passes; 5/5 tests green; `dev-mcp` verified via headless MCP screenshot)

## Done this session
- Bundled the `cburnett` SVG chess piece set (12 pieces + GPL-2.0-or-later `LICENSE`) under `assets/pieces/cburnett/`.
- Added `slint` 1.19.1, `slint-build` 1.19.1, and `anyhow` 1 to `crates/app` with debug-only feature `dev-mcp = ["slint/mcp"]` (guarded against release builds via `compile_error!`).
- Built presentational `crates/app/ui/main.slint` (`BoardSquare` model + centered, integer-snapped 8x8 square board) and `crates/app/src/main.rs` loading starting-position SVGs via `Image::load_from_path`.
- Isolated `slint::include_modules!()` in `mod ui` with scoped `clippy::unwrap_used`/`expect_used` allow so handwritten code stays strictly linted.
- Verified visually via Slint's embedded MCP server (`SLINT_BACKEND=headless SLINT_MCP_PORT=18765`, `take_screenshot`): crisp vector SVG rendering, zero seams, correct starting square colours and piece placement.

## Next
- Task: M0.3 Input & drawing spike: capture right-button drag on the board and redraw ~20 Slint `Path` arrows at 10 Hz via a `Timer`; verify smoothness and log findings in `AGENTS.md`.
- First step: Keep spike controls/overlay isolated behind a temporary CLI flag (e.g. `--spike-draw`) per roadmap spike hygiene so M1 starts from a clean app shell; add right-button `PointerEvent` capture and a 10 Hz `Timer` updating ~20 `Path` arrows in `crates/app`.

## Open issues and gotchas
- `lc0` is installed on this Linux machine but not yet on `PATH` (will locate it during `M0.4`).
- Multi-game PGN save semantics, Chess.com `User-Agent` contact string (M8), and drawing modifier colours (M6) are deferred to their respective milestones.
- `slint::include_modules!()` generates `.unwrap()` calls internally; keep it wrapped in `mod ui` with `#[allow(clippy::unwrap_used, clippy::expect_used)]`.

## Waiting on the user
- None for M0.3. (Will confirm `lc0` path/weights when starting M0.4.)

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `SLINT_BACKEND=headless SLINT_EMIT_DEBUG_INFO=1 SLINT_MCP_PORT=18765 cargo run -p luft --features dev-mcp`
