# Luft

Luft is a fast desktop program for analysing chess games with an engine. It is written in Rust with [Slint](https://slint.dev/) and inspired by [Nibbler](https://github.com/rooklift/nibbler).

An engine of your choice runs on the position in front of you, and its best moves appear as arrows on the board. Engines like Stockfish and neural network engines like Lc0 are supported equally well. Your games stay in normal PGN files. There is no database, no account, and no telemetry, and Luft goes online only for a link that you paste or import.

![Luft in the Classic layout: Stockfish analyses a position of the Immortal Game, with arrows on the board, engine lines, moves with variations, accuracy, evaluation graph, and a comment beside it](docs/screenshots/layout-classic.png)

**[Download](https://github.com/tbt9czsdd4-droid/Luft/releases/latest)** for Linux, Windows, and macOS (16 MB or less) · [Install](#install) · [Set up an engine](#set-up-an-engine) · [Keyboard shortcuts](#keyboard-shortcuts)

## Two layouts

**Classic**, shown above, has everything beside a large board. **Nibbler** has the moves below the board as running text, and more room for engine lines and the evaluation graph beside it. The board is smaller there.

Switch in **View → Layout** or **Preferences → General**. In both layouts you can drag the gap between the areas to resize them; a double-click resets it.

![The same position in the Nibbler layout with Lc0: engine lines over two rows, evaluation graph, accuracy, and comment beside the board, and the whole game as running text below it](docs/screenshots/layout-nibbler.png)

## Features

### Analysis

- **Any UCI engine:** press `Space` to start. The engine then follows you through the game, and earlier results are kept when you return to a position.
- **Arrows:** coloured by how much worse a move is than the best one. Click an arrowhead to play the move. There are three arrow styles, and the label can show the score or win rate, and with Lc0 also visits or policy.
- **Engine lines:** point at a move to preview the line up to it on the board, or click it to play the line. `+` and `-` change the number of lines.
- **Lc0:** moves are ranked by visits, and a row with N, P, Q, D, M, U, S, and V can be shown under each line. Here `+` and `-` change how many moves are listed, without interrupting the search.
- **Focus and exclude:** let the engine look only at certain moves, or leave some out, with the two buttons at the end of each engine line. `X` excludes the best move, `Shift+X` allows all moves again.
- **Threats:** `T` shows what the opponent would play if it were their turn.

### Learn from your games

- **Whole-game analysis** (`Ctrl+Shift+A`): by time, depth, or nodes per move. Luft marks inaccuracies `?!`, mistakes `?`, and blunders `??`, and adds the better line as a variation. **Engine → Remove Auto-Annotations** takes it all out again.
- **Evaluation graph:** click it to jump to a move. `M` and `Shift+M` go to the next and previous mistake.
- **Accuracy:** shown for both sides once every position has an evaluation, also in imported games that already contain them.
- **Retry your mistakes** (`R`): Luft shows the position before each `?` and `??` and hides everything that gives the answer away. Find a better move on the board. Besides the best move, other good moves count too: the engine checks them in about a second. Your game is not changed.

![Retrying a mistake: the card beside the board says "You played 8. Nh4. Find a better move."](docs/screenshots/retry.png)

### Games

- **PGN files** with one or many games, nested variations, comments, move marks, clocks, and drawings. A list with a filter helps you find a game, and `Ctrl+Right` and `Ctrl+Left` step through the file.
- **Files with errors:** if some games cannot be read, Luft opens the others and tells you what it skipped. Saving then asks for a new file, so the original stays complete.
- **Import from a link:** paste a link to a Lichess game, study, puzzle, or broadcast, or to a Chess.com game. A puzzle opens where it starts, with the solution as the next moves. Links to an analysis board or a board editor open their position without going online, and a link to a picture on any website is downloaded and read like a pasted picture.
- **Paste any text** (`Ctrl+V`): Luft finds the positions and links in it, for example in a mail, a forum post, or an engine log, and also boards drawn with characters. Several finds open as a list. Moves can have figurines (`♘f3`), the piece letters of German, French, Spanish, Italian, Dutch, or Portuguese, or forms such as `e2e4` and `Ng1-f3`. If a move is not legal, the game opens up to it, and Luft names it.
- **Paste a file:** copy a PGN file or a picture in the file manager and press `Ctrl+V`. A PGN file opens as with **File → Open PGN…**, so saving writes to it. A path as text works too.
- **Undo** (`Ctrl+Z`) covers all changes to a game, and also New Game, Open, and paste.
- **Opening names** with ECO codes, recognised offline, also after transpositions.
- **Players, result, and clocks** above and below the board, if the game has them.
- **Drawings:** right-click for a circle, right-drag for an arrow, in four colours. They are saved in the PGN file, in the format that Lichess uses.

![Coloured arrows and circles on a wooden board with the Merida pieces](docs/screenshots/drawings-themes.png)

### Positions from pictures

Copy a screenshot that contains a chessboard, for example from a website, a video, or a PDF, and press `Ctrl+V`. Or choose **File → Import Position from Image…** (PNG, JPEG, or WebP). Luft finds the board and recognises the pieces in about 0.1 seconds, on your computer and without the internet.

The result opens in the board editor, where uncertain squares are marked. The side to move comes from a check or from the marked squares of the last move. If the picture shows neither, Luft assumes the side at the bottom and says so below **Side to move**. If the board is upside down, use **Rotate 180°**; if it was not found, use **Adjust Crop** and select it yourself. With **Fast image paste** in **Preferences → General**, clear results go straight to the main board.

If the picture shows several boards, for example a page of a chess book, they open as a list in reading order, with the board from the picture beside each position. Positions marked **Check** were not read for sure and open in the board editor first. Loading one from there changes only this position, and the list stays.

This works for boards on a screen and printed diagrams, not for photos of a real board.

![A screenshot with a chessboard on the left, and the recognised position in the board editor on the right](docs/screenshots/image-import.png)

### Board editor and Chess960

`Ctrl+E` opens the board editor in its own window. Set up any position, or a Chess960 starting position at random or by its number (0–959). Luft checks whether the position is legal while you edit.

![The board editor with a random Chess960 starting position](docs/screenshots/board-editor.png)

### Preferences

`Ctrl+,` opens the preferences. Changes apply and are saved at once. There are 16 piece sets and 23 board themes, and you can change almost every shortcut.

| Board & Pieces | Analysis |
| --- | --- |
| ![Preferences for the board: coordinates, highlights, move animation, and piece sets](docs/screenshots/preferences-board.png) | ![Preferences for the analysis: arrow style, knight arrows, and what is shown](docs/screenshots/preferences-analysis.png) |

### Not included

Luft is for analysing games, not for managing or playing them. It has no game database, no online opening explorer, no games against the engine, no sounds, and no 3D board.

## Install

Download the archive for your computer from [GitHub Releases](https://github.com/tbt9czsdd4-droid/Luft/releases/latest). It needs about 35 MB when unpacked, and `SHA256SUMS.txt` has the checksums. An engine is not included; see [Set up an engine](#set-up-an-engine).

| System | File | Start |
| --- | --- | --- |
| Linux, x86_64 | `luft-<version>-linux-x86_64.tar.gz` | Unpack it and run `./luft`, or install it with `./install.sh`. |
| Windows, x86_64 | `luft-<version>-windows-x86_64.zip` | Unpack it and run `luft.exe`. Keep the `assets` folder beside it. |
| macOS, Apple silicon | `luft-<version>-macos-arm64.zip` | Unpack it and drag `Luft.app` into **Applications**. |

- **Linux:** `./install.sh` installs for your user into `~/.local`, with a menu entry, and `./install.sh --uninstall` removes it again. For all users: `PREFIX=/usr/local sudo -E ./install.sh`. Luft needs glibc 2.35 or newer (Ubuntu 22.04, Debian 12, or later), fontconfig, and FreeType.
- **macOS:** the app is not notarised by Apple. If macOS refuses to open it, run `xattr -cr /Applications/Luft.app` once. For Macs with an Intel processor, [build it yourself](#build-from-source).

Luft is developed on Linux. The versions for Windows and macOS are built from the same code but are used far less, so please [report problems](https://github.com/tbt9czsdd4-droid/Luft/issues).

### Open PGN files from your file manager

`luft game.pgn` starts Luft with a file. Each file opens in its own window.

- **Linux:** after `./install.sh`, Luft is in the **Open With** menu of `.pgn` files. To make it the default: `xdg-mime default luft.desktop application/vnd.chess-pgn`
- **Windows:** right-click a `.pgn` file, choose **Open with → Choose another app**, and pick `luft.exe`.
- **macOS:** the Finder cannot open files with Luft yet. Use `Cmd+O`, or `open -n -a Luft --args /full/path/game.pgn` in a terminal.

## Set up an engine

1. Install an engine, for example [Stockfish](https://stockfishchess.org/) or [Lc0](https://lczero.org/). Lc0 also needs a network file.
2. Start Luft. If it finds Stockfish or Lc0 in one of the usual folders, it offers to add it, for Stockfish with suitable values for `Threads` and `Hash`.
3. If it finds nothing, or you want another engine: open **Preferences → Engines** (`Ctrl+,`), click **+ Add Engine**, and choose the program file.
4. Press `Space`.

The engine's options are on the same page. For Lc0, set the network file under **WeightsFile**. Lc0 needs more and more memory while it runs, so a node limit such as `10M` is a good idea; you can set one there too.

If an engine does not work as expected, turn on **Engine → Log Engine I/O** and open **Engine → Engine I/O Log…** to see what Luft and the engine send each other.

## Keyboard shortcuts

On macOS, use `Cmd` instead of `Ctrl`. You can change all of them except `Esc` in **Preferences → Shortcuts**. Press `?` in Luft to see the current ones.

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

All settings are in one text file, `config.toml`. Luft writes it for you and keeps your own comments in it.

- **Linux:** `~/.config/luft/config.toml`
- **Windows:** `%APPDATA%\luft\config\config.toml`
- **macOS:** `~/Library/Application Support/luft/config.toml`

To use another file, set the environment variable `LUFT_CONFIG`.

**Closing with unsaved changes:** Luft closes without asking. To be asked first, turn on **Ask about unsaved changes** in **Preferences → General**.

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

A release build is optimised for size and takes a few minutes. On Linux, `./scripts/install-linux.sh` then installs it into `~/.local`. `cargo install` does not copy the `assets` folder; if Luft cannot find it, set `LUFT_ASSETS_DIR` to its path.

### Development

| Folder | Content |
| --- | --- |
| `crates/core` | Chess rules, game tree, PGN and FEN, evaluations, openings |
| `crates/engine` | Running UCI engines and reading their output |
| `crates/vision` | Recognising a chessboard in a picture |
| `crates/app` | The program itself, with the Slint user interface in `ui/` |
| `assets` | Pieces, boards, openings, recognition model, icons, licences |
| `scripts` | Checks, and packaging for the three systems |
| `tests/fixtures` | Recorded engine output, games, and pictures for the tests |
| `tools` | Training of the recognition model, and scripts that drive the program for pictures and comparisons |

Run `./scripts/check.sh` before a change: it checks formatting, runs Clippy, and runs all tests, which need neither an engine nor the internet. [`ROADMAP.md`](ROADMAP.md) has the plan and the architecture, and [`DECISIONS.md`](DECISIONS.md) explains past decisions.

## Licence and credits

Luft is free software under the **GNU General Public License v3.0 or later** ([`LICENSE`](LICENSE)).

- [Nibbler](https://github.com/rooklift/nibbler) by rooklift is the model for much of Luft's behaviour.
- The piece sets and board textures come from [Lichess](https://github.com/lichess-org/lila) and their artists; Elephant and Jester were drawn for Luft. Each set in [`assets/pieces`](assets/pieces) has its own licence file; for the textures, see [`assets/boards/textures/LICENSE`](assets/boards/textures/LICENSE).
- The opening names come from [lichess-org/chess-openings](https://github.com/lichess-org/chess-openings) (CC0).
- The model for recognising pictures was trained for Luft; see [`assets/models/LICENSE`](assets/models/LICENSE).
- Built with [Slint](https://slint.dev/), [shakmaty](https://github.com/niklasf/shakmaty), and [pgn-reader](https://github.com/niklasf/rust-pgn-reader).
