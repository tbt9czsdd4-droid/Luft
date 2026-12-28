# Luft

**Fast chess analysis on your desktop.** Stockfish or Lc0, the best moves as arrows on the board, and your games in plain PGN files. For Linux, Windows, and macOS.

**[Download](https://github.com/tbt9czsdd4-droid/Luft/releases/latest)** · [Install](#install) · [Shortcuts](#shortcuts) · [Build from source](#build-from-source)

![Luft analysing Kasparov against Topalov, 1999: coloured arrows on a blue board, with engine lines, moves, accuracy, and the evaluation graph beside it](docs/screenshots/hero.webp)

A 16 MB download, written in Rust, that starts instantly. No account, no database, no telemetry.

## Smart Paste

Copy anything with chess in it and press `Ctrl+V`.

![A web page with a chess puzzle on the left; after Ctrl+V, the same position in Luft on the right, where Stockfish shows the mate in two as an arrow](docs/screenshots/smart-paste.png)

- **Pictures:** screenshots, diagrams, whole book pages. Read in about 0.1 seconds, offline.
- **Links:** Lichess, Chess.com, or a picture on any website.
- **Text and files:** FEN and PGN, even in the middle of a mail.

Photos of a real board do not work. If Luft is not sure about a picture, it marks the squares to check.

## Features

- **Any UCI engine:** `Space` starts it, and it follows you through the game.
- **Arrows** show how good each move is. Click an arrowhead to play it.
- **Engine lines:** point at a move to see it on the board.
- **Whole-game analysis** marks the mistakes and adds better lines.
- **Retry your mistakes:** find the better move yourself.
- **Threats, focus, exclude:** see what the opponent wants, or choose which moves the engine looks at.
- **Full PGN support:** variations, comments, clocks, drawings, and files with many games.
- **Undo** for everything, even a paste or a new game.
- **Opening names**, offline, and **Chess960**.
- **Your style:** two layouts, 16 piece sets, 23 board themes, and your own shortcuts.

| Nibbler layout, with Lc0 | Retry your mistakes |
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
| Next mistake / retry your mistakes | `M` / `R` |
| Smart Paste | `Ctrl+V` |
| Copy the position (FEN) / the game (PGN) | `Ctrl+C` / `Ctrl+Shift+C` |
| Open / save | `Ctrl+O` / `Ctrl+S` |
| Undo / redo | `Ctrl+Z` / `Ctrl+Y` |
| Flip the board | `F` |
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
