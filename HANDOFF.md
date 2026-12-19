# Handoff: 2026-12-19, after M12.5 (+ Vision rev-2 upgrade)

## State
- Release: **v0.1.4** tagged and pushed (M11 Board Editor complete).
- Milestone: **M12: Image-to-FEN Smart Paste (Board Vision)** in progress — **M12.1**–**M12.5** complete.
- Build and tests: green (`./scripts/check.sh` passes across `luft`, `luft-core`, `luft-engine`, and `luft-vision`).

## What M12.5 + Vision rev-2 landed
- **M12.5 (`crates/app`)**:
  - Enabled `arboard`'s `image-data` alongside `wayland-data-control`, extended `ClipboardSink::get_image()` / `RecordingClipboard`, and added `File -> Import Position from Image...` (`FileIoRequest::OpenImageDialog`, `MenuCommand::ImportImage`, remappable `import_image` shortcut).
  - Extended Smart Paste (`Ctrl+V`) priority: text FEN/PGN/URL -> local image path / `file://` URI (`ParsedPaste::ImageFile`) -> clipboard RGBA bitmap (with fallback when browsers copy alt-text/image URL alongside a bitmap).
  - Added off-thread `VisionWorker` (`crates/app/src/vision_worker.rs`, lazy thread spawn & lazy `.lvis` load via `AssetRoots`, atomic request-ID cancellation, `RecognizeImage` / `RecognizeFile` / `RecognizeCrop`, retained decoded image on `BoardNotFound` for M12.6 crop fallback), drained on `file_io_timer` with a non-blocking status banner + `Cancel` button, opening `BoardEditorWindow` with the recognized `PositionDraft` and orientation.
- **Vision rev-2 accuracy upgrade (`tools/train_vision/`, `assets/models/chess_piece_cnn_v1.lvis`, `crates/vision/`)**:
  - Added `tools/train_vision/procedural_pieces.py` (30 parametric procedural SVG sets across Neo-flat, Alpha, Staunton, Book/PDF, tinted/dark-halo, and minimal silhouettes) + richer dark-mode/tiny-res/occlusion/lighting/double-JPEG augmentations in `synth.py`.
  - Upgraded `LuftPieceCnn` to a 24-layer residual DwSep CNN (`343,693` folded params, `1,343.6 KiB`, `LVIS` v1 compatible, `55.5 ms/board` CPU release latency) trained 48 epochs × 144k tiles with EMA + BN recalibration on RTX 5080.
  - Added selective horizontal-flip TTA (`FLIP_TTA_CONFIDENCE_THRESHOLD = 0.92`) in `crates/vision/src/classify.rs` and `RgbTile::flipped_horizontal` in `crates/vision/src/tiles.rs`.
  - Benchmarks: Fixtures `320/320` (`small_board_corner.png min_p` `0.708 -> 0.967`), unseen Flat/Neo OOD `82.69% -> 99.33%` (`wB` `23.8% -> 100%`, `wK` `25.0% -> 98.8%`), strictly held-out unseen styles `93.56% -> 99.61%` (`99.71%` with flip-TTA).

## Next
- Start **M12.6**: build Board Editor recognition review UX (`crates/app`, `ui/board_editor.slint`) — route recognized positions + `BoardNotFound` images into `BoardEditorWindow`, support `Ctrl+V` image paste inside the editor, highlight low-confidence/repaired squares, add one-click **Rotate 180°** button (distinct from visual flip `F`), show compact detected-board thumbnail + confidence/orientation notice banner, and add interactive **Adjust Crop** fallback re-running `VisionRequest::RecognizeCrop`.

## Open issues and gotchas
- Earlier CI run showed `menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state` failing on `macos-latest` (`Ctrl+C` vs `Cmd+C`) and a `windows-latest` clippy issue.
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision, 3D photo homography, scoresheet text OCR.

## How to run
- `./scripts/check.sh`
- `cargo run --release` (paste a chessboard screenshot via `Ctrl+V` or use `File -> Import Position from Image...`)
