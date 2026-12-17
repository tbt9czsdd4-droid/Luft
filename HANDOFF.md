# Handoff: 2026-12-17, after M7.4 (M7 complete — review pending)

## State
- Milestone: **M7 Game analysis and auto-annotation** (4/4 done — **M7.1**, **M7.2**, **M7.3**, and **M7.4** complete).
- Last commit: `M7.4: Add clickable main-line evaluation graph under the move list`.
- Build and tests: green (`./scripts/check.sh`, 231 offline tests passing, 2 `#[ignore]` live tests; `dev-mcp` check green).

## User Blockers (STOP and remind user before starting M8.1)
- **M7 milestone gate review is still pending** — do NOT skip straight into coding M8.1; remind the user at session start to review and visually/functionally verify M7 first (or confirm they want to proceed to M8.1):
  1. **Eval graph (`cargo run -p luft`, open `tests/fixtures/lichess_game.pgn`):** verify curve (`E` rising to `#2`, `#1`, terminal `7. Nd5#`), `?!`/`?`/`??` markers, hover readout, click/drag scrubbing, and variation branch-point cursor returning to main line on click.
  2. **Whole-game analysis (`Ctrl+Shift+A` on a ~40-move game at `1s`/move + one manual comment/drawing):** verify dialog (Depth hidden for Lc0), live progress/tally/Follow/Cancel bar, live eval graph updates, annotated PGN output, and `Engine -> Remove Auto-Annotations` keeping manual annotations intact.

## Done in M7.4
- **Headless evaluation graph (`crates/app/src/eval_graph.rs`, re-exported from `crates/app/src/lib.rs`):**
  - `project_eval_graph` plots White's `E` across `GameTree::main_line()` from `AnalysisCache` (preserving WDL/Q), PGN `[%eval]`, and terminal mate/draw fallback once an engine/PGN eval exists.
  - Generates midline-split White/Black SVG fill polygons with exact `E = 0.5` crossings, curve stroke, error-NAG (`?!`/`?`/`??`) + isolated-point markers, collision-free move-number ticks, active/variation-ancestor cursor, hover readout, and click hit-testing.
  - Added 5 unit tests in `eval_graph`.
- **Slint UI & controller (`crates/app/ui/main.slint`, `crates/app/src/main.rs`):**
  - Added auto-hiding `eval-graph-panel` under the move list with left-click/drag-scrub navigation via `Action::SelectNode`, O(1) hover updates, and live syncing on tree/engine/batch/strip events.
  - Added headless Slint UI test (`headless_eval_graph_updates_live_hovers_and_clicks_to_navigate`) and batch-streaming graph assertions.

## Next
1. Remind the user that the **M7 milestone gate review** is still pending (see User Blockers above) and confirm whether to review M7 now or proceed.
2. Once approved, start **M8.1** (URL parser and classifier for lichess games/studies and chess.com live/daily/analysis URLs).

## Open issues and gotchas
- Panel stats rows elide on narrow panels; revisit if needed.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft` with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>`
