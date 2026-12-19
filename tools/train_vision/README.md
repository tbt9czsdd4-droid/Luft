# Luft Board-Vision Offline Training Pipeline (M12.2)

Reproducible offline PyTorch pipeline that generates synthetic 48×48 RGB chess
square tiles from Luft's bundled open-licensed SVG piece sets (`assets/pieces/`)
and board themes/textures (`assets/boards/`), trains `LuftPieceCnn`, benchmarks
generalization, and exports compact `LVIS` v1 weights into `assets/models/`.

## Setup

Requires [`uv`](https://docs.astral.sh/uv/) (Python 3.11–3.13; PyTorch CUDA 12.8
is configured on Linux, or CPU fallback works automatically):

```bash
uv sync --project tools/train_vision
```

## Train & export weights

```bash
uv run --project tools/train_vision python tools/train_vision/train.py \
    --epochs 48 --steps-per-epoch 750 --batch-size 192 --workers 12 \
    --out assets/models/chess_piece_cnn_v1.lvis
```

To run a leave-piece-sets-out generalization ablation (e.g., holding out
`cburnett` and `merida` from training):

```bash
uv run --project tools/train_vision python tools/train_vision/train.py \
    --epochs 16 --steps-per-epoch 400 --exclude-sets cburnett,merida \
    --out tools/train_vision/runs/ablation_holdout.lvis
```

## Benchmark an exported `.lvis` model

```bash
uv run --project tools/train_vision python tools/train_vision/benchmark.py \
    --model assets/models/chess_piece_cnn_v1.lvis
```

## Weight format (`LVIS` v1)

Defined in `format_lvis.py`: little-endian binary header (`b"LVIS"`, version,
input dims, normalization constants, JSON metadata), folded `f32` layers
(`Conv3x3`, `DwConv3x3`, `PwConv1x1`, `GlobalAvgMaxPool`, `Linear` with
ReLU/residual skip flags), and a trailing IEEE CRC-32 checksum.
