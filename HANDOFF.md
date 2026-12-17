# Handoff: 2026-12-17, after M8 sign-off (ready for M9.1)

## State
- Milestone: **M8 Link import** (3/3 complete and signed off by user).
- Next milestone: **M9 Polish and release**, starting at **M9.1**.
- Build and tests: green (`./scripts/check.sh`, 247 offline tests passing, 4 `#[ignore]` live tests; `dev-mcp` feature also compiles cleanly).

## User Blockers
Before writing code for **M9.1**, confirm these shortcut & persistence choices with the user:
1. **Default shortcuts review (`crates/app/src/keymap.rs`):** Confirm or refine `Home`/`End` (first/last move), `Up`/`Down` (prev/next variation), `Backspace` (variation branch point), `Ctrl+R` (return to main line), and whether `Import from Link...` or other actions (e.g. Clear NAG / `Alt+0`, focus comment editor, remove auto-annotations) should have default bindings.
2. **TOML `[shortcuts]` persistence format:** Proposed `[shortcuts]` table in `config.toml` storing only overrides from defaults, keyed by stable `snake_case` action names (e.g. `first_move = "Home"`, `copy_pgn = "Primary+Shift+C"`, `""` = explicitly unbound; accepting `Primary`/`Ctrl`/`Cmd` on parse and writing `Primary`).
3. **Conflict handling in Preferences -> Shortcuts:** Reassign and clear the conflicting action with an inline notice vs block until unbound.

## Done in M8 (signed off)
- **M8.1** (`crates/app/src/link_import.rs`): Lichess game/study/chapter and Chess.com live/daily/analysis URL parser and classifier.
- **M8.2** (`crates/app/src/link_fetch.rs`): Blocking `ureq` (`rustls` + `gzip`) HTTP worker with custom `User-Agent`, Lichess PGN export, and Chess.com callback -> PubAPI monthly archive matching.
- **M8.3** (`paste.rs`, `state.rs`, `menu.rs`, `main.rs`, `main.slint`): Smart Paste (`Ctrl+V`) and `File -> Import from Link...` dialog with non-blocking side-panel progress/cancel bar, direct linked-chapter selection, and clear failure hints.

## Next
- Confirm the **M9.1** shortcut/TOML decisions above with the user, then implement **M9.1** in `ROADMAP.md` (refined defaults, remappable keymap persistence in TOML, interactive key editing in Preferences -> Shortcuts, and `?` shortcut cheat-sheet overlay).

## Open issues and gotchas
- Panel stats rows elide on narrow panels; revisit if needed.

## How to run
- `./scripts/check.sh`
- `cargo test -p luft --lib link_fetch::tests::live_smoke -- --ignored`
- `cargo run -p luft`
