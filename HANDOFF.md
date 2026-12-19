# Handoff: 2026-12-19, after M12.1

## State
- Release: **v0.1.4** tagged and pushed (M11 Board Editor complete).
- Milestone: **M12: Image-to-FEN Smart Paste (Board Vision)** in progress — **M12.1** complete.
- Build and tests: green (`./scripts/check.sh` passes across `luft`, `luft-core`, `luft-engine`, and `luft-vision`).

## What M12.1 landed
- Added zero-UI, zero-thread workspace crate **`crates/vision`** (`luft-vision`) using `image` 0.25 (`png`/`jpeg`/`webp`, already in `Cargo.lock`) and `thiserror` 2:
  - `crates/vision/src/error.rs`: `VisionError` covering malformed buffers, tiny images, bad crops/tile sizes, decode/IO errors, and `BoardNotFound`.
  - `crates/vision/src/image_buf.rs`: `RgbaImage` (`from_rgba`, `from_encoded_bytes`, `from_file`) and `BoardRect` (`square_size`, `aspect_ratio`, `iou`, bounds validation).
  - `crates/vision/src/localize.rs`: Stage 1 2D board localization (`localize_board`) with aspect-preserving downscaling (`<= 1024 px`), O(1) integral image, Sobel `|gx|`/`|gy|` and 2D X-junction saddle maps, multi-band periodic 7-line grid proposals, single-axis square reconstruction, piece-resistant 4-corner-median checkerboard scoring (112 signed adjacent transitions + trimmed light/dark parity + 7×7 grid sharpness), 1-tile parity repair, sub-grid extent arbitration, and pixel-level boundary refinement.
  - `crates/vision/src/tiles.rs`: `extract_64_tiles` producing 64 row-major `RgbTile` squares using box/area averaging for downscaling and bilinear interpolation for upscaling.
- Added 7 compact offline PNG/JPEG fixtures in `tests/fixtures/vision/` (cropped brown board, cluttered fullscreen green board with arrow, textured wood JPEG, monochrome hatched book diagram, small corner board, and 2 negative non-board images) plus 12 deterministic offline tests in `crates/vision/tests/localization.rs`.

## Confirmed M12 Architecture
- Pure-Rust minimal CNN forward pass in `crates/vision` (zero heavy ML/FFI crates, lazy-loaded on first image paste).
- Self-trained GPL/CC0 compact weights (`tools/train_vision/`, `assets/models/`).
- Always open `BoardEditorWindow` for review (low-confidence highlights, `Rotate 180°`, crop preview + `Adjust Crop` fallback, `Load Position` / `Load & Analyze`).

## Next
- Start **M12.2**: build the reproducible offline Python/PyTorch synthetic+real training pipeline in `tools/train_vision/` (rendering bundled open-licensed SVG piece sets + board themes/textures with highlights, arrows, coordinates, blur, JPEG, crop jitter, and colour/gamma augmentations), benchmark accuracy, and export compact (~0.5–1.5 MB) GPL/CC0 weights + binary header/metadata & licence file into `assets/models/`.

## Open issues and gotchas
- Earlier CI run showed `menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state` failing on `macos-latest` (`Ctrl+C` vs `Cmd+C`) and a `windows-latest` clippy issue.
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision, 3D photo homography, scoresheet text OCR.

## How to run
- `./scripts/check.sh`
- `cargo run` (or `cargo run --release`)
