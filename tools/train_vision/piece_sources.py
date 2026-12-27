"""Many piece sets for training: free sets, chess symbols of free fonts, and invented shapes
(`piece_shapes.py`, `piece_families.py`).

Every picture of a piece becomes a drawing: where the piece is, and where its lines are. A drawing is
then distorted (proportions, line width, a shaky hand) and coloured at random, so that the network
learns the form of a piece and not single sets. Two confusions of older weights get special care:
black pieces can be a light grey with dark lines, and white ones as dark as wood.

Fonts and the Lichess sets come from fixed versions into a cache folder outside the repository.
"""

from __future__ import annotations

import colorsys
import hashlib
import io
import os
import random
import urllib.request
import zipfile
from concurrent.futures import ProcessPoolExecutor
from dataclasses import dataclass
from functools import lru_cache
from pathlib import Path

import numpy as np
import resvg_py
from PIL import Image, ImageDraw, ImageFilter, ImageFont

import piece_families
import piece_shapes
from board_test import CACHE as LICHESS_CACHE
from board_test import fetch_pieces

ROLES = "PNBRQK"
SIZE = 128
CACHE = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "luft-vision-train"

# Name, licence, address, file inside a ZIP archive, SHA-256 of the font file.
FONTS = [
    ("DejaVu Sans 2.37", "Bitstream Vera licence",
     "https://github.com/dejavu-fonts/dejavu-fonts/releases/download/version_2_37/dejavu-fonts-ttf-2.37.zip",
     "dejavu-fonts-ttf-2.37/ttf/DejaVuSans.ttf", "7da195a74c55bef988d0d48f9508bd5d849425c1770dba5d7bfc6ce9ed848954"),
    ("GNU FreeSerif 20120503", "GPL-3.0-or-later with font exception",
     "https://ftp.gnu.org/gnu/freefont/freefont-ttf-20120503.zip",
     "freefont-20120503/FreeSerif.ttf", "658563c732eafdc851de2b3f38b27d0afcde5674b2f93440971b9693438c6494"),
    ("JuliaMono 0.060", "OFL-1.1",
     "https://raw.githubusercontent.com/cormullion/juliamono/v0.060/JuliaMono-Regular.ttf",
     "", "5d6f872e4faa24b87f662c079b3fabf0c66308c6e7a524820597f77a46dc2d9e"),
    ("Noto Sans Symbols 2 2.008", "OFL-1.1",
     "https://github.com/notofonts/symbols/releases/download/NotoSansSymbols2-v2.008/NotoSansSymbols2-v2.008.zip",
     "NotoSansSymbols2/full/ttf/NotoSansSymbols2-Regular.ttf", "3ce38effdb615dd929c8b0f52768dfa2cd21f206e3824bc7df61e4074b41ae52"),
    ("STIX Two Math 2.13", "OFL-1.1",
     "https://raw.githubusercontent.com/stipub/stixfonts/v2.13b171/fonts/static_otf/STIXTwoMath-Regular.otf",
     "", "3a5f3f26f40d5698b3c62dd085d48d6663696a3f80825aab8b553d5097518e8c"),
    ("Font Awesome Free 6.7.2 (solid)", "OFL-1.1",
     "https://github.com/FortAwesome/Font-Awesome/releases/download/6.7.2/fontawesome-free-6.7.2-desktop.zip",
     "fontawesome-free-6.7.2-desktop/otfs/Font Awesome 6 Free-Solid-900.otf", "d247dd2e4fb1d4b48c8b9af075037227f5441238e20320e0f222c093a107611c"),
    ("Font Awesome Free 6.7.2 (regular)", "OFL-1.1",
     "https://github.com/FortAwesome/Font-Awesome/releases/download/6.7.2/fontawesome-free-6.7.2-desktop.zip",
     "fontawesome-free-6.7.2-desktop/otfs/Font Awesome 6 Free-Regular-400.otf", "f7a75f18adc20205de51530593df708c3d1c77f0f6ddf11de3570cb17ff35ee2"),
]
# "Fonts in this site are free for any use." Only as a package of Linux systems (Fedora: gdouros-symbola-fonts).
SYMBOLA = Path("/usr/share/fonts/gdouros-symbola/Symbola.ttf")
# Lichess sets that are not in Luft (both CC BY 4.0).
LICHESS_SETS = ("papercut", "totoy")


