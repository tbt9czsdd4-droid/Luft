"""Synthetic 2D chess square dataset generator for Luft board vision (M12.2).

Renders realistic 48x48 RGB square tiles on the fly from Luft's bundled
open-licensed SVG piece sets (`assets/pieces/`) and board themes/textures
(`assets/boards/`), augmented with style variations (flat/Neo-like silhouettes,
monochrome book diagrams, colour/outline jitter), realistic neighbor-square
crop jitter, highlights, arrows, circles, legal-move dots, coordinates,
resampling (matching `crates/vision/src/tiles.rs`), blur, and JPEG artifacts.
"""

from __future__ import annotations

import io
import math
import random
import re
import tomllib
from dataclasses import dataclass
from pathlib import Path

import numpy as np
import resvg_py
from PIL import Image, ImageDraw, ImageEnhance, ImageFilter, ImageFont

from format_lvis import CLASS_NAMES
from piece_sources import training_sets
from procedural_pieces import build_procedural_piece_sets

REPO_ROOT = Path(__file__).resolve().parents[2]
ASSETS_PIECES_DIR = REPO_ROOT / "assets" / "pieces"
ASSETS_BOARDS_DIR = REPO_ROOT / "assets" / "boards"

PIECE_CODES = [
    "wP", "wN", "wB", "wR", "wQ", "wK",
    "bP", "bN", "bB", "bR", "bQ", "bK",
]

# Classic Staunton-family sets that also serve as bases for flat/Neo and print-diagram style transforms.
CLASSIC_SETS = {
    "cburnett", "merida", "chessnut", "spatial",
    "mpchess", "firi", "kiwen-suwi", "rhosgfx",
}

# Relative sampling weights so mainstream Staunton/modern sets get maximum accuracy
# while stylized sets (pixel, fantasy, celtic, pirouetti, letter, shapes) remain well-covered.
SET_WEIGHTS: dict[str, float] = {
    "cburnett": 1.8,
    "merida": 1.8,
    "chessnut": 1.4,
    "spatial": 1.3,
    "mpchess": 1.2,
    "firi": 1.1,
    "kiwen-suwi": 0.9,
    "rhosgfx": 0.9,
    "fantasy": 0.75,
    "celtic": 0.75,
    "pirouetti": 0.65,
    "pixel": 0.40,
    "letter": 0.06,
    "shapes": 0.06,
}

# Well-known digital chess board palettes (Lichess, Chess.com, ChessBase, dark mode, print).
BUILTIN_FLAT_PALETTES: list[tuple[tuple[int, int, int], tuple[int, int, int]]] = [
    ((240, 217, 181), (181, 136, 99)),   # Lichess Brown
    ((238, 238, 210), (118, 150, 86)),   # Chess.com Green
    ((222, 227, 230), (140, 162, 173)),  # Lichess Blue / Icy Sea
    ((234, 233, 210), (75, 115, 153)),   # Chess.com Blue / Tournament
    ((255, 255, 221), (134, 166, 102)),  # Lichess Green
    ((240, 241, 240), (132, 118, 186)),  # Purple
    ((236, 236, 236), (193, 193, 142)),  # IC
    ((240, 217, 181), (148, 111, 81)),   # Walnut
    ((235, 236, 208), (119, 149, 86)),   # Chess.com Classic Green
    ((226, 226, 226), (168, 168, 168)),  # Newspaper / Print Grey
    ((255, 255, 255), (212, 212, 212)),  # Light Print Grey
    ((245, 240, 225), (198, 184, 156)),  # Aged Paper / Sepia
    ((180, 188, 196), (92, 104, 118)),   # Dark Mode Slate
    ((126, 135, 146), (68, 76, 86)),     # Deep Dark Mode
    ((96, 104, 114), (52, 58, 66)),      # Midnight Dark Slate
    ((152, 128, 106), (86, 62, 46)),     # Dark Walnut
    ((118, 144, 116), (64, 88, 66)),     # Dark Tournament Green
    ((242, 225, 200), (195, 130, 100)),  # Coral / Warm Wood
    ((232, 235, 239), (125, 135, 150)),  # Steel Blue
    ((247, 236, 202), (184, 135, 98)),   # ChessBase Tan
    ((255, 255, 255), (176, 196, 222)),  # Light Steel
    ((216, 217, 216), (168, 169, 168)),  # Low-contrast Modern Grey
    ((230, 205, 175), (165, 110, 75)),   # Warm Oak
]

# How much each kind of set from `piece_sources.py` counts, compared with the weights above. The sets
# above and their variants add up to about 21, the 30 of `procedural_pieces.py` to 10.
SOURCE_WEIGHTS = {"free": 14.0, "font": 9.0, "shape": 18.0, "family": 20.0, "figure": 6.0}

COORDINATE_GLYPHS = list("abcdefgh12345678")


def _parse_hex_rgb(s: str) -> tuple[int, int, int]:
    m = re.fullmatch(r"#?([0-9a-fA-F]{6})", s.strip())
    if not m:
        raise ValueError(f"Invalid hex colour: {s!r}")
    v = int(m.group(1), 16)
    return ((v >> 16) & 255, (v >> 8) & 255, v & 255)


def _discover_coord_fonts() -> list[str]:
    candidates = [
        "/usr/share/fonts/google-noto-vf/NotoSans[wght].ttf",
        "/usr/share/fonts/google-noto-vf/NotoSerif[wght].ttf",
        "/usr/share/fonts/google-noto-vf/NotoSansMono[wght].ttf",
        "/usr/share/fonts/adwaita-sans-fonts/AdwaitaSans-Regular.ttf",
        "/usr/share/fonts/google-carlito-fonts/Carlito-Bold.ttf",
        "/usr/share/fonts/google-carlito-fonts/Carlito-Regular.ttf",
        "/usr/share/fonts/google-droid-sans-fonts/DroidSans-Bold.ttf",
    ]
    found = [p for p in candidates if Path(p).is_file()]
    return found


