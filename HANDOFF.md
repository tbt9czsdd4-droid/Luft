# Handoff: 2026-12-20, after M15.2

## State
- Milestone: **M15: Interactive Search Controls (`searchmoves` Focus/Exclude & Show Threat)** — **`M15.1` and `M15.2` complete**, next task is **`M15.3`**.
- Release baseline: **v0.1.8** (`M14.1`, `M15.1`, and `M15.2` landed on top of v0.1.8).
- Build and tests: green (`./scripts/check.sh` passes across `luft`, `luft-core`, `luft-engine`, and `luft-vision`); M15.2 visual verification passed with the user.

## What landed in M15.2
- **Per-position `SearchFocus` state (`crates/app`):** Added `SearchFocus` (`All`, `Focus(Vec<String>)`, `Exclude(Vec<String>)`), `SearchFocusBannerKind`, `canonicalize_legal_uci`, and `format_uci_san` in [crates/app/src/analysis.rs](file:///home/patrick/projects/Luft/crates/app/src/analysis.rs) (re-exported in [crates/app/src/lib.rs](file:///home/patrick/projects/Luft/crates/app/src/lib.rs)). Handles Standard & Chess960 canonical UCI moves, SAN pill formatting (with `+N` overflow past 4 moves), and `all_legal_moves_excluded()` detection.
- **Unified actions, auto-reset & menu commands:** Added `FocusSearchMove`, `AddFocusSearchMove`, `ExcludeSearchMove`, `ExcludeTopSearchMove`, and `ClearSearchFocus` in [crates/app/src/action.rs](file:///home/patrick/projects/Luft/crates/app/src/action.rs); `Effect::SyncSearchFocus` / `Effect::ExcludeTopSearchMove` and automatic `search_focus.clear()` on navigation, move play, deletion, batch following, game replacement, and `Esc` (after modals/selection) in [crates/app/src/state.rs](file:///home/patrick/projects/Luft/crates/app/src/state.rs); `MenuCommand::{ExcludeTopSearchMove, ClearSearchFocus}` and `AnalysisContextCommand` in [crates/app/src/menu.rs](file:///home/patrick/projects/Luft/crates/app/src/menu.rs).
- **Analysis panel UI & controller wiring:** Updated [crates/app/ui/main.slint](file:///home/patrick/projects/Luft/crates/app/ui/main.slint) and [crates/app/src/main.rs](file:///home/patrick/projects/Luft/crates/app/src/main.rs) with a colour-coded active-filter pill banner + one-click **Clear**, inline per-row Focus (target ring, toggles off when already sole focus) and Exclude (`×`) buttons, right-click `ContextMenu` on analysis rows (`Focus only on <SAN>`, `Exclude <SAN>`, `Play <SAN>`, `Clear Move Filter`), and `Engine` menu items (`Exclude Top Move`, `Clear Move Filter`). `UiController::current_node_analysis()` isolates restricted analysis, arrows, eval bar, and `F1`–`F4` from the normal cache, and gracefully pauses the engine (`paused` status + hint) when all legal moves are excluded while resuming immediately on **Clear**.
- **Tests:** Added unit and headless Slint `MainWindow` tests in `crates/app/src/analysis.rs`, `state.rs`, `menu.rs`, and `main.rs`.

## Next
- Start **`M15.3`**: One-key "Show Threat" (`T`) null-move analysis (`crates/app`, `ui/main.slint`). Note: `SearchRequest::for_threat` / `PositionState::null_move` and `AnalysisCache::threat(node)` from M15.1 are ready to wire; default shortcut confirmation (`T`, quick exclude/clear) and `Keymap` registration happen in `M15.4` (or `T` menu/action wiring in `M15.3`, shortcut confirmation in `M15.4`).

## Open issues and gotchas
- `PositionState::null_move()` can succeed with a stalemate position if the opponent has zero legal moves after passing the turn; `SearchRequest::for_threat` returns `None` in that case (emit a clean non-fatal status note in M15.3).
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision, 3D physical-board homography, scoresheet text OCR, CLI file arg, unsaved-changes close guard, undo/redo.

## How to run
- `./scripts/check.sh`
- `cargo run --release`
