# Handoff: 2026-12-18, after M11.1

## State
- Release: **v0.1.3** tagged and published.
- Milestone: **M11: Position setup / Board editor** in progress (`M11.1` done; `M11.2` and `M11.3` remaining).
- Build and tests: green (`./scripts/check.sh` passes — `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`).

## What M11.1 landed (`crates/core`)
- New `crates/core/src/draft.rs` (re-exported from `crates/core/src/lib.rs`) implementing pure, UI-free `PositionDraft`, `CastlingOption`, `DraftError`, `PositionIssue`, and `DraftValidationError`.
- Presets & constructors: `startpos`, `empty`, `from_position(&PositionState)`, `chess960(sp)` (`0..=959`), `from_fen`, and `from_fen_smart` (auto-detects Shredder-FEN and non-standard X-FEN castling rights into `CastlingMode::Chess960`).
- Board & metadata editing with automatic invariant pruning: `set_piece`/`place_piece`/`remove_piece`/`move_piece`/`clear_board`/`reset_to_startpos`, `set_turn`/`toggle_turn`, `set_castling_mode`, dynamic `castling_options()` (4 fixed Standard slots vs dynamic rank-1/8 Chess960 rook slots with same-side mutual exclusion), `ep_candidates()` + `set_ep_square`, and halfmove/fullmove counters.
- Scharnagl Chess960 generator (`scharnagl_backrank`, `scharnagl_sp_from_backrank`, `PositionDraft::chess960_sp`) exhaustively unit-tested across all 960 starting positions.
- Live FEN serialization (`to_fen` works on illegal drafts too) and `validate() -> Result<PositionState, DraftValidationError>` with specific human-readable diagnostics (including distinct `AdjacentKings`, back-rank pawn squares, king counts, opposite/impossible check, and material details).
- Added `GameTree::from_position_state(PositionState)` in `crates/core/src/tree.rs` and shared `parse_fen_setup` in `crates/core/src/fen.rs`.

## Locked M11 design decisions (confirmed with user)
- **Window:** Standalone `BoardEditorWindow` (`crates/app/ui/board_editor.slint`) so editing never interferes with the main window, game tree, or active engine until explicitly loaded.
- **Entry & shortcut:** `File -> Setup Position...` with remappable default shortcut `Ctrl+E`.
- **Initial state:** Pre-populated with the currently displayed board position, with `Start Position`, `Clear`, `Current Board`, and `Flip` (`F`) buttons one click away.
- **Chess960:** `Standard | Chess960` toggle (auto-selected when main board is in Chess960), `Random 960` button + SP `0–959` input, and dynamic rank-1/8 castling checkboxes when Chess960 is active.
- **Commit actions:** **Load Position** (loads with engine stopped, spoiler-free) and **Load & Analyze** (loads and immediately starts engine analysis).

## Next
- Start **M11.2**: build standalone `BoardEditorWindow` (`crates/app/ui/board_editor.slint`), wire `File -> Setup Position...` and remappable `Ctrl+E` (`Action::OpenBoardEditor`), pre-populate from the current board position, and implement the interactive active-theme 8x8 editor board, White/Black piece palettes, pointer & trash tools, drag-from-palette, drag-to-move/drag-off-board-to-delete, click-to-stamp, right-click delete, drag ghost, flip (`F`), and `Start Position` / `Clear` / `Current Board` actions, with headless tests.

## Open issues and gotchas
- Earlier CI run showed `menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state` failing on `macos-latest` (`Ctrl+C` vs `Cmd+C`) and a `windows-latest` clippy issue.
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision.

## How to run
- `./scripts/check.sh`
- `cargo run --release`
