# Handoff: 2026-12-16, after M1.5 (M1 complete — milestone gate)

## State
- Milestone: **M1 Board, game tree, navigation — COMPLETE (5/5 tasks done; awaiting milestone review gate)**
- Last commit: `M1.5` Top-level `MenuBar` dispatching unified `Action`s with synced enabled/checked states
- Build and tests: green (`./scripts/check.sh` and `cargo check --features dev-mcp -p luft` pass with zero warnings; 50/50 offline tests green, 1 `#[ignore]` live engine test)

## Done this session
- Added pure-Rust `crates/app/src/menu.rs` (exported from `crates/app/src/lib.rs`): `MenuCommand` (stable Slint command IDs mapping 1-to-1 to `Action`), `MenuState`, and `project_menu_state` computing `board_flipped`, navigation, variation, and delete enabled states, with 3 unit tests verifying ID round-trips, keymap parity, enabled states across nested trees, and identical state transitions between menu commands and keyboard shortcuts.
- Added Slint 1.19 top-level `MenuBar` in `crates/app/ui/main.slint` (`File`: New Game; `View`: checkable Flip Board; `Navigate`: First/Previous/Next/Last Move, Previous/Next Variation, Variation Branch Point, Return to Main Line; `Variations`: Promote Variation, Promote to Main Line, Delete From Here) routing through a single `menu-action(string)` callback, sizing content from `key-handler.width`/`key-handler.height` below the menu bar, and two-way binding `menu-board-flipped` (`in-out` `<=>`) so checkable activation preserves synchronization.
- Wired `UiController::sync_menu` and `on_menu_action` in `crates/app/src/main.rs` into `UiController::dispatch` -> `AppState::apply`, plus a headless `MinimalSoftwareWindow` integration test verifying `MainWindow` instantiation, synced `menu-*` states, and single-fire behavior for `F`, `LeftArrow`, `DownArrow`, and `Ctrl+Up` (no double-firing between `MenuBar` shortcuts and `FocusScope`).
- Ticked `M1.5` in `ROADMAP.md` and updated the `AGENTS.md` decisions log.

## Next
- **Milestone gate:** Stop and wait for the user's M1 review and visual check (`cargo run -p luft`).
- Once M1 is approved, start **M2.1**: Add FEN parsing with clear, specific error messages, FEN serialization, and `CopyFen` (`Ctrl+C` when no text field is focused) with unit tests.

## Open issues and gotchas
- Keep `--spike-draw` and `--spike-engine` compiling/working until superseded in M3/M4/M6.
- When text input widgets arrive in M5/M6 (and key remapping in M9.1), re-verify Slint `MenuItem.shortcut` interaction with `TextInput` focus and custom bindings (especially single-key shortcuts like `F` and arrow keys).

## Waiting on the user
- M1 milestone gate sign-off and visual check of board interaction, nested variation move list, keyboard navigation/editing, and top-level `MenuBar` (`cargo run -p luft`).

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft`
