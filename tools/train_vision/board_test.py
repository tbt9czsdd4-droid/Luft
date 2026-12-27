# /// script
# requires-python = ">=3.11,<3.14"
# dependencies = ["pillow==13.0.0", "resvg-py==0.6.0"]
# ///
"""Measures the board recognition on complete boards, through the real Rust code.

Draws positions from real games (`test_positions.txt`) with the Lichess piece sets, adds real
screenshots if there are any, and starts `crates/vision/examples/score_boards.rs`. Needs no PyTorch:

    uv run tools/train_vision/board_test.py [--model FILE] [--final] [--draw-only]

The pictures depend only on this file, the piece sets, and the options, so two models see the same
ones. The versions above are fixed, because `resvg-py` 0.5 draws four of the sets a little
differently; the Python of the training has that version, so do not start this file with it.

The piece sets come from Lichess at a fixed commit, and those of the final group from a private
folder (`TEST_DATA.md`). They stay outside the repository, because some of them may only be used for
tests. Never train with the groups `choosing` and `final`.
"""

from __future__ import annotations

import argparse
import hashlib
import importlib.metadata
import io
import os
import random
import subprocess
import time
from concurrent.futures import ProcessPoolExecutor
from dataclasses import dataclass
from functools import lru_cache
from pathlib import Path

import resvg_py
from PIL import Image, ImageDraw, ImageFilter, ImageFont

REPO = Path(__file__).resolve().parents[2]
CACHE = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "luft-vision-test"
LILA = "https://github.com/lichess-org/lila.git"
LILA_COMMIT = "e24fdcc6624d369a38f9f40b3f36baaa9464a6e4"  # 2026-12-26
PICTURES = Path.home() / "Pictures"
FINAL_DATA = PICTURES / "luft-test-sets"  # Piece sets and screenshots, see `TEST_DATA.md`.

# Related designs are in the same group, so that choosing with one does not give away the other.
# Left out: `disguised` draws all pieces alike, and `mono` has only icons in one colour.
GROUPS = {
    "trained": "cburnett celtic chessnut fantasy firi kiwen-suwi letter merida mpchess pirouetti "
    "pixel rhosgfx shapes spatial",
    # Lichess sets that Luft does not have, but that are trained since M22.7 (CC BY 4.0).
    "planned": "papercut totoy",
    # For choosing between models. The second half was the final group until M22.8.
    "choosing": "alpha caliente california cardinal chess7 fresca gioco governor leipzig maestro "
    "minimal-warmth tatiana xkcd "
    "anarcandy chessboart companion cooke dubrovny horsey icpieces kosal monarchy "
    "reillycraig riohacha shahi-ivory-brown staunty",
    # Only with --final: measured once, when the work on the model is finished. From FINAL_DATA.
    "final": "alfonso berlin cases chessicons chessmonk east-west eyes freestaunton gnome-fancy "
    "gnome-simple kilfiger livius maya meridian pirat regular skak skulls smart xboard",
}
# Kinds of pictures, and how many of them for one with --boards 8.
SQUARES = range(64)
KINDS = {"normal": 3, "highlights": 1, "arrows": 1, "blur": 1, "tilt": 1, "tiny": 1, "cut off": 1,
         "print": 1, "incomplete": 1, "covered": 1}
COLOURS = [((240, 217, 181), (181, 136, 99)), ((238, 238, 210), (118, 150, 86)),
           ((222, 227, 230), (140, 162, 173)), ((234, 233, 210), (75, 115, 153)),
           ((230, 230, 232), (150, 152, 158)), ((243, 226, 232), (190, 120, 145)),
           ((205, 185, 150), (112, 84, 62)), ((160, 166, 176), (84, 92, 106))]
MARKS = [(255, 238, 60), (155, 199, 0), (100, 170, 240), (240, 90, 70), (70, 190, 160), (250, 165, 40)]


# --- Pieces ---------------------------------------------------------------------------------

