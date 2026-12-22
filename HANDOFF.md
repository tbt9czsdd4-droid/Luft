# Handoff: 2026-12-22, M18.8 complete, M18 at the milestone gate

## State
- Milestone: **M18: Everyday Comfort**, all tasks done. **Waiting for the user's review** (milestone gate); no later milestone is planned in `ROADMAP.md`.
- Latest release: **v0.1.11** (M17). Everything since is committed locally, not pushed.
- Build and tests: green. **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## What landed in M18.8
- `crates/app/src/engine_setup.rs`: background search (`EngineFinder`) and `SuggestedSettings`; `controller/engine_setup.rs`: banner offer, Preferences card, suggestion row; `PreferenceUpdate::AddFoundEngine`.
- Placement, wording, and suggested values are the user's choices; see `DECISIONS.md`.

## Verification
- `fmt`, `clippy`, and all tests pass.
- The real binary, run headlessly with an empty config, was checked by screenshot: Stockfish offer, `Space`, click, running analysis; two engines through the Preferences card; suggested values applied to a manually added engine; a PGN argument without an engine.
- The user confirmed the visual checks of the earlier M18 tasks, including opening a PGN from the file manager.
- **Open, for the user:** see the offer in a real window: `LUFT_CONFIG=$(mktemp -d)/config.toml cargo run --release`.
- **Not tested, not even compiled here:** the Windows and macOS parts (install folders, memory size). CI must build them before a release.

## Next
- User review of M18, then decide: release v0.1.12 (needs an explicit push), or plan the next milestone.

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
