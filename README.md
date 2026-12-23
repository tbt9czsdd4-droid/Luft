# Luft

Luft is a fast, [Nibbler](https://github.com/rooklift/nibbler)-inspired desktop chess analysis GUI built in Rust with [Slint](https://slint.dev/).

It runs any UCI chess engine continuously on the displayed position — supporting both alpha-beta engines (Stockfish, Berserk, Obsidian) and MCTS engines (Lc0) — renders candidate lines as board arrows, recognizes 2D chessboard screenshots offline straight from your clipboard, and includes a standalone Standard & Chess960 Board Editor. Everything lives in standard PGN/FEN files and one TOML config: no database, no accounts, no telemetry, and network access only when you explicitly import a game URL.

![Luft analysing a Sicilian Najdorf position with Stockfish, Minimal engine arrows, eval bar, engine selector, MultiPV stepper, eval graph, variations, and a node comment](docs/screenshots/analysis.png)

## Features

- **Continuous UCI analysis (alpha-beta & MCTS):** Runs any UCI engine on a background thread with search coalescing, full move history, per-node caching, quick engine switching, `MultiPV` stepper (`+`/`-`), automatic `UCI_Chess960` sync, and first-class Lc0/MCTS support (`VerboseMoveStats`, visit ranking, `--show-hidden`, optional `P`/`Q`/`D`/`M`/`U`/`S`/`V` stats).
- **Offline Image-to-FEN Smart Paste (`Ctrl+V`):** Paste a 2D chessboard screenshot, local image, or stream frame — or use **File → Import Position from Image…** — to detect the board and classify all 64 squares locally (~100 ms end-to-end in pure Rust, no cloud or external runtime) straight into the Board Editor with confidence highlights, **Rotate 180°**, and **Adjust Crop** fallback.
- **Configurable arrows, eval bar & PV preview:** Unified expected-score (`E`) evaluation bar and loss-coloured arrows (**Minimal**, **Nibbler**, or **Classic** styles; **Straight** or **90° Elbow** knights) with optional arrowhead labels, click-to-play arrowheads, `F1`–`F4` top lines, and hover-to-preview variations.
- **Search controls — Focus / Exclude & Show Threat:** Steer the engine per position with UCI `searchmoves`: use an analysis line's inline buttons or right-click menu to **Focus** on chosen candidates or **Exclude** them, press `X` to exclude the current top move, and `Shift+X` (or the pill's **Clear**, or `Esc`) to drop the filter. Press `T` to show the opponent's best threat (a null-move search) as a crimson arrow with a header readout; it is unavailable while in check. Both work with Stockfish and Lc0, reset on navigation, and never change the game or its cached evaluations.
- **Standalone Board Editor & Chess960 (`Ctrl+E`):** Edit Standard or Chess960 positions without interrupting the main board or search — drag/stamp palettes, `Random 960` & `SP 0–959`, dynamic castling rights, live legality checks, bidirectional FEN bar, and dual **Load Position** (engine paused) / **Load & Analyze** buttons.
- **Whole-game analysis & eval graph (`Ctrl+Shift+A`):** Batch-analyse by time, depth, or nodes with live board following, `?!`/`?`/`??` move classification, `[%eval]` tags, best-line variations, and a clickable evaluation graph.
- **Game report & retry your mistakes (`R`):** Once a game is fully evaluated, one line per side shows its accuracy and number of `?!`, `?`, and `??`. Retry a side's `?` and `??` on the board: Luft hides everything that gives the answer away, accepts the best move, and lets the engine judge other good moves in about a second. `Space` shows the solution, then the next mistake; `Esc` returns to where you were. The game is never changed.
- **Offline ECO opening recognition:** Classifies standard openings and transpositions locally using the bundled CC0 Lichess `chess-openings` dataset (`Zobrist64` hashing, zero network calls, lazily loaded on first move), displaying a passive `ECO · Opening Name` strip configurable above the move list, below the move list, or hidden in **Preferences → General** and the **View** menu.
- **Players, result & clocks:** Name, rating, result, and the `[%clk]` clock at the displayed move above and below the board, shown only for games that name their players; switch it off in **Preferences → General** or the **View** menu.
- **Lossless PGN/FEN, drawings & link import:** Single- and multi-game PGN files, nested variations, NAGs (`Alt+1`–`Alt+6`, `Alt+0`), node comments, four-colour right-click/drag drawings (`[%cal]`/`[%csl]`), and Smart Paste for FEN, PGN, or Lichess (games & studies) / Chess.com URLs.
- **Live Preferences & themes (`Ctrl+,`):** Dynamic UCI option probing, live arrow/theme previews, 14 bundled SVG piece sets, 23 solid & textured board themes, remappable shortcuts (`?` cheat sheet), and an Engine I/O debug log.

