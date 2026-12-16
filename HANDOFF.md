# Handoff: 2026-12-16, after M3.2

## State
- Milestone: **M3 Engine core (2/6 tasks done)**
- Last task commit: `M3.2` Unified White-POV `Eval` type + engine kind detection in `crates/core`
- Build and tests: green (`./scripts/check.sh` and `cargo check --features dev-mcp -p luft` pass with zero warnings; 91/91 offline tests green, 1 `#[ignore]` live engine test)

## Done in M3.2
- Added `crates/core/src/eval.rs` (no new deps), re-exported from `luft_core`:
  - `UciScore` (`Cp` / signed `Mate`) + `UciEval` = raw side-to-move values as a UCI engine reports them; `UciEval::to_white_pov(side_to_move)` negates cp/Q, swaps WDL win/loss and `Lower`/`Upper` bounds for Black, clamps Q to `[-1, 1]`, drops non-finite Q.
  - `Score` (`Cp(i32)` White POV / `Mate { winner: Color, moves: u32 }`). Mate uses a winner colour instead of a signed int so UCI `mate 0` (side to move already mated) is not lost when flipping.
  - `ScoreBound`, `Wdl` (permille, `expected_score()` divides by the actual total), `Eval` (`score`, `bound`, `wdl`, `q`, all optional except bound).
  - `Eval::expected_score()` priority: mate (`1.0`/`0.0`) -> WDL -> `(Q+1)/2` -> `cp_to_expected_score` (lichess logistic, `CP_LOGISTIC_SLOPE = 0.00368208`); `None` if no source. `expected_score_for(Color)`.
  - `EngineKind` (`AlphaBeta` / `Mcts`) + `detect_engine_kind(id_name, forced: Option<EngineKind>)` matching `lc0`/`leela`/`ceres` case-insensitively.
- `crates/app/src/config.rs`: `EngineKindOverride::forced_kind()` maps config override to `Option<EngineKind>`.
- 13 new unit tests (12 in `eval.rs`, 1 in `config.rs`).

## Next
- Task: **M3.3** UCI `option` and `info` parsers in `crates/engine` for Stockfish and Lc0, including lenient `VerboseMoveStats` `info string` parsing (N, P, WL, D, M, Q, U, S, V), tested against recorded transcripts in `tests/fixtures/`.
- First step: Record short real transcripts from Stockfish 19 and Lc0 v0.33 (`--show-hidden`, `VerboseMoveStats=true`, `UCI_ShowWDL=true`) into `tests/fixtures/uci/`, then add `crates/engine/src/parse.rs` producing `UciEval` (side-to-move POV; conversion to White POV happens where the position is known). Check Lc0 source/Nibbler `info_handler` for the POV of per-move `Q`/`WL` in `VerboseMoveStats` before mapping it.

## Open issues and gotchas
- Keep `--spike-draw` and `--spike-engine` compiling/working until superseded in M3.6/M4/M6.
- Provisional shortcuts (`Home`, `End`, `Backspace`, etc.) will be reviewed/refined in `M9.1`; re-verify Slint `MenuItem.shortcut` interaction with `TextInput` focus when text inputs land in M5/M6.
- `AGENTS.md` is at ~1,190 words; condense older Decisions-log entries before adding long new ones.

## Waiting on the user
- None; no blockers for **M3.3**.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft`
