"""Benchmark an exported `.lvis` board-vision model on fixtures and synthetic suites.

Evaluates:
  1. All 5 positive localization fixtures in `tests/fixtures/vision/` (320 squares)
     using exact board-crop tile extraction matching `crates/vision/src/tiles.rs`.
  2. In-distribution heavily augmented validation tiles (including arrows, highlights,
     coordinates, blur, JPEG, tiny & HiDPI boards, and monochrome book diagrams).
  3. Out-of-distribution unseen piece-style stress test using a brand-new procedural
     flat geometric Staunton vector set NEVER seen during training (testing transfer
     to unseen platforms such as Chess.com Neo/Classic or novel diagram fonts).
  4. Optional user-supplied real screenshots folder (`--real-manifest path.json`).
"""

from __future__ import annotations

import argparse
import io
import json
import random
from dataclasses import dataclass
from pathlib import Path

import numpy as np
import resvg_py
from PIL import Image

from format_lvis import (
    CHAR_TO_CLASS,
    CLASS_CHARS,
    CLASS_NAMES,
    LvisModelData,
    read_lvis,
    run_lvis_numpy,
    softmax_np,
)
from synth import REPO_ROOT, AssetBank, generate_tile

FIXTURES_DIR = REPO_ROOT / "tests" / "fixtures" / "vision"


@dataclass(frozen=True)
class BoardFixture:
    filename: str
    rect: tuple[int, int, int, int]  # (x, y, width, height)
    fen_board: str


VISION_FIXTURES: list[BoardFixture] = [
    BoardFixture(
        filename="cropped_brown_startpos.png",
        rect=(0, 0, 384, 384),
        fen_board="rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR",
    ),
    BoardFixture(
        filename="cluttered_fullscreen_green.png",
        rect=(148, 112, 320, 320),
        fen_board="r1bqk2r/pppp1ppp/2n2n2/2b1p3/2B1P3/5N2/PPPP1PPP/RNBQ1RK1",
    ),
    BoardFixture(
        filename="textured_wood_embedded.jpg",
        rect=(220, 96, 400, 400),
        fen_board="2r2rk1/pp2qppp/2n1pn2/3p4/3P4/2NBPN2/PP3PPP/R2Q1RK1",
    ),
    BoardFixture(
        filename="book_diagram_hatched.png",
        rect=(108, 168, 304, 304),
        fen_board="8/5pk1/6p1/3P3p/2Q4P/6P1/5PK1/4q3",
    ),
    BoardFixture(
        filename="small_board_corner.png",
        rect=(680, 340, 224, 224),
        fen_board="r2q1rk1/ppp2ppp/2np1n2/2b1p3/2B1P1b1/2NP1N2/PPP2PPP/R1BQ1RK1",
    ),
]


def parse_fen_board_64(fen_board: str) -> list[int]:
    """Expand a FEN piece-placement string into 64 row-major class indices (a8..h1)."""
    ranks = fen_board.strip().split()[0].split("/")
    if len(ranks) != 8:
        raise ValueError(f"Expected 8 ranks in FEN, got {len(ranks)}: {fen_board!r}")
    out: list[int] = []
    for rank in ranks:
        for ch in rank:
            if ch.isdigit():
                out.extend([0] * int(ch))
            elif ch in CHAR_TO_CLASS:
                out.append(CHAR_TO_CLASS[ch])
            else:
                raise ValueError(f"Unexpected FEN char {ch!r} in {fen_board!r}")
    if len(out) != 64:
        raise ValueError(f"Expected 64 squares from FEN, got {len(out)}: {fen_board!r}")
    return out