def render_svg_rgba(svg_path: Path, size: int = 96) -> Image.Image:
    png_bytes = resvg_py.svg_to_bytes(svg_path=str(svg_path), width=size, height=size, dpi=96.0)
    return Image.open(io.BytesIO(png_bytes)).convert("RGBA")


def _make_neo_flat_variant(img: Image.Image, is_white: bool) -> Image.Image:
    """Transform a classic Staunton SVG sprite into a flat, modern Chess.com-Neo-like sprite."""
    arr = np.array(img, dtype=np.float32)
    alpha = arr[..., 3]
    rgb = arr[..., :3]
    luma = 0.299 * rgb[..., 0] + 0.587 * rgb[..., 1] + 0.114 * rgb[..., 2]
    mask = alpha > 24.0

    out = arr.copy()
    if is_white:
        # Soften dark interior/exterior outlines into warm/cool subtle shading, keep crisp bright body.
        # Slightly erode outermost dark strokes by brightening dark pixels proportionally.
        dark_stroke = mask & (luma < 120.0)
        body = mask & ~dark_stroke
        out[body, 0] = 247.0
        out[body, 1] = 246.0
        out[body, 2] = 242.0
        # Subtle right-side shadow gradient across the piece width.
        h, w = luma.shape
        gx = np.linspace(0.0, 1.0, w, dtype=np.float32).reshape(1, w)
        shade = 1.0 - 0.08 * gx
        for c in range(3):
            out[..., c] = np.where(body, out[..., c] * shade, out[..., c])
        # Turn heavy black outline into soft medium-grey edge (like Neo's subtle contour).
        out[dark_stroke, 0] = 155.0 + 0.45 * luma[dark_stroke]
        out[dark_stroke, 1] = 153.0 + 0.45 * luma[dark_stroke]
        out[dark_stroke, 2] = 149.0 + 0.45 * luma[dark_stroke]
        # Slightly thin outer stroke alpha.
        out[dark_stroke, 3] = np.clip(alpha[dark_stroke] * 0.85, 0.0, 255.0)
    else:
        # Flat dark charcoal silhouette with faint subtle sheen (minimal white inner lines).
        out[mask, 0] = 48.0 + 0.14 * luma[mask]
        out[mask, 1] = 47.0 + 0.14 * luma[mask]
        out[mask, 2] = 46.0 + 0.14 * luma[mask]
        h, w = luma.shape
        gx = np.linspace(0.0, 1.0, w, dtype=np.float32).reshape(1, w)
        shade = 1.08 - 0.16 * gx
        for c in range(3):
            out[..., c] = np.where(mask, np.clip(out[..., c] * shade, 18.0, 110.0), out[..., c])

    return Image.fromarray(np.clip(out, 0, 255).astype(np.uint8), mode="RGBA")


def _make_print_diagram_variant(img: Image.Image, is_white: bool) -> Image.Image:
    """Transform a classic Staunton SVG sprite into a crisp monochrome book-diagram sprite."""
    arr = np.array(img, dtype=np.float32)
    alpha = arr[..., 3]
    luma = 0.299 * arr[..., 0] + 0.587 * arr[..., 1] + 0.114 * arr[..., 2]
    mask = alpha > 30.0
    out = np.zeros_like(arr)
    out[..., 3] = np.where(mask, np.clip(alpha * 1.15, 0.0, 255.0), 0.0)
    if is_white:
        val = np.where(luma > 135.0, 252.0, 18.0)
    else:
        val = np.where(luma > 165.0, 235.0, 14.0)
    for c in range(3):
        out[..., c] = np.where(mask, val, 0.0)
    return Image.fromarray(np.clip(out, 0, 255).astype(np.uint8), mode="RGBA")


@dataclass
class TexturedBoard:
    name: str
    image: Image.Image  # Full 8x8 board RGB image


