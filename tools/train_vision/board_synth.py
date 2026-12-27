"""Whole boards for training: 64 tiles that share one piece set, one board, and one kind of damage.

`synth.py` draws each tile with a set and colours of its own, which is right for a network that looks at
one square. To compare squares with each other, they have to come from the same board, as here. Drawing
the board in one piece is also about five times faster per tile.
"""

from __future__ import annotations

import io
import math
import random

import numpy as np
from PIL import Image, ImageDraw, ImageEnhance, ImageFilter

from synth import AssetBank, _draw_hatched_square, _random_board_palette, _tint_piece_rgba

TILE = 48
CODES = ["", "wP", "wN", "wB", "wR", "wQ", "wK", "bP", "bN", "bB", "bR", "bQ", "bK"]
MARKS = [(205, 210, 106), (246, 246, 105), (186, 202, 43), (100, 175, 235), (245, 165, 66), (130, 195, 110),
         (228, 86, 70), (145, 95, 205), (70, 190, 160)]
ARROWS = [(21, 120, 27), (60, 155, 60), (30, 115, 200), (225, 145, 20), (185, 45, 45), (105, 190, 215), (250, 215, 60)]


# --- Positions ------------------------------------------------------------------------------

def random_labels(rng: random.Random) -> np.ndarray:
    """Pieces in numbers as in real games, but on random squares: only the numbers matter here.

    One board in five has more queens, rooks, or minor pieces than at the start, so that the network
    does not learn to doubt a second queen that is easy to see.
    """
    labels = np.zeros(64, np.uint8)
    phase = rng.random()  # From an endgame to the start of a game.
    ranks = {square: square // 8 for square in range(64)}
    free = list(range(64))
    rng.shuffle(free)

    def place(kind: int) -> None:
        for i, square in enumerate(free):
            if kind not in (1, 7) or 0 < ranks[square] < 7:
                labels[square] = kind
                del free[i]
                return

    extra = rng.random()
    for side in (0, 6):
        place(side + 6)
        for kind, most in ((5, 1), (4, 2), (3, 2), (2, 2)):
            for _ in range(sum(rng.random() < 0.15 + 0.85 * phase for _ in range(most))):
                place(side + kind)
        pawns = sum(rng.random() < 0.25 + 0.7 * phase for _ in range(8))
        if extra < 0.2 and rng.random() < 0.7:
            for _ in range(rng.choice([1, 1, 1, 2, 3])):
                place(side + rng.choice([5, 5, 5, 4, 3, 2]))
                pawns = min(pawns, 7) - 1 if pawns else 0
        for _ in range(pawns):
            place(side + 1)
    return labels


# --- Pictures -------------------------------------------------------------------------------

def _board(bank: AssetBank, rng: random.Random, sq: int, printed: bool) -> tuple[Image.Image, tuple, tuple]:
    side = 8 * sq
    kind = rng.random()
    if printed:
        paper = rng.randint(228, 255)
        warm = rng.randint(0, 16) if rng.random() < 0.4 else 0
        light = (paper, paper - warm // 2, paper - warm)
        ink = rng.randint(40, 185)
        tile = np.empty((sq, sq, 3), np.uint8)
        if rng.random() < 0.65:
            spacing = rng.randint(max(3, sq // 12), max(4, sq // 5))
            _draw_hatched_square(tile, 0, 0, sq, sq, light, (ink,) * 3, rng.choice(["diag_pos", "diag_neg", "cross", "stipple"]), spacing,
                                 1 if spacing <= 5 else rng.choice([1, 2]))
            dark = (ink,) * 3
        else:
            grey = rng.randint(150, 222)
            dark = (grey, grey, grey)
            tile[:] = dark
    elif bank.textured_boards and kind < 0.3:
        board = rng.choice(bank.textured_boards).image.resize((side, side), Image.Resampling.BILINEAR)
        pixels = np.asarray(board)
        return board, tuple(int(v) for v in pixels[:sq, :sq].mean((0, 1))), tuple(int(v) for v in pixels[:sq, sq : 2 * sq].mean((0, 1)))
    else:
        light, dark = rng.choice(bank.flat_palettes) if kind < 0.7 else _random_board_palette(rng)
        shift = rng.randint(-12, 12)
        light, dark = (tuple(max(0, min(255, c + shift)) for c in colour) for colour in (light, dark))
        tile = np.empty((sq, sq, 3), np.uint8)
        tile[:] = dark
    pixels = np.empty((side, side, 3), np.uint8)
    pixels[:] = light
    for row in range(8):
        for col in range(8):
            if (row + col) % 2:
                pixels[row * sq : (row + 1) * sq, col * sq : (col + 1) * sq] = tile
    if printed and rng.random() < 0.3:
        pixels[::sq] = pixels[:, ::sq] = rng.randint(40, 150)
    return Image.fromarray(pixels), light, dark


def _sprites(bank: AssetBank, rng: random.Random, name: str, sq: int, printed: bool) -> list[Image.Image | None]:
    """The twelve pieces as they look on this board."""
    scale, stretch = rng.uniform(0.78, 1.04), math.sqrt(rng.uniform(0.92, 1.08))
    width, height = max(10, round(sq * scale * stretch)), max(10, round(sq * scale / stretch))
    mirrored = rng.random() < 0.3
    tinted = rng.random() < 0.55 and not printed and not name.startswith("var_")
    shadow = 0 if printed or rng.random() > 0.15 else rng.uniform(0.18, 0.38)
    glass = rng.uniform(0.72, 0.92) if rng.random() < 0.05 else 1.0
    seeds = {"w": rng.random(), "b": rng.random()}
    result: list[Image.Image | None] = [None]
    for code in CODES[1:]:
        piece = bank.sprites[name][code]
        if tinted:  # The same colours for all pieces of a side.
            piece = _tint_piece_rgba(piece, code[0] == "w", random.Random(seeds[code[0]]))
        if mirrored:
            piece = piece.transpose(Image.Transpose.FLIP_LEFT_RIGHT)
        piece = piece.resize((width, height), Image.Resampling.BOX if width < 48 else Image.Resampling.BILINEAR)
        if glass < 1:
            piece.putalpha(piece.getchannel("A").point(lambda a: int(a * glass)))
        if shadow:
            step = max(1, round(sq * 0.04))
            under = Image.new("RGBA", (width + step, height + step))
            dark = Image.new("RGBA", (width, height))
            dark.putalpha(piece.getchannel("A").point(lambda a: int(a * shadow)))
            under.paste(dark, (step, step))
            under = under.filter(ImageFilter.GaussianBlur(max(0.8, sq * 0.03)))
            under.alpha_composite(piece)
            piece = under
        result.append(piece)
    return result


def _marks(picture: Image.Image, rng: random.Random, sq: int, printed: bool) -> None:
    """Colours of squares, below the pieces."""
    squares = []
    if not printed and rng.random() < 0.6:
        colour, part = rng.choice(MARKS[:6]), rng.uniform(0.3, 0.65)
        squares += [(square, colour, part) for square in rng.sample(range(64), 2)]
    if rng.random() < 0.15:
        squares += [(square, rng.choice(MARKS), rng.uniform(0.3, 0.8)) for square in rng.sample(range(64), rng.randint(1, 6))]
    for square, colour, part in squares:
        x, y = square % 8 * sq, square // 8 * sq
        region = picture.crop((x, y, x + sq, y + sq))
        picture.paste(Image.blend(region, Image.new("RGB", (sq, sq), colour), part), (x, y))


def _coordinates(picture: Image.Image, bank: AssetBank, rng: random.Random, sq: int, light: tuple, dark: tuple) -> None:
    draw, font = ImageDraw.Draw(picture), bank.get_font(rng, max(7, round(sq * rng.uniform(0.15, 0.26))))
    pad, right, turned = max(1, round(sq * 0.05)), rng.random() < 0.5, rng.random() < 0.5
    for i in range(8):
        file, rank = "abcdefgh"[7 - i if turned else i], str(i + 1 if turned else 8 - i)
        x = (i + 1) * sq - pad if right else i * sq + pad
        draw.text((x, 8 * sq - pad), file, fill=dark if i % 2 else light, font=font, anchor="rb" if right else "lb")
        draw.text((pad, i * sq + pad), rank, fill=light if i % 2 else dark, font=font, anchor="lt")


def _drawings(picture: Image.Image, bank: AssetBank, rng: random.Random, sq: int, labels: np.ndarray) -> None:
    """Arrows, circles, dots of legal moves, and badges, above the pieces."""
    arrows, circles, dots, badge = rng.random() < 0.3, rng.random() < 0.12, rng.random() < 0.12, rng.random() < 0.1
    if not (arrows or circles or dots or badge):
        return
    layer = Image.new("RGBA", picture.size)
    draw = ImageDraw.Draw(layer)

    def middle(square: int) -> tuple[float, float]:
        return (square % 8 + 0.5) * sq, (square // 8 + 0.5) * sq

    if dots:
        colour = (*rng.choice([(30, 50, 30), (0, 0, 0), (50, 120, 60)]), rng.randint(45, 115))
        for square in rng.sample(range(64), rng.randint(1, 10)):
            (x, y), r = middle(square), sq * (0.44 if labels[square] else 0.15)
            if labels[square]:
                draw.ellipse((x - r, y - r, x + r, y + r), outline=colour, width=max(2, round(sq * 0.08)))
            else:
                draw.ellipse((x - r, y - r, x + r, y + r), fill=colour)
    if circles:
        for square in rng.sample(range(64), rng.randint(1, 3)):
            (x, y), r = middle(square), sq * rng.uniform(0.41, 0.48)
            draw.ellipse((x - r, y - r, x + r, y + r), outline=(*rng.choice(ARROWS), rng.randint(150, 230)), width=max(2, round(sq * 0.08)))
    for _ in range(rng.randint(1, 5) if arrows else 0):
        colour = (*rng.choice(ARROWS), rng.randint(115, 225))
        start, end = rng.sample(range(64), 2)
        (x0, y0), (x1, y1) = middle(start), middle(end)
        length = math.hypot(x1 - x0, y1 - y0)
        ux, uy, w, head = (x1 - x0) / length, (y1 - y0) / length, sq * rng.uniform(0.05, 0.12), sq * rng.uniform(0.3, 0.45)
        bx, by, h = x1 - ux * head, y1 - uy * head, w * rng.uniform(1.8, 2.6)
        if rng.random() < 0.8:
            draw.polygon([(x0 - uy * w, y0 + ux * w), (bx - uy * w, by + ux * w), (bx - uy * h, by + ux * h), (x1, y1),
                          (bx + uy * h, by - ux * h), (bx + uy * w, by - ux * w), (x0 + uy * w, y0 - ux * w)], fill=colour)
        else:  # As in Nibbler: a line that ends in a disc with a number.
            r = sq * rng.uniform(0.18, 0.28)
            draw.line((x0, y0, x1, y1), fill=colour, width=max(2, round(2 * w)))
            draw.ellipse((x1 - r, y1 - r, x1 + r, y1 + r), fill=colour)
            draw.text((x1, y1), rng.choice(["54", "+0.4", "68", "M3"]), fill=(255, 255, 255, 235), font=bank.get_font(rng, round(sq * 0.2)), anchor="mm")
    if badge:
        square, r = rng.randrange(64), sq * rng.uniform(0.14, 0.21)
        x, y = (square % 8 + 1) * sq - r * 0.6, square // 8 * sq + r * 0.6
        draw.ellipse((x - r, y - r, x + r, y + r), fill=(*rng.choice([(38, 194, 163), (129, 182, 76), (247, 198, 49), (230, 145, 44), (202, 52, 49)]), 245))
        draw.text((x, y), rng.choice(["!!", "!", "?", "??"]), fill="white", font=bank.get_font(rng, max(7, round(r * 1.2))), anchor="mm")
    picture.paste(layer, (0, 0), layer)


def _player(picture: Image.Image, rng: random.Random, sq: int) -> None:
    """What a video player or another window puts over a board: round buttons and see-through pictures.

    The squares keep their classes, so that a button on an empty square is no piece.
    """
    buttons, ghost = rng.random() < 0.14, rng.random() < 0.08
    if not (buttons or ghost):
        return
    side = picture.width
    layer = Image.new("RGBA", picture.size)
    draw = ImageDraw.Draw(layer)
    if ghost:  # Patches of other colours, as from a face or a flash of light.
        colour = tuple(rng.randint(0, 255) for _ in range(3))
        x, y, wide, high = rng.uniform(0, side), rng.uniform(0, side), rng.uniform(0.7, 2) * sq, rng.uniform(0.7, 2.5) * sq
        for _ in range(rng.randint(2, 6)):
            shade = tuple(max(0, min(255, c + rng.randint(-60, 60))) for c in colour)
            cx, cy, rx, ry = x + rng.uniform(-0.7, 0.7) * wide, y + rng.uniform(-0.7, 0.7) * high, rng.uniform(0.3, 1) * wide, rng.uniform(0.3, 1) * high
            draw.ellipse((cx - rx, cy - ry, cx + rx, cy + ry), fill=(*shade, rng.randint(45, 120)))
        layer = layer.filter(ImageFilter.GaussianBlur(sq * rng.uniform(0.03, 0.4)))
        draw = ImageDraw.Draw(layer)
    if buttons:  # In a row at an edge or anywhere, with a sign in the middle.
        r, dark = sq * rng.uniform(0.2, 0.42), rng.random() < 0.8
        fill = (*((rng.randint(0, 60),) * 3 if dark else (rng.randint(200, 255),) * 3), rng.randint(90, 235))
        sign = (255, 255, 255, 240) if dark else (20, 20, 20, 240)
        y = rng.choice([rng.uniform(0.3, 0.8) * sq, side - rng.uniform(0.3, 0.8) * sq, rng.uniform(0, side)])
        for x in rng.sample([0.5 * sq, 1.4 * sq, side / 2, side - 1.4 * sq, side - 0.5 * sq, rng.uniform(0, side)], rng.randint(1, 4)):
            draw.ellipse((x - r, y - r, x + r, y + r), fill=fill)
            kind, a, w = rng.choice(["pause", "play", "dots", "cross", "plus", "menu"]), r * 0.42, max(1, round(r * 0.18))
            if kind == "pause":
                for dx in (-0.6, 0.6):
                    draw.line((x + dx * a, y - a, x + dx * a, y + a), fill=sign, width=max(1, 2 * w))
            elif kind == "play":
                draw.polygon([(x - a * 0.7, y - a), (x + a, y), (x - a * 0.7, y + a)], fill=sign)
            elif kind == "dots":
                turned = rng.random() < 0.3
                for k in (-1, 0, 1):
                    cx, cy = (x + k * a, y) if turned else (x, y + k * a)
                    draw.ellipse((cx - w, cy - w, cx + w, cy + w), fill=sign)
            elif kind == "menu":
                for k in (-1, 0, 1):
                    draw.line((x - a, y + k * a * 0.8, x + a, y + k * a * 0.8), fill=sign, width=w)
            else:
                lines = [(-a, -a, a, a), (-a, a, a, -a)] if kind == "cross" else [(-a, 0, a, 0), (0, -a, 0, a)]
                for x0, y0, x1, y1 in lines:
                    draw.line((x + x0, y + y0, x + x1, y + y1), fill=sign, width=w)
    picture.paste(layer, (0, 0), layer)


def _damage(picture: Image.Image, rng: random.Random, sq: int) -> Image.Image:
    """Blur, colours, noise, and compression of the whole picture."""
    kind = rng.random()
    if kind < 0.25:
        picture = picture.filter(ImageFilter.GaussianBlur(sq * rng.uniform(0.008, 0.035)))
    elif kind < 0.32:
        picture = picture.filter(ImageFilter.UnsharpMask(1.0, rng.randint(60, 140), 2))
    if rng.random() < 0.5:
        picture = ImageEnhance.Contrast(picture).enhance(rng.uniform(0.76, 1.24))
    if rng.random() < 0.5:
        picture = ImageEnhance.Color(picture).enhance(0.0 if rng.random() < 0.15 else rng.uniform(0.6, 1.3))
    if rng.random() < 0.4:
        pixels = np.asarray(picture, np.float32) / 255
        pixels = pixels ** rng.uniform(0.78, 1.26) * [rng.uniform(0.9, 1.08), rng.uniform(0.93, 1.05), rng.uniform(0.84, 1.08)]
        if rng.random() < 0.4:  # Light from one side.
            height, width = pixels.shape[:2]
            angle = rng.uniform(0, 2 * math.pi)
            slope = np.linspace(-0.5, 0.5, width)[None] * math.cos(angle) + np.linspace(-0.5, 0.5, height)[:, None] * math.sin(angle)
            pixels = pixels * (1 + rng.uniform(0.1, 0.4) * slope)[..., None]
        if rng.random() < 0.5:
            noise = np.random.default_rng(rng.randrange(2**32)).standard_normal(pixels.shape, np.float32)
            pixels = pixels + noise * rng.uniform(0.005, 0.03)
        picture = Image.fromarray((np.clip(pixels, 0, 1) * 255).astype(np.uint8))
    if rng.random() < 0.4:
        data = io.BytesIO()
        picture.save(data, "JPEG", quality=rng.randint(26, 92), subsampling=rng.choice([0, 2]))
        picture = Image.open(data).convert("RGB")
    return picture


def draw_board(bank: AssetBank, rng: random.Random) -> tuple[np.ndarray, np.ndarray]:
    """The tiles (64, 48, 48, 3) of a board, as stage 1 would cut them out, and their classes."""
    kind = rng.random()
    sq = rng.randint(16, 26) if kind < 0.25 else rng.randint(27, 48) if kind < 0.75 else rng.randint(49, 76)
    side, margin = 8 * sq, sq // 2
    name = rng.choices(bank.set_names, weights=bank.weights, k=1)[0]
    printed = name.startswith("proc_book_") and rng.random() < 0.85 or name.endswith("__print") or rng.random() < 0.05
    labels = random_labels(rng)

    board, light, dark = _board(bank, rng, sq, printed)
    _marks(board, rng, sq, printed)
    if not printed and rng.random() < 0.45:
        _coordinates(board, bank, rng, sq, light, dark)
    sprites = _sprites(bank, rng, name, sq, printed)
    dx, dy = rng.uniform(-0.04, 0.04) * sq, rng.uniform(-0.05, 0.05) * sq
    for square in np.flatnonzero(labels):
        piece = sprites[labels[square]]
        assert piece is not None
        x = round((square % 8 + 0.5) * sq - piece.width / 2 + dx)
        y = round((square // 8 + 0.5) * sq - piece.height / 2 + dy)
        board.paste(piece, (x, y), piece)
    _drawings(board, bank, rng, sq, labels)
    if not printed:
        _player(board, rng, sq)

    around = rng.choice([light, dark, (255, 255, 255), (30, 30, 30), tuple(rng.randint(0, 255) for _ in range(3))])
    picture = Image.new("RGB", (side + 2 * margin,) * 2, around)
    picture.paste(board, (margin, margin))
    if rng.random() < 0.15:
        picture = picture.rotate(rng.uniform(-2.5, 2.5), Image.Resampling.BICUBIC, fillcolor=around)
    picture = _damage(picture, rng, sq)

    # The place of the board is never found exactly, and sometimes an edge is cut off.
    near = 0.05 * sq
    box = [margin + rng.uniform(-near, near), margin + rng.uniform(-near, near), margin + side + rng.uniform(-near, near), margin + side + rng.uniform(-near, near)]
    if rng.random() < 0.12:
        edge, cut = rng.randrange(4), rng.uniform(0.1, 0.4) * sq
        box[edge] += cut if edge < 2 else -cut
    whole = 8 * TILE
    shrunk = box[2] - box[0] > whole
    pixels = np.asarray(picture.resize((whole, whole), Image.Resampling.BOX if shrunk else Image.Resampling.BILINEAR, box=tuple(box)))
    return pixels.reshape(8, TILE, 8, TILE, 3).swapaxes(1, 2).reshape(64, TILE, TILE, 3), labels
