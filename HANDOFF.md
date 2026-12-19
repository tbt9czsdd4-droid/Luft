# Handoff: 2026-12-19, after M12.2

## State
- Release: **v0.1.4** tagged and pushed (M11 Board Editor complete).
- Milestone: **M12: Image-to-FEN Smart Paste (Board Vision)** in progress — **M12.1** and **M12.2** complete.
- Build and tests: green (`./scripts/check.sh` passes across `luft`, `luft-core`, `luft-engine`, and `luft-vision`).

## What M12.2 landed
- Built reproducible offline `uv`/PyTorch training pipeline in `tools/train_vision/`:
  - `pyproject.toml`, `README.md`: `torch` (cu128 on Linux), `resvg-py`, `pillow`, `numpy`.
  - `format_lvis.py`: self-describing little-endian **`LVIS` v1** binary weight format (`b"LVIS"`, version `1`, `48×48` RGB, `13` classes `".PNBRQKpnbrqk"`, `norm_mean/std = 0.5`, JSON metadata, 5 folded `f32` op codes `Conv3x3`/`DwConv3x3`/`PwConv1x1`/`GlobalAvgMaxPool`/`Linear` with ReLU + residual-skip flags, trailing IEEE CRC-32), plus BN-folding helper and pure-NumPy reference forward pass.
  - `model.py`: compact `LuftPieceCnn` (`186,429` folded `f32` params, ~7.3M MACs/tile, stride-2 `Conv3x3` stem + 6 depthwise-separable blocks with 2 residual skips + `GlobalAvgMaxPool` + 2-layer MLP head).
  - `synth.py`: on-the-fly generator rendering all 14 open-licensed SVG sets in `assets/pieces/` (plus derived Neo/flat and monochrome print variants = 30 sprite banks) across 41 flat palettes, 18 textured boards (`assets/boards/`), random palettes, and hatched/stippled book diagrams with neighbor-square/piece crop jitter, highlights, arrows, circles, legal dots, review badges, coordinates, resampling matching `crates/vision/src/tiles.rs`, blur, noise, and JPEG artifacts.
  - `train.py` & `benchmark.py`: 32-epoch deterministic training (~2.46M fresh tiles) + fixture, in-distribution, hard-clutter, and unseen-style evaluation.
- Exported `assets/models/chess_piece_cnn_v1.lvis` (**729.1 KiB**, PyTorch↔LVIS CPU `f32` max diff `1.61e-6`) and `assets/models/LICENSE` (`GPL-3.0-or-later`):
  - Vision fixtures (`tests/fixtures/vision/`): **320/320 (100.00%)** across all 5 boards.
  - Synthetic val: **99.33%**; hard clutter/jitter: **99.52%**; 12-epoch leave-2-real-sets-out ablation (`chessnut`, `mpchess`): **94.00% / 92.46%** on heavily augmented unseen tiles.

## Next
- Start **M12.3**: implement the minimal pure-Rust CPU `LVIS` v1 parser & CNN forward pass in `crates/vision` (zero ML/FFI crates, CRC-32 + dimension/NaN validation, batched 64-tile `64 × 13` softmax output in ~10–40 ms CPU, lazy model loading via `assets/models/chess_piece_cnn_v1.lvis`), plus deterministic offline fixture tests (including verifying 320/320 on `tests/fixtures/vision/` and graceful errors on missing/corrupt files).

## Open issues and gotchas
- Earlier CI run showed `menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state` failing on `macos-latest` (`Ctrl+C` vs `Cmd+C`) and a `windows-latest` clippy issue.
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision, 3D photo homography, scoresheet text OCR.

## How to run
- `./scripts/check.sh`
- `uv run --project tools/train_vision python tools/train_vision/benchmark.py`
