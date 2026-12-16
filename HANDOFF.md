# Handoff: 2026-12-16, after M2.4

## State
- Milestone: **M2 Import and export (4/5 tasks done)**
- Last task commit: `M2.4` File Open (`Ctrl+O`), Save (`Ctrl+S`), Save As, non-blocking `rfd` + disk I/O worker, in-memory multi-game `PgnStore`, and Slint game picker dialog
- Build and tests: green (`./scripts/check.sh` and `cargo check --features dev-mcp -p luft` pass with zero warnings; 68/68 offline tests green, 1 `#[ignore]` live engine test)

## Done in M2.4
- Added `rfd` (0.16.1, default `xdg-portal`) to `crates/app/Cargo.toml` and built `crates/app/src/file_io.rs` (`FileIoWorker`, `FileIoRequest`, `FileIoEvent`, `read_and_parse_pgn_file`, `write_pgn_file` with sibling temp-file atomic rename) running native dialogs and disk I/O on a lazily spawned worker thread drained via a 60 ms Slint `Timer` (deduplicating concurrent open/save dialogs).
- Built `crates/app/src/pgn_store.rs` (`PgnStore` + `GameSummary`) and embedded it into `AppState` with monotonic `edit_revision` dirty tracking, plus `Action::{OpenPgn, SavePgn, SavePgnAs, PgnFileLoaded, PgnFileSaved, FileIoFailed, OpenGamePicker, CloseGamePicker, SelectGame}`, `Ctrl+O`/`Ctrl+S` keymap bindings, and `File` menu commands (`Open PGN...`, `Save PGN`, `Save PGN As...`, `Choose Game...`).
- Added Slint UI in `crates/app/ui/main.slint` and `crates/app/src/main.rs`: dynamic window title with filename/game index/`*`, clickable multi-game badge (`Game 1/2`), dismissible status/error banner, and a modal `Choose Game` dialog (auto-opened on multi-game load; `Esc` closes it while `MenuBar` and board shortcuts stay gated).
- Verified with unit tests for `PgnStore`, `AppState`, temp-file disk round-trip + worker thread, and headless `MainWindow` tests covering `Ctrl+O`/`Ctrl+S` single-fire, multi-game study load, modal gating, switching games, editing, and saving all games back without loss.

## Next
- Task: **M2.5** Implement Smart Paste (`Ctrl+V`) via `arboard`: auto-detect FEN, PGN, or game URL (displaying a helpful "URL import arrives in M8" note for URLs for now). Note: M2.5 is the final task of M2—run the M2 `Done when:` milestone gate checks and stop for user review afterwards.
- First step: Add `get_text` to `ClipboardSink` / `SystemClipboard` in `crates/app/src/main.rs`, add a pure classifier/parser helper (e.g. `crates/app/src/paste.rs` or in `crates/core`) that inspects clipboard text for Lichess/Chess.com/HTTP URLs, FEN (4- or 6-field), or single-/multi-game PGN (with clear error feedback if unrecognized), and wire `Action::SmartPaste` on `Ctrl+V` (`NoTextInput`) and `Edit -> Paste`.

## Open issues and gotchas
- Keep `--spike-draw` and `--spike-engine` compiling/working until superseded in M3/M4/M6.
- Provisional shortcuts (`Home`, `End`, `Backspace`, etc.) will be reviewed with the user in `M9.1`; re-verify Slint `MenuItem.shortcut` interaction with `TextInput` focus when text inputs land in M5/M6.

## Waiting on the user
- Visual/manual check of M2.4 file dialogs & game picker (`cargo run -p luft`, open `tests/fixtures/lichess_study.pgn` with `Ctrl+O`, pick chapters, play a move, save a copy via `File -> Save PGN As...` or `Ctrl+S`). No blockers for **M2.5**.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft`