def extract_64_tiles_pil(
    img: Image.Image,
    rect: tuple[int, int, int, int],
    tile_size: int = 48,
) -> np.ndarray:
    """Slice 64 row-major RGB tiles matching `crates/vision/src/tiles.rs`."""
    x, y, w, h = rect
    rgb = img.convert("RGB")
    sq_w = w / 8.0
    sq_h = h / 8.0
    resample = (
        Image.Resampling.BOX
        if (sq_w > tile_size or sq_h > tile_size)
        else Image.Resampling.BILINEAR
    )
    tiles = np.empty((64, tile_size, tile_size, 3), dtype=np.uint8)
    idx = 0
    for row in range(8):
        sy0 = y + row * sq_h
        sy1 = y + (row + 1) * sq_h
        for col in range(8):
            sx0 = x + col * sq_w
            sx1 = x + (col + 1) * sq_w
            crop = rgb.crop((sx0, sy0, sx1, sy1)).resize((tile_size, tile_size), resample=resample)
            tiles[idx] = np.array(crop, dtype=np.uint8)
            idx += 1
    return tiles


def _unseen_flat_svg(piece: str, fill: str, stroke: str, detail: str) -> str:
    """Original minimalist flat geometric chess silhouettes NEVER used in training."""
    shapes = {
        "P": (
            f'<circle cx="50" cy="31" r="11" fill="{fill}" stroke="{stroke}" stroke-width="2.5"/>'
            f'<path d="M38 44 C38 38 62 38 62 44 L58 64 L68 78 L72 84 L28 84 L32 78 L42 64 Z"'
            f' fill="{fill}" stroke="{stroke}" stroke-width="2.5" stroke-linejoin="round"/>'
        ),
        "R": (
            f'<path d="M27 22 L37 22 L37 30 L45 30 L45 22 L55 22 L55 30 L63 30 L63 22 L73 22'
            f' L73 39 L65 45 L65 69 L73 77 L73 84 L27 84 L27 77 L35 69 L35 45 L27 39 Z"'
            f' fill="{fill}" stroke="{stroke}" stroke-width="2.5" stroke-linejoin="round"/>'
            f'<line x1="35" y1="45" x2="65" y2="45" stroke="{detail}" stroke-width="2.2"/>'
            f'<line x1="35" y1="69" x2="65" y2="69" stroke="{detail}" stroke-width="2.2"/>'
        ),
        "N": (
            f'<path d="M30 84 L30 76 L39 67 L40 53 L28 56 L24 47 L35 30 L42 19 L50 24'
            f' C64 25 74 37 74 56 L72 76 L76 84 Z"'
            f' fill="{fill}" stroke="{stroke}" stroke-width="2.5" stroke-linejoin="round"/>'
            f'<circle cx="43" cy="35" r="2.6" fill="{detail}"/>'
            f'<path d="M52 33 C60 39 63 50 61 66" fill="none" stroke="{detail}" stroke-width="2.2"/>'
        ),
        "B": (
            f'<circle cx="50" cy="18" r="5" fill="{fill}" stroke="{stroke}" stroke-width="2.2"/>'
            f'<path d="M50 23 C65 33 67 52 59 64 L66 75 L73 84 L27 84 L34 75 L41 64'
            f' C33 52 35 33 50 23 Z" fill="{fill}" stroke="{stroke}" stroke-width="2.5"/>'
            f'<line x1="44" y1="44" x2="56" y2="44" stroke="{detail}" stroke-width="2.5"/>'
            f'<line x1="50" y1="38" x2="50" y2="50" stroke="{detail}" stroke-width="2.5"/>'
        ),
        "Q": (
            f'<circle cx="20" cy="32" r="4.5" fill="{fill}" stroke="{stroke}" stroke-width="2"/>'
            f'<circle cx="35" cy="24" r="4.5" fill="{fill}" stroke="{stroke}" stroke-width="2"/>'
            f'<circle cx="50" cy="20" r="4.5" fill="{fill}" stroke="{stroke}" stroke-width="2"/>'
            f'<circle cx="65" cy="24" r="4.5" fill="{fill}" stroke="{stroke}" stroke-width="2"/>'
            f'<circle cx="80" cy="32" r="4.5" fill="{fill}" stroke="{stroke}" stroke-width="2"/>'
            f'<path d="M22 37 L33 65 L28 78 L28 84 L72 84 L72 78 L67 65 L78 37'
            f' L63 52 L64 29 L50 49 L36 29 L37 52 Z"'
            f' fill="{fill}" stroke="{stroke}" stroke-width="2.5" stroke-linejoin="round"/>'
            f'<line x1="33" y1="68" x2="67" y2="68" stroke="{detail}" stroke-width="2.2"/>'
        ),
        "K": (
            f'<path d="M46 12 L54 12 L54 19 L61 19 L61 26 L54 26 L54 34 L46 34'
            f' L46 26 L39 26 L39 19 L46 19 Z" fill="{fill}" stroke="{stroke}" stroke-width="2"/>'
            f'<path d="M50 35 C34 32 23 44 27 59 L33 72 L30 84 L70 84 L67 72 L73 59'
            f' C77 44 66 32 50 35 Z" fill="{fill}" stroke="{stroke}" stroke-width="2.5"/>'
            f'<line x1="50" y1="36" x2="50" y2="66" stroke="{detail}" stroke-width="2.3"/>'
            f'<line x1="34" y1="71" x2="66" y2="71" stroke="{detail}" stroke-width="2.2"/>'
        ),
    }
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">{shapes[piece]}</svg>'


