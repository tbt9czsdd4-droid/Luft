# Luft

Luft is a fast desktop program for analysing chess games with an engine, for Linux, Windows, and macOS. The best moves appear as arrows on the board, and Stockfish and Lc0 are supported equally well. It is written in Rust with [Slint](https://slint.dev/) and inspired by [Nibbler](https://github.com/rooklift/nibbler).

Your games stay in normal PGN files. There is no database, no account, and no telemetry, and Luft goes online only for a link that you paste or import.

**[Download](https://github.com/tbt9czsdd4-droid/Luft/releases/latest)** (about 16 MB) · [Install](#install) · [Set up an engine](#set-up-an-engine) · [Keyboard shortcuts](#keyboard-shortcuts)

## Smart Paste

Copy anything with chess in it and press `Ctrl+V`. Luft finds the position or the game and opens it.

![A web page with a chess puzzle on the left; after Ctrl+V, the same position in Luft on the right, where Stockfish shows the mate in two as an arrow](docs/screenshots/smart-paste.png)

- **Screenshots** of a website, a video, or a PDF, and printed diagrams. Luft reads the board in about 0.1 seconds, without the internet.
- **Book pages and puzzle sheets:** several boards open as a list, in reading order.
- **Links** to games, studies, puzzles, and broadcasts on Lichess, to games on Chess.com, to analysis boards, and to pictures on any website.
- **Text**, such as a mail, a forum post, or an engine log: Luft finds FEN, PGN, and links in it, and boards drawn with characters. Moves can have figurines (`♘f3`) or the piece letters of seven languages.
- **Files** copied in the file manager: a PGN file or a picture.

If a picture was read for sure, the position goes straight to the board, and **Review** in the message opens the board editor to check it. If the picture does not show whose turn it is, one click changes the side. `Ctrl+Z` undoes a paste.

**What it cannot read:** photos of a real board. Luft can also misread boards that are partly covered, old book pages, and unusual piece sets; if it is not sure, it opens the board editor and marks the squares to check.

## Two layouts

**Classic** has everything beside a large board. **Nibbler** has the moves below a smaller board, and more room for engine lines and the evaluation graph. Switch in **View → Layout**, and drag the gaps between the areas to resize them.

![Luft in the Classic layout: Stockfish analyses a position of the Immortal Game, with arrows on the board, engine lines, moves with variations, accuracy, evaluation graph, and a comment beside it](docs/screenshots/layout-classic.png)

![The same position in the Nibbler layout with Lc0: engine lines over two rows, evaluation graph, accuracy, and comment beside the board, and the whole game as running text below it](docs/screenshots/layout-nibbler.png)

## Features

### Analysis

- **Any UCI engine:** press `Space` to start. It follows you through the game and keeps earlier results.
- **Arrows:** coloured by how much worse a move is than the best one. Click an arrowhead to play the move.
- **Engine lines:** point at a move to preview it on the board, or click it to play the line. `+` and `-` change the number of lines.
- **Lc0:** moves are ranked by visits, with policy, Q, and the other values under each line if you like.
- **Focus and exclude:** let the engine look only at certain moves, or leave some out (`X` excludes the best one).
- **Threats:** `T` shows what the opponent would play if it were their turn.

### Learn from your games

- **Whole-game analysis** (`Ctrl+Shift+A`) marks inaccuracies `?!`, mistakes `?`, and blunders `??`, and adds the better line as a variation. **Engine → Remove Auto-Annotations** takes it all out again.
- **Evaluation graph and accuracy** for both sides. Click the graph to jump to a move; `M` goes to the next mistake.
- **Retry your mistakes** (`R`): Luft shows the position before each `?` and `??` and hides the answer. Find a better move; other good moves count too.

![Retrying a mistake: the card beside the board says "You played 8. Nh4. Find a better move."](docs/screenshots/retry.png)

### Games

- **PGN files** with one or many games, variations, comments, move marks, clocks, and drawings, and a list with a filter.
- **Files with errors:** Luft opens the games that it can read and tells you what it skipped. Saving then asks for a new file, so the original stays complete.
- **Undo** (`Ctrl+Z`) covers all changes to a game, and also New Game, Open, and paste.
- **Opening names** with ECO codes, offline, also after transpositions.
- **Drawings:** right-click for a circle, right-drag for an arrow, in four colours. They are saved in the PGN file, as on Lichess.

![Coloured arrows and circles on a wooden board with the Merida pieces](docs/screenshots/drawings-themes.png)

### Board editor and Chess960

`Ctrl+E` opens the board editor. Set up any position, or a Chess960 starting position at random or by its number.

![The board editor with a random Chess960 starting position](docs/screenshots/board-editor.png)

### Preferences

`Ctrl+,` opens the preferences. There are 16 piece sets and 23 board themes, and you can change almost every shortcut.

| Board & Pieces | Analysis |
| --- | --- |
| ![Preferences for the board: coordinates, highlights, move animation, and piece sets](docs/screenshots/preferences-board.png) | ![Preferences for the analysis: arrow style, knight arrows, and what is shown](docs/screenshots/preferences-analysis.png) |

### Not included

Luft is for analysing games, not for managing or playing them: no game database, no online opening explorer, no games against the engine, no sounds, and no 3D board.

## Install

Download the archive for your computer from [GitHub Releases](https://github.com/tbt9czsdd4-droid/Luft/releases/latest). An engine is not included; see [Set up an engine](#set-up-an-engine).

| System | File | Start |
| --- | --- | --- |
| Linux, x86_64 | `luft-<version>-linux-x86_64.tar.gz` | Unpack it and run `./luft`, or install it with `./install.sh`. |
| Windows, x86_64 | `luft-<version>-windows-x86_64.zip` | Unpack it and run `luft.exe`. Keep the `assets` folder beside it. |
| macOS, Apple silicon | `luft-<version>-macos-arm64.zip` | Unpack it and drag `Luft.app` into **Applications**. |

- **Linux:** `./install.sh` installs into `~/.local`, with a menu entry, and `./install.sh --uninstall` removes it again. For all users: `PREFIX=/usr/local sudo -E ./install.sh`. Luft needs glibc 2.35 or newer (Ubuntu 22.04, Debian 12, or later), fontconfig, and FreeType.
- **macOS:** the app is not notarised. If macOS refuses to open it, run `xattr -cr /Applications/Luft.app` once. For Macs with an Intel processor, [build it yourself](#build-from-source).

Luft is developed on Linux. Windows and macOS are tested far less, so please [report problems](https://github.com/tbt9czsdd4-droid/Luft/issues).

### Open PGN files from your file manager

`luft game.pgn` starts Luft with a file.

- **Linux:** after `./install.sh`, Luft is in the **Open With** menu of `.pgn` files. To make it the default: `xdg-mime default luft.desktop application/vnd.chess-pgn`
- **Windows:** right-click a `.pgn` file, choose **Open with → Choose another app**, and pick `luft.exe`.
- **macOS:** the Finder cannot open files with Luft yet. Use `Cmd+O`, or `open -n -a Luft --args /full/path/game.pgn` in a terminal.

## Set up an engine

1. Install an engine, for example [Stockfish](https://stockfishchess.org/) or [Lc0](https://lczero.org/). Lc0 also needs a network file.
2. Start Luft. If it finds the engine in one of the usual folders, it offers to add it.
3. Otherwise, open **Preferences → Engines** (`Ctrl+,`), click **+ Add Engine**, and choose the program file.
4. Press `Space`.

The engine's options are on the same page. For Lc0, set the network file under **WeightsFile**, and a node limit such as `10M`, because Lc0 needs more and more memory while it runs.

If an engine does not work, turn on **Engine → Log Engine I/O** and open **Engine → Engine I/O Log…** to see what it says.

## Keyboard shortcuts

On macOS, use `Cmd` instead of `Ctrl`. Change them in **Preferences → Shortcuts** (all except `Esc`); `?` shows the current ones.

| Moves and games | |
| --- | --- |
| Previous / next move (also with the mouse wheel over the board) | `Left` / `Right` |
| First / last move | `Shift+Left` / `Shift+Right` |
| Previous / next variation | `Up` / `Down` |
| Back to the start of the variation / to the main line | `Backspace` / `Ctrl+R` |
| Previous / next mistake (`?!`, `?`, `??`) | `Shift+M` / `M` |
| Retry the mistakes of the side at the bottom | `R` |
| Previous / next game of the file | `Ctrl+Left` / `Ctrl+Right` |

| Engine | |
| --- | --- |
| Start / stop the analysis | `Space` |
| More / fewer lines | `+` / `-` |
| Play the best move / 2nd / 3rd / 4th line | `F1` / `F2` / `F3` / `F4` |
| Show the threat | `T` |
| Exclude the best move / allow all moves | `X` / `Shift+X` |
| Analyse the whole game | `Ctrl+Shift+A` |

| Editing | |
| --- | --- |
| Undo / redo | `Ctrl+Z` / `Ctrl+Y` |
| Mark a move `!` `?` `!!` `??` `!?` `?!` / remove the mark | `Alt+1` to `Alt+6` / `Alt+0` |
| Move a variation up / make it the main line | `Ctrl+Up` / `Ctrl+L` |
| Delete from this move on | `Ctrl+Backspace` |
| Clear the drawings (or left-click the board) | `C` |

| Files and view | |
| --- | --- |
| New game / open / save / save as | `Ctrl+N` / `Ctrl+O` / `Ctrl+S` / `Ctrl+Shift+S` |
| Paste a position, game, link, picture, or file | `Ctrl+V` |
| Copy the position (FEN) / the game (PGN) | `Ctrl+C` / `Ctrl+Shift+C` |
| Board editor | `Ctrl+E` |
| Flip the board / arrows / evaluation bar | `F` / `A` / `B` |
| Preferences / list of shortcuts | `Ctrl+,` / `?` |
| Cancel or close | `Esc` |

**Colours of drawings:** green without a key, red with `Shift` or `Ctrl`, blue with `Alt`, and yellow with `Alt` and one of the others.

## Settings file

All settings are in one text file. Luft writes it for you and keeps your own comments in it.

- **Linux:** `~/.config/luft/config.toml`
- **Windows:** `%APPDATA%\luft\config\config.toml`
- **macOS:** `~/Library/Application Support/luft/config.toml`

To use another file, set the environment variable `LUFT_CONFIG`.

**Unsaved changes:** Luft closes without asking, unless you turn on **Ask about unsaved changes** in **Preferences → General**.

**Your own pieces and boards:** put a folder `pieces/<name>/` with the files `wK.svg` to `bP.svg`, or a file `boards/<name>.toml`, beside `config.toml`. The included [board themes](assets/boards) show the format.

## Build from source

You need Rust 1.97 or newer from [rustup.rs](https://rustup.rs/). On Linux, also install these packages:

- **Ubuntu, Debian:** `sudo apt install pkg-config libfontconfig1-dev libfreetype6-dev libxkbcommon-dev libwayland-dev`
- **Fedora:** `sudo dnf install pkg-config fontconfig-devel freetype-devel libxkbcommon-devel wayland-devel`

```bash
git clone https://github.com/tbt9czsdd4-droid/Luft.git
cd Luft
cargo run --release
```

This takes a few minutes. On Linux, `./scripts/install-linux.sh` then installs it into `~/.local`. If Luft cannot find its `assets` folder, for example after `cargo install`, set `LUFT_ASSETS_DIR` to its path.

### Development

The program is in `crates`: `core` (chess rules, PGN, FEN), `engine` (UCI), `vision` (boards in pictures), and `app` (everything else, with the Slint interface in `ui`). `tools` has scripts for training the recognition model and for driving the program.

Run `./scripts/check.sh` before a change; the tests need neither an engine nor the internet. [`ROADMAP.md`](ROADMAP.md) has the plan and the architecture, and [`DECISIONS.md`](DECISIONS.md) explains past decisions.

## Licence and credits

Luft is free software under the **GNU General Public License v3.0 or later** ([`LICENSE`](LICENSE)).

- [Nibbler](https://github.com/rooklift/nibbler) by rooklift is the model for much of Luft's behaviour.
- The piece sets and board textures come from [Lichess](https://github.com/lichess-org/lila) and their artists; Elephant and Jester were drawn for Luft. Each set in [`assets/pieces`](assets/pieces) has its own licence file; for the textures, see [`assets/boards/textures/LICENSE`](assets/boards/textures/LICENSE).
- The opening names come from [lichess-org/chess-openings](https://github.com/lichess-org/chess-openings) (CC0).
- The model for recognising pictures was trained for Luft; see [`assets/models/LICENSE`](assets/models/LICENSE).
- Built with [Slint](https://slint.dev/), [shakmaty](https://github.com/niklasf/shakmaty), and [pgn-reader](https://github.com/niklasf/rust-pgn-reader).
