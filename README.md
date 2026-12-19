# Luft

Luft is a fast, [Nibbler](https://github.com/rooklift/nibbler)-inspired desktop chess analysis GUI written in Rust with [Slint](https://slint.dev/).

It runs any UCI chess engine continuously on the position you are looking at — supporting standard alpha-beta UCI engines (such as Stockfish, Berserk, or Obsidian) alongside first-class comfort features for MCTS engines like Lc0 — draws top candidate moves directly on the board, supports both **Standard** and **Chess960** positions with a standalone **Board Editor**, and works strictly with PGN/FEN files and a single TOML config. There is no game database, no account system, and no telemetry; network access happens only when you explicitly import a game URL.

![Luft analysing a Sicilian Najdorf position with Stockfish, Minimal engine arrows, eval bar, engine selector, MultiPV stepper, eval graph, variations, and a node comment](docs/screenshots/analysis.png)

## Features

- **Continuous UCI engine analysis (alpha-beta and MCTS):** Runs any standard UCI engine (`MultiPV` with an engine-pane stepper and `+`/`-` shortcuts, quick engine-selector dropdown in the side panel, and automatic `UCI_Chess960` synchronization) alongside first-class MCTS/Lc0 support (`VerboseMoveStats`, visit-count ranking, automatic `--show-hidden`, and optional `P`, `Q`, `D`, `M`, `U`, `S`, `V` columns) on a background thread with search coalescing, full move history, per-node caching, and Nibbler-style analysis defaults.
- **Unified expected-score evaluation:** Normalises centipawns, mate scores, WDL permille, and Q values into a single White-POV expected score (`E`) that drives the evaluation bar, arrow colours, move classification, and evaluation graph consistently across engine types.
- **Configurable engine arrows, evaluation bar, and line preview:** Choose between **Minimal** (default), **Nibbler** (circular target pins), and **Classic** arrow styles plus **Straight** or **90° L-Elbow** knight routing (with live preview in Preferences and quick switching in the View menu). Arrows are colour-coded by expected-score loss, show all configured `MultiPV` lines for alpha-beta engines (and visit-share filtered lines for MCTS), support optional arrowhead labels (score, visit share, policy, or rank), one-click play on arrowheads, `F1`–`F4` to play top lines, and hover-to-preview principal variations directly on the board without interrupting the active search.
- **Standalone Board Editor & Chess960 setup (`Ctrl+E`):** Build or edit **Standard** and **Chess960** positions in an independent window without disrupting the main board or running engine. Supports drag-from-palette, click-to-stamp, drag-to-move, drag-off-board or right-click to delete, `Random 960` and Scharnagl `SP 0–959` generation, dynamic Chess960 back-rank castling checkboxes, smart en passant candidates, live bidirectional FEN input + clipboard copy/paste, live legality validation, and dual **Load Position** (engine stopped for spoiler-free puzzles) / **Load & Analyze** buttons.
- **Whole-game analysis and evaluation graph:** Batch-analyse a game (`Ctrl+Shift+A`) by move time, depth (alpha-beta), or nodes with live board following, automatic move classification (`?!`, `?`, `??`), `[%eval]` tags, best-line variations, one-action removal of generated annotations without touching manual ones, and a clickable evaluation graph under the move list.
- **Interactive board, variations, drawings, and annotations:** Click-click and drag-drop moves, legal-move dots, promotion picker, board flip, optional mouse scroll-wheel move navigation, full nested variation tree, move-list context menu, four-colour right-click/right-drag board drawings (`[%cal]`/`[%csl]`), node comment editor, and NAG shortcuts (`Alt+1`–`Alt+6`, `Alt+0`).
- **Lossless PGN/FEN I/O and link import:** Open/save single- and multi-game PGN files (with an in-memory game picker), copy FEN/PGN, and Smart Paste (`Ctrl+V`) for FEN, PGN, or Lichess (including `/game/{id}` and studies) / Chess.com game URLs while preserving headers, nested variations, comments, NAGs, and `[%clk]`, `[%eval]`, `[%cal]`, and `[%csl]` tags.
- **Live Preferences, themes, shortcuts, and diagnostics:** Configure engine profiles, dynamically probed UCI options, arrow appearance, analysis thresholds, evaluation perspective, scroll-wheel navigation, remappable keyboard shortcuts (plus `?` cheat sheet), and appearance in `Ctrl+,` without hand-editing config files. Remembers window size and maximized state, ships with 14 SVG piece sets and 23 solid and textured board themes, and includes an Engine I/O debug log viewer.

## More screenshots

### Standalone Board Editor (Standard & Chess960)

Open via **File → Setup Position...** or `Ctrl+E` to edit positions independently with drag-and-drop palettes, Chess960 `SP 0–959` / `Random 960`, dynamic castling checkboxes, live legality validation, bidirectional FEN editing, and **Load Position** vs **Load & Analyze**:

![Standalone Board Editor displaying Chess960 SP 0 with dynamic castling checkboxes, live validation, dual load buttons, and bottom FEN bar](docs/screenshots/board-editor.png)

### Board drawings, annotations, and themes

Custom board themes (`wood4` with `merida` pieces shown below), outside coordinates, nested variations, NAGs, node comments, and four-colour board drawings saved as standard PGN `[%cal]` / `[%csl]` tags:

![Luft displaying a textured wood board with Merida pieces, four-colour user drawings, variations, and a node comment](docs/screenshots/drawings-themes.png)

### Preferences

Live mini-board previews for arrow styles, board themes, and piece sets alongside full UCI engine profile configuration (including automatic Lc0 `--show-hidden` handling and dynamically queried UCI options):

| Analysis & Arrow Styles | Board & Pieces |
| --- | --- |
| ![Analysis preferences tab with live arrow style and knight routing preview](docs/screenshots/preferences-analysis.png) | ![Board and Pieces preferences tab with live mini-board preview and piece set picker](docs/screenshots/preferences-board.png) |

<details>
<summary>Engines preferences screenshot</summary>

![Engines preferences tab with Stockfish and Lc0 profiles](docs/screenshots/preferences-engines.png)

</details>

## Installation

### Pre-built releases

Download the archive for your platform from the [GitHub Releases](https://github.com/tbt9czsdd4-droid/Luft/releases) page (verify with `SHA256SUMS.txt` if desired):

- **Linux (`x86_64`)** — `luft-<version>-linux-x86_64.tar.gz`
  - **Portable:** Extract the archive and run `./luft` from the extracted folder.
  - **Desktop install:** Run `./install.sh` inside the extracted folder to install `luft`, its bundled `assets/`, the desktop launcher (`luft.desktop`), and hicolor icons into `~/.local` (so Wayland/X11 taskbars and app launchers show Luft's icon):
    ```bash
    tar -xzf luft-<version>-linux-x86_64.tar.gz
    cd luft-<version>-linux-x86_64
    ./install.sh
    ```
    To install system-wide, run `PREFIX=/usr/local sudo -E ./install.sh`. To remove an installation, run `./install.sh --uninstall` (with the same `PREFIX`).

- **macOS (`arm64` Apple Silicon)** — `luft-<version>-macos-arm64.zip`
  - Unzip the archive and drag `Luft.app` into `/Applications`. (On Intel Macs, build from source below.)
  - Release builds are ad-hoc signed rather than Apple-notarized. If macOS Gatekeeper blocks the first launch, run `xattr -cr /Applications/Luft.app` in Terminal (or Control-click `Luft.app` and choose **Open**).

- **Windows (`x86_64`)** — `luft-<version>-windows-x86_64.zip`
  - Extract the `.zip` archive to a folder of your choice and double-click `luft.exe`. Keep the `assets/` folder next to `luft.exe`.

### Build and run from source (Cargo)

If you prefer building from source, you only need a recent Rust toolchain (**Rust 1.85+**, edition 2024) from [rustup.rs](https://rustup.rs/) and standard font/windowing dev headers on Linux:

- **Ubuntu / Debian:**
  ```bash
  sudo apt install pkg-config libfontconfig1-dev libfreetype6-dev libxkbcommon-dev libwayland-dev
  ```
- **Fedora:**
  ```bash
  sudo dnf install pkg-config fontconfig-devel freetype-devel libxkbcommon-devel wayland-devel
  ```
- **macOS / Windows:** Standard Xcode Command Line Tools (macOS) or Visual Studio C++ Build Tools (Windows) are sufficient; no extra libraries are required.

Clone the repository and run Luft in release mode:

```bash
git clone https://github.com/tbt9czsdd4-droid/Luft.git
cd Luft
cargo run --release
```

On Linux, you can also install your local release build into `~/.local` (with desktop entry and icons) straight from the checkout:

```bash
cargo build --release
./scripts/install-linux.sh
```

> **What about `cargo install`?**
> `cargo install --git ...` only installs the `luft` executable and does not copy the bundled `assets/` directory (piece SVGs and board themes), so Luft would launch without pieces. Prefer a pre-built release archive or cloning the repository as shown above. If you specifically install the binary via `cargo install --path crates/app`, copy `assets/` to `~/.local/share/luft/assets` (on Linux) or set `LUFT_ASSETS_DIR=/path/to/assets`.

### Local packaging and development checks

To build a distributable release archive locally (written to `dist/`):

- **Linux:** `./scripts/package-linux.sh`
- **macOS:** `./scripts/package-macos.sh`
- **Windows (PowerShell):** `.\scripts\package-windows.ps1`

To run formatting, Clippy, and the full offline test suite:

```bash
./scripts/check.sh
```

All default tests are deterministic and run offline without requiring a local engine binary or network access.

## Configuring engines and themes

Luft starts without requiring an engine and launches your configured engine lazily when you press `Space`. Any UCI engine works (for example [Stockfish](https://stockfishchess.org/), [Lc0](https://lczero.org/), Berserk, Obsidian, etc.).

Open **Preferences** with `Ctrl+,` (`Cmd+,` on macOS):

1. Go to the **Engines** tab, click **+ Add Engine**, and select your UCI engine executable.
2. Leave **Engine kind** on **Auto** (Luft detects Lc0/Leela/Ceres automatically and launches Lc0 with `--show-hidden`), or override it manually.
3. Adjust common options (`Threads`, `Hash`, `MultiPV`, `SyzygyPath`, Lc0 `WeightsFile`/`Backend`) or any dynamically probed UCI option.
4. Close Preferences and press `Space` to start or pause analysis (or switch profiles anytime from the side-panel engine dropdown).

Settings are stored in a single versioned TOML file (`config.toml`) in your standard OS configuration directory (for example `~/.config/luft/config.toml` on Linux, `~/Library/Application Support/luft/config.toml` on macOS, or `%APPDATA%\luft\config\config.toml` on Windows), or at the path set in `LUFT_CONFIG`. Runtime changes patch `config.toml` in place so hand-written comments are preserved, and broken config files fall back to safe defaults with a warning rather than crashing.

To add your own piece sets or board themes, drop them alongside `config.toml`:

- `pieces/<name>/` containing `wK.svg`, `wQ.svg`, `wR.svg`, `wB.svg`, `wN.svg`, `wP.svg`, `bK.svg`, `bQ.svg`, `bR.svg`, `bB.svg`, `bN.svg`, `bP.svg`
- `boards/<name>.toml` with `version = 1`, `name`, `light = "#rrggbb"`, `dark = "#rrggbb"`, and an optional `texture` path

User assets with the same ID as a bundled set override the bundled version.

## Keyboard shortcuts

On macOS, `Cmd` replaces `Ctrl`. Single-key shortcuts are suppressed while typing in a text field. Every shortcut except `Esc` can be remapped in **Preferences → Shortcuts**; press `?` inside Luft at any time to open the live shortcut cheat sheet.

| Action | Default shortcut |
| --- | --- |
| Start / stop engine analysis | `Space` |
| Increase / decrease MultiPV | `+`, `-` |
| Previous / next move | `Left`, `Right` (or mouse wheel) |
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
| Set move NAG (`!`, `?`, `!!`, `??`, `!?`, `?!`) / clear NAG | `Alt+1`–`Alt+6`, `Alt+0` |
| Setup position (Board Editor) | `Ctrl+E` |
| Whole-game analysis dialog | `Ctrl+Shift+A` |
| Smart paste (FEN / PGN / Lichess or Chess.com URL) | `Ctrl+V` |
| Copy FEN / Copy PGN | `Ctrl+C`, `Ctrl+Shift+C` |
| New game / Open PGN / Save PGN | `Ctrl+N`, `Ctrl+O`, `Ctrl+S` |
| Preferences | `Ctrl+,` |
| Shortcut cheat sheet | `?` |
| Cancel selection / close dialog (fixed) | `Esc` |

Inside the **Board Editor**, `F` flips the editor board, `Ctrl+C` copies the live FEN, `Ctrl+V` pastes a FEN from the clipboard, and `Esc` blurs any focused input or closes the editor.

Board drawings use right-click (circles) and right-drag (arrows): plain for green, `Shift` or `Ctrl`/`Cmd` for red, `Alt` for blue, and both for yellow.

## Architecture

Luft is structured as a three-crate Cargo workspace with strict separation between chess logic, engine I/O, and the UI:

```text
crates/core     Chess rules, position draft & Chess960 generator, stable-ID game tree, PGN/FEN, annotations, Eval, move classification (no UI, no threads)
crates/engine   UCI process manager, UCI/MCTS parsers, search state machine, batch runner (no UI)
crates/app      Slint UI, single Action bus (AppState), Board Editor, keymap, TOML config, themes, link import, workers
assets/         Bundled SVG piece sets, board themes & textures, icons, desktop/bundle metadata, licences
scripts/        Workspace checks, icon generation, and Linux/macOS/Windows packaging & install scripts
tests/fixtures/ Recorded Stockfish/Lc0 transcripts and real lichess/chess.com PGN exports
```

There is no async runtime: the UI thread owns all state and stays responsive by communicating with engine, file-dialog, UCI-probe, and link-import worker threads over standard channels.

## Credits and licence

Luft is licensed under the **GNU General Public License v3.0 or later** ([`LICENSE`](LICENSE)).

- Inspired heavily by [Nibbler](https://github.com/rooklift/nibbler) by rooklift.
- Bundled SVG piece sets and board textures originate from [lichess/lila](https://github.com/lichess-org/lila) and their respective artists; individual attribution and licence details live in each `assets/pieces/<set>/LICENSE` file, [`assets/boards/textures/LICENSE`](assets/boards/textures/LICENSE), and [`assets/licenses/`](assets/licenses/).
- Built with [Slint](https://slint.dev/), [shakmaty](https://github.com/niklasf/shakmaty), and [pgn-reader](https://github.com/niklasf/rust-pgn-reader).
