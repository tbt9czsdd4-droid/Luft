"""More invented chess pieces for training: families, and figures that nobody can name.

In `piece_shapes.py` every piece has its own proportions. Real sets are often made the other way: king,
queen, and bishop share the foot, the stem, and even the head, and only a small top tells them apart.
`draw_family` draws such sets. `draw_figures` replaces some or all pieces of a set by random figures
(boxes, blobs, bottles, faces). Nobody can name them alone, only by what is left: eight equal figures
are pawns, and beside a normal king a single figure is rather the queen. The network learns from them
how sure it may be. The shapes are our own and copy no set.
"""

from __future__ import annotations

import math
import random

from piece_shapes import Points, _Drawing, _Set, bishop, draw_set, king, knight, pawn, queen, rook

ROLES = "PNBRQK"


def _smooth(points: Points, k: float = 0.17) -> str:
    """A closed curve through all points."""
    n = len(points)
    path = f"M{points[0][0]:.2f} {points[0][1]:.2f}"
    for i in range(n):
        p, a, b, c = points[i - 1], points[i], points[(i + 1) % n], points[(i + 2) % n]
        path += (f" C{a[0] + (b[0] - p[0]) * k:.2f} {a[1] + (b[1] - p[1]) * k:.2f} {b[0] - (c[0] - a[0]) * k:.2f} {b[1] - (c[1] - a[1]) * k:.2f}"
                 f" {b[0]:.2f} {b[1]:.2f}")
    return path + " Z"


def _path(points: Points) -> str:
    return "M" + " L".join(f"{x:.2f} {y:.2f}" for x, y in points) + " Z"


def _circle(x: float, y: float, rx: float, ry: float) -> str:
    return f"M{x - rx:.2f} {y:.2f} A{rx:.2f} {ry:.2f} 0 1 0 {x + rx:.2f} {y:.2f} A{rx:.2f} {ry:.2f} 0 1 0 {x - rx:.2f} {y:.2f} Z"


# --- Families -------------------------------------------------------------------------------