## Screenshots

### Offline Image-to-FEN Smart Paste (`Ctrl+V`)

Copy any 2D chessboard screenshot (Lichess, Chess.com, YouTube, PDFs, book diagrams) or local PNG/JPEG/WebP image path and press `Ctrl+V` — or choose **File → Import Position from Image…** (works in both the main window and inside the Board Editor). Luft locates the board, classifies all 64 squares offline, preserves orientation, and opens the result in the Board Editor with:

- Low-confidence (`?`) and auto-repaired (`!`) square highlights that clear as you edit them
- One-click **Rotate 180°** to invert board coordinates when orientation is ambiguous (distinct from visual flip `F`)
- Interactive **Adjust Crop** fallback (drag a rectangle over the pasted image, press `Enter` to re-run, `Esc` to close) when auto-detection misses a heavily cluttered frame
- Optional **Fast image paste** toggle in **Preferences → General** (off by default) to load high-confidence screenshots straight onto the main board while still falling back to the Board Editor whenever confidence or orientation is uncertain

*(Offline 2D digital screenshots and printed/PDF diagrams only; 3D physical-board photos and scoresheet text OCR are out of scope.)*

![Offline Image-to-FEN pipeline: a fullscreen chessboard screenshot pasted with Ctrl+V is detected and recognized offline directly into Luft's Board Editor](docs/screenshots/image-import.png)

### Standalone Board Editor (Standard & Chess960)

![Standalone Board Editor displaying Chess960 SP 0 with dynamic castling checkboxes, live validation, dual load buttons, and bottom FEN bar](docs/screenshots/board-editor.png)

### Board Drawings, Annotations & Themes

![Luft displaying a textured wood board with Merida pieces, four-colour user drawings, variations, and a node comment](docs/screenshots/drawings-themes.png)

### Preferences

| Analysis & Arrow Styles | Board & Pieces |
| --- | --- |
| ![Analysis preferences tab with live arrow style and knight routing preview](docs/screenshots/preferences-analysis.png) | ![Board and Pieces preferences tab with live mini-board preview and piece set picker](docs/screenshots/preferences-board.png) |

<details>
<summary>Engines preferences screenshot</summary>

![Engines preferences tab with Stockfish and Lc0 profiles](docs/screenshots/preferences-engines.png)

</details>

## Installation

### Pre-built releases

Download the archive for your platform from [GitHub Releases](https://github.com/tbt9czsdd4-droid/Luft/releases) (`SHA256SUMS.txt` included):

- **Linux (`x86_64`)** — `luft-<version>-linux-x86_64.tar.gz`
  - **Portable:** Extract and run `./luft`.
  - **Desktop install:** Run `./install.sh` inside the extracted folder to install `luft`, bundled `assets/` (pieces, boards, offline vision model, ECO openings), desktop launcher (with the PGN file type), and icons into `~/.local` (or `PREFIX=/usr/local sudo -E ./install.sh`; uninstall with `./install.sh --uninstall`).
- **macOS (`arm64` Apple Silicon)** — `luft-<version>-macos-arm64.zip`
  - Unzip and drag `Luft.app` into `/Applications`. (Intel Macs: build from source below.)
  - Builds are ad-hoc signed; if Gatekeeper blocks first launch, run `xattr -cr /Applications/Luft.app` or Control-click → **Open**.
- **Windows (`x86_64`)** — `luft-<version>-windows-x86_64.zip`
  - Extract and run `luft.exe`, keeping the `assets/` folder beside it.

### Open PGN files from outside Luft

Run `luft game.pgn` to start with a file, or use your file manager. Each file opens in its own window.

If Luft cannot read some games of a file, it opens the others and tells you what it skipped. Saving then asks for a new file, so the original stays complete.

- **Linux:** after `./install.sh`, Luft is offered under **Open With** for `.pgn` files. To make it the default: `xdg-mime default luft.desktop application/vnd.chess-pgn`.
- **Windows:** right-click a `.pgn` file → **Open with** → **Choose another app**, and pick `luft.exe`.
- **macOS:** Finder's **Open With** is not supported yet; use `open -n -a Luft --args /full/path/game.pgn` or `Cmd+O`.

Dropping a file onto the window is not supported yet.

### Build from source (Cargo)

Requires **Rust 1.85+** (edition 2024) from [rustup.rs](https://rustup.rs/). On macOS and Windows no extra libraries are needed; on Linux install font/windowing headers:

- **Ubuntu / Debian:** `sudo apt install pkg-config libfontconfig1-dev libfreetype6-dev libxkbcommon-dev libwayland-dev`
- **Fedora:** `sudo dnf install pkg-config fontconfig-devel freetype-devel libxkbcommon-devel wayland-devel`

```bash
git clone https://github.com/tbt9czsdd4-droid/Luft.git
cd Luft
cargo run --release
```

On Linux you can also install your local build into `~/.local` with `cargo build --release && ./scripts/install-linux.sh`.

> **Note on `cargo install`:** `cargo install` does not bundle `assets/` (piece SVGs, board themes, ECO openings, and the offline vision model). If you install via `cargo install --path crates/app`, copy `assets/` to `~/.local/share/luft/assets` or set `LUFT_ASSETS_DIR=/path/to/assets`.

**Development checks & local packaging:** Run `./scripts/check.sh` (formatting, Clippy, and deterministic offline tests) or `./scripts/package-linux.sh` / `./scripts/package-macos.sh` / `.\scripts\package-windows.ps1` to build release archives into `dist/`.

## Engine & theme setup

Luft launches without requiring an engine and starts your configured engine lazily on `Space`. Any UCI engine works ([Stockfish](https://stockfishchess.org/), [Lc0](https://lczero.org/), Berserk, Obsidian, …):

If no engine is configured, Luft looks for Stockfish and Lc0 on your `PATH` and in the usual install folders and offers to add what it finds, with suggested `Threads` and `Hash` values for Stockfish. Nothing is added or launched until you click. To add any other engine, or one in another folder:

1. Open **Preferences** (`Ctrl+,` / `Cmd+,` on macOS) → **Engines** → **+ Add Engine**.
2. Select your UCI executable and leave **Engine kind** on **Auto** (Lc0/Leela/Ceres are auto-detected and launched with `--show-hidden`).
3. Tune common or dynamically probed UCI options (`Threads`, `Hash`, `MultiPV`, `SyzygyPath`, Lc0 `WeightsFile`/`Backend`).
4. Close Preferences and press `Space` to start or pause analysis.

Settings live in `config.toml` inside your OS config folder (`~/.config/luft/config.toml`, `~/Library/Application Support/luft/config.toml`, `%APPDATA%\luft\config\config.toml`, or `$LUFT_CONFIG`), patched in place to preserve comments. Drop custom `pieces/<name>/` (`wK.svg`…`bP.svg`) or `boards/<name>.toml` alongside `config.toml` to add or override bundled themes.

## Keyboard shortcuts

On macOS, `Cmd` replaces `Ctrl`. Every shortcut except `Esc` is remappable in **Preferences → Shortcuts**; press `?` inside Luft for the live cheat sheet.

| Action | Default shortcut |
| --- | --- |
| Start / stop engine analysis | `Space` |
| Increase / decrease MultiPV | `+`, `-` |
| Previous / next move | `Left`, `Right` (or scroll wheel) |
| First / last move | `Shift+Left`, `Shift+Right` |
| Previous / next variation | `Up`, `Down` |
| Back to branch point / return to main line | `Backspace`, `Ctrl+R` |
| Next / previous mistake on the main line (`?!`, `?`, `??`) | `M`, `Shift+M` |
| Retry the mistakes of the side at the bottom (`?`, `??`) | `R` |
| Next / previous game of the file | `Ctrl+Right`, `Ctrl+Left` |
| Promote variation one level / to main line | `Ctrl+Up`, `Ctrl+L` |
| Delete move and following line | `Ctrl+Backspace` |
| Undo / redo game edits (including New Game, Open, and paste) | `Ctrl+Z`, `Ctrl+Y` |
| Play engine 1st–4th line | `F1`–`F4` |
| Show / hide opponent threat | `T` |
| Exclude top engine move / clear move filter | `X`, `Shift+X` |
| Flip board / toggle arrows / toggle eval bar | `F`, `A`, `B` |
| Clear board drawings (plain left-click also clears) | `C` |
| Set move NAG (`!`, `?`, `!!`, `??`, `!?`, `?!`) / clear | `Alt+1`–`Alt+6`, `Alt+0` |
| Setup position (Board Editor) | `Ctrl+E` |
| Whole-game analysis | `Ctrl+Shift+A` |
| Smart paste (FEN / PGN / URL / screenshot image) | `Ctrl+V` |
| Copy FEN / Copy PGN | `Ctrl+C`, `Ctrl+Shift+C` |
| New game / Open PGN / Save PGN / Save PGN As | `Ctrl+N`, `Ctrl+O`, `Ctrl+S`, `Ctrl+Shift+S` |
| Preferences / Shortcut cheat sheet / Cancel (fixed) | `Ctrl+,`, `?`, `Esc` |

- **Board Editor:** `F` flips the board, `Ctrl+C` copies FEN, `Ctrl+V` pastes FEN or chessboard screenshots/image paths, `Enter` recognizes an adjusted crop, `Esc` exits crop mode / blurs / closes.
- **Board drawings:** Right-click (circle) or right-drag (arrow) — plain = green, `Shift`/`Ctrl` = red, `Alt` = blue, both = yellow.

## Architecture

Luft is a four-crate Cargo workspace with no async runtime; the UI thread owns all state and communicates with engine, vision, file-dialog, UCI-probe, and link-import worker threads over standard channels:

```text
crates/core     Chess rules, position draft & Chess960, stable-ID game tree, PGN/FEN, Eval, move classification (no UI, no threads)
crates/engine   UCI process manager, UCI/MCTS parsers, search state machine, batch runner (no UI)
crates/vision   Offline 2D board detector, pure-Rust residual CNN piece classifier, orientation & FEN assembly (no UI, no threads)
crates/app      Slint UI, single Action bus (AppState), Board Editor, keymap, TOML config, themes, link import, workers
assets/         Bundled SVG piece sets, board themes & textures, offline vision weights, CC0 ECO openings, icons, licences
scripts/        Workspace checks, icon generation, and Linux/macOS/Windows packaging & install scripts
tests/fixtures/ Recorded Stockfish/Lc0 transcripts, lichess/chess.com PGN exports, and board-vision fixtures
```

## Credits & licence

Licensed under the **GNU General Public License v3.0 or later** ([`LICENSE`](LICENSE)).

- Inspired by [Nibbler](https://github.com/rooklift/nibbler) by rooklift.
- Bundled SVG piece sets and board textures originate from [lichess/lila](https://github.com/lichess-org/lila) and their respective artists (see each `assets/pieces/<set>/LICENSE`, [`assets/boards/textures/LICENSE`](assets/boards/textures/LICENSE), and [`assets/licenses/`](assets/licenses/)).
- Bundled offline vision model (`assets/models/chess_piece_cnn_v1.lvis`) is self-trained on GPL/CC0 assets (see [`assets/models/LICENSE`](assets/models/LICENSE)).
- Bundled offline ECO opening dataset (`assets/openings/a.tsv`–`e.tsv`) originates from [lichess-org/chess-openings](https://github.com/lichess-org/chess-openings) under CC0-1.0 Public Domain Dedication (see [`assets/openings/LICENSE`](assets/openings/LICENSE) and [`assets/licenses/CC0-1.0.txt`](assets/licenses/CC0-1.0.txt)).
- Built with [Slint](https://slint.dev/), [shakmaty](https://github.com/niklasf/shakmaty), and [pgn-reader](https://github.com/niklasf/rust-pgn-reader).