@dataclass
class Drawing:
    """A piece without colours, as arrays with values from 0 to 1."""

    mask: np.ndarray  # The whole piece.
    lines: np.ndarray  # Dark lines of the white piece.
    details: np.ndarray  # Light lines inside the black piece.


# --- Sources --------------------------------------------------------------------------------

def _luma(rgb: np.ndarray) -> np.ndarray:
    return rgb[..., 0] * 0.299 + rgb[..., 1] * 0.587 + rgb[..., 2] * 0.114


def _from_pictures(white: Image.Image, black: Image.Image) -> tuple[Drawing, Drawing]:
    """The drawings of the white and the black piece of a set."""
    result = []
    for picture, is_white in ((white, True), (black, False)):
        rgba = np.asarray(picture.convert("RGBA").resize((SIZE, SIZE), Image.Resampling.LANCZOS), np.float32) / 255
        mask, luma = rgba[..., 3], _luma(rgba[..., :3])
        inside = luma[mask > 0.6]
        # Compared with the usual brightness of the piece, because sets can be grey or tinted.
        middle = float(np.median(inside)) if inside.size else 0.5
        lines = np.clip((middle - luma - 0.08) / max(0.25, middle * 0.6), 0, 1) if is_white else np.zeros_like(luma)
        details = np.zeros_like(luma) if is_white else np.clip((luma - middle - 0.08) / max(0.25, (1 - middle) * 0.5), 0, 1)
        result.append(Drawing(mask, lines * mask, details * mask))
    return result[0], result[1]


def _render(svg: Path | str) -> Image.Image:
    source = {"svg_path": str(svg)} if isinstance(svg, Path) else {"svg_string": svg}
    return Image.open(io.BytesIO(bytes(resvg_py.svg_to_bytes(**source, width=SIZE, height=SIZE, dpi=96.0)))).convert("RGBA")


def folder_set(folder: Path) -> dict[str, tuple[Drawing, Drawing]]:
    def picture(code: str) -> Image.Image:
        svg = folder / f"{code}.svg"
        return _render(svg) if svg.is_file() else Image.open(svg.with_suffix(".webp"))
    return {role: _from_pictures(picture(f"w{role}"), picture(f"b{role}")) for role in ROLES}


INVENTED = {"shape": piece_shapes.draw_set, "family": piece_families.draw_family, "figure": piece_families.draw_figures}


def invented_set(kind: str, rng: random.Random) -> dict[str, tuple[Drawing, Drawing]]:
    return {role: _from_pictures(_render(white), _render(black)) for role, (white, black) in INVENTED[kind](rng).items()}


def _filled(alpha: Image.Image) -> Image.Image:
    """A glyph together with everything that its lines enclose."""
    outside = alpha.point(lambda a: 255 if a > 110 else 0)
    ImageDraw.floodfill(outside, (0, 0), 128)
    inside = outside.point(lambda a: 0 if a == 128 else 255).filter(ImageFilter.GaussianBlur(0.7))
    return Image.fromarray(np.maximum(np.asarray(inside), np.asarray(alpha)))


def _glyph(font: ImageFont.FreeTypeFont, char: str, box: int) -> Image.Image:
    alpha = Image.new("L", (box, box), 0)
    ImageDraw.Draw(alpha).text((box / 2, box * 0.9), char, font=font, fill=255, anchor="ms")
    return alpha


