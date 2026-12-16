# Handoff: 2026-12-16, after Step 0

## State
- Milestone: M0 Bootstrap and spikes (0/4 tasks done)
- Last commit: Step 0 project docs (parent `00f3f3a first commit`)
- Build and tests: not yet scaffolded (no Cargo workspace yet)

## Done this session
- Created `AGENTS.md` with workflow rules, code/testing guardrails, size limits, and initial decisions log.
- Created `ROADMAP.md` splitting M0–M9 into single-session tasks (`M0.1`–`M9.4`), flagging proposed refinements, and preserving the product/technical reference.
- Confirmed Antigravity natively loads `AGENTS.md`, so no extra stub instruction file was needed.

## Next
- Task: M0.1 Initialise Cargo workspace (`core`, `engine`, `app`), `LICENSE`, `.gitignore`, asset/fixture placeholders, and check script
- First step: Once the user confirms the licence and roadmap refinements, create root `Cargo.toml`, `LICENSE`, `crates/core/Cargo.toml`, `crates/engine/Cargo.toml`, `crates/app/Cargo.toml`, and `scripts/check.sh`.

## Open issues and gotchas
- None yet; code scaffolding is paused pending user sign-off on Step 0 decisions.

## Waiting on the user
- Licence choice (blocks M0.1): GPL-3.0 with `shakmaty` + `pgn-reader` (default, allows porting Nibbler code) / MIT or Apache-2.0 with Slint royalty-free + `cozy-chess` + custom SAN/PGN.
- Roadmap refinements in `ROADMAP.md`: defer optional eval graph `M7.4` post-v1? Keep minimal TOML config in `M3.1` and read-only Shortcuts tab in `M5.2`?
- Local engines for M0.4 spike: confirm whether Stockfish and Lc0 (+ weights) are installed locally on this Linux machine.
- Debug Slint MCP feature (`dev-mcp`): enable in debug builds during M0.2 for automated UI inspection?
- UX/API notes (can confirm now or later): multi-game PGN `Ctrl+S` save semantics (full collection vs current game), and Chess.com `User-Agent` contact string (needed by M8).

## How to run
- (Available after M0.1) `cargo run -p app`
- (Available after M0.1) `cargo test --workspace`
