# Handoff: 2026-12-17, after M9.1

## State
- Milestone: **M9 Polish and release** (1/4 complete: **M9.1** done; next: **M9.2**).
- Build and tests: green (`./scripts/check.sh`, 253 offline tests passing, 4 `#[ignore]` live tests; `dev-mcp` feature compiles cleanly).

## User Blockers
- None (user should visually verify the M9.1 Preferences → Shortcuts editor and `?` cheat-sheet overlay; no blocking decisions before M9.2).

## Done in M9.1
- **Default shortcuts & catalog (`crates/app/src/keymap.rs`):** Replaced `Home`/`End` with `Shift+Left`/`Shift+Right` for first/last move, added `?` (`ToggleShortcutHelp`) and `Alt+0` (`SetMoveNag(None)`), kept `Esc` fixed, extended `Key` with `PageUp`/`PageDown`/`Delete`/`Tab`, and normalized `Shift` off non-alphabetic chars so `?` works across keyboard layouts.
  - Added canonical `shortcut_catalog()` (including bindable-by-choice `import_link`, `save_pgn_as`, `remove_auto_annotations`), config chord parse/serialize (`Primary` + `Ctrl`/`Cmd` aliases), `Keymap::from_overrides` / `to_overrides`, conflict-clearing `set_action_chord`, `reset_action`, and `reset_all`.
- **TOML persistence (`crates/app/src/config.rs`):** Added `[shortcuts]` (`BTreeMap<String, String>`) to `AppConfig`, non-fatal validation in `normalize()`, and in-place `toml_edit` patching via `ConfigStore::set_shortcut_overrides` (removes `[shortcuts]` cleanly when empty).
- **Dynamic MenuBar & `?` cheat sheet (`crates/app/ui/main.slint`, `crates/app/src/menu.rs`, `crates/app/src/state.rs`, `crates/app/src/main.rs`):** Replaced hardcoded `@keys(...)` on `MenuBar` items with dynamic `MenuShortcuts` built via `slint::Keys::from_parts`, added `Help -> Keyboard Shortcuts`, and built the two-column `?` shortcut cheat-sheet overlay (`?` or `Esc` closes; `Customize…` jumps straight to Preferences → Shortcuts).
- **Interactive Preferences → Shortcuts (`crates/app/ui/preferences.slint`, `crates/app/src/preferences.rs`, `crates/app/src/main.rs`):** Click any editable shortcut pill to record a new chord (`capture-key-pressed`, `Esc` cancels recording without closing Preferences), with conflict displacement + inline notice, per-action `Clear`/`Reset`, and `Reset All Defaults`.
- **Tests:** Added unit tests in `keymap.rs`, `config.rs`, `preferences.rs`, and `main.rs` (`slint_keys_conversion_covers_every_default_binding_and_special_key` and `headless_shortcuts_remapping_persistence_and_cheat_sheet_overlay`).

## Next
- Start **M9.2** in `ROADMAP.md`: add engine I/O debug log toggle/viewer, polish user-facing error handling across file/engine/network paths, and add About dialog.

## Open issues and gotchas
- Panel stats rows elide on narrow panels; revisit if needed.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