class _Family:
    """The foot, the stem, and the head that the pieces of a set share."""

    def __init__(self, rng: random.Random) -> None:
        self.rng = rng
        self.style = s = _Set(rng)
        if rng.random() < 0.6:  # Thin lines or none, as in most sets for screens.
            s.stroke = rng.choice([0.0, rng.uniform(1.0, 2.2), rng.uniform(1.8, 3.2)])
        self.foot = rng.choice(["slab", "slab", "tiers", "tiers", "round", "bell", "none"])
        self.foot_width, self.foot_height = rng.uniform(19, 31), rng.uniform(5, 13)
        self.low, self.neck = rng.uniform(10, 19), rng.uniform(5, 13)
        self.bend = rng.uniform(0.7, 3.0)
        self.rings = rng.choice([0, 0, 1, 1, 2])
        self.ring_width, self.ring_height = rng.uniform(1.05, 1.7), rng.uniform(1.4, 3.0)
        # The head of king and queen: from a straight cup to a vase.
        self.head = rng.choice(["cup", "cup", "cup", "vase", "vase", "egg", "drum"])
        self.wide, self.curve = rng.uniform(16, 32), rng.uniform(0.6, 2.4)
        self.head_height = rng.uniform(17, 38)
        self.lid = rng.choice(["flat", "dome", "dome", "roof", "step"])
        self.lid_height = rng.uniform(2.5, 9)
        self.corners = rng.random() < 0.3  # Straight edges everywhere.
        self.same = rng.random() < 0.6  # King and queen have the same head.
        self.pawn_like_bishop = rng.random() < 0.07
        self.top = {"K": rng.uniform(6, 14), "Q": rng.uniform(9, 20), "B": rng.uniform(13, 28), "R": rng.uniform(20, 34),
                    "N": rng.uniform(12, 26), "P": rng.uniform(26, 44)}
        self.slim = {"K": 1.0, "Q": rng.uniform(0.93, 1.05), "B": rng.uniform(0.75, 1.0), "R": rng.uniform(0.85, 1.05),
                     "N": 1.0, "P": rng.uniform(0.65, 0.95)}

    def stand(self, d: _Drawing, role: str, neck_y: float, neck: float | None = None) -> None:
        """Foot and stem, up to the neck."""
        s, slim = self.style, self.slim[role]
        width, low, half = self.foot_width * slim, self.low * slim, (neck or self.neck) * slim
        floor = s.bottom - (0 if self.foot == "none" else self.foot_height)
        steps = 1 if self.corners else 10
        d.mirrored([(50 + half + (max(low, half) - half) * (i / steps) ** self.bend, neck_y + (floor - neck_y) * i / steps) for i in range(steps + 1)])
        if self.foot == "slab":
            d.mirrored([(50 + width, floor), (50 + width, s.bottom)])
        elif self.foot == "tiers":
            middle = floor + self.foot_height * 0.45
            d.mirrored([(50 + width * 0.82, floor), (50 + width * 0.82, middle)])
            d.mirrored([(50 + width, middle), (50 + width, s.bottom)])
        elif self.foot == "round":
            d.ellipse(50, (floor + s.bottom) / 2, width, self.foot_height / 2)
        elif self.foot == "bell":
            d.mirrored([(50 + low + (width - low) * (i / 6) ** 1.8, floor + self.foot_height * i / 6) for i in range(7)])
        for i in range(self.rings):
            d.ellipse(50, neck_y + 1 + i * self.ring_height * 1.8, half * self.ring_width + 1, self.ring_height)

    def cup(self, top: float, floor: float, wide: float) -> Points:
        """The right side of the head of king and queen, from the rim down to the neck."""
        low, steps = self.neck, 1 if self.corners and self.head != "egg" else 10
        side = []
        for i in range(steps + 1):
            t = 1 - i / steps  # 1 at the rim.
            if self.head == "cup":
                x = low + (wide - low) * t ** self.curve
            elif self.head == "vase":  # Widest a little below the rim.
                x = low + (wide - low) * (math.sin(min(1, t / 0.8) * math.pi / 2) if t < 0.8 else 1 - 0.8 * (t - 0.8))
            elif self.head == "egg":
                x = low * (1 - t) + wide * math.sin(math.pi * (0.12 + 0.72 * t)) ** 0.7
            else:
                x = low + (wide - low) * (0.75 + 0.25 * t) if t > 0 else low
            side.append((50 + x, floor + (top - floor) * t))
        return side

    def cover(self, d: _Drawing, rim: float, wide: float) -> float:
        """What closes the head above the rim. Returns its highest point."""
        h = self.lid_height
        if self.lid == "dome":
            d.mirrored([(50 + wide * math.sin(a), rim - h * math.cos(a)) for a in (math.pi / 2 * i / 8 for i in range(9))] + [(50 + wide * 0.8, rim + 2)])
        elif self.lid == "roof":
            d.mirrored([(50, rim - h), (50 + wide, rim), (50 + wide * 0.8, rim + 2)])
        elif self.lid == "step":
            d.mirrored([(50 + wide * 0.5, rim - h), (50 + wide * 0.55, rim + 1)])
        else:
            return rim
        return rim - h


def _cross(d: _Drawing, x: float, tip: float, foot: float, rng: random.Random, kind: str) -> None:
    """A cross from `tip` down to `foot`, in the forms that sets use."""
    size = (foot - tip) / 2
    arm, y = size * rng.uniform(0.75, 1.1), tip + size * rng.uniform(0.8, 1.05)
    if kind == "wide ends":
        c, e = size * rng.uniform(0.14, 0.3), size * rng.uniform(0.45, 0.72)
        right = [(e, tip), (c, y - c), (arm, y - e), (arm, y + e), (c, y + c), (rng.choice([c, e]), foot + 1)]
    elif kind == "steps":
        c = size * rng.uniform(0.3, 0.45)
        right = [(c, tip), (c, y - c), (arm, y - c), (arm, y + c), (c, y + c), (c, foot + 1)]
    elif kind == "two bars":
        c, short = size * 0.22, arm * 0.62
        right = [(c, tip), (c, tip + size * 0.3), (short, tip + size * 0.3), (short, tip + size * 0.62), (c, tip + size * 0.62), (c, y + size * 0.1),
                 (arm, y + size * 0.1), (arm, y + size * 0.45), (c, y + size * 0.45), (c, foot + 1)]
    else:  # Balls at the ends.
        r = size * rng.uniform(0.2, 0.3)
        for cx, cy in ((x, tip + r), (x - arm + r, y), (x + arm - r, y)):
            d.ellipse(cx, cy, r, r)
        c = size * 0.2
        right = [(c, tip + r), (c, y - c), (arm - r, y - c), (arm - r, y + c), (c, y + c), (c, foot + 1)]
    d.polygon([(x + a, b) for a, b in right] + [(x - a, b) for a, b in reversed(right)])


