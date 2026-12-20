# Handoff: 2026-12-20, after M15.1

## State
- Milestone: **M15: Interactive Search Controls (`searchmoves` Focus/Exclude & Show Threat)** — **`M15.1` complete**, next task is **`M15.2`**.
- Release baseline: **v0.1.8** (M14.1 and M15.1 landed on top of v0.1.8).
- Build and tests: green (`./scripts/check.sh` passes across `luft`, `luft-core`, `luft-engine`, and `luft-vision`).

## What landed in M15.1
- **Null-move & legal UCI primitives (`crates/core`):** Added `NullMoveError` (`GameOver`, `InCheck`), `PositionState::null_move()`, and `PositionState::legal_uci_moves()` in [crates/core/src/chess.rs](file:///home/patrick/projects/Luft/crates/core/src/chess.rs) (re-exported in [crates/core/src/lib.rs](file:///home/patrick/projects/Luft/crates/core/src/lib.rs)). `null_move()` flips side-to-move, clears en passant, resets `halfmoves` to `0` (preventing false 50-move draws from hiding threats), increments `fullmoves` when passing from Black to White, preserves Standard and Chess960 castling rights (outer and inner rooks), and rejects finished and in-check positions.
- **`searchmoves` & threat search requests (`crates/engine`):** Added `SearchKind` (`Normal`, `Restricted`, `Threat`), `SearchLimit::go_command_with_moves()`, `SearchRequest::searchmoves`/`kind`/`effective_kind()`/`go_command()`/`with_searchmoves()`/`for_node_with_searchmoves()`/`for_threat_position()`/`for_threat()`, and tagged `SearchAction::Started`/`Ended`, `SearchInfo`, and `SearchVerboseStats` with `kind` in [crates/engine/src/search.rs](file:///home/patrick/projects/Luft/crates/engine/src/search.rs). `SearchMachine` emits `go ... searchmoves ...` for both alpha-beta and MCTS, filters unrequested root moves out of `Info` and Lc0 `VerboseMoveStats` (preserving `VerboseTarget::Node` and `currmove`), converts threat scores to White POV via the flipped `side_to_move`, syncs `UCI_Chess960`, and preserves restrictions across restarts.
- **Transient cache isolation (`crates/app`):** Extended `AnalysisCache` in [crates/app/src/analysis.rs](file:///home/patrick/projects/Luft/crates/app/src/analysis.rs) with dedicated `restricted(node)` / `threat(node)` slots and `clear_restricted()` / `clear_threat()` helpers so restricted and threat searches never overwrite or pollute normal per-node `get(node)` entries (and always start clean on restricted/threat restarts, even for MCTS).
- **Tests:** Added unit tests in `crates/core/src/chess.rs`, `crates/engine/src/search.rs`, `crates/app/src/analysis.rs`, and `crates/app/src/engine_session.rs`.

## Next
- Start **`M15.2`**: Interactive `searchmoves` Focus & Exclude workflow (`crates/app`, `ui/main.slint`).

## Open issues and gotchas
- `PositionState::null_move()` can succeed with a stalemate position if the opponent has zero legal moves after passing the turn; `SearchRequest::for_threat` / `for_threat_position` return `None` in that case (useful for M15.3 status feedback).
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision, 3D physical-board homography, scoresheet text OCR, CLI file arg, unsaved-changes close guard, undo/redo.

## How to run
- `./scripts/check.sh`
- `cargo run --release`
