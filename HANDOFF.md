# Handoff: 2026-12-16, after M3.7 (M3 milestone gate)

## State
- Milestone: **M3 Engine core complete (7/7)**; waiting for the user's milestone review before M4.
- Last task commit: `M3.7` Slint analysis panel
- Build and tests: green (`./scripts/check.sh`, `cargo check --features dev-mcp -p luft`; 140 offline tests, 3 `#[ignore]` live tests). `cargo test -p luft --lib live_stockfish -- --ignored` passed against `/usr/bin/stockfish` (root/e4/root/e4, every PV legal for its node).

## Done in M3.7
- User decisions: alpha-beta analysis default `MultiPV=3` (`ALPHA_BETA_ANALYSIS_DEFAULTS`); View -> Lc0 Statistics toggle is session-only (no config field).
- `SearchMachine` skips a default when a profile, runtime, or held option sets the same name (no duplicate `setoption`).
- `analysis.rs`: `project_analysis_rows` -> `AnalysisRowView` (White-POV score, `depth/seldepth` or visit share `N%`, numbered SAN PV, optional Lc0 stats row `N P Q D M U S V` with Q/V flipped to White POV); `format_best_line` removed.
- `Action::ToggleEngineStats` -> `Effect::SyncAnalysisView` (re-renders only; never touches the engine); `MenuCommand::ShowEngineStats` (no shortcut).
- `main.slint`: analysis panel under the header (status line + up to 6 visible rows, scrolls to 12; rows 22 px, 36 px with stats). Checked with a throwaway headless software render (Lc0 fixture, Black to move); not committed.

## Milestone gate (M3 Done when)
- Stockfish: live pipeline test green; continuous analysis while navigating with no stale lines.
- Lc0: no `lc0` on `PATH` here, so not run live in M3.6/M3.7 (M0.4/M3.4 live tests passed earlier); covered by fixture-driven tests.
- UI stutter: needs the user's visual check.

## Manual check (user)
- `LUFT_CONFIG=/tmp/claude-1000/s/557930765650/scratchpad/luft-m36.toml cargo run -p luft` (Stockfish; add your Lc0 profile there to test MCTS).
- `Space`, then click/arrow through a game: three ranked lines follow each move immediately, no stale moves, no stutter. View -> Lc0 Statistics adds a stats row for Lc0 lines. Engine menu switches profiles.

## Next
- After the user's review: **M4.1** engine arrow ranking, filtering, and geometry.
- First step: build arrows from `NodeAnalysis::ranked_lines()` (alpha-beta by `multipv`, MCTS by `N` with `N > 1%`) and colour by `E` loss vs the best line.

## Open issues and gotchas
- Keep `--spike-draw` and `--spike-engine` (and `spike.rs`) working until superseded in M4/M6.
- Panel stats rows elide on narrow panels; revisit width with M5 layout/Preferences.
- Provisional shortcuts reviewed in `M9.1`.
- `AGENTS.md` is at ~1,199 words: condense the Decisions log before adding entries.

## Waiting on the user
- M3 milestone review (visual check above, Lc0 run if possible).

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft`
