# Handoff: 2026-12-22, M18.5 complete

## State
- Milestone: **M18: Everyday Comfort**, `M18.1`-`M18.5` done, `M18.6` next.
- Latest release: **v0.1.11** (M17). Everything since is committed locally, not pushed.
- Build and tests: green. **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.
- `ui/main.slint` has an uncommitted About dialog edit (footer 32 px, no Close button) that predates M18.4. It is the user's: keep it out of task commits unless they say otherwise.

## What landed in M18.5
- `Action::NextMistake` / `PrevMistake` (`M` / `Shift+M`, remappable), Navigate menu entries, cheat sheet, README, and ROADMAP shortcut tables.
- `AppState::step_to_mistake` (`state.rs`) and `Nag::is_mistake` (`crates/core`). Rules for variations and the status notes are in `DECISIONS.md`.

## Verification
- `fmt`, `clippy`, and all tests pass, including state tests and a headless keyboard/menu test. Not yet checked by the user in the real app:
  - `cargo run --release`, open a game, mark a few moves with `Alt+2`, `Alt+4`, `Alt+6` (or run `Ctrl+Shift+A`), then `Shift+Left`, `M` repeatedly, `Shift+M` back. After the last mistake a note appears and disappears on the next jump. Also try from inside a variation and from the Navigate menu.
  - From M18.4: player lines (`tests/fixtures/lichess_game.pgn`, step with `Right`, flip with `F`, toggle in the View menu and Preferences, restart), and the "Ask about unsaved changes" toggle.

## Next
- **M18.6** (faster multi-game files). **Open user decision:** default shortcuts for next/previous game. Proposal: `Ctrl+Right` next, `Ctrl+Left` previous; check that both are free and not taken by text editing. The filter field sits at the top of the game picker, focused when it opens, `Up`/`Down` select and `Enter` opens.

## Open issues and gotchas
- Flaky under load, both in `crates/engine` `process::tests`: `handshake_sends_advertised_options_and_flushes_queued_commands` and `probe_engine_discovers_options_and_relaunches_lc0_with_show_hidden`. The mock's stderr arrives on a separate reader thread and can be missed. Run the engine tests alone. The probe case may also drop the stderr text from a real error message; worth a small fix.
- GitHub's macOS runners can be out of capacity: a CI job that ends as `cancelled` after 15 minutes without starting is not a test failure; rerun it.
- Release builds are slow (fat LTO). For quick local ones, set `CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.
- Deferred post-v1 ideas: Polyglot `.bin` book explorer, M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo test --release -p luft --bin luft live_engine_latency -- --ignored --nocapture`
- `cargo run --release`