def font_set(white: Path, black: Path, white_chars: str = "♙♘♗♖♕♔") -> dict[str, tuple[Drawing, Drawing]]:
    """The chess symbols of a font. The white ones are lines; the black ones have their light lines cut out."""
    big = SIZE * 2
    glyphs = {}
    for path, chars in ((white, white_chars), (black, "♟♞♝♜♛♚")):
        font = ImageFont.truetype(str(path), SIZE)
        boxes = [font.getbbox(char, anchor="ms") for char in chars]
        # The same scale for all pieces of the set, so that a pawn stays smaller than a king.
        scale = 0.84 * big / max(max(b[2] - b[0] for b in boxes), max(b[3] - b[1] for b in boxes))
        font = ImageFont.truetype(str(path), round(SIZE * scale))
        glyphs[path, chars] = [_glyph(font, char, big) for char in chars]
    result = {}
    for role, line, solid in zip(ROLES, glyphs[white, white_chars], glyphs[black, "♟♞♝♜♛♚"]):
        drawings = []
        for alpha, is_white in ((line, True), (solid, False)):
            mask = np.asarray(_filled(alpha).resize((SIZE, SIZE), Image.Resampling.BOX), np.float32) / 255
            ink = np.asarray(alpha.resize((SIZE, SIZE), Image.Resampling.BOX), np.float32) / 255
            zero = np.zeros_like(ink)
            drawings.append(Drawing(mask, ink, zero) if is_white else Drawing(mask, zero, np.clip(mask - ink, 0, 1)))
        result[role] = (drawings[0], drawings[1])
    return result


def fetch_fonts() -> list[tuple[Path, Path, str]]:
    """The font files for white and black symbols, and the characters of the white ones."""
    files = []
    for name, _, address, member, digest in FONTS:
        file = CACHE / "fonts" / f"{digest[:12]}.font"
        if not file.is_file():
            print(f"Fetching {name}")
            file.parent.mkdir(parents=True, exist_ok=True)
            with urllib.request.urlopen(address, timeout=60) as answer:
                data = answer.read()
            if member:
                with zipfile.ZipFile(io.BytesIO(data)) as archive:
                    data = archive.read(member)
            if hashlib.sha256(data).hexdigest() != digest:
                raise RuntimeError(f"{name}: the file is not the expected one")
            file.write_bytes(data)
        files.append(file)
    *normal, solid, regular = files
    fonts = [(file, file, "♙♘♗♖♕♔") for file in normal]
    fonts.append((regular, solid, "♟♞♝♜♛♚"))  # Font Awesome: the same characters with lines only.
    if SYMBOLA.is_file():
        fonts.append((SYMBOLA, SYMBOLA, "♙♘♗♖♕♔"))
    else:
        print(f"Without Symbola: {SYMBOLA} is not installed")
    return fonts


# --- Distortion -----------------------------------------------------------------------------

@dataclass(frozen=True)
class Warp:
    """New proportions. The same for all pieces of a set, except for small differences."""

    heights: tuple[float, ...]  # How much of the height each fifth of the piece gets.
    widths: tuple[float, ...]  # Width at six heights.
    size: float
    pawn: float
    shaky: float


def sample_warp(rng: random.Random, strength: float) -> Warp:
    return Warp(
        heights=tuple(1 + strength * rng.uniform(-0.4, 0.5) for _ in range(5)),
        widths=tuple(1 + strength * rng.uniform(-0.25, 0.25) for _ in range(6)),
        size=rng.uniform(0.72, 1.0) if rng.random() < 0.35 else rng.uniform(0.92, 1.05),
        pawn=rng.uniform(0.78, 1.0) if rng.random() < 0.5 else 1.0,
        shaky=rng.uniform(0.6, 1.8) if rng.random() < 0.15 else 0.0,
    )