def build_unseen_style_bank() -> AssetBank:
    """Create a synthetic AssetBank whose piece sprites are strictly unseen flat geometric vectors."""
    bank = AssetBank.__new__(AssetBank)
    bank.sprite_size = 96
    bank.sprites = {}
    bank.set_names = []
    bank.weights = []
    bank.flat_palettes = [
        ((238, 238, 210), (118, 150, 86)),  # Chess.com green
        ((222, 227, 230), (140, 162, 173)), # Icy Sea
        ((240, 217, 181), (148, 111, 81)),  # Walnut
        ((236, 236, 236), (174, 174, 174)), # Newspaper
    ]
    bank.textured_boards = []
    bank.font_paths = []
    bank._font_cache = {}

    styles = {
        "unseen_neo_flat": ("#f8f8f5", "#b8b8b2", "#a0a098", "#343432", "#20201e", "#565652"),
        "unseen_outlined": ("#ffffff", "#181818", "#202020", "#1c1c1c", "#000000", "#e6e6e6"),
    }
    for sname, (wf, ws, wd, bf, bs, bd) in styles.items():
        smap: dict[str, Image.Image] = {}
        for p in "PNBRQK":
            w_svg = _unseen_flat_svg(p, wf, ws, wd)
            b_svg = _unseen_flat_svg(p, bf, bs, bd)
            smap[f"w{p}"] = Image.open(
                io.BytesIO(resvg_py.svg_to_bytes(svg_string=w_svg, width=96, height=96, dpi=96.0))
            ).convert("RGBA")
            smap[f"b{p}"] = Image.open(
                io.BytesIO(resvg_py.svg_to_bytes(svg_string=b_svg, width=96, height=96, dpi=96.0))
            ).convert("RGBA")
        bank.sprites[sname] = smap
        bank.set_names.append(sname)
        bank.weights.append(1.0)
    return bank


