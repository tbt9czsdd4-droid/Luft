# ROADMAP — Luft

Each task (`M<n>.<k>`) is scoped to fit one session and one commit (`M<n>.<k>: <summary>`). Complete milestones in order and stop at each `Done when:` gate for review.

## Proposed refinements (flagged for review before M0)

1. **Reorder — Minimal TOML config in M3 (`M3.1`):** The brief says M3 loads engine profiles from the config file while Preferences/TOML appears in M5. Pulling minimal TOML config loading (profiles + safe defaults) into `M3.1` avoids throwaway hardcoded profiles and lets M5 build the UI cleanly on top.
2. **Reorder — `Action` + `AppState` before board input (`M1.2`) and early `MenuBar` (`M1.5`):** Putting the action bus first in M1 avoids rewriting board/move-list callbacks later and ensures menus and shortcuts share one code path from day one.
3. **Cut / defer candidate — Optional eval graph (`M7.4`):** The product brief places a winrate graph under "Not in v1 / can come later", while M7 lists an optional clickable eval graph. Recommend deferring `M7.4` to post-v1 unless you want it in v1.
4. **Merge / boundary — Preferences Shortcuts tab (`M5.2` vs `M9.1`):** Keep M5's Shortcuts tab read-only (displaying active defaults) and implement remapping + the `?` cheat-sheet overlay together in `M9.1` to avoid duplicate work.
5. **Spike hygiene (`M0.3`, `M0.4`):** Keep M0 spikes isolated behind temporary demo/CLI flags so M1 starts cleanly without throwaway code entangled in `AppState`.
6. **Verify crate versions in `M0.1`:** Confirm the latest published Slint 1.x version on crates.io (brief notes 1.19) and verify `MenuBar`, `KeyBinding`, drag-and-drop, and optional debug MCP server support before locking M0.2–M0.3 details.

---

## M0: Bootstrap and spikes

