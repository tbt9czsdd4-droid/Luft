# Handoff: 2026-12-19, after M12.6

## State
- Milestone: **M12: Image-to-FEN Smart Paste (Board Vision)** in progress — **M12.1**–**M12.6** complete (M12.6 visually verified by user, including cluttered YouTube Shorts screenshots with overlaid text); **M12.7** is the final task of M12.
- Build and tests: green (`./scripts/check.sh` passes across `luft`, `luft-core`, `luft-engine`, and `luft-vision`).

## What landed in M12.6
- **Board Editor vision review (`crates/app/src/board_editor.rs`, `crates/app/ui/board_editor.slint`, `crates/app/src/main.rs`)**:
  - Added per-square low-confidence (`?` amber) and auto-repaired (`!` red) highlight overlays & corner badges on the 8×8 editor board; manually editing a flagged square clears its highlight live.
  - Added an **Image Recognition** review card in the Board Editor sidebar showing a clickable downsampled detected-board thumbnail, orientation pill (`White at bottom` / `Black at bottom`, amber warning when ambiguous), confidence/flagged/check summary, and non-blocking progress indicator.
  - Added one-click **Rotate 180°** (`BoardEditorState::rotate_180`, distinct from visual flip `F`): inverts piece coordinates and FEN (`a1 <-> h8`), rotates square highlights alongside pieces, clears orientation ambiguity, and keeps the editor board visually aligned with the thumbnail and `MainWindow` load orientation.
  - Routed `BoardNotFound` failures (with decoded image) via `Action::ImageBoardNotFound` / `Effect::OpenBoardEditorForCrop` directly into `BoardEditorWindow` with the full-window interactive **Adjust Crop** overlay (drag to select, drag inside to move, drag corners to resize, live 8×8 alignment grid, `Enter` to run `VisionRequest::RecognizeCrop`, `Esc` to exit crop mode).
  - Extended `Ctrl+V` inside `BoardEditorWindow` to accept local image paths / `file://` URIs and clipboard RGBA bitmaps in addition to FEN text (cancelling editor-originated vision jobs cleanly on editor close).
  - Added headless unit and Slint integration tests covering highlights, flag clearing on edit, `Rotate 180°` vs `Flip (F)`, `BoardNotFound` -> crop drag -> `RecognizeCrop`, and editor `Ctrl+V` image paste.

## Next
- Start **M12.7** (final task of M12 — remember the Milestone Gate in `AGENTS.md`): verify `assets/models/` + licence discovery via `locate_bundled_assets` and cross-platform packaging (Linux/macOS/Windows), add end-to-end headless tests (mock clipboard bitmap -> real `VisionWorker` -> `BoardEditorWindow` -> `Load & Analyze`), benchmark recognition latency (<250 ms typical) and startup impact, verify `README.md` documentation for image Smart Paste, and perform visual verification across Lichess, Chess.com, book diagrams, and full-screen screenshots.

## Open issues and gotchas
- Earlier CI run showed `menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state` failing on `macos-latest` (`Ctrl+C` vs `Cmd+C`) and a `windows-latest` clippy issue — good to check/keep in mind during M12.7 cross-platform checks.
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision, 3D photo homography, scoresheet text OCR.

## How to run
- `./scripts/check.sh`
- `cargo run --release` (paste a chessboard screenshot via `Ctrl+V`, paste inside `Ctrl+E` Board Editor, or use `File -> Import Position from Image...`)
