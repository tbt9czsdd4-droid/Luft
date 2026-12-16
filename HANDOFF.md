# Handoff: 2026-12-16, after M1.4

## State
- Milestone: M1 Board, game tree, navigation (4/5 tasks done)
- Last commit: `M1.4` Move list panel with nested variations, click-to-jump navigation, and keyboard navigation/variation shortcuts
- Build and tests: green (`./scripts/check.sh` and `cargo check --features dev-mcp -p luft` pass with zero warnings; 46/46 offline tests green, 1 `#[ignore]` live engine test)

## Done this session
- Added pure-Rust `crates/app/src/movelist.rs` (exported from `crates/app/src/lib.rs`): `project_move_list` linearises `GameTree` into 2-column main-line move-pair rows and wrapped, indented variation rows with true FEN move numbers, NAG glyph suffixes, active-node scroll offsets, and `resolve_raw_id` lookup, plus 5 headless unit tests covering nested variations, consecutive branch points, White-move variation splits, custom Black-to-move FENs, and line wrapping.
- Updated `crates/app/ui/main.slint` with a responsive split layout (board left, move list panel right): status header + clickable `Start` pill, `ScrollView` (`content-width`/`content-height`/`content-y`) rendering main-line rows and indented clickable variation move chips with active highlight + `ensure-move-visible`, and bottom nav bar (`|<`, `<`, `>`, `>|`, `Flip`).
- Refactored `crates/app/src/main.rs` around a clean `UiController` dispatching all board, move-list, nav-button, and keyboard actions through `AppState::apply`, wiring `Effect::SyncMoveList`, and handling X11/Wayland `Ctrl+letter` control-code decoding (`Ctrl+R`, `Ctrl+L`, `Ctrl+N`) in `slint_text_to_key`.
- Ticked `M1.4` in `ROADMAP.md` and updated `AGENTS.md` decisions log.

## Next
- Task: **M1.5** Add top-level `MenuBar` dispatching existing `Action`s (File: New Game; View: Flip; Navigate/Variations) so menus and keyboard shortcuts share one code path.
- First step: Add Slint 1.19 `MenuBar` to `MainWindow` in `crates/app/ui/main.slint` with `File` (`New Game`), `View` (`Flip Board`), `Navigate` (`First Move`, `Previous Move`, `Next Move`, `Last Move`, `Previous Variation`, `Next Variation`, `Variation Branch Point`, `Return to Main Line`), and `Variations` (`Promote Variation`, `Promote to Main Line`, `Delete From Here`), wired directly to `UiController::dispatch` in `crates/app/src/main.rs`. Note: **M1.5 is the final task of M1** — run the M1 milestone gate (`Done when:`) and pause for user review afterward.

## Open issues and gotchas
- Keep `--spike-draw` and `--spike-engine` compiling/working until superseded in M3/M4/M6.
- M1.4 UI changes await the user's quick visual check (`cargo run -p luft`).

## Waiting on the user
- Visual verification of M1.4 move list panel, nested variations, click-to-jump, and keyboard navigation/editing shortcuts (`cargo run -p luft`).

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft`
