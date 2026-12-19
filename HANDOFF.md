# Handoff: 2026-12-19, after M13.1

## State
- Milestone: **M13: Fast Piece Move Animations** — **M13.1** complete; **M13.2** and **M13.3** remaining.
- Release baseline: **v0.1.6** (M12 complete, installed locally to `~/.local`).
- Build and tests: green (`./scripts/check.sh` passes across `luft`, `luft-core`, `luft-engine`, and `luft-vision`).

## What landed in M13.1
- Added headless pure-Rust [crates/app/src/animation.rs](file:///home/patrick/projects/Luft/crates/app/src/animation.rs) (re-exported from `crates/app/src/lib.rs`) with zero heap allocations per move (`MAX_ANIMATED_PIECES = 2`, `DEFAULT_MOVE_ANIMATION_DURATION = 100 ms`):
  - `plan_node_transition(tree, prev_node, next_node)` detects direct 1-ply forward/backward edges (normal moves, captures, en passant, forward/backward promotions with zero pop, Standard + Chess960 castling including swaps and stationary king/rook, rook painted under king) and returns `None` for multi-ply jumps, sibling variation switches, and deleted nodes.
  - `BoardAnimationState` provides `sync_transition(...)` (`AnimationPolicy::AnimateSinglePly` vs `Snap`), `advance(now)` (`Idle`/`InFlight`/`Finished`), `ease_out_cubic`, instant preemption/cancellation, `hides_square`, and flip-aware `sprites(flipped)` in board-grid coordinates (`0.0..=7.0`).
- Extended `project_squares` in `crates/app/src/board.rs` to accept `animation: Option<&BoardAnimationState>` and hide only the 1–2 landing squares during flight while ignoring real-board animation hiding during hover previews (`main.rs` passes `None` until M13.2).
- Added 8 unit tests covering normal/capture/EP/promotion forward+back, Standard+Chess960 castling, multi-ply/sibling/deleted snap, ease-out interpolation, preemption, flip projection, and `project_squares` hiding.

## Next
- **M13.2:** Zero-idle-overhead Slint 2-sprite overlay & rapid-navigation wiring (`crates/app/ui/main.slint`, `crates/app/src/main.rs`).
  - Render at most 2 transient piece `Image` sprites above static pieces and beneath user drawings/engine arrows, updated purely via scalar `col`/`row` on an on-demand timer that runs only while `BoardAnimationState::is_active()` and stops immediately on `Finished`/`Cancelled` (never rebuilding the 64-square model mid-flight; only update the 1–2 landing squares on start/finish).
  - Wire 1-ply transitions across keyboard, scroll wheel, move-list click, click-click, arrow-click, and `F1`–`F4`, snapping on drag-and-drop (`was_dragging`), board flip, hover preview, promotion picker, and `GameReplaced`.
  - Visually verify smoothness and rapid-scrolling feel with the user.

## Open issues and gotchas
- In **M13.3**, confirm `[board].move_animation` preset options/durations with the user before persisting to `config.toml`.
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision, 3D physical-board homography, scoresheet text OCR.

## How to run
- `./scripts/check.sh`
- `cargo run --release`