class AssetBank:
    """In-memory cache of pre-rendered SVG pieces, style variants, board textures, and fonts."""

    def __init__(
        self,
        pieces_dir: Path = ASSETS_PIECES_DIR,
        boards_dir: Path = ASSETS_BOARDS_DIR,
        sprite_size: int = 96,
        exclude_sets: set[str] | None = None,
        only_sets: set[str] | None = None,
        include_procedural: bool = True,
        num_procedural_sets: int = 30,
        varied_sets: dict[str, int] | None = None,
    ) -> None:
        self.sprite_size = sprite_size
        self.sprites: dict[str, dict[str, Image.Image]] = {}
        self.weights: list[float] = []
        self.set_names: list[str] = []

        for set_dir in sorted(pieces_dir.iterdir()):
            if not set_dir.is_dir():
                continue
            name = set_dir.name
            if exclude_sets and name in exclude_sets:
                continue
            if only_sets is not None and name not in only_sets:
                continue
            if not (set_dir / "wK.svg").is_file():
                continue

            base_map: dict[str, Image.Image] = {}
            for code in PIECE_CODES:
                base_map[code] = render_svg_rgba(set_dir / f"{code}.svg", size=sprite_size)

            self.sprites[name] = base_map
            self.set_names.append(name)
            self.weights.append(SET_WEIGHTS.get(name, 0.8))

            # Derive flat/Neo-like and print-diagram variants for classic Staunton sets.
            if name in CLASSIC_SETS:
                neo_name = f"{name}__neo"
                self.sprites[neo_name] = {
                    code: _make_neo_flat_variant(img, code.startswith("w"))
                    for code, img in base_map.items()
                }
                self.set_names.append(neo_name)
                self.weights.append(SET_WEIGHTS.get(name, 0.8) * 0.45)

                print_name = f"{name}__print"
                self.sprites[print_name] = {
                    code: _make_print_diagram_variant(img, code.startswith("w"))
                    for code, img in base_map.items()
                }
                self.set_names.append(print_name)
                self.weights.append(SET_WEIGHTS.get(name, 0.8) * 0.25)

        if include_procedural and only_sets is None:
            for pname, pmap, pweight in build_procedural_piece_sets(
                num_sets=num_procedural_sets,
                sprite_size=sprite_size,
            ):
                self.sprites[pname] = pmap
                self.set_names.append(pname)
                self.weights.append(pweight * 0.45)
            folders = [pieces_dir / name for name in self.sprites if (pieces_dir / name).is_dir()]
            for name, pieces, share in training_sets(folders, sprite_size, **(varied_sets or {})):
                self.sprites[name] = pieces
                self.set_names.append(name)
                self.weights.append(share * SOURCE_WEIGHTS[name.removeprefix("proc_book_").removeprefix("var_").split("_")[0]])

        if not self.set_names:
            raise RuntimeError(f"No piece sets found in {pieces_dir}")

        self.flat_palettes: list[tuple[tuple[int, int, int], tuple[int, int, int]]] = list(
            BUILTIN_FLAT_PALETTES
        )
        self.textured_boards: list[TexturedBoard] = []
        if boards_dir.is_dir():
            for toml_path in sorted(boards_dir.glob("*.toml")):
                data = tomllib.loads(toml_path.read_text(encoding="utf-8"))
                light = _parse_hex_rgb(data["light"])
                dark = _parse_hex_rgb(data["dark"])
                self.flat_palettes.append((light, dark))
                tex_rel = data.get("texture")
                if tex_rel:
                    tex_path = boards_dir / tex_rel
                    if tex_path.is_file():
                        img = Image.open(tex_path).convert("RGB")
                        self.textured_boards.append(TexturedBoard(toml_path.stem, img))

        self.font_paths = _discover_coord_fonts()
        self._font_cache: dict[tuple[str, int], ImageFont.FreeTypeFont | ImageFont.ImageFont] = {}

    def get_font(self, rng: random.Random, px: int) -> ImageFont.FreeTypeFont | ImageFont.ImageFont:
        px = max(8, min(48, px))
        if not self.font_paths:
            return ImageFont.load_default()
        path = rng.choice(self.font_paths)
        key = (path, px)
        if key not in self._font_cache:
            try:
                self._font_cache[key] = ImageFont.truetype(path, px)
            except OSError:
                self._font_cache[key] = ImageFont.load_default()
        return self._font_cache[key]


def _random_board_palette(rng: random.Random) -> tuple[tuple[int, int, int], tuple[int, int, int]]:
    """Generate a random realistic light/dark board colour pair."""
    hue = rng.random()
    sat_l = rng.uniform(0.0, 0.35)
    val_l = rng.uniform(0.68, 0.99)
    sat_d = rng.uniform(0.05, 0.65)
    val_d = max(0.18, val_l - rng.uniform(0.16, 0.52))
    # Slight hue shift between light and dark squares.
    hue_d = (hue + rng.uniform(-0.06, 0.06)) % 1.0

    def hsv_to_rgb(h: float, s: float, v: float) -> tuple[int, int, int]:
        i = int(h * 6.0)
        f = h * 6.0 - i
        p = v * (1.0 - s)
        q = v * (1.0 - f * s)
        t = v * (1.0 - (1.0 - f) * s)
        r, g, b = [
            (v, t, p), (q, v, p), (p, v, t),
            (p, q, v), (t, p, v), (v, p, q),
        ][i % 6]
        return (int(r * 255), int(g * 255), int(b * 255))

    return hsv_to_rgb(hue, sat_l, val_l), hsv_to_rgb(hue_d, sat_d, val_d)


def _draw_hatched_square(
    arr: np.ndarray,
    x0: int,
    y0: int,
    x1: int,
    y1: int,
    bg_rgb: tuple[int, int, int],
    line_rgb: tuple[int, int, int],
    pattern: str,
    spacing: int,
    thickness: int,
) -> None:
    arr[y0:y1, x0:x1] = bg_rgb
    yy, xx = np.mgrid[y0:y1, x0:x1]
    if pattern == "diag_pos":
        mask = ((xx + yy) % spacing) < thickness
    elif pattern == "diag_neg":
        mask = ((xx - yy) % spacing) < thickness
    elif pattern == "cross":
        mask = (((xx + yy) % spacing) < thickness) | (((xx - yy) % spacing) < thickness)
    elif pattern == "stipple":
        mask = ((xx % spacing) < thickness) & ((yy % spacing) < thickness)
    else:
        mask = ((xx + yy) % spacing) < thickness
    arr[y0:y1, x0:x1][mask] = line_rgb