def _family_king(f: _Family) -> _Drawing:
    d, rng = _Drawing(f.style), f.rng
    tip = f.top["K"]
    kind = rng.choice(["wide ends", "wide ends", "wide ends", "steps", "steps", "balls", "two bars", "drop", "drop", "flame", "orb", "band"])
    size = rng.uniform(9, 19) if rng.random() < 0.6 else rng.uniform(17, 27)
    rim = tip + size + (0 if f.lid == "flat" else f.lid_height)
    neck_y = min(rim + f.head_height, f.style.bottom - f.foot_height - 6)
    f.stand(d, "K", neck_y)
    peak = f.cover(d, rim, f.wide * rng.uniform(0.75, 0.96))
    d.mirrored(f.cup(rim, neck_y, f.wide))
    if kind == "drop":  # A closed top without a cross, as in many eastern and modern sets.
        r = size * rng.uniform(0.22, 0.36)
        d.parts.append(_smooth([(50, tip), (50 + r, tip + size * 0.55), (50 + r * 0.5, peak + 1), (50 - r * 0.5, peak + 1), (50 - r, tip + size * 0.55)], 0.13))
    elif kind == "flame":
        r = size * rng.uniform(0.25, 0.4)
        d.mirrored([(50, tip), (50 + r, tip + size * 0.5), (50 + r * 0.35, peak + 1)])
    elif kind == "orb":
        r = size * rng.uniform(0.2, 0.28)
        d.ellipse(50, peak - r * 0.8, r, r)
        _cross(d, 50, tip, peak - r * 1.6, rng, "steps")
    elif kind == "band":  # A cross on a crown with points at the side.
        d.polygon([(50 - f.wide, rim), (50 - f.wide, rim - size * 0.4), (50 - f.wide * 0.45, rim), (50, rim - size * 0.35), (50 + f.wide * 0.45, rim),
                   (50 + f.wide, rim - size * 0.4), (50 + f.wide, rim), (50, rim + 4)])
        _cross(d, 50, tip, peak + 1, rng, "steps")
    else:
        _cross(d, 50, tip, peak, rng, kind)
    if rng.random() < 0.4:
        d.across(rim + rng.uniform(2.5, 6), f.wide * 0.85)
    return d


def _teeth(left: float, right: float, rim: float, depth: float, count: int, kind: str, bow: float) -> Points:
    """The upper edge of a queen's head, from the left to the right."""
    edge: Points = []
    step = (right - left) / count
    middle = (left + right) / 2

    def y(x: float) -> float:
        return rim + bow * (1 - ((x - middle) / (right - middle)) ** 2)
    if kind == "points":
        for i in range(count):
            x = left + step * i
            edge += [(x, y(x) - depth * 0.5), (x + step / 2, y(x + step / 2) + depth * 0.5)]
        edge.append((right, y(right) - depth * 0.5))
    else:  # Round bays or round leaves.
        sign = 1 if kind == "bays" else -1
        for i in range(count):
            for k in range(6):
                x = left + step * (i + k / 6)
                edge.append((x, y(x) + sign * depth * (math.sin(math.pi * k / 6) - 0.5)))
        edge.append((right, y(right) - sign * depth * 0.5))
    return edge


