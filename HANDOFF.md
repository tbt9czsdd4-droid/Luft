# Handoff: 2026-12-17, after M6.3 (M6 gate)

## State
- Milestone: **M6 Drawing and annotations** (3/3 done — **at M6 milestone gate**, awaiting user review before starting M7).
- Last commit: `M6.3: Add node comment editor, NAG shortcuts/chips, and move-list context menu`.
- Build and tests: green (`./scripts/check.sh`, 205 offline tests passing, 3 `#[ignore]` live tests; `dev-mcp` feature builds cleanly).

## Done in M6.3
- `crates/core/src/annotations.rs`: added `NodeAnnotations::move_nag()` helper (returns active `$1`–`$6` move-assessment NAG).
- `crates/app/src/movelist.rs`: projected per-node `has_comment` indicators (`white_has_comment`, `black_has_comment`, `MoveTokenView::has_comment`) plus active node `current_comment` and `current_move_nag` on `MoveListView`.
- `crates/app/src/menu.rs`: added `MoveContextCommand` (`promote-variation`, `promote-to-main-line`, `edit-comment`, `nag-1`..`nag-6`, `nag-clear`, `delete-from-here`) and `project_move_context_menu(tree, target)` with unit tests.
- `crates/app/ui/main.slint` & `crates/app/src/main.rs`:
  - Added multi-line scrollable node comment editor under the move list (prose only via `Action::SetComment`, preserving `[%cal]`/`[%csl]`/`[%eval]`/`[%clk]` and other `[%...]` tags), with `Esc` returning focus to `key-handler`.
  - Wired focus-aware shortcut suppression (`comment-focused` clears `NoTextInput` `MenuBar` shortcuts and passes `text_input_focused` to `Keymap::lookup`; `capture-key-pressed` handles `Esc` and `Global` `Alt+1`–`Alt+6` without inserting digits).
  - Added compact clickable NAG toggle chips (`!`, `?`, `!!`, `??`, `!?`, `?!`) in the comment header and subtle comment-indicator dots on annotated moves in the move list.
  - Added shared `ContextMenuArea` on move-list cells, variation chips, and the `Start` button (Promote Variation, Promote to Main Line, Edit Comment, Set NAG submenu with checkable `$1`–`$6` + Clear NAG, Delete From Here).
  - Added headless Slint UI test verifying comment editing, tag preservation, focus/shortcut suppression with real `WindowEvent::KeyPressed`, `Alt+1`–`Alt+6`, NAG chips, context-menu actions, and full PGN file + clipboard round-trip.

## Next
- **User review at M6 gate:** visually verify M6.3 annotation UI and decide whether to remove the temporary M0 `--spike-draw`/`--spike-engine` CLI flags and spike modules before starting **M7.1** (move classification & auto-annotation in `crates/core`).

## Open issues and gotchas
- Decide with user at M6 gate whether to remove `--spike-draw`/`--spike-engine`.
- Panel stats rows elide on narrow panels; revisit if needed.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft` with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>`