def _sample(channel: np.ndarray, y: np.ndarray, x: np.ndarray) -> np.ndarray:
    padded = np.pad(channel, 1)
    y, x = np.clip(y + 1, 0, SIZE + 0.999), np.clip(x + 1, 0, SIZE + 0.999)
    y0, x0 = y.astype(np.int32), x.astype(np.int32)
    fy, fx = y - y0, x - x0
    return ((padded[y0, x0] * (1 - fx) + padded[y0, x0 + 1] * fx) * (1 - fy)
            + (padded[y0 + 1, x0] * (1 - fx) + padded[y0 + 1, x0 + 1] * fx) * fy)


def distort(drawing: Drawing, warp: Warp, role: str, rng: random.Random) -> Drawing:
    rows = np.flatnonzero(drawing.mask.max(axis=1) > 0.3)
    if rows.size == 0:
        return drawing
    top, bottom = float(rows[0]), float(rows[-1])
    size = warp.size * (warp.pawn if role == "P" else 1.0)
    heights = np.array(warp.heights) * [rng.uniform(0.92, 1.08) for _ in warp.heights]
    knots = np.concatenate([[0], np.cumsum(heights)]) / heights.sum()
    ys, xs = np.mgrid[0:SIZE, 0:SIZE].astype(np.float32)
    floor = min(SIZE - 3.0, bottom)
    place = (ys - (floor - (floor - top) * size)) / max(1.0, (floor - top) * size)  # 0 at the top, 1 at the bottom.
    source = np.interp(place, knots, np.linspace(0, 1, len(knots)))
    source = np.where(place < 0, place, np.where(place > 1, place, source))
    width = size * np.interp(place, np.linspace(0, 1, len(warp.widths)), warp.widths)
    y = top + source * (bottom - top)
    x = SIZE / 2 + (xs - SIZE / 2) / np.maximum(0.3, width)
    if warp.shaky:
        phase = [rng.uniform(0, 6.3) for _ in range(4)]
        wave = rng.uniform(5, 11)
        x = x + warp.shaky * (np.sin(ys / wave + phase[0]) + 0.5 * np.sin(ys / wave * 2.3 + xs / 17 + phase[1]))
        y = y + warp.shaky * (np.sin(xs / wave + phase[2]) + 0.5 * np.sin(xs / wave * 2.1 + ys / 19 + phase[3]))
    return Drawing(*(_sample(channel, y, x) for channel in (drawing.mask, drawing.lines, drawing.details)))


# --- Colours --------------------------------------------------------------------------------

@dataclass(frozen=True)
class Colours:
    white: tuple[float, float, float]
    white_line: tuple[float, float, float]
    white_strength: float
    black: tuple[float, float, float]
    black_line: tuple[float, float, float]
    black_detail: tuple[float, float, float]
    black_strength: float
    black_from_white: bool  # The black piece is the white drawing in another colour.
    outline: int  # A line around the piece, in pixels.
    black_outline_light: bool
    thicker: int  # Lines: negative is thinner.
    shade: float
    shade_side: int
    gap: int  # Paper around a printed piece.
    shade_kind: str = "side"  # Or "split", with a hard edge in the middle, "down", or "round".
    band: tuple[float, float] = (0.0, 0.0)  # A part of the height with another colour, such as a red knob.
    white_band: tuple[float, float, float] = (0.0, 0.0, 0.0)
    black_band: tuple[float, float, float] = (0.0, 0.0, 0.0)


def _tint(rng: random.Random, brightness: float, warmth: float) -> tuple[float, float, float]:
    """A grey of this brightness (0 to 1), towards brown or blue."""
    side = rng.uniform(-0.35, 1.0) * warmth
    r, g, b = brightness * (1 + side * 0.35), brightness * (1 + side * 0.08), brightness * (1 - side * 0.75)
    return (min(1.0, r), min(1.0, g), min(1.0, b))


