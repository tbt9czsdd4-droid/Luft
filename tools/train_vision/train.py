"""Reproducible offline PyTorch trainer and LVIS exporter for Luft board vision (M12.2).

Example usage:
    uv run --project tools/train_vision python tools/train_vision/train.py \
        --epochs 30 --steps-per-epoch 600 --batch-size 128 --workers 10
"""

from __future__ import annotations

import argparse
import copy
import datetime as dt
import math
import random
import time
from pathlib import Path

import numpy as np
import torch
import torch.nn as nn
from torch.utils.data import DataLoader, Dataset

from benchmark import (
    build_unseen_style_bank,
    evaluate_fixtures,
    evaluate_synthetic_suite,
)
from format_lvis import read_lvis, run_lvis_numpy, write_lvis
from model import LuftPieceCnn
from synth import REPO_ROOT, AssetBank, generate_tile

DEFAULT_OUTPUT_MODEL = REPO_ROOT / "assets" / "models" / "chess_piece_cnn_v1.lvis"


class OnTheFlyTileDataset(Dataset[tuple[torch.Tensor, int]]):
    """Generates fresh augmented chess square tiles on the fly per worker."""

    def __init__(
        self,
        bank: AssetBank,
        length: int,
        base_seed: int,
        tile_size: int = 48,
        hard_prob: float = 0.32,
    ) -> None:
        self.bank = bank
        self.length = length
        self.base_seed = base_seed
        self.tile_size = tile_size
        self.hard_prob = hard_prob
        self.epoch = 0

    def set_epoch(self, epoch: int) -> None:
        self.epoch = epoch

    def __len__(self) -> int:
        return self.length

    def __getitem__(self, idx: int) -> tuple[torch.Tensor, int]:
        # Deterministic per-(epoch, idx) seed so training is reproducible across runs.
        seed = (self.base_seed * 1_000_003 + self.epoch * 9_999_991 + idx * 31_337) & 0xFFFFFFFFFFFFFFFF
        rng = random.Random(seed)
        hard = rng.random() < self.hard_prob
        tile_u8, label = generate_tile(self.bank, rng, tile_size=self.tile_size, hard_mode=hard)
        # Normalize [0, 255] -> [-1.0, 1.0] in NCHW float32.
        arr = (tile_u8.astype(np.float32) / 127.5) - 1.0
        tensor = torch.from_numpy(arr.transpose(2, 0, 1).copy())
        return tensor, label


def build_fixed_validation_tensors(
    bank: AssetBank,
    num_samples: int,
    seed: int,
    tile_size: int = 48,
    hard_mode: bool = False,
) -> tuple[torch.Tensor, torch.Tensor]:
    rng = random.Random(seed)
    xs = np.empty((num_samples, 3, tile_size, tile_size), dtype=np.float32)
    ys = np.empty(num_samples, dtype=np.int64)
    for i in range(num_samples):
        cls = i % 13
        tile_u8, y = generate_tile(bank, rng, class_idx=cls, tile_size=tile_size, hard_mode=hard_mode)
        xs[i] = ((tile_u8.astype(np.float32) / 127.5) - 1.0).transpose(2, 0, 1)
        ys[i] = y
    return torch.from_numpy(xs), torch.from_numpy(ys)


@torch.no_grad()
def update_ema(ema_model: nn.Module, model: nn.Module, decay: float) -> None:
    """Update EMA parameters and buffers from `model` in place."""
    for ema_p, p in zip(ema_model.parameters(), model.parameters()):
        ema_p.mul_(decay).add_(p.detach(), alpha=1.0 - decay)
    for ema_b, b in zip(ema_model.buffers(), model.buffers()):
        ema_b.copy_(b)


@torch.no_grad()
def refresh_bn_stats(
    model: nn.Module,
    loader: DataLoader[tuple[torch.Tensor, int]],
    device: torch.device,
    max_batches: int = 64,
) -> None:
    """Recalibrate BatchNorm running mean/var for the final EMA weights before BN folding."""
    for m in model.modules():
        if isinstance(m, nn.BatchNorm2d):
            m.reset_running_stats()
            m.momentum = None  # Exact cumulative moving average across calibration batches.
    model.train()
    for step, (xb, _) in enumerate(loader):
        if step >= max_batches:
            break
        xb = xb.to(device, non_blocking=True)
        _ = model(xb)
    model.eval()


