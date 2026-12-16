# AGENTS.md — Working Rules for Luft

## Project summary

Luft is a fast, Nibbler-style desktop chess analysis GUI written in Rust with Slint. It runs one UCI engine (Stockfish-style alpha-beta or Lc0-style MCTS) continuously on the displayed position, renders top moves as board arrows, and works strictly with PGN/FEN files and one TOML config (no database, accounts, or telemetry; network only for explicit link import).

- Milestones, tasks, architecture, engine rules, shortcuts, and references live in `ROADMAP.md`.
- Current session state and the exact next task live in `HANDOFF.md`.
- Use [Nibbler](https://github.com/rooklift/nibbler) (GPL-3.0) as a behavioural reference; port its code only if Luft's licence is GPL-3.0-compatible.

## Session start

1. Read `AGENTS.md`, then `HANDOFF.md`, then the current milestone (and relevant reference sections) in `ROADMAP.md`.
2. Before modifying code, run the workspace build and tests (`cargo test --workspace`, or the check script once M0.1 exists) to confirm a green starting state.
3. If `HANDOFF.md` lists unresolved user blockers for the next task, stop and ask instead of guessing.

## Task loop

One milestone at a time, one task per session, one commit per task.

1. **Pick:** Take the next unchecked `- [ ]` task of the current milestone in `ROADMAP.md`. Never skip ahead or bundle two tasks in one session.
2. **Scope:** Restate the task's goal and acceptance check in 2–3 lines. If it will not fit cleanly in one session, split it in `ROADMAP.md` before coding.
3. **Implement:** Make the smallest clean change that satisfies the task. No drive-by refactors; do not add a crate without logging it in the Decisions log below.
4. **Verify:** Run:
   - `cargo fmt --all -- --check` (run `cargo fmt --all` to format)
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test --workspace`
   For UI tasks, also write down the concrete manual check (what to click or press, and what must happen) and run it (or inspect via Slint's debug MCP server if enabled).
5. **Close:** Tick `- [x]` in `ROADMAP.md`, rewrite `HANDOFF.md` (never append; keep under 500 words via `wc -w HANDOFF.md`), commit as `M<n>.<k>: <summary>`, and end your final reply with a short copy-pasteable one-line prompt (under ~20 words) pointing to `AGENTS.md`, `HANDOFF.md`, and `ROADMAP.md` and naming only the next task ID (or open user decision)—keep all context in `HANDOFF.md`, not the prompt (e.g. `Read AGENTS.md, HANDOFF.md, and ROADMAP.md, then start M0.4.` or `...and decide <topic> with the user before starting M0.4.`).

## Milestone gate

After completing a milestone's final task:

1. Run every check in the milestone's `Done when:` line.
2. Summarise what changed, what was verified, and any open questions or surprises.
3. Stop and wait for the user's review before starting the next milestone.

## Ask or decide

- **Ask the user** before making choices that are costly to undo: licence, core crates, persisted file formats/schemas, and UX conventions (shortcuts, drawing colours, save semantics).
- **Decide yourself** on local implementation details, internal types, and module structure, and record non-obvious choices in the Decisions log.

## Code and architecture rules

- **Crate boundaries:** `crates/core` (chess rules, game tree, PGN/FEN, annotations, `Eval`, classification — no UI, no threads) and `crates/engine` (UCI process, parsers, search state machine, batch runner — no UI) must have zero UI dependencies. `crates/app` owns Slint UI, `AppState`, actions, keymap, config, themes, and link import.
- **Concurrency:** No async runtime. The UI thread owns all state and **never blocks** on engines, disk dialogs, or network I/O. Engines and link imports run on worker threads and communicate via channels; the UI drains engine events on a timer and throttles repaints (~100–200 ms).
- **Single action bus & dumb UI:** Every user command goes through one `Action` enum handled by `AppState::apply`, returning side effects. Keep `.slint` files purely presentational—no game or engine logic in Slint.
- **Stable IDs & 960-ready moves:** Game-tree node IDs stay stable across edits so caches and UI selections remain valid. Keep the move representation Chess960-ready.
- **Errors:** Use `thiserror` in library crates (`core`, `engine`) and `anyhow` in `app`. No `.unwrap()` or `.expect()` outside tests except for documented invariants (`// INVARIANT: ...`). Broken config files fall back to defaults with a warning, never a crash.
- **Engine invariants:** Always send `position startpos|fen <root> moves ...` with full move history. Store scores in White POV inside a unified `Eval` (`cp`/`mate`, bound, optional WDL permille, optional Q, derived expected score `E`). Log raw UCI traffic at `debug` level.

## Testing rules

- Write unit tests for: game-tree edits/navigation, PGN and FEN round trips (including variations, comments, NAGs, `[%...]` tags), UCI and Lc0 `VerboseMoveStats` parsing from recorded transcripts in `tests/fixtures/`, `Eval` normalisation, arrow/move ranking, and move classification.
- Default `cargo test` must be deterministic and offline: **never** require a real engine binary or network access. Put real-engine or live-network tests behind `#[ignore]`.

## Documentation size limits

- Keep `AGENTS.md` under ~1,200 words (currently checked with `wc -w AGENTS.md`).
- Keep `HANDOFF.md` strictly under 500 words (`wc -w HANDOFF.md`). Rewrite it from scratch each task; history belongs in git and `ROADMAP.md`.
- Point to file paths instead of pasting large code blocks into docs.

## Decisions log

- 2026-12-16: Initialised project docs (`AGENTS.md`, `ROADMAP.md`, `HANDOFF.md`) ahead of M0.
- 2026-12-16: No async runtime (`std::thread` + channels + blocking `ureq` on worker thread) to keep build times, binary size, and state ownership simple.
- 2026-12-16: Antigravity natively discovers `AGENTS.md`, so no separate `GEMINI.md` / `CLAUDE.md` pointer file was needed.
- 2026-12-16: Licence set to GPL-3.0-or-later (Option A): use `shakmaty` (0.30.3), `pgn-reader` (0.29.2), and Slint (1.19.x) under GPLv3; Nibbler code porting is permitted.
- 2026-12-16: Simple clickable move-number vs evaluation graph (`M7.4`) is required in v1; Slint debug MCP server approved behind a debug-only cargo feature (`dev-mcp`) in `M0.2`.
- 2026-12-16: Named workspace packages `luft-core`, `luft-engine`, and `luft` (Rust edition 2024) to avoid shadowing `::core` and produce a `luft` binary; enforced `unwrap_used`/`expect_used` outside tests via workspace lints + `clippy.toml`.
- 2026-12-16: Added `slint` (1.19.1), `slint-build` (1.19.1), and `anyhow` (1) to `crates/app` with debug-only `dev-mcp` feature (`slint/mcp`, guarded against release builds via `compile_error!`); bundled Colin Burnett's `cburnett` SVG piece set (GPL-2.0-or-later) in `assets/pieces/cburnett/`; isolated `slint::include_modules!()` inside `#[allow(clippy::unwrap_used, clippy::expect_used)] mod ui` so generated code does not weaken handwritten-code lints.
- 2026-12-16: **M0.3 spike:** Slint 1.19 `TouchArea::pointer-event` captures right-button drags (`down`/`up`/`move`/`cancel`; omit `moved =>` to avoid double moves). Updating 20 `Path` arrows (`800×800` viewbox) via `VecModel` at 10 Hz took 0.07–0.16 ms/tick (max 0.19 ms debug), 100.1 ms cadence, clean layering (`user-drawings` under `engine-arrows`). `with_debug_info(true)` under `dev-mcp` enables MCP queries/pointer injection.
- 2026-12-16: **M0.4 spike:** Added `thiserror` (2) and `log` (0.4) to `crates/engine`. Worker thread + separate stdout/stderr reader threads feeding one `mpsc` channel avoided polling and stderr deadlocks; detaching readers on forced kill avoids grandchild pipe hangs. Verified Stockfish 19 (19 opts, `uciok` ~159–188 ms, `stop`+`quit` ~15 ms) and Lc0 v0.33.0-rc0 + BT4 on RTX 5080 (68 opts plain vs 94 with `--show-hidden`, required for `LogLiveStats`; `uciok` ~22–103 ms, `readyok` 0 ms due to lazy CUDA/weights load on first `go`, 22–44 `info` lines/150 ms tick under `VerboseMoveStats`+`LogLiveStats`, clean `stop`+`quit` ~346–361 ms, zero orphans). Batching `try_recv()` on a 150 ms `Timer` kept UI updates smooth.