def _strict_heldout_svg(piece: str, fill: str, stroke: str, detail: str) -> str:
    """Second strictly held-out piece style NEVER used in training OR epoch selection."""
    shapes = {
        "P": (
            f'<circle cx="50" cy="27" r="10.5" fill="{fill}" stroke="{stroke}" stroke-width="2.4"/>'
            f'<ellipse cx="50" cy="40" rx="12" ry="4" fill="{fill}" stroke="{stroke}" stroke-width="2.2"/>'
            f'<path d="M40 43 C40 57 35 67 27 78 L25 85 L75 85 L73 78 C65 67 60 57 60 43 Z"'
            f' fill="{fill}" stroke="{stroke}" stroke-width="2.4"/>'
        ),
        "R": (
            f'<path d="M24 20 L35 20 L35 28 L44 28 L44 20 L56 20 L56 28 L65 28 L65 20 L76 20'
            f' L74 36 L66 43 L68 70 L76 78 L76 85 L24 85 L24 78 L32 70 L34 43 L26 36 Z"'
            f' fill="{fill}" stroke="{stroke}" stroke-width="2.4" stroke-linejoin="round"/>'
            f'<line x1="34" y1="43" x2="66" y2="43" stroke="{detail}" stroke-width="2.0"/>'
        ),
        "N": (
            f'<path d="M27 85 L29 75 C35 64 41 56 44 48 C35 50 26 53 21 48 C18 42 23 34 30 27'
            f' L36 16 L45 21 C58 19 72 28 76 47 C78 60 75 73 75 85 Z"'
            f' fill="{fill}" stroke="{stroke}" stroke-width="2.4" stroke-linejoin="round"/>'
            f'<circle cx="38" cy="31" r="2.5" fill="{detail}"/>'
        ),
        "B": (
            f'<circle cx="50" cy="16" r="4.8" fill="{fill}" stroke="{stroke}" stroke-width="2.2"/>'
            f'<path d="M50 21 C63 29 69 47 62 63 L69 75 L75 85 L25 85 L31 75 L38 63'
            f' C31 47 37 29 50 21 Z" fill="{fill}" stroke="{stroke}" stroke-width="2.4"/>'
            f'<line x1="48" y1="46" x2="61" y2="33" stroke="{detail}" stroke-width="3.0" stroke-linecap="round"/>'
            f'<line x1="38" y1="63" x2="62" y2="63" stroke="{detail}" stroke-width="2.0"/>'
        ),
        "Q": (
            f'<circle cx="19" cy="29" r="4.0" fill="{fill}" stroke="{stroke}" stroke-width="2"/>'
            f'<circle cx="39" cy="20" r="4.2" fill="{fill}" stroke="{stroke}" stroke-width="2"/>'
            f'<circle cx="61" cy="20" r="4.2" fill="{fill}" stroke="{stroke}" stroke-width="2"/>'
            f'<circle cx="81" cy="29" r="4.0" fill="{fill}" stroke="{stroke}" stroke-width="2"/>'
            f'<path d="M21 34 L31 64 L26 78 L26 85 L74 85 L74 78 L69 64 L79 34'
            f' L65 49 L60 25 L50 47 L40 25 L35 49 Z"'
            f' fill="{fill}" stroke="{stroke}" stroke-width="2.4" stroke-linejoin="round"/>'
        ),
        "K": (
            f'<rect x="46.5" y="10" width="7" height="22" rx="1.5" fill="{fill}" stroke="{stroke}" stroke-width="2"/>'
            f'<rect x="38" y="16.5" width="24" height="6.5" rx="1.5" fill="{fill}" stroke="{stroke}" stroke-width="2"/>'
            f'<path d="M50 34 C35 28 21 39 23 55 C24 63 30 69 34 73 L28 85 L72 85 L66 73'
            f' C70 69 76 63 77 55 C79 39 65 28 50 34 Z"'
            f' fill="{fill}" stroke="{stroke}" stroke-width="2.4" stroke-linejoin="round"/>'
            f'<line x1="34" y1="73" x2="66" y2="73" stroke="{detail}" stroke-width="2.1"/>'
        ),
    }
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">{shapes[piece]}</svg>'


