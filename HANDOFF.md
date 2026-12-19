# Handoff: 2026-12-19, after M12.7 (M12 Milestone Gate)

## State
- Milestone: **M12: Image-to-FEN Smart Paste (Board Vision)** — all tasks **M12.1–M12.7** complete.
- **Milestone Gate:** Waiting on user visual verification & milestone review before starting any next milestone or tagging a release.
- Build and tests: green (`./scripts/check.sh` passes across `luft`, `luft-core`, `luft-engine`, and `luft-vision`).

## What landed in M12.7
- **Cross-platform packaging & asset checks (`crates/app/src/themes.rs`, `scripts/package-linux.sh`, `scripts/package-macos.sh`, `scripts/package-windows.ps1`, `scripts/install-linux.sh`)**:
  - Extended `bundled_assets_are_complete_and_licensed` to assert `assets/models/chess_piece_cnn_v1.lvis` and `assets/models/LICENSE` are present and non-empty, and added `vision_model_and_license_resolve_across_linux_macos_and_windows_package_layouts` testing portable, macOS `.app`, Unix prefix, XDG, and `LUFT_ASSETS_DIR` resolution.
  - Added fail-fast staged-model and licence checks across all three platform packaging scripts and `install-linux.sh`; normalized `assets/models/` file permissions (`755`/`644`) and verified Linux tarball packaging + `install.sh` install/uninstall end to end.
- **Cross-platform CI fixes (`crates/app/src/main.rs`, `crates/app/src/themes.rs`, `crates/engine/src/process.rs`)**:
  - Updated `menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state` to use `SlintKey::Meta` on macOS (`Cmd`) and `SlintKey::Control` elsewhere.
  - Fixed Windows `unused_mut` warning in `platform_asset_data_dirs` and added missing `#[cfg(unix)]` guards on `io_logging_captures_raw_traffic_only_when_enabled` and `use crate::parse::Info;` in `crates/engine/src/process.rs`.
- **End-to-end headless test (`crates/app/src/main.rs`)**:
  - Added `end_to_end_clipboard_bitmap_through_real_vision_worker_to_board_editor_and_load_analyze` wiring a mock clipboard RGBA bitmap (`cluttered_fullscreen_green.png`) through the real off-thread `VisionWorker` and bundled `.lvis` weights into `BoardEditorWindow` -> `Load & Analyze` (verifying `position fen` + `go`), plus real `BoardNotFound` -> crop overlay and editor `Ctrl+V` (`book_diagram_hatched.png`) -> `Load Position` (pausing analysis).
- **Release benchmarks (`crates/vision/tests/postprocessing.rs`) & docs (`README.md`)**:
  - Added `benchmark_full_three_stage_recognition_latency` (`#[ignore]`): model load **3.19 ms**, full 3-stage mean **101.5 ms** (85–112 ms across all 5 fixtures, well under 250 ms target); startup benchmark unchanged at **6.68 ms** / **29.9 MiB RSS** (lazy worker/model load).
  - Updated `README.md` with Image-to-FEN review details (`?`/`!` highlights, **Rotate 180°**, **Adjust Crop**, Board Editor `Ctrl+V` image paste, and ~100 ms end-to-end timing).

## Next
- Wait for user visual verification across Lichess, Chess.com, book diagrams, and full-screen screenshots and M12 Milestone Gate sign-off before planning next work or cutting a release.

## Open issues and gotchas
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision, 3D physical-board homography, scoresheet text OCR.

## How to run
- `./scripts/check.sh`
- `cargo test -p luft-vision --release -- --ignored --nocapture`
- `cargo run --release`