def _family_queen(f: _Family) -> _Drawing:
    d, rng = _Drawing(f.style), f.rng
    tip = f.top["Q"]
    wide = f.wide if f.same else max(13.0, min(35.0, f.wide * rng.uniform(0.75, 1.3)))
    height = f.head_height if f.same else f.head_height * rng.uniform(0.75, 1.25)
    ball = rng.uniform(2.6, 5.5)
    kind = rng.choice(["rim", "rim", "rim", "rim", "crown", "crown", "middle", "ball", "small crown"])
    lid = f.lid_height * rng.uniform(0.7, 1.2)
    rim = tip + ball * 1.7 + (lid if kind != "crown" else rng.uniform(1, 5))
    neck_y = min(rim + height, f.style.bottom - f.foot_height - 6)
    f.stand(d, "Q", neck_y)
    side = f.cup(rim, neck_y, wide)
    if kind in ("rim", "middle"):
        inner = wide * rng.uniform(0.5, 0.9)
        d.mirrored([(50 + inner * math.sin(a), rim + 2 - (lid + 2) * math.cos(a)) for a in (math.pi / 2 * i / 8 for i in range(9))] + [(50 + inner * 0.9, rim + 5)])
        edge = _teeth(50 - wide, 50 + wide, rim, rng.uniform(2.5, 8), rng.choice([3, 4, 5, 6, 7, 8, 9]), rng.choice(["points", "points", "bays", "leaves"]), rng.uniform(-3, 6))
        d.polygon(edge + side[1:] + [(100 - x, y) for x, y in reversed(side[1:])])
        if kind == "rim" or rng.random() < 0.5:
            d.ellipse(50, tip + ball, ball, ball * rng.uniform(0.85, 1.15))
        else:  # The middle is the highest point.
            d.mirrored([(50, tip), (50 + ball * 1.2, tip + ball * 2 + lid * 0.6), (50 + ball * 0.6, rim + 3)])
    elif kind == "crown":  # Points that grow out of the head, sometimes with balls.
        count = rng.choice([3, 3, 4, 5, 5, 6, 7])
        deep, lean = (neck_y - rim) * rng.uniform(0.25, 0.7), rng.uniform(0.8, 1.2)
        middle = rng.uniform(-4, 5)
        outline: Points = []
        blunt = rng.choice([0.3, 0.3, rng.uniform(1, 2.6)])
        for i in range(count):
            t = 2 * i / (count - 1) - 1
            x, y = 50 + wide * lean * t, tip + middle * (1 - abs(t)) + 3
            outline += [(x - blunt, y), (x + blunt, y)]
            if f.style.balls and i % (1 if count < 7 else 2) == 0:
                d.ellipse(x, y - 1, f.style.balls * 0.8, f.style.balls * 0.8)
            if i + 1 < count:
                outline.append((50 + wide * 0.85 * (t + 1 / (count - 1)), rim + deep))
        d.polygon(outline + [(50 + f.neck, neck_y), (50 - f.neck, neck_y)])
    elif kind == "ball":  # Only a ball on a closed head.
        f.cover(d, rim, wide * 0.9)
        d.mirrored(side)
        d.ellipse(50, tip + ball, ball, ball)
        if rng.random() < 0.7:
            d.across(rim + rng.uniform(2, 6), wide * 0.85)
    else:  # A small crown on the head.
        small, high = wide * rng.uniform(0.45, 0.75), rng.uniform(5, 10)
        d.mirrored(side)
        d.polygon([(50 - small * 0.85, rim + 1), *_teeth(50 - small, 50 + small, rim - high, rng.uniform(3, 7), rng.choice([3, 4, 5]), "points", 0), (50 + small * 0.85, rim + 1)])
    if rng.random() < 0.35:
        d.across(neck_y - rng.uniform(2, 5), f.neck * 1.1)
    return d


