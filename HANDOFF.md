# Handoff: 2026-12-17, after M5.4

## State
- Milestone: **M5 Preferences, engine settings, themes**: M5.1–M5.4 done (4/5). Next: **M5.5** (final task of M5 — remember the Milestone Gate after M5.5!).
- Last commit: `M5.4: Implement Engines preferences tab with profile management and live UCI shortcuts`.
- Build and tests: green (`./scripts/check.sh`, 187 offline tests, 3 `#[ignore]` live tests).

## Done in M5.4
- `crates/app/src/config.rs`: added `EngineKindOverride::ALL`/`title`/`as_toml_str`, `AppConfig::next_engine_id`, and comment-preserving `ConfigStore::upsert_engine_profile` / `remove_engine_profile` patching `[[engines]]` and `active_engine` via `toml_edit`.
- `crates/app/src/file_io.rs`: added `PathPickTarget` (`EngineBinary`, `EngineWeightsFile`, `EngineSyzygyPath`), `FileIoRequest::PickPath`, and `FileIoEvent::PathPicked` so all native file/folder pickers run off the UI thread.
- `crates/app/src/preferences.rs`, `action.rs`, `state.rs`: added `PreferenceUpdate` engine variants (`AddEngineProfile`, `RemoveEngineProfile`, `UpdateEngineProfile`, `SetEngineUciOption`), `Action::PickEnginePath`, shell-like `parse_cli_args`/`format_cli_args`, `parse_engine_node_limit`/`format_engine_node_limit` (`None` = inherit default, `Some(0)` = explicit unlimited), `step_hash_mb`, `infer_engine_name_from_path`, and `option_invalidates_analysis_cache`.
- `crates/app/src/engine_session.rs`: added `EngineSession::set_option` (forwarding to `SearchMachine::set_option`) and `set_profile_name`.
- `crates/app/ui/preferences.slint`, `ui/main.slint`, `crates/app/src/main.rs`: implemented Tab 2 (`Engines`) with profile list (`+ Add Engine`, `Use`, `Remove`, kind + `Active` badges), `Profile & Binary` card (name, executable + `Browse...`, args, kind override, Nibbler defaults toggle, per-engine node limit + presets), and `Common UCI options` card (`Threads`, `Hash`/`MultiPV` for Auto/Alpha-Beta, `SyzygyPath` + folder picker, Lc0 `WeightsFile` + file picker & `Backend` + presets for Auto/MCTS). Live edits send deferred `setoption`, clear `AnalysisCache` on eval-affecting options (preserving cache for `Threads`/`Hash`/`Backend`), and restart active engines cleanly when process-level settings or cleared overrides change.
- Verified via headless Slint MCP screenshots of the `Engines` tab (Stockfish + Lc0 profiles, scrolled middle/bottom sections, `+ Add Engine`) and on-disk TOML comment preservation.

## Manual check for the user (M5.4)
Run `cargo run -p luft`, open `Preferences` (`Ctrl+,` -> `Engines`), and verify:
- Click `+ Add Engine`, use `Browse...` to pick Stockfish and/or Lc0 binaries (name auto-fills), switch active engine with `Use`, and verify the `Engine` menu updates immediately.
- Edit `Kind`, `Nibbler analysis defaults`, `Per-engine node limit` (`Default` / `Unlimited` / `10M`), `Threads`, `Hash`, `MultiPV`, `SyzygyPath`, and Lc0 `WeightsFile`/`Backend`; confirm live analysis updates and `~/.config/luft/config.toml` preserves comments.

## Next: M5.5
Discover UCI `option`s from the selected engine off the UI thread (reusing live `EngineSession` identity when running, else a quick background `uci` handshake probe with `--show-hidden` for Lc0) and render typed widgets (`check`, `spin`, `combo`, `string`, `button`) while hiding GUI-managed `UCI_*` options, plus filter/search and reset-to-default; sync pinned common shortcuts to the engine's advertised options/bounds. Also (user feedback after M5.4): upgrade `StepperRow` and UCI `spin` controls to support **both** `−`/`+` increments **and** direct keyboard value entry (committing on Enter/blur with bounds clamping) across `Threads`, `Hash`, `MultiPV`, `spin` options, and Analysis thresholds. Since M5.5 finishes M5, run the full M5 Milestone Gate (`Done when:`) and wait for user review before M6.

## Open issues and gotchas
- Keep `--spike-draw`/`--spike-engine` until M6.
- Panel stats rows elide on narrow panels; revisit with M5 layout if needed.
- Slint 1.19 uses `ScrollView.content-y` (not deprecated `viewport-y`).

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft` with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>`
