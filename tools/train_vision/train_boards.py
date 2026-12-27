"""Second step of the training: whole boards, so that the network can compare squares with each other.

`train.py` teaches the network to read one square. This script adds a small layer in which every square
looks at the other 63 (`crates/vision/src/board_layer.rs`), and trains both together on boards from
`board_synth.py`. The boards are drawn while the training runs, so nothing is saved but the weights:

    uv run --project tools/train_vision python tools/train_vision/train_boards.py \
        --start tools/train_vision/runs/squares.lvis --out tools/train_vision/runs/boards.lvis
"""

from __future__ import annotations

import argparse
import datetime as dt
import math
import os
import random
import time
from collections import deque
from collections.abc import Iterator
from pathlib import Path

import numpy as np
import torch
import torch.nn as nn
import torch.nn.functional as F

from board_synth import draw_board
from format_lvis import (
    FLAG_ADD_SKIP,
    FLAG_RELU,
    FLAG_SAVE_SKIP,
    OP_CONV3X3,
    OP_DWCONV3X3,
    OP_GLOBAL_AVG_MAX_POOL,
    OP_LINEAR,
    OP_PWCONV1X1,
    BoardLayer,
    LvisModelData,
    read_lvis,
    run_lvis_numpy,
    write_lvis,
)
from synth import REPO_ROOT, AssetBank

BUNDLED = REPO_ROOT / "assets/models/chess_piece_cnn_v1.lvis"
# Other sets than in `train.py`, and more of them. The network knows the old ones too well: it reads
# them without mistakes, so there would be nothing to learn from the other squares.
VARIED_SETS = {"per_folder": 40, "per_font": 40, "invented": 3000, "families": 4000, "figures": 1500, "seed": 20261228}
LOOKS, INNER, HEADS = 2, 64, 4


# --- Network --------------------------------------------------------------------------------

class SquareNet(nn.Module):
    """The network for one square, with the weights of an `.lvis` file."""

    def __init__(self, model: LvisModelData) -> None:
        super().__init__()
        self.layers = model.layers
        self.weights, self.biases = nn.ParameterList(), nn.ParameterList()
        for layer in model.layers:
            shape = {OP_CONV3X3: (layer.out_dim, layer.in_dim, 3, 3), OP_DWCONV3X3: (layer.out_dim, 1, 3, 3),
                     OP_PWCONV1X1: (layer.out_dim, layer.in_dim, 1, 1), OP_LINEAR: (layer.out_dim, layer.in_dim)}.get(layer.op_code, (0,))
            self.weights.append(nn.Parameter(torch.from_numpy(layer.weights.reshape(shape).copy())))
            self.biases.append(nn.Parameter(torch.from_numpy(layer.biases.copy())))

    def forward(self, x: torch.Tensor) -> tuple[torch.Tensor, torch.Tensor]:
        """Features and logits."""
        skip = features = x
        for layer, weight, bias in zip(self.layers, self.weights, self.biases):
            features = x
            if layer.flags & FLAG_SAVE_SKIP:
                skip = x
            if layer.op_code == OP_GLOBAL_AVG_MAX_POOL:
                x = torch.cat([x.mean((2, 3)), x.amax((2, 3))], 1)
            elif layer.op_code == OP_LINEAR:
                x = F.linear(x, weight, bias)
            else:
                x = F.conv2d(x, weight, bias, layer.stride, 0 if layer.op_code == OP_PWCONV1X1 else 1,
                             groups=layer.in_dim if layer.op_code == OP_DWCONV3X3 else 1)
            if layer.flags & FLAG_ADD_SKIP:
                x = x + skip
            if layer.flags & FLAG_RELU:
                x = x.relu()
        return features, x


class Look(nn.Module):
    """Every square asks the others, and then thinks about the answer."""

    def __init__(self, features: int) -> None:
        super().__init__()
        self.norm, self.question, self.answer = nn.LayerNorm(features), nn.Linear(features, 3 * INNER), nn.Linear(INNER, features)
        self.think_norm, self.think_up, self.think_down = nn.LayerNorm(features), nn.Linear(features, features), nn.Linear(features, features)
        nn.init.zeros_(self.answer.weight)
        nn.init.zeros_(self.think_down.weight)

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        boards = len(x)
        question, key, value = self.question(self.norm(x)).view(boards, 64, 3, HEADS, -1).permute(2, 0, 3, 1, 4)
        x = x + self.answer(F.scaled_dot_product_attention(question, key, value).transpose(1, 2).reshape(boards, 64, INNER))
        return x + self.think_down(self.think_up(self.think_norm(x)).relu())