def _paint(rng: random.Random, hue: float, strength: float, brightness: float) -> tuple[float, float, float]:
    """A real colour of this brightness, such as dark red or ivory."""
    full = np.array(colorsys.hsv_to_rgb(hue % 1, strength, 1.0))
    colour = full * brightness / _luma(full)
    over = max(1.0, float(colour.max()))  # Too bright for this colour: paler instead.
    grey = brightness if over == 1.0 else (over - 1) / max(1e-6, over - brightness)
    if over > 1.0:
        colour = colour * (1 - grey) + brightness * grey
    r, g, b = (float(min(1.0, max(0.0, c))) for c in colour)
    return (r, g, b)


def _painted(rng: random.Random) -> Colours:
    """Sets in real colours: red and ivory, navy and pink, gold and green, with strong shades."""
    def hue() -> float:
        return rng.uniform(-0.03, 0.14) if rng.random() < 0.55 else rng.random()  # Often red, wood, or gold.
    white_hue, black_hue = hue(), hue()
    # Far enough apart that White stays the lighter side in the shade, too.
    white_level = rng.uniform(0.77, 0.97)
    black_level = min(rng.uniform(0.05, 0.33), white_level - 0.5)
    line = rng.uniform(0.0, 0.13)
    dark = _paint(rng, black_hue, rng.uniform(0, 0.9), max(0.01, min(line, black_level * 0.6)))
    light = _paint(rng, white_hue, rng.uniform(0, 0.5), rng.uniform(0.7, 1.0))
    band = (0.0, 0.0) if rng.random() < 0.75 else (0.0, rng.uniform(0.12, 0.3)) if rng.random() < 0.6 else (rng.uniform(0.2, 0.5), rng.uniform(0.6, 0.9))
    return Colours(
        white=_paint(rng, white_hue, rng.uniform(0.08, 0.6), white_level), white_line=dark, white_strength=rng.choice([1.0, 1.0, rng.uniform(0.5, 1.0)]),
        black=_paint(rng, black_hue, rng.uniform(0.3, 0.95), black_level), black_line=dark, black_detail=light,
        black_strength=rng.choice([0.0, 1.0, rng.uniform(0.4, 1.0)]), black_from_white=black_level > 0.14 and rng.random() < 0.6,
        outline=rng.choice([0, 0, 1, 2, 3]), black_outline_light=rng.random() < 0.3, thicker=rng.choice([-1, 0, 0, 1, 2]),
        shade=rng.uniform(0.08, 0.32) if rng.random() < 0.6 else 0.0, shade_side=rng.choice([-1, 1]), gap=0,
        shade_kind=rng.choice(["side", "side", "split", "down", "round"]),
        band=band, white_band=_paint(rng, rng.random(), rng.uniform(0.2, 0.9), rng.uniform(0.55, 0.9)),
        black_band=_paint(rng, rng.random(), rng.uniform(0.2, 0.9), rng.uniform(0.1, 0.35)),
    )


