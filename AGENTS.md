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

- 2026-12-16: **Bootstrap (`M0`):** GPL-3.0-or-later; no async runtime (`std::thread` + channels + blocking `ureq`); debug-only Slint MCP (`dev-mcp`). Edition 2024; `unwrap_used`/`expect_used` denied outside tests.
- 2026-12-16: **M0–M1:** `TouchArea::pointer-event` captures right-drag; tombstone arena, monotonic `NodeId(u32)`; `primary` = `Ctrl`/`Cmd`; `MenuBar` -> `menu-action(string)` -> `UiController::dispatch`.
- 2026-12-16: **M2 Import/export:** `pgn-reader` (UTF-8/Latin-1, `[%...]` tags), `arboard` (`wayland-data-control`), `rfd` (`xdg-portal`); off-thread `FileIoWorker`.
- 2026-12-16: **M3.1 TOML config:** `serde`, `toml`, `toml_edit` (0.25, user choice), `directories`: `version = 1`, `LUFT_CONFIG` override, native `uci_options`; broken at load -> defaults + banner, `.bak` on save. Runtime saves patch only the changed key (`patch_config_file`); a file broken after load is left untouched.
- 2026-12-16: **M3.2–M3.4:** White-POV `Eval` (`Score::Mate` keeps `mate 0`); `E`: mate -> WDL -> Q -> logistic; verbose stats are root side-to-move POV; bounded Lc0 auto-restart.
- 2026-12-16: **M3.5–M3.7 Search/panel:** pure `SearchMachine` (fresh `SearchId` per search, one `stop` per change); defaults sent only if advertised, runtime options re-sent on `Ready`. User chose White-POV scores, engine launch on first `Space`, alpha-beta `MultiPV=3`, session-only Lc0 stats. `AnalysisCache`: alpha-beta per `multipv`, reset per search; MCTS per move, kept.
- 2026-12-16: **M4 Arrows/bar/preview:** `arrows.rs` filters like Nibbler `81_arrows.js` (alpha-beta hides loss >= 0.10, MCTS needs N >= 1%, best kept) with Nibbler loss colours but draws lichess-style (user, M4.5): one 70%-alpha outline per arrow (round tail, pointed head); width 10% of a square for best, others 8% -> 4% over 0.10 loss (6% if unknown); score pills on the head base. User chose king -> destination castling, played-move arrow off, bar left (`B` hides), session-only View options, head-square click plays; bar = `E` of best line. Preview: per-move hover, click plays up to the move, `F1`–`F4` = lines 1–4; panel models update in place.
- 2026-12-17: **M5.1 Assets (user):** bundle all lichess pieces/boards with GPL-3-compatible licences (AGPL, CC-BY(-SA), MIT, Apache, CC0; not NC/freeware/unlisted) with per-set `LICENSE` and texts in `assets/licenses/`. Theme TOML: `version`, `name`, `light`, `dark`, optional whole-board `texture`; config `[board] pieces/theme`; config folder `pieces/`/`boards/` override bundled ids (`themes.rs`).
