# Handoff: 2026-12-22, M18.2 complete

## State
- Milestone: **M18: Everyday Comfort**, `M18.1`-`M18.2` done, `M18.3` next.
- Latest release: **v0.1.11** (M17). M18.1 and M18.2 are committed locally, not pushed.
- Build and tests: green. **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## What landed in M18.2
- `crates/app/src/main.rs`: 6,996 -> 614 lines (19,680 before M18): shared types, startup, `main()`.
- **`src/controller/`**: `UiController` methods by area: `mod` (construction, `sync_all`, background polling, effects, `dispatch`), `window`, `menu` (also shortcuts and key translation), `board` (also animations), `move_list` (also opening strip), `analysis_view` (panel, arrows, eval bar and graph), `engine`, `engine_log`, `game_analysis`, `preferences`, `assets`, `board_editor` (also vision), `import` (also paste, file I/O, game picker).
- Visibility rules for new methods are in `DECISIONS.md` (M18.2).

## Verification
- A script compared all 316 items with the previous commit: token-identical apart from imports, visibility, and two doc comments whose links no longer resolved.
- `fmt` and `clippy` clean; the same 417 tests as before M18. Two engine tests failed when all test binaries ran at once (see below); alone, that binary passed 20 of 20 runs.
- No UI change, so no manual check is needed. The app itself was not launched, and the ignored benchmarks were compiled but not run.

## Next
- **M18.3** (resizable side panel). **Ask the user first** about: the `[window]` config key for the width, minimum board and panel sizes, and the divider's look. The panel is in `ui/main.slint`; window persistence is in `controller/window.rs`.

## Open issues and gotchas
- Flaky under load, both in `crates/engine` `process::tests`: `handshake_sends_advertised_options_and_flushes_queued_commands` and `probe_engine_discovers_options_and_relaunches_lc0_with_show_hidden`. The mock's stderr arrives on a separate reader thread and can be missed. Rerun the engine tests alone. The probe case may also drop the stderr text from a real error message; worth a small fix.
- GitHub's macOS runners can be out of capacity: a CI job that ends as `cancelled` after 15 minutes without starting is not a test failure; rerun it.
- Release builds are slow (fat LTO). For quick local ones, set `CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.
- Deferred post-v1 ideas: Polyglot `.bin` book explorer, M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo test --release -p luft --bin luft live_engine_latency -- --ignored --nocapture`
- `cargo run --release`
