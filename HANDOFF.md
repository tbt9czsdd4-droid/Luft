# Handoff: 2026-12-16, M3 milestone review (config-save fix)

## State
- Milestone: **M3 Engine core complete (7/7)**; milestone review in progress, M4 not started.
- Last commit: `M3: Patch config in place on engine switch` (review fix, no ROADMAP task).
- Build and tests: green (`./scripts/check.sh`, `cargo check --features dev-mcp -p luft`; 143 offline tests, 3 `#[ignore]` live tests). `cargo test -p luft --lib live_stockfish -- --ignored` passed against `/usr/bin/stockfish`.

## Done in the M3 review
- Bug found by the user: Engine -> profile switch called `ConfigStore::save()`, rewriting the whole file from the startup copy, which lost profiles added while Luft ran and stripped comments.
- User decision: patch only the changed setting with `toml_edit` (0.25, already in the lockfile via Slint).
- `config.rs`: `ConfigStore::set_active_engine` -> `patch_config_file` (re-read, `DocumentMut` edit, atomic write; existing value keeps its trailing comment). Missing file -> full write; broken since load -> M3.1 `.bak` + full write; valid at load but now unparseable -> error, file untouched. `save()` (full write) remains for tests/M5.
- Three new tests in `config::tests` (`engine_switch_*`).
- Config is read only at startup: edits need a Luft restart.

## Milestone gate (M3 Done when)
- Stockfish: live pipeline test green.
- Lc0 and UI stutter: **pending the user's manual run** (user has Lc0 at `~/chess/lc0/build/release/lc0`, net in `~/chess/nets/`).

## Manual check (user)
- `LUFT_CONFIG=/tmp/claude-1000/s/573689537926/scratchpad/luft-m3.toml cargo run -p luft` (profiles `sf` and `lc0`; scratchpad may be cleared, so recreate it with both `[[engines]]` blocks if missing).
- `Space`, click/arrow through a game: three ranked Stockfish lines follow every move, no stale lines, no stutter. Engine -> Lc0: lines by visit share; View -> Lc0 Statistics adds `N P Q D M U S V` rows without restarting the search. After quitting, `pgrep -a lc0` shows only the user's unrelated chessray `lc0`.
- Engine switch must keep the file's comments and other edits.

## Next
- After the user approves M3: **M4.1** engine arrow ranking, filtering, and geometry.
- First step: build arrows from `NodeAnalysis::ranked_lines()` (alpha-beta by `multipv`, MCTS by `N` with `N > 1%`) and colour by `E` loss vs the best line.

## Open issues and gotchas
- Keep `--spike-draw` and `--spike-engine` (and `spike.rs`) working until superseded in M4/M6.
- Panel stats rows elide on narrow panels; revisit with M5 layout/Preferences.
- M5 Preferences should persist through `patch_config_file`, not `save()`.
- Provisional shortcuts reviewed in `M9.1`.
- `AGENTS.md` is at ~1,199 words: condense the Decisions log before adding entries.

## Waiting on the user
- M3 milestone review: Lc0 + stutter check above, then approval to start M4.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft`
