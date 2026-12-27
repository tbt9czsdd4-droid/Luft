# Smart Paste cases

`cases.txt` holds 42 texts as people really copy them (written for M22, 2026-12-27).
Cases are separated by a line `=====`. The first line of a case is `name -> expected result`;
everything after it is the clipboard text. On Windows, Git may turn the line ends into CRLF.

- `position`, `n plies`, `n positions`: opens offline. `n plies` counts half-moves on the main line.
- `link`, `n links`, `image link`: recognised as a link to download; the test must not use the network.
- `pgn file`, `image`: opens a local file or an embedded picture.
- `message`: cannot be opened; Luft says why.

Luft 0.2.0 opens 8 of the 42. The goal of M22 is at least 38; three of them can only give a message.