def _family_bishop(f: _Family) -> _Drawing:
    d, rng = _Drawing(f.style), f.rng
    tip = f.top["B"]
    kind = rng.choice(["mitre", "mitre", "mitre", "mouth", "mouth", "capsule", "capsule", "cut", "drop", "horns", "ears"])
    knob = rng.choice([0.0, rng.uniform(2.2, 3.6), rng.uniform(3.2, 5.6)])
    if kind in ("capsule", "drop") and knob == 0:
        knob = 3.5
    top, w = tip + knob * 1.6, rng.uniform(11, 21)
    low = min(top + rng.uniform(22, 42), f.style.bottom - f.foot_height - 5)
    neck = min(f.neck, w * 0.85)
    f.stand(d, "B", low, neck)
    if kind == "ears":  # An elephant from the front, the bishop of India and Russia.
        middle, r = (top + low) / 2, w * 0.62
        ear = [(50 + r * 0.6, middle - r * 1.2), (50 + r * 2.1, middle - r * 1.3), (50 + r * 2.4, middle + r * 0.3), (50 + r * 1.3, middle + r * 1.1), (50 + r * 0.6, middle)]
        d.parts += [_smooth(ear), _smooth([(100 - x, y) for x, y in ear])]
        d.ellipse(50, middle - r * 0.4, r * 1.05, r * 1.25)
        bend = rng.uniform(-5, 5)
        d.polygon([(50 - r * 0.45, middle), (50 + r * 0.45, middle), (50 + r * 0.3 + bend, low + 4), (50 - r * 0.3 + bend, low + 4)])
        for x in (-1, 1):
            d.line((50 + x * r * 0.5, middle - r * 0.4), (50 + x * r * 0.5 + 0.5, middle - r * 0.4))
        return d
    if kind == "horns":  # A jester's hat.
        reach, drop = w * rng.uniform(1.1, 1.6), rng.uniform(4, 14)
        for side in (-1, 1):
            d.parts.append(_smooth([(50 - side * w * 0.3, top + 5), (50 + side * reach * 0.6, top), (50 + side * reach, top + drop), (50 + side * w * 0.75, top + drop),
                                    (50 + side * w * 0.6, low), (50 - side * w * 0.2, low)], 0.14))
            d.ellipse(50 + side * reach, top + drop + 2, 3.2, 3.2)
        return d
    if kind == "drop":
        d.mirrored([(50, top - 3), (50 + w * 0.3, top + (low - top) * 0.25), (50 + w * 0.85, top + (low - top) * 0.6), (50 + w * 0.8, top + (low - top) * 0.85), (50 + neck, low)])
    elif kind == "capsule":  # Round, with nothing but a ball on top.
        d.mirrored([(50 + w * min(1.0, 1.25 * math.sin(math.pi * (0.04 + 0.8 * t)) ** 0.6), top + (low - top) * t) for t in (i / 12 for i in range(13))])
    else:
        peak, sharp = rng.uniform(0.45, 0.72), rng.uniform(0.75, 1.25)
        steps = 3 if f.corners else 14
        d.mirrored([(50 + (w * math.sin(min(1.0, t / peak) * math.pi / 2) ** sharp if t <= peak else w + (neck - w) * ((t - peak) / (1 - peak)) ** 1.6), top + (low - top) * t)
                    for t in (i / steps for i in range(steps + 1))])
    if knob:
        d.ellipse(50, tip + knob, knob, knob * rng.uniform(0.9, 1.3))
    side = rng.choice([-1, 1])
    if kind in ("mouth", "cut", "mitre"):  # An open cut from the side or from the top.
        middle = top + (low - top) * rng.uniform(0.4, 0.62)
        angle = rng.uniform(0.35, 1.25) if kind != "cut" else rng.uniform(1.1, 1.5)
        half = rng.uniform(3.2, 7) if kind != "mitre" else rng.uniform(1.0, 2.6)
        x, y, reach = 50 + side * w * rng.uniform(-0.35, 0.2), middle, w * 2.4
        ends = [(x + side * math.cos(angle + turn) * reach, y - math.sin(angle + turn) * reach) for turn in (-half / w * 0.6, half / w * 0.6)]
        if kind == "mitre" and rng.random() < 0.4:
            d.line((x, y), (x + side * math.cos(angle) * w * 0.9, y - math.sin(angle) * w * 0.9))
        elif kind == "mitre" and rng.random() < 0.3:
            size = w * 0.4
            d.line((50, middle - size), (50, middle + size))
            d.line((50 - size * 0.8, middle - size * 0.2), (50 + size * 0.8, middle - size * 0.2))
        else:
            d.holes.append(_path([(x, y), *ends]))
    return d


