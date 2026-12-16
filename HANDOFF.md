# Handoff: 2026-12-17, after M4 (milestone gate passed)

## State
- Milestone: **M4 Arrows, eval bar, line preview: done** (5/5). User passed the M4 gate visual checks on 2026-12-17. Next milestone: **M5 Preferences, engine settings, themes**.
- Last commit: M4 gate record; `M4.5` lichess-style engine arrows before it.
- Build and tests: green (`./scripts/check.sh`, 165 offline tests, 3 `#[ignore]` live tests).

## Done in M4.5
- User decisions: lichess look, but slimmer, keeping Nibbler's loss colours (mockups compared in session). One outline per arrow (round tail, shaft, pointed head) at 70% alpha (`ARROW_ALPHA`), so overlaps within an arrow stay even. Width in % of a square: best 10, others 8 thinning linearly to 4 at 0.10 expected-score loss, 6 if the loss is unknown (no score, or played-move arrow without a line). Head 3x width long, 1.8x width half-base, at least 24/13 viewbox units; tip 2 units before the target centre.
- Labels: user kept the label menu; labels are opaque pills in the arrow's colour on the head base (`main.slint`, `ArrowHeadLabel.fill`).
- Own choices: every arrow draws a head; only the best-ranked arrow per target square gets the label and the one-click move (as before).
- `arrows.rs`: `EngineArrow.loss`, `EngineArrow::width`, `arrow_shape` -> `ArrowShape { path, head_base }` (replaces `arrow_shapes`/`ArrowShapes`); `ArrowLayer.paths` is one outline per arrow in draw order; `HeadLabel.class`.
- Checked: headless app screenshot via Slint MCP (`SLINT_BACKEND=headless`, `SLINT_MCP_PORT`, scratch `LUFT_CONFIG`) with Lc0; zoomed SVG render of the tail arc.

## M4 gate (passed, user, 2026-12-17)
With Stockfish and Lc0: slim translucent arrows with pills readable and flip-correct; arrows and eval bar keep up while clicking through a game; line hover preview, line clicks, `F1`–`F3`, and arrowhead clicks play the right moves.

## Next: M5.1
Runtime loaders for SVG piece sets (`assets/pieces/<set>/`) and board themes (`assets/boards/<theme>.toml`); bundle 2–3 piece sets with `LICENSE` files and several board themes (see `ROADMAP.md`). Ask the user before choosing which piece sets/themes to bundle (licences) and the theme file format (persisted schema).

## Open issues and gotchas
- `./scripts/check.sh` once failed (exit 101) without captured output; many reruns green. If it recurs, save the full output.
- Keep `--spike-draw` and `--spike-engine` (and `spike.rs`) working until superseded in M6.
- Arrow thresholds/widths are constants until M5.2 (persist via `patch_config_file`, not `save()`); view options likewise.
- Panel stats rows elide on narrow panels; revisit with M5 layout.
- Provisional shortcuts reviewed in `M9.1`.
- `AGENTS.md` ~1,190 words: condense the Decisions log before adding more.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft` (add `SLINT_MCP_PORT=<port>`, optionally `SLINT_BACKEND=headless`)