class BoardNet(nn.Module):
    def __init__(self, model: LvisModelData) -> None:
        super().__init__()
        features = model.layers[-1].in_dim
        self.squares = SquareNet(model)
        self.looks = nn.ModuleList(Look(features) for _ in range(LOOKS))
        self.norm, self.correction = nn.LayerNorm(features), nn.Linear(features, model.num_classes)
        # At the start, the board changes nothing.
        nn.init.zeros_(self.correction.weight)
        nn.init.zeros_(self.correction.bias)

    def board_parameters(self) -> list[nn.Parameter]:
        """In the order of `format_lvis.board_layer_shapes`."""
        return [p for part in (self.looks, self.norm, self.correction) for p in part.parameters()]

    def forward(self, tiles: torch.Tensor) -> tuple[torch.Tensor, torch.Tensor]:
        """Logits (boards, 64, classes) of each square alone, and with the whole board."""
        features, alone = self.squares(tiles)
        x, alone = features.view(-1, 64, features.shape[-1]), alone.view(-1, 64, alone.shape[-1])
        for look in self.looks:
            x = look(x)
        return alone, alone + self.correction(self.norm(x))

    def export(self, model: LvisModelData, metadata: dict[str, object]) -> LvisModelData:
        def array(parameter: nn.Parameter) -> np.ndarray:
            return parameter.detach().cpu().numpy().astype(np.float32)
        for layer, weight, bias in zip(model.layers, self.squares.weights, self.squares.biases):
            layer.weights, layer.biases = array(weight).ravel(), array(bias)
        model.board = BoardLayer(LOOKS, INNER, HEADS, [array(p) for p in self.board_parameters()])
        model.metadata = {**model.metadata, **metadata}
        return model


# --- Boards ---------------------------------------------------------------------------------

class Boards(torch.utils.data.IterableDataset):
    """Endless batches of tiles (boards, 64, 48, 48, 3) and classes (boards, 64)."""

    def __init__(self, bank: AssetBank, seed: int, batch: int) -> None:
        self.bank, self.seed, self.batch = bank, seed, batch

    def __iter__(self) -> Iterator[tuple[torch.Tensor, torch.Tensor]]:
        worker = torch.utils.data.get_worker_info()
        count = 0
        while True:
            boards = [draw_board(self.bank, random.Random(f"{self.seed}/{worker.id}/{count + i}")) for i in range(self.batch)]
            count += self.batch
            yield torch.from_numpy(np.stack([tiles for tiles, _ in boards])), torch.from_numpy(np.stack([labels for _, labels in boards])).long()


def to_input(tiles: torch.Tensor, device: torch.device) -> torch.Tensor:
    return tiles.to(device, non_blocking=True).view(-1, *tiles.shape[2:]).permute(0, 3, 1, 2).float() / 127.5 - 1.0


def vary(x: torch.Tensor) -> torch.Tensor:
    """Moves, scales, and colours the tiles a little, all 64 of a board in the same way."""
    boards, device = len(x) // 64, x.device

    def spread(*shape: int) -> torch.Tensor:
        return (torch.rand(boards, *shape, device=device) * 2 - 1).repeat_interleave(64, 0)
    place, scale = torch.zeros(len(x), 2, 3, device=device), 1 + 0.05 * spread(2)
    place[:, 0, 0], place[:, 1, 1], place[:, :, 2] = scale[:, 0], scale[:, 1], 0.04 * spread(2)
    x = F.grid_sample(x, F.affine_grid(place, list(x.shape), align_corners=False), align_corners=False, padding_mode="border")
    return (x * (1 + 0.1 * spread(1, 1, 1)) + 0.06 * spread(3, 1, 1)).clamp(-1, 1)


# --- Training -------------------------------------------------------------------------------

def loss_of(logits: torch.Tensor, labels: torch.Tensor, smoothing: float) -> torch.Tensor:
    weights = torch.where(labels == 0, 0.4, 1.0)  # Half of the squares are empty.
    return (F.cross_entropy(logits.float().flatten(0, 1), labels.flatten(), label_smoothing=smoothing, reduction="none") * weights.flatten()).mean()


