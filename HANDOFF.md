# Handoff: 2026-12-17, after M7 review (ready for M8.1)

## State
- Milestone: **M7 Game analysis and auto-annotation** complete and user-verified (4/4 done: **M7.1–M7.4** + M7.4 dynamic eval-graph polish).
- Next milestone: **M8 Link import** (0/3 done; starting with **M8.1**).
- Build and tests: green (`./scripts/check.sh`, 232 offline tests passing, 2 `#[ignore]` live tests; `dev-mcp` check green).

## User Blockers
- None. M7 milestone gate review (eval graph and whole-game analysis) is approved.

## Done since M7.4
- **Dynamic evaluation-graph Y-scale & headroom (`crates/app/src/eval_graph.rs`, `crates/app/ui/main.slint`, `crates/app/src/main.rs`):**
  - Added `YScale::from_scores` auto-fitting the game's `[min_e, max_e]` (always including `50%`, minimum `0.28` span, and `14%` opposite-side cushion for one-sided games so the `50%` midline sits cleanly inside the plot).
  - Increased vertical viewbox padding to `15%` (`PLOT_PAD_Y = 30.0`) and plot height to `60px` (`eval-graph-panel` `100px`) so `100%`/`0%` lines and the `7px` cursor dot never touch or clip the borders.
  - Wired dynamic `midline_y`, `guide_75_y`, and `guide_25_y` into Slint and added unit tests covering one-sided and close-game scaling.

## Next
- Start **M8.1** in `ROADMAP.md`: implement URL parser and classifier for lichess games (trimming 12-char player IDs to 8 chars), lichess studies, and chess.com live, daily, and analysis URLs, with unit tests.
- Keep `M8.1` focused purely on offline URL parsing/classification (HTTP fetching is `M8.2`, Smart Paste / File menu wiring is `M8.3`).

## Open issues and gotchas
- Panel stats rows elide on narrow panels; revisit if needed.
- Remember M8.2 later needs a `User-Agent` header with app + contact info for Chess.com PubAPI; confirm any contact string with the user when reaching M8.2 if needed.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft` with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>`
