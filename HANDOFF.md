# Handoff: 2026-12-17, after M5.5 (M5 Milestone Gate)

## State
- Milestone: **M5 Preferences, engine settings, themes**: **complete (5/5)**. **Paused at M5 Milestone Gate** for user review before starting **M6.1** (user board drawings).
- Last commit: `M5.5: Render dynamic UCI option widgets and editable steppers in Preferences`.
- Build and tests: green (`./scripts/check.sh`, 192 offline tests, 3 `#[ignore]` live tests).

## Done in M5.5
- `crates/engine/src/process.rs`, `search.rs`, `lib.rs`: added `probe_engine` (fast `uci` -> `uciok` -> `quit` handshake without `isready`, auto-relaunching Lc0 with `--show-hidden`), `EngineError::ExitedBeforeUciOk`, `SearchMachine::identity`, and non-replaying `UciOptionKind::Button` handling in `SearchMachine::flush_and_start`.
- `crates/app/src/engine_session.rs`, `action.rs`, `state.rs`: exposed `EngineSession::identity`, added background `EngineProbeWorker` (`EngineProbeKey`, `EngineProbeEvent`), `Action::PressEngineButton` / `Effect::PressEngineButton`, and `PreferenceUpdate::ResetEngineUciOptions`.
- `crates/app/src/preferences.rs`, `lib.rs`: added `is_hidden_uci_option` (`UCI_*`), `project_uci_option_rows` (`UciOptionWidgetKind`, `UciOptionRowView`, `UciOptionsProjection`), `normalize_uci_option_override`, `nibbler_default_for_option`, `effective_identity_for_profile`, `step_hash_mb_bounded`, and keyboard input parsers (`parse_spin_input`, `parse_loss_input`, `parse_visit_share_percent_input`).
- `crates/app/ui/preferences.slint`, `crates/app/src/main.rs`:
  - Upgraded `StepperRow` (`Threads`, `Hash (MB)`, `MultiPV`, and all 4 Analysis arrow thresholds) and dynamic UCI `spin` controls to support both `−`/`+` steppers and direct keyboard value entry (committing on Enter/blur with clamping and invalid snap-back).
  - Added dark-themed `PrefDropdown` (`PopupWindow`) and `UciOptionRowItem` rendering `check`, `spin`, `combo`, `string`, and `button` options under a new `All UCI options` card with live search filter, `All` / `Modified` filter chips, per-option `Reset`, `Reset all`, and `Re-query`.
  - Synced `Common UCI options` visibility, defaults, and bounds to discovered engine options; cached probes per `(path, args)` and reused live `EngineSession` identity.
- Verified via headless Slint MCP screenshots (Stockfish 19 + Lc0 v0.33 mock UCI scripts, combo popup, Analysis steppers) and a fresh-install M5 Milestone Gate run (configuring piece set, board theme, Stockfish, and Lc0 purely through Preferences with no hand-edited config).

## Manual check for the user (M5 Milestone Gate)
Run `cargo run -p luft`, open `Preferences` (`Ctrl+,`), and verify:
- **Board & Pieces:** switch piece sets, board themes, coordinates, and highlights live.
- **Engines:** add/configure Stockfish and Lc0 via `Browse...`, check that `All UCI options` discovers options (with `UCI_*` hidden), test `check`/`spin`/`combo`/`string` edits, filter search, `Modified` view, `Reset`/`Reset all`, and `Trigger` on `Clear Hash` / `ClearTree` while running.
- **Direct keyboard entry:** click into `Threads`, `Hash (MB)` (e.g. `512 MB`), `MultiPV`, dynamic `spin` boxes, and `Analysis` arrow thresholds, type values, and press Enter/Tab to confirm clamping and live updates.

## Next
Wait for user review of M5, then start **M6.1** (user board drawings: right-drag arrows, right-click circles, lichess modifier colours, clear via `C`/left-click).

## Open issues and gotchas
- Keep `--spike-draw`/`--spike-engine` until M6.
- Panel stats rows elide on narrow panels; revisit if needed.
- Slint 1.19 uses `ScrollView.content-y` (not deprecated `viewport-y`).

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft` with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>`
