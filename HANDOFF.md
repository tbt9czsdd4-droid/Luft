# Handoff: 2026-12-19, after M13.4 (M13 complete)

## State
- Milestone: **M13: Fast Piece Move Animations** — **complete** (`M13.1`–`M13.4`).
- Release baseline: **v0.1.7** (local commit for `M13.4` sits on top of `v0.1.7`; not yet released/installed).
- Build and tests: green (`./scripts/check.sh` passes across `luft`, `luft-core`, `luft-engine`, and `luft-vision`).

## What landed in M13
- **M13.1:** Pure-Rust single-ply transition planner & ease-out animation controller in [crates/app/src/animation.rs](file:///home/patrick/projects/Luft/crates/app/src/animation.rs) (normal moves, captures, en passant, promotions forward/back, Standard + Chess960 castling with up to 2 sprites, rook under king, snap on multi-ply/sibling/deleted transitions) and `project_squares` landing-square hiding in [crates/app/src/board.rs](file:///home/patrick/projects/Luft/crates/app/src/board.rs).
- **M13.2:** Zero-idle-overhead 2-sprite scalar overlay in [crates/app/ui/main.slint](file:///home/patrick/projects/Luft/crates/app/ui/main.slint) (Layer 3.5: above static pieces, beneath drawings/arrows) driven by an on-demand 8 ms `slint::Timer` in [crates/app/src/main.rs](file:///home/patrick/projects/Luft/crates/app/src/main.rs) that stops immediately at rest, never rebuilds the 64-square model mid-flight, unhides only the 1–2 landing squares on finish, preempts cleanly under rapid scrolling/key repeat, and snaps/cancels on drag-drop, drag start, flip, hover preview, promotion picker, `Shift+Left`/`Right`, multi-ply jumps, and `GameReplaced`.
- **M13.3:** Added `MoveAnimation` (`off` = 0 ms, `fast` = 70 ms, `normal` = 100 ms default, `smooth` = 150 ms) in [crates/app/src/config.rs](file:///home/patrick/projects/Luft/crates/app/src/config.rs) with backward-compatible `[board].move_animation` persistence via `patch_config_file`, wired through `AppState` and `PreferenceUpdate::MoveAnimation` into a compact live selector in **Preferences → Board & Pieces** ([crates/app/ui/preferences.slint](file:///home/patrick/projects/Luft/crates/app/ui/preferences.slint)).
- **M13.4:** Enabled the same single-ply glide animations while live-following Whole-Game Analysis in [crates/app/src/main.rs](file:///home/patrick/projects/Luft/crates/app/src/main.rs) (`process_batch_events` reconciles once per drain batch after event folding, and `on_batch_follow_toggled` uses `AnimateSinglePly`), animating single-ply forward/backward batch steps (including castling and live preemption) while snapping cleanly on multi-ply jumps, batched multi-step drains, active hover previews, pruned-variation fallbacks, or `MoveAnimation::Off`. Covered by `headless_batch_analysis_follow_animates_single_ply_and_snaps_jumps`.

## Next
- Wait for user visual verification of M13.4 (live board following during Whole-Game Analysis in both backwards and forwards directions) and milestone/release decision (optional local reinstall / `v0.1.8` release or next milestone).

## Open issues and gotchas
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision, 3D physical-board homography, scoresheet text OCR.

## How to run
- `./scripts/check.sh`
- `cargo run --release`