@torch.no_grad()
def eval_tensor_accuracy(
    model: nn.Module,
    xs: torch.Tensor,
    ys: torch.Tensor,
    device: torch.device,
    batch_size: int = 256,
) -> tuple[float, float]:
    model.eval()
    criterion = nn.CrossEntropyLoss()
    total_loss = 0.0
    total_correct = 0
    n = xs.shape[0]
    for start in range(0, n, batch_size):
        xb = xs[start : start + batch_size].to(device, non_blocking=True)
        yb = ys[start : start + batch_size].to(device, non_blocking=True)
        logits = model(xb)
        loss = criterion(logits, yb)
        total_loss += float(loss.item()) * xb.shape[0]
        total_correct += int((logits.argmax(dim=1) == yb).sum().item())
    return total_correct / n, total_loss / n


@torch.no_grad()
def verify_lvis_parity(model: LuftPieceCnn, lvis_path: Path) -> float:
    """Verify exported `.lvis` pure-NumPy inference matches PyTorch CPU float32 eval() logits."""
    lvis = read_lvis(lvis_path)
    rng = np.random.default_rng(42)
    sample_u8 = rng.integers(0, 256, size=(16, lvis.tile_size, lvis.tile_size, 3), dtype=np.uint8)
    np_logits = run_lvis_numpy(lvis, sample_u8)

    pt_in = torch.from_numpy(((sample_u8.astype(np.float32) / 127.5) - 1.0).transpose(0, 3, 1, 2))
    model_cpu = model.to("cpu").eval()
    pt_logits = model_cpu(pt_in).numpy()

    max_diff = float(np.max(np.abs(np_logits - pt_logits)))
    if max_diff > 1e-4:
        raise RuntimeError(f"LVIS export parity mismatch! max_abs_diff={max_diff:.6f}")
    return max_diff


