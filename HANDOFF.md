# Handoff: 2026-12-21, M17.6 implemented (leaner release profile), CI confirmation open

## State
- Milestone: **M17: Safe & Instant**, `M17.1`-`M17.5` complete. `M17.6` is implemented, but stays unticked until the macOS and Windows packages are confirmed. **M18: Everyday Comfort** follows after the milestone gate.
- Release baseline: **v0.1.10** (M16 complete). M17 is pushed to `main` and installed in `~/.local`, but not released.
- Build and tests: green. **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## What landed in M17.6
- **`Cargo.toml`** `[profile.release]`: `strip = true`, `lto = "fat"`, `codegen-units = 1`. Scripts and workflows are unchanged.
- Linux binary 59.5 MB -> 36.2 MB (43.4 MB with the old packaging strip); clean build 76 s -> 174 s; `perf_stress_benchmark` practically level. Details in `DECISIONS.md`.
- Release builds are now slow. For quick local ones, set `CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`.

## Verification
- `package-linux.sh` with the workflow's `TARGET`: archive built, extracted, and installed into a scratch prefix.
- `package-macos.sh`: only its strip, staging, and zip steps were dry-run on Linux with a Linux binary (no `codesign`, no `ditto`).
- `package-windows.ps1`: **not run** (no PowerShell here).
- Gate measurements with the new profile (`live_engine_latency`, Stockfish, 3 threads): first arrow 0.42 ms median; warm 40-ply batch 4.1 s; 0 idle wakeups. The data-loss and revisited-node conditions are covered by the passing M17.1-M17.3 and M17.5 tests.

## Next
1. **User decision:** start the Release workflow by hand (`workflow_dispatch` packages all three platforms without publishing a release). When it is green, tick `M17.6`.
2. **User checks:** the M17.4 manual check (navigation feel, whole-game analysis with Follow), and a short look at the new release build.
3. Then the user's M17 review, and only after that **M18.1**.

## Open issues and gotchas
- Flaky under load: `process::tests::handshake_sends_advertised_options_and_flushes_queued_commands` (engine) can miss the mock's stderr banner, which arrives on a separate reader thread.
- Deferred post-v1 ideas: Polyglot `.bin` book explorer, M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo test --release -p luft --bin luft live_engine_latency -- --ignored --nocapture`
- `cargo run --release`