def fetch_pieces(folder: Path) -> None:
    """Only the piece folder of the Lichess repository, about 6 MB."""
    def git(*args: str) -> str:
        return subprocess.run(["git", "-C", str(folder), *args], check=True, text=True,
                              stdout=subprocess.PIPE).stdout.strip()
    if (folder / "public/piece").is_dir() and git("rev-parse", "HEAD") == LILA_COMMIT:
        return
    print(f"Fetching the Lichess piece sets into {folder}")
    folder.mkdir(parents=True, exist_ok=True)
    git("init", "-q")
    if "origin" not in git("remote").split():
        git("remote", "add", "origin", LILA)
    git("config", "remote.origin.promisor", "true")
    git("config", "remote.origin.partialclonefilter", "blob:none")
    git("fetch", "-q", "--depth", "1", "--filter=blob:none", "origin", LILA_COMMIT)
    git("sparse-checkout", "set", "public/piece")
    git("checkout", "-q", "FETCH_HEAD")


@lru_cache(maxsize=256)
def sprite(folder: str, code: str, size: int) -> Image.Image:
    svg = Path(folder) / f"{code}.svg"
    if svg.is_file():
        data = resvg_py.svg_to_bytes(svg_path=str(svg), width=size, height=size, dpi=96.0)
        picture = Image.open(io.BytesIO(bytes(data))).convert("RGBA")
    else:
        png = svg.with_suffix(".png")
        picture = Image.open(png if png.is_file() else svg.with_suffix(".webp")).convert("RGBA")
    return picture if picture.size == (size, size) else picture.resize((size, size), Image.Resampling.LANCZOS)


# --- Pictures -------------------------------------------------------------------------------

@dataclass(frozen=True)
class Position:
    pieces: dict[int, str]  # Letters of a FEN by square: 0 is a1, 7 is h1, 63 is h8.
    last_move: tuple[int, int]
    board: str  # Pieces and side to move, as in a FEN.


