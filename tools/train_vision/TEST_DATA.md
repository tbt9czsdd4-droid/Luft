# New test data for the board recognition

**Collected on 2026-12-27** (20 sets, 29 pictures) and checked in M22.11. It is now the final group of
`board_test.py`. The rest of this file is the order it was collected by; for another round, add the
names of these sets to the list of used ones.

Luft reads chess positions from pictures. It was measured with all piece sets of Lichess, so none of
them can show any more how well it reads a set that it has never met. This data replaces them (task
M22.11 in `ROADMAP.md`). It is only for private tests: never for training, never published, and
never added to this repository, which is public.

## Where to store it

```text
~/Pictures/luft-test-sets/
  pieces/<name>/wP.svg wN.svg wB.svg wR.svg wQ.svg wK.svg bP.svg ... bK.svg
  screenshots/<kind>-01-<source>.png   kind: site, program, book, video, or unsure
  screenshots/positions.txt
  SOURCES.txt
```

## Part 1: piece sets (at least 12, better 16 to 20)

- At least 10 ordinary sets, as used in programs, on websites, and in books, and 3 to 5 unusual ones.
- Flat pictures of all 12 pieces, seen from the front, all in the same scale. No 3D views.
- SVG is best. Otherwise PNG or WebP, square, at least 128 pixels, with a transparent background.
- **Really new.** Not one of these, also not under another name or in other colours: alpha, anarcandy,
  caliente, california, cardinal, cburnett (Wikipedia), celtic, chess7, chessboart, chessnut, companion,
  cooke, disguised, dubrovny, fantasy, firi, fresca, gioco, governor, horsey, icpieces, kiwen-suwi,
  kosal, leipzig, letter, maestro, merida, minimal-warmth, monarchy, mono, mpchess, papercut, pirouetti,
  pixel, reillycraig, rhosgfx, riohacha, shahi-ivory-brown, shapes, spatial, staunty, tatiana, totoy, xkcd.
  Compare by eye with <https://github.com/lichess-org/lila/tree/master/public/piece>, as many programs
  contain copies. The chess symbols of these fonts are used up too: DejaVu, FreeSerif, JuliaMono,
  Noto Sans Symbols 2, STIX Two Math, Font Awesome, Symbola.
- At most 2 sets by the same designer.
- Places to start, not checked yet: PyChess, Scid and Scid vs. PC, XBoard, GNOME Chess, Wikimedia
  Commons, and free chess fonts (for printed diagrams; draw each symbol as a picture).

## Part 2: screenshots (20 to 30)

- As many different looks as possible, at most 2 from the same source: about 8 from websites, 6 from
  programs or apps, 6 from books or magazines with different printed figures, and 4 from videos.
- 4 more that nobody can read completely (`unsure`): a window over the board, an edge cut off, or a
  piece caught in the middle of a move.
- The whole window or page, not only the board. No private data: no names of accounts, messages, or e-mails.
- One line for each picture in `positions.txt`:

```text
site-01-example.png: r3kb1r/p2nqppp/5n2/1B2p1B1/4P3/1Q6/PPP2PPP/2KR3R b
book-02-example.png#2: 8/5pk1/6p1/3P3p/2Q4P/6P1/5PK1/4q3 ?
unsure-01-example.png: unsure
```

  That is the pieces and the side to move: `w`, `b`, or `?` if the picture does not tell. `#2` is the
  second board of a picture, in reading order. Copy the FEN from the source if possible. Otherwise read
  it by eye and check it a second time, square by square.

## Rules

- Do not open the pictures with Luft or any other board recognition, and do not run `board_test.py` on
  them. Do not choose or drop anything because it looks easy or hard to read.
- Only what can be downloaded freely: no logins, no paywalls, no way around a block. Any licence is
  fine for private tests, but write it down.
- `SOURCES.txt` has one line for each set and picture: name, web address, version or date, author,
  and licence ("unclear" if it is not stated).

## Check at the end

- Every set has 12 readable files, and an overview picture of all sets shows no wrong or missing
  piece, no swapped colours, and no copy of a set from the list above.
- Every picture has a line in `positions.txt`, with 8 rows of 8 squares and one king of each colour.
- Report the number of sets and pictures, open questions, and doubtful licences. Do not describe which
  ones look difficult: whoever trains the network must not know.
