# Handoff: 2026-12-21, version 0.1.11 bumped, M17.6 package confirmation running

## State
- Milestone: **M17: Safe & Instant**, `M17.1`-`M17.5` complete. `M17.6` is implemented, but stays unticked until the macOS and Windows packages are confirmed. **M18: Everyday Comfort** follows after the milestone gate.
- Latest published release: **v0.1.10** (M16 complete). M17 is on `main` as version **0.1.11**, not yet tagged or published.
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
1. Check the hand-started Release workflow run on `main` (`gh run list --workflow release.yml`). It packages all three platforms without publishing. When it is green, tick `M17.6`.
2. **User decision:** publish by pushing the annotated tag `v0.1.11`, as for earlier releases.
3. Then **M18.1**, once the user has approved starting M18. The user confirmed the M17 visual checks (including M17.4 and the new release build) on 2026-12-21.

## Open issues and gotchas
- Flaky under load: `process::tests::handshake_sends_advertised_options_and_flushes_queued_commands` (engine) can miss the mock's stderr banner, which arrives on a separate reader thread.
- Deferred post-v1 ideas: Polyglot `.bin` book explorer, M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo test --release -p luft --bin luft live_engine_latency -- --ignored --nocapture`
- `cargo run --release`
