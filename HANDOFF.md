# Handoff: 2026-12-17, after M5.3

## State
- Milestone: **M5 Preferences, engine settings, themes**: M5.1–M5.3 done (3/5). Next: **M5.4**.
- Last commit: `M5.3: Implement Board & Pieces preferences tab with live preview`.
- Build and tests: green (`./scripts/check.sh`, 183 offline tests, 3 `#[ignore]` live tests).

## Done in M5.3
- User decisions: `[board]` persists `coordinates = "inside" | "outside" | "none"` (default `"inside"`) and three highlight booleans (`highlight_last_move`, `highlight_check`, `show_legal_moves`, all default `true`); Board & Pieces tab uses visual swatch grids (Featured themes first) plus an embedded live 4×4 mini-board preview alongside live main-board updates.
- `crates/app/src/config.rs`: added `BoardCoordinates`, extended `BoardConfig`, and added in-place `ConfigStore` patchers (`set_board_pieces`, `set_board_theme`, `set_board_coordinates`, `set_highlight_last_move`, `set_highlight_check`, `set_show_legal_moves`).
- `crates/app/src/preferences.rs`, `state.rs`, `board.rs`: added `PreferenceUpdate` board variants, `piece_set_display_name`, `AppState` board display fields (initialized via `apply_config_defaults`), `outside_coordinate_labels`, and gated `project_squares` labels/highlights.
- `crates/app/ui/main.slint`: added outside coordinate rim (`show-outside-coords`, `outside-rank-labels`, `outside-file-labels`) with eval-bar-aware centering.
- `crates/app/ui/preferences.slint`, `crates/app/src/main.rs`: implemented `Board & Pieces` tab with embedded 4×4 live mini-board preview (`e4..h1`, texture-aligned), coordinate selector, highlight toggles, 4-column piece-set swatch grid, and Featured (5-col) + More Themes (4-col) board swatch grids; lazy `AssetCatalog` discovery on first Preferences open keeps startup fast; live piece-set/theme swaps update both preview and `MainWindow` and patch `config.toml` in place.
- Verified via headless Slint MCP screenshots (top/mid/bottom of Board & Pieces tab, live `Wood 4` + `Merida` + `Outside` coordinates on both Preferences preview and `MainWindow`, plus on-disk TOML comment preservation).

## Manual check for the user (M5.3)
Run `cargo run -p luft`, open `Preferences` (`Ctrl+,` -> `Board & Pieces`) beside the board, and verify:
- Switching `Coordinates` (`Inside` / `Outside` / `Hidden`) and flipping (`F`) updates both the embedded mini-board preview and main board cleanly beside the eval bar.
- Toggling `Last move`, `King in check`, and `Legal move dots` updates both preview and main board live.
- Clicking piece sets and solid/textured board themes swaps live and patches `[board]` in `~/.config/luft/config.toml` preserving comments.
- Visual review: confirm whether the current 5 `FEATURED_BOARD_THEMES` (`Brown`, `Blue`, `Green`, `Wood 4`, `Maple`) feel right or if any should be swapped.

## Next: M5.4
Implement the `Engines` preferences tab: add/remove profiles, binary path picker (`rfd` off UI thread), args, kind override (`Auto`/`AlphaBeta`/`Mcts`), node limit, Nibbler defaults toggle, common option shortcuts (`Threads`, `Hash`, `MultiPV`, `SyzygyPath`, Lc0 `WeightsFile`/`Backend`), and analysis cache invalidation when eval-affecting options change. Ask the user before adding/changing any persisted `[[engines]]` TOML schema conventions if needed.

## Open issues and gotchas
- Keep `--spike-draw`/`--spike-engine` until M6.
- Panel stats rows elide on narrow panels; revisit with M5 layout if needed.
- Slint 1.19 uses `ScrollView.content-y` (not deprecated `viewport-y`).

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft` with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>`