def sample_colours(rng: random.Random, printed: bool = False) -> Colours:
    if printed:
        ink, paper = rng.uniform(0, 0.12), rng.uniform(0.93, 1.0)
        white, black = (paper,) * 3, (ink,) * 3
        return Colours(white, black, 1.0, black, black, white, 1.0, False, rng.choice([0, 0, 0, 2]), True, rng.choice([-1, 0, 0, 1, 2]), 0.0, 1,
                       rng.choice([0, 0, 2, 4]))
    if rng.random() < 0.28:
        return _painted(rng)
    kind = rng.random()
    white_level = rng.uniform(0.9, 1.0) if kind < 0.6 else rng.uniform(0.76, 0.9)
    white = _tint(rng, white_level, 0.12 if white_level > 0.9 else rng.uniform(0.0, 0.5))
    # Often a dark grey, sometimes a light one. Then it has dark lines, as otherwise nobody could tell.
    grey = rng.random() < 0.38
    black_level = rng.uniform(0.27, 0.54) if grey else rng.uniform(0.03, 0.27)
    black_level = min(black_level, _luma(np.array(white)) - 0.3)
    black = _tint(rng, black_level, rng.uniform(0.0, 0.8))
    line = rng.uniform(0, 0.15)
    white_line = _tint(rng, line if rng.random() < 0.75 else rng.uniform(0.25, 0.55), 0.3)
    return Colours(
        white=white, white_line=white_line, white_strength=rng.choice([1.0, 1.0, rng.uniform(0.5, 1.0)]),
        black=black, black_line=_tint(rng, min(line, black_level * 0.5), 0.2),
        black_detail=_tint(rng, min(1.0, black_level + rng.choice([0.2, 0.45, 0.8])), 0.2),
        black_strength=0.0 if rng.random() < 0.25 else rng.uniform(0.5, 1.0),
        black_from_white=grey and rng.random() < 0.75 or rng.random() < 0.1,
        outline=rng.choice([0, 0, 0, 1, 2, 3]), black_outline_light=not grey and rng.random() < 0.3,
        thicker=rng.choice([-1, 0, 0, 0, 1, 2]), shade=rng.uniform(0.05, 0.3 if white_level > 0.9 else 0.15) if rng.random() < 0.45 else 0.0,
        shade_side=rng.choice([-1, 1]), gap=0, shade_kind=rng.choice(["side", "side", "side", "split", "split", "down"]),
    )


def _shadow(c: Colours) -> np.ndarray:
    """How dark each place is, from 0 to 1."""
    across = np.linspace(-1, 1, SIZE, dtype=np.float32) * c.shade_side
    x, y = np.broadcast_to(across, (SIZE, SIZE)), np.broadcast_to(np.linspace(-1, 1, SIZE, dtype=np.float32)[:, None], (SIZE, SIZE))
    if c.shade_kind == "split":
        return (x + 0.12 * y > 0).astype(np.float32)
    if c.shade_kind == "down":
        return 0.5 * (1 + y)
    if c.shade_kind == "round":  # Light from above, dark towards both sides.
        return np.clip(np.hypot(x + 0.25, 0.8 * (y + 0.2)), 0, 1)
    return 0.5 * (1 + x)


def _spread(channel: np.ndarray, pixels: int) -> np.ndarray:
    """Makes light areas wider by some pixels, or narrower if negative."""
    if pixels == 0:
        return channel
    picture = Image.fromarray((np.clip(channel, 0, 1) * 255).astype(np.uint8))
    picture = picture.filter((ImageFilter.MaxFilter if pixels > 0 else ImageFilter.MinFilter)(2 * abs(pixels) + 1))
    return np.asarray(picture, np.float32) / 255


def coloured(white: Drawing, black: Drawing, colours: Colours, is_white: bool, size: int) -> Image.Image:
    c = colours
    drawing = white if is_white or c.black_from_white else black
    mask = drawing.mask
    fill = np.array(c.white if is_white else c.black, np.float32)
    picture = np.broadcast_to(fill, (SIZE, SIZE, 3)).copy()
    if c.band[1] > c.band[0]:
        rows = np.flatnonzero(mask.max(axis=1) > 0.3)
        if rows.size:
            top, height = rows[0], rows[-1] - rows[0]
            picture[int(top + height * c.band[0]) : int(top + height * c.band[1])] = c.white_band if is_white else c.black_band
    if c.shade:
        picture *= 1 - c.shade * _shadow(c)[..., None]
    if is_white or c.black_from_white:
        lines, colour = _spread(drawing.lines, c.thicker), (c.white_line if is_white else c.black_line)
        strength = c.white_strength if is_white else 1.0
    else:
        lines, colour, strength = _spread(drawing.details, max(-1, c.thicker)), c.black_detail, c.black_strength
    part = (lines * strength)[..., None]
    picture = picture * (1 - part) + np.array(colour, np.float32) * part
    if c.outline:
        wide = _spread(mask, c.outline)
        edge = c.white_line if is_white else c.black_detail if c.black_outline_light else c.black_line
        inside = mask[..., None]
        picture = picture * inside + np.array(edge, np.float32) * (1 - inside)
        mask = wide
    if c.gap:
        wide, inside = _spread(mask, c.gap), mask[..., None]
        picture = picture * inside + np.array(c.white, np.float32) * (1 - inside)
        mask = wide
    rgba = np.concatenate([picture, mask[..., None]], axis=2)
    return Image.fromarray((np.clip(rgba, 0, 1) * 255 + 0.5).astype(np.uint8), "RGBA").resize((size, size), Image.Resampling.BOX if size * 2 <= SIZE else Image.Resampling.BILINEAR)


