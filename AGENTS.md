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

- 2026-12-16: **Bootstrap (`M0.1–M0.2`):** GPL-3.0-or-later (`shakmaty` 0.30.3, `pgn-reader` 0.29.2, `slint`/`slint-build` 1.19.1, `anyhow` 1); no async runtime (`std::thread` + channels + blocking `ureq`); required eval graph (`M7.4`) and debug-only Slint MCP (`dev-mcp`, `compile_error!` in release). Packages `luft-core`, `luft-engine`, `luft` (edition 2024); `unwrap_used`/`expect_used` enforced outside tests; bundled `cburnett` SVGs (`assets/pieces/cburnett/`, GPL-2.0-or-later); `slint::include_modules!()` isolated in `mod ui`.
- 2026-12-16: **M0.3 spike:** `TouchArea::pointer-event` captures right-drag (`down`/`up`/`move`/`cancel`; omit `moved =>`). 20 `Path` arrows (`800×800` viewbox) at 10 Hz took 0.07–0.16 ms/tick, `user-drawings` under `engine-arrows`; `with_debug_info(true)` enables MCP under `dev-mcp`.
- 2026-12-16: **M0.4 spike:** Added `thiserror` (2) and `log` (0.4) to `crates/engine`. Worker + stdout/stderr reader threads into one `mpsc` channel; detach readers on force-kill. Verified Stockfish 19 and Lc0 v0.33.0-rc0 + BT4 (needs `--show-hidden` for `LogLiveStats`; lazy CUDA load on first `go`; clean quit, zero orphans).
- 2026-12-16: **M1.1–M1.5:** Added `shakmaty` (0.30.3) and `thiserror` (2) to `crates/core` (tombstone `Vec<Option<GameNode>>`, monotonic `NodeId(u32)`, cached `PositionState`, Standard/Chess960 castling). Headless `crates/app/src/lib.rs`: `AppState::apply` -> `Effect`s; `Keymap` normalizes `primary` (`Ctrl`/`Cmd`) with `ShortcutScope`; `movelist.rs` pre-wraps variation rows; `MenuBar` routes via `menu-action(string)` to `UiController::dispatch` and binds checkable `Flip Board` via `<=>`.
- 2026-12-16: **M2.1–M2.5 Import/export:** `fen.rs` (`EnPassantMode::Legal`), `pgn-reader` (0.29.2) + `pgn.rs` (UTF-8/Latin-1, 80-col wrap, `[%...]` tags), `arboard` (3, `wayland-data-control`), `rfd` (0.16.1, `xdg-portal`), multi-game `PgnStore`, atomic save, off-thread `FileIoWorker`, `paste.rs` auto-detect.
- 2026-12-16: **M3.1 TOML config:** Added `serde` (1, `derive`), `toml` (1.2), and `directories` (6) to `crates/app` (`config.rs`): `version = 1`, OS config dir (`ProjectDirs("", "", "luft")/config.toml`) + `LUFT_CONFIG` override, `[[engines]]` profiles with native TOML `uci_options` (`bool`/`i64`/`String`), `#[serde(default)]`, safe default fallback + warning banner on broken config without modifying disk, and `.bak` backup + atomic rename on later save.
- 2026-12-16: **M3.2 Eval:** `eval.rs`: side-to-move `UciEval` -> White-POV `Eval` (bound/WDL flipped for Black); `Score::Mate { winner, moves }` keeps UCI `mate 0`. `E`: mate -> WDL (actual total) -> Q -> logistic `k=0.00368208` (lichess). App maps `EngineKindOverride::forced_kind()`.
- 2026-12-16: **M3.3 Parsers:** `crates/engine/src/parse.rs`: lenient `parse_line` -> `EngineLine`, scores stay side-to-move. Verbose stats (incl. `node`) are root side-to-move POV; WDL derived from WL/D.
