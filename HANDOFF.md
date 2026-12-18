# Handoff: 2026-12-18, after M11.2

## State
- Release: **v0.1.3** tagged and published.
- Milestone: **M11: Position setup / Board editor** in progress (`M11.1` and `M11.2` done; `M11.3` final task remaining).
- Build and tests: green (`./scripts/check.sh` passes — `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`).

## What M11.1–M11.2 landed
- **Core (`crates/core/src/draft.rs`):** Pure `PositionDraft`, `CastlingOption`, `DraftError`, `PositionIssue`, `DraftValidationError`, Scharnagl Chess960 SP `0–959` generator + reverse lookup, auto-pruned Standard/Chess960 castling and EP candidates, live FEN serialization/parsing (`from_fen` / `from_fen_smart`), live validation, and `GameTree::from_position_state`.
- **Action / Menu / Keymap (`crates/app/src/{action,state,menu,keymap}.rs`):** Added `Action::OpenBoardEditor`, `Effect::OpenBoardEditor`, `MenuCommand::SetupPosition` (`File -> Setup Position...`), and remappable `Ctrl+E` shortcut (`setup_position`, also in Preferences -> Shortcuts & `?` cheat sheet).
- **Headless editor (`crates/app/src/board_editor.rs`):** `BoardEditorState`, `EditorTool` (`Pointer`, `Trash`, `Piece(Piece)`), unified board-normalized pointer state machine supporting click-to-stamp (with toggle-off on same piece), drag-from-palette, drag-to-move, drag-off-board-to-delete, right-click delete, drag ghost, flip, and presets (`Start Position`, `Clear`, `Current Board`).
- **Standalone window (`crates/app/ui/board_editor.slint`, wired in `crates/app/src/main.rs`):** `BoardEditorWindow` opens pre-populated from the current main board without affecting the main window or running engine, mirrors active board theme/texture/piece set/coordinates live, swaps top/bottom piece palettes on flip (`F`), closes on `Esc`/`Close` (cancelling an active drag first), and hides when the main window closes.

## Locked M11 design decisions (confirmed with user)
- Standalone `BoardEditorWindow`, `File -> Setup Position...` (`Ctrl+E`), pre-populated from current board, `Standard | Chess960` toggle + `Random 960` & SP `0–959` input + dynamic rank-1/8 castling checkboxes, and dual commit buttons: **Load Position** (engine stopped) and **Load & Analyze** (starts engine immediately).

## Next
- Start **M11.3**: add metadata controls to `BoardEditorWindow` (side-to-move toggle, dynamic Standard/Chess960 castling checkboxes, `Standard | Chess960` toggle with `Random 960` and SP `0–959` input, smart en passant selector, halfmove/fullmove counters), live bidirectional FEN input + Copy FEN, live validation status banner, editor shortcuts (`Esc`, `Ctrl+V` FEN paste, `Ctrl+C` copy FEN), and dual **Load Position** / **Load & Analyze** actions loading into the main window, with integration tests and visual verification (then run the M11 milestone gate).

## Open issues and gotchas
- Earlier CI run showed `menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state` failing on `macos-latest` (`Ctrl+C` vs `Cmd+C`) and a `windows-latest` clippy issue.
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision.

## How to run
- `./scripts/check.sh`
- `cargo run` (or `cargo run --release`)
