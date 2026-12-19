# Handoff: 2026-12-19, after v0.1.5 release (M12.5 + Vision rev-2)

## State
- Release: **v0.1.5** tagged and pushed (includes M12.1–M12.5 offline Image-to-FEN Smart Paste, Vision CNN rev-2, Board Editor orientation preservation, concise README + Image-to-FEN screenshot, and bundled `assets/models/` in release packages).
- Milestone: **M12: Image-to-FEN Smart Paste (Board Vision)** in progress — **M12.1**–**M12.5** complete.
- Build and tests: green (`./scripts/check.sh` passes across `luft`, `luft-core`, `luft-engine`, and `luft-vision`).

## What landed since v0.1.4
- **M12.5 (`crates/app`)**: `arboard` `image-data` + `wayland-data-control`, `ClipboardSink::get_image()`, `File -> Import Position from Image...`, Smart Paste priority (FEN/PGN/URL -> image path/`file://` URI -> clipboard RGBA bitmap), off-thread `VisionWorker` (`crates/app/src/vision_worker.rs`) with lazy `.lvis` load & cancellation.
- **Vision rev-2 (`tools/train_vision/`, `assets/models/chess_piece_cnn_v1.lvis`, `crates/vision/`)**: 30 procedural GPL-3.0 SVG styles (`procedural_pieces.py`), 24-layer residual DwSep CNN (`343,693` params, `1.31 MiB`, `55.5 ms/board` CPU), selective flip-TTA (`< 0.92`), `320/320` fixtures, `99.33%` unseen Flat/Neo OOD, `99.71%` held-out unseen styles.
- **Board Editor orientation fix**: `Action::LoadSetupPosition` now carries `flipped: bool` so loading a Black-bottom recognized position keeps `MainWindow` oriented identically.
- **v0.1.5 release polish**: concise `README.md`, new `docs/screenshots/image-import.png`, updated `scripts/package-{linux,macos,windows}.*` & `scripts/install-linux.sh` to bundle `assets/models/`, bumped version `0.1.4 -> 0.1.5`.

## Next
- Start **M12.6**: build Board Editor recognition review UX (`crates/app`, `ui/board_editor.slint`) — route `BoardNotFound` images into `BoardEditorWindow`, support `Ctrl+V` image paste inside the editor, highlight low-confidence/repaired squares, add one-click **Rotate 180°** button (distinct from visual flip `F`), show compact detected-board thumbnail + confidence/orientation notice banner, and add interactive **Adjust Crop** fallback re-running `VisionRequest::RecognizeCrop`.

## Open issues and gotchas
- Earlier CI run showed `menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state` failing on `macos-latest` (`Ctrl+C` vs `Cmd+C`) and a `windows-latest` clippy issue.
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision, 3D photo homography, scoresheet text OCR.

## How to run
- `./scripts/check.sh`
- `cargo run --release` (paste a chessboard screenshot via `Ctrl+V` or use `File -> Import Position from Image...`)
