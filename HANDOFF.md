# Handoff: 2026-12-22, M18 complete, v0.1.12

## State
- Milestone: **M18: Everyday Comfort**, complete and reviewed by the user. No later milestone is planned in `ROADMAP.md`.
- Release: **v0.1.12** (M18), tagged once CI is green on all three systems; check with `gh release view v0.1.12`.
- Build and tests: green. **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## What landed in M18.8
- `crates/app/src/engine_setup.rs`: background search (`EngineFinder`) and `SuggestedSettings`; `controller/engine_setup.rs`: banner offer, Preferences card, suggestion row; `PreferenceUpdate::AddFoundEngine`.
- Placement, wording, and suggested values are the user's choices; see `DECISIONS.md`.

## Verification
- `fmt`, `clippy`, and all tests pass.
- The real binary, run headlessly with an empty config, was checked by screenshot: Stockfish offer, `Space`, click, running analysis; two engines through the Preferences card; suggested values applied to a manually added engine; a PGN argument without an engine.
- The user confirmed all visual checks of M18, including the engine offer in a real window.
- **Not tried by hand:** the Windows and macOS parts (install folders, memory size); only CI compiles them and runs the offline tests there.

## Next
- Plan the next milestone with the user.

## Open issues and gotchas
- For UI checks without a compositor: build with `--features dev-mcp`, then run with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>` and a temporary `LUFT_CONFIG`; the MCP tool `take_screenshot` works there.
- Tests must not search the real computer: `UiController::with_sinks` uses `NoEngineFinder`; script one with `with_engine_finder`.
- Flaky under load, both in `crates/engine` `process::tests`: `handshake_sends_advertised_options_and_flushes_queued_commands` and `probe_engine_discovers_options_and_relaunches_lc0_with_show_hidden`. The mock's stderr arrives on a separate reader thread and can be missed. Run the engine tests alone. The probe case may also drop the stderr text from a real error message; worth a small fix.
- GitHub's macOS runners can be out of capacity: a CI job that ends as `cancelled` after 15 minutes without starting is not a test failure; rerun it.
- Release builds are slow (fat LTO). For quick local ones, set `CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.
- Deferred post-v1 ideas: Polyglot `.bin` book explorer, M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR, file drop once Slint supports it.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo run --release -- tests/fixtures/lichess_study.pgn`
