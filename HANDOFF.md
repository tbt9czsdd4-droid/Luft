# Handoff: 2026-12-18, after M11.3 (M11 milestone gate)

## State
- Release: **v0.1.3** tagged and published.
- Milestone: **M11: Position setup / Board editor** complete (`M11.1`, `M11.2`, and `M11.3` all checked off) — **stopped at the M11 milestone gate awaiting user visual verification and review**.
- Build and tests: green (`./scripts/check.sh` passes — `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`).

## What M11 landed
- **M11.1 (`crates/core/src/draft.rs`):** Pure `PositionDraft`, `CastlingOption`, `DraftError`, `PositionIssue`, `DraftValidationError`, Scharnagl Chess960 SP `0–959` generator + reverse lookup, auto-pruned Standard/Chess960 castling and EP candidates, live FEN serialization/parsing (`from_fen` / `from_fen_smart`), live legality validation, and `GameTree::from_position_state`.
- **M11.2 (`crates/app/src/{action,state,menu,keymap,board_editor,main}.rs`, `crates/app/ui/board_editor.slint`):** Standalone `BoardEditorWindow` opened via `File -> Setup Position...` or remappable `Ctrl+E`, pre-populated from the current board without affecting the main window or engine; active-theme board + swapped palettes on flip (`F`), Pointer/Trash/Piece-stamp tools, drag-from-palette, drag-to-move, drag-off-board-to-delete, right-click delete, drag ghost, and `Start Position` / `Clear` / `Current Board` presets.
- **M11.3 (`crates/app/src/{action,state,board_editor,main}.rs`, `crates/app/ui/board_editor.slint`):**
  - Added `Action::LoadSetupPosition { position, analyze }` replacing the main game while explicitly stopping (`analyze: false`) or starting (`analyze: true`) continuous engine analysis (with automatic `UCI_Chess960` sync).
  - Added full metadata sidebar (`White | Black` side to move, `Standard | Chess960` toggle with `Random 960` and live `SP 0–959` input, dynamic Standard `O-O`/`O-O-O` and Chess960 Shredder rook checkboxes, smart En Passant dropdown, Halfmove/Fullmove steppers + direct numeric editing).
  - Added full-width bottom live bidirectional FEN bar + `Copy FEN`, sticky live validation/notice status banner, editor keyboard shortcuts (`Esc`, `F`, `Ctrl+C` copy FEN, `Ctrl+V` paste FEN, suppressed inside focused text inputs), and dual **Load Position** / **Load & Analyze** commit buttons disabled whenever FEN or legality is invalid.
  - Added unit and headless Slint integration tests covering metadata, FEN sync, Chess960, clipboard shortcuts, and dual load flows (including `UCI_Chess960` engine synchronization).

## Next
- Wait for user visual review of the M11 Board Editor (`cargo run`) and decide next milestone / post-M11 priorities (e.g., `v0.1.4` release or CI fixes below).

## Open issues and gotchas
- Earlier CI run showed `menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state` failing on `macos-latest` (`Ctrl+C` vs `Cmd+C`) and a `windows-latest` clippy issue.
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision.

## How to run
- `./scripts/check.sh`
- `cargo run` (or `cargo run --release`)
