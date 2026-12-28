# ROADMAP — Luft

Each task (`M<n>.<k>`) is scoped to fit one session and one commit (`M<n>.<k>: <summary>`). Complete milestones in order and stop at each `Done when:` gate for review.

## Confirmed roadmap refinements

1. **Minimal TOML config in M3 (`M3.1`):** Minimal TOML config loading (engine profiles + safe defaults) lands at the start of M3 so M3 uses real config-backed profiles and M5 builds Preferences cleanly on top.
2. **`Action` + `AppState` first in M1 (`M1.2`) and early `MenuBar` (`M1.5`):** Putting the action bus first avoids rewriting UI callbacks later and keeps menus and shortcuts on one code path.
3. **Eval graph required in M7 (`M7.4`):** Keep a simple, clickable move-number vs evaluation graph under the move list as a v1 requirement.
4. **Shortcuts boundary (`M5.2` vs `M9.1`):** Keep Preferences → Shortcuts read-only in M5; implement remapping + `?` cheat sheet together in `M9.1`.
5. **Spike hygiene (`M0.3`, `M0.4`):** Isolate M0 spikes behind temporary flags/views so M1 starts from a clean app shell.
6. **Verified crate versions (`M0.1`):** `slint` 1.19.x, `shakmaty` 0.30.3, `pgn-reader` 0.29.2 (GPL-3.0-or-later).

---

## M0: Bootstrap and spikes

- [x] **M0.1** Initialise Cargo workspace (`crates/core`, `crates/engine`, `crates/app`), root `LICENSE` (per licence decision), `.gitignore`, `assets/` and `tests/fixtures/` placeholders, and a check script (`scripts/check.sh`) running `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, and `cargo test --workspace`.
- [x] **M0.2** Build a minimal Slint window displaying a static 8x8 board with one bundled SVG piece set (with its licence file); optionally wire Slint's embedded MCP server behind a debug-only cargo feature (`dev-mcp`) for automated UI checks.
- [x] **M0.3** Input & drawing spike: capture right-button drag on the board and redraw ~20 Slint `Path` arrows at 10 Hz via a `Timer`; verify smoothness and log findings in `AGENTS.md`.
- [x] **M0.4** Engine I/O spike: spawn Stockfish and Lc0 from `crates/engine` on a worker thread, complete `uci`/`isready` handshake (including `--show-hidden` check for Lc0), stream throttled `info` lines into a Slint label, confirm clean shutdown, and log findings in `AGENTS.md`.

**Done when:** Both spikes work cleanly on the dev machine and their findings are recorded in the decisions log (`DECISIONS.md`).

---

## M1: Board, game tree, navigation

- [x] **M1.1** Implement position state and game tree in `crates/core`: Chess960-ready move model, stable `NodeId` arena, adding moves, creating/promoting/deleting variations, node comments, NAGs, and drawing slots, with thorough unit tests.
- [x] **M1.2** Define the unified `Action` enum, `AppState::apply` returning `Effect`s, and default navigation/board keymap in `crates/app`, with headless unit tests covering tree edits and navigation without a window.
- [x] **M1.3** Build interactive Slint board: click-click and drag-drop moves with drag ghost, legal-move dots, promotion picker, last-move and check highlights, board flip (`F`), and rank/file coordinates.
- [x] **M1.4** Add move list panel with nested variations and click-to-jump navigation, wired to `AppState` and all navigation/variation shortcuts (`Left`, `Right`, `Up`, `Down`, `Home`, `End`, `Backspace`, `Ctrl+R`, `Ctrl+Up`, `Ctrl+L`, `Ctrl+Backspace`).
- [x] **M1.5** Add top-level `MenuBar` dispatching existing `Action`s (File: New Game; View: Flip; Navigate/Variations) so menus and keyboard shortcuts share one code path.

**Done when:** You can enter a game with nested variations and navigate and edit variations by keyboard alone.

---

## M2: Import and export

- [x] **M2.1** Add FEN parsing with clear, specific error messages, FEN serialization, and `CopyFen` (`Ctrl+C` when no text field is focused) with unit tests.
- [x] **M2.2** Implement PGN parsing into the game tree preserving headers, nested variations, comments, NAGs, and `[%...]` commands (`[%clk]`, `[%eval]`, `[%cal]`, `[%csl]`), with fixture tests from real lichess and chess.com exports.
- [x] **M2.3** Implement PGN serialization and `CopyPgn` (`Ctrl+Shift+C`), verified by round-trip unit tests on single- and multi-game PGN fixtures without losing moves, variations, comments, NAGs, or `[%...]` tags.
- [x] **M2.4** Wire file Open (`Ctrl+O`) and Save (`Ctrl+S`) via `rfd` file dialogs, plus an in-memory multi-game PGN store and simple game picker dialog.
- [x] **M2.5** Implement Smart Paste (`Ctrl+V`) via `arboard`: auto-detect FEN, PGN, or game URL (displaying a helpful "URL import arrives in M8" note for URLs for now).

**Done when:** Lichess and chess.com PGN exports round-trip without losing moves, variations, comments, NAGs, or clock and eval tags.

---

## M3: Engine core

- [x] **M3.1** Add minimal TOML config loader/saver (`serde`, `toml`, `directories`) with safe default fallback + warning on broken config, including engine profile structs (path, args, kind override, UCI options, node limit).
- [x] **M3.2** Implement unified `Eval` type in `crates/core` (White POV, `cp`/`mate` + bound, optional WDL permille, optional Q, derived expected score `E`) and engine kind detection (`AlphaBeta` vs `Mcts` from `id name` + override) with unit tests.
- [x] **M3.3** Implement UCI `option` and `info` parsers in `crates/engine` for both Stockfish and Lc0 (including lenient `VerboseMoveStats` `info string` parsing for N, P, WL, D, M, Q, U, S, V), tested against recorded transcripts in `tests/fixtures/`.
- [x] **M3.4** Build UCI process manager in `crates/engine`: spawn with args (and `--show-hidden` for Lc0), stdout reader thread, `uci`/`isready` handshake, `setoption`, debug-level raw I/O logging, crash detection/restart, and clean quit (`quit`, then kill after 2 s).
- [x] **M3.5** Implement search state machine (`Idle`, `Running`, `Changing`, `Ending`) with `running`/`desired` search coalescing, full-history `position ... moves ...` commands, deferred `setoption`, Nibbler analysis defaults, limits, and stale-info/bound filtering, with deterministic unit tests.
- [x] **M3.6** Wire the engine into `crates/app`: engine session (lazy launch on first `Space`), per-node analysis cache, throttled drain timer (~150 ms), start/stop (`Space`) and navigation-following, Engine menu with profile switcher, and a one-line engine status (name, state, depth or N, White-POV score, SAN best line) in the side panel, with headless tests.
- [x] **M3.7** Build the Slint analysis panel: ranked lines with SAN PV, White-POV score, depth or N/N%, optional Lc0 stats columns (P, Q, D, M, U, S, V).

**Done when:** Stockfish and Lc0 both analyse continuously while clicking through a game, with no stale lines and no UI stutter.

---

## M4: Arrows, eval bar, line preview

- [x] **M4.1** Implement engine arrow ranking, filtering, and geometry in `crates/core`/`crates/app`: alpha-beta (`multipv`) vs MCTS (visit count `N`, filter `N > 1%`), Nibbler `E`-loss colour buckets (best, good < 0.02, bad < 0.04, terrible), longest-arrow-underneath ordering, optional actual-next-move arrow, and unit tests.
- [x] **M4.2** Render engine arrows on the Slint board (`Path` layer) with optional arrowhead labels (score, N%, policy, or rank), `ToggleArrows` (`A`), and click-on-target-square to play the arrow's move.
- [x] **M4.3** Build evaluation bar driven by `E` with mate display, board-flip orientation, configurable placement (left, right, or hidden), and `ToggleEvalBar` (`B`).
- [x] **M4.4** Add hover-to-preview for analysis lines on the board (without changing or restarting the active engine search) and shortcuts to play top moves (`F1`–`F4`).
- [x] **M4.5** Restyle engine arrows closer to lichess (user request after M4.2): thinner shafts and slightly transparent fills, keeping heads and labels readable; confirm the exact width/opacity with the user first.

**Done when:** Arrows and eval bar keep up smoothly with both Stockfish and Lc0 at full speed, and line preview and arrow-click moves work reliably.

---

## M5: Preferences, engine settings, themes

- [x] **M5.1** Add runtime loaders for SVG piece sets (`assets/pieces/<set>/`) and board themes (`assets/boards/<theme>.toml`, colour pairs and optional textures); bundle 2–3 piece sets with their `LICENSE` files and several board themes.
- [x] **M5.2** Create Preferences window (`Ctrl+,`) with tabs (General, Board & Pieces, Engines, Analysis, read-only Shortcuts overview) backed by live TOML persistence; implement General & Analysis tabs (score POV, eval bar placement, arrow labels/thresholds, default node limit).
- [x] **M5.3** Implement Board & Pieces preferences tab with live preview of piece sets, board themes, coordinates, and highlight settings; selections are written to `[board]` in `config.toml` automatically (`patch_config_file`) and applied live, so users never hand-edit `pieces`/`theme`.
- [x] **M5.4** Implement Engines preferences tab: add/remove profiles, binary path picker, args, kind override, node limit, Nibbler defaults toggle, common option shortcuts (Threads, Hash, MultiPV, SyzygyPath, Lc0 WeightsFile/Backend), and cache invalidation when eval-affecting options change.
- [x] **M5.5** Render dynamic typed UCI `option` widgets (`check`, `spin`, `combo`, `string`, `button`) queried from the selected engine while hiding GUI-managed `UCI_*` options.

**Done when:** A fresh install can be configured for both Stockfish and Lc0—plus themes and piece sets—entirely through the UI without editing files.

---

## M6: Drawing and annotations

- [x] **M6.1** Implement user board drawings: right-drag arrows, right-click circles, lichess modifier colours, toggle-off on redraw, clear via `C` or plain left-click on board; render on the user-drawings layer beneath engine arrows.
- [x] **M6.2** Serialize and deserialize per-node drawings as `[%cal]` and `[%csl]` inside PGN comments while preserving prose and other `[%...]` tags, with round-trip unit tests.
- [x] **M6.3** Add annotation UI: node comment editor, NAG shortcuts (`Alt+1`–`Alt+6`), and move-list `ContextMenu` (promote, promote to main line, delete from here, edit comment, set NAG).

**Done when:** Drawings, comments, NAGs, and variations survive save, reload, and re-import cleanly.

---

## M7: Game analysis and auto-annotation

- [x] **M7.1** Implement move classification and auto-annotation in `crates/core`: classify moves by `E` lost (configurable thresholds, defaulting near 0.05 / 0.10 / 0.20 for `?!`, `?`, `??`), emit NAGs, `[%eval]` tags, short notes, and best-line variations, tagged so generated annotations can be stripped in one action without overwriting user annotations; unit tests.
- [x] **M7.2** Build batch game-analysis runner in `crates/engine`: iterate move range and selected sides in chosen direction (backwards default for alpha-beta, forwards for Lc0), apply per-move limit (`movetime`, `depth` for alpha-beta, or `nodes` for Lc0), report progress, and handle cancellation cleanly.
- [x] **M7.3** Build Whole-Game Analysis dialog (`Ctrl+Shift+A`) and progress/cancel controls: engine and limit pickers (hiding depth for MCTS), range/sides/direction options, live board following, per-node cache population, and "Remove auto-annotations" action.
- [x] **M7.4** Add a simple clickable move-number vs evaluation graph under the move list showing `E` across the main line.

**Done when:** Analysing a 40-move game at 1 s per move produces a sensible annotated PGN, displays the eval graph, and allows removing generated annotations without touching manual ones.

---

## M8: Link import

- [x] **M8.1** Implement URL parser and classifier for lichess games (trimming 12-char player IDs to 8 chars), lichess studies, and chess.com live, daily, and analysis URLs, with unit tests.
- [x] **M8.2** Implement blocking HTTP fetcher (`ureq` + rustls) on a worker thread with timeouts and custom `User-Agent`: lichess game/study PGN export, plus chess.com callback (`live`/`daily`) -> PubAPI monthly archive matching (checking archive `url` and PGN `Link` tag); fixture tests for JSON parsing + `#[ignore]` live smoke tests.
- [x] **M8.3** Wire link import into Smart Paste (`Ctrl+V`) and File menu with non-blocking progress feedback and clear error messages suggesting PGN paste on failure.

