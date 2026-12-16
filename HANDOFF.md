# Handoff: 2026-12-16, after M4.3

## State
- Milestone: **M4 Arrows, eval bar, line preview (3/5)**.
- Last commit: `M4.3` evaluation bar.
- Build and tests: green (`./scripts/check.sh`, `cargo check --features dev-mcp -p luft`; 160 offline tests, 3 `#[ignore]` live tests).
- M4.3 manual check (below) confirmed by the user with Stockfish (all passed). Machine engine paths are in Claude's memory, not in the repo.
- M4.2 Lc0 checks passed (user, local Lc0 profile `lc0`): N >= 1% filter, Visits % / Policy labels, no stutter.

## Done in M4.3
- User decisions: bar on the **left** by default, side Left/Right in the View menu, `B` hides/shows; text = compact White-POV score (arrow-label format: `+0.3`, `-12`, `#5`, `#-3`; `55%` when only WDL/Q); neutral 50% bar without text when there is no evaluation; all session-only until M5.2.
- `eval_bar.rs`: `EvalBarSide`, `EvalBarView { bottom_share, bottom_is_white, text, text_at_bottom }`, `eval_bar_view(analysis, flipped)`. Fill = `E` of `NodeAnalysis::best_line()`; text sits at the leading side's end (White's when level). `arrows::compact_score`/`winrate` are now `pub(crate)`.
- `AppState::eval_bar_side`, `Action::SetEvalBarSide`; menu commands `ShowEvalBar` (`B`) and `EvalBarSide(..)` (radio submenu "Evaluation Bar Side", rebuilt in `sync_menu`).
- `UiController::sync_eval_bar` runs next to `sync_engine_arrows` (board sync, engine sync, engine poll).
- `main.slint`: `EvalBar` struct property; bar width `clamp(content-height * 3.5%, 18px, 30px)` is reserved before sizing the board (board shifts right when the bar is left); White `#f2f2f2`, Black `#403d39`, midpoint tick, 200 ms animation.
- Tests: `eval_bar` unit tests, state test, headless UI test (score, flip, side menu, `B`, neutral). Headless screenshots looked right.

## M4.3 manual check (passed)
`cargo run -p luft`, press `Space` with Stockfish:
1. Bar left of the board; White's part at the bottom grows with White's advantage; score shown at the leading side's end.
2. `F` flips the bar with the board; `B` hides it (board recentres); View -> Evaluation Bar Side -> Right moves it.
3. New position without output: 50% grey/white, no text. Mate positions fill the bar and show `#n`.
4. Text readable at the bar width (font ~40% of width); colours acceptable.

## Next: M4.4 (line preview + play shortcuts)
- Hover analysis line previews on the board without touching the search; `Enter`, `F2`, `F3`, `F4` play top moves.
- Ask the user: preview style (ghost pieces vs moved board, arrows on/off during preview), whether hovering individual PV moves previews up to that move.

## Open issues and gotchas
- M4.5 (lichess-like thinner, slightly transparent arrows): confirm width/opacity with the user first.
- Keep `--spike-draw` and `--spike-engine` (and `spike.rs`) working until superseded in M4/M6.
- Arrow thresholds live in `ArrowOptions::default()` until M5.2 Preferences (persist via `patch_config_file`, not `save()`); eval bar side/visibility likewise.
- Panel stats rows elide on narrow panels; revisit with M5 layout.
- Provisional shortcuts reviewed in `M9.1`.
- One-off unexplained `./scripts/check.sh` failure earlier; if it recurs, capture the failing test.
- `AGENTS.md` ~1,170 words: condense the Decisions log before adding more.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft`
