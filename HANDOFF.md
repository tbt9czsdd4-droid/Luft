# Handoff: 2026-12-16, after M2.3

## State
- Milestone: **M2 Import and export (3/5 tasks done)**
- Last task commit: `M2.3` PGN serialization (`serialize_pgn`, `serialize_pgn_games`, `GameTree::to_pgn`), lossless round-trip fixture tests, and `CopyPgn` (`Ctrl+Shift+C` / `Edit -> Copy PGN`)
- Build and tests: green (`./scripts/check.sh` and `cargo check --features dev-mcp -p luft` pass with zero warnings; 63/63 offline tests green, 1 `#[ignore]` live engine test)

## Done in M2.3
- Implemented `serialize_pgn` and `serialize_pgn_games` in `crates/core/src/pgn.rs` (plus `GameTree::to_pgn` in `crates/core/src/tree.rs`), preserving headers (with `\"`/`\\` escaping), automatic `[Variant "Chess960"]` / `[SetUp "1"]` / `[FEN "..."]` headers for custom programmatic trees, exact move-number rules (`N.` / `N...` after comments, variations, or Black-to-move starts), nested variations, pre-/post-comments (with `}` sanitization), NAGs (`$N`), `[%eval]`, `[%clk]`, contiguous-run `[%csl]`/`[%cal]` preserving exact drawing order, `extra_commands`, 80-column inter-token wrapping, and game outcomes.
- Verified exact `GameTree` equality and serialization idempotence across single- and multi-game round-trip tests on `tests/fixtures/lichess_game.pgn`, `tests/fixtures/lichess_study.pgn`, and `tests/fixtures/chesscom_game.pgn` (`crates/core/tests/pgn_fixtures.rs`), plus programmatic/Chess960/escaping unit tests.
- Wired `Action::CopyPgn`, `KeyChord::primary_shift(Key::char('c'))` (`Ctrl+Shift+C`, `ShortcutScope::Global`), `MenuCommand::CopyPgn` (`Edit -> Copy PGN`), and `MenuBar` item in `crates/app`, with headless Slint verification that `Ctrl+Shift+C` copies PGN once without double-firing.

## Next
- Task: **M2.4** Wire file Open (`Ctrl+O`) and Save (`Ctrl+S`) via `rfd` file dialogs, plus an in-memory multi-game PGN store and simple game picker dialog.
- First step: Add `rfd` to `crates/app/Cargo.toml` (already confirmed in `ROADMAP.md`; log in `AGENTS.md` decisions log), design the in-memory multi-game PGN store (`games: Vec<GameTree>`, `active_game_index`, `current_file_path`), run `rfd` dialogs / disk I/O off the UI thread (respecting `AGENTS.md` non-blocking concurrency rule) via worker thread + channel drained on a timer, add `OpenPgn` (`Ctrl+O`), `SavePgn` (`Ctrl+S`), and a simple Slint game picker dialog when a loaded file has multiple games.

## Open issues and gotchas
- Keep `--spike-draw` and `--spike-engine` compiling/working until superseded in M3/M4/M6.
- Provisional shortcuts (`Home`, `End`, `Backspace`, etc.) will be reviewed/refined with the user in `M9.1`; also re-verify Slint `MenuItem.shortcut` interaction with `TextInput` focus when text inputs land in M5/M6.

## Waiting on the user
- Optional quick manual check of `Ctrl+Shift+C` and `Edit -> Copy PGN` in `cargo run -p luft` (play a few moves + a variation, press `Ctrl+Shift+C` or click `Edit -> Copy PGN`, and paste into an editor/terminal to confirm the PGN matches). No blockers for **M2.4**.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft`
