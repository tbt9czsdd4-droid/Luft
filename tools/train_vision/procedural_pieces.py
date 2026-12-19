"""Parametric procedural SVG chess piece generator for domain-diverse vision training.

Generates original GPL-3.0-or-later Staunton, modern flat/Neo-like, Alpha-minimal,
classic outlined, soft-shaded, dark-halo, and monochrome book-diagram chess piece
sets with wide structural variation (mitre slits vs crosses on bishops, varied
king crowns/crosses, 3- and 5-point queens, multiple knight silhouettes, varied
crenellations and stroke weights) so the CNN learns true shape invariants instead
of memorizing a handful of fixed SVG sets.

Strictly kept separate from `benchmark.py`'s held-out `_unseen_flat_svg` test set.
"""

from __future__ import annotations

import io
import random
from dataclasses import dataclass

import resvg_py
from PIL import Image


@dataclass(frozen=True)
class PieceStyle:
    name: str
    white_fill: str
    white_stroke: str
    white_detail: str
    black_fill: str
    black_stroke: str
    black_detail: str
    stroke_w: float
    detail_w: float
    white_halo: str | None  # Optional light outer halo around black pieces (dark boards / print)
    has_inner_lines_black: bool
    has_inner_lines_white: bool
    bishop_mark: str  # "slit_r", "slit_l", "cross", "none"
    queen_points: int  # 3, 4, or 5
    queen_balls: bool
    king_style: str  # "lobes", "chalice", "arched", "flat_crown"
    knight_style: int  # 0, 1, 2, 3
    cross_scale: float
    head_scale: float
    base_scale: float
    shading: bool


def _rgb_hex(r: int, g: int, b: int) -> str:
    return f"#{max(0, min(255, r)):02x}{max(0, min(255, g)):02x}{max(0, min(255, b)):02x}"


