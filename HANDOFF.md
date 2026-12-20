# Handoff: 2026-12-20, after M15.4

## State
- Milestone: **M15: Interactive Search Controls (`searchmoves` Focus/Exclude & Show Threat)**. **All tasks `M15.1`–`M15.4` are ticked.** The **milestone gate** is now open: the user must visually verify M15.4 and review M15 before M16 (or any next milestone) starts.
- Release baseline: **v0.1.8**.
- Build and tests: green (`./scripts/check.sh`). **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`, which fails `bundled_app_icon_assets_and_desktop_targets_are_valid`. Run `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`, or ask the user to refresh or remove that install. It is not a code bug.

## What landed in M15.4
- **Shortcuts (user-confirmed):** `T` → `ToggleThreat`, `X` → `ExcludeTopSearchMove`, `Shift+X` → `ClearSearchFocus`. Ids `toggle_threat`, `exclude_top_search_move` and `clear_search_focus` are in `shortcut_catalog()` (`crates/app/src/keymap.rs`, Engine & Analysis section). That one catalog drives the `Keymap`, Preferences → Shortcuts (remappable, persisted under `[shortcuts]`) and the `?` cheat sheet.
- **Menu hints:** `MenuShortcuts` gained `exclude-top-search-move`, `clear-search-focus` and `show-threat` (`ui/main.slint` + `sync_menu_shortcuts` in `main.rs`). The three commands left the menu-only list in `menu_command_ids_round_trip_and_match_keymap_actions`.
- **Tests:** keymap test covers the new chords (Shift+uppercase `X`, text-focus suppression). The existing headless tests now drive `X`, `Shift+X` and `T` through the real key handler. The new `headless_recorded_stockfish_and_lc0_searchmoves_and_threat_transcripts` replays real recordings (`tests/fixtures/uci/*_searchmoves_threat.txt`, documented in the fixture README) through the UI: Focus g6/Qe7/Nh6 sends `go infinite searchmoves d8e7 g7g6 g8h6`, and rows and arrows stay within the focus (Lc0's `N: 0` verbose rows for other moves do not leak). Then `T` sends the null-move FEN and shows the crimson top arrow and `Threat: 4. Qxf7# · #1`. Neither step changes the tree or the normal cache.
- **Live engines:** both recordings were made against `/usr/bin/stockfish` (SF 19) and the local Lc0 v0.33 + BT4 net. Both honour `searchmoves` and find `h5f7` mate 1 in the threat position.
- **Docs:** README feature bullet + shortcut rows; ROADMAP shortcut table; AGENTS Decisions log (M15 entry), with the M12 entry trimmed.

## Pending visual check (M15.4)
`cargo run --release`, then: play `1.e4 e5 2.Qh5 Nc6 3.Bc4` and press `Space`. Press `X` twice: the pill reads `Exclude: …` with two moves and the arrows skip them. Press `Shift+X` to clear the pill. Press `T`: a crimson Qxf7 arrow and a `Threat: 4. Qxf7# · #1` pill appear. Press `T` again to hide them. The Engine menu shows `X` / `Shift+X` / `T` hints, and `?` and Preferences → Shortcuts list all three. Repeat with Lc0.

## Next
- Visual check above, then the **M15 milestone gate review** with the user. After approval, pick the next milestone in `ROADMAP.md` (none is defined after M15 yet, so ask the user).

## Open issues and gotchas
- AGENTS.md is ~1,230 words, slightly over the ~1,200 target.
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR, CLI file arg, unsaved-changes close guard, undo/redo.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo run --release`
