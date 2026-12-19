# Handoff: 2026-12-19, after M12.3

## State
- Release: **v0.1.4** tagged and pushed (M11 Board Editor complete).
- Milestone: **M12: Image-to-FEN Smart Paste (Board Vision)** in progress — **M12.1**, **M12.2**, and **M12.3** complete.
- Build and tests: green (`./scripts/check.sh` passes across `luft`, `luft-core`, `luft-engine`, and `luft-vision`).

## What M12.3 landed
- Pure-Rust, zero-ML-dependency CPU CNN loader & forward pass in **`crates/vision`** (zero `unsafe`, zero new crates):
  - `crates/vision/src/cnn.rs`: `LvisModel` loading & validating `LVIS` v1 binaries (`from_file`/`from_bytes`) with compile-time IEEE CRC-32 verification, checked bounds, finite-float validation, layer-graph & residual-skip shape verification, load-time weight transposition to channels-last (`HWC`), precomputed `u8 -> f32` normalization LUT, 4-pixel blocked `PwConv1x1` + `DwConv3x3` + `Conv3x3` + `GlobalAvgMaxPool` + `Linear` kernels, reusable scratch buffers, and numerically stable `softmax_13`.
  - `crates/vision/src/classify.rs`: `PieceClass` (13 classes matching `".PNBRQKpnbrqk"`), `SquarePredictions`, `BoardClassification` (`64 × 13` row-major softmax probabilities + `naive_piece_placement_fen`), `PieceClassifier` (`classify_64_tiles`, `classify_board`), `LazyPieceClassifier` (defers disk I/O until first use), and `DEFAULT_MODEL_FILENAME` / `DEFAULT_MODEL_REL_PATH`.
  - `crates/vision/src/error.rs` & `tiles.rs`: `ModelIo`, `InvalidModel`, `Expected64Tiles`, `TileSizeMismatch`, and `RgbTile::from_rgb`.
- Asset locator wiring in **`crates/app/src/themes.rs`** (re-exported in `crates/app/src/lib.rs`): `DEFAULT_VISION_MODEL_FILENAME`, `AssetRoots::vision_model_path` (user override over bundled `assets/models/`), and `locate_vision_model()` without eager loading at startup.
- Verification in `crates/vision/tests/classification.rs`:
  - Matches Python `format_lvis.py` reference logits within `< 1e-4`.
  - End-to-end Stage 1 (`localize_board`) + Stage 2 (`classify_board`) recognizes all 5 fixtures in `tests/fixtures/vision/` **320/320 (100%)**.
  - Verified lazy loading, missing files, truncated files, single-bit CRC flips, bad magic/version, NaN weights, and tile count/size mismatches.
  - Release CPU latency (`cargo test -p luft-vision --release -- --ignored --nocapture`): **1.57 ms** model load, **27.37 ms/board** for all 64 tiles (single-threaded, default target-cpu).

## Next
- Start **M12.4**: add `PositionDraft::rotate_180()` in `crates/core` and implement Stage 3 post-processing in `crates/vision` (White-bottom vs Black-bottom orientation scoring with pawn-rank & back-rank priors + ambiguous-endgame flagging, constrained log-probability legality repair for rank-1/8 pawns and exact 1 White King + 1 Black King, check-based side-to-move deduction, auto-pruned castling candidates, and per-square confidence/repaired flags + `RecognitionResult` / `PositionDraft`) with thorough unit tests.

## Open issues and gotchas
- Earlier CI run showed `menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state` failing on `macos-latest` (`Ctrl+C` vs `Cmd+C`) and a `windows-latest` clippy issue.
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision, 3D photo homography, scoresheet text OCR.

## How to run
- `./scripts/check.sh`
- `cargo test -p luft-vision --release -- --ignored --nocapture`
