# Handoff: 2026-12-16, after M0.1

## State
- Milestone: M0 Bootstrap and spikes (1/4 tasks done)
- Last commit: `M0.1` workspace scaffold (parent `c941e54`)
- Build and tests: green (`./scripts/check.sh` passes)

## Done this session
- Recorded user decisions in `AGENTS.md` and `ROADMAP.md`: GPL-3.0-or-later (`shakmaty` + `pgn-reader` + Slint 1.19.x), required clickable eval graph (`M7.4`), approved `dev-mcp` debug feature, and confirmed roadmap reorderings.
- Scaffolded Cargo workspace (`Cargo.toml`, `crates/core` as `luft-core`, `crates/engine` as `luft-engine`, `crates/app` as `luft`), `clippy.toml`, GPL-3.0 `LICENSE`, `.gitignore`, `assets/` & `tests/fixtures/` placeholders, and `scripts/check.sh`.
- Verified `./scripts/check.sh` passes with zero warnings and 3/3 workspace smoke tests green.

## Next
- Task: M0.2 Build a minimal Slint window displaying a static 8x8 board with one bundled SVG piece set (with its licence file) and optional `dev-mcp` debug feature
- First step: Add `slint` 1.19 and `slint-build` to `crates/app/Cargo.toml` (logging the crate addition in `AGENTS.md`), add a bundled SVG piece set + licence under `assets/pieces/`, and create `crates/app/ui/main.slint` + `crates/app/build.rs`.

## Open issues and gotchas
- `lc0` is installed on this Linux machine but not yet on `PATH` (will locate it during `M0.4`).
- Multi-game PGN save semantics, Chess.com `User-Agent` contact string (M8), and drawing modifier colours (M6) are deferred to their respective milestones (leaning simple and straightforward).

## Waiting on the user
- None for M0.2–M0.3. (Will confirm `lc0` path/weights when starting M0.4.)

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo test --workspace`