- [ ] **M0.1** Initialise Cargo workspace (`crates/core`, `crates/engine`, `crates/app`), root `LICENSE` (per licence decision), `.gitignore`, `assets/` and `tests/fixtures/` placeholders, and a check script (`scripts/check.sh`) running `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, and `cargo test --workspace`.
- [ ] **M0.2** Build a minimal Slint window displaying a static 8x8 board with one bundled SVG piece set (with its licence file); optionally wire Slint's embedded MCP server behind a debug-only cargo feature (`dev-mcp`) for automated UI checks.
- [ ] **M0.3** Input & drawing spike: capture right-button drag on the board and redraw ~20 Slint `Path` arrows at 10 Hz via a `Timer`; verify smoothness and log findings in `AGENTS.md`.
- [ ] **M0.4** Engine I/O spike: spawn Stockfish and Lc0 from `crates/engine` on a worker thread, complete `uci`/`isready` handshake (including `--show-hidden` check for Lc0), stream throttled `info` lines into a Slint label, confirm clean shutdown, and log findings in `AGENTS.md`.

**Done when:** Both spikes work cleanly on the dev machine and their findings are recorded in the `AGENTS.md` decisions log.

---

## M1: Board, game tree, navigation

- [ ] **M1.1** Implement position state and game tree in `crates/core`: Chess960-ready move model, stable `NodeId` arena, adding moves, creating/promoting/deleting variations, node comments, NAGs, and drawing slots, with thorough unit tests.
- [ ] **M1.2** Define the unified `Action` enum, `AppState::apply` returning `Effect`s, and default navigation/board keymap in `crates/app`, with headless unit tests covering tree edits and navigation without a window.
- [ ] **M1.3** Build interactive Slint board: click-click and drag-drop moves with drag ghost, legal-move dots, promotion picker, last-move and check highlights, board flip (`F`), and rank/file coordinates.
- [ ] **M1.4** Add move list panel with nested variations and click-to-jump navigation, wired to `AppState` and all navigation/variation shortcuts (`Left`, `Right`, `Up`, `Down`, `Home`, `End`, `Backspace`, `Ctrl+R`, `Ctrl+Up`, `Ctrl+L`, `Ctrl+Backspace`).
- [ ] **M1.5** Add top-level `MenuBar` dispatching existing `Action`s (File: New Game; View: Flip; Navigate/Variations) so menus and keyboard shortcuts share one code path.

**Done when:** You can enter a game with nested variations and navigate and edit variations by keyboard alone.

---

## M2: Import and export

- [ ] **M2.1** Add FEN parsing with clear, specific error messages, FEN serialization, and `CopyFen` (`Ctrl+C` when no text field is focused) with unit tests.
- [ ] **M2.2** Implement PGN parsing into the game tree preserving headers, nested variations, comments, NAGs, and `[%...]` commands (`[%clk]`, `[%eval]`, `[%cal]`, `[%csl]`), with fixture tests from real lichess and chess.com exports.
- [ ] **M2.3** Implement PGN serialization and `CopyPgn` (`Ctrl+Shift+C`), verified by round-trip unit tests on single- and multi-game PGN fixtures without losing moves, variations, comments, NAGs, or `[%...]` tags.
- [ ] **M2.4** Wire file Open (`Ctrl+O`) and Save (`Ctrl+S`) via `rfd` file dialogs, plus an in-memory multi-game PGN store and simple game picker dialog.
- [ ] **M2.5** Implement Smart Paste (`Ctrl+V`) via `arboard`: auto-detect FEN, PGN, or game URL (displaying a helpful "URL import arrives in M8" note for URLs for now).

**Done when:** Lichess and chess.com PGN exports round-trip without losing moves, variations, comments, NAGs, or clock and eval tags.

---

## M3: Engine core

- [ ] **M3.1** Add minimal TOML config loader/saver (`serde`, `toml`, `directories`) with safe default fallback + warning on broken config, including engine profile structs (path, args, kind override, UCI options, node limit).
- [ ] **M3.2** Implement unified `Eval` type in `crates/core` (White POV, `cp`/`mate` + bound, optional WDL permille, optional Q, derived expected score `E`) and engine kind detection (`AlphaBeta` vs `Mcts` from `id name` + override) with unit tests.
- [ ] **M3.3** Implement UCI `option` and `info` parsers in `crates/engine` for both Stockfish and Lc0 (including lenient `VerboseMoveStats` `info string` parsing for N, P, WL, D, M, Q, U, S, V), tested against recorded transcripts in `tests/fixtures/`.
- [ ] **M3.4** Build UCI process manager in `crates/engine`: spawn with args (and `--show-hidden` for Lc0), stdout reader thread, `uci`/`isready` handshake, `setoption`, debug-level raw I/O logging, crash detection/restart, and clean quit (`quit`, then kill after 2 s).
- [ ] **M3.5** Implement search state machine (`Idle`, `Running`, `Changing`, `Ending`) with `running`/`desired` search coalescing, full-history `position ... moves ...` commands, deferred `setoption`, Nibbler analysis defaults, limits, and stale-info/bound filtering, with deterministic unit tests.
- [ ] **M3.6** Add per-node analysis cache, throttled UI drain timer (~150 ms), start/stop (`Space`) and navigation-following wiring, engine profile switcher, and Slint analysis panel (SAN PV, POV-aware score, depth or N/N%, optional Lc0 stats columns).

**Done when:** Stockfish and Lc0 both analyse continuously while clicking through a game, with no stale lines and no UI stutter.

---

## M4: Arrows, eval bar, line preview

- [ ] **M4.1** Implement engine arrow ranking, filtering, and geometry in `crates/core`/`crates/app`: alpha-beta (`multipv`) vs MCTS (visit count `N`, filter `N > 1%`), Nibbler `E`-loss colour buckets (best, good < 0.02, bad < 0.04, terrible), longest-arrow-underneath ordering, optional actual-next-move arrow, and unit tests.
- [ ] **M4.2** Render engine arrows on the Slint board (`Path` layer) with optional arrowhead labels (score, N%, policy, or rank), `ToggleArrows` (`A`), and click-on-target-square to play the arrow's move.
- [ ] **M4.3** Build evaluation bar driven by `E` with mate display, board-flip orientation, configurable placement (left, right, or hidden), and `ToggleEvalBar` (`B`).
- [ ] **M4.4** Add hover-to-preview for analysis lines on the board (without changing or restarting the active engine search) and shortcuts to play top moves (`Enter`, `F2`, `F3`, `F4`).

**Done when:** Arrows and eval bar keep up smoothly with both Stockfish and Lc0 at full speed, and line preview and arrow-click moves work reliably.

---

## M5: Preferences, engine settings, themes

- [ ] **M5.1** Add runtime loaders for SVG piece sets (`assets/pieces/<set>/`) and board themes (`assets/boards/<theme>.toml`, colour pairs and optional textures); bundle 2–3 piece sets with their `LICENSE` files and several board themes.
- [ ] **M5.2** Create Preferences window (`Ctrl+,`) with tabs (General, Board & Pieces, Engines, Analysis, read-only Shortcuts overview) backed by live TOML persistence; implement General & Analysis tabs (score POV, eval bar placement, arrow labels/thresholds, default node limit).
- [ ] **M5.3** Implement Board & Pieces preferences tab with live preview of piece sets, board themes, coordinates, and highlight settings.
- [ ] **M5.4** Implement Engines preferences tab: add/remove profiles, binary path picker, args, kind override, node limit, Nibbler defaults toggle, common option shortcuts (Threads, Hash, MultiPV, SyzygyPath, Lc0 WeightsFile/Backend), and cache invalidation when eval-affecting options change.
- [ ] **M5.5** Render dynamic typed UCI `option` widgets (`check`, `spin`, `combo`, `string`, `button`) queried from the selected engine while hiding GUI-managed `UCI_*` options.

**Done when:** A fresh install can be configured for both Stockfish and Lc0—plus themes and piece sets—entirely through the UI without editing files.

---

## M6: Drawing and annotations

- [ ] **M6.1** Implement user board drawings: right-drag arrows, right-click circles, lichess modifier colours, toggle-off on redraw, clear via `C` or plain left-click on board; render on the user-drawings layer beneath engine arrows.
- [ ] **M6.2** Serialize and deserialize per-node drawings as `[%cal]` and `[%csl]` inside PGN comments while preserving prose and other `[%...]` tags, with round-trip unit tests.
- [ ] **M6.3** Add annotation UI: node comment editor, NAG shortcuts (`Alt+1`–`Alt+6`), and move-list `ContextMenu` (promote, promote to main line, delete from here, edit comment, set NAG).

**Done when:** Drawings, comments, NAGs, and variations survive save, reload, and re-import cleanly.

---

## M7: Game analysis and auto-annotation

- [ ] **M7.1** Implement move classification and auto-annotation in `crates/core`: classify moves by `E` lost (configurable thresholds, defaulting near 0.05 / 0.10 / 0.20 for `?!`, `?`, `??`), emit NAGs, `[%eval]` tags, short notes, and best-line variations, tagged so generated annotations can be stripped in one action without overwriting user annotations; unit tests.
- [ ] **M7.2** Build batch game-analysis runner in `crates/engine`: iterate move range and selected sides in chosen direction (backwards default for alpha-beta, forwards for Lc0), apply per-move limit (`movetime`, `depth` for alpha-beta, or `nodes` for Lc0), report progress, and handle cancellation cleanly.
- [ ] **M7.3** Build Whole-Game Analysis dialog (`Ctrl+Shift+A`) and progress/cancel controls: engine and limit pickers (hiding depth for MCTS), range/sides/direction options, live board following, per-node cache population, and "Remove auto-annotations" action.
- [ ] **M7.4** *(Optional — proposed to defer post-v1)* Clickable evaluation graph under the move list.

**Done when:** Analysing a 40-move game at 1 s per move produces a sensible annotated PGN and allows removing generated annotations without touching manual ones.

---

## M8: Link import

- [ ] **M8.1** Implement URL parser and classifier for lichess games (trimming 12-char player IDs to 8 chars), lichess studies, and chess.com live, daily, and analysis URLs, with unit tests.
- [ ] **M8.2** Implement blocking HTTP fetcher (`ureq` + rustls) on a worker thread with timeouts and custom `User-Agent`: lichess game/study PGN export, plus chess.com callback (`live`/`daily`) -> PubAPI monthly archive matching (checking archive `url` and PGN `Link` tag); fixture tests for JSON parsing + `#[ignore]` live smoke tests.
- [ ] **M8.3** Wire link import into Smart Paste (`Ctrl+V`) and File menu with non-blocking progress feedback and clear error messages suggesting PGN paste on failure.

