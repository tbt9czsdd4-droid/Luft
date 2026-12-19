# Handoff: 2026-12-19, after M12.7 + Fast Image Paste

## State
- Milestone: **M12: Image-to-FEN Smart Paste (Board Vision)** — **M12.1–M12.7** visually verified by user, plus user-requested **Fast image paste** preference toggle landed.
- Build and tests: green (`./scripts/check.sh` passes across `luft`, `luft-core`, `luft-engine`, and `luft-vision`).

## What landed most recently
- **Fast image paste preference (`[general].fast_image_paste`, default `false`)**:
  - Added `FAST_PASTE_MIN_OVERALL_CONFIDENCE` (`0.90`) and `RecognitionResult::is_high_confidence()` in `crates/vision/src/postprocess.rs` (requires legal draft, zero low-confidence/repaired squares, unambiguous orientation, and overall confidence `>= 0.90`).
  - Added `[general].fast_image_paste` in `crates/app/src/config.rs` with live in-place TOML patching (`set_fast_image_paste`), `PreferenceUpdate::FastImagePaste`, and a **Fast image paste** toggle row in **Preferences → General** (`crates/app/ui/preferences.slint`).
  - Updated `Action::ImageRecognitionCompleted` (`allow_fast_paste: !from_editor`) in `crates/app/src/state.rs` and `crates/app/src/main.rs`: when enabled and high-confidence (and pasted from the main window), loads the recognized position directly onto the main board preserving orientation and current analysis state; otherwise falls back to the Board Editor for review. Editor-originated pastes/crops always stay in the Board Editor.
  - Added unit tests across `luft-vision`, `config`, `state`, and headless Slint integration tests in `crates/app/src/main.rs`, and documented the toggle in `README.md`.

## Next
- Wait for user visual verification of **Fast image paste** and decision on next milestone or release tag.

## Open issues and gotchas
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision, 3D physical-board homography, scoresheet text OCR.

## How to run
- `./scripts/check.sh`
- `cargo test -p luft-vision --release -- --ignored --nocapture`
- `cargo run --release`