def sample_procedural_style(rng: random.Random, idx: int) -> PieceStyle:
    """Sample a cohesive randomized chess piece style family."""
    family = idx % 6

    if family == 0:
        # Modern flat / Neo-like (soft contours, minimal black inner lines).
        w_tint = rng.choice([(252, 252, 250), (248, 245, 236), (242, 245, 248), (255, 250, 240)])
        w_edge = tuple(max(0, c - rng.randint(45, 95)) for c in w_tint)
        b_tint = rng.choice([(46, 45, 43), (58, 56, 54), (38, 44, 54), (54, 42, 36)])
        b_edge = tuple(max(0, c - rng.randint(14, 28)) for c in b_tint)
        b_det = tuple(min(255, c + rng.randint(18, 45)) for c in b_tint)
        return PieceStyle(
            name=f"proc_neo_{idx:02d}",
            white_fill=_rgb_hex(*w_tint),
            white_stroke=_rgb_hex(*w_edge),
            white_detail=_rgb_hex(*w_edge),
            black_fill=_rgb_hex(*b_tint),
            black_stroke=_rgb_hex(*b_edge),
            black_detail=_rgb_hex(*b_det),
            stroke_w=rng.uniform(1.0, 2.2),
            detail_w=rng.uniform(1.4, 2.5),
            white_halo=None,
            has_inner_lines_black=rng.random() < 0.35,
            has_inner_lines_white=rng.random() < 0.55,
            bishop_mark=rng.choice(["slit_r", "slit_l", "cross", "none"]),
            queen_points=rng.choice([3, 5]),
            queen_balls=rng.random() < 0.75,
            king_style=rng.choice(["flat_crown", "lobes", "chalice"]),
            knight_style=rng.choice([0, 1, 2, 3]),
            cross_scale=rng.uniform(0.85, 1.22),
            head_scale=rng.uniform(0.88, 1.14),
            base_scale=rng.uniform(0.92, 1.08),
            shading=rng.random() < 0.65,
        )

    if family == 1:
        # Bold Alpha / high-contrast geometric silhouette.
        w_fill = rng.choice(["#ffffff", "#faf6ee", "#f3f4f6"])
        b_fill = rng.choice(["#141414", "#1d2128", "#231d19", "#182420"])
        return PieceStyle(
            name=f"proc_alpha_{idx:02d}",
            white_fill=w_fill,
            white_stroke="#121212",
            white_detail="#121212",
            black_fill=b_fill,
            black_stroke="#0a0a0a",
            black_detail="#eaeaea",
            stroke_w=rng.uniform(2.6, 4.2),
            detail_w=rng.uniform(2.0, 3.4),
            white_halo=None,
            has_inner_lines_black=rng.random() < 0.55,
            has_inner_lines_white=rng.random() < 0.80,
            bishop_mark=rng.choice(["slit_r", "slit_l", "cross"]),
            queen_points=rng.choice([3, 4, 5]),
            queen_balls=rng.random() < 0.60,
            king_style=rng.choice(["lobes", "arched", "flat_crown"]),
            knight_style=rng.choice([1, 2, 3]),
            cross_scale=rng.uniform(0.90, 1.30),
            head_scale=rng.uniform(0.90, 1.15),
            base_scale=rng.uniform(0.90, 1.10),
            shading=False,
        )

    if family == 2:
        # Classic Staunton / ChessBase outlined with crisp inner bands.
        w_fill = rng.choice(["#fffdf7", "#f6ebd4", "#f9f9f9", "#f2e8cf"])
        b_fill = rng.choice(["#222222", "#34271e", "#1e2733", "#2b2b2b"])
        return PieceStyle(
            name=f"proc_staunton_{idx:02d}",
            white_fill=w_fill,
            white_stroke="#1a1a1a",
            white_detail="#1a1a1a",
            black_fill=b_fill,
            black_stroke="#111111",
            black_detail=rng.choice(["#f0f0f0", "#d4d4d4", "#e6dcc8"]),
            stroke_w=rng.uniform(2.0, 3.3),
            detail_w=rng.uniform(1.8, 2.8),
            white_halo=None,
            has_inner_lines_black=True,
            has_inner_lines_white=True,
            bishop_mark=rng.choice(["cross", "slit_r", "slit_l"]),
            queen_points=rng.choice([3, 5]),
            queen_balls=True,
            king_style=rng.choice(["lobes", "chalice", "arched"]),
            knight_style=rng.choice([0, 2, 3]),
            cross_scale=rng.uniform(0.85, 1.25),
            head_scale=rng.uniform(0.88, 1.12),
            base_scale=rng.uniform(0.92, 1.08),
            shading=rng.random() < 0.45,
        )

    if family == 3:
        # Monochrome book / PDF figurine diagram (crisp ink + optional white halo).
        ink = rng.choice(["#080808", "#181818", "#26221e"])
        paper = rng.choice(["#ffffff", "#f9f6ee", "#f2efe8"])
        return PieceStyle(
            name=f"proc_book_{idx:02d}",
            white_fill=paper,
            white_stroke=ink,
            white_detail=ink,
            black_fill=ink,
            black_stroke=ink,
            black_detail=paper,
            stroke_w=rng.uniform(2.2, 3.8),
            detail_w=rng.uniform(1.8, 3.0),
            white_halo=paper if rng.random() < 0.60 else None,
            has_inner_lines_black=rng.random() < 0.85,
            has_inner_lines_white=True,
            bishop_mark=rng.choice(["cross", "slit_r", "slit_l"]),
            queen_points=rng.choice([3, 5]),
            queen_balls=rng.random() < 0.80,
            king_style=rng.choice(["lobes", "arched", "chalice"]),
            knight_style=rng.choice([0, 2, 3]),
            cross_scale=rng.uniform(0.85, 1.28),
            head_scale=rng.uniform(0.86, 1.14),
            base_scale=rng.uniform(0.90, 1.08),
            shading=False,
        )

    if family == 4:
        # Dark-mode / tinted / wooden / colored pieces (with optional bright rim on black).
        w_col = rng.choice([
            (242, 224, 190),  # Warm maple wood
            (236, 232, 222),  # Muted light ivory
            (218, 224, 232),  # Cool silver-white
            (245, 232, 200),  # Cream
        ])
        b_col = rng.choice([
            (84, 52, 32),     # Walnut/mahogany
            (46, 56, 72),     # Slate blue
            (58, 34, 38),     # Burgundy wood
            (36, 48, 42),     # Forest dark
            (42, 42, 46),     # Dark graphite
        ])
        w_edge = tuple(max(0, c - 95) for c in w_col)
        b_edge = tuple(max(0, c - 26) for c in b_col)
        b_det = tuple(min(255, c + 125) for c in b_col)
        return PieceStyle(
            name=f"proc_tinted_{idx:02d}",
            white_fill=_rgb_hex(*w_col),
            white_stroke=_rgb_hex(*w_edge),
            white_detail=_rgb_hex(*w_edge),
            black_fill=_rgb_hex(*b_col),
            black_stroke=_rgb_hex(*b_edge),
            black_detail=_rgb_hex(*b_det),
            stroke_w=rng.uniform(1.4, 2.8),
            detail_w=rng.uniform(1.5, 2.5),
            white_halo="#d8dde4" if rng.random() < 0.45 else None,
            has_inner_lines_black=rng.random() < 0.65,
            has_inner_lines_white=rng.random() < 0.70,
            bishop_mark=rng.choice(["slit_r", "slit_l", "cross", "none"]),
            queen_points=rng.choice([3, 4, 5]),
            queen_balls=rng.random() < 0.75,
            king_style=rng.choice(["lobes", "flat_crown", "chalice", "arched"]),
            knight_style=rng.choice([0, 1, 2, 3]),
            cross_scale=rng.uniform(0.85, 1.22),
            head_scale=rng.uniform(0.88, 1.12),
            base_scale=rng.uniform(0.92, 1.08),
            shading=True,
        )

    # family == 5: Pure minimal / ultra-clean modern silhouettes (minimal interior lines).
    w_fill = rng.choice(["#ffffff", "#f5f5f2", "#eef2f5"])
    b_fill = rng.choice(["#202226", "#2b2b2b", "#181c24", "#332e2a"])
    return PieceStyle(
        name=f"proc_minimal_{idx:02d}",
        white_fill=w_fill,
        white_stroke=rng.choice(["#404040", "#6c6c6c", "#222222"]),
        white_detail=rng.choice(["#555555", "#7a7a7a", "#303030"]),
        black_fill=b_fill,
        black_stroke=b_fill,
        black_detail=rng.choice(["#ffffff", "#cfcfcf", "#9a9a9a"]),
        stroke_w=rng.uniform(1.2, 2.6),
        detail_w=rng.uniform(1.6, 2.8),
        white_halo="#e8e8e8" if rng.random() < 0.25 else None,
        has_inner_lines_black=rng.random() < 0.30,
        has_inner_lines_white=rng.random() < 0.40,
        bishop_mark=rng.choice(["slit_r", "slit_l", "cross", "none"]),
        queen_points=rng.choice([3, 5]),
        queen_balls=rng.random() < 0.55,
        king_style=rng.choice(["flat_crown", "lobes", "arched"]),
        knight_style=rng.choice([0, 1, 2, 3]),
        cross_scale=rng.uniform(0.88, 1.25),
        head_scale=rng.uniform(0.86, 1.15),
        base_scale=rng.uniform(0.90, 1.10),
        shading=rng.random() < 0.35,
    )


