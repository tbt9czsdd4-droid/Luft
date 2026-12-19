# Handoff: 2026-12-19, after Release v0.1.6 (M12 complete)

## State
- Release: **v0.1.6** tagged and pushed (GitHub Actions release workflow builds Linux, macOS, and Windows archives with bundled `assets/models/chess_piece_cnn_v1.lvis` + `LICENSE`); installed locally to `~/.local`.
- Milestone: **M12: Image-to-FEN Smart Paste (Board Vision)** — **M12.1–M12.7** complete and visually verified by user (including Fast image paste and marker-occluded editor fallback).
- Build and tests: green (`./scripts/check.sh` passes across `luft`, `luft-core`, `luft-engine`, and `luft-vision`).

## What shipped in v0.1.6
- **Board Editor vision review (M12.6):** low-confidence (`?`) and auto-repaired (`!`) square highlights clearing on manual edit, detected-board thumbnail + orientation/confidence card, one-click **Rotate 180°** (distinct from visual flip `F`), interactive **Adjust Crop** fallback (`BoardNotFound` or manual refine, `Enter`/`Esc`), and `Ctrl+V` image paste inside Board Editor.
- **Fast image paste preference (`[general].fast_image_paste`, default `false`):** toggle in **Preferences → General**; when on, high-confidence pasted images (`RecognitionResult::is_high_confidence()`, decoupled from Stage 1's structural heuristic score) load straight onto the main board preserving orientation and engine state, while uncertain or occluded positions fall back to Board Editor.
- **Packaging, benchmarks & CI fixes (M12.7):** cross-platform `assets/models/` + `LICENSE` assertions in tests and packaging scripts, macOS `Cmd` shortcut test fix, Windows Clippy/test `#[cfg(unix)]` fixes, end-to-end real-`VisionWorker` headless tests, release benchmarks (3.19 ms lazy load, 101.5 ms mean 3-stage recognition, 6.68 ms startup), and updated `README.md`.

## Next
- Confirm GitHub Actions CI and `v0.1.6` Release workflow succeed, then plan any post-M12 features with the user.

## Open issues and gotchas
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision, 3D physical-board homography, scoresheet text OCR.

## How to run
- `./scripts/check.sh`
- `cargo test -p luft-vision --release -- --ignored --nocapture`
- `cargo run --release`
