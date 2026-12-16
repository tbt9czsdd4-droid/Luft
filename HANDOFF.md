# Handoff: 2026-12-16, after M2.2

## State
- Milestone: **M2 Import and export (2/5 tasks done)**
- Last task commit: `M2.2` PGN parsing into `GameTree` with headers, nested variations, comments, NAGs, `[%...]` commands, and Lichess/Chess.com fixtures
- Build and tests: green (`./scripts/check.sh` and `cargo check --features dev-mcp -p luft` pass with zero warnings; 61/61 offline tests green, 1 `#[ignore]` live engine test)

## Done in M2.2
- Added `pgn-reader = "0.29"` (resolved `0.29.2`) to `crates/core/Cargo.toml` and implemented `crates/core/src/pgn.rs` (`PgnError`, `parse_pgn`, `parse_pgn_games`, `parse_pgn_bytes`, `apply_comment_to_annotations`), wrapped by `CoreError::InvalidPgn`.
- Extended `NodeAnnotations` (`crates/core/src/annotations.rs`) with `clock: Option<String>`, `eval: Option<String>`, and `extra_commands: Vec<CommentCommand>` (preserving `[%emt]`, `[%wdl]`, and any unknown/non-standard `[%...]` tokens cleanly for lossless round-tripping).
- Added `GameTree::result(&self) -> Option<Outcome>` / `set_result` in `crates/core/src/tree.rs` to preserve movetext termination markers (`1-0`, `0-1`, `1/2-1/2`, `*`) even on headerless PGNs.
- Handled multi-game streams, UTF-8 BOM, CRLF, ISO-8859-1 fallback, `partial_comment` chunk buffering, nested/sibling variations, pre-/post-comments, dual comments, Chess960 variant/Shredder-FEN detection, unsupported-variant rejection, and empty/non-PGN rejection.
- Added fixtures (`tests/fixtures/lichess_game.pgn`, `tests/fixtures/lichess_study.pgn`, `tests/fixtures/chesscom_game.pgn`) and integration tests in `crates/core/tests/pgn_fixtures.rs`.

## Next
- Task: **M2.3** Implement PGN serialization and `CopyPgn` (`Ctrl+Shift+C`), verified by round-trip unit tests on single- and multi-game PGN fixtures without losing moves, variations, comments, NAGs, or `[%...]` tags.
- First step: Add PGN serialization (`serialize_pgn`, `serialize_pgn_games`) in `crates/core/src/pgn.rs` (escaping header quotes/backslashes, emitting seven-tag roster / preserved headers, `[SetUp]`/`[FEN]` for custom roots, move numbers after variations/black-to-move, NAGs, `[%eval]`/`[%clk]`/`[%csl]`/`[%cal]`/`extra_commands` + prose comments, pre-comments, and result), wire `Action::CopyPgn` (`Ctrl+Shift+C` / `Edit -> Copy PGN`) in `crates/app`, and add structural round-trip tests over all three fixtures.

## Open issues and gotchas
- Keep `--spike-draw` and `--spike-engine` compiling/working until superseded in M3/M4/M6.
- Provisional shortcuts (`Home`, `End`, `Backspace`, etc.) will be reviewed/refined with the user in `M9.1`; also re-verify Slint `MenuItem.shortcut` interaction with `TextInput` focus when text inputs land in M5/M6.

## Waiting on the user
- None (user confirmed M2.1 clipboard copy worked; no blockers for **M2.3**).

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft`
