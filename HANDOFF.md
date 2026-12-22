# Handoff: 2026-12-22, M18.4 complete

## State
- Milestone: **M18: Everyday Comfort**, `M18.1`-`M18.4` done, `M18.5` next.
- Latest release: **v0.1.11** (M17). Everything since is committed locally, not pushed.
- Build and tests: green. **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.
- `ui/main.slint` has an uncommitted About dialog edit (footer 32 px, no Close button) that predates M18.4. It is the user's: keep it out of task commits unless they say otherwise.

## What landed in M18.4
- `crates/app/src/players.rs`: `project_player_lines` (name, rating, score, clock per side; `None` when hidden), with unit tests.
- `ui/main.slint`: `PlayerStrip` above and below the board, `player-strip-height` in the board size calculation; synced in `sync_board_only` (`controller/board.rs`).
- `[general].show_players` (default `true`): Preferences -> General and View -> "Show Players & Clocks", saved from both. Details in `DECISIONS.md`.

## Verification
- `fmt`, `clippy`, and all 419 tests pass, including a new headless test for flip, clocks, board size, both toggles, and undo of a replaced game.
- Layout inspected in offscreen renders (1020x700 and 640x420, outside coordinates, very long name). Not yet checked by the user in the real app:
  - `cargo run --release`, open `tests/fixtures/lichess_game.pgn`, step with `Right`, flip with `F`, toggle in the View menu and in Preferences, restart to see it remembered, `Ctrl+N` to see the lines disappear.
  - The "Ask about unsaved changes" toggle in Preferences.

## Next
- **M18.5** (jump to next/previous mistake). **Open user decision:** the default shortcuts. Proposal: `M` next, `Shift+M` previous (both free), Navigate menu entries "Next Mistake" / "Previous Mistake".

## Open issues and gotchas
- Flaky under load, both in `crates/engine` `process::tests`: `handshake_sends_advertised_options_and_flushes_queued_commands` and `probe_engine_discovers_options_and_relaunches_lc0_with_show_hidden`. The mock's stderr arrives on a separate reader thread and can be missed. Run the engine tests alone. The probe case may also drop the stderr text from a real error message; worth a small fix.
- GitHub's macOS runners can be out of capacity: a CI job that ends as `cancelled` after 15 minutes without starting is not a test failure; rerun it.
- Release builds are slow (fat LTO). For quick local ones, set `CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.
- Deferred post-v1 ideas: Polyglot `.bin` book explorer, M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo test --release -p luft --bin luft live_engine_latency -- --ignored --nocapture`
- `cargo run --release`
