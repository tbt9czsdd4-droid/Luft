# Handoff: 2026-12-22, M18.1 complete

## State
- Milestone: **M18: Everyday Comfort**, `M18.1` done, `M18.2` next.
- Latest release: **v0.1.11** (M17). M18.1 is committed locally, not pushed.
- Build and tests: green. **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## What landed in M18.1
- `crates/app/src/main.rs`: 19,680 -> about 7,000 lines, pure code moves.
- **`src/wiring/`**: `wire_*` functions, one file per window (`main_window`, `preferences`, `engine_log`, `board_editor`), re-exported from `mod.rs`. The non-`_borrowed` variants are test-only.
- **`src/tests/`**: the binary's tests, one file per feature. Shared fakes (`RecordingClipboard`, `RecordingLink`, ...) and `init_headless_slint_platform` are in `mod.rs`; ignored benchmarks are in `perf.rs`. Put new UI tests in the matching file.
- Test paths gained a module level (`tests::engine::...`); filtering by test name works as before.

## Verification
- A script compared every moved item with the old `main.rs`: token-identical apart from imports, `pub(crate)`, and `include_str!` paths.
- `fmt` and `clippy` clean; the same 417 tests with the same outcomes as before the split.
- No UI change, so no manual check is needed. The app itself was not launched, and the ignored benchmarks were compiled but not run.

## Next
- **M18.2** (split `main.rs`, part 2): move the `UiController` method groups (engine/batch, preferences, Board Editor/vision, board/move-list sync, import/file I/O) into modules, leaving startup and shared types. Suggested: `src/controller/`, with several `impl UiController` blocks; methods called across modules need `pub(crate)`. The asset, key, and UCI-option helpers still in `main.rs` should move too. No open blockers.
- From M18.3 on, confirm new shortcuts, config keys, and visual placement with the user before implementing.

## Open issues and gotchas
- GitHub's macOS runners can be out of capacity: a CI job that ends as `cancelled` after 15 minutes without starting is not a test failure; rerun it.
- Flaky under load: `process::tests::handshake_sends_advertised_options_and_flushes_queued_commands` (engine) can miss the mock's stderr banner, which arrives on a separate reader thread.
- Release builds are slow (fat LTO). For quick local ones, set `CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.
- Deferred post-v1 ideas: Polyglot `.bin` book explorer, M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo test --release -p luft --bin luft live_engine_latency -- --ignored --nocapture`
- `cargo run --release`