def _family_rook(f: _Family) -> _Drawing:
    d, rng = _Drawing(f.style), f.rng
    top, w = f.top["R"], rng.uniform(14, 25)
    crown = rng.uniform(7, 17)
    f.stand(d, "R", top + crown, min(w * rng.uniform(0.6, 0.95), 20))
    kind = rng.choice(["teeth", "teeth", "teeth", "teeth", "lid", "arches"])
    if kind == "lid":  # A column with a flat top.
        d.mirrored([(50 + w, top), (50 + w * rng.uniform(0.9, 1.05), top + crown * 0.45), (50 + w * 0.7, top + crown)])
        if rng.random() < 0.6:
            d.across(top + crown * 0.45, w * 0.85)
        return d
    count, depth = rng.choice([3, 3, 3, 4, 5, 2]), crown * rng.uniform(0.3, 0.6)
    part = 2 * w / (2 * count - 1)
    lean = rng.uniform(0, 3)
    outline: Points = []
    for i in range(count):
        x = 50 - w + 2 * part * i
        outline += [(x, top + depth), (x, top), (x + part, top), (x + part, top + depth)]
    low = w * rng.uniform(0.65, 1.0)
    d.polygon([(50 + (x - 50) * (1 + lean / 40 * (y == top)), y) for x, y in outline] + [(50 + low, top + crown), (50 - low, top + crown)])
    if kind == "arches":
        for x in (-0.5, 0, 0.5):
            d.line((50 + x * w, top + crown + 5), (50 + x * w, top + crown + 12))
    elif rng.random() < 0.5:
        d.across(top + crown + rng.uniform(0, 2), low * 0.95)
    return d


def _family_knight(f: _Family) -> _Drawing:
    """A horse from a neck, a head, and ears, so that no two look alike."""
    d, rng = _Drawing(f.style), f.rng
    s = f.style
    floor = s.bottom - (0 if f.foot == "none" else f.foot_height)
    top = f.top["N"]
    ear = rng.uniform(5, 12)
    poll = (rng.uniform(46, 58), top + ear)  # Behind the ears.
    down, length = rng.uniform(0.25, 1.15), rng.uniform(24, 36)
    nose = (poll[0] - math.cos(down) * length, poll[1] + math.sin(down) * length)
    brow, muzzle = rng.uniform(9, 14), rng.uniform(5, 8.5)  # How thick the head is.
    nx, ny = math.sin(down), math.cos(down)
    back = rng.uniform(66, 80)
    chest = rng.uniform(27, 38)
    throat = (poll[0] - math.cos(down) * length * 0.35 + nx * brow, poll[1] + math.sin(down) * length * 0.35 + ny * brow)
    outline: Points = [
        (chest, floor), (chest + rng.uniform(0, 5), floor - rng.uniform(8, 16)), (throat[0] + rng.uniform(0, 5), max(throat[1] + 6, floor - rng.uniform(20, 30))), throat,
        (nose[0] + nx * muzzle * 1.3 + 3, nose[1] + ny * muzzle * 1.3), (nose[0], nose[1] + ny * muzzle * 0.7), (nose[0] - nx * muzzle * 0.5, nose[1] - ny * muzzle * 0.5),
        ((poll[0] + nose[0]) / 2 - nx * brow * 0.45, (poll[1] + nose[1]) / 2 - ny * brow * 0.45), (poll[0] - 4, poll[1]), (poll[0] - rng.uniform(-3, 4), top),
        (poll[0] + 5, poll[1] - 1), ((poll[0] + back) / 2 + 5, poll[1] + (floor - poll[1]) * 0.2), (back, poll[1] + (floor - poll[1]) * rng.uniform(0.45, 0.65)),
        (back - rng.uniform(-3, 8), floor)]
    d.parts.append(_path(outline) if f.corners or rng.random() < 0.25 else _smooth(outline, rng.uniform(0.08, 0.15)))
    if f.foot != "none":
        width = f.foot_width
        if f.foot == "round":
            d.ellipse(50, (floor + s.bottom) / 2, width, f.foot_height / 2)
        else:
            d.mirrored([(50 + width * (0.85 if f.foot != "slab" else 1), floor), (50 + width, s.bottom)])
    if rng.random() < 0.7:
        x, y = poll[0] - math.cos(down) * length * 0.3, poll[1] + math.sin(down) * length * 0.3
        d.line((x, y), (x + 0.7, y + 0.5))
    if s.lines and rng.random() < 0.6:
        d.line((poll[0] + 3, poll[1] + 7), ((poll[0] + back) / 2, poll[1] + (floor - poll[1]) * 0.35), (back - 7, poll[1] + (floor - poll[1]) * 0.65))
    if rng.random() < 0.3:
        d.line((nose[0] + 2, nose[1] + muzzle * 0.4), (nose[0] + math.cos(down) * 9, nose[1] - math.sin(down) * 9 + muzzle * 0.6))
    return d