**Done when:** Pasting a lichess or chess.com game link loads the game within a couple of seconds, and failures explain why clearly.

---

## M9: Polish and release

- [x] **M9.1** Review and refine default keyboard shortcuts with the user (including `Home`, `End`, `Backspace`, and navigation/variation bindings), add remappable keymap persistence in TOML, interactive key editing in Preferences -> Shortcuts, and the `?` shortcut cheat-sheet overlay.
- [x] **M9.2** Add engine I/O debug log toggle/viewer, polish user-facing error handling across file/engine/network paths, and add About dialog.
- [x] **M9.3** Run performance and stress pass: verify ~1 s startup time, memory usage, UI smoothness under sustained engine output, and responsiveness on a 1,000-game PGN; fix bottlenecks.
- [x] **M9.4** Create a nice-looking application icon (SVG + platform icon assets) and wire it into the app window, About dialog, and desktop/release targets.
- *(**M9.5** chess move sounds deferred to post-v1.)*
- [x] **M9.6** Set up release packaging (binary + `assets/`) for Linux, macOS, and Windows, and write user-facing `README.md` with screenshots and setup guide.

**Done when:** Release builds run smoothly on clean machines across Linux, macOS, and Windows.

---

## M10: Post-release optimizations

- [x] **M10.1** Post-v0.1.0 fixes and UX polish: Lichess `/game/{id}[/white|/black]` link import, GitHub Release publish job fix (`v0.1.1`), persistent main window size/maximized state (`[window]`), remove `"Nibbler: ..."` labels from engine options, replace right-pane Start header with an engine selector dropdown, mouse scroll-wheel move navigation (with `[general].scroll_wheel_navigation` toggle, default on), and off-thread Preferences board-asset catalog loading to eliminate open lag.
- [x] **M10.2** Explore and implement new engine arrow styles (discuss visual directions with the user—geometry, fill/outline, opacity, arrowhead labels/pills, optional style selector in Preferences -> Analysis—and implement the chosen design).
- [x] **M10.3** Engine analysis correctness fixes (user): automatically synchronize GUI-managed `UCI_Chess960` (`true`/`false`) in `SearchMachine` and `BatchCoordinator` to match the loaded game's `CastlingMode` (including across restarts), and always show all `MultiPV` arrows for classical alpha-beta engines (removing the alpha-beta E-loss hide threshold while keeping MCTS visit-share filtering and backward-compatible TOML loading).

**Done when:** Post-release UX optimizations, engine fixes, and the new arrow style(s) are implemented, tested, and verified visually.

---

## M11: Position setup / Board editor

- [x] **M11.1** Core position draft, validation & Chess960 generator (`crates/core`): implement pure, UI-free `PositionDraft` (mutable 64-square board, side to move, `CastlingMode`, auto-pruned Standard & Chess960 castling availability, plausible en passant candidates, halfmove/fullmove counters, presets from `PositionState`/startpos/empty, Scharnagl Chess960 SP `0–959` generator), live FEN serialization, and live legality validation returning specific human-readable errors, with unit tests.
- [x] **M11.2** Standalone Board Editor window & interactive piece placement (`crates/app`): add `BoardEditorWindow` (`crates/app/ui/board_editor.slint`) opened via `File -> Setup Position...` and remappable `Ctrl+E` (`Action::OpenBoardEditor`), pre-populated with the current board position without disrupting the main window or engine; implement active-theme 8x8 editor board, White/Black piece palettes, pointer & trash tools, drag-from-palette, drag-to-move and drag-off-board-to-delete, click-to-stamp, right-click delete, drag ghost, flip (`F`), and `Start Position` / `Clear` / `Current Board` actions, with headless tests.
- [x] **M11.3** Metadata controls, bidirectional FEN bar, Chess960 & load workflow (`crates/app`): wire side-to-move toggle, dynamic castling checkboxes, `Standard | Chess960` toggle (with `Random 960` and SP `0–959` input when Chess960 is active), smart en passant selector, halfmove/fullmove counters, live bidirectional FEN input + Copy FEN, live validation status banner, editor shortcuts (`Esc`, `Ctrl+V` FEN paste, `Ctrl+C` copy FEN), and dual commit buttons (**Load Position** keeping engine stopped for spoiler-free puzzles, **Load & Analyze** starting engine analysis immediately), with integration tests and visual verification.

**Done when:** You can open the standalone Board Editor (`Ctrl+E` or File -> Setup Position...), build or edit Standard and Chess960 positions via drag/drop, click-stamp, or FEN with live legality feedback, and load them either paused or straight into engine analysis without affecting the main window if cancelled.

---

## M12: Image-to-FEN Smart Paste (Board Vision)

*(Scope: offline 2D digital screenshots and printed/PDF book diagrams — both tightly cropped boards and full-screen/cluttered screenshots — recognized locally into a `PositionDraft`/FEN with zero network calls. Perspective-warped 3D physical board photos and printed scoresheet PGN text OCR are explicitly out of scope for v1.)*

