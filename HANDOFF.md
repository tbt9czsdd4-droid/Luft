# Handoff: 2026-12-16, after M1 approval (ready for M2.1)

## State
- Milestone: **M1 Board, game tree, navigation — COMPLETE & APPROVED (5/5 tasks done)**; starting **M2 Import and export (0/5 tasks done)**
- Last task commit: `M1.5` Top-level `MenuBar` dispatching unified `Action`s with synced enabled/checked states
- Build and tests: green (`./scripts/check.sh` and `cargo check --features dev-mcp -p luft` pass with zero warnings; 50/50 offline tests green, 1 `#[ignore]` live engine test)

## Done since last task
- User completed and passed all M1 visual checks (`cargo run -p luft`).
- Updated `ROADMAP.md` (`M9.1` and Default keyboard shortcuts note) to explicitly schedule reviewing and refining provisional default shortcuts (including `Home`, `End`, `Backspace`, and navigation/variation bindings) with the user.

## Next
- Task: **M2.1** Add FEN parsing with clear, specific error messages, FEN serialization, and `CopyFen` (`Ctrl+C` when no text field is focused) with unit tests.
- First step: Inspect `crates/core/src/chess.rs` (`PositionState::from_fen` / `CoreError`) and `crates/app` (`Action`, `AppState`, `Keymap`, `menu.rs`, `main.slint`, `main.rs`) to add clear FEN error reporting, FEN serialization (`to_fen`), `Action::CopyFen` + `Effect` (plus `arboard` or clipboard wiring — note `arboard` is already in `ROADMAP.md` confirmed crates; log it in `AGENTS.md` decisions log when added), and `Edit`/`File` menu + `Ctrl+C` (`NoTextInput`) shortcut wiring.

## Open issues and gotchas
- Keep `--spike-draw` and `--spike-engine` compiling/working until superseded in M3/M4/M6.
- Provisional shortcuts (`Home`, `End`, `Backspace`, etc.) will be reviewed/refined with the user in `M9.1`; also re-verify Slint `MenuItem.shortcut` interaction with `TextInput` focus when text inputs land in M5/M6.

## Waiting on the user
- None. Ready to start **M2.1**.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft`
