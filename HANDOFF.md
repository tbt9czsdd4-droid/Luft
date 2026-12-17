# Handoff: 2026-12-17, after M7.4 (M7 complete — gate review)

## State
- Milestone: **M7 Game analysis and auto-annotation** (4/4 done — **M7.1**, **M7.2**, **M7.3**, and **M7.4** complete). **Stopped at M7 milestone gate** awaiting user review before starting **M8**.
- Last commit: `M7.4: Add clickable main-line evaluation graph under the move list`.
- Build and tests: green (`./scripts/check.sh`, 231 offline tests passing, 2 `#[ignore]` live tests; `dev-mcp` check green).

## Done in M7.4
- **Headless evaluation graph module (`crates/app/src/eval_graph.rs`, re-exported from `crates/app/src/lib.rs`):**
  - `project_eval_graph` projects White's expected score `E` across `GameTree::main_line()` from three sources in priority order: live/cached `AnalysisCache` (preserving WDL/Q precision), PGN `[%eval ...]` tags (`Eval::from_pgn_eval`), and terminal checkmate/stalemate/insufficient-material fallback (`eval_for_terminal_position`) once the game has at least one engine or PGN evaluation.
  - Builds seamless midline-split SVG fill polygons (`white_area_commands` for `E >= 0.5`, `black_area_commands` for `E <= 0.5`, with exact linear interpolation at `E = 0.5` crossings), contiguous curve stroke (`line_commands`), error-NAG markers (`?!`, `?`, `??`) plus isolated single-point dots, and collision-free X-axis move-number ticks (including custom FEN start move numbers).
  - Tracks `cursor_x` / `cursor_y` on the main line and falls back to `GameTree::main_line_ancestor` when inspecting a variation; provides `index_for_x` / `node_at_x` click hit-testing and `EvalGraphView::readout` for active/hovered moves.
  - Added 5 unit tests covering empty/bare-checkmate hiding, cache-over-PGN priority + terminal fallback, midline crossings, variation cursor + hit-testing, and long-game/custom-FEN ticks.
- **Slint UI & controller (`crates/app/ui/main.slint`, `crates/app/src/main.rs`):**
  - Added compact `eval-graph-panel` under the move list (auto-hidden when no main-line evaluations exist) with White-POV header readout, 25%/50%/75% guides, White/Black fills, `E` curve, colored error markers, hover guide, active cursor, move-number ticks, and left-click / drag-scrub navigation via `Action::SelectNode`.
  - Synced live on move-list changes, interactive/batch engine output, PGN open/paste, cache invalidation, and auto-annotation stripping, with O(1) hover updates.
  - Added headless Slint UI test (`headless_eval_graph_updates_live_hovers_and_clicks_to_navigate`) plus batch-streaming graph assertions.

## Next
- **M7 milestone gate:** Wait for user visual/functional verification of M7 (Whole-Game Analysis dialog, live batch progress/cancel, eval graph click/hover/scrubbing, and stripping auto-annotations without touching manual ones).
- After user sign-off on M7, start **M8.1** (URL parser and classifier for lichess games/studies and chess.com live/daily/analysis URLs).

## Open issues and gotchas
- Panel stats rows elide on narrow panels; revisit if needed.
- User visual verification requested for M7.3 (Whole-Game Analysis dialog + progress/cancel) and M7.4 (eval graph under move list).

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft` with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>`
