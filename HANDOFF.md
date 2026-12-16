# Handoff: 2026-12-16, after M2.5 (M2 Complete — Gate Review)

## State
- Milestone: **M2 Import and export (5/5 tasks done — at Milestone Gate)**
- Last task commit: `M2.5` Smart Paste (`Ctrl+V` / `Edit -> Smart Paste`) via `arboard` auto-detecting FEN (Standard/Chess960), single-/multi-game PGN, or Lichess/Chess.com/generic URLs (displaying the M8 link-import notice)
- Build and tests: green (`./scripts/check.sh` and `cargo check --features dev-mcp -p luft` pass with zero warnings; 73/73 offline tests green, 1 `#[ignore]` live engine test)

## Done in M2.5
- Added `crates/app/src/paste.rs` (`parse_smart_paste`, `ParsedPaste`, `PasteUrlKind`, `PasteError`) auto-detecting `http(s)://` and scheme-less `lichess.org/...` / `chess.com/...` URLs (emitting helpful `"URL import arrives in M8"` info notes without disturbing the current game), 4-/6-field Standard & Chess960 FENs (returning specific `FenError`s on malformed FENs), and single-/multi-game PGNs (even when headers contain URLs).
- Extended `ClipboardSink` / `SystemClipboard` in `crates/app/src/main.rs` with `get_text` (mapping `arboard::Error::ContentNotAvailable` to an empty-clipboard notice) and enabled `arboard`'s `wayland-data-control` feature (`wl-clipboard-rs`) in `crates/app/Cargo.toml` so native Wayland clipboards (KDE/wlroots) work alongside X11 fallback; added `Action::{SmartPaste, ApplySmartPaste}`, `Effect::ReadClipboardForSmartPaste`, `Ctrl+V` (`ShortcutScope::NoTextInput`), and `Edit -> Smart Paste` in `crates/app/ui/main.slint`.
- Added unit and headless Slint `MainWindow` tests verifying `Ctrl+V` fires once, FEN/multi-game PGN/URL/empty-clipboard handling, and lossless `SmartPaste` -> `CopyPgn` round-trip of `tests/fixtures/lichess_game.pgn` and `tests/fixtures/chesscom_game.pgn`.

## M2 Milestone Gate Summary
- All 5 M2 tasks (`M2.1`–`M2.5`) are complete and verified against the M2 `Done when:` criterion: real Lichess (`lichess_game.pgn`, `lichess_study.pgn`) and Chess.com (`chesscom_game.pgn`) exports round-trip losslessly across parsing, serialization, file save/reload, and Smart Paste/Copy PGN without losing moves, variations, comments, NAGs, drawings, or `[%clk]`/`[%eval]` tags.

## Next
- Wait for user review of the **M2 milestone gate** before starting **M3.1** (minimal TOML config loader/saver with `serde`, `toml`, `directories`, engine profiles, and safe default fallback + warning on broken config).
- Before coding `M3.1`, confirm TOML config schema / file path conventions with the user if any schema choices are non-obvious (`AGENTS.md` Ask-or-decide rule: persisted file formats/schemas).

## Open issues and gotchas
- Keep `--spike-draw` and `--spike-engine` compiling/working until superseded in M3/M4/M6.
- Provisional shortcuts (`Home`, `End`, `Backspace`, etc.) will be reviewed/refined in `M9.1`; re-verify Slint `MenuItem.shortcut` interaction with `TextInput` focus when text inputs land in M5/M6.

## Waiting on the user
- M2 milestone gate review (plus optional quick manual test of `Ctrl+O`/`Ctrl+S`, game picker, and `Ctrl+V` Smart Paste with FEN, PGN, and a Lichess/Chess.com URL).
- Approval to proceed to **M3.1** (and any preferences on the TOML config schema/location).

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft`
