# Handoff: 2026-12-22, M18 complete, v0.1.12

## State
- Milestone: **M18: Everyday Comfort**, complete and reviewed by the user. **M19: Learn from Your Games** is planned in `ROADMAP.md` and approved by the user; nothing is implemented yet.
- Release: **v0.1.12** (M18), tagged once CI is green on all three systems; check with `gh release view v0.1.12`.
- Build and tests: green. **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## What landed in M18.8
- `crates/app/src/engine_setup.rs`: background search (`EngineFinder`) and `SuggestedSettings`; `controller/engine_setup.rs`: banner offer, Preferences card, suggestion row; `PreferenceUpdate::AddFoundEngine`.
- Placement, wording, and suggested values are the user's choices; see `DECISIONS.md`.

## Since the release (not yet released)
- `crates/engine/src/process.rs`: an engine's last stderr lines now always reach the crash and probe errors, and the two tests that were flaky under load are fixed; see `DECISIONS.md`.

## Verification
- `fmt`, `clippy`, and all tests pass.
- The real binary, run headlessly with an empty config, was checked by screenshot: Stockfish offer, `Space`, click, running analysis; two engines through the Preferences card; suggested values applied to a manually added engine; a PGN argument without an engine.
- The user confirmed all visual checks of M18, including the engine offer in a real window.
- **Not tried by hand:** the Windows and macOS parts (install folders, memory size); only CI compiles them and runs the offline tests there.

## Next
- **M19.1**: game report calculation. No open user decisions; the choices for M19 are in `DECISIONS.md`.

## Open issues and gotchas
- For UI checks without a compositor: build with `--features dev-mcp`, then run with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>` and a temporary `LUFT_CONFIG`; the MCP tool `take_screenshot` works there.
- Tests must not search the real computer: `UiController::with_sinks` uses `NoEngineFinder`; script one with `with_engine_finder`.
- GitHub's macOS runners can be out of capacity: a CI job that ends as `cancelled` after 15 minutes without starting is not a test failure; rerun it.
- Release builds are slow (fat LTO). For quick local ones, set `CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.
- Deferred post-v1 ideas: Polyglot `.bin` book explorer, M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR, file drop once Slint supports it.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo run --release -- tests/fixtures/lichess_study.pgn`
