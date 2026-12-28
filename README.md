# Luft

Luft is a desktop GUI for analysing chess games with a UCI engine, either alpha-beta (such as Stockfish) or MCTS (such as Lc0). It runs on Linux, Windows, and macOS.

**[Download](https://github.com/tbt9czsdd4-droid/Luft/releases/latest)** · [Install](#install) · [Shortcuts](#shortcuts) · [Build from source](#build-from-source)

![Luft analysing Kasparov against Topalov, 1999: coloured arrows on a blue board, with engine lines, moves, accuracy, and the evaluation graph beside it](docs/screenshots/hero.webp)

## Smart Paste

`Ctrl+V` opens a position or a game from the clipboard.

![A web page with a chess puzzle on the left; after Ctrl+V, the same position in Luft on the right, where Stockfish shows the mate in two as an arrow](docs/screenshots/smart-paste.png)

- **Pictures:** screenshots, printed diagrams, and book pages with several boards, recognised offline.
- **Links:** Lichess, Chess.com, and pictures on other websites.
- **Text and files:** FEN and PGN, also inside a longer text.

Photos of a real board are not supported. If a picture is unclear, the board editor opens with the doubtful squares marked.

## Features

- **Engine:** `Space` starts and stops it. It analyses the position on the board.
- **Arrows** show the top moves, coloured by how much worse they are than the best one. Clicking an arrowhead plays the move.
- **Engine lines:** pointing at a move shows its position on the board.
- **Whole-game analysis** marks inaccuracies, mistakes, and blunders, and adds better lines as variations.
- **Evaluation graph**, and accuracy for both sides.
- **Retry mistakes:** shows the position before each mistake and asks for a better move.
- **Threats, focus, exclude:** shows what the opponent threatens, or limits which moves the engine searches.
- **PGN files** with variations, comments, clocks, drawings, and several games.
- **Undo** for all changes to a game, and for paste, New Game, and Open.
- **Opening names** with ECO codes, offline.
- **Board editor**, also for Chess960.
- **Two layouts:** Classic (picture above) has the moves beside the board, Nibbler (below) has them under it.
- **Appearance:** 16 piece sets and 23 board themes.

| Nibbler layout, with Lc0 | Retry mistakes |
| --- | --- |
| ![The Nibbler layout: long engine lines and the evaluation graph beside the board, and the whole game as text below it](docs/screenshots/layout-nibbler.png) | ![Retrying a mistake: the card beside the board says "You played 8. Nh4. Find a better move."](docs/screenshots/retry.png) |
| **Drawings and themes** | **Board editor** |
| ![Coloured arrows and circles on a wooden board with the Merida pieces](docs/screenshots/drawings-themes.png) | ![The board editor with a random Chess960 starting position](docs/screenshots/board-editor.png) |

## Install

1. Download Luft from [GitHub Releases](https://github.com/tbt9czsdd4-droid/Luft/releases/latest) and unpack it.

   | System | Start |
   | --- | --- |
   | Linux, x86_64 | `./luft`, or `./install.sh` for a menu entry |
   | Windows, x86_64 | `luft.exe` (keep the `assets` folder beside it) |
   | macOS, Apple silicon | Drag `Luft.app` into **Applications** |

2. Get an engine, such as [Stockfish](https://stockfishchess.org/) or [Lc0](https://lczero.org/), and add it in **Preferences → Engines**.
3. Press `Space`.

- **Lc0** also needs a network file, set under **WeightsFile**. Set a node limit too, such as `10M`, because its memory use keeps growing.
- **Linux:** needs glibc 2.35 or newer (Ubuntu 22.04, Debian 12), fontconfig, and FreeType. `./install.sh --uninstall` removes Luft again.
- **macOS:** the app is not notarised. If macOS blocks it, run `xattr -cr /Applications/Luft.app` once. Open games with `Cmd+O`; opening them from the Finder does not work yet.

Luft is developed on Linux and tested less on Windows and macOS. Please [report problems](https://github.com/tbt9czsdd4-droid/Luft/issues).

## Shortcuts

`?` shows all of them, and **Preferences → Shortcuts** changes them. On macOS, use `Cmd` instead of `Ctrl`.

| Action | Key |
| --- | --- |
| Previous / next move | `Left` / `Right`, or the mouse wheel |
| Start / stop the engine | `Space` |
| More / fewer engine lines | `+` / `-` |
| Play the best move | `F1` |
| Show the threat | `T` |
| Analyse the whole game | `Ctrl+Shift+A` |
| Next mistake / retry mistakes | `M` / `R` |
| Smart Paste | `Ctrl+V` |
| Copy the position (FEN) / the game (PGN) | `Ctrl+C` / `Ctrl+Shift+C` |
| Open / save | `Ctrl+O` / `Ctrl+S` |
| Undo / redo | `Ctrl+Z` / `Ctrl+Y` |
| Flip the board | `F` |
| Switch between Classic and Nibbler | `L` |
| Board editor / preferences | `Ctrl+E` / `Ctrl+,` |
| Draw a circle / an arrow | Right-click / right-drag; `Shift` and `Alt` change the colour |

## Settings

Luft keeps all settings in one text file, `config.toml`:

- **Linux:** `~/.config/luft/`
- **Windows:** `%APPDATA%\luft\config\`
- **macOS:** `~/Library/Application Support/luft/`

For your own pieces or boards, put `pieces/<name>/` (`wK.svg` to `bP.svg`) or `boards/<name>.toml` ([examples](assets/boards)) beside it.

Luft closes without asking about unsaved changes, unless you turn on **Ask about unsaved changes** in **Preferences → General**.

## Build from source

You need Rust 1.97 or newer from [rustup.rs](https://rustup.rs/). On Linux, also:

- **Ubuntu, Debian:** `sudo apt install pkg-config libfontconfig1-dev libfreetype6-dev libxkbcommon-dev libwayland-dev`
- **Fedora:** `sudo dnf install pkg-config fontconfig-devel freetype-devel libxkbcommon-devel wayland-devel`

```bash
git clone https://github.com/tbt9czsdd4-droid/Luft.git
cd Luft
cargo run --release
```

On Linux, `./scripts/install-linux.sh` installs it into `~/.local`. Before a change, run `./scripts/check.sh`; the plan and the architecture are in [`ROADMAP.md`](ROADMAP.md).

## Licence and credits

[GPL-3.0-or-later](LICENSE). Inspired by [Nibbler](https://github.com/rooklift/nibbler), built with [Slint](https://slint.dev/), [shakmaty](https://github.com/niklasf/shakmaty), and [pgn-reader](https://github.com/niklasf/rust-pgn-reader).

Pieces and board textures come from [Lichess](https://github.com/lichess-org/lila) and their artists, except Elephant and Jester, which were drawn for Luft; opening names from [chess-openings](https://github.com/lichess-org/chess-openings) (CC0). Licences: [pieces](assets/pieces), [textures](assets/boards/textures/LICENSE), [recognition model](assets/models/LICENSE).
