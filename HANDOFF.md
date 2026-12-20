# Handoff: 2026-12-20, after M15.3

## State
- Milestone: **M15: Interactive Search Controls (`searchmoves` Focus/Exclude & Show Threat)**. **`M15.1`–`M15.3` complete**; the next task is **`M15.4`** (the final M15 task, so the milestone gate follows it).
- Release baseline: **v0.1.8**.
- Build and tests: green (`./scripts/check.sh`). **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`, which fails `bundled_app_icon_assets_and_desktop_targets_are_valid`. Run `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`, or ask the user to refresh or remove that install. It is not a code bug.
- M15.3 visual check: **pending with the user** (see below).

## What landed in M15.3
- **State/actions:** `Action::{ToggleThreat, ClearThreat}`, `Effect::SyncThreat`, and `AppState::show_threat()` in `crates/app/src/state.rs`/`action.rs`. All 11 former `search_focus.clear()` auto-reset sites now call `reset_transient_search()`, which clears the filter and the threat. `Esc` clears the selection first, then the threat, then the filter. `SetAnalysis` (`Space`) always ends the threat. Refused toggles emit `ShowStatus` notes (in check, game over, opponent has no legal moves).
- **Pure helpers** (`analysis.rs`): `threat_position`, `threat_unavailable_reason`, `threat_banner_label` (`Threat: 4. Qxf7# · #1 · depth 12/4`, capped at `THREAT_PV_PLIES = 3`, formatted from the display POV).
- **Arrow** (`arrows.rs`): `ArrowClass::Threat`, `THREAT_RGB = 0xDC143C`, and `threat_arrow_path`: best-arrow width, nearly opaque, no label or click target, legal top line only.
- **Controller** (`main.rs`): `search_request()` uses `SearchRequest::for_threat` while the threat is on. `sync_engine` starts the engine for the threat even with analysis off. The threat slot is cleared on `PositionChanged`/`SyncThreat`. The threat arrow is drawn on top, even when engine arrows are hidden (not during a line preview). The header shows `threat search` and a crimson pill with **Hide**. Whole-game analysis clears or refuses the threat. The menu re-syncs after a refused toggle.
- **UI** (`main.slint`): checkable `Engine → Show Threat` item, `threat-active`/`threat-label` properties, `threat-clear-clicked` callback, pill row below the filter pill.
- **Tests:** unit tests in `analysis.rs`, `arrows.rs`, `state.rs`, and a headless engine-backed `MainWindow` test in `main.rs`.

## Pending visual check (ask the user)
`cargo run --release`, load `r1bqkbnr/pppp1ppp/2n5/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR b KQkq - 3 3`, then `Engine → Show Threat`. Expect a crimson h5→f7 arrow, the pill `Threat: 4. Qxf7# …`, and **Hide** removes both. Check all 3 arrow styles and the flipped board. Navigating, `Esc`, or `Space` clears the threat. An in-check position shows the status note. Confirm the crimson shade with the user.

## Next
- **`M15.4`:** confirm the shortcut defaults with the user (`T` for `ToggleThreat`, plus quick exclude/clear), register them in `Keymap` (they are currently menu-only and listed in the menu-only branch of `menu_command_ids_round_trip_and_match_keymap_actions`), Preferences → Shortcuts, and the `?` cheat sheet. Document both features in `README.md`. Verify with Stockfish and Lc0 (see memory `local-engines`). Then run the milestone gate.

## Open issues and gotchas
- AGENTS.md is at ~1,230 words, slightly over the ~1,200 target; compact the Decisions log when convenient.
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR, CLI file arg, unsaved-changes close guard, undo/redo.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo run --release`