def _render_3x3_background(
    bank: AssetBank,
    rng: random.Random,
    sq_px: int,
    is_light_center: bool,
    force_book_diagram: bool = False,
) -> tuple[Image.Image, tuple[int, int, int], tuple[int, int, int]]:
    """Render a 3x3 square patch (`3*sq_px` x `3*sq_px`) with realistic neighbor bleed.

    Returns `(patch_rgb_image, center_bg_rgb, opposite_bg_rgb)`.
    """
    patch_px = 3 * sq_px
    r_mode = rng.random()

    if force_book_diagram or r_mode < 0.14:
        # Monochrome / sepia book-diagram square with hatched, cross-hatched, or stippled dark squares.
        paper_base = rng.randint(232, 255)
        warm = rng.randint(0, 14)
        light_rgb = (paper_base, max(0, paper_base - warm // 2), max(0, paper_base - warm))
        ink = rng.randint(60, 185)
        line_rgb = (ink, max(0, ink - warm // 3), max(0, ink - warm // 2))
        pattern = rng.choice(["diag_pos", "diag_neg", "cross", "stipple"])
        spacing = rng.randint(max(3, sq_px // 14), max(5, sq_px // 6))
        thickness = 1 if spacing <= 5 else rng.choice([1, 2])
        arr = np.empty((patch_px, patch_px, 3), dtype=np.uint8)
        for ry in range(3):
            for rx in range(3):
                cell_light = ((rx + ry) % 2 == 0) == is_light_center
                y0, y1 = ry * sq_px, (ry + 1) * sq_px
                x0, x1 = rx * sq_px, (rx + 1) * sq_px
                if cell_light:
                    arr[y0:y1, x0:x1] = light_rgb
                else:
                    _draw_hatched_square(
                        arr, x0, y0, x1, y1, light_rgb, line_rgb, pattern, spacing, thickness
                    )
        # Optional thin gridline between squares (common in printed diagrams).
        if rng.random() < 0.65:
            grid_c = rng.randint(40, 150)
            arr[sq_px, :, :] = grid_c
            arr[2 * sq_px - 1, :, :] = grid_c
            arr[:, sq_px, :] = grid_c
            arr[:, 2 * sq_px - 1, :] = grid_c
        # Occasional thick black outer board border on one edge.
        if rng.random() < 0.25:
            bw = max(2, sq_px // 14)
            edge = rng.choice(["top", "bottom", "left", "right"])
            if edge == "top":
                arr[: sq_px - bw, :, :] = light_rgb
                arr[sq_px - bw : sq_px, :, :] = 20
            elif edge == "bottom":
                arr[2 * sq_px + bw :, :, :] = light_rgb
                arr[2 * sq_px : 2 * sq_px + bw, :, :] = 20
            elif edge == "left":
                arr[:, : sq_px - bw, :] = light_rgb
                arr[:, sq_px - bw : sq_px, :] = 20
            else:
                arr[:, 2 * sq_px + bw :, :] = light_rgb
                arr[:, 2 * sq_px : 2 * sq_px + bw, :] = 20
        center_rgb = light_rgb if is_light_center else line_rgb
        opp_rgb = line_rgb if is_light_center else light_rgb
        return Image.fromarray(arr, mode="RGB"), center_rgb, opp_rgb

    if bank.textured_boards and r_mode < 0.44:
        tb = rng.choice(bank.textured_boards)
        tw, th = tb.image.size
        # Pick an interior square `(row, col)` in `1..6` matching requested polarity.
        candidates = [
            (r, c)
            for r in range(1, 7)
            for c in range(1, 7)
            if ((r + c) % 2 == 0) == is_light_center
        ]
        r, c = rng.choice(candidates)
        x0 = (c - 1) * tw / 8.0
        y0 = (r - 1) * th / 8.0
        x1 = (c + 2) * tw / 8.0
        y1 = (r + 2) * th / 8.0
        patch = tb.image.crop((x0, y0, x1, y1)).resize(
            (patch_px, patch_px), Image.Resampling.BILINEAR
        )
        # Estimate center and neighbor colors for coordinate contrast.
        p_arr = np.array(patch, dtype=np.float32)
        c_mean = tuple(int(v) for v in p_arr[sq_px : 2 * sq_px, sq_px : 2 * sq_px].mean(axis=(0, 1)))
        n_mean = tuple(int(v) for v in p_arr[0:sq_px, sq_px : 2 * sq_px].mean(axis=(0, 1)))
        return patch, c_mean, n_mean

    # Flat or subtly textured synthetic colour theme.
    if r_mode < 0.78:
        light_rgb, dark_rgb = rng.choice(bank.flat_palettes)
        # Mild random tint perturbation around known palettes.
        jitter = rng.randint(-12, 12)
        light_rgb = tuple(max(0, min(255, c + jitter)) for c in light_rgb)
        dark_rgb = tuple(max(0, min(255, c + jitter)) for c in dark_rgb)
    else:
        light_rgb, dark_rgb = _random_board_palette(rng)

    arr = np.empty((patch_px, patch_px, 3), dtype=np.uint8)
    for ry in range(3):
        for rx in range(3):
            cell_light = ((rx + ry) % 2 == 0) == is_light_center
            arr[ry * sq_px : (ry + 1) * sq_px, rx * sq_px : (rx + 1) * sq_px] = (
                light_rgb if cell_light else dark_rgb
            )

    # Occasional subtle outer-board frame on one side (simulates edge squares).
    if rng.random() < 0.16:
        frame_rgb = (rng.randint(15, 90), rng.randint(15, 85), rng.randint(15, 85))
        edge = rng.choice(["top", "bottom", "left", "right"])
        if edge == "top":
            arr[:sq_px, :, :] = frame_rgb
        elif edge == "bottom":
            arr[2 * sq_px :, :, :] = frame_rgb
        elif edge == "left":
            arr[:, :sq_px, :] = frame_rgb
        else:
            arr[:, 2 * sq_px :, :] = frame_rgb

    center_rgb = light_rgb if is_light_center else dark_rgb
    opp_rgb = dark_rgb if is_light_center else light_rgb
    return Image.fromarray(arr, mode="RGB"), center_rgb, opp_rgb


def _tint_piece_rgba(sprite: Image.Image, is_white: bool, rng: random.Random) -> Image.Image:
    """Apply subtle realistic colour/tone/alpha/stroke variations to a piece sprite."""
    arr = np.array(sprite, dtype=np.float32)
    alpha = arr[..., 3]
    mask = alpha > 16.0
    if not np.any(mask):
        return sprite

    # Slight warm/cool colour tint on pieces (wood, ivory, cream, slate, navy, dark brown).
    if is_white:
        r_mul = rng.uniform(0.88, 1.04)
        g_mul = rng.uniform(0.86, 1.03)
        b_mul = rng.uniform(0.76, 1.03)
        # Occasionally soften dark interior/exterior strokes (modern flat/Neo-like look).
        if rng.random() < 0.28:
            luma = 0.299 * arr[..., 0] + 0.587 * arr[..., 1] + 0.114 * arr[..., 2]
            dark_stroke = mask & (luma < 115.0)
            lift = rng.uniform(45.0, 145.0)
            for c in range(3):
                arr[..., c] = np.where(dark_stroke, np.clip(arr[..., c] + lift, 0.0, 235.0), arr[..., c])
    else:
        # Occasionally suppress white interior detail lines so classic sets resemble solid Neo/Alpha silhouettes.
        if rng.random() < 0.30:
            luma = 0.299 * arr[..., 0] + 0.587 * arr[..., 1] + 0.114 * arr[..., 2]
            bright_det = mask & (luma > 125.0)
            damp = rng.uniform(0.18, 0.55)
            for c in range(3):
                arr[..., c] = np.where(bright_det, arr[..., c] * damp, arr[..., c])
        # Occasionally lift black pieces toward charcoal/brown/blue-grey/burgundy.
        lift_r = rng.uniform(0.0, 42.0) if rng.random() < 0.50 else 0.0
        lift_g = rng.uniform(0.0, 32.0) if lift_r > 0 else 0.0
        lift_b = rng.uniform(0.0, 32.0) if lift_r > 0 else 0.0
        r_mul, g_mul, b_mul = rng.uniform(0.86, 1.14), rng.uniform(0.86, 1.14), rng.uniform(0.86, 1.14)
        arr[mask, 0] = np.clip(arr[mask, 0] * r_mul + lift_r, 0.0, 255.0)
        arr[mask, 1] = np.clip(arr[mask, 1] * g_mul + lift_g, 0.0, 255.0)
        arr[mask, 2] = np.clip(arr[mask, 2] * b_mul + lift_b, 0.0, 255.0)
        r_mul = g_mul = b_mul = 1.0

    if is_white:
        arr[mask, 0] = np.clip(arr[mask, 0] * r_mul, 0.0, 255.0)
        arr[mask, 1] = np.clip(arr[mask, 1] * g_mul, 0.0, 255.0)
        arr[mask, 2] = np.clip(arr[mask, 2] * b_mul, 0.0, 255.0)

    # Occasional slightly translucent "glass" style pieces.
    if rng.random() < 0.08:
        arr[..., 3] = alpha * rng.uniform(0.72, 0.92)

    return Image.fromarray(arr.astype(np.uint8), mode="RGBA")


def _apply_square_highlights(
    patch: Image.Image,
    sq_px: int,
    rng: random.Random,
    has_piece: bool,
) -> Image.Image:
    r = rng.random()
    if r > 0.24:
        return patch

    overlay = Image.new("RGBA", patch.size, (0, 0, 0, 0))
    draw = ImageDraw.Draw(overlay)
    x0, y0 = sq_px, sq_px
    x1, y1 = 2 * sq_px, 2 * sq_px

    if r < 0.16:
        # Last-move / selection highlight (yellow, olive, green, cyan, blue, orange).
        colour = rng.choice([
            (205, 210, 106),  # Lichess yellow-green
            (246, 246, 105),  # Chess.com yellow
            (186, 202, 43),   # Warm olive
            (100, 175, 235),  # Blue highlight
            (245, 165, 66),   # Orange highlight
            (130, 195, 110),  # Green selection
        ])
        alpha = rng.randint(75, 165)
        draw.rectangle([x0, y0, x1 - 1, y1 - 1], fill=(*colour, alpha))
    elif r < 0.21 and has_piece:
        # Red check highlight (radial glow or solid red tint).
        if rng.random() < 0.65:
            yy, xx = np.mgrid[0:sq_px, 0:sq_px]
            cx, cy = (sq_px - 1) * 0.5, (sq_px - 1) * 0.5
            dist = np.sqrt(((xx - cx) / (sq_px * 0.52)) ** 2 + ((yy - cy) / (sq_px * 0.52)) ** 2)
            a = np.clip((1.0 - dist) * rng.uniform(180.0, 245.0), 0.0, 245.0).astype(np.uint8)
            glow = np.zeros((sq_px, sq_px, 4), dtype=np.uint8)
            glow[..., 0] = rng.randint(215, 255)
            glow[..., 1] = rng.randint(20, 65)
            glow[..., 2] = rng.randint(15, 55)
            glow[..., 3] = a
            overlay.paste(Image.fromarray(glow, mode="RGBA"), (x0, y0))
        else:
            draw.rectangle([x0, y0, x1 - 1, y1 - 1], fill=(228, 86, 70, rng.randint(115, 185)))
    else:
        # Subtle hover / premove tint.
        colour = rng.choice([(145, 95, 205), (215, 90, 90), (85, 155, 220)])
        draw.rectangle([x0, y0, x1 - 1, y1 - 1], fill=(*colour, rng.randint(60, 125)))

    return Image.alpha_composite(patch.convert("RGBA"), overlay).convert("RGB")


def _apply_overlays(
    patch: Image.Image,
    bank: AssetBank,
    sq_px: int,
    rng: random.Random,
    has_piece: bool,
    opp_rgb: tuple[int, int, int],
) -> Image.Image:
    """Apply realistic coordinates, legal-move dots, user circles, and engine arrows."""
    rgba = patch.convert("RGBA")
    overlay = Image.new("RGBA", patch.size, (0, 0, 0, 0))
    draw = ImageDraw.Draw(overlay)
    x0, y0 = sq_px, sq_px
    x1, y1 = 2 * sq_px, 2 * sq_px
    cx, cy = sq_px + sq_px * 0.5, sq_px + sq_px * 0.5

    # 1. Embedded rank/file coordinate (~24% of squares on a board carry a coordinate).
    if rng.random() < 0.24:
        glyph = rng.choice(COORDINATE_GLYPHS)
        font_px = max(7, int(round(sq_px * rng.uniform(0.15, 0.26))))
        font = bank.get_font(rng, font_px)
        corner = rng.choice(["tl", "br", "tr", "bl"])
        pad = max(1, int(round(sq_px * 0.045)))
        if corner == "tl":
            tx, ty, anchor = x0 + pad, y0 + pad, "lt"
        elif corner == "br":
            tx, ty, anchor = x1 - pad, y1 - pad, "rb"
        elif corner == "tr":
            tx, ty, anchor = x1 - pad, y0 + pad, "rt"
        else:
            tx, ty, anchor = x0 + pad, y1 - pad, "lb"
        # Use opposite square colour or dark/light ink.
        coord_col = opp_rgb if rng.random() < 0.75 else rng.choice([(40, 40, 40), (240, 240, 240)])
        draw.text((tx, ty), glyph, fill=(*coord_col, rng.randint(185, 255)), font=font, anchor=anchor)

    # 2. Legal-move dot / capture indicator (~8%).
    if rng.random() < 0.08:
        dot_col = rng.choice([(30, 50, 30), (0, 0, 0), (50, 120, 60)])
        dot_a = rng.randint(45, 115)
        if not has_piece:
            rad = sq_px * rng.uniform(0.12, 0.19)
            draw.ellipse([cx - rad, cy - rad, cx + rad, cy + rad], fill=(*dot_col, dot_a))
        else:
            # Corner capture triangles or outer ring.
            if rng.random() < 0.5:
                tri = sq_px * rng.uniform(0.16, 0.24)
                for pts in [
                    [(x0, y0), (x0 + tri, y0), (x0, y0 + tri)],
                    [(x1, y0), (x1 - tri, y0), (x1, y0 + tri)],
                    [(x0, y1), (x0 + tri, y1), (x0, y1 - tri)],
                    [(x1, y1), (x1 - tri, y1), (x1, y1 - tri)],
                ]:
                    draw.polygon(pts, fill=(*dot_col, dot_a))
            else:
                rad = sq_px * 0.44
                w = max(2, int(round(sq_px * 0.08)))
                draw.ellipse([cx - rad, cy - rad, cx + rad, cy + rad], outline=(*dot_col, dot_a), width=w)

    # 3. User-drawn circle (`[%csl]`, ~6%).
    if rng.random() < 0.06:
        col = rng.choice([(21, 120, 27), (136, 32, 32), (0, 48, 136), (230, 143, 0)])
        rad = sq_px * rng.uniform(0.41, 0.47)
        w = max(2, int(round(sq_px * rng.uniform(0.06, 0.10))))
        draw.ellipse([cx - rad, cy - rad, cx + rad, cy + rad], outline=(*col, rng.randint(150, 230)), width=w)

    # 4. Engine / user arrow shaft or arrowhead (~20%).
    if rng.random() < 0.20:
        arrow_col = rng.choice([
            (21, 120, 27),    # Lichess green
            (60, 155, 60),    # Nibbler bright green
            (30, 115, 200),   # Blue best move
            (225, 145, 20),   # Orange / Chess.com arrow
            (185, 45, 45),    # Red blunder arrow
            (105, 190, 215),  # Cyan
        ])
        arrow_a = rng.randint(115, 210)
        kind = rng.random()
        shaft_w = max(2, int(round(sq_px * rng.uniform(0.09, 0.21))))
        if kind < 0.50:
            # Shaft passing through or grazing the square.
            ang = rng.uniform(0.0, math.pi)
            off_x = rng.uniform(-0.35, 0.35) * sq_px
            off_y = rng.uniform(-0.35, 0.35) * sq_px
            dx = math.cos(ang) * sq_px * 1.4
            dy = math.sin(ang) * sq_px * 1.4
            draw.line(
                [(cx + off_x - dx, cy + off_y - dy), (cx + off_x + dx, cy + off_y + dy)],
                fill=(*arrow_col, arrow_a),
                width=shaft_w,
            )
        elif kind < 0.80:
            # Arrowhead landing in the square (triangle + incoming shaft).
            ang = rng.uniform(0.0, 2.0 * math.pi)
            dx, dy = math.cos(ang), math.sin(ang)
            nx, ny = -dy, dx
            tip_x = cx + dx * sq_px * 0.26
            tip_y = cy + dy * sq_px * 0.26
            base_x = cx - dx * sq_px * 0.14
            base_y = cy - dy * sq_px * 0.14
            start_x = cx - dx * sq_px * 1.3
            start_y = cy - dy * sq_px * 1.3
            draw.line([(start_x, start_y), (base_x, base_y)], fill=(*arrow_col, arrow_a), width=shaft_w)
            head_half = sq_px * rng.uniform(0.20, 0.30)
            draw.polygon(
                [
                    (tip_x, tip_y),
                    (base_x + nx * head_half, base_y + ny * head_half),
                    (base_x - nx * head_half, base_y - ny * head_half),
                ],
                fill=(*arrow_col, arrow_a),
            )
        else:
            # Nibbler-style circle arrowhead (optionally with a short score label).
            ang = rng.uniform(0.0, 2.0 * math.pi)
            dx, dy = math.cos(ang), math.sin(ang)
            draw.line(
                [(cx - dx * sq_px * 1.3, cy - dy * sq_px * 1.3), (cx, cy)],
                fill=(*arrow_col, arrow_a),
                width=shaft_w,
            )
            rad = sq_px * rng.uniform(0.18, 0.28)
            draw.ellipse([cx - rad, cy - rad, cx + rad, cy + rad], fill=(*arrow_col, min(235, arrow_a + 25)))
            if rng.random() < 0.55:
                lbl = rng.choice(["+0.4", "-1.2", "68%", "M3", "0.0", "1"])
                f = bank.get_font(rng, max(7, int(round(sq_px * 0.18))))
                draw.text((cx, cy), lbl, fill=(255, 255, 255, 230), font=f, anchor="mm")

    # 5. Move-classification corner badge (~5%, e.g. Chess.com Game Review badges).
    if has_piece and rng.random() < 0.05:
        badge_col = rng.choice([
            (38, 194, 163),  # Brilliant cyan
            (129, 182, 76),  # Best green
            (247, 198, 49),  # Inaccuracy yellow
            (230, 145, 44),  # Mistake orange
            (202, 52, 49),   # Blunder red
        ])
        rad = sq_px * rng.uniform(0.14, 0.20)
        bx, by = x1 - rad * 0.55, y0 + rad * 0.55
        draw.ellipse([bx - rad, by - rad, bx + rad, by + rad], fill=(*badge_col, 240))
        sym = rng.choice(["!!", "!", "?", "??", "★"])
        f = bank.get_font(rng, max(7, int(round(rad * 1.15))))
        draw.text((bx, by), sym, fill=(255, 255, 255, 245), font=f, anchor="mm")

    return Image.alpha_composite(rgba, overlay).convert("RGB")


def _apply_degradations(tile: Image.Image, rng: random.Random) -> Image.Image:
    """Apply realistic screenshot/print/codec degradations to a 48x48 RGB tile."""
    # Optional slight blur or sharpen.
    r_blur = rng.random()
    if r_blur < 0.22:
        tile = tile.filter(ImageFilter.GaussianBlur(radius=rng.uniform(0.25, 1.15)))
    elif r_blur < 0.30:
        tile = tile.filter(ImageFilter.UnsharpMask(radius=1.0, percent=rng.randint(60, 140), threshold=2))

    # Brightness / contrast / saturation / gamma / white balance.
    if rng.random() < 0.70:
        tile = ImageEnhance.Brightness(tile).enhance(rng.uniform(0.82, 1.18))
    if rng.random() < 0.70:
        tile = ImageEnhance.Contrast(tile).enhance(rng.uniform(0.76, 1.24))
    if rng.random() < 0.55:
        sat = 0.0 if rng.random() < 0.08 else rng.uniform(0.65, 1.28)
        tile = ImageEnhance.Color(tile).enhance(sat)

    arr = np.array(tile, dtype=np.float32)

    # Slight gamma, illumination gradient, & colour temperature / night-light shift.
    if rng.random() < 0.35:
        gamma = rng.uniform(0.78, 1.26)
        arr = 255.0 * np.power(np.clip(arr / 255.0, 0.0, 1.0), gamma)
    if rng.random() < 0.25:
        arr[..., 0] *= rng.uniform(0.90, 1.09)
        arr[..., 1] *= rng.uniform(0.93, 1.05)
        arr[..., 2] *= rng.uniform(0.82, 1.09)
    if rng.random() < 0.18:
        # Subtle linear lighting gradient (PDF scan / screen glare / uneven lighting).
        h, w = arr.shape[:2]
        ang = rng.uniform(0.0, 2.0 * math.pi)
        yy, xx = np.mgrid[0:h, 0:w].astype(np.float32)
        g = ((xx / max(1, w - 1)) - 0.5) * math.cos(ang) + ((yy / max(1, h - 1)) - 0.5) * math.sin(ang)
        strength = rng.uniform(0.08, 0.22)
        arr *= (1.0 + strength * g)[..., None]

    # Mild sensor/scan/quantization noise.
    if rng.random() < 0.30:
        sigma = rng.uniform(1.0, 7.5)
        np_rng = np.random.default_rng(rng.randrange(0, 2**32))
        arr += np_rng.normal(0.0, sigma, size=arr.shape).astype(np.float32)

    # Occasional small edge occlusion patch (cursor tip, UI chip, badge, or partial crop artifact).
    if rng.random() < 0.10:
        h, w = arr.shape[:2]
        ow = rng.randint(4, max(5, w // 4))
        oh = rng.randint(4, max(5, h // 4))
        ox = rng.choice([0, rng.randint(0, w - ow), w - ow])
        oy = rng.choice([0, rng.randint(0, h - oh), h - oh])
        patch_col = np.array([rng.randint(15, 245) for _ in range(3)], dtype=np.float32)
        blend = rng.uniform(0.45, 0.90)
        arr[oy : oy + oh, ox : ox + ow] = (
            arr[oy : oy + oh, ox : ox + ow] * (1.0 - blend) + patch_col * blend
        )

    tile = Image.fromarray(np.clip(arr, 0.0, 255.0).astype(np.uint8), mode="RGB")

    # JPEG / video-stream compression artifacts (~45%, including occasional double-JPEG).
    if rng.random() < 0.45:
        buf = io.BytesIO()
        tile.save(buf, format="JPEG", quality=rng.randint(26, 94), subsampling=rng.choice([0, 2]))
        buf.seek(0)
        tile = Image.open(buf).convert("RGB")
        if rng.random() < 0.20:
            buf2 = io.BytesIO()
            tile.save(buf2, format="JPEG", quality=rng.randint(35, 85), subsampling=2)
            buf2.seek(0)
            tile = Image.open(buf2).convert("RGB")

    return tile


def generate_tile(
    bank: AssetBank,
    rng: random.Random,
    class_idx: int | None = None,
    tile_size: int = 48,
    hard_mode: bool = False,
) -> tuple[np.ndarray, int]:
    """Generate a single augmented `(tile_size, tile_size, 3)` uint8 RGB tile and class index."""
    if class_idx is None:
        # ~22% empty (plenty of hard distractor backgrounds), balanced across 12 piece classes (~6.5% each).
        if rng.random() < 0.22:
            class_idx = 0
        else:
            class_idx = rng.randint(1, 12)

    # Sample native square pixel resolution covering tiny boards (16px) to HiDPI (144px).
    r_res = rng.random()
    if r_res < 0.26:
        sq_px = rng.randint(16, 35)
    elif r_res < 0.78:
        sq_px = rng.randint(36, 84)
    else:
        sq_px = rng.randint(85, 144)

    is_light = rng.random() < 0.5
    set_name = rng.choices(bank.set_names, weights=bank.weights, k=1)[0]
    is_print_set = set_name.endswith("__print") or set_name.startswith("proc_book_")

    patch, _center_rgb, opp_rgb = _render_3x3_background(
        bank,
        rng,
        sq_px,
        is_light_center=is_light,
        force_book_diagram=is_print_set and rng.random() < 0.75,
    )

    has_piece = class_idx != 0
    patch = _apply_square_highlights(patch, sq_px, rng, has_piece=has_piece)

    # Occasionally place neighboring pieces on adjacent 3x3 cells so jittered crops
    # experience realistic piece-edge bleed from neighboring ranks/files.
    if rng.random() < 0.30:
        rgba_patch = patch.convert("RGBA")
        for ncell in rng.sample([(0, 1), (2, 1), (1, 0), (1, 2)], k=rng.randint(1, 2)):
            ncode = rng.choice(PIECE_CODES)
            nsprite = bank.sprites[set_name][ncode].resize((sq_px, sq_px), Image.Resampling.BILINEAR)
            rgba_patch.alpha_composite(nsprite, (ncell[1] * sq_px, ncell[0] * sq_px))
        patch = rgba_patch.convert("RGB")

    if has_piece:
        piece_code = CLASS_NAMES[class_idx]
        is_white = piece_code.startswith("w")
        sprite = bank.sprites[set_name][piece_code]

        # Horizontally flip 50% of pieces (invariant to left/right-facing knights & bishops!).
        if rng.random() < 0.5:
            sprite = sprite.transpose(Image.Transpose.FLIP_LEFT_RIGHT)

        # The varied sets have their colours already; more could turn white into black.
        if rng.random() < 0.55 and not is_print_set and not set_name.startswith("var_"):
            sprite = _tint_piece_rgba(sprite, is_white=is_white, rng=rng)

        # Piece scale & slight aspect/position/rotation variation inside the square.
        scale = rng.uniform(0.74, 1.04)
        aspect = rng.uniform(0.89, 1.11)
        pw = max(10, int(round(sq_px * scale * math.sqrt(aspect))))
        ph = max(10, int(round(sq_px * scale / math.sqrt(aspect))))
        sprite_resized = sprite.resize((pw, ph), Image.Resampling.BILINEAR)

        if rng.random() < 0.28:
            sprite_resized = sprite_resized.rotate(
                rng.uniform(-4.0, 4.0), resample=Image.Resampling.BICUBIC, expand=False
            )

        ox = int(round(sq_px + (sq_px - pw) * 0.5 + rng.uniform(-0.07, 0.07) * sq_px))
        oy = int(round(sq_px + (sq_px - ph) * 0.5 + rng.uniform(-0.07, 0.07) * sq_px))

        rgba_patch = patch.convert("RGBA")

        # Optional light outer halo around dark pieces (dark-mode boards & printed books).
        if not is_white and rng.random() < 0.14:
            halo_a = sprite_resized.getchannel("A").filter(ImageFilter.MaxFilter(3))
            halo_img = Image.new("RGBA", sprite_resized.size, (238, 240, 244, 0))
            halo_img.putalpha(halo_a.point(lambda a: int(a * rng.uniform(0.40, 0.80))))
            rgba_patch.alpha_composite(halo_img, (ox, oy))

        # Optional soft drop shadow (common in Chess.com Neo, ChessBase, Lichess 3D-lite).
        if not is_print_set and rng.random() < 0.24:
            sh_alpha = sprite_resized.getchannel("A")
            sh_img = Image.new("RGBA", sprite_resized.size, (0, 0, 0, 0))
            sh_img.putalpha(sh_alpha.point(lambda a: int(a * rng.uniform(0.18, 0.38))))
            sh_img = sh_img.filter(ImageFilter.GaussianBlur(radius=max(0.8, sq_px * 0.03)))
            sx = ox + max(1, int(round(sq_px * 0.03)))
            sy = oy + max(1, int(round(sq_px * 0.04)))
            rgba_patch.alpha_composite(sh_img, (sx, sy))

        rgba_patch.alpha_composite(sprite_resized, (ox, oy))
        patch = rgba_patch.convert("RGB")

    # Overlays (coordinates, dots, circles, arrows).
    if hard_mode or rng.random() < 0.85:
        patch = _apply_overlays(patch, bank, sq_px, rng, has_piece=has_piece, opp_rgb=opp_rgb)

    # Crop center square with realistic Stage 1 localization jitter (±7% shift, ±6% scale).
    jitter_scale = 0.09 if hard_mode else 0.07
    dx = rng.uniform(-jitter_scale, jitter_scale) * sq_px
    dy = rng.uniform(-jitter_scale, jitter_scale) * sq_px
    crop_w = sq_px * rng.uniform(0.93, 1.08)
    crop_h = sq_px * rng.uniform(0.93, 1.08)
    cx = sq_px * 1.5 + dx
    cy = sq_px * 1.5 + dy
    box = (
        max(0.0, cx - crop_w * 0.5),
        max(0.0, cy - crop_h * 0.5),
        min(float(patch.width), cx + crop_w * 0.5),
        min(float(patch.height), cy + crop_h * 0.5),
    )
    cropped = patch.crop(box)

    # Match `crates/vision/src/tiles.rs` primarily (BOX downscale, BILINEAR upscale) while
    # occasionally mixing BICUBIC/LANCZOS/NEAREST to cover browser/OS scaling kernels.
    if rng.random() < 0.72:
        resample = (
            Image.Resampling.BOX
            if (crop_w > tile_size or crop_h > tile_size)
            else Image.Resampling.BILINEAR
        )
    else:
        resample = rng.choice([
            Image.Resampling.BICUBIC,
            Image.Resampling.LANCZOS,
            Image.Resampling.BILINEAR,
            Image.Resampling.NEAREST,
        ])
    tile = cropped.resize((tile_size, tile_size), resample=resample)
    tile = _apply_degradations(tile, rng)

    return np.array(tile, dtype=np.uint8), class_idx