@torch.no_grad()
def boards_right(net: BoardNet, batches: list[tuple[torch.Tensor, torch.Tensor]], device: torch.device) -> tuple[float, float]:
    """Part of the boards without a mistake, for squares alone and for the whole board."""
    right = torch.zeros(2)
    for tiles, labels in batches:
        for i, logits in enumerate(net(to_input(tiles, device))):
            right[i] += (logits.argmax(-1).cpu() == labels).all(1).float().mean() / len(batches)
    return right[0].item(), right[1].item()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--start", type=Path, default=BUNDLED, help="weights for single squares, from train.py")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--boards", type=int, default=150_000, help="how many boards to draw")
    parser.add_argument("--repeat", type=int, default=2, help="how often the network sees each board")
    parser.add_argument("--batch", type=int, default=64)
    parser.add_argument("--lr", type=float, default=7e-4, help="for the board layer")
    parser.add_argument("--square-lr", type=float, default=1e-4, help="for the rest, which is trained already")
    parser.add_argument("--workers", type=int, default=max(1, (os.cpu_count() or 4) - 2))
    parser.add_argument("--seed", type=int, default=1)
    args = parser.parse_args()

    started = time.time()
    torch.manual_seed(args.seed)
    random.seed(args.seed)
    device = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    model = read_lvis(args.start)
    net = BoardNet(model).to(device)
    bank = AssetBank(varied_sets=VARIED_SETS)
    print(f"{len(bank.set_names)} piece sets in {time.time() - started:.0f} s, training on {device}", flush=True)

    # The workers share the pictures of the pieces with this process, which needs "fork".
    batches = iter(torch.utils.data.DataLoader(Boards(bank, args.seed, args.batch), batch_size=None, num_workers=args.workers,
                                               pin_memory=device.type == "cuda", prefetch_factor=4, multiprocessing_context="fork"))
    # New boards, but with known piece sets: this only shows that the training works. `board_test.py` decides.
    check = [next(batches) for _ in range(16)]

    board_layer, squares = net.board_parameters(), list(net.squares.parameters())
    groups = [{"params": board_layer, "lr": args.lr}, {"params": squares, "lr": args.square_lr}]
    optimizer = torch.optim.AdamW(groups, weight_decay=0.01)
    steps = args.boards * args.repeat // args.batch

    def rate(step: int) -> float:
        return min(1.0, (step + 1) / 200) * (0.02 + 0.98 * 0.5 * (1 + math.cos(math.pi * min(1.0, step / steps))))
    scheduler = torch.optim.lr_scheduler.LambdaLR(optimizer, rate)
    average = {name: value.detach().clone() for name, value in net.state_dict().items()}
    fast_net = torch.compile(net) if device.type == "cuda" else net
    seen: deque[tuple[torch.Tensor, torch.Tensor]] = deque(maxlen=200)

    training = time.time()
    for step in range(steps):
        if step % args.repeat == 0:
            seen.append(next(batches))
            tiles, labels = seen[-1]
        else:
            tiles, labels = random.choice(seen)
        labels = labels.to(device, non_blocking=True)
        with torch.autocast(device.type, dtype=torch.bfloat16):
            alone, whole = fast_net(vary(to_input(tiles, device)))
        # Squares alone still count a little, so that the board layer starts from good answers.
        loss = loss_of(whole, labels, 0.02) + 0.3 * loss_of(alone, labels, 0.03)
        optimizer.zero_grad(set_to_none=True)
        loss.backward()
        nn.utils.clip_grad_norm_(net.parameters(), 1.0)
        optimizer.step()
        scheduler.step()
        with torch.no_grad():
            torch._foreach_lerp_(list(average.values()), list(net.state_dict().values()), 1 - min(0.998, (1 + step) / (10 + step)))
        if (step + 1) % max(1, steps // 10) == 0:
            alone_right, whole_right = boards_right(net, check, device)
            print(f"{step + 1}/{steps} steps, {time.time() - training:.0f} s: boards right {alone_right:.1%} alone, {whole_right:.1%} together", flush=True)

    net.load_state_dict(average)
    alone_right, whole_right = boards_right(net, check, device)
    print(f"Average of the weights: boards right {alone_right:.1%} alone, {whole_right:.1%} together")
    exported = net.export(model, {
        "architecture": "LuftPieceCnn-DwSep-48-v2 + board layer",
        "boards_trained_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "boards": args.boards, "boards_seed": args.seed,
    })
    size = write_lvis(args.out, exported)

    tiles = check[0][0][0]
    with torch.no_grad():
        expected = net.cpu()(to_input(tiles[None], torch.device("cpu")))[1][0].numpy()
    difference = float(np.abs(run_lvis_numpy(read_lvis(args.out), tiles.numpy(), whole_board=True) - expected).max())
    if difference > 1e-3:
        raise RuntimeError(f"The exported weights give other results: {difference:.5f}")
    print(f"{args.out}: {size:,} bytes after {(time.time() - started) / 60:.1f} min, largest difference {difference:.1e}", flush=True)
    os._exit(0)  # Without waiting for the workers, which would draw forever.


if __name__ == "__main__":
    main()
