# Handoff: 2026-12-16, after M4.1

## State
- Milestone: **M4 Arrows, eval bar, line preview (1/4)**. M3 approved by the user (Stockfish + Lc0 manual run, no stutter).
- Last commits: `M3: Patch config in place on engine switch` (review fix, `toml_edit`), `M4.1` engine arrow model.
- Build and tests: green (`./scripts/check.sh`, `cargo check --features dev-mcp -p luft`; 150 offline tests, 3 `#[ignore]` live tests).

## Done in M4.1
- `crates/app/src/arrows.rs` (headless, not yet wired to the UI), following Nibbler `81_arrows.js`:
  - `engine_arrows(&NodeAnalysis, &PositionState, &ArrowOptions) -> Vec<EngineArrow>` in draw order (longest Manhattan first, ties fewer `N` first).
  - Filters: best line always kept; alpha-beta hides loss >= 0.10; MCTS needs `N/total >= 1%`; illegal or duplicate first moves skipped.
  - `ArrowClass` by side-to-move `E` loss vs best: `Best`, `Good` (< 0.02), `Bad` (< 0.04), `Terrible`, `NextMove`.
  - `has_head`: best-ranked arrow per target square. Castling: king -> king destination (rook square if the 960 king stays).
  - Played move (`ArrowOptions::next_move`, off when `None`): already an arrow -> only `is_next_move`; filtered or not in lines -> `NextMove` class (rank `None` if not a line).
  - `arrow_shapes(&EngineArrow, flipped) -> ArrowShapes { shaft, head }`: `Path` commands in an 800 viewbox (shaft 10 wide, head radius 15).
- Seven unit tests in `arrows::tests`.

## Next: M4.2 (render arrows, labels, `A`, click-to-play)
- Ask the user first (UX conventions per `AGENTS.md`):
  - Arrow colours. Proposal, Nibbler's palette: best `#66aaaa`, good `#66aa66`, bad `#cccc66`, terrible `#cc6666`, played move `#cc9966`.
  - Default head label: score (Nibbler default), N%, policy, or rank.
  - Whether the played-move arrow is on by default (Nibbler: off).
- Wire: on analysis change or navigation, build arrows for the current node (`next_move` = the current node's first child move) and push them to `engine-arrows` (`BoardArrow { commands, fill }` in `main.slint`). Draw all shafts, then all heads with labels on top. The layer goes above user drawings.
- Click on a head square plays that arrow's `mv`. `ToggleArrows` (`A`).

## Open issues and gotchas
- Keep `--spike-draw` and `--spike-engine` (and `spike.rs`) working until superseded in M4/M6.
- Panel stats rows elide on narrow panels; revisit with M5 layout/Preferences.
- M5 Preferences should persist through `patch_config_file`, not `save()`; arrow thresholds live in `ArrowOptions` until then.
- Provisional shortcuts reviewed in `M9.1`.
- One unexplained `./scripts/check.sh` failure while closing M4.1 (output discarded); 29 reruns were green. If it recurs, capture which test fails (suspect timing-based engine process tests).
- `AGENTS.md` is at ~1,192 words: condense the Decisions log before adding entries.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft`
