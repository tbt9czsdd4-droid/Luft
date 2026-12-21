# Handoff: 2026-12-22, M17 complete, release 0.1.11

## State
- Milestone: **M17: Safe & Instant** complete (`M17.1`-`M17.6`). Next is **M18: Everyday Comfort**.
- Release baseline: **v0.1.11** (M17 complete). The tag is pushed once CI is green on this commit; confirm with `gh release list`.
- Build and tests: green. **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## What landed in M17.6
- **`Cargo.toml`** `[profile.release]`: `strip = true`, `lto = "fat"`, `codegen-units = 1`. Scripts and workflows are unchanged.
- Linux binary 59.5 MB -> 36.2 MB (43.4 MB with the old packaging strip); clean build 76 s -> 174 s; `perf_stress_benchmark` practically level. Details in `DECISIONS.md`.
- Release builds are now slow. For quick local ones, set `CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.

## Verification
- `package-linux.sh` with the workflow's `TARGET`: archive built, extracted, and installed into a scratch prefix.
- Release workflow started by hand on `main` (2026-12-21): Linux, macOS arm64, and Windows packages all built. The macOS and Windows binaries were not launched.
- User confirmed the M17 visual checks (including M17.4) on 2026-12-21.
- Gate measurements with the new profile (`live_engine_latency`, Stockfish, 3 threads): first arrow 0.42 ms median; warm 40-ply batch 4.1 s; 0 idle wakeups. The data-loss and revisited-node conditions are covered by the passing M17.1-M17.3 and M17.5 tests.

## Next
- **M18.1** (split `main.rs`, part 1: tests and `wire_*` functions into modules, pure code moves). Start it once the user gives the go for M18. No open blockers.

## Open issues and gotchas
- GitHub's macOS runners can be out of capacity: a CI job that ends as `cancelled` after 15 minutes without starting is not a test failure; rerun it.
- Flaky under load: `process::tests::handshake_sends_advertised_options_and_flushes_queued_commands` (engine) can miss the mock's stderr banner, which arrives on a separate reader thread.
- Deferred post-v1 ideas: Polyglot `.bin` book explorer, M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo test --release -p luft --bin luft live_engine_latency -- --ignored --nocapture`
- `cargo run --release`
