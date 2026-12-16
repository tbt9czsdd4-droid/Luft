# Handoff: 2026-12-16, after M1.2

## State
- Milestone: M1 Board, game tree, navigation (2/5 tasks done)
- Last commit: `M1.2` Unified `Action` enum, headless `AppState::apply` returning `Effect`s, and default navigation/board `Keymap` in `crates/app`
- Build and tests: green (`./scripts/check.sh` passes; 35/35 offline tests green, 1 `#[ignore]` live engine test)

## Done this session
- Added headless library entry `crates/app/src/lib.rs` exporting `action`, `state`, and `keymap` with zero Slint window dependency.
- Implemented `crates/app/src/action.rs` (`Action` enum covering game lifecycle, board move input/click-click/promotion, tree navigation, variation edits, per-node annotations/drawings, and board/view toggles).
- Implemented `crates/app/src/state.rs` (`AppState`, `PendingPromotion`, `Effect`, and `AppState::apply`) with invariant-backed `current_node`, click-click selection with castling-before-reselect (Standard and Chess960), promotion picker state, variation promotion/deletion, annotation edits, dirty tracking, and UI query helpers (`legal_targets_for_selection`, `last_move_squares`, `checked_king_square`).
- Implemented `crates/app/src/keymap.rs` (`Modifiers`, `Key`, `KeyChord`, `ShortcutScope`, `KeyBinding`, `Keymap`) mapping all M1/core default shortcuts from `ROADMAP.md` with macOS `Cmd` / Linux-Windows `Ctrl` normalization, display labels, and `text_input_focused` suppression for single keys and `Ctrl+Backspace`.
- Added 8 headless unit tests across `state` and `keymap` exercising keyboard-only nested variation creation/promotion/deletion, navigation, click-click/castling/promotion flows, annotations, view toggles, and keymap scoping without opening a window.
- Ticked `M1.2` in `ROADMAP.md` and logged M1.2 decisions in `AGENTS.md`.

## Next
- Task: **M1.3** Build interactive Slint board: click-click and drag-drop moves with drag ghost, legal-move dots, promotion picker, last-move and check highlights, board flip (`F`), and rank/file coordinates.
- First step: Wire `luft::AppState` and `luft::Keymap` into `crates/app/src/main.rs` and `crates/app/ui/main.slint` (keeping the `.slint` layer purely presentational), adding board projection from `AppState` (flipped/unflipped coords, rank/file labels, last-move/check/selection highlights, legal-move dots, drag ghost, promotion picker overlay, and `F` flip shortcut). Remember to include a concrete manual visual check and inspect via `dev-mcp` where possible.

## Open issues and gotchas
- Keep temporary M0 spike modules (`spike_draw.rs`, `spike_engine.rs`, `crates/engine/src/spike.rs`) behind their CLI flags until superseded (M1.3 replaces static board rendering for normal launch; keep `--spike-draw` / `--spike-engine` compiling or cleanly isolated).
- `crates/app` now has both `src/lib.rs` (`luft` lib) and `src/main.rs` (`luft` bin); import `luft::{Action, AppState, Effect, Keymap, ...}` from `main.rs` instead of re-declaring `mod action`/`mod state`/`mod keymap` in `main.rs`.

## Waiting on the user
- None.

## How to run
- `./scripts/check.sh`
- `cargo test -p luft --lib`
- `cargo run -p luft`
