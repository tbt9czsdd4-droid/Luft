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
   For UI or visual tasks, write down the concrete manual check (exact command, what to click/press, and expected result), inspect via Slint's debug MCP server where possible, and explicitly prompt the user to visually verify/test it at the end of the subtask (or at the start if visual confirmation is needed before proceeding).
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

- 2026-12-16: Initialised project docs (`AGENTS.md`, `ROADMAP.md`, `HANDOFF.md`); chose no async runtime (`std::thread` + channels + blocking `ureq`); Antigravity reads `AGENTS.md` natively.
- 2026-12-16: Licence set to GPL-3.0-or-later (`shakmaty` 0.30.3, `pgn-reader` 0.29.2, Slint 1.19.x; Nibbler porting permitted). Required eval graph (`M7.4`) in v1 and debug-only Slint MCP (`dev-mcp`).
- 2026-12-16: Named workspace packages `luft-core`, `luft-engine`, `luft` (edition 2024); enforced `unwrap_used`/`expect_used` outside tests via workspace lints + `clippy.toml`.
- 2026-12-16: Added `slint`/`slint-build` (1.19.1) + `anyhow` (1) to `crates/app` with `dev-mcp` (`compile_error!` in release); bundled `cburnett` SVGs (`assets/pieces/cburnett/`, GPL-2.0-or-later); isolated `slint::include_modules!()` inside `mod ui`.
- 2026-12-16: **M0.3 spike:** `TouchArea::pointer-event` captures right-drag (`down`/`up`/`move`/`cancel`; omit `moved =>`). 20 `Path` arrows (`800×800` viewbox) at 10 Hz took 0.07–0.16 ms/tick (100.1 ms cadence), `user-drawings` under `engine-arrows`; `with_debug_info(true)` enables MCP under `dev-mcp`.
- 2026-12-16: **M0.4 spike:** Added `thiserror` (2) and `log` (0.4) to `crates/engine`. Worker + stdout/stderr reader threads into one `mpsc` channel avoided polling/deadlocks; detach readers on force-kill. Verified Stockfish 19 (19 opts, `uciok` ~159–188 ms, quit ~15 ms) and Lc0 v0.33.0-rc0 + BT4 on RTX 5080 (68 vs 94 opts with `--show-hidden`, required for `LogLiveStats`; lazy CUDA load on first `go`; 22–44 `info`/150 ms tick; clean quit ~346–361 ms, zero orphans).
- 2026-12-16: **M1.1 core:** Added `shakmaty` (0.30.3) and `thiserror` (2) to `crates/core`; tombstone `Vec<Option<GameNode>>` arena with monotonic `NodeId(u32)` (no reuse), cached `PositionState`, and Standard/Chess960 castling.
- 2026-12-16: **M1.2–M1.5 app shell:** Added headless `crates/app/src/lib.rs` (`action`, `state`, `keymap`, `board`, `movelist`, `menu`). `AppState::apply` emits composable `Effect`s; `Keymap` normalizes `primary` (`Ctrl`/`Cmd`) with `ShortcutScope` (`NoTextInput`/`Global`); `movelist.rs` pre-wraps indented variation rows with `ScrollView::content-y` auto-scroll; `MenuBar` routes through one `menu-action(string)` callback to `UiController::dispatch`, uses `key-handler.height` below the bar, and binds checkable `Flip Board` via `in-out` `<=>`.
- 2026-12-16: **M2.1 FEN & clipboard:** Added `crates/core/src/fen.rs` (`FenError`, 4-/6-field syntax + `PositionErrorKinds` legality messages, `EnPassantMode::Legal` serialization) and `arboard` (3, `default-features = false`) in `crates/app` behind a lazily initialized `ClipboardSink` kept alive in `UiController` for Linux X11/Wayland selection persistence; bound `CopyFen` to `Ctrl+C` (`NoTextInput`) and `Edit -> Copy FEN`.
