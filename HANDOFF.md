# Handoff: 2026-12-21, after M16.1

## State
- Milestone: **M16: Offline ECO Opening Classification** (`M16.1` complete; `M16.2` next).
- Release baseline: **v0.1.9** (M15 complete).
- Build and tests: green (`LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`). **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`, failing `bundled_app_icon_assets_and_desktop_targets_are_valid`; pass `LUFT_ASSETS_DIR=$PWD/assets` when running checks.

## What landed in M16.1
- **Bundled CC0 dataset:** Added Lichess `chess-openings` TSV volumes `assets/openings/a.tsv`–`e.tsv` (3,865 unique positions, ~396 KB), attribution notice `assets/openings/LICENSE`, and full CC0-1.0 text in `assets/licenses/CC0-1.0.txt`.
- **Core classifier (`crates/core/src/openings.rs`):** Added pure, UI-free, thread-free `OpeningIndex`, `OpeningInfo` (displays as `ECO · Name`), `OpeningLoadStats`, `OpeningError`, and `position_zobrist` keyed by `shakmaty::zobrist::Zobrist64` (`EnPassantMode::Legal`). Supports deterministic directory loading (`load_from_dir`), lenient (`load_tsv_str` / `load_tsv_file`) and strict (`from_tsv_str_strict`) TSV parsing, single-position lookup (`lookup_position`), and deepest-match ancestor walk (`lookup_tree`, `lookup_tree_with_node`, plus `GameTree::opening` in `crates/core/src/tree.rs`).
- **Behavioural guarantees:** Recognizes transpositions and known-opening custom FENs, preserves the deepest named opening after leaving book and along variations, and cleanly returns `None` for the starting position, Chess960 games (including SP 518 in `CastlingMode::Chess960`), unmatched custom FENs, and invalid/deleted `NodeId`s.
- **Tests:** 5 offline unit tests in `crates/core/src/openings.rs` verifying the full bundled dataset (0 skipped, 0 duplicates), CC0 licence presence, A–E lines, transpositions, legal vs pseudo-legal en passant Zobrist semantics, out-of-book persistence, variations, Chess960, custom FENs, and malformed TSV / missing or empty directory error handling.

## Next
- Start **M16.2**: lazily load `assets/openings/` via `locate_bundled_assets`, add backward-compatible `show_opening_name` TOML config toggle (default `true`, persisted via `patch_config_file`) exposed in Preferences/View, render a passive 1-line `ECO · Opening Name` strip in the right panel (hidden when unmatched), package `assets/openings/` and `CC0-1.0.txt` across Linux/macOS/Windows releases, update `README.md`, and run visual verification + M16 milestone gate.
- Before coding `M16.2`, confirm with the user if anything is ambiguous about the exact right-panel placement of the passive opening strip or the TOML config section (`[general]` vs `[board]`/`[analysis]`).

## Open issues and gotchas
- `AGENTS.md` is ~1,230 words, slightly over the ~1,200 target.
- Deferred post-v1 ideas: local Polyglot `.bin` opening book explorer (Layer 2), M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR, CLI file arg, unsaved-changes close guard, undo/redo.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo run --release`
