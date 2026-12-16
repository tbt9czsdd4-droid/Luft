# Handoff: 2026-12-16, after M4.4

## State
- Milestone: **M4 Arrows, eval bar, line preview (4/5)**.
- Last commit: `M4.4` line preview and play shortcuts.
- Build and tests: green (`./scripts/check.sh`, `cargo check --features dev-mcp -p luft`; 164 offline tests, 3 `#[ignore]` live tests).
- M4.4 manual check (below) **not yet confirmed by the user**. Engine paths are in Claude's memory, not the repo.

## Done in M4.4
- User decisions: hover previews on a **moved board** (engine arrows hidden, eval bar unchanged); hovering move k of a line previews up to it, hovering the score/stat area previews the whole shown line; clicking a move plays the line up to it (existing moves reused); `Enter`/`F2`/`F3`/`F4` play the first move of lines 1–4 (also Engine menu).
- `preview.rs`: `LineHover { row, plies }` (by screen position, so the preview matches what is under the pointer after re-ranks), `BoardPreview`, `hovered_preview`, `hover_is_valid`.
- `analysis.rs`: `PvMoveView`, `san_line_moves`; `AnalysisRowView.moves` replaces `pv` (`pv_text()`, `uci_prefix()`).
- `project_squares(state, pointer, preview)`: preview position, last move, check; no selection/legal/drag marks.
- `Action::PlayUciLine`, `Action::PlayEngineLine(rank)` -> `Effect::PlayEngineLine`, resolved in `UiController::play_engine_line` against the analysis cache. `MenuCommand::PlayEngineLine(0..=3)`.
- `UiController`: `analysis_rows` + Slint models updated in place (`update_model_in_place`) so hovered elements survive the 150 ms refresh; hover/preview cleared on `PositionChanged`/`GameReplaced`; Slint callbacks `analysis-line-hovered/unhovered/clicked(row, plies)`.
- `main.slint`: per-move chips (hover highlight), score-area hover zone, right-edge fade for cut-off moves.
- Tests: preview, board, state, keymap/menu, headless engine UI test (preview, in-place models, click, `Enter`, `F2`). Headless screenshots OK.

## M4.4 manual check (pending)
`cargo run -p luft`, press `Space` with Stockfish:
1. Hover a move in a panel line: the board shows the position after it (last move highlighted), arrows disappear; moving off restores the real position and arrows. Engine keeps analysing the real position (depth keeps rising).
2. Hover the score of a row: whole shown line previewed. Hovered move chip is highlighted.
3. Leave the mouse still on a move while the engine updates: preview stays, no flicker.
4. Click a move: the line up to it is added/reused in the move list and becomes current.
5. `Enter` plays the best move; `F2`/`F3` the 2nd/3rd line (MultiPV=3: `F4` does nothing). Also via Engine menu.
6. Optional: same with Lc0.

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
