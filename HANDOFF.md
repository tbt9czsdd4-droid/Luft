# Handoff: 2026-12-16, after M3.3

## State
- Milestone: **M3 Engine core (3/6 tasks done)**
- Last task commit: `M3.3` Lenient UCI `option`/`info`/Lc0 `VerboseMoveStats` parsers with recorded transcript fixtures
- Build and tests: green (`./scripts/check.sh` and `cargo check --features dev-mcp -p luft` pass with zero warnings; 104/104 offline tests green, 1 `#[ignore]` live engine test)

## Done in M3.3
- Recorded real transcripts into `tests/fixtures/uci/` (Stockfish 19 MultiPV/mate/`mate 0`/`lowerbound`; Lc0 v0.33.0-rc0 `--show-hidden` handshake + verbose stats incl. `(T)`); commands documented in `tests/fixtures/uci/README.md`. Local weights path scrubbed to `/path/to/nets/`.
- Added `crates/engine/src/parse.rs` (re-exported from `luft_engine`), pure and lenient (unknown/malformed fields skipped):
  - `parse_line(&str) -> EngineLine` (`IdName`, `IdAuthor`, `UciOk`, `ReadyOk`, `Option`, `Info`, `VerboseMoveStats`, `InfoString`, `BestMove { best, ponder }` with `(none)`/`0000` -> `None`, `Other`).
  - `UciOption` / `UciOptionKind` (`Check`, `Spin`, `Combo` + vars, `Button`, `String` with `<empty>` -> `""`, `Unknown`); names with spaces run until the first `type` token.
  - `Info` (depth, seldepth, multipv, `UciScore`, bound, `Wdl`, nodes, nps, time, hashfull, tbhits, currmove(number), pv, embedded `string`) + `Info::eval() -> Option<UciEval>`.
  - `VerboseMoveStats` (`VerboseTarget::Move|Node`, N, in-flight, P%, WL, D, M, Q, U, S, V, `VerboseBound` `(T)`/`(W)`/`(L)`); `-.-----` -> `None`; `eval()` gives Q + WDL derived from WL/D.
- Verified from recordings: all verbose values (incl. the `node` line) are from the **root side to move**, like `info score`.
- Moves stay UCI strings; legality/SAN conversion happens where the position is known (M3.5/M3.6).

## Next
- Task: **M3.4** UCI process manager in `crates/engine`: spawn with args (`--show-hidden` for Lc0), stdout reader thread, `uci`/`isready` handshake, `setoption`, debug-level raw I/O logging, crash detection/restart, clean quit (`quit`, then kill after 2 s).
- First step: Reuse the proven thread/channel pattern from `crates/engine/src/spike.rs` (worker + stdout/stderr readers into one `mpsc`, detach readers on force-kill), but emit parsed `EngineLine`s; detect kind via `luft_core::detect_engine_kind` after `id name`. Mock-engine shell-script tests as in `spike.rs`; real engines only behind `#[ignore]`.

## Open issues and gotchas
- Keep `--spike-draw` and `--spike-engine` compiling/working until superseded in M3.6/M4/M6.
- Provisional shortcuts (`Home`, `End`, `Backspace`, etc.) will be reviewed in `M9.1`; re-verify `MenuItem.shortcut` vs `TextInput` focus in M5/M6.
- `AGENTS.md` is at ~1,197 words: condense older Decisions-log entries before adding new ones.

## Waiting on the user
- None; no blockers for **M3.4**.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft`
