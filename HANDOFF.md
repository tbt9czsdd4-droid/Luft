# Handoff: 2026-12-17, after M7.3

## State
- Milestone: **M7 Game analysis and auto-annotation** (3/4 done — **M7.1**, **M7.2**, and **M7.3** complete).
- Last commit: `M7.3: Add Whole-Game Analysis dialog, batch progress controls, and auto-annotation stripping`.
- Build and tests: green (`./scripts/check.sh`, 225 offline tests passing, 2 `#[ignore]` live tests; `dev-mcp` check green).

## Done in M7.3
- **Headless batch UI module (`crates/app/src/batch_analysis.rs`, re-exported from `crates/app/src/lib.rs`):**
  - `GameAnalysisForm`, `GameAnalysisPreview`, `BatchLimitKind`, preset tables (`MOVETIME_PRESETS`, `DEPTH_PRESETS`, `NODES_PRESETS`), and input parsers/formatters (`parse_movetime_input`, `parse_depth_input`, `parse_nodes_input`, `parse_optional_move_number`).
  - `inferred_engine_kind` hides `Depth` immediately for MCTS/Lc0 profiles (via forced kind, discovered identity, or profile/binary name) and switches away from `Depth` when selecting an MCTS engine; computes live position/move/direction/duration previews and disables Start on invalid or empty filters.
  - `BatchAnnotationTracker` streams `luft_core::annotate_move` onto the `GameTree` as positions complete (including partial `[%eval]` streaming during backwards alpha-beta runs and terminal checkmate moves), tracks summary counts (`?!`, `?`, `??`), and formats outcome/strip status messages.
- **Action bus, state, keymap, menu, and warm-session batching (`crates/app/src/{action,state,keymap,menu,preferences,engine_session}.rs`):**
  - Added `Action::{OpenGameAnalysis, CloseGameAnalysis, CancelGameAnalysis, RemoveAutoAnnotations}`, `Ctrl+Shift+A` default binding (also listed in Preferences -> Shortcuts), `Engine -> Whole-Game Analysis...`, and `Engine -> Remove Auto-Annotations` (enabled only when `has_auto_annotations(tree)`).
  - `AppState::remove_auto_annotations` strips only Luft-tagged annotations while preserving user edits and safely moving the cursor back to a surviving ancestor if viewing a pruned auto-variation.
  - `EngineSession` now drives `BatchCoordinator` directly (`start_batch`, `cancel_batch`, `DrainReport::batch_events`), reusing a warm session for the active profile without reloading weights, while `UiController` falls back to `BatchRunner` (with background shutdown) for other profiles.
- **Slint UI & controller (`crates/app/ui/main.slint`, `crates/app/src/main.rs`):**
  - Whole-Game Analysis modal overlay (`Ctrl+Shift+A`, `Esc` to close) with engine picker, Time/Depth/Nodes picker (hiding Depth for MCTS), presets, Sides/Move-range/Direction controls, board-following & annotation toggles, and live preview/validation banner.
  - Non-blocking right-panel batch progress bar with live progress, error tally (`?!`, `?`, `??`), clickable `Follow` toggle (auto-pauses on manual navigation), and graceful `Cancel`.
  - Per-node `AnalysisCache` populates live during both warm-session and dedicated `BatchRunner` runs (and stays visible as `<engine> · cached` after a dedicated run).
  - Added 7 offline tests (4 in `batch_analysis`, 1 in `state`, 1 in `engine_session`, 1 full headless Slint UI test in `main.rs`).

## Next
- Start **M7.4** (final task of M7; stop at M7 gate after): add a simple clickable move-number vs evaluation graph under the move list showing `E` across the main line.

## Open issues and gotchas
- Panel stats rows elide on narrow panels; revisit if needed.
- Visual check requested from user for the M7.3 Whole-Game Analysis dialog and live progress/cancel bar.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft` with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>`