def _family_pawn(f: _Family) -> _Drawing:
    d, rng = _Drawing(f.style), f.rng
    top, r = f.top["P"], rng.uniform(7, 13.5)
    kind = rng.choice(["ball"] * 8 + ["capsule", "cone", "stack", "cap"])
    if f.pawn_like_bishop:
        kind = "drop"
    if kind == "cone":
        f.stand(d, "P", top, rng.uniform(1.5, 6))
        return d
    if kind == "stack":  # Balls and discs that get smaller.
        y, w = f.style.bottom - f.foot_height, f.low * 0.9
        f.stand(d, "P", y - 4, f.low * 0.8)
        while y > top + 7:
            h = rng.uniform(5, 10)
            d.ellipse(50, y - h / 2, w, h * 0.6)
            y, w = y - h, w * rng.uniform(0.72, 0.95)
        return d
    tall = 1.0 if kind == "ball" else rng.uniform(1.1, 1.5)
    neck_y = top + 2 * r * tall * rng.uniform(0.85, 1.0)
    f.stand(d, "P", neck_y, r * rng.uniform(0.35, 0.8))
    if kind == "drop":
        d.mirrored([(50, top - 2), (50 + r * 0.6, top + r * 0.7), (50 + r, top + r * 1.5), (50 + r * 0.6, neck_y)])
    elif kind == "cap":
        d.mirrored([(50 + r * 1.25 * math.sin(a), top + r * 1.3 * (1 - math.cos(a))) for a in (math.pi / 2 * i / 8 for i in range(9))] + [(50 + r * 0.6, neck_y)])
    else:
        d.ellipse(50, top + r * tall, r, r * tall)
    return d


def draw_family(rng: random.Random) -> dict[str, tuple[str, str]]:
    """The six pieces of a family, each as (white with black lines, black with white lines)."""
    f = _Family(rng)
    drawn = {"P": _family_pawn(f), "N": _family_knight(f), "B": _family_bishop(f), "R": _family_rook(f), "Q": _family_queen(f), "K": _family_king(f)}
    # A few pieces of the other kind, but never the king or the queen alone: they belong together.
    others = {"P": pawn, "N": knight, "B": bishop, "R": rook}
    for role, draw in others.items():
        if rng.random() < 0.15:
            drawn[role] = draw(f.style)
    if rng.random() < 0.08:
        drawn["K"], drawn["Q"] = king(f.style), queen(f.style)
    return {role: (d.svg(False), d.svg(True)) for role, d in drawn.items()}


# --- Figures --------------------------------------------------------------------------------

