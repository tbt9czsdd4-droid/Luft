# Luft Board-Vision Offline Training Pipeline (M12.2)

Reproducible offline PyTorch pipeline that generates synthetic 48×48 RGB chess
square tiles from open-licensed piece sets and Luft's board themes/textures
(`assets/boards/`), trains `LuftPieceCnn`, benchmarks
generalization, and exports compact `LVIS` weights into `assets/models/`. A second step trains on
whole boards, so that the network can compare the squares with each other.

## Setup

Requires [`uv`](https://docs.astral.sh/uv/) (Python 3.11–3.13; PyTorch CUDA 12.8
is configured on Linux, or CPU fallback works automatically):

```bash
uv sync --project tools/train_vision
```

## Piece sets for training

- the sets in `assets/pieces/`, also with other colours, and 30 simple sets of our own
  (`procedural_pieces.py`);
- about 4,900 varied sets from `piece_sources.py`: the same free sets, `papercut` and `totoy` from
  Lichess, and the chess symbols of free fonts, all with changed proportions, line widths, and
  colours, and 4,600 invented sets: 1,500 whose pieces are drawn one by one (`piece_shapes.py`),
  2,500 families whose king, queen, and bishop share the foot, stem, and head, and 600 with figures
  that nobody can name, so that the network learns to be unsure (both `piece_families.py`).

The first run fetches the fonts into `~/.cache/luft-vision-train` and the Lichess sets into
`~/.cache/luft-vision-test`, at fixed versions. Symbola is only used if the system has it
(Fedora: `gdouros-symbola-fonts`). Every new source needs a licence that fits GPL-3.0-or-later and an
entry in `assets/models/LICENSE`. Never train with sets or screenshots that are for testing.

## Train & export weights

```bash
uv run --project tools/train_vision python tools/train_vision/train.py --out tools/train_vision/runs/squares.lvis
uv run --project tools/train_vision python tools/train_vision/train_boards.py \
    --start tools/train_vision/runs/squares.lvis --out tools/train_vision/runs/boards.lvis
uv run tools/train_vision/board_test.py --model tools/train_vision/runs/boards.lvis
```

**Whole boards** (`train_boards.py`, about 5 minutes): adds a small layer in which every square looks
at the other 63, and trains it together with the rest. The boards come from `board_synth.py`: one
piece set, one board, and one kind of damage for all 64 squares, with 9,500 varied sets that `train.py`
did not use. They are drawn while the training runs, about 1,200 per second. Without `--start` it goes
on from the bundled weights, which is enough after small changes to the boards.

**Single squares** (`train.py`): this draws 6 million tiles on all cores into a temporary file next to `--out` (41 GB) and shows them
to the network 12 times with small changes. It took 26 minutes on 16 threads with an RTX 5080 (10 for the tiles, 16 for the training). Without
`--out` it overwrites the bundled weights, which then lack the board layer. For a quick try: `--tiles 1200000 --epochs 8`.

To run a leave-piece-sets-out generalization ablation (e.g., holding out
`cburnett` and `merida` from training):

```bash
uv run --project tools/train_vision python tools/train_vision/train.py \
    --tiles 1200000 --epochs 8 --exclude-sets cburnett,merida \
    --out tools/train_vision/runs/ablation_holdout.lvis
```

## Benchmark an exported `.lvis` model

```bash
uv run --project tools/train_vision python tools/train_vision/benchmark.py \
    --model assets/models/chess_piece_cnn_v1.lvis
```

## Measure whole boards

`benchmark.py` looks at single squares. This measures complete boards through the real Rust code
(`crates/vision/examples/score_boards.rs`), and it needs neither PyTorch nor `uv sync`:

```bash
uv run tools/train_vision/board_test.py                 # the bundled weights
uv run tools/train_vision/board_test.py --model new.lvis
```

It takes about a minute on 8 cores. The first run fetches the Lichess piece sets (6 MB, fixed
commit) into `~/.cache/luft-vision-test`, because some of them may only be used for tests. The
pictures are always the same; they and `results.tsv`, with one line per picture, are in
`target/vision-test`. The group `sheets` has pages
with several boards: in rows, in columns of text, and one board with small previews beside it. The
section "Pictures with several boards" says how many were found and whether their order is right,
and "Taken for a board, but none" must stay close to 0. The column "side told" counts boards
where a check or the marked last move gives the side to move, and "told, wrong" how often that was
wrong; it should stay 0. `--final` measures the piece sets and screenshots that are kept back until the work on a
model is finished: do not use it to choose between models, and do not look at its pictures while you
train. They are private and come from `~/Pictures/luft-test-sets` (`TEST_DATA.md`). `--draw-only`
draws the pictures without scoring them.

Without `--final`, own screenshots are included if `~/Pictures/luft-screenshots` (or `--real FOLDER`) has a
`positions.txt` with lines such as `file.png: FEN`, `file.png#2: FEN` for a second board, or
`file.png: unsure` for a board that nobody can read completely.

## Weight format (`LVIS`)

Defined in `format_lvis.py`: little-endian binary header (`b"LVIS"`, version,
input dims, normalization constants, JSON metadata), folded `f32` layers
(`Conv3x3`, `DwConv3x3`, `PwConv1x1`, `GlobalAvgMaxPool`, `Linear` with
ReLU/residual skip flags), in version 2 the board layer, and a trailing IEEE CRC-32 checksum.
