# Handoff: 2026-12-16, after M1.3

## State
- Milestone: M1 Board, game tree, navigation (3/5 tasks done)
- Last commit: `M1.3` Interactive Slint chess board (click-click, drag-drop with drag ghost, legal-move indicators, promotion picker, last-move/check highlights, board flip `F`, coordinates)
- Build and tests: green (`./scripts/check.sh` and `cargo check --features dev-mcp -p luft` pass; 41/41 offline tests green, 1 `#[ignore]` live engine test)

## Done this session
- Added headless `crates/app/src/board.rs` (exported from `crates/app/src/lib.rs`): `square_to_grid`/`grid_to_square`/`normalized_to_square`, `project_squares`, `project_promotion_choices` (Queen anchored on landing square, expanding inward in both orientations), `BoardPointerController` (unifying click-click, re-click deselect, drag-drop with 0.015 threshold, snap-back on illegal/off-board drops, castling, and promotion), plus 5 headless unit tests.
- Updated `crates/app/ui/main.slint` with purely presentational board layers: light/dark squares, last-move/selected/check (`@radial-gradient`)/drag-hover highlights, contrasting rank/file edge coordinates, pieces (origin hidden during drag), legal-move dots & capture rings, user-drawing/engine-arrow `Path` layers, unclipped drag ghost overlay, promotion picker overlay, and root `FocusScope` key forwarding.
- Updated `crates/app/src/main.rs` to wire `AppState`, `BoardPointerController`, `Keymap`, `slint_text_to_key`, and scalar fast-path drag ghost updates while keeping `--spike-draw` and `--spike-engine` working cleanly.
- Ticked `M1.3` in `ROADMAP.md` and logged M1.3 decisions in `AGENTS.md`.

## Next
- Task: **M1.4** Add move list panel with nested variations and click-to-jump navigation, wired to `AppState` and all navigation/variation shortcuts (`Left`, `Right`, `Up`, `Down`, `Home`, `End`, `Backspace`, `Ctrl+R`, `Ctrl+Up`, `Ctrl+L`, `Ctrl+Backspace`).
- First step: Build a pure-Rust move-list projection in `crates/app` (linearising `GameTree` main line + nested variations into clickable tokens/rows with stable `NodeId`s, move numbers, SAN, NAGs, and active-node highlight), add a side panel in `crates/app/ui/main.slint` (`HorizontalLayout` with responsive board + scrollable move list), and wire `Effect::SyncMoveList` + move-click -> `Action::SelectNode(id)`.

## Open issues and gotchas
- Keep `--spike-draw` and `--spike-engine` compiling/working until superseded in M3/M4/M6.
- M1.3 UI changes await the user's quick visual check (`cargo run -p luft`).

## Waiting on the user
- Visual verification of M1.3 interactive board (`cargo run -p luft`: click-click, drag-drop ghost, legal dots/capture rings, promotion picker, check/last-move highlights, `F` flip, coordinates).

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft`
