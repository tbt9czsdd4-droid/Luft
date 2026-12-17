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

- 2026-12-16: **M0–M2:** GPL-3.0-or-later; no async runtime (`std::thread` + channels + blocking `ureq`); `dev-mcp` debug-only; edition 2024; `unwrap_used`/`expect_used` denied outside tests. Tombstone arena, `NodeId(u32)`, `primary` = `Ctrl`/`Cmd`, `MenuBar` -> `menu-action`, `pgn-reader`, `arboard`, `rfd` + `FileIoWorker`.
- 2026-12-16: **M3 Engine & config:** `serde`, `toml`, `toml_edit` (0.25), `directories` (`version = 1`, `LUFT_CONFIG`, `.bak` on broken save, `patch_config_file` in-place edits). White-POV `Eval` (`mate 0` kept, `E`: mate -> WDL -> Q -> logistic), pure `SearchMachine`, lazy engine launch on `Space`, alpha-beta `MultiPV=3`.
- 2026-12-16: **M4 Arrows/bar/preview:** Nibbler filters & loss palette, lichess-style 70%-alpha outline arrows (width 10% best, 8%->4% non-best, pills at head base), king->dest castling, head-square click plays, bar = best `E` (left default, `B` hides), per-move hover preview, `F1`–`F4` play lines 1–4.
- 2026-12-17: **M5.1 Assets (user):** bundle GPL-3-compatible lichess pieces/boards with per-set `LICENSE` and texts in `assets/licenses/`; theme TOML (`version`, `name`, `light`, `dark`, optional `texture`); config folder `pieces/`/`boards/` override bundled ids (`themes.rs`).
- 2026-12-17: **M5.2 Preferences (user):** separate `PreferencesWindow` (`Ctrl+,`, `Edit -> Preferences...`); flat `[general]` (`score_pov`, `eval_bar`) and `[analysis]` (`show_arrows`, `arrow_label`, `show_next_move_arrow`, `show_lc0_stats`, `arrow_good_loss`, `arrow_bad_loss`, `arrow_max_loss`, `arrow_min_visit_share`, `default_node_limit`) live-patched via `patch_config_file`; View menu/`A`/`B` stay session-only; `side_to_move` POV flips panel scores, Lc0 `Q`/`V`, and arrow labels while eval bar text stays White-POV.
- 2026-12-17: **M5.3 Board & Pieces (user):** `[board]` adds `coordinates = "inside" | "outside" | "none"` (default `"inside"`) and booleans `highlight_last_move`, `highlight_check`, `show_legal_moves` (all default `true`); visual swatch grids (featured themes first) + embedded live 4x4 mini-board preview alongside live main-board updates.
- 2026-12-17: **M5.4 Engines tab:** reuses `[[engines]]` via `toml_edit` `upsert_engine_profile`/`remove_engine_profile`; off-UI `FileIoRequest::PickPath`; live `EngineSession::set_option` (restarting on process edits/cleared overrides) with `option_invalidates_analysis_cache` preserving cache for perf-only options (`Threads`, `Hash`, `Backend`).
- 2026-12-17: **M5.5 Dynamic UCI options & editable steppers:** `uci`-only `probe_engine` (`--show-hidden` for Lc0, cached per `(path, args)`, reuses live `EngineSession::identity`); hides `UCI_*`; one-shot `button` presses (`Action::PressEngineButton`) never persist or replay; `StepperRow`/`spin` allow `−`/`+` and direct keyboard input with clamping.