- [x] **M12.1** Vision crate scaffold & 2D board localization (`crates/vision`): add zero-UI/zero-thread `crates/vision` workspace crate and implement Stage 1 classical 2D board localization (grayscale + downscale, Sobel X/Y gradient profiles, 9-line periodic grid search with single-axis square reconstruction, signed checkerboard alternating-luminance scoring & 1-tile parity repair, `BoardRect` + localization confidence, and `extract_64_tiles()`), with offline unit tests on cropped, cluttered, and negative image fixtures in `tests/fixtures/vision/`.
- [x] **M12.2** Offline CNN training pipeline & bundled compact model weights (`tools/train_vision/`, `assets/models/`): build a reproducible offline Python/PyTorch synthetic dataset generator & trainer using open-licensed SVG/diagram piece sets across diverse board themes (with last-move/check highlights, arrows, embedded coordinates, scaling, blur, JPEG compression, crop jitter, and colour/gamma augmentations), benchmark against real screenshots (Lichess, Chess.com, PDF/book diagrams), and export compact (~0.5–1.5 MB) GPL/CC0 weights + binary header/metadata & licence file into `assets/models/` for our minimal pure-Rust CNN architecture.
- [x] **M12.3** Minimal pure-Rust CPU CNN inference & 64-square tile classifier (`crates/vision`): implement a lightweight, zero-ML-dependency pure-Rust CNN forward pass loading the bundled weights lazily on first image paste via Luft's asset locator (`assets/models/`) so app startup stays ~1 s, running a single batched 64-tile pass into `64 × 13` softmax probabilities (`Empty` + 12 piece classes) in ~10–40 ms on CPU, with deterministic offline fixture tests and graceful error handling for missing/corrupt model files.
- [x] **M12.4** Chess priors, orientation inference & constrained legality repair (`crates/vision`, `crates/core`): add `PositionDraft::rotate_180()` in `crates/core` and implement Stage 3 post-processing turning `64 × 13` probabilities into a `RecognitionResult` + `PositionDraft` — White-bottom vs Black-bottom orientation scoring (pawn-rank & back-rank priors, flagging ambiguous endgames), constrained log-probability repair (no rank-1/8 pawns; exact 1 White King + 1 Black King optimal assignment), check-based side-to-move deduction, auto-pruned castling candidates, and per-square confidence/repaired flags, with thorough unit tests.
- [x] **M12.5** Clipboard image capture, image file import & background vision worker (`crates/app`): enable `arboard`'s `image-data` feature alongside `wayland-data-control`, extend `ClipboardSink` (`get_image()`) and `RecordingClipboard`, extend Smart Paste (`Ctrl+V`) priority (text FEN/PGN/URL -> local image file path / `file://` URI -> clipboard RGBA bitmap), add `File -> Import Position from Image...` (PNG/JPEG/WebP via `rfd`), and run recognition off-thread on a dedicated `VisionWorker` (`std::thread` + `mpsc`, lazy model load, request-ID cancellation) drained by the UI timer with non-blocking status feedback.
- [x] **M12.6** Board Editor recognition review UX, 180° perspective invert & crop fallback (`crates/app`, `ui/board_editor.slint`): always route recognized positions into `BoardEditorWindow` (and support `Ctrl+V` image paste inside the editor), highlighting low-confidence/repaired squares, adding a one-click **Rotate 180°** button (distinct from visual flip `F`), displaying a compact detected-board thumbnail + confidence/orientation notice banner, and providing an interactive **Adjust Crop** fallback (drag a rectangle over the pasted image to re-run Stage 2–3 when auto-localization misses heavily cluttered screenshots), feeding directly into **Load Position** / **Load & Analyze**.
- [x] **M12.7** Cross-platform model packaging, end-to-end tests & visual verification (`crates/app`, `.github/workflows/`, `README.md`): ensure `assets/models/` and its licence file are located by `locate_bundled_assets` and packaged across Linux, macOS, and Windows releases, add end-to-end headless tests (mock clipboard bitmap -> `VisionWorker` -> `BoardEditorWindow` -> `Load & Analyze`), benchmark latency (<250 ms typical) and startup impact, document image Smart Paste in `README.md`, and visually verify across Lichess, Chess.com, book diagrams, and full-screen screenshots.

**Done when:** Copying a screenshot of a 2D chessboard (cropped or embedded in a full screen, from Lichess, Chess.com, or a book diagram) and pressing `Ctrl+V` recognizes the position offline without blocking the UI, opens it in the Board Editor with low-confidence highlights, 180° perspective-invert, and crop adjustment, and loads cleanly into paused view or live engine analysis.

---

## M13: Fast Piece Move Animations

*(Scope: lightweight, non-blocking piece glide animations when stepping or scrolling through a game. Animations are purely visual overlays with zero idle overhead and instant preemption so rapid scrolling and keyboard tree navigation stay completely snappy.)*

- [x] **M13.1** Pure-Rust single-ply transition planner & animation state (`crates/app`): detect direct 1-ply forward and backward transitions between adjacent game-tree nodes (normal moves, captures, en passant, promotions forward/back, and Standard + Chess960 castling with up to 2 moving sprites) while snapping immediately on drag-and-drop moves, multi-ply jumps (`Shift+Left`/`Right`, distant move-list/eval-graph clicks, branch jumps), board flips, hover previews, and game reloads; implement lightweight ease-out interpolation state with instant preemption/cancellation and extend `project_squares` to hide only the 1–2 landing squares during flight, with thorough headless unit tests.
- [x] **M13.2** Zero-idle-overhead Slint sprite overlay & rapid-navigation wiring (`crates/app`, `ui/main.slint`): render at most 2 transient piece `Image` sprites above static pieces (beneath user drawings and engine arrows) driven purely by scalar progress on an on-demand short-lived timer (or native Slint animation) that runs only during the ~80–120 ms flight and stops completely at rest—never rebuilding the 64-square model mid-flight; wire single-ply keyboard, scroll-wheel, move-list, click-click, arrow-click, and `F1`–`F4` transitions with instant preemption under rapid input and immediate cancellation on drag start, flip, preview hover, promotion picker, or reload; verify smoothness and rapid-scrolling feel visually with the user.
- [x] **M13.3** Animation preference & TOML persistence (`crates/app`, `ui/preferences.slint`): confirm the persisted config options/durations (e.g., `off` / `fast` / `normal`) with the user, add backward-compatible `[board].move_animation` persistence via `patch_config_file`, and expose a compact selector in **Preferences → Board & Pieces** that applies live without restart, with config round-trip, headless Preferences tests, and visual verification.
- [x] **M13.4** Full-game analysis board-following animations (`crates/app`): animate single-ply forward/backward board steps (including castling and live preemption) while live-following a running Whole-Game Analysis (`BatchEvent::Started`, `BatchEvent::Progress`, and resuming Follow from 1 ply away) using the active `MoveAnimation` speed, while snapping on multi-ply jumps, batched multi-step drains, active hover previews, or `MoveAnimation::Off`, with headless tests.

**Done when:** Stepping or scrolling through a game plays a crisp ~80–120 ms piece glide (including castling, captures, and stepping backward) with zero idle overhead, instant preemption during rapid scrolling or key repeat, instant snapping on multi-ply jumps and drag-drop, and a live Preferences setting persisted in `config.toml`.

---

## M14: Zero-idle wakeups & lazy secondary windows

*(Scope: eliminate continuous idle polling timers and eager startup instantiation of hidden secondary Slint windows so Luft sits at true 0 wakeups/sec when idle and keeps startup/RAM minimal.)*

- [x] **M14.1** True zero-idle on-demand timers & lazy secondary windows (`crates/app`, `ui/main.slint`): track pending requests in `FileIoWorker::has_pending_work()`, replace the permanent 60 ms `file_io_timer` and 150 ms `engine_timer` loops in `main()` with strictly on-demand `background_poll_timer`, `engine_poll_timer` (including single-tick idle command flush), and event-driven one-shot `window_geometry_timer` triggered by Slint `changed width`/`height` callbacks, and lazily instantiate & wire `PreferencesWindow`, `EngineLogWindow`, and `BoardEditorWindow` on first open via `SecondaryWindows`/`UiHost`, with headless tests verifying zero timers and zero secondary windows at idle startup.

**Done when:** At idle startup, zero timers are running and zero secondary windows are instantiated; opening Preferences, Engine I/O Log, or Board Editor creates and wires each window lazily on first open; and background, engine, and resize-debounce timers stop immediately once work completes or returns to idle.

---

## M15: Interactive Search Controls (`searchmoves` Focus/Exclude & Show Threat)

*(Scope: Nibbler-style per-position `searchmoves` steering and one-key opponent threat inspection for both classical alpha-beta and MCTS engines — strictly transient/per-position with zero game-tree mutation, zero new dependencies, and clean cache isolation so restricted or null-move searches never pollute normal per-node analysis.)*

- [x] **M15.1** Core & engine `searchmoves` and null-move threat primitives (`crates/core`, `crates/engine`): extend `SearchRequest` with an optional filtered `searchmoves: Vec<String>` list (emitting `go ... searchmoves ...` in `SearchMachine` for both alpha-beta and MCTS), add a pure null-move position helper in `crates/core` (flipping side-to-move, clearing en passant, rejecting in-check and game-over positions, producing a Chess960-safe FEN for `SearchRequest::for_threat`), and isolate restricted/threat results from normal per-node `AnalysisCache` entries, with deterministic unit tests.
- [x] **M15.2** Interactive `searchmoves` Focus & Exclude workflow (`crates/app`, `ui/main.slint`): add per-position `SearchFocus` state (Focus subset vs Exclude set of legal UCI moves, auto-resetting on navigation/game replacement), wire `Action` variants to focus/exclude moves from analysis-panel line rows (context menu or inline actions) and quick-exclude top move, show a compact active-filter pill banner in the analysis header with one-click **Clear**, adapt engine arrows/panel to reflect the active filter (gracefully pausing with a hint if all legal moves are excluded), and cover with headless tests.
- [x] **M15.3** One-key "Show Threat" (`T`) null-move analysis (`crates/app`, `ui/main.slint`): wire `Action::ToggleThreat` (default remappable shortcut `T` + Engine/View menu entry) to run a transient null-move opponent search on the displayed position without mutating the game tree or overwriting cached node evals; render the opponent's top threat as a distinct crimson/red threat arrow on the board with a compact threat readout in the analysis header; handle in-check / game-over positions cleanly with a non-fatal status note; auto-clear or refresh cleanly on navigation, move play, board edit, or `Esc`, with headless tests.
- [x] **M15.4** Keymap, cheat sheet, docs & visual verification (`crates/app`, `README.md`): confirm exact shortcut defaults (`T`, quick exclude/clear) with the user, register them in `Keymap`, Preferences → Shortcuts, and the `?` cheat sheet, document `searchmoves` Focus/Exclude and Show Threat in `README.md`, and verify end-to-end across Stockfish and Lc0 transcripts plus visual check with the user.

