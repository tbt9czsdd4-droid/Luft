# Handoff: 2026-12-16, after M3.6

## State
- Milestone: **M3 Engine core (6/7 tasks done)**; M3.6 was split into M3.6 (engine wiring) and M3.7 (analysis panel).
- Last task commit: `M3.6` engine wiring in `crates/app`
- Build and tests: green (`./scripts/check.sh`, `cargo check --features dev-mcp -p luft`; 138 offline tests, 3 `#[ignore]` live tests). Live `cargo test -p luft --lib live_stockfish -- --ignored` passed against `/usr/bin/stockfish`.

## Done in M3.6
- User decisions: scores shown from White's point of view; the engine launches lazily on the first `Space` (no process at startup).
- `Action::ToggleAnalysis` (`Space`, Engine -> Analyse), `SetAnalysis(bool)`, `SelectEngine(id)`; `Effect::SyncAnalysis`, `SwitchEngine(id)`; `AppState::analysis_enabled`.
- `engine_session.rs`: `EngineSession` = `EngineLink` (real `EngineProcess` or test recorder) + `SearchMachine` + event `Receiver`; `drain` handles at most 20k events per call and returns a `DrainReport` (changes, user-facing errors). Profile `uci_options` go to `EngineSpec`; `nibbler_defaults` maps to `SearchConfig::analysis_defaults` (new). Failed sessions are shut down on a background thread and analysis switches off.
- `analysis.rs`: `AnalysisCache` per `NodeId` (alpha-beta: one line per `multipv` slot, cleared on each new search; MCTS: one line per move, kept across searches, ranked by `N`); cleared on `GameReplaced` (plus `ucinewgame`) and on engine switch. Formatters: `format_score` (White POV, `#-3`), `format_san_line`, `format_progress`, `format_best_line`.
- `main.rs`: 150 ms engine drain timer; `PositionChanged`/`GameReplaced`/`SyncAnalysis` re-target the search; Engine menu (Analyse + profile list via `menu-action("engine:<id>")`); status strip in the side panel (`name · state · depth/N · n/s` + best SAN line).
- Headless UI test scripts a whole session: no-profile banner, lazy launch, navigation stop/restart, stale lines dropped, stop, new game, profile switch (saved config), crash.

## Manual check (user)
- `LUFT_CONFIG=/tmp/claude-1000/s/557930765650/scratchpad/luft-m36.toml cargo run -p luft` (Stockfish profile; add an Lc0 profile to try switching).
- Press `Space`: the strip shows `Stockfish 19 · analysing · depth …` and a best line; click/arrow through moves: the line follows at once with no stale moves; `Space` again: `idle`, line stays; Engine menu: Analyse is checked and the profile is ticked.

## Next
- Task: **M3.7** Slint analysis panel (ranked lines, SAN PV, White-POV score, depth or N/N%, optional Lc0 stats columns), then the M3 milestone gate.
- First step: project `NodeAnalysis::ranked_lines()` into a Slint row model in `analysis.rs` (headless, tested) and replace the status strip's single best line.

## Open issues and gotchas
- Alpha-beta `MultiPV` has no default (Nibbler leaves it to the user); profiles can set it in `uci_options`. Decide in M3.7/M4.1 whether Luft should.
- Keep `--spike-draw` and `--spike-engine` (and `spike.rs`) working until superseded in M4/M6.
- Provisional shortcuts reviewed in `M9.1`.
- `AGENTS.md` is at ~1,199 words: condense the Decisions log before adding entries.

## Waiting on the user
- Visual check of M3.6 (above); no blockers for **M3.7**.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft`
