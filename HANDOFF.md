# Handoff: 2026-12-19, after M12.5

## State
- Release: **v0.1.4** tagged and pushed (M11 Board Editor complete).
- Milestone: **M12: Image-to-FEN Smart Paste (Board Vision)** in progress — **M12.1**–**M12.5** complete.
- Build and tests: green (`./scripts/check.sh` passes across `luft`, `luft-core`, `luft-engine`, and `luft-vision`).

## What M12.5 landed
- **`crates/app/Cargo.toml`**: added local `luft-vision` dependency and enabled `arboard`'s `image-data` feature alongside `wayland-data-control`.
- **`crates/app/src/vision_worker.rs`**: added lazily spawned `VisionWorker` (`std::thread` + `mpsc`, thread `"luft-vision"`, zero startup disk I/O), `VisionImageSource` (`Clipboard` / `File`), `VisionRequest` (`RecognizeImage`, `RecognizeFile`, `RecognizeCrop`), `VisionEvent` (`Progress`, `Recognized`, `Failed` with retained decoded image + `board_not_found` flag for M12.6 crop fallback), atomic request-ID cancellation/superseding, lazy `.lvis` model loading via `AssetRoots::vision_model_path`, and user-facing error/summary formatters.
- **`crates/app/src/paste.rs`**: extended `ParsedPaste` with `ImageFile(PathBuf)` and added `parse_image_file_paste` (local PNG/JPEG/WebP paths, `~/` expansion, Windows drive paths, quoted paths, and `file://` / `text/uri-list` percent-decoding) checked after URLs and before FEN so deep `/a/b/c/d/e/f.png` paths never misclassify as malformed FENs.
- **`crates/app/src/file_io.rs`**: added `FileIoRequest::OpenImageDialog` (PNG/JPEG/WebP `rfd` filter) and `FileIoEvent::ImagePathPicked`.
- **Action bus, menu, keymap & UI (`action.rs`, `state.rs`, `menu.rs`, `keymap.rs`, `ui/main.slint`, `main.rs`, `board_editor.rs`)**:
  - Extended `ClipboardSink` with `get_image()` (and `RecordingClipboard` in tests).
  - Extended Smart Paste (`Ctrl+V`) priority: text FEN/PGN/URL -> local image path/`file://` URI -> clipboard RGBA bitmap (also falling back to clipboard bitmap when browsers place alt-text/image URL alongside an image).
  - Added `File -> Import Position from Image...` (`MenuCommand::ImportImage`, remappable `import_image` shortcut entry).
  - Wired `VisionSink`/`VisionWorker` into `UiController`, polled on `file_io_timer`, showing non-blocking status feedback with a `Cancel` banner action (`BannerAction::CancelImageRecognition`), and opening `BoardEditorWindow` pre-populated with the recognized `PositionDraft` and detected orientation.
- **Verification**: added unit tests in `vision_worker.rs`, `paste.rs`, and `state.rs`, plus headless integration test `smart_paste_image_priority_file_import_and_vision_worker_handoff` in `main.rs`. Also updated 3 `chunks_exact` calls in `crates/vision/src/cnn.rs` to `as_chunks` for Rust 1.99 clippy cleanliness.

## Next
- Start **M12.6**: build Board Editor recognition review UX (`crates/app`, `ui/board_editor.slint`) — route recognized positions + `BoardNotFound` images into `BoardEditorWindow`, support `Ctrl+V` image paste inside the editor, highlight low-confidence/repaired squares, add one-click **Rotate 180°** button (distinct from visual flip `F`), show compact detected-board thumbnail + confidence/orientation notice banner, and add interactive **Adjust Crop** fallback re-running `VisionRequest::RecognizeCrop`.

## Open issues and gotchas
- Earlier CI run showed `menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state` failing on `macos-latest` (`Ctrl+C` vs `Cmd+C`) and a `windows-latest` clippy issue.
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision, 3D photo homography, scoresheet text OCR.

## How to run
- `./scripts/check.sh`
- `cargo run --release` (paste a chessboard screenshot via `Ctrl+V` or use `File -> Import Position from Image...`)