def _svg_wrap(body: str, style: PieceStyle, is_white: bool) -> str:
    defs = ""
    if style.shading:
        if is_white:
            defs = (
                '<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="0.2">'
                f'<stop offset="0%" stop-color="{style.white_fill}"/>'
                f'<stop offset="72%" stop-color="{style.white_fill}"/>'
                '<stop offset="100%" stop-color="#c8c4bc" stop-opacity="0.95"/>'
                "</linearGradient></defs>"
            )
        else:
            defs = (
                '<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="0.2">'
                '<stop offset="0%" stop-color="#5a5a5a" stop-opacity="0.9"/>'
                f'<stop offset="32%" stop-color="{style.black_fill}"/>'
                f'<stop offset="100%" stop-color="{style.black_fill}"/>'
                "</linearGradient></defs>"
            )
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">{defs}{body}</svg>'


def _render_piece_svg(piece: str, style: PieceStyle, is_white: bool) -> str:
    fill = "url(#g)" if style.shading else (style.white_fill if is_white else style.black_fill)
    stroke = style.white_stroke if is_white else style.black_stroke
    detail = style.white_detail if is_white else style.black_detail
    sw = style.stroke_w
    dw = style.detail_w
    show_det = style.has_inner_lines_white if is_white else style.has_inner_lines_black
    bs = style.base_scale
    hs = style.head_scale
    cs = style.cross_scale

    # Helper to optionally paint a white outer halo behind black pieces.
    def halo_wrap(shape_svg: str) -> str:
        if not is_white and style.white_halo:
            halo = shape_svg.replace(f'fill="{fill}"', 'fill="none"').replace(
                f'stroke="{stroke}"', f'stroke="{style.white_halo}"'
            ).replace(f'stroke-width="{sw:.2f}"', f'stroke-width="{sw + 3.4:.2f}"')
            return halo + shape_svg
        return shape_svg

    bx0 = 50.0 - 24.0 * bs
    bx1 = 50.0 + 24.0 * bs

    if piece == "P":
        r = 11.5 * hs
        cy = 30.0
        neck_w = 11.5 * hs
        collar_y = cy + r + 2.0
        shape = (
            f'<path d="M{bx0:.1f} 86 L{bx0 + 3:.1f} 77 C{bx0 + 8:.1f} 69 41 61 42 46'
            f' L{50 - neck_w:.1f} {collar_y:.1f} C{50 - neck_w:.1f} {collar_y - 4:.1f} '
            f'{50 + neck_w:.1f} {collar_y - 4:.1f} {50 + neck_w:.1f} {collar_y:.1f}'
            f' L58 46 C59 61 {bx1 - 8:.1f} 69 {bx1 - 3:.1f} 77 L{bx1:.1f} 86 Z"'
            f' fill="{fill}" stroke="{stroke}" stroke-width="{sw:.2f}" stroke-linejoin="round"/>'
            f'<circle cx="50" cy="{cy:.1f}" r="{r:.1f}" fill="{fill}" stroke="{stroke}" stroke-width="{sw:.2f}"/>'
        )
        det = ""
        if show_det:
            det = f'<line x1="{bx0 + 5:.1f}" y1="78" x2="{bx1 - 5:.1f}" y2="78" stroke="{detail}" stroke-width="{dw:.2f}" stroke-linecap="round"/>'
        return _svg_wrap(halo_wrap(shape) + det, style, is_white)

    if piece == "R":
        top_w = 24.0 * hs
        tx0, tx1 = 50.0 - top_w, 50.0 + top_w
        gap = top_w * 0.28
        merlon = (2 * top_w - 2 * gap) / 3.0
        m1 = tx0 + merlon
        m2 = m1 + gap
        m3 = m2 + merlon
        m4 = m3 + gap
        shaft_w = 15.5 * bs
        sx0, sx1 = 50.0 - shaft_w, 50.0 + shaft_w
        shape = (
            f'<path d="M{tx0:.1f} 19 L{m1:.1f} 19 L{m1:.1f} 29 L{m2:.1f} 29 L{m2:.1f} 19'
            f' L{m3:.1f} 19 L{m3:.1f} 29 L{m4:.1f} 29 L{m4:.1f} 19 L{tx1:.1f} 19'
            f' L{tx1:.1f} 37 L{sx1:.1f} 44 L{sx1 + 2:.1f} 69 L{bx1:.1f} 77 L{bx1:.1f} 86'
            f' L{bx0:.1f} 86 L{bx0:.1f} 77 L{sx0 - 2:.1f} 69 L{sx0:.1f} 44 L{tx0:.1f} 37 Z"'
            f' fill="{fill}" stroke="{stroke}" stroke-width="{sw:.2f}" stroke-linejoin="round"/>'
        )
        det = ""
        if show_det:
            det = (
                f'<line x1="{tx0 + 2:.1f}" y1="37" x2="{tx1 - 2:.1f}" y2="37" stroke="{detail}" stroke-width="{dw:.2f}"/>'
                f'<line x1="{sx0 + 1:.1f}" y1="44" x2="{sx1 - 1:.1f}" y2="44" stroke="{detail}" stroke-width="{dw:.2f}"/>'
                f'<line x1="{sx0:.1f}" y1="69" x2="{sx1:.1f}" y2="69" stroke="{detail}" stroke-width="{dw:.2f}"/>'
                f'<line x1="{bx0 + 3:.1f}" y1="77" x2="{bx1 - 3:.1f}" y2="77" stroke="{detail}" stroke-width="{dw:.2f}"/>'
            )
        return _svg_wrap(halo_wrap(shape) + det, style, is_white)

    if piece == "N":
        if style.knight_style == 0:
            # Smooth modern curved stallion (Neo / Chess.com-like silhouette).
            d = (
                f"M{bx0 + 2:.1f} 86 L{bx0 + 4:.1f} 76 C33 65 39 58 43 52"
                f" C36 53 28 57 23 53 C19 49 21 43 26 37 L35 26 L38 16 L46 21"
                f" C61 20 75 31 77 52 C78 64 75 74 75 76 L{bx1 - 1:.1f} 86 Z"
            )
            eye = (36, 33)
            mane = "M53 27 C64 34 68 48 66 68"
        elif style.knight_style == 1:
            # Angular geometric Alpha-style knight.
            d = (
                f"M{bx0 + 1:.1f} 86 L{bx0 + 3:.1f} 75 L38 62 L42 50 L25 54 L20 46"
                f" L31 28 L39 17 L48 22 L62 24 L74 39 L76 62 L{bx1 - 2:.1f} 75 L{bx1:.1f} 86 Z"
            )
            eye = (39, 32)
            mane = "M55 28 L66 44 L67 65"
        elif style.knight_style == 2:
            # Classic Staunton high-crested arched horse.
            d = (
                f"M{bx0 + 2:.1f} 86 L{bx0 + 5:.1f} 75 C36 66 44 59 46 50"
                f" C39 50 32 54 27 57 C21 57 19 50 23 43 C27 36 33 30 37 24"
                f" L36 15 L45 20 C50 17 57 19 63 24 C73 32 78 48 76 68 L{bx1 - 2:.1f} 76 L{bx1:.1f} 86 Z"
            )
            eye = (37, 35)
            mane = "M50 25 C63 31 69 47 67 68"
        else:
            # Compact stout book-diagram knight.
            d = (
                f"M{bx0 + 3:.1f} 86 L{bx0 + 4:.1f} 77 C33 68 38 60 44 54"
                f" L30 57 C24 55 22 48 27 41 L37 27 L42 18 L51 22"
                f" C64 24 73 36 74 56 L72 76 L{bx1 - 2:.1f} 86 Z"
            )
            eye = (40, 34)
            mane = "M55 29 C63 37 65 50 64 66"

        shape = f'<path d="{d}" fill="{fill}" stroke="{stroke}" stroke-width="{sw:.2f}" stroke-linejoin="round"/>'
        det = ""
        if show_det:
            det = (
                f'<circle cx="{eye[0]}" cy="{eye[1]}" r="2.7" fill="{detail}"/>'
                f'<path d="{mane}" fill="none" stroke="{detail}" stroke-width="{dw:.2f}" stroke-linecap="round"/>'
                f'<line x1="{bx0 + 5:.1f}" y1="77" x2="{bx1 - 5:.1f}" y2="77" stroke="{detail}" stroke-width="{dw:.2f}"/>'
            )
        return _svg_wrap(halo_wrap(shape) + det, style, is_white)

    if piece == "B":
        finial_r = 5.2 * hs
        finial_y = 17.5
        mw = 18.5 * hs  # mitre half-width
        shape = (
            f'<circle cx="50" cy="{finial_y:.1f}" r="{finial_r:.1f}" fill="{fill}" stroke="{stroke}" stroke-width="{sw:.2f}"/>'
            f'<path d="M50 {finial_y + finial_r:.1f}'
            f' C{50 + mw * 1.15:.1f} 31 {50 + mw:.1f} 52 {50 + mw * 0.60:.1f} 64'
            f' L{bx1 - 4:.1f} 76 L{bx1:.1f} 86 L{bx0:.1f} 86 L{bx0 + 4:.1f} 76'
            f' L{50 - mw * 0.60:.1f} 64'
            f' C{50 - mw:.1f} 52 {50 - mw * 1.15:.1f} 31 50 {finial_y + finial_r:.1f} Z"'
            f' fill="{fill}" stroke="{stroke}" stroke-width="{sw:.2f}" stroke-linejoin="round"/>'
        )
        det_parts = []
        if style.bishop_mark == "cross":
            arm = 6.2 * hs
            det_parts.append(
                f'<line x1="{50 - arm:.1f}" y1="45" x2="{50 + arm:.1f}" y2="45" stroke="{detail}" stroke-width="{dw + 0.5:.2f}" stroke-linecap="round"/>'
            )
            det_parts.append(
                f'<line x1="50" y1="{45 - arm:.1f}" x2="50" y2="{45 + arm:.1f}" stroke="{detail}" stroke-width="{dw + 0.5:.2f}" stroke-linecap="round"/>'
            )
        elif style.bishop_mark == "slit_r":
            det_parts.append(
                f'<line x1="50" y1="47" x2="{50 + mw * 0.72:.1f}" y2="35" stroke="{detail}" stroke-width="{dw + 0.9:.2f}" stroke-linecap="round"/>'
            )
        elif style.bishop_mark == "slit_l":
            det_parts.append(
                f'<line x1="50" y1="47" x2="{50 - mw * 0.72:.1f}" y2="35" stroke="{detail}" stroke-width="{dw + 0.9:.2f}" stroke-linecap="round"/>'
            )
        if show_det:
            det_parts.append(
                f'<line x1="{50 - mw * 0.58:.1f}" y1="64" x2="{50 + mw * 0.58:.1f}" y2="64" stroke="{detail}" stroke-width="{dw:.2f}"/>'
            )
            det_parts.append(
                f'<line x1="{bx0 + 4:.1f}" y1="77" x2="{bx1 - 4:.1f}" y2="77" stroke="{detail}" stroke-width="{dw:.2f}"/>'
            )
        return _svg_wrap(halo_wrap(shape) + "".join(det_parts), style, is_white)

    if piece == "Q":
        # 3-, 4-, or 5-point crown.
        if style.queen_points == 3:
            tips = [(20.0, 30.0), (50.0, 19.0), (80.0, 30.0)]
            valleys = [(36.0, 50.0), (64.0, 50.0)]
        elif style.queen_points == 4:
            tips = [(18.0, 31.0), (39.0, 21.0), (61.0, 21.0), (82.0, 31.0)]
            valleys = [(30.0, 50.0), (50.0, 48.0), (70.0, 50.0)]
        else:
            tips = [(17.0, 33.0), (33.0, 23.0), (50.0, 19.0), (67.0, 23.0), (83.0, 33.0)]
            valleys = [(28.0, 51.0), (42.0, 48.0), (58.0, 48.0), (72.0, 51.0)]

        pts = [f"M{bx0 + 3:.1f} 86", f"L{bx0 + 5:.1f} 75", "L30 65", f"L{tips[0][0]:.1f} {tips[0][1] + 5:.1f}"]
        for i in range(len(valleys)):
            pts.append(f"L{valleys[i][0]:.1f} {valleys[i][1]:.1f}")
            pts.append(f"L{tips[i + 1][0]:.1f} {tips[i + 1][1] + 5:.1f}")
        pts.extend(["L70 65", f"L{bx1 - 5:.1f} 75", f"L{bx1 - 3:.1f} 86", "Z"])

        balls = ""
        if style.queen_balls:
            br = 4.3 * hs
            balls = "".join(
                f'<circle cx="{tx:.1f}" cy="{ty:.1f}" r="{br:.1f}" fill="{fill}" stroke="{stroke}" stroke-width="{sw * 0.85:.2f}"/>'
                for tx, ty in tips
            )
        shape = (
            balls
            + f'<path d="{" ".join(pts)}" fill="{fill}" stroke="{stroke}" stroke-width="{sw:.2f}" stroke-linejoin="round"/>'
        )
        det = ""
        if show_det:
            det = (
                f'<line x1="31" y1="66" x2="69" y2="66" stroke="{detail}" stroke-width="{dw:.2f}"/>'
                f'<line x1="{bx0 + 5:.1f}" y1="76" x2="{bx1 - 5:.1f}" y2="76" stroke="{detail}" stroke-width="{dw:.2f}"/>'
            )
        return _svg_wrap(halo_wrap(shape) + det, style, is_white)

    # King ("K"): 4 distinct crown structures + varied top cross.
    cw = 4.2 * cs
    ch_top = 11.0
    ch_mid = 19.0
    ch_bot = 33.5
    c_arm = 11.0 * cs
    cross = (
        f'<path d="M{50 - cw:.1f} {ch_top:.1f} L{50 + cw:.1f} {ch_top:.1f}'
        f' L{50 + cw:.1f} {ch_mid - cw * 0.8:.1f} L{50 + c_arm:.1f} {ch_mid - cw * 0.8:.1f}'
        f' L{50 + c_arm:.1f} {ch_mid + cw * 0.9:.1f} L{50 + cw:.1f} {ch_mid + cw * 0.9:.1f}'
        f' L{50 + cw:.1f} {ch_bot:.1f} L{50 - cw:.1f} {ch_bot:.1f}'
        f' L{50 - cw:.1f} {ch_mid + cw * 0.9:.1f} L{50 - c_arm:.1f} {ch_mid + cw * 0.9:.1f}'
        f' L{50 - c_arm:.1f} {ch_mid - cw * 0.8:.1f} L{50 - cw:.1f} {ch_mid - cw * 0.8:.1f} Z"'
        f' fill="{fill}" stroke="{stroke}" stroke-width="{sw * 0.85:.2f}" stroke-linejoin="round"/>'
    )

    if style.king_style == "lobes":
        # Classic Staunton dual-lobe heart crown.
        body_d = (
            f"M50 38 C40 30 22 36 22 52 C22 61 28 67 33 72 L{bx0 + 3:.1f} 78 L{bx0 + 3:.1f} 86"
            f" L{bx1 - 3:.1f} 86 L{bx1 - 3:.1f} 78 L67 72 C72 67 78 61 78 52 C78 36 60 30 50 38 Z"
        )
    elif style.king_style == "flat_crown":
        # Modern Neo-style broad trapezoidal/rounded crown.
        body_d = (
            f"M31 35 C42 32 58 32 69 35 C78 39 80 51 74 63 L68 72 L{bx1 - 2:.1f} 80 L{bx1 - 2:.1f} 86"
            f" L{bx0 + 2:.1f} 86 L{bx0 + 2:.1f} 80 L32 72 L26 63 C20 51 22 39 31 35 Z"
        )
    elif style.king_style == "chalice":
        # Wide flared chalice crown with central peak.
        body_d = (
            f"M50 33 C59 34 73 39 76 50 C78 59 72 66 67 71 L{bx1 - 2:.1f} 79 L{bx1 - 2:.1f} 86"
            f" L{bx0 + 2:.1f} 86 L{bx0 + 2:.1f} 79 L33 71 C28 66 22 59 24 50 C27 39 41 34 50 33 Z"
        )
    else:
        # Tall arched Eastern-European / book-diagram crown.
        body_d = (
            f"M50 32 C66 32 75 43 74 56 L67 71 L{bx1 - 3:.1f} 78 L{bx1 - 3:.1f} 86"
            f" L{bx0 + 3:.1f} 86 L{bx0 + 3:.1f} 78 L33 71 L26 56 C25 43 34 32 50 32 Z"
        )

    shape = cross + f'<path d="{body_d}" fill="{fill}" stroke="{stroke}" stroke-width="{sw:.2f}" stroke-linejoin="round"/>'
    det = ""
    if show_det:
        det = (
            f'<line x1="50" y1="39" x2="50" y2="66" stroke="{detail}" stroke-width="{dw:.2f}" stroke-linecap="round"/>'
            f'<line x1="33" y1="71" x2="67" y2="71" stroke="{detail}" stroke-width="{dw:.2f}"/>'
            f'<line x1="{bx0 + 5:.1f}" y1="79" x2="{bx1 - 5:.1f}" y2="79" stroke="{detail}" stroke-width="{dw:.2f}"/>'
        )
    return _svg_wrap(halo_wrap(shape) + det, style, is_white)


