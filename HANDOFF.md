# Handoff: 2026-12-16, after M2.1

## State
- Milestone: **M2 Import and export (1/5 tasks done)**
- Last task commit: `M2.1` Structured FEN parsing/serialization with specific diagnostics and `CopyFen` (`Ctrl+C` / `Edit -> Copy FEN`) via `arboard`
- Build and tests: green (`./scripts/check.sh` and `cargo check --features dev-mcp -p luft` pass with zero warnings; 53/53 offline tests green, 1 `#[ignore]` live engine test)

## Done in M2.1
- Added `crates/core/src/fen.rs` (`FenError`, `parse_fen`, `serialize_fen`, `serialize_fen_with_ep_mode`) and wrapped `FenError` in `CoreError::InvalidFen`. Supports 6-field and 4-field FENs, Chess960 X-FEN/Shredder-FEN, and pinpointed syntax/legality error messages (field count, rank count/width/piece chars, turn, castling syntax/duplicates, EP syntax/rank, move clocks, missing/extra kings, back-rank pawn squares, opposite/impossible check, castling rights mismatch, EP mismatch, too much material).
- Added `Action::CopyFen`, `Effect::CopyToClipboard(String)`, `Keymap` binding (`Ctrl+C` with `ShortcutScope::NoTextInput`), and `MenuCommand::CopyFen` (`Edit -> Copy FEN`) in `crates/app`.
- Added `arboard = { version = "3", default-features = false }` to `crates/app/Cargo.toml` behind a `ClipboardSink` trait (`SystemClipboard` lazily initialized and held inside `UiController` so Linux X11/Wayland clipboard selection persists while running; `RecordingClipboard` in headless Slint tests).

## Next
- Task: **M2.2** Implement PGN parsing into the game tree preserving headers, nested variations, comments, NAGs, and `[%...]` commands (`[%clk]`, `[%eval]`, `[%cal]`, `[%csl]`), with fixture tests from real lichess and chess.com exports.
- First step: Add `pgn-reader` (0.29.x, already confirmed in `ROADMAP.md`; log in `AGENTS.md` decisions log when added) to `crates/core/Cargo.toml`, inspect `crates/core/src/annotations.rs` and `crates/core/src/tree.rs` to represent preserved `[%...]` command tags (clock, eval, drawings, plus unknown tags cleanly), and add real lichess and chess.com PGN fixtures under `tests/fixtures/`.

## Open issues and gotchas
- Keep `--spike-draw` and `--spike-engine` compiling/working until superseded in M3/M4/M6.
- Provisional shortcuts (`Home`, `End`, `Backspace`, etc.) will be reviewed/refined with the user in `M9.1`; also re-verify Slint `MenuItem.shortcut` interaction with `TextInput` focus when text inputs land in M5/M6.

## Waiting on the user
- Optional quick manual check of `Ctrl+C` and `Edit -> Copy FEN` in `cargo run -p luft` (paste into another app/terminal to confirm clipboard text matches current board position). No blockers for **M2.2**.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft`
