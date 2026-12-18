# Luft

Luft is a fast, [Nibbler](https://github.com/rooklift/nibbler)-inspired desktop chess analysis GUI written in Rust with [Slint](https://slint.dev/).

It runs any UCI chess engine continuously on the position you are looking at — supporting standard alpha-beta UCI engines (such as Stockfish, Berserk, or Obsidian) alongside first-class comfort features for MCTS engines like Lc0 — draws top candidate moves directly on the board, and works strictly with PGN/FEN files and a single TOML config. There is no game database, no account system, and no telemetry.

![Luft analysing a Sicilian Najdorf position with Stockfish, engine arrows, eval bar, variations, and a node comment](docs/screenshots/analysis.png)

## Status

Luft is under active development and already usable for daily position and game analysis. Milestones M0 through M6 (plus core move classification in M7.1) are complete; see [`ROADMAP.md`](ROADMAP.md) for the full plan.

**What works today:**

- **Continuous UCI engine analysis (alpha-beta and MCTS):** Works with any standard UCI engine (`MultiPV`) plus first-class MCTS/Lc0 support (`VerboseMoveStats`, visit-count ranking, and optional `P`, `Q`, `D`, `M`, `U`, `S`, `V` columns) on a background thread with search coalescing, full move history, per-node caching, and Nibbler-style analysis defaults.
- **Unified expected-score evaluation:** Normalises centipawns, mate scores, WDL permille, and Q values into a single White-POV expected score (`E`) that drives the evaluation bar and arrow colours consistently across engine types.
- **Engine arrows, evaluation bar, and line preview:** Colour-coded lichess-style arrows sized and bucketed by expected-score loss, optional arrowhead labels (score, visit share, policy, or rank), one-click play on arrowheads, `F1`–`F4` to play top lines, and hover-to-preview principal variations directly on the board without interrupting the active search.
- **Interactive board and variation tree:** Click-click and drag-drop moves, legal-move dots, promotion picker, board flip, full nested variation tree, move-list navigation and context menu (promote, promote to main line, delete from here, edit comment, set NAG).
- **Drawings and annotations:** Right-click circles and right-drag arrows with lichess modifier colours (plain = green, `Shift`/`Ctrl`/`Cmd` = red, `Alt` = blue, both = yellow), node comment editor, and NAG shortcuts (`Alt+1`–`Alt+6`).
- **Lossless PGN and FEN I/O:** Open/save single- and multi-game PGN files (with an in-memory game picker), copy FEN/PGN, and Smart Paste (`Ctrl+V`) for FEN and PGN while preserving headers, nested variations, comments, NAGs, and `[%clk]`, `[%eval]`, `[%cal]`, and `[%csl]` tags.
- **Live Preferences (`Ctrl+,`):** Configure engine profiles, dynamically probed UCI options, analysis thresholds, evaluation perspective, and appearance without editing config files by hand. Ships with 14 SVG piece sets and 23 solid and textured board themes.

**Planned next (see [`ROADMAP.md`](ROADMAP.md)):**

- Whole-game batch analysis runner, dialog, and clickable evaluation graph (`M7.2`–`M7.4`)
- Direct lichess and chess.com link import via Smart Paste (`M8`)
- Remappable keyboard shortcuts, `?` cheat sheet, engine I/O log viewer, and release packaging (`M9`)

## More screenshots

### Board drawings, annotations, and themes

Custom board themes (`wood4` with `merida` pieces shown below), outside coordinates, nested variations, NAGs, node comments, and four-colour board drawings saved as standard PGN `[%cal]` / `[%csl]` tags:

![Luft displaying a textured wood board with Merida pieces, four-colour user drawings, variations, and a node comment](docs/screenshots/drawings-themes.png)

### Preferences

Live board/piece preview and full UCI engine profile configuration (including automatic Lc0 `--show-hidden` handling and dynamically queried UCI options):

| Board & Pieces | Engines |
| --- | --- |
| ![Board and Pieces preferences tab with live mini-board preview and piece set picker](docs/screenshots/preferences-board.png) | ![Engines preferences tab with Stockfish profile and Nibbler defaults](docs/screenshots/preferences-engines.png) |

## Building and running

### Prerequisites

- A recent Rust toolchain supporting **Rust edition 2024** (`rustc` 1.85+)
- Any UCI chess engine binary (such as [Stockfish](https://stockfishchess.org/), [Lc0](https://lczero.org/), or another UCI-compatible engine; Luft runs without an engine and launches your configured engine lazily when you press `Space`)
- Standard desktop GUI libraries required by Slint on your platform

### Build and run from source

```bash
git clone https://github.com/tbt9czsdd4-droid/Luft.git
cd Luft
cargo run --release
```

For development builds and the full offline test suite:

```bash
cargo run
./scripts/check.sh
```

`./scripts/check.sh` runs `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test --workspace` (all default tests are deterministic and run offline without requiring a local engine binary).

## Configuring engines and themes

Open **Preferences** with `Ctrl+,` (`Cmd+,` on macOS):

1. Go to the **Engines** tab, click **+ Add Engine**, and select your UCI engine executable (for example Stockfish, Lc0, or any other UCI engine).
2. Leave **Engine kind** on **Auto** (Luft recognises Lc0/Leela/Ceres automatically and launches Lc0 with `--show-hidden`), or override it manually.
3. Adjust common options (`Threads`, `Hash`, `MultiPV`, `SyzygyPath`, Lc0 `WeightsFile`/`Backend`) or any dynamically probed UCI option.
4. Close Preferences and press `Space` to start or pause analysis.

Settings are stored in a single versioned TOML file (`config.toml`) in your standard OS configuration directory (for example `~/.config/luft/config.toml` on Linux), or at the path set in `LUFT_CONFIG`. Runtime changes patch `config.toml` in place so hand-written comments are preserved, and broken config files fall back to safe defaults with a warning rather than crashing.

To add your own piece sets or board themes, drop them alongside `config.toml`:

- `pieces/<name>/` containing `wK.svg`, `wQ.svg`, `wR.svg`, `wB.svg`, `wN.svg`, `wP.svg`, `bK.svg`, `bQ.svg`, `bR.svg`, `bB.svg`, `bN.svg`, `bP.svg`
- `boards/<name>.toml` with `version = 1`, `name`, `light = "#rrggbb"`, `dark = "#rrggbb"`, and an optional `texture` path

User assets with the same ID as a bundled set override the bundled version.

## Keyboard shortcuts

On macOS, `Cmd` replaces `Ctrl`. Single-key shortcuts are suppressed while typing in the comment editor.

| Action | Shortcut |
| --- | --- |
| Start / stop engine analysis | `Space` |
| Increase / decrease MultiPV | `+`, `-` |
| Previous / next move | `Left`, `Right` |
| First / last move | `Shift+Left`, `Shift+Right` |
| Previous / next variation | `Up`, `Down` |
| Back to variation branch point | `Backspace` |
| Return to main line | `Ctrl+R` |
| Promote variation one level / to main line | `Ctrl+Up`, `Ctrl+L` |
| Delete move and following line | `Ctrl+Backspace` |
| Play engine 1st–4th line | `F1`–`F4` |
| Flip board | `F` |
| Toggle engine arrows / eval bar | `A`, `B` |
| Clear board drawings (plain left-click also clears) | `C` |
| Set move NAG (`!`, `?`, `!!`, `??`, `!?`, `?!`) | `Alt+1`–`Alt+6` |
| Smart paste (FEN / PGN) | `Ctrl+V` |
| Copy FEN / Copy PGN | `Ctrl+C`, `Ctrl+Shift+C` |
| New game / Open PGN / Save PGN | `Ctrl+N`, `Ctrl+O`, `Ctrl+S` |
| Preferences | `Ctrl+,` |
| Cancel selection / close dialog | `Esc` |

Board drawings use right-click (circles) and right-drag (arrows): plain for green, `Shift` or `Ctrl`/`Cmd` for red, `Alt` for blue, and both for yellow.

## Architecture

Luft is structured as a three-crate Cargo workspace with strict separation between chess logic, engine I/O, and the UI:

```text
crates/core     Chess rules, stable-ID game tree, PGN/FEN, annotations, Eval, move classification (no UI, no threads)
crates/engine   UCI process manager, UCI/MCTS parsers, search state machine, batch runner (no UI)
crates/app      Slint UI, single Action bus (AppState), keymap, TOML config, themes, file/engine workers
assets/         Bundled SVG piece sets, board themes & textures, and their licence files
tests/fixtures/ Recorded Stockfish/Lc0 transcripts and real lichess/chess.com PGN exports
```

There is no async runtime: the UI thread owns all state and stays responsive by communicating with engine, file-dialog, and UCI-probe worker threads over standard channels.

## Credits and licence

Luft is licensed under the **GNU General Public License v3.0 or later** ([`LICENSE`](LICENSE)).

- Inspired heavily by [Nibbler](https://github.com/rooklift/nibbler) by rooklift.
- Bundled SVG piece sets and board textures originate from [lichess/lila](https://github.com/lichess-org/lila) and their respective artists; individual attribution and licence details live in each `assets/pieces/<set>/LICENSE` file, [`assets/boards/textures/LICENSE`](assets/boards/textures/LICENSE), and [`assets/licenses/`](assets/licenses/).
- Built with [Slint](https://slint.dev/), [shakmaty](https://github.com/niklasf/shakmaty), and [pgn-reader](https://github.com/niklasf/rust-pgn-reader).
