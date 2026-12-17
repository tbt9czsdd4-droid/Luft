# Handoff: 2026-12-17, after M7.2

## State
- Milestone: **M7 Game analysis and auto-annotation** (2/4 done — **M7.1** and **M7.2** complete).
- Last commit: `M7.2: Build batch game-analysis runner in engine`.
- Build and tests: green (`./scripts/check.sh`, 218 offline tests passing, 2 `#[ignore]` live tests).

## Done in M7.2
- `crates/engine/src/batch.rs` (re-exported from `crates/engine/src/lib.rs`):
  - **Planning (`BatchOptions`, `MoveRange`, `BatchSides`, `BatchDirection`, `ResolvedDirection`, `BatchLimit`, `BatchTargetMove`, `BatchStep`, `BatchPlan`, `BatchError`):**
    - Filters any contiguous tree line (or `tree.main_line()`) by 1-based inclusive fullmove range (`parent.position().fullmoves()`) and sides (`White`/`Black`/`Both`), scheduling only deduplicated non-terminal `parent`/`child` positions needed to classify those moves while recording terminal moves (`child_is_terminal`) and `skipped_terminal_nodes`.
    - Resolves `BatchDirection::Auto` to `Backwards` for `AlphaBeta` (hash reuse) and `Forwards` for `Mcts` (subtree reuse), with explicit overrides.
    - Enforces finite positive per-move limits (`MoveTimeMs`, `Depth`, `Nodes`) and rejects `Depth` for `Mcts` (`BatchError::DepthUnsupportedForMcts`), including when `EngineKind` is auto-detected at `Ready`.
  - **Pure state machine (`BatchCoordinator`, `BatchState`, `BatchProgress`, `BatchPositionResult`, `BatchOutcome`, `BatchEvent`, `BatchStepOutput`):**
    - Drives any `SearchMachine` (either a warm `EngineSession` in M7.3 or a dedicated process in `BatchRunner`), safely replacing an active interactive search (even an identical request), recovering from auto-restarts while discarding partial crash data, and failing cleanly on fatal crashes/errors.
    - Extracts White-POV `PositionAnalysis` per completed position (`multipv 1` for alpha-beta; highest visit count `N` with merged score/WDL/Q for MCTS), ready for `luft_core::annotate_move` / `annotate_nodes`.
    - Clean cancellation (`Running -> Cancelling` via `machine.halt()`, waiting for `bestmove` without emitting truncated results; immediate when waiting/idle).
  - **Non-blocking runner (`BatchRunner`):**
    - Worker-thread wrapper around `EngineProcess`, `SearchMachine`, and `BatchCoordinator`, streaming `BatchEvent`s (including forwarded `SearchAction`s for `AnalysisCache` population) with `cancel()` and clean `shutdown()`/`Drop`.
  - Added 14 deterministic offline tests (12 unit tests including Stockfish/Lc0 fixtures and M7.1 `annotate_nodes` integration, plus 2 Unix mock-engine `BatchRunner` tests).

## Next
- Start **M7.3**: build Whole-Game Analysis dialog (`Ctrl+Shift+A`) and progress/cancel controls in `crates/app` (engine and limit pickers hiding `depth` for MCTS, range/sides/direction options, live board following, per-node `AnalysisCache` population, streaming `annotate_move`, and "Remove auto-annotations" action).

## Open issues and gotchas
- Panel stats rows elide on narrow panels; revisit if needed.
- In M7.3, driving `BatchCoordinator` through the active `EngineSession` avoids reloading the engine/weights when analysing with the selected profile, while `BatchRunner` handles launching another profile cleanly.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft` with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>`
