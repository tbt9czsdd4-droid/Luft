# Handoff: 2026-12-17, after M6.3 & M0 spike cleanup (M6 gate)

## State
- Milestone: **M6 Drawing and annotations** (3/3 done — ready for **M7.1** once user finishes any M6 visual check).
- Last commit: `M6.3: Remove temporary M0 drawing and engine spike code`.
- Build and tests: green (`./scripts/check.sh`, 194 offline tests passing, 2 `#[ignore]` live tests; `dev-mcp` feature builds cleanly).

## Done in M6.3 (+ M6 cleanup)
- `crates/core/src/annotations.rs`: added `NodeAnnotations::move_nag()` helper (returns active `$1`–`$6` move-assessment NAG).
- `crates/app/src/movelist.rs`: projected per-node `has_comment` indicators (`white_has_comment`, `black_has_comment`, `MoveTokenView::has_comment`) plus active node `current_comment` and `current_move_nag` on `MoveListView`.
- `crates/app/src/menu.rs`: added `MoveContextCommand` (`promote-variation`, `promote-to-main-line`, `edit-comment`, `nag-1`..`nag-6`, `nag-clear`, `delete-from-here`) and `project_move_context_menu(tree, target)` with unit tests.
- `crates/app/ui/main.slint` & `crates/app/src/main.rs`:
  - Added multi-line scrollable node comment editor under the move list (prose only via `Action::SetComment`, preserving `[%cal]`/`[%csl]`/`[%eval]`/`[%clk]` and other `[%...]` tags), with `Esc` returning focus to `key-handler`.
  - Wired focus-aware shortcut suppression (`comment-focused` clears `NoTextInput` `MenuBar` shortcuts and passes `text_input_focused` to `Keymap::lookup`; `capture-key-pressed` handles `Esc` and `Global` `Alt+1`–`Alt+6` without inserting digits).
  - Added compact clickable NAG toggle chips (`!`, `?`, `!!`, `??`, `!?`, `?!`) in the comment header and subtle comment-indicator dots on annotated moves in the move list.
  - Added shared `ContextMenuArea` on move-list cells, variation chips, and the `Start` button (Promote Variation, Promote to Main Line, Edit Comment, Set NAG submenu with checkable `$1`–`$6` + Clear NAG, Delete From Here).
  - Removed temporary M0 `--spike-draw` / `--spike-engine` CLI flags, HUD bars, and modules (`crates/app/src/spike_draw.rs`, `crates/app/src/spike_engine.rs`, `crates/engine/src/spike.rs`).

## Next
- Start **M7.1** (move classification and auto-annotation in `crates/core`: classify moves by `E` lost with configurable thresholds near 0.05 / 0.10 / 0.20 for `?!`, `?`, `??`, emit NAGs, `[%eval]`, short notes, and best-line variations tagged so generated annotations can be stripped in one action without overwriting user annotations, plus unit tests).

## Open issues and gotchas
- Panel stats rows elide on narrow panels; revisit if needed.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft` with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>`