def build_strict_heldout_bank() -> AssetBank:
    """Strictly held-out unseen style bank (dark-mode + flat + book) untouched by training."""
    bank = AssetBank.__new__(AssetBank)
    bank.sprite_size = 96
    bank.sprites = {}
    bank.set_names = []
    bank.weights = []
    bank.flat_palettes = [
        ((235, 236, 208), (119, 149, 86)),  # Chess.com green
        ((126, 135, 146), (68, 76, 86)),    # Deep Dark Mode
        ((247, 236, 202), (184, 135, 98)),  # ChessBase tan
        ((245, 240, 225), (198, 184, 156)), # Sepia book
    ]
    bank.textured_boards = []
    bank.font_paths = []
    bank._font_cache = {}

    styles = {
        "strict_dark_modern": ("#edf0f2", "#525860", "#525860", "#1e2228", "#cfd4dc", "#9aa3b0"),
        "strict_wood_classic": ("#f7ebd2", "#3a2718", "#3a2718", "#42291a", "#21120a", "#d9c3a3"),
        "strict_flat_clean": ("#ffffff", "#9c9c96", "#888880", "#2f2f2e", "#1e1e1d", "#2f2f2e"),
    }
    for sname, (wf, ws, wd, bf, bs, bd) in styles.items():
        smap: dict[str, Image.Image] = {}
        for p in "PNBRQK":
            w_svg = _strict_heldout_svg(p, wf, ws, wd)
            b_svg = _strict_heldout_svg(p, bf, bs, bd)
            smap[f"w{p}"] = Image.open(
                io.BytesIO(resvg_py.svg_to_bytes(svg_string=w_svg, width=96, height=96, dpi=96.0))
            ).convert("RGBA")
            smap[f"b{p}"] = Image.open(
                io.BytesIO(resvg_py.svg_to_bytes(svg_string=b_svg, width=96, height=96, dpi=96.0))
            ).convert("RGBA")
        bank.sprites[sname] = smap
        bank.set_names.append(sname)
        bank.weights.append(1.0)
    return bank