@lru_cache(maxsize=1)
def positions() -> list[Position]:
    result = []
    for line in Path(__file__).with_name("test_positions.txt").read_text().splitlines():
        if line.startswith("#"):
            continue
        placement, turn, move = line.split()
        pieces, squares = {}, "".join("." * int(c) if c.isdigit() else c for c in placement if c != "/")
        for i, letter in enumerate(squares):
            if letter != ".":
                pieces[(7 - i // 8) * 8 + i % 8] = letter
        start, end = ("abcdefgh".index(move[i]) + 8 * (int(move[i + 1]) - 1) for i in (0, 2))
        result.append(Position(pieces, (start, end), f"{placement} {turn}"))
    return result


def font(size: float) -> ImageFont.ImageFont:
    return ImageFont.load_default(max(6, round(size)))


def blend(picture: Image.Image, box: tuple[int, int, int, int], colour: tuple[int, int, int], part: float) -> None:
    region = picture.crop(box)
    picture.paste(Image.blend(region, Image.new("RGB", region.size, colour), part), box)


def hatching(size: int) -> Image.Image:
    tile = Image.new("RGB", (size, size), "white")
    draw, step = ImageDraw.Draw(tile), max(3, size // 9)
    for x in range(-size, size, step):
        draw.line((x, size, x + size, 0), fill=(70, 70, 70))
    return tile


def draw_board(rng: random.Random, folder: str, position: Position, kind: str, size: int,
               white_below: bool) -> Image.Image:
    light, dark = rng.choice(COLOURS)
    picture = Image.new("RGB", (8 * size, 8 * size), light)
    draw = ImageDraw.Draw(picture, "RGBA")
    printed = kind == "print"
    hatched = hatching(size) if printed and rng.random() < 0.6 else None
    if printed:
        light, dark = (255, 255, 255), (208, 208, 208)

    def box(square: int) -> tuple[int, int, int, int]:
        rank, file = divmod(square, 8)
        col, row = (file, 7 - rank) if white_below else (7 - file, rank)
        return (col * size, row * size, (col + 1) * size, (row + 1) * size)

    def middle(square: int) -> tuple[float, float]:
        x0, y0, x1, y1 = box(square)
        return ((x0 + x1) / 2, (y0 + y1) / 2)

    for square in SQUARES:
        is_light = (square // 8 + square % 8) % 2 == 1
        if hatched and not is_light:
            picture.paste(hatched, box(square))
        else:
            x0, y0, x1, y1 = box(square)
            draw.rectangle((x0, y0, x1 - 1, y1 - 1), fill=light if is_light else dark)
    if not printed:
        colour = rng.choice(MARKS[:3])
        for square in position.last_move:
            blend(picture, box(square), colour, 0.45)
    if kind == "highlights":
        for square in rng.sample(SQUARES, rng.randint(1, 5)):
            blend(picture, box(square), rng.choice(MARKS), rng.uniform(0.4, 0.8))
    if not printed and rng.random() < 0.5:  # Coordinates inside the squares.
        for i in range(8):
            draw.text((i * size + size * 0.8, 7.75 * size), "abcdefgh"[i if white_below else 7 - i],
                      font=font(size * 0.2), fill=dark if i % 2 else light)
            draw.text((size * 0.04, i * size + size * 0.03), str(8 - i if white_below else i + 1),
                      font=font(size * 0.2), fill=light if i % 2 else dark)

    for square, letter in position.pieces.items():
        image = sprite(folder, ("w" if letter.isupper() else "b") + letter.upper(), size)
        picture.paste(image, box(square)[:2], image)

    if kind == "highlights":
        for square in rng.sample(SQUARES, rng.randint(0, 6)):  # Dots for legal moves.
            (x, y), r = middle(square), size * 0.15
            draw.ellipse((x - r, y - r, x + r, y + r), fill=(20, 20, 20, 60))
        if rng.random() < 0.5:  # The mark of a rated move.
            _, y, x, _ = box(position.last_move[1])
            r = size * 0.2
            x, y = min(x, 8 * size - r), max(y, r)
            draw.ellipse((x - r, y - r, x + r, y + r), fill=(30, 180, 160, 255))
            draw.text((x - r / 2, y - r), "!!", font=font(size * 0.3), fill="white")
    if kind == "arrows":
        layer = Image.new("RGBA", picture.size)
        shapes = ImageDraw.Draw(layer)
        for _ in range(rng.randint(1, 5)):
            colour = (*rng.choice(MARKS), rng.randint(130, 220))
            start, end = rng.sample(SQUARES, 2)
            (x0, y0), (x1, y1) = middle(start), middle(end)
            length = ((x1 - x0) ** 2 + (y1 - y0) ** 2) ** 0.5
            ux, uy, w, head = (x1 - x0) / length, (y1 - y0) / length, size * rng.uniform(0.06, 0.12), size * 0.38
            bx, by = x1 - ux * head, y1 - uy * head
            shapes.polygon([(x0 - uy * w, y0 + ux * w), (bx - uy * w, by + ux * w), (bx - uy * 2.4 * w, by + ux * 2.4 * w),
                            (x1, y1), (bx + uy * 2.4 * w, by - ux * 2.4 * w), (bx + uy * w, by - ux * w),
                            (x0 + uy * w, y0 - ux * w)], fill=colour)
        for square in rng.sample(SQUARES, rng.randint(0, 3)):
            x0, y0, x1, y1 = box(square)
            shapes.ellipse((x0 + 2, y0 + 2, x1 - 2, y1 - 2), outline=(*rng.choice(MARKS), 200), width=max(2, size // 14))
        picture.paste(layer, (0, 0), layer)
    if printed:
        picture = picture.convert("L").convert("RGB")
    return picture


def draw_page(rng: random.Random, board: Image.Image, printed: bool) -> tuple[Image.Image, tuple[int, int, int, int]]:
    """The board on a page with text and buttons beside it."""
    side = board.width
    margin = [rng.randint(16, 120) for _ in range(3)]
    panel = rng.randint(120, 420)
    width, height = margin[0] + side + panel, margin[1] + side + margin[2]
    paper = (255, 255, 255) if printed else rng.choice([(250, 250, 250), (237, 235, 233), (38, 36, 33), (22, 21, 18)])
    ink = (25, 25, 25) if sum(paper) > 380 else (190, 190, 190)
    page = Image.new("RGB", (width, height), paper)
    draw = ImageDraw.Draw(page)
    x, y = margin[0], margin[1]
    if not printed:
        soft = tuple((3 * p + i) // 4 for p, i in zip(paper, ink))
        draw.rectangle((0, 0, width, rng.randint(6, 14)), fill=soft)
        draw.rectangle((x + side + 14, y, width - 8, y + side // 2), fill=soft)
    line, text = y + 4, font(rng.randint(11, 17))
    while line < y + side - 20:
        words = " ".join(rng.choice(["Nf3", "e4", "Qxd5+", "12.", "White", "O-O", "is better", "Rad1", "0.42", "and"])
                         for _ in range(rng.randint(3, 9)))
        draw.text((x + side + 20, line), words, font=text, fill=ink)
        line += rng.randint(18, 30)
    if printed or rng.random() < 0.3:
        frame = rng.randint(1, 3)
        draw.rectangle((x - frame, y - frame, x + side + frame - 1, y + side + frame - 1), fill=(20, 20, 20))
    page.paste(board, (x, y))
    return page, (x, y, side, side)


def draw_picture(folder: str, kind: str, seed: str, target: str) -> tuple[str, str]:
    """Saves the picture and returns the place of the board and the board."""
    rng = random.Random(seed)
    position, white_below = rng.choice(positions()), rng.random() < 0.5
    size = rng.randint(16, 24) if kind == "tiny" else rng.choice([24, 28, 34, 40]) if kind == "print" \
        else rng.choice([40, 56, 72, 96])
    picture = draw_board(rng, folder, position, kind, size, white_below)
    side, place = picture.width, None
    cells = [(s % 8, 7 - s // 8) if white_below else (7 - s % 8, s // 8) for s in position.pieces]
    if kind == "covered":
        cover_board(rng, picture, cells, size)
    elif kind == "incomplete" and rng.random() < 0.5:  # A window hides at least one piece.
        hidden = False
        while not hidden:
            width, height = (rng.randint(2 * side // 8, 5 * side // 8) for _ in range(2))
            x, y = rng.randint(0, side - width), rng.randint(0, side - height)
            hidden = any(x <= col * size and (col + 1) * size <= x + width and y <= row * size and (row + 1) * size <= y + height
                         for col, row in cells)
        draw = ImageDraw.Draw(picture)
        draw.rectangle((x, y, x + width, y + height), fill=rng.choice(["white", (45, 45, 48)]), outline=(90, 90, 90))
        draw.rectangle((x, y, x + width, y + size // 3), fill=(70, 120, 180))
    elif kind in ("cut off", "incomplete"):
        cut = round(size * (rng.uniform(0.1, 0.4) if kind == "cut off" else rng.uniform(1.0, 2.5)))
        x0, y0, x1, y1 = rng.choice([(cut, 0, side, side), (0, cut, side, side), (0, 0, side - cut, side), (0, 0, side, side - cut)])
        picture, place = picture.crop((x0, y0, x1, y1)), (0, 0, x1 - x0, y1 - y0)
    if place is None:
        if kind == "normal" and rng.random() < 0.25:  # A picture of nothing but the board.
            place = (0, 0, side, side)
        else:
            picture, place = draw_page(rng, picture, kind == "print")
    if kind == "tilt":
        angle = rng.choice([-1, 1]) * rng.uniform(0.7, 3.0)
        picture = picture.rotate(angle, Image.Resampling.BICUBIC, center=(place[0] + side / 2, place[1] + side / 2),
                                 fillcolor=picture.getpixel((2, picture.height - 2)))
    if kind == "blur":
        picture = picture.filter(ImageFilter.GaussianBlur(size * rng.uniform(0.012, 0.035)))
        data = io.BytesIO()
        picture.save(data, "JPEG", quality=rng.randint(25, 60))
        picture = Image.open(data)
    picture.save(target, compress_level=1)
    return ",".join(map(str, place)), position.board


def draw_set(job: tuple[str, str, str, str, int]) -> list[str]:
    group, name, pieces, out, boards = job
    lines = []
    for kind, share in KINDS.items():
        for i in range(boards * share):
            file = f"{name}-{kind.replace(' ', '-')}-{i:02}.png"
            place, board = draw_picture(f"{pieces}/{name}", kind, f"{name}/{kind}/{i}", f"{out}/{file}")
            reading = "unsure" if kind in ("incomplete", "covered") else "read"
            # Pieces can shine through a panel, so a covered board that is read right is no mistake.
            lines.append("\t".join([file, group, name, kind, reading, place, "" if kind == "incomplete" else board]))
    return lines


# --- Covered boards --------------------------------------------------------------------------

COVERS = {  # Smallest and largest width and height, in squares.
    "dialog": ((2.5, 6), (2, 4.5)), "menu": ((1.6, 3.5), (2, 6)), "glass": ((2, 6), (1.5, 5)),
    "notice": ((2.5, 7), (1.1, 1.8)), "photo": ((1.5, 4), (1.5, 4))}


def cover_board(rng: random.Random, picture: Image.Image, cells: list[tuple[int, int]], size: int) -> None:
    """Draws a window, menu, see-through panel, notice, or picture that hides at least one piece."""
    side, style = picture.width, rng.choice(list(COVERS))
    while True:
        w, h = (round(size * rng.uniform(*limits)) for limits in COVERS[style])
        x, y = rng.randint(-w // 4, side - w * 3 // 4), rng.randint(-h // 4, side - h * 3 // 4)
        if any(x <= col * size and (col + 1) * size <= x + w and y <= row * size and (row + 1) * size <= y + h
               for col, row in cells):
            break
    if style == "photo":
        photo = Image.new("RGB", (w, h), tuple(rng.randint(0, 255) for _ in range(3)))
        draw = ImageDraw.Draw(photo)
        for _ in range(12):
            cx, cy, r = rng.randint(0, w), rng.randint(0, h), rng.randint(size // 4, size)
            draw.ellipse((cx - r, cy - r, cx + r, cy + r), fill=tuple(rng.randint(0, 255) for _ in range(3)))
        picture.paste(photo.filter(ImageFilter.GaussianBlur(size / 12)), (x, y))
        return
    dark = rng.random() < 0.5
    ground = rng.choice([(32, 33, 36), (48, 46, 43), (20, 20, 24)] if dark else [(255, 255, 255), (245, 245, 245), (232, 236, 240)])
    if style == "glass":
        blend(picture, (x, y, x + w, y + h), ground, rng.uniform(0.85, 0.97))
    draw = ImageDraw.Draw(picture)
    if style != "glass":
        draw.rounded_rectangle((x, y, x + w, y + h), radius=size // 6, fill=ground, outline=(120, 120, 120))
    text, line = font(size * rng.uniform(0.2, 0.35)), y + size // 4
    while line < y + h - size // 3:
        words = rng.choice(["Game over", "Rematch", "White won", "New game", "Share", "by resignation", "Settings"])
        if rng.random() < 0.75 and draw.textlength(words, font=text) < w - size * 0.4:
            draw.text((x + size * 0.2, line), words, font=text, fill=(225, 225, 225) if dark else (40, 40, 40))
        line += round(size * rng.uniform(0.4, 0.9))


# --- Sheets with several boards --------------------------------------------------------------

def draw_sheet(pieces: str, layout: str, seed: str, target: str) -> list[str]:
    """Saves a page with boards and returns them in reading order."""
    rng = random.Random(seed)
    folder = f"{pieces}/{rng.choice((GROUPS['trained'] + ' ' + GROUPS['choosing']).split())}"
    printed, size, below = rng.random() < 0.6, rng.choice([20, 24, 28]), rng.random() < 0.8
    side, shown = 8 * size, []

    def board(square: int) -> Image.Image:
        position = rng.choice(positions())
        shown.append(position.board)
        return draw_board(rng, folder, position, "print" if printed else "normal", square, below)

    def words(count: int) -> str:
        return " ".join(rng.choice(["Nf3", "e4", "Qxd5+", "12.", "White", "O-O", "is better", "Rad1"]) for _ in range(count))

    places: list[tuple[int, int, Image.Image]] = []
    if layout == "previews":  # A large board and small ones: only the large one counts.
        places.append((40, 60, board(64)))
        places += [(40 + 512 + 40 + (n % 2) * 150, 60 + (n // 2) * 160, board(16)) for n in range(rng.choice([2, 4, 6]))]
        del shown[1:]
        width, height = 940, 680
    elif layout == "grid":
        columns, rows = rng.choice([(2, 2), (2, 3), (3, 3), (3, 4), (2, 1), (4, 2)])
        gap = [rng.randint(size, 3 * size) for _ in range(2)]
        count = columns * rows - rng.randint(0, 1) * (columns * rows > 4)
        places = [(50 + n % columns * (side + gap[0]), 70 + n // columns * (side + gap[1] + 30), board(size)) for n in range(count)]
        width, height = 100 + columns * (side + gap[0]), 90 + rows * (side + gap[1] + 30)
    else:  # Two columns of text with boards at different heights.
        starts = rng.choice([(60, 60 + side), (60 + side, 60), (60 + side // 2, 60)])
        for column, top in enumerate(starts):
            for _ in range(rng.randint(1, 2)):
                places.append((50 + column * (side + 60), top, board(size)))
                top += 2 * side + rng.randint(-size // 3, size // 3)
        width, height = 160 + 2 * side, 60 + 5 * side
    page = Image.new("RGB", (width, height), "white" if printed else rng.choice([(250, 250, 250), (38, 36, 33)]))
    draw, ink = ImageDraw.Draw(page), (90, 90, 90)
    if layout == "columns":
        for column in range(2):
            for y in range(40, height - 30, 22):
                draw.text((50 + column * (side + 60), y), words(4)[: side // 9], font=font(13), fill=ink)
    for x, y, picture in places:
        if printed:
            draw.rectangle((x - 2, y - 2, x + picture.width + 1, y + picture.height + 1), fill=(20, 20, 20))
        if layout != "columns":
            draw.text((x, y - 22), words(3), font=font(13), fill=ink)
        page.paste(picture, (x, y))
    page.save(target, compress_level=1)
    return shown


def draw_sheets(job: tuple[str, str, str, int]) -> list[str]:
    layout, pieces, out, count = job
    lines = []
    for i in range(count):
        file = f"sheet-{layout}-{i:02}.png"
        shown = draw_sheet(pieces, layout, f"sheet/{layout}/{i}", f"{out}/{file}")
        lines.append("\t".join([file, "sheets", layout, "-", "read", "-", ";".join(shown)]))
    return lines


# --- Real screenshots -----------------------------------------------------------------------

def real_pictures(folder: Path) -> list[str]:
    """The lines of `positions.txt`: `file: FEN`, `file#2: FEN` for a second board, or `file: unsure`."""
    boards: dict[str, list[str]] = {}
    unsure = set()
    for line in (folder / "positions.txt").read_text().splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        name, _, value = line.partition(": ")
        file = name.split("#")[0]
        boards.setdefault(file, [])
        if value.strip() == "unsure":
            unsure.add(file)
        else:
            boards[file].append(" ".join(value.split()[:2]))
    lines = []
    for file, fens in boards.items():
        reading = "unsure" if file in unsure else "read"
        lines.append("\t".join([str(folder / file), "real", file.split("-")[0], "-" if reading == "read" else "real",
                                reading, "-", ";".join(fens)]))
    return lines


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--model", type=Path, default=REPO / "assets/models/chess_piece_cnn_v1.lvis")
    parser.add_argument("--final", action="store_true", help="measure the final group instead (only once, at the end)")
    parser.add_argument("--boards", type=int, default=8, help="pictures of each kind for one piece set")
    parser.add_argument("--real", type=Path,
                        help="folder with real screenshots and positions.txt (with --final: the kept back ones)")
    parser.add_argument("--draw-only", action="store_true", help="draw the pictures, but do not score them")
    parser.add_argument("--out", type=Path, default=REPO / "target/vision-test", help="folder for the pictures")
    args = parser.parse_args()

    if not args.draw_only:  # First, so that a program that does not compile costs no time.
        subprocess.run(["cargo", "build", "-q", "--release", "-p", "luft-vision", "--example", "score_boards"],
                       cwd=REPO, check=True)
    if args.final:
        pieces, real = FINAL_DATA / "pieces", FINAL_DATA / "screenshots"
        if not pieces.is_dir():
            parser.error(f"--final needs the private test data in {FINAL_DATA} (see TEST_DATA.md)")
    else:
        fetch_pieces(CACHE / "lila")
        pieces, real = CACHE / "lila/public/piece", PICTURES / "luft-screenshots"
    real = args.real or real
    groups = ["final"] if args.final else ["trained", "planned", "choosing"]
    pictures = args.out / ("final" if args.final else "pictures")
    pictures.mkdir(parents=True, exist_ok=True)
    listing, stamp = pictures / "list.tsv", pictures / "stamp"
    used = [Path(__file__), Path(__file__).with_name("test_positions.txt")]
    used += [file for group in groups for name in GROUPS[group].split() for file in sorted((pieces / name).iterdir())]
    options = [str(args.boards), *(importlib.metadata.version(name) for name in ("pillow", "resvg-py"))]
    version = hashlib.sha256(b"".join(file.read_bytes() for file in used) + " ".join(options).encode()).hexdigest()
    if stamp.is_file() and stamp.read_text() == version:
        lines = listing.read_text().splitlines()
        print(f"Using the {len(lines)} pictures in {pictures}")
    else:
        stamp.unlink(missing_ok=True)
        started = time.monotonic()
        jobs = [(group, name, str(pieces), str(pictures), args.boards) for group in groups for name in GROUPS[group].split()]
        with ProcessPoolExecutor() as pool:
            sheets = [] if args.final else [(layout, str(pieces), str(pictures), 2 * args.boards) for layout in ("grid", "columns", "previews")]
            sheets = pool.map(draw_sheets, sheets)
            lines = [line for result in pool.map(draw_set, jobs) for line in result]
            lines += [line for result in sheets for line in result]
        listing.write_text("\n".join(lines) + "\n")
        stamp.write_text(version)
        print(f"Drew {len(lines)} pictures in {time.monotonic() - started:.1f} s")

    if (real / "positions.txt").is_file():
        lines = lines + real_pictures(real)
    else:
        print(f"No real screenshots in {real}")
    everything = pictures / "all.tsv"
    everything.write_text("\n".join(lines) + "\n")
    if args.draw_only:
        print(f"Not scored: the {len(lines)} pictures listed in {everything}")
        return
    subprocess.run([REPO / "target/release/examples/score_boards", everything, args.model, pictures / "results.tsv"], check=True)


if __name__ == "__main__":
    main()
