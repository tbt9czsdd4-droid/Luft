# Handoff: 2026-12-17, after M7.1

## State
- Milestone: **M7 Game analysis and auto-annotation** (1/4 done — **M7.1** complete).
- Last commit: `M7.1: Implement move classification and auto-annotation in core`.
- Build and tests: green (`./scripts/check.sh`, 204 offline tests passing, 2 `#[ignore]` live tests).

## Done in M7.1
- `crates/core/src/eval.rs`:
  - Added `Eval::to_pgn_eval()` (White-POV cp like `"0.18"` / `"-1.45"`, mate `"#2"` / `"#-3"`, `None` on terminal `Mate { moves: 0 }`, inverse-logistic fallback via `expected_score_to_cp` when only WDL/Q exists) and `Eval::from_pgn_eval()` (accepting optional `,depth` suffix for M7.4 eval graph and PGN loading).
- `crates/core/src/annotate.rs` (re-exported from `crates/core/src/lib.rs`):
  - Added `ClassificationThresholds` (defaults `0.05` / `0.10` / `0.20` for `?!` / `?` / `??`, with `normalized()`), `MoveClassification`, `MoveAssessment`, `expected_score_loss`, `classify_loss` (with `1e-12` IEEE-754 decimal-delta tolerance), `classify_move` (`played_is_best` prevents false flags from horizon drift), `eval_for_terminal_position`, and `format_auto_note`.
  - Added `PositionAnalysis`, `AutoAnnotateOptions`, `annotate_move` (supports incremental forwards & backwards streaming and idempotent re-annotation), `annotate_nodes`, `has_auto_annotations`, and `strip_auto_annotations`.
  - Tagged generated `[%eval]`, NAGs, short notes, and variation lengths in `[%luft eval=...;nag=...;note=...;var=...]` (`extra_commands`), keeping user prose clean in the editor, surviving PGN save/reload, never overwriting existing user annotations/variations, and preserving post-annotation user edits, extensions, sub-variations, or promoted lines during stripping.
  - Added 10 new unit tests across `eval.rs` and `annotate.rs` (classification, mates, terminal positions, full-game PGN round-trip + strip, user-annotation preservation, post-edit strip resilience, backwards streaming/re-annotation, Chess960 castling PV, option toggles).

## Next
- Start **M7.2**: build batch game-analysis runner in `crates/engine` (iterate move range and selected sides in chosen direction—backwards default for alpha-beta, forwards for Lc0—apply per-move limit `movetime` / `depth` for alpha-beta / `nodes` for Lc0, report progress, and handle cancellation cleanly, with deterministic unit tests).

## Open issues and gotchas
- Panel stats rows elide on narrow panels; revisit if needed.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft` with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>`
