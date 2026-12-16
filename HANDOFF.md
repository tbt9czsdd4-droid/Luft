# Handoff: 2026-12-16, after M1.1

## State
- Milestone: M1 Board, game tree, navigation (1/5 tasks done)
- Last commit: `M1.1` Chess960-ready position state, stable `NodeId` arena `GameTree`, variation edits/navigation, and annotation slots in `crates/core`
- Build and tests: green (`./scripts/check.sh` passes; 27/27 offline tests green, 1 `#[ignore]` live engine test)

## Done this session
- Added `shakmaty` (0.30.3) and `thiserror` (2) to `crates/core/Cargo.toml` and logged the addition in `AGENTS.md`.
- Implemented `crates/core/src/error.rs` (`CoreError`), `crates/core/src/chess.rs` (`PositionState`, `MoveRecord`, Chess960-aware UI/UCI/SAN move resolution, castling disambiguation, check/checkmate/stalemate/promotion queries), and `crates/core/src/annotations.rs` (`Nag`, `DrawingColor`, `BoardDrawing`, `NodeAnnotations` with comment, pre-comment, move-assessment NAG replacement, and drawing toggle/recolour).
- Implemented `crates/core/src/tree.rs`: tombstone arena `GameTree` with monotonic stable `NodeId(u32)` (never shifted or reused), cached per-node `PositionState`, PGN headers, move deduplication, variation creation, `promote_variation` (`Ctrl+Up`), `promote_to_main_line` (`Ctrl+L`, supporting deep sub-variations), `delete_subtree` (`Ctrl+Backspace`), all navigation helpers (`parent`, `main_child`, `end_of_line`, `prev_variation`, `next_variation`, `variation_branch_point`, `main_line_ancestor`), and full-history `uci_position_command`.
- Added 12 thorough unit tests across `chess`, `annotations`, and `tree` covering standard + Chess960 castling, en passant, promotion, checkmate/stalemate, stable `NodeId` invariants across edits/deletions, deep variation promotion, navigation, and annotation slots.
- Ticked `M1.1` in `ROADMAP.md` and recorded M1.1 decisions in `AGENTS.md`.

## Next
- Task: **M1.2** Define the unified `Action` enum, `AppState::apply` returning `Effect`s, and default navigation/board keymap in `crates/app`, with headless unit tests covering tree edits and navigation without a window.
- First step: Design `crates/app/src/action.rs`, `crates/app/src/state.rs` (`AppState`, `Effect`), and `crates/app/src/keymap.rs` mapping `ROADMAP.md` default navigation/board/variation shortcuts to `Action`s, keeping all state transitions headless and unit-tested without opening a Slint window.

## Open issues and gotchas
- Keep the temporary M0 spike modules (`spike_draw.rs`, `spike_engine.rs`, `crates/engine/src/spike.rs`) untouched behind their CLI flags until M1.3/M3/M4 supersede them.
- `crates/core` re-exports `shakmaty` primitives (`Square`, `Role`, `Color`, `Piece`, `Move`, `CastlingMode`, etc.), so `crates/app` can consume them directly via `luft_core` without adding a direct `shakmaty` dependency unless needed.

## Waiting on the user
- None.

## How to run
- `./scripts/check.sh`
- `cargo test -p luft-core`
- `cargo run -p luft`
