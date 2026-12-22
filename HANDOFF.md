# Handoff: 2026-12-22, M18.3 and optional unsaved prompt complete

## State
- Milestone: **M18: Everyday Comfort**, `M18.1`-`M18.3` done, `M18.4` next.
- Latest release: **v0.1.11** (M17). Everything since is committed locally, not pushed.
- Build and tests: green. **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## What landed in M18.3
- `ui/main.slint`: `panel-divider` (drag, double-click reset) sets `custom-panel-width` (0 = automatic); `panel-width` clamps it to 260 px and a board of about 320 px.
- `[window].panel_width` in `config.rs`, saved through the existing debounced window geometry path (`controller/window.rs`) and restored in `apply_saved_window_geometry`.
- Engine lines show 12-40 moves depending on the panel width (`on_side_panel_resized` in `controller/analysis_view.rs`).

## Extra change (user request, outside the milestone)
- `[general].confirm_unsaved` (default `false`, Preferences -> General): closing no longer asks about unsaved changes unless turned on. When off, closing still waits for a running save. Details in `DECISIONS.md`.

## Verification
- `fmt`, `clippy`, and all 420 tests pass, including new headless tests for the divider and for closing with and without the prompt.
- User confirmed the visual checks in the real app on 2026-12-22 (divider hover, drag, restore, reset, longer lines). The new toggle in Preferences has not been checked visually yet.

## Next
- **M18.4** (players, result, clocks). No open blockers; the user confirmed on 2026-12-22:
  - **Placement:** one slim line above the board and one below, each with name, rating, and clock at the displayed node (`[%clk]`), swapping when the board flips. The result sits next to each name. The lines take board height only when the game has player data; otherwise they are hidden.
  - **Setting:** `[general].show_players`, default `true`, with a toggle in Preferences.
  - **View menu label:** "Show Players & Clocks".
- Record these in `DECISIONS.md` as **(user)** when M18.4 lands.

## Open issues and gotchas
- Flaky under load, both in `crates/engine` `process::tests`: `handshake_sends_advertised_options_and_flushes_queued_commands` and `probe_engine_discovers_options_and_relaunches_lc0_with_show_hidden`. The mock's stderr arrives on a separate reader thread and can be missed. Run the engine tests alone. The probe case may also drop the stderr text from a real error message; worth a small fix.
- GitHub's macOS runners can be out of capacity: a CI job that ends as `cancelled` after 15 minutes without starting is not a test failure; rerun it.
- Release builds are slow (fat LTO). For quick local ones, set `CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.
- Deferred post-v1 ideas: Polyglot `.bin` book explorer, M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo test --release -p luft --bin luft live_engine_latency -- --ignored --nocapture`
- `cargo run --release`
