# Luft

Luft is a fast, [Nibbler](https://github.com/rooklift/nibbler)-inspired desktop chess analysis GUI written in Rust with [Slint](https://slint.dev/).

It runs any UCI chess engine continuously on the position you are looking at — supporting standard alpha-beta UCI engines (such as Stockfish, Berserk, or Obsidian) alongside first-class comfort features for MCTS engines like Lc0 — draws top candidate moves directly on the board, and works strictly with PGN/FEN files and a single TOML config. There is no game database, no account system, and no telemetry; network access happens only when you explicitly import a game URL.

![Luft analysing a Sicilian Najdorf position with Stockfish, engine arrows, eval bar, variations, and a node comment](docs/screenshots/analysis.png)

## Features

- **Continuous UCI engine analysis (alpha-beta and MCTS):** Runs any standard UCI engine (`MultiPV` with an engine-pane stepper and `+`/`-` shortcuts) alongside first-class MCTS/Lc0 support (`VerboseMoveStats`, visit-count ranking, automatic `--show-hidden`, and optional `P`, `Q`, `D`, `M`, `U`, `S`, `V` columns) on a background thread with search coalescing, full move history, per-node caching, and Nibbler-style analysis defaults.
- **Unified expected-score evaluation:** Normalises centipawns, mate scores, WDL permille, and Q values into a single White-POV expected score (`E`) that drives the evaluation bar, arrow colours, move classification, and evaluation graph consistently across engine types.
- **Engine arrows, evaluation bar, and line preview:** Colour-coded lichess-style arrows sized and bucketed by expected-score loss, optional arrowhead labels (score, visit share, policy, or rank), one-click play on arrowheads, `F1`–`F4` to play top lines, and hover-to-preview principal variations directly on the board without interrupting the active search.
- **Whole-game analysis and evaluation graph:** Batch-analyse a game (`Ctrl+Shift+A`) by move time, depth (alpha-beta), or nodes with live board following, automatic move classification (`?!`, `?`, `??`), `[%eval]` tags, best-line variations, one-action removal of generated annotations without touching manual ones, and a clickable evaluation graph under the move list.
- **Interactive board, variations, drawings, and annotations:** Click-click and drag-drop moves, legal-move dots, promotion picker, board flip, full nested variation tree, move-list context menu, four-colour right-click/right-drag board drawings (`[%cal]`/`[%csl]`), node comment editor, and NAG shortcuts (`Alt+1`–`Alt+6`, `Alt+0`).
- **Lossless PGN/FEN I/O and link import:** Open/save single- and multi-game PGN files (with an in-memory game picker), copy FEN/PGN, and Smart Paste (`Ctrl+V`) for FEN, PGN, or Lichess / Chess.com game and study URLs while preserving headers, nested variations, comments, NAGs, and `[%clk]`, `[%eval]`, `[%cal]`, and `[%csl]` tags.
- **Live Preferences, themes, shortcuts, and diagnostics:** Configure engine profiles, dynamically probed UCI options, analysis thresholds, evaluation perspective, remappable keyboard shortcuts (plus `?` cheat sheet), and appearance in `Ctrl+,` without hand-editing config files. Ships with 14 SVG piece sets, 23 solid and textured board themes, and an Engine I/O debug log viewer.

## More screenshots

### Board drawings, annotations, and themes

Custom board themes (`wood4` with `merida` pieces shown below), outside coordinates, nested variations, NAGs, node comments, and four-colour board drawings saved as standard PGN `[%cal]` / `[%csl]` tags:

![Luft displaying a textured wood board with Merida pieces, four-colour user drawings, variations, and a node comment](docs/screenshots/drawings-themes.png)

### Preferences

Live board/piece preview and full UCI engine profile configuration (including automatic Lc0 `--show-hidden` handling and dynamically queried UCI options):

| Board & Pieces | Engines |
| --- | --- |
| ![Board and Pieces preferences tab with live mini-board preview and piece set picker](docs/screenshots/preferences-board.png) | ![Engines preferences tab with Stockfish profile and Nibbler defaults](docs/screenshots/preferences-engines.png) |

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
4. Close Preferences and press `Space` to start or pause analysis.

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
| Set move NAG (`!`, `?`, `!!`, `??`, `!?`, `?!`) / clear NAG | `Alt+1`–`Alt+6`, `Alt+0` |
| Whole-game analysis dialog | `Ctrl+Shift+A` |
| Smart paste (FEN / PGN / Lichess or Chess.com URL) | `Ctrl+V` |
| Copy FEN / Copy PGN | `Ctrl+C`, `Ctrl+Shift+C` |
| New game / Open PGN / Save PGN | `Ctrl+N`, `Ctrl+O`, `Ctrl+S` |
| Preferences | `Ctrl+,` |
| Shortcut cheat sheet | `?` |
| Cancel selection / close dialog (fixed) | `Esc` |

Board drawings use right-click (circles) and right-drag (arrows): plain for green, `Shift` or `Ctrl`/`Cmd` for red, `Alt` for blue, and both for yellow.

## Architecture

Luft is structured as a three-crate Cargo workspace with strict separation between chess logic, engine I/O, and the UI:

```text
crates/core     Chess rules, stable-ID game tree, PGN/FEN, annotations, Eval, move classification (no UI, no threads)
crates/engine   UCI process manager, UCI/MCTS parsers, search state machine, batch runner (no UI)
crates/app      Slint UI, single Action bus (AppState), keymap, TOML config, themes, link import, workers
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