**Done when:** Users can interactively focus or exclude candidate moves via `searchmoves` and toggle one-key opponent threat analysis (`T`) on any non-check position with both Stockfish and Lc0, without mutating the game tree or polluting normal cached evaluations.

---

## M16: Offline ECO Opening Classification

*(Scope: strictly offline, zero-database, zero-new-crate opening name recognition using the public-domain CC0 Lichess `chess-openings` dataset and `shakmaty`'s built-in Polyglot Zobrist hashing for automatic transposition detection — zero network traffic, zero startup penalty, zero idle wakeups. Online opening explorers are explicitly out of scope per Luft's offline-first philosophy; local Polyglot `.bin` opening book browsing / Layer 2 is deferred to a future post-v1 milestone.)*

- [x] **M16.1** Core ECO opening classifier & bundled CC0 dataset (`crates/core`, `assets/openings/`): bundle the CC0 Lichess `chess-openings` TSV dataset into `assets/openings/` (with its licence file in `assets/licenses/`), and implement a pure, UI-free, transposition-aware `OpeningIndex` in `crates/core` keyed by `shakmaty::zobrist::Zobrist64` (`EnPassantMode::Legal`) with a `GameTree` deepest-match lookup helper (walking from the active node back to root so leaving book preserves the last named opening, and returning `None` cleanly for unmatched/custom/Chess960 positions), with deterministic offline unit tests covering standard lines, transpositions, out-of-book persistence, Chess960, and malformed input handling.
- [x] **M16.2** Passive ECO opening strip, config toggle, packaging & visual verification (`crates/app`, `ui/main.slint`, `ui/preferences.slint`, `.github/workflows/`, `README.md`): lazily load `assets/openings/` via `locate_bundled_assets` (keeping startup fast and idle wakeups at 0), add a backward-compatible `show_opening_name` TOML preference (default `true`, persisted via `patch_config_file`) exposed in Preferences/View, render a subtle passive 1-line `ECO · Opening Name` strip in the right panel (hidden cleanly when unmatched), ensure `assets/openings/` and its CC0 licence are packaged across Linux, macOS, and Windows releases, document offline ECO recognition in `README.md`, and complete visual verification with the user.

*(Deferred: local Polyglot `.bin` opening book reader & collapsible explorer drawer — Layer 2.)*

**Done when:** Stepping through a standard game displays the accurate ECO code and opening name offline (including across transpositions and after leaving book), hides cleanly on unmatched/Chess960 positions, can be toggled via Preferences/View and persisted in `config.toml`, ships with its CC0 licence in all release packages, and keeps startup fast with zero idle wakeups and zero network calls.

---

## M17: Safe & Instant

*(Scope: no silent loss of user work, and engine feedback that feels immediate, with zero new crates and zero idle wakeups preserved. Baselines from the 2026-12-21 audit (Stockfish, 3 threads): 229 ms median from navigation to first arrow at the 150 ms engine poll versus 46 ms at 30 ms; 40-ply warm batch at 100 ms/move 6.2 s versus 4.3 s at a 5 ms poll.)*

- [x] **M17.1** Fix the save-completion race (`crates/app`): `handle_pgn_saved` must only assign the file path and clear `dirty` when the completed save belongs to the currently loaded store, so replacing the game while a direct save or Save As dialog is in flight can never make the next `Ctrl+S` overwrite the old file with the new game; add regression tests for `SavePgn` and `SavePgnAs` followed by New Game, Open, and paste, and for edits made to the same store while saving.
- [x] **M17.2** Undo/redo for game edits (`crates/app`, `crates/core`): add `Action::Undo`/`Redo` (`Ctrl+Z`/`Ctrl+Y`, confirmed by the user on 2026-12-21) with a bounded history covering added moves, deletions, promotions, comments, NAGs, drawings, and auto-annotation removal, coalescing consecutive typing in one comment and grouping a whole-game analysis run into one step; restore the displayed node, keep `dirty` correct relative to the last save, leave text-field undo untouched, and guarantee cached analysis is never shown for a reused `NodeId`; add Edit menu entries, keymap/cheat-sheet entries, and headless tests.
- [x] **M17.3** Undo game replacement & close guard (`crates/app`): make New Game, Open, Smart Paste, link import, and Board Editor load undoable by retaining the previous store (including file path, active game, and `dirty` state) instead of showing confirmation dialogs, and prompt **Save / Discard / Cancel** only when closing the window with unsaved changes (closing after a successful save; staying open if the save fails or is cancelled), also warning with **Go Back / Discard / Cancel** when only a replaced game is unsaved (confirmed by the user on 2026-12-21), with headless tests.
- [x] **M17.4** Event-driven engine wakeups (`crates/engine`, `crates/app`): replace the fixed 150 ms engine poll with a coalesced UI wakeup sent by the engine worker through a UI-agnostic callback, so `bestmove` -> next `go` transitions run immediately for interactive and warm batch searches; paint the first result of a new position at once and throttle later repaints to ~100–150 ms; update the timer rule in `AGENTS.md`, and test coalescing, throttling, and zero wakeups at idle.
- [x] **M17.5** Keep earlier analysis when revisiting a node (`crates/app`): for alpha-beta engines, keep showing the cached lines, arrows, eval bar, and graph point until the new search reaches the cached depth (or finishes) instead of clearing them on `Started`, with the header making clear that the search is catching up; still invalidate on engine switch, eval-affecting option changes, and `MultiPV` changes, and leave MCTS, `searchmoves`, and threat behaviour unchanged, with deterministic tests.
- [x] **M17.6** Leaner release profile (`Cargo.toml`): enable `strip`, `lto = "fat"`, and `codegen-units = 1` for release builds, confirm all three packaging scripts and the release workflow still work, and record binary size, build time, and the `perf_stress_benchmark` result before and after (audit: 59 MB unstripped, 43 MB stripped, 36 MB stripped with LTO; clean build 79 s -> 175 s).

**Done when:** No New Game, open, paste, import, delete, or window close can silently lose unsaved work or redirect a save to the wrong file; the first arrow after navigating appears in under ~50 ms median with Stockfish; a warm 40-ply batch at 100 ms/move finishes in under ~4.6 s; revisited nodes never flash empty; and idle wakeups remain at zero.

---

## M18: Everyday Comfort

*(Scope: small usability improvements for reviewing real games, without databases, online explorers, tabs, or new crates. `main.rs` is split first because every later task touches it. Confirm new shortcuts, config keys, and visual placement with the user before implementing each task.)*

- [x] **M18.1** Split `main.rs`, part 1 (`crates/app`): move the ~8,600 lines of tests and the callback wiring (`wire_*` functions) out of `main.rs` into focused modules, as pure code moves with no behaviour change and the same set of tests passing.
- [x] **M18.2** Split `main.rs`, part 2 (`crates/app`): move `UiController` method groups (engine/batch, preferences, Board Editor/vision, board/move-list sync, import/file I/O) into separate modules, leaving `main.rs` with startup and shared types, again without behaviour changes.
- [x] **M18.3** Resizable side panel (`crates/app`, `ui/main.slint`): replace the fixed 340 px cap with a draggable divider that has sensible minimum board and panel sizes, resets on double-click, and persists its width in `[window]` via `patch_config_file`; let engine lines and the status text use the extra width.
- [x] **M18.4** Players, result & clocks (`crates/app`, `ui/main.slint`): show a compact name/rating line for each side beside the board, following board flips, with the result and the clock at the displayed node from `[%clk]`; hide it cleanly when the data is missing, and add a persisted on/off toggle in Preferences and the View menu.
- [x] **M18.5** Jump to next/previous mistake (`crates/app`): add remappable actions and Navigate menu entries that step through main-line moves marked `?!`, `?`, or `??` (manual or generated), with a short status note when there are none, and headless tests.
- [x] **M18.6** Faster multi-game files (`crates/app`, `ui/main.slint`): add remappable next/previous game actions and a type-to-filter field in the game picker (players, event, date, result) with keyboard selection, staying responsive on a 1,000-game PGN.
- [x] **M18.7** Open PGNs from outside the app (`crates/app`, `assets/`, `scripts/`): accept a PGN path as a command-line argument, loaded off the UI thread with friendly errors, and register the PGN file type for Linux (`MimeType`, `Exec=luft %f`); investigate macOS and Windows "Open with" and window file drop, documenting anything Slint does not support.
- [x] **M18.8** One-click engine setup (`crates/app`, `ui/preferences.slint`): when no engine is configured, look for Stockfish and Lc0 on `PATH` and in common install folders off the UI thread and offer to add them, never adding or launching one without a click; suggest `Threads` and `Hash` values based on the machine for new alpha-beta profiles, shown before they are applied.

**Done when:** `main.rs` contains only startup and shared types; the side panel resizes and remembers its width; an imported game shows players, result, and clocks; mistakes and games can be stepped through from the keyboard; `luft game.pgn` opens the file; and a fresh install with Stockfish on `PATH` can start analysing without browsing for a binary.

---

## M19: Learn from Your Games