def _figure(s: _Set, small: bool) -> _Drawing:
    """Something that is no chess piece: a thing, a face, or only a shape."""
    d, rng = _Drawing(s), s.rng
    top, w = (rng.uniform(28, 45) if small else rng.uniform(8, 26)), rng.uniform(15, 25) if small else rng.uniform(18, 36)
    low = s.bottom - (rng.uniform(5, 10) if rng.random() < 0.3 else 0)
    middle, h = (top + low) / 2, (low - top) / 2
    if low < s.bottom:
        d.mirrored([(50 + w * 0.9, low - 1), (50 + w, s.bottom)])
    kind = rng.choice(["blob", "blob", "blob", "corners", "corners", "box", "star", "turned", "turned", "face", "beast"])
    if kind in ("blob", "corners"):
        n, even = rng.randint(5, 11), rng.random() < 0.5
        radii = [rng.uniform(0.45, 1.05) for _ in range(n)]
        if even:
            half = [(50 + w * r * math.sin(a), middle - h * r * math.cos(a)) for r, a in zip(radii, (math.pi * (i + 0.5) / n for i in range(n)))]
            points = half + [(100 - x, y) for x, y in reversed(half)]
        else:
            points = [(50 + w * r * math.sin(a), middle - h * r * math.cos(a)) for r, a in zip(radii, (2 * math.pi * i / n for i in range(n)))]
        d.parts.append(_smooth(points) if kind == "blob" else _path(points))
    elif kind == "box":
        lean, inset = rng.uniform(-8, 8), rng.uniform(-6, 8)
        d.polygon([(50 - w * 0.7 + inset, top), (50 + w * 0.7 + lean, top), (50 + w * 0.7, low), (50 - w * 0.7, low)])
        if rng.random() < 0.5:
            depth = rng.uniform(4, 9)
            d.polygon([(50 + w * 0.7 + lean, top), (50 + w * 0.7 + lean + depth, top - depth * 0.6), (50 + w * 0.7 + depth, low - depth * 0.6), (50 + w * 0.7, low)])
    elif kind == "star":
        n, inner, turn = rng.randint(3, 8), rng.uniform(0.35, 0.8), rng.uniform(0, 1)
        d.polygon([(50 + w * (1 if i % 2 else inner) * math.sin(math.pi * i / n + turn), middle - h * (1 if i % 2 else inner) * math.cos(math.pi * i / n + turn)) for i in range(2 * n)])
    elif kind == "turned":  # Like a bottle, a pear, or a vase.
        n = rng.randint(4, 7)
        half = [(50 + w * rng.uniform(0.15, 0.95), top + (low - top) * i / (n - 1)) for i in range(n)]
        d.parts.append(_smooth(half + [(100 - x, y) for x, y in reversed(half)], rng.uniform(0.05, 0.17)))
    elif kind == "face":
        d.ellipse(50, middle, w * 0.85, h)
        for side in (-1, 1):
            if rng.random() < 0.6:
                d.ellipse(50 + side * w * 0.8, middle - h * rng.uniform(-0.2, 0.8), w * rng.uniform(0.15, 0.35), h * rng.uniform(0.15, 0.4))
    else:  # An animal: a body, a head, and some legs or ears.
        side = rng.choice([-1, 1])
        d.ellipse(50, middle + h * 0.35, w * 0.8, h * 0.6)
        d.ellipse(50 + side * w * 0.5, middle - h * 0.45, w * rng.uniform(0.35, 0.6), h * rng.uniform(0.3, 0.45))
        for _ in range(rng.randint(1, 4)):
            x = 50 + rng.uniform(-0.8, 0.8) * w
            d.polygon([(x - 4, middle), (x + rng.uniform(-9, 9), rng.choice([top, low])), (x + 4, middle)])
    marks = rng.random()
    if marks < 0.35:  # Eyes and a mouth.
        y, gap = middle - h * rng.uniform(0, 0.45), w * rng.uniform(0.2, 0.4)
        for side in (-1, 1):
            d.line((50 + side * gap, y), (50 + side * gap + 0.6, y + rng.uniform(0, 4)))
        if rng.random() < 0.6:
            d.line((50 - gap, y + h * 0.4), (50, y + h * rng.uniform(0.3, 0.6)), (50 + gap, y + h * 0.4))
    elif marks < 0.7:
        for _ in range(rng.randint(1, 4)):
            x, y = 50 + rng.uniform(-0.4, 0.4) * w, middle + rng.uniform(-0.5, 0.5) * h
            d.line((x, y), (x + rng.uniform(-12, 12), y + rng.uniform(-12, 12)))
    elif marks < 0.8:
        d.holes.append(_circle(50 + rng.uniform(-4, 4), middle + rng.uniform(-0.3, 0.3) * h, rng.uniform(3, 8), rng.uniform(3, 8)))
    return d


def draw_figures(rng: random.Random) -> dict[str, tuple[str, str]]:
    """A set in which one, two, or all pieces are figures without a meaning."""
    pieces = draw_family(rng) if rng.random() < 0.6 else draw_set(rng)
    count = rng.choice([1, 1, 1, 2, 2, 3, 4, 6, 6])
    style = _Set(rng)
    for role in rng.sample(ROLES, count):
        figure = _figure(style, role == "P" and rng.random() < 0.7)
        pieces[role] = (figure.svg(False), figure.svg(True))
    return pieces