def main() -> None:
    parser = argparse.ArgumentParser(description="Train Luft's 48x48 chess piece CNN and export .lvis weights.")
    parser.add_argument("--epochs", type=int, default=48)
    parser.add_argument("--steps-per-epoch", type=int, default=750)
    parser.add_argument("--batch-size", type=int, default=192)
    parser.add_argument("--workers", type=int, default=12)
    parser.add_argument("--lr", type=float, default=2.8e-3)
    parser.add_argument("--weight-decay", type=float, default=2.0e-4)
    parser.add_argument("--label-smoothing", type=float, default=0.03)
    parser.add_argument("--ema-decay", type=float, default=0.999)
    parser.add_argument("--seed", type=int, default=20261220)
    parser.add_argument("--out", type=Path, default=DEFAULT_OUTPUT_MODEL)
    parser.add_argument("--exclude-sets", type=str, default="", help="Comma-separated piece sets to exclude (for leave-set-out ablation).")
    args = parser.parse_args()

    random.seed(args.seed)
    np.random.seed(args.seed)
    torch.manual_seed(args.seed)
    if torch.cuda.is_available():
        torch.cuda.manual_seed_all(args.seed)
        torch.backends.cudnn.benchmark = True

    device = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    print(f"Training on device: {device} ({torch.cuda.get_device_name(0) if device.type == 'cuda' else 'CPU'})")

    exclude = {s.strip() for s in args.exclude_sets.split(",") if s.strip()}
    t0 = time.time()
    bank = AssetBank(exclude_sets=exclude if exclude else None)
    print(
        f"Loaded {len(bank.set_names)} piece sprite sets (incl. style variants), "
        f"{len(bank.flat_palettes)} flat palettes, {len(bank.textured_boards)} textured boards "
        f"in {time.time() - t0:.2f}s"
    )

    # Fixed validation sets for deterministic model selection across epochs.
    print("Building fixed validation sets (in-distribution + unseen flat/Neo style)...")
    val_x, val_y = build_fixed_validation_tensors(bank, num_samples=2600, seed=args.seed + 101, hard_mode=False)
    val_hard_x, val_hard_y = build_fixed_validation_tensors(bank, num_samples=1300, seed=args.seed + 202, hard_mode=True)
    ood_bank = build_unseen_style_bank()
    ood_x, ood_y = build_fixed_validation_tensors(ood_bank, num_samples=1300, seed=args.seed + 303, hard_mode=False)

    samples_per_epoch = args.steps_per_epoch * args.batch_size
    train_ds = OnTheFlyTileDataset(bank, length=samples_per_epoch, base_seed=args.seed)
    train_loader = DataLoader(
        train_ds,
        batch_size=args.batch_size,
        shuffle=False,  # Each index already samples an independent seeded random tile.
        num_workers=args.workers,
        pin_memory=(device.type == "cuda"),
        persistent_workers=False,  # Ensures `train_ds.set_epoch(epoch)` propagates to workers.
        prefetch_factor=4 if args.workers > 0 else None,
    )

    model = LuftPieceCnn(dropout=0.20).to(device)
    ema_model = copy.deepcopy(model).to(device)
    for p in ema_model.parameters():
        p.requires_grad_(False)
    total_params = sum(p.numel() for p in model.parameters())
    print(f"Model LuftPieceCnn: {total_params:,} raw params (~{total_params*4/1024:.0f} KiB f32 before BN fold)")

    optimizer = torch.optim.AdamW(model.parameters(), lr=args.lr, weight_decay=args.weight_decay)
    criterion = nn.CrossEntropyLoss(label_smoothing=args.label_smoothing)
    use_bf16 = device.type == "cuda" and torch.cuda.is_bf16_supported()
    use_fp16_scaler = device.type == "cuda" and not use_bf16
    amp_dtype = torch.bfloat16 if use_bf16 else torch.float16
    scaler = torch.amp.GradScaler("cuda", enabled=use_fp16_scaler)

    total_steps = args.epochs * args.steps_per_epoch
    warmup_steps = max(100, args.steps_per_epoch)

    def lr_lambda(step: int) -> float:
        if step < warmup_steps:
            return float(step + 1) / float(warmup_steps)
        progress = float(step - warmup_steps) / float(max(1, total_steps - warmup_steps))
        return 0.01 + 0.99 * 0.5 * (1.0 + math.cos(math.pi * progress))

    scheduler = torch.optim.lr_scheduler.LambdaLR(optimizer, lr_lambda=lr_lambda)

    best_score = -1.0
    best_state: dict[str, torch.Tensor] | None = None
    best_metrics: dict[str, float] = {}
    global_step = 0
    train_start = time.time()

    for epoch in range(1, args.epochs + 1):
        ep_t0 = time.time()
        train_ds.set_epoch(epoch)
        model.train()
        running_loss = 0.0
        running_correct = 0
        seen = 0

        for xb, yb in train_loader:
            xb = xb.to(device, non_blocking=True)
            yb = yb.to(device, non_blocking=True)
            optimizer.zero_grad(set_to_none=True)
            with torch.amp.autocast("cuda", dtype=amp_dtype, enabled=(device.type == "cuda")):
                logits = model(xb)
                loss = criterion(logits, yb)
            if use_fp16_scaler:
                scaler.scale(loss).backward()
                scaler.step(optimizer)
                scaler.update()
            else:
                loss.backward()
                torch.nn.utils.clip_grad_norm_(model.parameters(), max_norm=2.0)
                optimizer.step()
            scheduler.step()
            global_step += 1

            ema_decay_now = min(args.ema_decay, (1.0 + global_step) / (10.0 + global_step))
            update_ema(ema_model, model, ema_decay_now)

            bsz = xb.shape[0]
            running_loss += float(loss.item()) * bsz
            running_correct += int((logits.argmax(dim=1) == yb).sum().item())
            seen += bsz

        val_acc, val_loss = eval_tensor_accuracy(model, val_x, val_y, device)
        hard_acc, _ = eval_tensor_accuracy(model, val_hard_x, val_hard_y, device)
        ood_acc, _ = eval_tensor_accuracy(model, ood_x, ood_y, device)
        composite = 0.45 * val_acc + 0.30 * hard_acc + 0.25 * ood_acc

        ema_val_acc, _ = eval_tensor_accuracy(ema_model, val_x, val_y, device)
        ema_hard_acc, _ = eval_tensor_accuracy(ema_model, val_hard_x, val_hard_y, device)
        ema_ood_acc, _ = eval_tensor_accuracy(ema_model, ood_x, ood_y, device)
        ema_composite = 0.45 * ema_val_acc + 0.30 * ema_hard_acc + 0.25 * ema_ood_acc

        lr_now = scheduler.get_last_lr()[0]
        dt_ep = time.time() - ep_t0

        cand_model, cand_tag, cand_val, cand_hard, cand_ood, cand_comp = (
            (ema_model, "ema", ema_val_acc, ema_hard_acc, ema_ood_acc, ema_composite)
            if ema_composite >= composite
            else (model, "raw", val_acc, hard_acc, ood_acc, composite)
        )

        marker = ""
        if cand_comp > best_score:
            best_score = cand_comp
            best_state = {k: v.detach().cpu().clone() for k, v in cand_model.state_dict().items()}
            best_metrics = {
                "epoch": epoch,
                "source": cand_tag,
                "val_acc": round(cand_val, 5),
                "hard_acc": round(cand_hard, 5),
                "ood_acc": round(cand_ood, 5),
                "composite": round(cand_comp, 5),
            }
            marker = f" *({cand_tag})"

        print(
            f"Epoch {epoch:02d}/{args.epochs} ({dt_ep:4.1f}s) | lr={lr_now:.5f} | "
            f"train={running_correct/seen*100:5.2f}% (loss={running_loss/seen:.4f}) | "
            f"val={val_acc*100:5.2f}%/{ema_val_acc*100:5.2f}% "
            f"hard={hard_acc*100:5.2f}%/{ema_hard_acc*100:5.2f}% "
            f"ood={ood_acc*100:5.2f}%/{ema_ood_acc*100:5.2f}%{marker}",
            flush=True,
        )

    assert best_state is not None
    model.load_state_dict(best_state)
    model.to(device)
    if best_metrics.get("source") == "ema":
        print("Recalibrating BatchNorm statistics for final EMA weights...")
        train_ds.set_epoch(args.epochs + 1)
        refresh_bn_stats(model, train_loader, device, max_batches=64)
        ref_val, _ = eval_tensor_accuracy(model, val_x, val_y, device)
        ref_hard, _ = eval_tensor_accuracy(model, val_hard_x, val_hard_y, device)
        ref_ood, _ = eval_tensor_accuracy(model, ood_x, ood_y, device)
        print(
            f"Post-BN-refresh EMA: val={ref_val*100:5.2f}% hard={ref_hard*100:5.2f}% ood={ref_ood*100:5.2f}%"
        )
        if 0.45 * ref_val + 0.30 * ref_hard + 0.25 * ref_ood >= best_score - 0.002:
            best_metrics["val_acc"] = round(ref_val, 5)
            best_metrics["hard_acc"] = round(ref_hard, 5)
            best_metrics["ood_acc"] = round(ref_ood, 5)
        else:
            model.load_state_dict(best_state)
    model.eval()

    # Export to LVIS v1 binary format (preliminary write to evaluate fixtures & parity).
    metadata = {
        "trained_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "seed": args.seed,
        "epochs": args.epochs,
        "samples_per_epoch": samples_per_epoch,
        "best_epoch": best_metrics["epoch"],
        "val_accuracy": best_metrics["val_acc"],
        "hard_val_accuracy": best_metrics["hard_acc"],
        "unseen_style_accuracy": best_metrics["ood_acc"],
    }
    lvis_data = model.export_lvis(extra_metadata=metadata)
    nbytes = write_lvis(args.out, lvis_data)
    max_diff = verify_lvis_parity(model, args.out)
    print(f"\nExported {args.out} ({nbytes:,} bytes = {nbytes/1024:.1f} KiB), PyTorch<->LVIS max_abs_diff={max_diff:.2e}")

    # Run full fixture benchmark & embed fixture accuracy in final metadata.
    lvis_loaded = read_lvis(args.out)
    fx_res = evaluate_fixtures(lvis_loaded)
    metadata["fixture_accuracy"] = fx_res["accuracy"]
    metadata["fixture_correct"] = f"{fx_res['total_correct']}/{fx_res['total_squares']}"
    lvis_data = model.export_lvis(extra_metadata=metadata)
    nbytes = write_lvis(args.out, lvis_data)
    verify_lvis_parity(model, args.out)

    print(
        f"Fixtures: {fx_res['total_correct']}/{fx_res['total_squares']} ({fx_res['accuracy']*100:.2f}%) | "
        f"Total training time: {(time.time() - train_start)/60:.1f} min"
    )
    for b in fx_res["boards"]:
        print(
            f"  {b['fixture']:34s}: {b['correct']:2d}/64 ({b['accuracy']*100:6.2f}%) "
            f"min_p={b['min_correct_prob']:.3f} errors={b['errors']}"
        )


if __name__ == "__main__":
    main()
