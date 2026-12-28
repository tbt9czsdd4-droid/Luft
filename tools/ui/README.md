# Tools for checking the user interface

Scripts for development on Linux. They drive a dev build of Luft without a display, through Slint's debug MCP server, and take pictures. Tests and releases do not need them.

Needed: Python 3 with Pillow; Stockfish in `/usr/bin` for some pictures; Firefox and `wl-copy` for the Smart Paste picture (a real `Ctrl+V` of `games/article.html`); for Lc0, `LUFT_TEST_LC0` (the program) and `LUFT_TEST_LC0_NET` (the network).

| Command | What it does | Time |
| --- | --- | --- |
| `build.sh <tag>` | Builds the working tree for the scripts here, as `luft-dev-<tag>` | 30 s |
| `python3 menus.py [part]` | Every menu, entry, and shortcut in the builds `before` and `after`, compared to the pixel | 65 s |
| `python3 layout.py <before> <after> [part]` | Classic layout in four window sizes in two builds, compared to the pixel | 40 s |
| `python3 shots.py <tag> [part]` | Pictures of the Nibbler layout in four window sizes, with and without an engine | 30 s |
| `NESTED_WIDTH=2600 NESTED_HEIGHT=1800 nested.sh python3 pictures.py [part]`, then `python3 compose.py` | The pictures of the main README, from the build `current`, in `target/ui/readme/final`. Take the part `hero` alone: its engine uses 12 threads | 20 s |
| `python3 check_readme.py` | Shortcuts, links, and names in the main README against the code | 1 s |
| `python3 sheet.py <out.png> <columns> <scale> <title=file>...` | Puts pictures side by side, with titles | 1 s |
| `nested.sh python3 gate.py` | Start time and wakeups: release build against the installed copy. Leave the computer alone meanwhile | 65 s |
| `bench/run.sh [commit]` | Time of a step in a long game and of new engine lines, in both layouts | 1 to 2 min |

- `drive.py` is the module for new scripts (`from drive import *`): start the app with a game, press keys, click buttons.
- `nested.sh` runs any command in an invisible KWin with its own D-Bus session and config, and always stops it.
- In `menus.py`, the part "shortcuts" can show a blinking text cursor or a message that is just going away as a difference. Look at the pictures before searching for a bug.
- All output goes to `target/ui`. Nothing in it is needed later.