def evaluate_fixtures(model: LvisModelData) -> dict[str, object]:
    total_correct = 0
    total_squares = 0
    per_board: list[dict[str, object]] = []

    for fx in VISION_FIXTURES:
        img = Image.open(FIXTURES_DIR / fx.filename)
        tiles = extract_64_tiles_pil(img, fx.rect, tile_size=model.tile_size)
        expected = parse_fen_board_64(fx.fen_board)
        logits = run_lvis_numpy(model, tiles, whole_board=True)
        probs = softmax_np(logits)
        preds = logits.argmax(axis=1).tolist()

        errors = []
        for idx, (pred, exp) in enumerate(zip(preds, expected)):
            if pred != exp:
                rank = 8 - (idx // 8)
                file_ch = "abcdefgh"[idx % 8]
                errors.append(
                    f"{file_ch}{rank}: exp={CLASS_CHARS[exp]} pred={CLASS_CHARS[pred]} (p={probs[idx, pred]:.2f})"
                )

        correct = 64 - len(errors)
        total_correct += correct
        total_squares += 64
        per_board.append(
            {
                "fixture": fx.filename,
                "correct": correct,
                "total": 64,
                "accuracy": round(correct / 64.0, 5),
                "min_correct_prob": round(
                    float(min(probs[i, expected[i]] for i in range(64))), 4
                ),
                "errors": errors,
            }
        )

    return {
        "total_correct": total_correct,
        "total_squares": total_squares,
        "accuracy": round(total_correct / total_squares, 5),
        "boards": per_board,
    }


def evaluate_synthetic_suite(
    model: LvisModelData,
    bank: AssetBank,
    num_samples: int,
    seed: int,
    hard_mode: bool = False,
    flip_tta_threshold: float = 0.0,
) -> dict[str, object]:
    rng = random.Random(seed)
    tiles = np.empty((num_samples, model.tile_size, model.tile_size, 3), dtype=np.uint8)
    labels = np.empty(num_samples, dtype=np.int64)
    for i in range(num_samples):
        cls = i % 13
        tile, y = generate_tile(bank, rng, class_idx=cls, tile_size=model.tile_size, hard_mode=hard_mode)
        tiles[i] = tile
        labels[i] = y

    # Batch inference to keep peak RAM small.
    preds_all = np.empty(num_samples, dtype=np.int64)
    batch_size = 256
    tta_count = 0
    for start in range(0, num_samples, batch_size):
        end = min(num_samples, start + batch_size)
        logits = run_lvis_numpy(model, tiles[start:end])
        if flip_tta_threshold > 0.0:
            probs = softmax_np(logits)
            low_idx = np.where(probs.max(axis=1) < flip_tta_threshold)[0]
            if low_idx.size > 0:
                tta_count += int(low_idx.size)
                flipped = tiles[start:end][low_idx, :, ::-1, :]
                flip_logits = run_lvis_numpy(model, flipped)
                logits[low_idx] = 0.5 * (logits[low_idx] + flip_logits)
        preds_all[start:end] = logits.argmax(axis=1)

    acc = float((preds_all == labels).mean())
    per_class = {}
    for c in range(13):
        mask = labels == c
        per_class[CLASS_NAMES[c]] = round(float((preds_all[mask] == c).mean()), 4)

    return {
        "samples": num_samples,
        "accuracy": round(acc, 5),
        "per_class": per_class,
        "tta_fraction": round(tta_count / max(1, num_samples), 4),
    }


def main() -> None:
    parser = argparse.ArgumentParser(description="Benchmark an exported .lvis vision model.")
    parser.add_argument(
        "--model",
        type=Path,
        default=REPO_ROOT / "assets" / "models" / "chess_piece_cnn_v1.lvis",
        help="Path to the exported .lvis file.",
    )
    parser.add_argument("--val-samples", type=int, default=2080, help="In-distribution validation samples.")
    parser.add_argument("--ood-samples", type=int, default=1040, help="Unseen geometric style samples.")
    parser.add_argument("--only-sets", type=str, default="", help="Optional comma-separated piece sets to evaluate specifically.")
    parser.add_argument("--seed", type=int, default=12026)
    args = parser.parse_args()

    model = read_lvis(args.model)
    size_kb = args.model.stat().st_size / 1024.0
    print(f"Loaded {args.model.name} ({size_kb:.1f} KiB, {len(model.layers)} layers, tile={model.tile_size})")
    print(f"Metadata: {json.dumps(model.metadata, indent=2)}")

    fx_res = evaluate_fixtures(model)
    print(f"\n=== Vision Fixtures ({fx_res['total_correct']}/{fx_res['total_squares']} = {fx_res['accuracy']*100:.2f}%) ===")
    for b in fx_res["boards"]:
        print(
            f"  {b['fixture']:34s}: {b['correct']:2d}/64 ({b['accuracy']*100:6.2f}%) "
            f"min_p={b['min_correct_prob']:.3f} errors={b['errors']}"
        )

    only = {s.strip() for s in args.only_sets.split(",") if s.strip()}
    bank = AssetBank(only_sets=only if only else None)
    id_res = evaluate_synthetic_suite(model, bank, num_samples=args.val_samples, seed=args.seed, hard_mode=False)
    suite_label = f"Selected Sets ({','.join(sorted(only))})" if only else "Synthetic In-Distribution"
    print(f"\n=== {suite_label} ({args.val_samples} tiles): {id_res['accuracy']*100:.2f}% ===")
    print("  per-class:", id_res["per_class"])

    hard_res = evaluate_synthetic_suite(model, bank, num_samples=args.ood_samples, seed=args.seed + 1, hard_mode=True)
    print(f"\n=== Synthetic Hard Clutter/Jitter ({args.ood_samples} tiles): {hard_res['accuracy']*100:.2f}% ===")

    ood_bank = build_unseen_style_bank()
    ood_res = evaluate_synthetic_suite(model, ood_bank, num_samples=args.ood_samples, seed=args.seed + 2, hard_mode=False)
    print(f"\n=== Unseen Procedural Flat/Neo Style ({args.ood_samples} tiles): {ood_res['accuracy']*100:.2f}% ===")
    print("  per-class:", ood_res["per_class"])

    strict_bank = build_strict_heldout_bank()
    strict_res = evaluate_synthetic_suite(model, strict_bank, num_samples=args.ood_samples, seed=args.seed + 3, hard_mode=False)
    strict_tta = evaluate_synthetic_suite(
        model, strict_bank, num_samples=args.ood_samples, seed=args.seed + 3, hard_mode=False, flip_tta_threshold=0.92
    )
    print(
        f"\n=== Strictly Held-Out Unseen Styles ({args.ood_samples} tiles): "
        f"{strict_res['accuracy']*100:.2f}% | flip-TTA(<0.92): {strict_tta['accuracy']*100:.2f}% "
        f"(TTA triggered on {strict_tta['tta_fraction']*100:.1f}% of tiles) ==="
    )
    print("  per-class:", strict_res["per_class"])


if __name__ == "__main__":
    main()
