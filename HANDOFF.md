# Handoff: 2026-12-17, after M6.1

## State
- Milestone: **M6 Drawing and annotations** (1/3 done). Next task: **M6.2** (PGN `[%cal]`/`[%csl]` serialization & deserialization while preserving prose and other `[%...]` tags, with round-trip unit tests).
- Last commit: `M6.1: Implement user board drawings with lichess modifier colours`.
- Build and tests: green (`./scripts/check.sh`, 198 offline tests passing, 3 `#[ignore]` live tests).

## Done in M6.1
- `crates/app/src/drawings.rs`, `lib.rs`: added Lichess modifier-to-colour mapping (`plain`=Green `#15781B`, `Shift`/`Ctrl`/`Cmd`=Red `#882020`, `Alt`=Blue `#003088`, `Shift`/`Ctrl`/`Cmd`+`Alt`=Yellow `#E68F00`), 800×800 SVG path builders for user arrows (round tail, `14.0` shaft width, 78% opacity committed / 55% live preview) and hollow circular rings (opposite-winding concentric arcs), and `project_user_drawings` (circles underneath arrows, live preview on top).
- `crates/app/src/board.rs`: extended `BoardPointerController` with right-drag / right-click drawing state (`on_right_down`, `on_right_up`, `on_right_cancel`, `active_drawing_preview`, `PointerMoveUpdate::DrawingsOnly`), committing through `Action::ToggleDrawing` (toggle-off on identical redraw, recolour in place on colour change), and clearing current-node drawings via `Action::ClearDrawings` on plain non-move left-clicks while preserving drawings when selecting/dragging pieces or clicking engine arrowheads.
- `crates/app/src/menu.rs`, `ui/main.slint`, `src/main.rs`, `src/spike_draw.rs`: passed pointer modifier flags from Slint `TouchArea` to Rust, rendered committed + live-preview user drawings on Layer 4 beneath engine arrows (hidden during line hover preview), and added `View -> Clear Drawings` (`C`, enabled when the current node has drawings).
- Verified with new headless unit + `MainWindow` integration tests and headless Slint MCP screenshots showing all 4 colours (arrows & circles) layered beneath engine arrows, board flip, piece selection preservation, and plain left-click clearing.

## Manual check for the user (M6.1)
Run `cargo run -p luft`, press `Space` (if an engine is configured) to see layering with engine arrows, and verify:
- Right-drag draws an arrow with a translucent live preview; right-click draws a circle; modifiers select Green (none), Red (`Shift`/`Ctrl`), Blue (`Alt`), Yellow (`Shift`/`Ctrl`+`Alt`).
- Redrawing the same arrow/circle with the same colour removes it; redrawing with another colour recolours it.
- Flipping (`F`) rotates drawings; selecting/moving a piece preserves the node's drawings; plain left-click on an empty/opponent square, `C`, or `View -> Clear Drawings` clears them.

## Next
Start **M6.2**: verify/complete PGN `[%cal]` and `[%csl]` serialization and deserialization inside comments (preserving prose and other `[%...]` tags cleanly, including comments edited alongside drawings) with thorough round-trip unit tests. Note that `crates/core/src/pgn.rs` already has initial `[%cal]`/`[%csl]` parsing & serialization from M2.2/M2.3—audit all edge cases (root node drawings, multiple tags, mixed prose + tags, order/dedup, malformed items, interaction with `Action::ToggleDrawing`/`ClearDrawings` + Save/Copy PGN).

## Open issues and gotchas
- Keep `--spike-draw`/`--spike-engine` until the end of M6 (or remove once M6 is done).
- Panel stats rows elide on narrow panels; revisit if needed.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft` with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>`