**Done when:** Pasting a lichess or chess.com game link loads the game within a couple of seconds, and failures explain why clearly.

---

## M9: Polish and release

- [ ] **M9.1** Add remappable keymap persistence in TOML, interactive key editing in Preferences -> Shortcuts, and the `?` shortcut cheat-sheet overlay.
- [ ] **M9.2** Add engine I/O debug log toggle/viewer, polish user-facing error handling across file/engine/network paths, and add About dialog (including `AboutSlint` if using Slint's royalty-free licence).
- [ ] **M9.3** Run performance and stress pass: verify ~1 s startup time, memory usage, UI smoothness under sustained engine output, and responsiveness on a 1,000-game PGN; fix bottlenecks.
- [ ] **M9.4** Set up release packaging (binary + `assets/`) for Linux, macOS, and Windows, and write user-facing `README.md` with screenshots and setup guide.

**Done when:** Release builds run smoothly on clean machines across Linux, macOS, and Windows.

---

## Technical and Product Reference

### Product principles & scope
- Fast, lightweight, single binary + `assets/` folder; ~1 s startup; stays smooth under heavy engine output.
- No database, accounts, or telemetry. Files in/out: PGN, FEN, one TOML config. Network strictly on explicit link import.
- Both alpha-beta (Stockfish) and MCTS (Lc0) are first-class citizens.
- **Not in v1:** game database/search, opening explorer, play vs engine, engine matches, cloud evals, Chess960 UI (keep move model 960-ready), `searchmoves` focus, winrate graph (unless `M7.4` is kept).

### Workspace & architecture
```text
crates/core     positions, game tree, PGN/FEN, annotations, Eval, classification (no UI, no threads)
crates/engine   UCI process, line parser, search state machine, Stockfish/Lc0 normalisation, batch jobs (no UI)
crates/app      Slint UI (ui/*.slint), AppState, actions, keymap, config, themes, link import
assets/         pieces/<set>/wK.svg ... bP.svg + LICENSE, boards/<theme>.toml
tests/fixtures/ recorded Stockfish and Lc0 transcripts, PGNs with variations, comments, NAGs, [%...] tags
```
- **Board layers (bottom to top):** squares -> highlights (last move, check, selection) -> pieces -> user drawings -> engine arrows (`Path`, geometry computed in Rust) -> drag ghost.

### Suggested crates (confirm licence before M0.1)
- **UI:** `slint` (latest 1.x; check `MenuBar`, `ContextMenu`, `KeyBinding`, drag-and-drop, debug MCP server).
- **Chess rules & PGN:** Option A (GPL-3.0, default): `shakmaty` + `pgn-reader`. Option B (MIT/Apache): `cozy-chess` + custom SAN/FEN/PGN + Slint royalty-free (`AboutSlint`).
- **System / utility:** `rfd`, `arboard`, `serde`, `toml`, `directories`, `ureq` (with `rustls`), `std::sync::mpsc` (or `crossbeam-channel`), `thiserror`, `anyhow`, `log`, `env_logger`.

### Engines: classical (Stockfish) vs MCTS (Lc0)
- **Best move:** `multipv 1` for alpha-beta; highest visit count `N` (not highest `Q`) for MCTS.
- **Expected score `E` (White POV):** `(W + D/2) / 1000` if WDL exists, else `(Q + 1) / 2`, else logistic curve over `cp`; mate maps to `1.0` or `0.0`. `E` drives eval bar, arrow colours, and auto-annotation. Never compare `cp` across engine kinds.
- **Search lifecycle:** `Idle` / `Running` / `Changing` (`stop` sent, wait for and discard `bestmove`, then start desired search) / `Ending`. Hold `setoption` until idle. Drop info when idle; for alpha-beta, also drop during transitions and ignore `lowerbound`/`upperbound` by default.
- **Kind detection:** Match `Lc0`, `Leela`, `Ceres` in `id name` with manual override in profile. Launch Lc0 with `--show-hidden`.
- **Nibbler analysis defaults:**
  - Lc0: `VerboseMoveStats=true`, `LogLiveStats=true`, `MultiPV=500`, `SmartPruningFactor=0`, `UCI_ShowWDL=true`, `ScoreType=WDL_mu`, `MoveOverheadMs=0`, plus when supported `ContemptMode=white_side_analysis`, `Contempt=0`, `WDLCalibrationElo=0`, `WDLEvalObjectivity=0`. Recommend a default node limit (e.g., ~10M) to cap RAM.
  - Alpha-beta: `UCI_ShowWDL=true`, `Contempt=0`, `Move Overhead=0`.
  - Changing options like contempt invalidates cached node analysis.
- **Arrows:** Loss in `E` vs best move -> best, good (`< 0.02`), bad (`< 0.04`), terrible (`>= 0.04`); filter Lc0 arrows to `N > 1%`; draw longest arrows underneath.
- **Game analysis direction:** Backwards default for alpha-beta (hash reuse); forwards default for Lc0 (subtree reuse). Offer `depth` limit only for alpha-beta.

### Link import endpoints (M8)
- **Lichess:** `GET https://lichess.org/game/export/{id}?clocks=true&evals=true` (8-char id; trim 12-char player URLs); studies: `GET https://lichess.org/api/study/{studyId}.pgn`.
- **Chess.com:** Re-check PubAPI for a single-game endpoint first; otherwise resolve players & month via `https://www.chess.com/callback/live/game/{id}` (or daily variant), then fetch `https://api.chess.com/pub/player/{user}/games/{YYYY}/{MM}` and match by numeric game ID against both `url` and PGN `Link` tag. Always send a `User-Agent` with app + contact info.

### Default keyboard shortcuts
(`Ctrl` = `Cmd` on macOS; single-key shortcuts fire only when no text field has focus.)

| Action | Default |
| --- | --- |
| Start / stop analysis | `Space` |
| Previous / next move | `Left`, `Right` |
| First / last move | `Home`, `End` |
| Previous / next variation at move | `Up`, `Down` |
| Back to variation branch point | `Backspace` |
| Return to main line | `Ctrl+R` |
| Promote variation one level / to main line | `Ctrl+Up`, `Ctrl+L` |
| Delete move and following line | `Ctrl+Backspace` |
| Play engine top move / 2nd–4th choice | `Enter`, `F2`, `F3`, `F4` |
| Clear drawings (plain left-click also clears) | `C` |
| Flip board | `F` |
| Toggle engine arrows / eval bar | `A`, `B` |
| Smart paste (FEN / PGN / URL) | `Ctrl+V` |
| Copy FEN / Copy PGN | `Ctrl+C`, `Ctrl+Shift+C` |
| Open PGN / Save PGN / New game | `Ctrl+O`, `Ctrl+S`, `Ctrl+N` |
| Whole-game analysis dialog | `Ctrl+Shift+A` |
| Set NAG `$1`–`$6` (`!`, `?`, `!!`, `??`, `!?`, `?!`) | `Alt+1`–`Alt+6` |
| Preferences | `Ctrl+,` |
| Shortcut cheat sheet | `?` |
| Cancel selection / close dialog | `Esc` |

### External references (consult before M3, M4, M8)
- Nibbler: [repo](https://github.com/rooklift/nibbler), [`90_engine.js`](https://github.com/rooklift/nibbler/blob/master/files/src/renderer/90_engine.js), [`10_globals.js`](https://github.com/rooklift/nibbler/blob/master/files/src/renderer/10_globals.js), [`52_sorted_moves.js`](https://github.com/rooklift/nibbler/blob/master/files/src/renderer/52_sorted_moves.js), [`81_arrows.js`](https://github.com/rooklift/nibbler/blob/master/files/src/renderer/81_arrows.js), [`config_io.js`](https://github.com/rooklift/nibbler/blob/master/files/src/modules/config_io.js), [`main.js`](https://github.com/rooklift/nibbler/blob/master/files/src/main.js)
- Engines: [Lc0 WDL blog](https://lczero.org/blog/2020/04/wdl-head/), [Stockfish UCI wiki](https://github.com/official-stockfish/Stockfish/wiki/UCI-&-Commands)
- Slint: [MenuBar](https://docs.slint.dev/latest/docs/slint/reference/window/menubar), [1.16 notes](https://slint.dev/blog/slint-1.16-released), [1.17 notes](https://slint.dev/blog/slint-1.17-released), [licences](https://slint.dev/terms-and-conditions)
- APIs: [Lichess API](https://lichess.org/api), [Chess.com PubAPI](https://www.chess.com/news/view/published-data-api), [Chess.com User-Agent guidance](https://support.chess.com/en/articles/9650547-what-is-the-pubapi-and-how-do-i-use-it)
