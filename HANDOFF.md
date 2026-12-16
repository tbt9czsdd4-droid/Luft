# Handoff: 2026-12-16, after M3.5

## State
- Milestone: **M3 Engine core (5/6 tasks done)**
- Last task commit: `M3.5` search state machine in `crates/engine/src/search.rs`
- Build and tests: green (`./scripts/check.sh` and `cargo check --features dev-mcp -p luft` pass with zero warnings; 128/128 offline tests green, 2 `#[ignore]` live engine tests)

## Done in M3.5
- `SearchMachine` (re-exported from `luft_engine`): pure, no threads. Feed it `handle_event(&EngineEvent)` plus intents `set_desired(Option<SearchRequest>)`, `halt()`, `set_option(name, value)`, `new_game()`; execute the returned `SearchAction`s (`Send(cmd)`, `Started`, `Info`, `VerboseStats`, `Ended { end: Completed | Stopped | Lost }`, `EngineError`).
- States `Idle` / `Running` / `Changing` / `Ending` derive from `running` vs `desired`. Each new desired search gets a fresh `SearchId` (Nibbler identity semantics); an equal request is a no-op; changes while stopping are coalesced (one `stop`, only the latest desired search starts after `bestmove`).
- `SearchRequest::for_node(tree, node, limit)` builds the full-history `position` command and side to move; returns `Ok(None)` for game-over positions. `SearchLimit`: `Infinite`, `Nodes`, `Depth`, `MoveTimeMs`, `from_node_limit`.
- `setoption` / `ucinewgame` are held until idle; while running they restart the desired search. Runtime options re-sent on every `Ready`; unadvertised options skipped; `check` values lower-cased; advertised spelling used.
- On `Ready`: Nibbler analysis defaults for the kind (`analysis_default_options`), only if advertised and not set by the profile (`SearchConfig::profile_option_names`), then the desired search (new id). Crash/exit/error -> `Ended { Lost }`, desired kept for the next `Ready`.
- Filtering: output dropped with no running search; alpha-beta output dropped unless `Running`, and `lowerbound`/`upperbound` scores dropped unless `SearchConfig::accept_bounds`; MCTS output stays attributed to the running search while changing. Evals converted to White POV.
- A natural `bestmove` (limit reached) clears `desired`; re-requesting the same node searches again.
- Tests: 17 scripted tests incl. Stockfish lowerbound and Lc0 transcript replays from `tests/fixtures/uci/`.

## Next
- Task: **M3.6** analysis cache, ~150 ms drain timer, `Space` start/stop, navigation-following, profile switcher, Slint analysis panel.
- First step: Own `EngineProcess` + `SearchMachine` in `crates/app` (UI thread); build `EngineSpec` and `SearchConfig::profile_option_names` from the active `EngineProfile`; drain events on a timer, apply actions, store `Info`/`VerboseStats` per `NodeId` (clear the cache on a new tree, since `NodeId`s restart at 0, and call `new_game()`).

## Open issues and gotchas
- Alpha-beta `MultiPV` has no default (Nibbler leaves it to the user); decide in M3.6/M4.1 whether profiles or preferences set it for arrows.
- Keep `--spike-draw` and `--spike-engine` (and `spike.rs`) working until superseded in M3.6/M4/M6.
- Provisional shortcuts reviewed in `M9.1`; re-verify `MenuItem.shortcut` vs `TextInput` focus in M5/M6.
- `AGENTS.md` is at ~1,190 words: condense older Decisions-log entries before adding new ones.
- Live tests: `LUFT_TEST_LC0=/path/to/lc0 LUFT_TEST_LC0_WEIGHTS=... cargo test -p luft-engine -- --ignored`.

## Waiting on the user
- None; no blockers for **M3.6**.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft`
