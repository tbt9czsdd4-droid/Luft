# Handoff: 2026-12-20, after M15.4 (M15 complete, v0.1.9)

## State
- Milestone: **M15: Interactive Search Controls (`searchmoves` Focus/Exclude & Show Threat)**: **complete** (`M15.1`–`M15.4`). The user passed every visual check and the milestone gate review.
- Release baseline: **v0.1.9** (tagged and pushed; installed locally with `scripts/install-linux.sh` to `~/.local`).
- Build and tests: green (`./scripts/check.sh`). **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`, which fails `bundled_app_icon_assets_and_desktop_targets_are_valid`. Run `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`, or ask the user to refresh or remove that install. It is not a code bug.

## What landed in M15.4
- **Shortcuts:** `T` → `ToggleThreat`, `X` → `ExcludeTopSearchMove`, `Shift+X` → `ClearSearchFocus` in `shortcut_catalog()` (`crates/app/src/keymap.rs`), wired to `MenuShortcuts`, Preferences → Shortcuts, and `?` cheat sheet.
- **Tests:** keymap & headless tests drive `X`, `Shift+X`, and `T`; `headless_recorded_stockfish_and_lc0_searchmoves_and_threat_transcripts` replays real Stockfish 19 and Lc0 v0.33 recordings (`tests/fixtures/uci/*_searchmoves_threat.txt`) verifying `searchmoves` focus filtering and `T` null-move crimson threat arrow without touching tree or cache.
- **Docs & visual check:** README, ROADMAP, and AGENTS updated; user passed all M15.4 visual checks.

## Next
- Start **M16.1** (Offline ECO Opening Classification: core `OpeningIndex` + bundled CC0 Lichess `chess-openings` dataset in `crates/core` and `assets/openings/`).
- No open user blockers for `M16.1`. Note: online opening explorers are permanently excluded per project philosophy; local Polyglot `.bin` book browsing (Layer 2) is deferred.
- Before/during `M16.2`, confirm the exact UI placement of the passive `ECO · Opening Name` strip and config section name with the user if anything is ambiguous.

## Open issues and gotchas
- AGENTS.md is ~1,230 words, slightly over the ~1,200 target.
- Deferred post-v1 ideas: local Polyglot `.bin` opening book explorer (Layer 2), M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR, CLI file arg, unsaved-changes close guard, undo/redo.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo run --release`
