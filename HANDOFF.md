# Handoff: 2026-12-17, after M8.3 (M8 complete — awaiting milestone review)

## State
- Milestone: **M8 Link import** (3/3 complete: **M8.1**, **M8.2**, **M8.3** all done).
- **Milestone gate:** Stop and wait for the user's M8 review & manual/visual check before starting **M9.1**.
- Build and tests: green (`./scripts/check.sh`, 247 offline tests passing, 4 `#[ignore]` live tests; `dev-mcp` feature also compiles cleanly).

## User Blockers
- None (pending M8 milestone gate review before M9.1).

## Done in M8.3
- **Smart Paste (`Ctrl+V`):** Updated `crates/app/src/paste.rs` to parse detected URLs through `parse_chess_url` into `ParsedPaste::Link(ChessLink)` (replacing the M2.5 `PasteUrlKind` stub) and return `PasteError::InvalidLink` suggesting PGN paste for unsupported hosts or non-game URLs.
- **Action bus & `AppState`:** Added `OpenLinkImport`, `CloseLinkImport`, `ImportLink`, `CancelLinkImport`, `LinkImported`, and `LinkImportFailed` in `crates/app/src/action.rs` and `crates/app/src/state.rs`, plus `MenuCommand::ImportLink` (`File -> Import from Link...`) in `crates/app/src/menu.rs`.
  - Single-game imports load directly; multi-chapter Lichess studies without a chapter ID open the game picker; linked Lichess study chapters select `initial_game_index` directly while keeping all chapters loaded in `PgnStore`.
- **UI & worker integration:** Added the `Import from Link...` modal dialog (auto-focused URL field, Paste button, live target hint, inline error banner, `Enter` submit / `Esc` close, modal-safe `Ctrl+C`/`Ctrl+V` shortcuts) and non-blocking side-panel progress/cancel bar in `crates/app/ui/main.slint`.
  - Wired `LinkImportSink` / `LinkImportWorker` into `UiController` in `crates/app/src/main.rs`, polling `poll_link_import` on the 60 ms timer, ignoring stale/cancelled request IDs, and cancelling in-flight imports on `Cancel` or game replacement.
- **Tests:** Updated unit tests in `paste.rs`, `menu.rs`, `state.rs`, and added `headless_link_import_via_smart_paste_and_file_menu_dialog` in `main.rs`.

## Next
- After user approves the **M8** milestone gate, start **M9.1** in `ROADMAP.md` (review default keyboard shortcuts with the user first, then implement remappable keymap persistence, Preferences -> Shortcuts key editing, and `?` cheat-sheet overlay).

## Open issues and gotchas
- Panel stats rows elide on narrow panels; revisit if needed.

## How to run
- `./scripts/check.sh`
- `cargo test -p luft --lib link_fetch::tests::live_smoke -- --ignored`
- `cargo run -p luft`