def build_procedural_piece_sets(
    num_sets: int = 24,
    sprite_size: int = 96,
    seed: int = 20261219,
) -> list[tuple[str, dict[str, Image.Image], float]]:
    """Render `num_sets` diverse procedural chess piece sets into RGBA sprites."""
    rng = random.Random(seed)
    out: list[tuple[str, dict[str, Image.Image], float]] = []
    for idx in range(num_sets):
        style = sample_procedural_style(rng, idx)
        smap: dict[str, Image.Image] = {}
        for piece in "PNBRQK":
            w_svg = _render_piece_svg(piece, style, is_white=True)
            b_svg = _render_piece_svg(piece, style, is_white=False)
            smap[f"w{piece}"] = Image.open(
                io.BytesIO(resvg_py.svg_to_bytes(svg_string=w_svg, width=sprite_size, height=sprite_size, dpi=96.0))
            ).convert("RGBA")
            smap[f"b{piece}"] = Image.open(
                io.BytesIO(resvg_py.svg_to_bytes(svg_string=b_svg, width=sprite_size, height=sprite_size, dpi=96.0))
            ).convert("RGBA")
        # Give balanced weight across the procedural style pool so ~35-40% of training samples
        # come from parametric procedural styles and ~60-65% from bundled SVG sets + style transforms.
        out.append((style.name, smap, 0.75))
    return out