*(Scope: after a whole-game analysis, see how the game went at a glance and retry your own mistakes. Everything stays in the main window and is one key or click away. Not included: new windows or dialogs, new config keys, new crates, new PGN tags, saved progress, training statistics, spaced repetition, puzzle collections, and reports across several games. Zero idle wakeups are preserved. The user's choices are in `DECISIONS.md`.)*

- [x] **M19.1** Game report calculation (`crates/core`, `crates/app`): add a pure function giving, per side, an accuracy percentage (Lichess's published per-move curve applied to the `E` lost, then a plain average) and the number of `?!`, `?`, and `??`. Take evaluations from the same place as the eval graph (cache, then `[%eval]`, then game end), sharing that lookup instead of copying it, and count the same marks as the `M` key, so report, graph, and mistake jumps always agree. Return no report while any main-line position lacks an evaluation (the standard starting position counts as +0.15 without one, as PGN files never carry it). Unit tests cover both sides, mates, custom start positions, and incomplete games.
- [x] **M19.2** Report strip (`crates/app`, `ui/main.slint`): show one compact line per side directly above the eval graph with accuracy and mistake counts. It appears by itself once the game is fully evaluated, including imported games that already carry evaluations, and takes no space otherwise. It follows undo, game switches, and removed annotations. Headless tests and a visual check at the narrowest panel width.
- [x] **M19.3** Retry session (`crates/app`): add the UI-free logic in its own module, with `Action`s to start, answer, show the solution, go to the next mistake, and stop. A session walks through one side's main-line moves marked `?` or `??` (not `?!`) and shows the position before each; a status note explains when there are none. Answers never change the game tree, the undo history, or the unsaved marker. The best move comes from the cached analysis or the saved best line and counts as found at once; a move that ends the game in checkmate always counts. Replacing, switching, or editing the game ends the session. Headless tests.
- [x] **M19.4** Retry in the main window (`crates/app`, `ui/main.slint`): start with the Retry button on a side's line in the report strip, or with `R` (remappable) for the side at the bottom of the board. During a retry, `Space` shows the solution, then goes to the next mistake. While a mistake is open, a small card replaces the engine lines and move list ("You played 14. Bd3. Find a better move."), and everything that gives the answer away is hidden or disabled: arrows, eval bar, line previews, `F1`-`F4`, show threat, comments, and variations. Moves are entered on the normal board; a wrong one snaps back with a short note and can be repeated. The solution appears as an arrow with its line. After the last mistake the card shows "4 of 6 found". `Esc` leaves at any time and restores the previous view, position, and engine state. Headless tests and a visual check.
- [x] **M19.5** Accept other good moves (`crates/engine`, `crates/app`): when the answer is neither the known best move nor already analysed, compare it with the best move in one short search limited to those two moves (`searchmoves`, at most about 1 s), so both scores come from the same search. Accept it if it loses less than the `?!` threshold. Reuse the running engine, keep results out of the normal analysis cache, restore `MultiPV` afterwards, and drop the search on skip or exit. Without a working engine only the known best move is accepted, the card says so, and mistakes without a known best move are skipped. Tests use Stockfish and Lc0 transcripts; add both features to `README.md`.
- [x] **M19.6** Show the answer on the board (`crates/app`; requested by the user in the milestone review): an answer stays on the board as played, with the last-move highlight, while the engine checks it, and a correct one until the next mistake or `Esc`. A wrong one snaps back. "Show solution" keeps the position before the mistake with an arrow. The game, undo history, and unsaved marker stay untouched. Headless tests and a visual check.

**Done when:** After a whole-game analysis the report is visible without another click; one key or click starts retrying; a full retry round can be played with the board and keyboard alone without revealing an answer early; `Esc` always returns to exactly where you were; the saved PGN and `config.toml` are unchanged by a retry round; and startup time and idle wakeups are unchanged.

## M20: Fix and Slim Down

*(Scope: fix what the code audit of 2026-12-23 found, then make both the download and the code smaller. Order: bugs, binary size, UI cleanup, small features. Cleanup tasks (M20.6 to M20.12) change no behaviour, shortcuts, config keys, or looks; compare screenshots of every window before and after. Line savings are estimates, not targets. Not included: opening book explorer, move sounds, file drop, 3D boards. The user's choices are in `DECISIONS.md`. After M20.5, offer the user a release; the cleanup does not hold it up.)*

- [x] **M20.1** Crashes and lost arguments (`crates/app`): `strip_pgn_suffix` (`link_import.rs`) and `is_hidden_uci_option` (`preferences.rs`) cut text at a fixed byte and panic inside a multi-byte character, for example when pasting `https://lichess.org/study/éabc` or with an engine option named `线程数量`; use `str::get`. `parse_cli_args` drops backslashes, so leaving the arguments field unchanged turns `C:\lc0\nets\big.pb.gz` into `C:lc0netsbig.pb.gz` in `config.toml`. Whatever `format_cli_args` shows must parse back to the same arguments, and a typed Windows path keeps its backslashes. Tests for all three, including network paths, spaces, and quotes.
- [x] **M20.2** Readable menu, visible move, no console window (`ui/*.slint`, `crates/engine`): on Linux with a light desktop theme the menu bar is black on dark, because Luft never sets Slint's colour scheme; set `Palette.color-scheme` to dark in every window. Starting the engine shrinks the move list without scrolling, so the current move can slip out of view; call `ensure-move-visible` again when the list's visible height changes. On Windows, start engines with `CREATE_NO_WINDOW` (both spawns in `process.rs`); this was found by reading the code and needs a Windows computer to confirm. Headless test for the scrolling and a visual check with a light theme.
- [x] **M20.3** Save through symlinks (`crates/app`): `write_atomically` (`config.rs`) and `write_pgn_file` (`file_io.rs`) are near copies that replace a symlink with a normal file, so the original never gets the change. Use one helper that writes to the link's target, keeps the file's permissions, and syncs before renaming. Tests with a symlinked config and PGN file.
- [x] **M20.4** PGN files with bad games (`crates/core`, `crates/app`): one illegal move or unsupported variant rejects the whole file. Open the readable games and say how many were skipped, with the number and reason of the first. While games are missing, Save asks for a new file like Save As, so the original cannot be overwritten without them. Paste and link import skip in the same way. If no game is readable, keep today's error. Tests for file, paste, import, and saving.
- [x] **M20.5** Smaller binary (`Cargo.toml`, `crates/app`): turn off Slint's unused `system-tray` feature, use `rustls` with `ring` instead of `aws-lc-rs`, and optimise all but the time-critical dependencies for size. The tested settings are in `DECISIONS.md` (M20.5); expected on Linux x86_64: 36.9 MB -> about 30.1 MB. Compare `perf_stress_benchmark` and the `luft-vision` benchmarks with the old build, and try a live link import from Lichess and Chess.com. Set `rust-version = "1.97"` (needed by `shakmaty` and `pgn-reader`; the plan said 1.95) and correct "Rust 1.85+" in `README.md`.
- [x] **M20.6** Shared UI parts (`crates/app/ui`): add one file with a colour palette and the parts that exist several times: button (five near copies), dialog frame, row of options, and text field. Convert the small windows first: engine log and board editor. Merge colours only where nobody can tell them apart; ask before any visible change.
- [x] **M20.7** Preferences on the shared parts (`ui/preferences.slint`): replace its own buttons, option rows, text fields, and colours.
- [x] **M20.8** Main window on the shared parts (`ui/main.slint`): convert the panel and the six dialogs, and write repeated blocks once (columns of the shortcut help, White and Black move cells, right-click handling, NAG buttons). Two visible changes are allowed (`DECISIONS.md`, M20.8): all text fields get the selection colour and the edge click of the dialogs, and the board editor and Preferences share one dropdown. Estimate for M20.6 to M20.8 together: 2,500 to 3,500 of 12,100 lines.
- [x] **M20.9** One menu table (`crates/app`): build the menu bar from one Rust table with title, action, enabled, checked, and shortcut. It replaces 665 lines of `MenuBar`, the `MenuShortcuts` struct, and the second menu in `menu.rs` that only tests use, so the tests check the real menu. Slint 1.19.1 accepts `for` with a shortcut from the model, but no custom component inside `Menu`. Titles, order, and the shortcuts that pause while typing stay the same.
- [x] **M20.10** Shorter wiring (`crates/app/src/wiring`): replace the 206 near-identical callback blocks with a small helper, and let the handlers for Threads, Hash, MultiPV, and similar options use the generic UCI option path. Estimate: 1,300 to 1,600 lines.
- [x] **M20.11** One path for settings (`crates/app`): a new yes/no setting touches about ten places. Replace the `ConfigStore::set_*` functions and the long `persist_preference` with one update that writes only changed keys, and let `AppState` hold the config values instead of copies. File format and the user's comments in `config.toml` stay as they are.
- [x] **M20.12** Dead code and checks: remove the public items that only tests use (about 75) or move them into the tests, the M0.1 leftovers in `main()`, and the `log` calls in `crates/engine`, which nothing receives (the Engine I/O Log shows the raw traffic; adjust the sentence in `AGENTS.md`). Write the position error messages (`fen.rs`, `draft.rs`) and the piece conversions (`classify.rs`) once. Run clippy with `--workspace` in `check.sh` and CI, and fix the four warnings it shows.
- [x] **M20.13** Small comforts (`crates/app`): add File -> Open Recent; `luft --version` and `luft --help` print and exit without a window; success messages such as "Opened game.pgn" disappear after a few seconds with a one-shot timer, while errors and messages with a button stay. Ask the user first where recent files are stored, as this is a new saved value (proposal: the last eight in `config.toml`).
- [x] **M20.14** Keyboard stays out of the comment behind a dialog (`ui/main.slint`; found in M20.8, done before M20.9 at the user's request): with a dialog open, Tab reached the comment field behind it, and typing changed the comment of the game. Test with all five dialogs that the user opens.
- [x] **M20.15** Arrow keys in an open menu (`crates/app`; found in M20.13, done at the user's request): with a game loaded, Left, Right, Up, and Down went to the board while a menu was open, so Right stepped through the game instead of opening a submenu. Test with a real open menu.

**Done when:** none of the bugs above occurs any more, and each has a test where one is possible; a PGN with a bad game opens and cannot lose games on saving; the Linux binary is about 30 MB with no measurable loss of speed; after the cleanup the app looks and behaves as before with clearly less code; and startup time and idle wakeups are unchanged.

## M21: Nibbler Layout

*(Scope: a second window layout, switchable in the settings. Classic is today's window and stays as it is. Nibbler puts the eval graph and, under it, the moves as running text below the board, across the full width; everything else stays beside the board. Start after M20, because M20.8 rewrites `main.slint`. The user chose this look (variant B) from mockups; choices, sizes, and prototype findings are in `DECISIONS.md` ("M21 plan", "M21 prototype"). Not included: Nibbler's FEN field, coloured moves, and its colours.)*

- [x] **M21.1** Eval graph in a wide panel (`ui/main.slint`): with the side panel dragged wide, for example to 700 px, the curve covers only part of the plot, while dots and cursor use the full width, because the three `Path`s keep the shape of their 1000 x 200 view box; set `fit: fill`. The graph of M21.3 is wider still. Compare pictures at the normal width and at 700 px.
- [x] **M21.2** Parts placed by layout (`ui/main.slint`): every part of the side panel still exists once, and only its position and size depend on the layout. The panel's column gets an empty slot, and one area with the opening name, the moves, the report, and the graph lies over it. Nothing changes visibly: screenshots before and after are identical to the pixel (start position, game, variation, retry, large and smallest window).
- [x] **M21.3** Nibbler layout and its settings (`crates/app`): `[window].layout` = `"classic"` (default) or `"nibbler"`, switched in Preferences -> General and View -> Layout; both save at once, and there is no default shortcut. Below the board: the report on the left, the graph beside it, then the moves (still in two columns) with the opening name above or below them, as set. Beside the board: engine, engine lines, messages, comment, NAG buttons, and navigation; the comment field takes the height that is left. Dragging the gap above the lower area saves `[window].bottom_height`; a double-click removes the key again (automatic height). `panel_width` stays for Classic. Without a graph and a report, the moves get their place, and the board keeps its size. `save_window_geometry_now` replaces the whole `WindowConfig`, so saving the window's size must not reset the layout. Tests: both keys survive a restart and a change of the window's size, a config without them opens Classic, dragging and double-click, and switching keeps the game, the current move in view, and a half-typed comment.
- [x] **M21.4** Moves as running text (`movelist.rs`, `ui/main.slint`): in the Nibbler layout, all moves in PGN order, the main line bright and bold, variations grey in brackets. Clicking, right-click menu, NAG signs, and comment dots work as in the two columns, and the current move is always in view, also after the area changes its height. Slint's `FlexboxLayout` wraps the text, so no new crate is needed. Tests for order, brackets, and move numbers in nested variations, and for the current move staying in view.
- [x] **M21.5** Comment field, engine lines, retry, small windows (`crates/app`): in the Nibbler layout, the comment field is as high as in Classic (108 px), lies at the bottom above the navigation, and grows with its text up to 40% of the height beside the board; the free height goes to the engine lines, and without an engine a faint hint names the key that starts it (user, from pictures, 2026-12-23). Engine lines run over two rows where three such lines fit, and all lines are shown where there is room. While retrying, the card appears beside the board, a note replaces the moves, and the graph is hidden. A lower area under 174 px has no graph and puts the report in one line, so at least two lines of moves fit; in low windows the area gets lower too, so at 640 x 420 the board has 176 px instead of 144 (user). In a list lower than one row, the current row stays in the middle and no longer shifts with every step (Classic too). Tests for the heights, the second row, the graph's limit, the retry card in the smallest window, and stepping in the low list. Then ask the user to check both layouts by eye. Added after the check by eye (user): with Lc0, `+`/`-` set how many moves are listed (`[analysis].mcts_lines`); the accuracy panel is beside the board, above the comment, instead of left of the graph, except where the side panel is too low for it.
- [x] **M21.6** Eval graph beside the board (`ui/main.slint`; Nibbler layout only; wish of the user 2026-12-23, who knows it like this from Nibbler), first as a trial on a branch. From pictures the user chose: the graph above the accuracy panel, and a larger board with the 92 px that become free below it (792 px instead of 704 at 1469 x 1165, 456 instead of 368 at 1020 x 700). The graph is one component, `EvalGraphPanel`, used in both places. It is beside the board from 469 px of height there, otherwise in the strip above the moves with the 174 px rule. The automatic height of the lower area depends only on the window, so the board keeps its size when a game gets or loses its graph; a `bottom_height` set by dragging is kept. Tests: the graph's place on both sides of the limits, the buttons for stepping in view with everything at once, clicking and dragging, and the board's size with and without a graph. Classic is identical to the pixel. The user confirmed the look and keeps this version (2026-12-23); the branch is merged into `main`.
- [x] **M21.7** Rewrite `README.md` (requested by the user 2026-12-23): bring it up to date with everything since it was last written, not only by adding to it: both layouts with a new picture of each, the features and settings of M17 to M21, and the current shortcuts, requirements, and download size. Every statement was checked against the app, and all pictures are new (`docs/screenshots`). The user decides about the release.

**Done when:** the layout switches without a restart, and both settings survive one; everything Classic can do also works in Nibbler; Classic looks as before, apart from the graph in a wide panel; stepping through a game with 600 half-moves (variations included) stays smooth; and startup time and idle wakeups are unchanged.

---

## M22: Paste Anything

*(Scope: whatever chess content the user copies, `Ctrl+V` opens it. If only a part is readable, Luft opens that part and says what is missing. Part 1 (M22.1 to M22.4) is text, links, and files and needs no training; part 2 (M22.5 to M22.12) is images; M22.11 and M22.12 come before M22.10; M22.13 is an extra, M22.15 (an unreliable test) comes after M22.10, and M22.14 (`README.md`) comes last. After M22.4, offer the user a release. Measurements of 0.2.0 and the user's choices are in `DECISIONS.md` ("M22 plan", "M22 baseline"). Not included: moves from the middle of a game added to the current position, window file drop, and the entries under "Future growth". Pasting stays one undoable step without questions, and nothing is sent anywhere except the download of a link the user pastes.)*

- [x] **M22.1** Find chess in any text (`crates/app/src/paste.rs`, `crates/core`): today the whole clipboard must be exactly one FEN, link, or PGN. Search the text instead: FENs after a label, in a sentence, in quotes, backticks, or Markdown, over two lines, with typographic dashes, without the last fields, as EPD or as a UCI `position` command; links inside text; and boards drawn as text (ASCII, Unicode pieces, "White: Kg1, Qd1 ..."). A normal PGN still goes the old way first, so nothing that works today changes; a FEN or link inside a PGN header or comment is not a find of its own. Several finds open as a list in the game picker, in the order of the text, with labels that tell positions apart ("Position 2, Black to move"); several links are fetched one after the other into one list, with a limit. Text without chess still fails with one clear message. Add a table test that reads `tests/fixtures/paste/cases.txt`; cases of later tasks are listed in the test as not working yet.
- [x] **M22.2** Forgiving moves (`crates/core`, `crates/app`): for pasted text, accept figurines (`♘f3`), piece letters of other languages (at least German, French, Spanish, Italian, and Dutch), `e2e4`, `Ng1-f3`, and `0-0`. English is tried first; another language counts only if it makes more moves legal, because letters overlap (`R` is a rook in English and a king in French). Comments and headers stay untouched. A pasted game with an illegal move opens up to that move, and the message names it ("Stopped at 4. Qh8: not a legal move"); variations behave the same way. This changes M20.4 for pasted text only: opening files and link import still skip such games, so saving cannot lose anything. Tests per notation, for mixed text, and for speed on a PGN with 1,000 games.
- [x] **M22.3** More links (`link_import.rs`, `link_fetch.rs`): Lichess `/analysis/...` and `/editor/...` and Chess.com `/analysis?fen=...` open their FEN offline, including Chess960 and the side at the bottom. Lichess puzzles load the game up to the puzzle position with the solution as the following moves; old numeric puzzle links no longer exist at Lichess, so say that. Lichess broadcasts load a round, or one game of it. Endpoints are under "Link import endpoints". For Chess.com puzzles and events, look for a public way first; without one, say clearly what to copy instead. A link to a picture (PNG, JPEG, WebP) on any website is downloaded and recognised like a pasted picture (user): only on paste or through File -> Import from Link, one plain request without cookies, with a time limit, a size limit, and a check that it really is a picture; the status line names the website. Offline tests with recorded answers, live tests behind `#[ignore]`.
- [x] **M22.4** Copied files (`crates/app`): a `.pgn` file copied in the file manager, or pasted as a path or `file://` address, opens like File -> Open, so Save writes to it. Read the clipboard's file list (`arboard` 3.7 has `file_list()`), because Windows and macOS do not offer copied files as text; the same list serves pictures. With several files, open the first PGN or picture and say so, as on the command line (M18.7). Pictures embedded as `data:image/...` are decoded without a download. Tests with a fake clipboard; ask the user to try it on Windows. Then offer a release.
- [x] **M22.5** Honest image test (`crates/vision`, `tools/train_vision`): all pictures so far are generated, and 5 of them are the whole board test. Add one command that measures complete boards through the real Rust code: a renderer writes boards with their FEN, and a small example program in `crates/vision` scores them. It reports boards fully right, wrong squares, boards not found, wrong boards rated sure, side to move, and time per picture, by piece set and by picture type (highlights, arrows, blur, tilt, tiny, cut off), and finishes in about a minute by using all cores. Test material: Lichess piece sets that are not in the training, fetched at a fixed commit into a folder outside the repository and split into one group for choosing a model and one that is only measured at the end; and real screenshots with their FENs, also outside the repository, because it is public. **They are shared out (user, 2026-12-27):** 51 are collected in `~/Pictures/luft-screenshots` (`SOURCES.txt`, `positions.txt`): 27 from Chess.com, chess programs, and books, and 24 of the user's from YouTube Shorts. Of those, 11 `clear` ones count as normal boards; the 11 `hard` ones (covered, cut off, tilted, colours lost) and 2 `3d` ones only have to be marked as unsure or not found, never rated sure. Read missing FENs by eye, never with Luft, and let the user check unclear ones. Record the numbers of the current model in `DECISIONS.md`.
- [x] **M22.6** Side to move from the picture (`crates/vision`): today White is assumed unless a king is in check, which is right on 55% of the test boards. Find the two squares with the highlight of the last move by comparing each square's background with the other squares of its colour; the piece on one of them has just moved, so the other side is to move. Check still wins over the highlight. A single highlighted square, arrows, coloured circles, or more than two marked squares (except castling) give no answer. If nothing is found, test on the real screenshots whether "the side at the bottom" is a better guess than White. The board editor says where the answer comes from. Tests for both colours, both orientations, castling, captures, and boards without a highlight.
- [x] **M22.7** Better training pictures (`tools/train_vision`, `assets/models/`): keep the network and change only what it learns from, so the result is a new weights file. Add piece shapes: many more generated sets, distorted versions of the free sets (line width, proportions, fill), chess symbols from freely licensed fonts, and the Lichess sets `totoy` and `papercut` (CC BY 4.0); check every licence and list it in `assets/models/LICENSE`. Sets with a non-commercial or unclear licence are only for testing, never for training. Copy what goes wrong most in M22.5: pawn and bishop, king and queen, and White and Black mixed up. In books, the pawns of one common printed font are read as knights (`book-03`, `04`, `09`, `12` of the real screenshots). First run `uv sync --project tools/train_vision` (3.2 GB). Note the training time. Accept the new weights only if they are better on the group for choosing and not worse on the trained sets and the real screenshots.
- [x] **M22.8** Look at the whole board (`tools/train_vision`, `crates/vision`): each square is judged alone today, although all pieces on a board come from the same set. Compare the squares with each other: first without new training, by grouping squares that look alike and deciding for the group; if that is not enough, train on whole boards with a small extra layer (new `.lvis` version, old files stay readable). Keep only what clearly improves M22.5. Limits: weights up to 2 MB, a picture under 250 ms. Measure the final group of piece sets once, at the end.
- [x] **M22.9** Several boards in one picture (`crates/vision`, `crates/app`): a book page or puzzle sheet opens as a list of positions in reading order, in the same list as in M22.1. `localize_board` already returns other places without overlap (`alternates`); accept them only if they pass the same checks as the first, so piece palettes, thumbnails, and move lists do not become boards. Boards that are not sure are marked in the list and open in the board editor for review. Show the user a picture of the list before building it. A picture with one board behaves as today.
- [x] **M22.11** New test sets (`tools/train_vision`): the final group was measured in M22.8 and is used up, and Lichess has no other sets. The new data is described in `tools/train_vision/TEST_DATA.md` and goes to `~/Pictures/luft-test-sets`; another agent may collect it in parallel. If it is missing or incomplete, collect it in this task. Check it for completeness, copies of known sets, and readable positions. In `board_test.py`, the old final group joins `choosing` (26 sets), and the new sets and screenshots are the new final group, measured only with `--final`; it must also read PNG. Record the numbers of the current weights for the new `choosing` group (about 85%, from M22.8). Do not score the new final group yet, only check that its pictures are drawn correctly. Result: 20 sets and 29 pictures (28 boards on 25 of them; the other 4 cannot be read completely, on purpose); `choosing` starts at 84.8%.
- [x] **M22.12** More varied training pieces (`tools/train_vision`, `assets/models/`): M22.7 copied the mistakes of the choosing group, so its shapes are too similar. Add more basic shapes, above all for king, queen, and bishop, which are swapped in most wrong boards rated sure (`cooke`, `monarchy`, and `riohacha` are ordinary sets and only 53% to 69% right); more colours, such as dark red and ivory, as the invented sets only have greys with a brown or blue tint; and boards with figures that nobody can name, so that the network learns to be unsure. Try with `train_boards.py` first (5 minutes), then both steps (31 minutes). Accept the new weights only if `choosing` improves by more than 4 points, the trained sets and real screenshots are not worse, and fewer wrong boards are rated sure. Then measure the new final group once, with the old and the new weights. Covered boards and the limits for "sure" stay in M22.10. Result: `choosing` 88.6%, final group 79.4% to 82.9%, wrong boards rated sure 14 to 5 and 8 to 3. The conditions were missed narrowly (trained sets 97.6%, one real screenshot fewer, two fewer in the final group, all old book pages); the user accepted the weights anyway (2026-12-27).
- [x] **M22.13** Two piece sets of our own (`assets/pieces`; user, 2026-12-27): the shape generator of M22.12 also draws pretty sets. **Elephant** (the bishop is an elephant) and **Jester** (the bishop is a jester's hat) are bundled, so there are 16 sets. They need the weights of M22.12: with the older ones, Luft misreads pictures of them.
- [x] **M22.10** Straight to the board (`crates/vision`, `crates/app`): make "sure" trustworthy, then use it. In 0.2.0, 18 wrong boards were rated sure, all from one piece set (`governor`, knights read as rooks). Set the limits from the results of M22.5 instead of by hand. A window over the board also counts as sure today, because covered squares look empty (37 of 106 in M22.5): such boards must become unsure. Then `fast_image_paste` is on by default (user), and a value saved in `config.toml` stays. The message after loading offers "Review" for the board editor and, if the side to move is only assumed, a button to change it; confirm the wording and place with the user. `README.md` and the release follow in M22.14.
- [x] **M22.15** A test that fails now and then (`crates/app/src/tests/windows.rs`; user, 2026-12-27; before M22.14, because it can stop the checks of a release): `headless_low_nibbler_area_shows_moves_instead_of_the_graph` often fails when all tests run at once, and passes alone. On GitHub it failed once on Windows (run 52144023827, first attempt) and passed in the second. There, the current move was not below the strips above the moves (`windows.rs:1316`, height 0, step 0), right after the jump to the first move. Find the cause first: if the app itself can show the move list in the wrong place for a moment, repair the app; if only the test reads the picture too early or depends on other tests, repair the test. Do not just repeat it, wait longer, or loosen the check. Done when it passes 50 times in a row together with all other tests of `crates/app`, and once on Windows on GitHub. Result: only the test was wrong. It expected the strip with the opening name, whose names are read in the background; when that took 50 ms longer, there was no strip yet. It now brings its own names. It passed 52 times in a row with all other tests of `crates/app`, four runs side by side, and on Windows on GitHub (run 52156724685).
- [x] **M22.14** New `README.md` with Smart Paste in front (user, 2026-12-27; after M22.10, because the text and pictures need its final behaviour): Smart Paste is what makes Luft stand out, so it comes directly after the introduction and before the layouts, as one section instead of today's four places (link, text, and file under "Games", and "Positions from pictures"). One picture shows it at a glance: something copied on the left, the finished board in Luft on the right; then a short list of what `Ctrl+V` understands (screenshots, book pages with several boards, links, FEN or PGN inside any text, files), and one honest sentence about what it cannot read. **Keep it concise and easy to skim:** shorter than today (2,553 words; aim for 2,000 at most), short lists instead of paragraphs, details that the app explains itself left out, and no more pictures than today (8, together 1.2 MB). Take all pictures again with `tools/ui/pictures.py`: 16 piece sets, and the preferences and messages of M22. Show the user the new order and the Smart Paste picture before writing the rest. Check every statement against the app, run `tools/ui/check_readme.py`, and look at the page as GitHub shows it, also at phone width. Then offer the release. Result: 1,998 words and 8 pictures (1.19 MB); the user chose the picture with one screenshot and confirmed the order.
- [x] **M22.16** Shorter `README.md` with a picture of the program first (user, 2026-12-28): the first picture shows Luft in the middle of a game, with the engine running, engine lines, arrows, and the evaluation graph, on the board theme "Blue 2". The Smart Paste text is shorter, and everything overexplained is gone. The text is factual, without advertising (user, after the first version). Result: 918 words (1,998 before) and 6 pictures (1.2 MB).

**Done when:** at least 38 of the 42 cases in `tests/fixtures/paste/cases.txt` give the expected result; at least 90% of the boards with unseen normal piece sets are fully right (0.2.0: 63% with all unseen sets; novelty sets such as `disguised` do not count; a target, not a promise); no wrong board in the test is rated sure (M22.10: 2 of 336 covered boards still are, accepted by the user); the results on the real screenshots are recorded; a picture with one board takes under 250 ms; and startup time and idle wakeups are unchanged.

---

## M23: Layout Comfort

*(Scope: small improvements to the two layouts, wished by the user 2026-12-28.)*

- [x] **M23.1** Shortcut for the layout (`crates/app`): `L` switches between Classic and Nibbler and saves the choice at once, like View -> Layout; it can be changed in Preferences -> Shortcuts and does nothing while typing. The menu shows the key beside the layout that it switches to.
- [x] **M23.2** Accuracy bars in the Nibbler layout (`ui/main.slint`; chosen by the user from pictures): White above Black, each across the full width, with a bar between the accuracy and the mistake counts, so that both Retry buttons are at the right edge at every width. No bar in rows narrower than 330 px. In windows too low for the panel beside the board, the strip above the moves keeps its one line, with a half for each side. Classic stays identical to the pixel.
- [x] **M23.3** Accuracy bars in Classic (`ui/main.slint`; user, 2026-12-28): the same bars, in both layouts from a row width of 318 px (M23.2: 330) on, so that Classic shows them from its usual panel width of 340 px on. The panel keeps its height and the word "accuracy".

**Done when:** the key switches the layout both ways and survives a restart; in the Nibbler layout, no window size leaves a gap at the right of the accuracy panel; Classic has the bars from a panel width of 340 px on and is otherwise unchanged.

---

## Future growth

*(Ideas the user wants to keep, without a date. Each needs its own milestone and plan before any work.)*

- **Photos of real boards:** recognise a position from a photo of a physical chessboard. Needs a second model, because pieces are seen from the side and hide each other, corner detection with perspective correction, and training photos with a usable licence. The board editor and its marks for unsure squares can be reused.
- **Scoresheets:** read a printed or handwritten scoresheet as a game. Needs text recognition; the legal moves of each position help to correct it, and the forgiving move reader of M22.2 can be reused.
- **Old book pages:** the weights of M22.12 read scans of old chess books a little worse than those before (2 of 10 in the final group and 1 known page were lost; one of them is rated sure, with a pawn on an empty square). Train with more printed pages: worn and hatched squares, dirt, and old engraved figures. The final group is used up, so a fair check needs new screenshots of book pages (`tools/train_vision/TEST_DATA.md`).

---

## Technical and Product Reference

### Product principles & scope
- Fast, lightweight, single binary + `assets/` folder; ~1 s startup; stays smooth under heavy engine output.
- No database, accounts, or telemetry. Files in/out: PGN, FEN, one TOML config. Network strictly on explicit link import (from M22.3 also for a pasted link to a picture).
- Both alpha-beta (Stockfish) and MCTS (Lc0) are first-class citizens.
- **Not in v1:** game database/search, opening explorer, play vs engine, engine matches, cloud evals, move sounds (deferred post-v1).

### Workspace & architecture
```text
crates/core     positions, game tree, PGN/FEN, annotations, Eval, classification (no UI, no threads)
crates/engine   UCI process, line parser, search state machine, Stockfish/Lc0 normalisation, batch jobs (no UI)
crates/vision   offline 2D chessboard localization, CNN tile inference, orientation & legality repair (no UI, no threads; M12)
crates/app      Slint UI (ui/*.slint), AppState, actions, keymap, config, themes, link import
assets/         pieces/<set>/wK.svg ... bP.svg + LICENSE, boards/<theme>.toml, models/ (M12)
tests/fixtures/ recorded Stockfish and Lc0 transcripts, PGNs with variations, comments, NAGs, [%...] tags, vision/ (M12)
```
- **Board layers (bottom to top):** squares -> highlights (last move, check, selection) -> pieces -> user drawings -> engine arrows (`Path`, geometry computed in Rust) -> drag ghost.

### Confirmed crates (GPL-3.0-or-later)
- **UI:** `slint` (1.19.x; `MenuBar`, `ContextMenu`, `KeyBinding`, drag-and-drop, debug `dev-mcp` feature).
- **Chess rules & PGN:** `shakmaty` (0.30.x) + `pgn-reader` (0.29.x).
- **System / utility:** `rfd`, `arboard`, `serde`, `toml`, `directories`, `ureq` (with `rustls` on `ring`), `std::sync::mpsc` (or `crossbeam-channel`), `thiserror`, `anyhow`, `log`, `env_logger`.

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
- **Lichess puzzles and broadcasts (M22.3; checked without a login on 2026-12-27):** `GET https://lichess.org/api/puzzle/{id}` (JSON with the game's moves, `initialPly`, `fen`, `lastMove`, and `solution`; new 5-character ids only); a round as `GET https://lichess.org/api/broadcast/round/{roundId}.pgn`, one game of it as `GET https://lichess.org/api/study/{roundId}/{gameId}.pgn`, with both ids at the end of the broadcast link. An unknown puzzle or round answers with 404.
- **Chess.com puzzles and events (M22.3; checked without a login on 2026-12-27):** no public way. PubAPI has neither. The page of a puzzle contains only the position before the first move of the opponent, without that move and without the solution. Event pages load their games from an internal service.
- **Chess.com:** Re-check PubAPI for a single-game endpoint first; otherwise resolve players & month via `https://www.chess.com/callback/live/game/{id}` (or daily variant), then fetch `https://api.chess.com/pub/player/{user}/games/{YYYY}/{MM}` and match by numeric game ID against both `url` and PGN `Link` tag. Always send a `User-Agent` with app + contact info.

### Default keyboard shortcuts
(`Ctrl` = `Cmd` on macOS; single-key and text-editing shortcuts fire only when no text field has focus; all shortcuts except fixed `Esc` are remappable in Preferences → Shortcuts and persisted as overrides under `[shortcuts]` in `config.toml`.)

| Action | Default |
| --- | --- |
| Start / stop analysis | `Space` |
| Increase / decrease MultiPV (Lc0: listed moves) | `+`, `-` |
| Previous / next move | `Left`, `Right` |
| First / last move | `Shift+Left`, `Shift+Right` |
| Previous / next variation at move | `Up`, `Down` |
| Back to variation branch point | `Backspace` |
| Return to main line | `Ctrl+R` |
| Next / previous mistake on the main line (`?!`, `?`, `??`) | `M`, `Shift+M` |
| Retry the mistakes (`?`, `??`) of the side at the bottom | `R` |
| Next / previous game of the file | `Ctrl+Right`, `Ctrl+Left` |
| Promote variation one level / to main line | `Ctrl+Up`, `Ctrl+L` |
| Delete move and following line | `Ctrl+Backspace` |
| Undo / redo game edits (including New Game, Open, and paste) | `Ctrl+Z`, `Ctrl+Y` |
| Play engine top move / 2nd–4th choice | `F1`, `F2`, `F3`, `F4` |
| Show / hide opponent threat (null-move search) | `T` |
| Exclude top engine move / clear `searchmoves` filter | `X`, `Shift+X` |
| Clear drawings (plain left-click also clears) | `C` |
| Flip board | `F` |
| Switch between Classic and Nibbler layout | `L` |
| Toggle engine arrows / eval bar | `A`, `B` |
| Smart paste (FEN / PGN / URL / image) | `Ctrl+V` |
| Copy FEN / Copy PGN | `Ctrl+C`, `Ctrl+Shift+C` |
| Open PGN / Save PGN / Save PGN As / New game | `Ctrl+O`, `Ctrl+S`, `Ctrl+Shift+S`, `Ctrl+N` |
| Setup position (Board editor) | `Ctrl+E` |
| Whole-game analysis dialog | `Ctrl+Shift+A` |
| Set NAG `$1`–`$6` (`!`, `?`, `!!`, `??`, `!?`, `?!`) / clear NAG | `Alt+1`–`Alt+6`, `Alt+0` |
| Preferences | `Ctrl+,` |
| Shortcut cheat sheet | `?` |
| Cancel selection / close dialog (fixed) | `Esc` |

### External references (consult before M3, M4, M8)
- Nibbler: [repo](https://github.com/rooklift/nibbler), [`90_engine.js`](https://github.com/rooklift/nibbler/blob/master/files/src/renderer/90_engine.js), [`10_globals.js`](https://github.com/rooklift/nibbler/blob/master/files/src/renderer/10_globals.js), [`52_sorted_moves.js`](https://github.com/rooklift/nibbler/blob/master/files/src/renderer/52_sorted_moves.js), [`81_arrows.js`](https://github.com/rooklift/nibbler/blob/master/files/src/renderer/81_arrows.js), [`config_io.js`](https://github.com/rooklift/nibbler/blob/master/files/src/modules/config_io.js), [`main.js`](https://github.com/rooklift/nibbler/blob/master/files/src/main.js)
- Engines: [Lc0 WDL blog](https://lczero.org/blog/2020/04/wdl-head/), [Stockfish UCI wiki](https://github.com/official-stockfish/Stockfish/wiki/UCI-&-Commands)
- Slint: [MenuBar](https://docs.slint.dev/latest/docs/slint/reference/window/menubar), [1.16 notes](https://slint.dev/blog/slint-1.16-released), [1.17 notes](https://slint.dev/blog/slint-1.17-released), [licences](https://slint.dev/terms-and-conditions)
- APIs: [Lichess API](https://lichess.org/api), [Chess.com PubAPI](https://www.chess.com/news/view/published-data-api), [Chess.com User-Agent guidance](https://support.chess.com/en/articles/9650547-what-is-the-pubapi-and-how-do-i-use-it)
