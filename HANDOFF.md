# Handoff: 2026-12-22, M18.6 complete

## State
- Milestone: **M18: Everyday Comfort**, `M18.1`-`M18.6` done, `M18.7` next.
- Latest release: **v0.1.11** (M17). Everything since is committed locally, not pushed.
- Build and tests: green. **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## What landed in M18.6
- `Action::NextGame` / `PrevGame` (`Ctrl+Right` / `Ctrl+Left`, remappable), Navigate menu entries, cheat sheet, README and ROADMAP shortcut tables.
- Game picker filter: `crates/app/src/game_picker.rs` (matching and selection), `controller/import.rs` (sync), `ui/main.slint` (field, key handling, scrolling with `ensure-row-visible`). Rules are in `DECISIONS.md`.

## Verification
- `fmt`, `clippy`, and all tests pass, including a headless test that types into the filter and steps through games by keyboard.
- `perf_stress_benchmark` on 1,000 games: picker opens in 2 ms, filtering under 0.3 ms, drawing about 5 ms.
- Rendered frames of the picker and cheat sheet were inspected. **The user has not yet checked it in the real app:** run `cargo run --release`, open a PGN with several games, type part of a name, use `Up`/`Down` and `Enter`, then `Ctrl+Right` / `Ctrl+Left` on the board. The same keys in the comment field must only move the text cursor.

## Next
- **M18.7** (open PGNs from outside the app). Nothing is blocking. The path argument should go through `FileIoWorker`, so loading stays off the UI thread and errors use the existing banner.

## Open issues and gotchas
- Flaky under load, both in `crates/engine` `process::tests`: `handshake_sends_advertised_options_and_flushes_queued_commands` and `probe_engine_discovers_options_and_relaunches_lc0_with_show_hidden`. The mock's stderr arrives on a separate reader thread and can be missed. Run the engine tests alone. The probe case may also drop the stderr text from a real error message; worth a small fix.
- GitHub's macOS runners can be out of capacity: a CI job that ends as `cancelled` after 15 minutes without starting is not a test failure; rerun it.
- Release builds are slow (fat LTO). For quick local ones, set `CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.
- Deferred post-v1 ideas: Polyglot `.bin` book explorer, M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo test --release -p luft --bin luft live_engine_latency -- --ignored --nocapture`
- `cargo run --release`