# --- All sets -------------------------------------------------------------------------------

@lru_cache(maxsize=4)
def _source(kind: str, first: str, second: str, chars: str) -> dict[str, tuple[Drawing, Drawing]]:
    if kind == "folder":
        return folder_set(Path(first))
    if kind == "font":
        return font_set(Path(first), Path(second), chars)
    return invented_set(kind, random.Random(first))


def _make(job: tuple[tuple[str, str, str, str], str, float, bool, int]) -> dict[str, Image.Image]:
    source, seed, strength, printed, size = job
    rng = random.Random(seed)
    drawings = _source(*source)
    warp, colours = sample_warp(rng, strength), sample_colours(rng, printed)
    result = {}
    for role in ROLES:
        # Black and white in the same form, so that only the colour tells them apart.
        state = rng.getstate()
        white = distort(drawings[role][0], warp, role, rng)
        rng.setstate(state)
        black = distort(drawings[role][1], warp, role, rng)
        result[f"w{role}"] = coloured(white, black, colours, True, size)
        result[f"b{role}"] = coloured(white, black, colours, False, size)
    return result


def training_sets(folders: list[Path], sprite_size: int, per_folder: int = 10, per_font: int = 12, invented: int = 1500,
                  families: int = 2500, figures: int = 600, seed: int = 20261227) -> list[tuple[str, dict[str, Image.Image], float]]:
    """All varied sets as (name, pieces, weight). The weights of each kind of source add up to about 1."""
    fetch_pieces(LICHESS_CACHE / "lila")
    folders = folders + [LICHESS_CACHE / "lila/public/piece" / name for name in LICHESS_SETS]
    jobs, names = [], []
    for kind, sources, copies in (
        ("free", [("folder", str(folder), "", "") for folder in folders], per_folder),
        ("font", [("font", str(white), str(black), chars) for white, black, chars in fetch_fonts()], per_font),
        ("shape", [("shape", f"{seed}/{i}", "", "") for i in range(invented)], 1),
        ("family", [("family", f"{seed}/family/{i}", "", "") for i in range(families)], 1),
        ("figure", [("figure", f"{seed}/figure/{i}", "", "") for i in range(figures)], 1),
    ):
        for i, source in enumerate(sources):
            for k in range(copies):
                # About a third looks printed. Fonts first as they are, then more and more distorted.
                printed = k % 3 == 0 if kind not in INVENTED else i % (3 if kind == "shape" else 5) == 0
                strength = 0.0 if kind == "font" and k < 2 else 1.0 if kind not in INVENTED else 0.3
                name = f"proc_book_{kind}_{i}_{k}" if printed else f"var_{kind}_{i}_{k}"
                jobs.append((source, f"{seed}/{kind}/{i}/{k}", strength, printed, sprite_size))
                # Letters and symbols are no chess pieces, so they count less.
                plain = Path(source[1]).name in ("letter", "shapes")
                names.append((name, (0.2 if plain else 1.0) / (len(sources) * copies)))
    with ProcessPoolExecutor() as pool:
        made = list(pool.map(_make, jobs, chunksize=8))
    return [(name, pieces, weight) for (name, weight), pieces in zip(names, made)]
