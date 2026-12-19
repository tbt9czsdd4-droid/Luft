# Handoff: 2026-12-19, after M13.2

## State
- Milestone: **M13: Fast Piece Move Animations** — **M13.1** and **M13.2** complete; **M13.3** remaining (final task before M13 milestone gate).
- Release baseline: **v0.1.6** (M12 complete, installed locally to `~/.local`).
- Build and tests: green (`./scripts/check.sh` passes across `luft`, `luft-core`, `luft-engine`, and `luft-vision`).

## What landed in M13.2
- Added a 2-sprite scalar-driven transient piece overlay (`anim-0-*`, `anim-1-*`) in [crates/app/ui/main.slint](file:///home/patrick/projects/Luft/crates/app/ui/main.slint) painted in Layer 3.5 (above static board pieces, beneath user drawings and engine arrows; slot 0 under slot 1 so castling kings glide above rooks).
- Wired `BoardAnimationState` and an on-demand `slint::Timer` (`BOARD_ANIMATION_TICK_INTERVAL = 8 ms`) in [crates/app/src/main.rs](file:///home/patrick/projects/Luft/crates/app/src/main.rs):
  - Starts the timer strictly while `BoardAnimationState::is_active()` and stops it immediately on `Finished` or cancellation (zero idle overhead at rest).
  - Never rebuilds the 64-square model mid-flight: ticks update only 2–4 scalar floats (`anim-{0,1}-{col,row}`), and `Finished` unhides only the 1–2 landing squares in `squares_model` in place (`O(1)`).
  - Animates 1-ply forward/backward transitions across keyboard (`Left`/`Right`), scroll wheel, adjacent move-list/eval-graph clicks, nav buttons, click-click moves, engine arrowhead clicks, and `F1`–`F4`, with instant preemption under rapid input.
  - Snaps/cancels immediately on drag-and-drop moves (`was_dragging`), drag start, board flip (`F`), analysis line hover preview, promotion picker open/choose, `Shift+Left`/`Shift+Right`, multi-ply/branch/sibling jumps, batch follow-board, piece-set swaps, and `GameReplaced`.
- Added headless Slint integration test `headless_board_move_animations_overlay_preemption_and_snap_rules` in [crates/app/src/main.rs](file:///home/patrick/projects/Luft/crates/app/src/main.rs) verifying idle timer state, mid-flight scalar interpolation, `O(1)` finish unhiding, rapid-scroll preemption, 2-sprite castling, click-click vs drag-drop, drag start cancellation, flip, hover preview, `F1`, arrowhead click, `FirstMove`, and promotion picker.

## Next
- **User decision before M13.3:** Confirm `[board].move_animation` TOML config preset options and durations (e.g., `off` / `fast` ~80 ms / `normal` ~110 ms, or `off` / `fast` ~70 ms / `normal` ~100 ms / `smooth` ~150 ms) and default value before persisting to `config.toml`.
- **M13.3:** Animation preference & TOML persistence (`crates/app`, `ui/preferences.slint`) — backward-compatible `[board].move_animation` via `patch_config_file`, live selector in **Preferences → Board & Pieces**, config round-trip & headless Preferences tests, and visual verification.

## Open issues and gotchas
- Ask the user to visually test M13.2 smoothness and rapid-scrolling feel (`cargo run --release`) alongside confirming M13.3 presets.
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision, 3D physical-board homography, scoresheet text OCR.

## How to run
- `./scripts/check.sh`
- `cargo run --release`
