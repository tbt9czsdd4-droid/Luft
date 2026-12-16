# Handoff: 2026-12-17, after M5.2

## State
- Milestone: **M5 Preferences, engine settings, themes**: M5.1–M5.2 done (2/5). Next: **M5.3**.
- Last commit: `M5.2: Add Preferences window with General, Analysis, and Shortcuts tabs`.
- Build and tests: green (`./scripts/check.sh`, 179 offline tests, 3 `#[ignore]` live tests).

## Done in M5.2
- User decisions: separate `PreferencesWindow` (so board/panel stay visible for live changes); flat `[general]` and `[analysis]` TOML sections (`version = 1`); Preferences writes `config.toml` while View menu and `A`/`B` remain session-only; `side_to_move` score POV flips analysis panel scores, Lc0 `Q`/`V`, and arrow labels while eval bar text stays White-POV.
- `crates/app/src/config.rs`: `ScorePov`, `EvalBarPlacement`, `GeneralConfig` (`score_pov`, `eval_bar`), `AnalysisConfig` (`show_arrows`, `arrow_label`, `show_next_move_arrow`, `show_lc0_stats`, `arrow_good_loss`, `arrow_bad_loss`, `arrow_max_loss`, `arrow_min_visit_share`, `default_node_limit`), `AppConfig::effective_node_limit_for` (`Some(0)` = explicit unlimited; `None` inherits default), float normalization, and table-preserving `ConfigStore` patchers (`set_score_pov`, `set_eval_bar`, `set_show_arrows`, `set_arrow_label`, `set_show_next_move_arrow`, `set_show_lc0_stats`, `set_arrow_*`, `reset_arrow_thresholds`, `set_default_node_limit`).
- `crates/app/src/preferences.rs`: `PreferenceUpdate`, `project_shortcuts_overview`, node-limit parser/formatter (`k`/`M`/`G`), threshold formatters.
- `action.rs`, `keymap.rs`, `menu.rs`, `state.rs`: `Action::OpenPreferences` (`Ctrl+,`, `Edit -> Preferences...`), `Action::UpdatePreference` -> `Effect::PersistPreference`, `AppState::apply_config_defaults` on startup.
- `analysis.rs`, `arrows.rs`: POV-aware `format_score_for`, `format_lc0_stats`, `project_analysis_rows`, `arrow_layer`, `compact_score_for`, `winrate_for`.
- `ui/preferences.slint`, `ui/main.slint`, `main.rs`: 5-tab `PreferencesWindow` (`General`, `Board & Pieces` placeholder, `Engines` placeholder, `Analysis`, read-only `Shortcuts`), wired to `UiController`; closing `MainWindow` hides `PreferencesWindow`.
- Verified via headless Slint MCP screenshots of all tabs and live TOML patching on click.

## Manual check for the user (M5.2)
Run `cargo run -p luft`, press `Ctrl+,` (or `Edit -> Preferences...`), place Preferences beside the board, start analysis (`Space`) on a Black-to-move position (`1. e4`), and verify:
- General: switching `White POV` / `Side to move` flips panel scores and arrow labels while eval bar text stays White-POV; `Left`/`Right`/`Hidden` moves/hides the eval bar live.
- Analysis: toggling arrows/played-move/Lc0 stats, changing arrowhead label, stepping arrow thresholds + `Reset defaults`, and setting a default node limit (`500k`, `10M`, `Unlimited`) update live and patch `~/.config/luft/config.toml` preserving comments.
- Shortcuts: read-only grouped list displays all bindings; `Esc` and `Close` dismiss the window.

## Next: M5.3
Implement the `Board & Pieces` tab in `ui/preferences.slint` with live preview of piece sets, board themes, coordinates, and highlight settings; persist `[board]` changes via `patch_config_file` and apply live (`UiController.pieces` swap + board re-sync). Ask the user about new `[board]` config keys (e.g., coordinates, highlights) before writing them, and revisit `FEATURED_BOARD_THEMES` visually.

## Open issues and gotchas
- Keep `--spike-draw`/`--spike-engine` until M6.
- Panel stats rows elide on narrow panels; revisit with M5 layout if needed.
- Slint 1.19 uses `ScrollView.content-y` (not deprecated `viewport-y`).

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft` with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>`
