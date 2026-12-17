# Handoff: 2026-12-17, after M9.3

## State
- Milestone: **M9 Polish and release** (3/6 complete: **M9.1**, **M9.2**, **M9.3** done; next: **M9.4**).
- Build and tests: green (`./scripts/check.sh`, 266 offline tests passing, 5 `#[ignore]` live/stress tests; `dev-mcp` builds cleanly; live Stockfish navigation test passed against `/usr/bin/stockfish`).
- Visual verification passed by user for M9.3 (virtualized 1,000-game picker, Preferences swatches, and Import from Link / About dialog sizing).

## User Blockers
- None. (For **M9.5**, ask the user before adding an audio playback crate such as `rodio` per `AGENTS.md`.)

## Done in M9.3
- **Virtualized Game Picker (`crates/app/ui/main.slint`, `crates/app/src/main.rs`, `crates/app/src/pgn_store.rs`, `crates/core/src/tree.rs`):**
  - Replaced the non-virtualized `ScrollView` in Choose Game with Slint `ListView` (`picker-list`), widened game numbers to `34px`, cleared picker rows on close, and added allocation-free `GameTree::main_line_len`.
  - 1,000-game picker open render dropped from **40.9 ms / +23.6 MiB** to **6.4 ms / +1.6 MiB** (`SelectGame(500)` + render: **6.5 ms -> 3.2 ms**).
- **Faster PGN & UCI hot paths (`crates/core/src/chess.rs`, `crates/core/src/tree.rs`, `crates/core/src/pgn.rs`, `crates/engine/src/parse.rs`):**
  - Switched `PositionState::play` to `SanPlus::from_move_and_play_unchecked` and added `add_legal_move` for PGN parsing.
  - Pre-sized `serialize_pgn_games` into one buffer with reusable scratch (`serialize_all(1000 games)`: **12.6 ms -> 7.0 ms**).
  - Removed per-line `Vec<u16>` allocation for `wdl` in `parse.rs` and pre-sized tokenizer vectors.
- **Persistent Slint models & UI sync (`crates/app/src/main.rs`, `crates/app/src/eval_graph.rs`, `crates/app/src/analysis.rs`, `crates/app/ui/main.slint`):**
  - Bound persistent `VecModel`s once for board squares, move rows (incremental row diffing), user drawings, engine arrows/labels, eval graph markers/ticks, analysis rows, and game picker items.
  - Eliminated double-syncs on navigation and batch board-following, skipped unchanged `EvalBar`/`EvalGraph` pushes, avoided legal-move generation on interior nodes in `project_eval_graph`, and made `NodeAnalysis::best_line()` allocation-free.
  - Fixed `link-import-card` and `about-card` height in `main.slint` so both dialogs shrink-wrap to content height instead of stretching full window height.
  - 200-ply navigation + render improved from **4.06 ms/move** to **2.90 ms/move**; sustained Stockfish/Lc0 ticks stay at **0.13–0.22 ms poll + 3.1–4.5 ms render** per 150 ms tick.
- **Startup & Preferences memory (`crates/app/src/themes.rs`, `crates/app/src/main.rs`):**
  - Probed configured piece set/theme directly without scanning all asset dirs, removed duplicate startup discovery, and skipped closed shortcut-help projection (**~7.2 ms headless startup / 29.5 MiB RSS**).
  - Downsampled Preferences board-theme swatches to `96px` (`downsample_texture_swatch`), loading full-res texture on demand only for the active board (Preferences `AssetCatalog` RSS delta: **+0.8 MiB**; final benchmark RSS **98.5 MiB -> 67.3 MiB**).
- **Tests:** Added unit tests for `main_line_len`, `downsample_texture_swatch`, multi-game picker + incremental move-list consistency, and `#[ignore]` `perf_stress_benchmark`.

## Next
- Start **M9.4** in `ROADMAP.md`: create a nice-looking application icon and wire it into the app window, About dialog, and desktop/release targets (followed by **M9.5** move sounds and **M9.6** release packaging & README).

## Open issues and gotchas
- Panel stats rows elide on narrow panels; revisit if needed.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo test --release --bin luft perf_stress_benchmark -- --ignored --nocapture`
