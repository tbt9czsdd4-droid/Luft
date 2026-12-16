# Handoff: 2026-12-16, after M4.4

## State
- Milestone: **M4 Arrows, eval bar, line preview (4/5)**.
- Last commit: `M4.4` line preview and play shortcuts.
- Build and tests: green (`./scripts/check.sh`, `cargo check --features dev-mcp -p luft`; 164 offline tests, 3 `#[ignore]` live tests).
- M4.4 manual check passed (user, Stockfish); best move then moved from `Enter` to `F1`. Engine paths are in Claude's memory.

## Done in M4.4
- User decisions: hover previews on a **moved board** (engine arrows hidden, eval bar unchanged); hovering move k of a line previews up to it, hovering the score/stat area previews the whole shown line; clicking a move plays the line up to it (existing moves reused); `F1`–`F4` play the first move of lines 1–4 (also Engine menu; user rejected `Enter` for line 1, it is unbound).
- `preview.rs`: `LineHover { row, plies }` (by screen position, so the preview matches what is under the pointer after re-ranks), `BoardPreview`, `hovered_preview`, `hover_is_valid`.
- `analysis.rs`: `PvMoveView`, `san_line_moves`; `AnalysisRowView.moves` replaces `pv` (`pv_text()`, `uci_prefix()`).
- `project_squares(state, pointer, preview)`: preview position, last move, check; no selection/legal/drag marks.
- `Action::PlayUciLine`, `Action::PlayEngineLine(rank)` -> `Effect::PlayEngineLine`, resolved in `UiController::play_engine_line` against the analysis cache. `MenuCommand::PlayEngineLine(0..=3)`.
- `UiController`: `analysis_rows` + Slint models updated in place (`update_model_in_place`) so hovered elements survive the 150 ms refresh; hover/preview cleared on `PositionChanged`/`GameReplaced`; Slint callbacks `analysis-line-hovered/unhovered/clicked(row, plies)`.
- `main.slint`: per-move chips (hover highlight), score-area hover zone, right-edge fade for cut-off moves.
- Tests: preview, board, state, keymap/menu, headless engine UI test (preview, in-place models, click, `F1`, `F2`). Headless screenshots OK.

## M4.4 manual check (passed)
`cargo run -p luft`, `Space` with Stockfish: hover a move (board shows the position after it, arrows hidden, depth keeps rising), hover a score (whole line), still mouse during updates (no flicker), click a move (line added/reused), `F1`–`F3` and Engine menu play lines 1–3.

## Next: M4.5 (lichess-like arrows), then M4 milestone gate
- Confirm shaft width/opacity with the user first (memory: thinner, slightly transparent).
- After M4.5: run M4 `Done when:` checks, summarise, wait for review.

## Open issues and gotchas
- `./scripts/check.sh` failed once more (exit 101) without captured output; 8 reruns green. If it recurs, save the full output.
- Keep `--spike-draw` and `--spike-engine` (and `spike.rs`) working until superseded in M4/M6.
- Arrow thresholds in `ArrowOptions::default()` until M5.2 (persist via `patch_config_file`, not `save()`); view options likewise.
- Panel stats rows elide on narrow panels; revisit with M5 layout.
- Provisional shortcuts reviewed in `M9.1`.
- `AGENTS.md` ~1,190 words: condense the Decisions log before adding more.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft`
