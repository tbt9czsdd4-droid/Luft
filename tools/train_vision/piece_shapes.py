"""Invented chess pieces with very different outlines, for training.

Every set is built from the same few parts (base, body, collar, head) with random sizes and forms:
pawns with a ball, a wide pointed collar, or like a keyhole; bishops with a cross, a slit, a notch, or
curled feet; queens with three to nine points; kings with lobes, a box, or a crown of points. The
result is a line drawing, which `piece_sources.py` distorts and colours. The shapes are our own.
"""

from __future__ import annotations

import math
import random

# The drawing area is 100 x 100, with y downwards.
Points = list[tuple[float, float]]


class _Set:
    """What the pieces of one set have in common."""

    def __init__(self, rng: random.Random) -> None:
        self.rng = rng
        self.stroke = rng.choice([0.0, rng.uniform(1.0, 2.4), rng.uniform(2.0, 4.0), rng.uniform(3.6, 6.5)])
        self.detail = max(1.2, self.stroke * rng.uniform(0.6, 1.1)) if self.stroke else rng.uniform(1.4, 3.0)
        self.join = rng.choice(["round", "round", "miter"])
        # Joined: one outline around the whole piece. Otherwise each part has its own.
        self.joined = rng.random() < 0.45
        self.lines = rng.random() < 0.6
        self.bottom = rng.uniform(83, 93)
        self.tiers = rng.choice([1, 1, 2, 2, 3])
        self.tier_height = rng.uniform(3.0, 8.0) if self.tiers == 1 else rng.uniform(2.5, 5.5)
        self.base = rng.uniform(17, 29)
        self.tier_step = rng.uniform(0.0, 4.5)
        self.skirt = rng.uniform(0.62, 1.0)
        self.bend = rng.uniform(0.6, 3.2)
        self.round_base = rng.random() < 0.5
        self.head = rng.uniform(0.82, 1.2)
        self.collar = rng.choice(["none", "disc", "disc", "point", "point", "double"])
        self.collar_width = rng.uniform(1.15, 2.3)
        self.balls = rng.choice([0.0, rng.uniform(2.2, 3.8), rng.uniform(3.5, 5.8)])


class _Drawing:
    def __init__(self, style: _Set) -> None:
        self.style = style
        self.parts: list[str] = []
        self.bars: list[str] = []  # Lines that belong to the outline, such as a thin cross.
        self.lines: list[str] = []
        self.holes: list[str] = []

    def polygon(self, points: Points) -> None:
        self.parts.append("M" + " L".join(f"{x:.2f} {y:.2f}" for x, y in points) + " Z")

    def mirrored(self, right: Points) -> None:
        """A closed outline from its right half, listed from the top to the bottom."""
        self.polygon(right + [(100 - x, y) for x, y in reversed(right)])

    def ellipse(self, x: float, y: float, rx: float, ry: float) -> None:
        self.parts.append(f"M{x - rx:.2f} {y:.2f} A{rx:.2f} {ry:.2f} 0 1 0 {x + rx:.2f} {y:.2f} A{rx:.2f} {ry:.2f} 0 1 0 {x - rx:.2f} {y:.2f} Z")

    def line(self, *points: tuple[float, float]) -> None:
        self.lines.append("M" + " L".join(f"{x:.2f} {y:.2f}" for x, y in points))

    def across(self, y: float, half: float) -> None:
        if self.style.lines:
            self.line((50 - half, y), (50 + half, y))

    def svg(self, inverse: bool) -> str:
        """White with black lines, or the piece in black with white lines inside."""
        s = self.style
        fill, stroke, detail = ("#000", "#000", "#fff") if inverse else ("#fff", "#000", "#000")
        outline = f'stroke="{stroke}" stroke-width="{s.stroke:.2f}" stroke-linejoin="{s.join}"'
        if s.joined or not s.stroke:
            body = "".join(f'<path d="{d}" fill="{fill}" {outline}/>' for d in self.parts)
            body += "".join(f'<path d="{d}" fill="{fill}"/>' for d in self.parts)
        else:
            inner = f'stroke="{detail}" stroke-width="{s.detail * 0.8:.2f}"' if inverse and s.lines else outline
            body = "".join(f'<path d="{d}" fill="{fill}" {outline}/>' for d in self.parts)
            if inverse and s.lines:  # Light borders between the parts.
                body += "".join(f'<path d="{d}" fill="{fill}" {inner}/>' for d in self.parts)
                body += "".join(f'<path d="{d}" fill="none" {outline}/>' for d in self.parts if d is self.parts[0])
        body += "".join(f'<path d="{d}" fill="none" stroke="{detail}" stroke-width="{s.detail:.2f}" stroke-linecap="round" stroke-linejoin="round"/>'
                        for d in self.lines)
        body += "".join(f'<path d="{d}" fill="none" stroke="{stroke}" stroke-width="{max(1.8, s.detail):.2f}"/>' for d in self.bars)
        mask = ""
        if self.holes:
            mask = ('<mask id="m"><rect width="100" height="100" fill="#fff"/>'
                    + "".join(f'<path d="{d}" fill="#000"/>' for d in self.holes) + "</mask>")
            body = f'<g mask="url(#m)">{body}</g>'
        return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">{mask}{body}</svg>'


def _body(d: _Drawing, top: float, half: float, wide: float = 1.0) -> None:
    """From the neck down to the base."""
    s, rng = d.style, d.style.rng
    height = s.tiers * s.tier_height
    skirt_y, skirt = s.bottom - height, s.base * s.skirt * wide
    skirt = max(skirt, half)
    steps = 12
    d.mirrored([(50 + half + (skirt - half) * (i / steps) ** s.bend, top + (skirt_y - top) * i / steps) for i in range(steps + 1)])
    for tier in range(s.tiers):
        y0, y1 = skirt_y + tier * s.tier_height, skirt_y + (tier + 1) * s.tier_height
        w = s.base * wide + (tier - s.tiers + 1) * s.tier_step
        if s.round_base:
            r = (y1 - y0) / 2
            d.mirrored([(50 + w - r + r * math.sin(a), y0 + r - r * math.cos(a)) for a in (math.pi * i / 8 for i in range(9))])
        else:
            d.mirrored([(50 + w, y0), (50 + w, y1)])
    if rng.random() < 0.4:
        d.across(skirt_y - rng.uniform(2, 6), skirt * 0.8)


def _collar(d: _Drawing, y: float, half: float, width: float | None = None) -> None:
    s = d.style
    w = half * (width or s.collar_width)
    if s.collar == "disc":
        d.ellipse(50, y, w, s.rng.uniform(1.6, 3.4))
    elif s.collar == "point":  # Two arms that end in points, as in many printed diagrams.
        up, down = s.rng.uniform(0.5, 4), s.rng.uniform(2, 7)
        d.mirrored([(50 + half * 0.6, y - up), (50 + w, y + s.rng.uniform(-1, 2)), (50 + half * 0.6, y + down)])
    elif s.collar == "double":
        d.ellipse(50, y, w, 1.9)
        d.ellipse(50, y + 4, w * 1.15, 1.9)


def _pawn_with_arms(s: _Set) -> _Drawing:
    """The pawn of many printed books: a small ball, two arms that end in points, a waist, a broad foot."""
    d, rng = _Drawing(s), s.rng
    r = rng.uniform(5.5, 10)
    top = rng.uniform(7, 20) if rng.random() < 0.6 else rng.uniform(20, 34)  # Often as tall as the other pieces.
    y = top + r * rng.uniform(1.6, 2.0)
    arm, thick, droop = r * rng.uniform(1.6, 2.9), rng.uniform(3, 9), rng.uniform(-1, 9)
    waist_y, waist = y + thick + rng.uniform(5, 16), r * rng.uniform(0.5, 1.2)
    foot, bend = rng.uniform(17, 32), rng.choice([rng.uniform(0.35, 0.8), s.bend])  # A bell or a skirt.
    floor = s.bottom - (s.tier_height if s.lines else 0)
    skirt: Points = []
    for i in range(9):
        t = i / 8
        skirt.append((50 + waist + (foot - waist) * t ** bend, waist_y + (floor - waist_y) * t))
    blunt = rng.choice([0.0, 0.0, rng.uniform(1, 2.5)])  # The ends of the arms.
    d.mirrored([(50 + r * 0.7, y), (50 + arm, y + droop - blunt), (50 + arm, y + droop + blunt + 0.5),
                (50 + r * rng.uniform(0.7, 1.2), y + thick + droop * 0.4), *skirt])
    if s.lines:
        wide = foot * rng.uniform(1.0, 1.25)
        d.mirrored([(50 + wide, floor), (50 + wide, s.bottom)])
    d.ellipse(50, top + r, r, r * rng.uniform(0.9, 1.15))
    return d


def _turned_pawn(s: _Set) -> _Drawing:
    """A stack of discs and balls, as in old engravings."""
    d, rng = _Drawing(s), s.rng
    top, y = rng.uniform(14, 34), s.bottom
    foot = rng.uniform(15, 24)
    parts = []
    count = rng.randint(3, 5)
    left = s.bottom - top
    shares = [rng.uniform(0.6, 1.4) for _ in range(count)]
    for i, share in enumerate(shares):
        height = left * share / sum(shares)
        flat = i % 2 == 1
        half = foot * (1 - 0.5 * i / count) * (rng.uniform(0.75, 1.05) if flat else rng.uniform(0.55, 0.9))
        parts.append((y - height / 2, height * (0.36 if flat else 0.62), foot if i == 0 else half))
        y -= height
    d.mirrored([(50 + foot * 0.25, top + 6), (50 + foot * 0.45, s.bottom)])
    for y, ry, rx in parts:
        d.ellipse(50, min(y, s.bottom - ry), rx, ry)
    if rng.random() < 0.6:
        d.ellipse(50, top - 1, rng.uniform(1.8, 3.2), rng.uniform(1.8, 3.2))
    return d


def pawn(s: _Set) -> _Drawing:
    special = s.rng.random()
    if special < 0.33:
        return _pawn_with_arms(s)
    if special < 0.41:
        return _turned_pawn(s)
    d, rng = _Drawing(s), s.rng
    r = (rng.uniform(5.5, 8.5) if rng.random() < 0.2 else rng.uniform(8, 12.5)) * s.head
    top = rng.uniform(14, 40)
    tall = rng.uniform(0.85, 1.2)
    head = top + r * tall
    kind = rng.random()
    if kind < 0.2:  # A keyhole: the head goes over into the body.
        _body(d, head + r * 0.5, r * rng.uniform(0.45, 0.85), rng.uniform(0.75, 1.0))
        d.ellipse(50, head, r, r * tall)
    else:
        neck = r * rng.uniform(0.35, 0.8)
        y = head + r * tall * rng.uniform(0.75, 1.0)
        _body(d, y, neck, rng.uniform(0.7, 1.0))
        _collar(d, y + rng.uniform(0, 4), max(neck, r * 0.7))
        if kind > 0.9:
            d.mirrored([(50, top), (50 + r, head), (50, head + r * tall)])
        else:
            d.ellipse(50, head, r, r * tall)
        if rng.random() < 0.2:  # A small knob on the head.
            d.ellipse(50, top - 2, 2.6, 2.6)
    return d


def bishop(s: _Set) -> _Drawing:
    d, rng = _Drawing(s), s.rng
    top, low = rng.uniform(14, 26), rng.uniform(52, 66)
    w, peak = rng.uniform(13, 20) * s.head, rng.uniform(0.42, 0.75)
    foot = rng.uniform(0.35, 0.85)
    steps = 16
    mitre: Points = []
    power = rng.uniform(0.85, 1.35)  # Pointed: with a round top it would be a pawn.
    for i in range(steps + 1):
        t = i / steps
        half = w * math.sin(t / peak * math.pi / 2) ** power if t <= peak else w * (foot + (1 - foot) * math.cos((t - peak) / (1 - peak) * math.pi / 2))
        mitre.append((50 + half, top + (low - top) * t))
    curled = rng.random() < 0.3
    if curled:  # Two feet that curl outwards.
        y, reach, lift = s.bottom - rng.uniform(6, 10), rng.uniform(22, 36), rng.uniform(2, 6)
        d.mirrored([(50 + w * foot * 0.8, low), (50 + w * foot, low + 5), (53, y), (50 + reach * 0.4, y + 3 + lift * 0.4), (50 + reach * 0.8, y + 1), (50 + reach, y + 3),
                    (50 + reach, y + 7), (50 + reach * 0.75, y + 6), (50 + reach * 0.35, y + 9), (50, y + 4)])
    else:
        _body(d, low, w * foot * rng.uniform(0.6, 1.0))
    if s.collar != "none" or rng.random() < 0.4:
        for i in range(rng.choice([1, 1, 2])):
            d.ellipse(50, low + 1 + 5 * i, w * rng.uniform(0.7, 1.15), rng.uniform(1.6, 3))
    d.mirrored(mitre)
    knob = rng.choice([0, rng.uniform(2.5, 4), rng.uniform(3.5, 5.8)])
    if knob:
        d.ellipse(50, top - knob * 0.4, knob, knob)
    y = top + (low - top) * rng.uniform(0.45, 0.62)
    mark, size = rng.choice(["cross", "cross", "slit", "slit", "notch", "notch", "upright", "ring", "none"]), w * rng.uniform(0.32, 0.6)
    if mark in ("cross", "upright"):
        d.line((50, y - size * 1.2), (50, y + size * 1.2))
        if mark == "cross":
            d.line((50 - size, y - size * 0.2), (50 + size, y - size * 0.2))
    elif mark in ("slit", "notch"):
        angle, side = rng.uniform(0.6, 1.3), rng.choice([-1, 1])
        dx, dy = side * math.cos(angle), -math.sin(angle)
        x0, y0, reach = 50 - side * w * rng.uniform(-0.2, 0.3), y + rng.uniform(-2, 5), w * 1.7
        if mark == "slit":
            d.line((x0, y0), (x0 + dx * reach * 0.75, y0 + dy * reach * 0.75))
        else:
            half = rng.uniform(1.3, 3.2)
            d.holes.append(f"M{x0 - dy * half * 0.4:.2f} {y0 + dx * half * 0.4:.2f} L{x0 + dx * reach - dy * half:.2f} {y0 + dy * reach + dx * half:.2f} "
                           f"L{x0 + dx * reach + dy * half:.2f} {y0 + dy * reach - dx * half:.2f} L{x0 + dy * half * 0.4:.2f} {y0 - dx * half * 0.4:.2f} Z")
    elif mark == "ring":
        r = w * rng.uniform(0.3, 0.45)
        d.holes.append(f"M{50 - r:.2f} {y:.2f} A{r:.2f} {r:.2f} 0 1 0 {50 + r:.2f} {y:.2f} A{r:.2f} {r:.2f} 0 1 0 {50 - r:.2f} {y:.2f} Z")
    if rng.random() < 0.4:
        d.across(low - 5, w * foot)
    return d


def rook(s: _Set) -> _Drawing:
    d, rng = _Drawing(s), s.rng
    top, w = rng.uniform(16, 34), rng.uniform(15, 26)
    teeth, tooth, crown = rng.choice([3, 3, 3, 4, 5]), rng.uniform(4.5, 11), rng.uniform(5, 13)
    neck, foot = w * rng.uniform(0.55, 0.92), w * rng.uniform(0.7, 1.05)
    y0, y1 = top + tooth + crown, s.bottom - s.tiers * s.tier_height
    bow = rng.uniform(-2, 5)
    d.mirrored([(50 + neck + (foot - neck) * t - bow * math.sin(math.pi * t), y0 + (y1 - y0) * t) for t in (i / 8 for i in range(9))])
    for tier in range(s.tiers):
        half = max(foot, s.base) + (tier - s.tiers + 1) * s.tier_step
        a, b = y1 + tier * s.tier_height, y1 + (tier + 1) * s.tier_height
        d.mirrored([(50 + half, a), (50 + half, b)])
    gap = 2 * w / (teeth + (teeth - 1) * rng.uniform(0.4, 1.0))  # Width of a tooth.
    space = (2 * w - teeth * gap) / (teeth - 1)
    slope = rng.uniform(0, w - neck) if rng.random() < 0.6 else 0.0
    outline: Points = []
    for i in range(teeth):
        x = 50 - w + i * (gap + space)
        outline += [(x, top + tooth), (x, top), (x + gap, top), (x + gap, top + tooth)]
    d.polygon(outline + [(50 + w, top + tooth + crown * 0.4), (50 + w - slope, y0), (50 - w + slope, y0), (50 - w, top + tooth + crown * 0.4)])
    d.across(y0 + 1, neck)
    d.across(y1 - 3, foot * 0.9)
    if rng.random() < 0.15:  # Bricks.
        rows = rng.randint(3, 5)
        for i in range(1, rows):
            y = y0 + (y1 - y0) * i / rows
            d.line((50 - neck * 0.85, y), (50 + neck * 0.85, y))
            for k in range(-1, 2):
                x = 50 + (k + 0.5 * (i % 2)) * neck * 0.6
                d.line((x, y), (x, y - (y1 - y0) / rows))
    elif rng.random() < 0.15:  # A gate.
        d.line((46, y1), (46, y1 - 12), (50, y1 - 16), (54, y1 - 12), (54, y1))
    return d


def _crown(d: _Drawing, count: int, wide: float, low: float, tip: float, drop: float, depth: float, floor: float, curved: float) -> Points:
    """The outline of a crown with points; returns the tips."""
    tips = [(50 + wide * (2 * i / (count - 1) - 1), tip + drop * abs(2 * i / (count - 1) - 1) ** 1.6) for i in range(count)]
    path = f"M{50 - low:.2f} {floor:.2f} L{tips[0][0]:.2f} {tips[0][1]:.2f}"
    for a, b in zip(tips, tips[1:]):
        x, y = (a[0] + b[0]) / 2, max(a[1], b[1]) + depth
        x = 50 + (x - 50) * (1 - 0.18 * (depth / 25))
        path += f" Q{a[0] + (x - a[0]) * curved:.2f} {y:.2f} {x:.2f} {y:.2f} Q{b[0] + (x - b[0]) * curved:.2f} {y:.2f} {b[0]:.2f} {b[1]:.2f}"
    d.parts.append(path + f" L{50 + low:.2f} {floor:.2f} Z")
    return tips


def _drum(d: _Drawing, top: float) -> float:
    """The upper part of a turned king or queen: a narrow drum on a stem. Returns half of its width."""
    s, rng = d.style, d.style.rng
    half, low = rng.uniform(12, 19), rng.uniform(8, 14)
    floor = top + rng.uniform(16, 30)
    _body(d, floor, low * rng.uniform(0.6, 1.0))
    belly = rng.uniform(-2, 3)
    d.mirrored([(50 + half + (low - half) * t + belly * math.sin(math.pi * t), top + (floor - top) * t) for t in (i / 6 for i in range(7))])
    for i in range(rng.choice([1, 1, 2])):
        d.ellipse(50, floor + 1 + 5 * i, low * rng.uniform(1.0, 1.5), rng.uniform(1.6, 3.2))
    if rng.random() < 0.5:
        d.across(top + rng.uniform(4, 9), half * 0.9)
    return half


def _spikes(d: _Drawing) -> None:
    """A plain queen: straight spikes without balls, almost down to the base."""
    s, rng = d.style, d.style.rng
    count, wide, low = rng.choice([3, 3, 4, 5]), rng.uniform(26, 36), rng.uniform(13, 21)
    tip, floor, blunt = rng.uniform(13, 24), s.bottom - rng.choice([0, s.tier_height]), rng.uniform(0.5, 2.5)
    valley = tip + (floor - tip) * rng.uniform(0.45, 0.85)
    drop = rng.uniform(-3, 8)
    outline: Points = [(50 - low, floor)]
    for i in range(count):
        t = 2 * i / (count - 1) - 1
        x, y = 50 + wide * t, tip + drop * abs(t)
        outline += [(x - blunt, y), (x + blunt, y)]
        if i + 1 < count:
            outline.append((50 + (wide * 0.3 + low * 0.5) * (t + 1 / (count - 1)), valley))
    d.polygon(outline + [(50 + low, floor)])
    if floor < s.bottom:
        d.mirrored([(50 + low * 1.1, floor), (50 + low * 1.1, s.bottom)])


def queen(s: _Set) -> _Drawing:
    d, rng = _Drawing(s), s.rng
    special = rng.random()
    if special < 0.16:
        top = rng.uniform(24, 36)
        half = _drum(d, top)
        spread, high = half * rng.uniform(0.95, 1.3), rng.uniform(6, 14)
        tips = _crown(d, rng.choice([4, 5, 6, 7, 8]), spread, half * 0.95, top - high, rng.uniform(-2, 3), high * rng.uniform(0.5, 0.9), top + 1, rng.choice([1.0, 0.6]))
        if s.balls and rng.random() < 0.4:
            for x, y in tips:
                d.ellipse(x, y, s.balls * 0.55, s.balls * 0.55)
        elif rng.random() < 0.3:
            d.ellipse(50, top - high, 3.6, 3.6)
        return d
    if special < 0.26:
        _spikes(d)
        return d
    count = rng.choice([3, 4, 5, 5, 5, 6, 7, 8, 9])
    narrow = rng.random() < 0.25  # A cup on a stem.
    wide = rng.uniform(14, 21) if narrow else rng.uniform(23, 36)
    tip, drop = rng.uniform(15, 27), rng.uniform(0, 13)
    floor = rng.uniform(38, 48) if narrow else rng.uniform(56, 69)
    low = wide * rng.uniform(0.5, 0.85) if narrow else rng.uniform(13, 21)
    depth = rng.uniform(4, 10) if narrow else rng.uniform(10, 27) * (0.75 if count > 5 else 1.0)
    depth = min(depth, floor - tip - drop - 3)
    _body(d, floor, low * (rng.uniform(0.4, 0.7) if narrow else rng.uniform(0.8, 1.0)))
    tips = _crown(d, count, wide, low, tip, drop, max(3, depth), floor, rng.choice([1.0, 1.0, 0.75, 0.55]))
    if s.balls and not (narrow and count > 5):
        r = s.balls * (0.75 if count > 6 else 1.0)
        for x, y in tips:
            d.ellipse(x, y - r * 0.5, r, r)
    elif rng.random() < 0.3:
        d.ellipse(50, tip - 2 if count % 2 else tip + depth - 3, 4, 4)
    for i in range(rng.choice([0, 1, 1, 2])):
        d.across(floor + 1 + 5 * i, low * 0.9)
    return d


def king(s: _Set) -> _Drawing:
    d, rng = _Drawing(s), s.rng
    arm, thick, tip = rng.uniform(4.5, 9), rng.uniform(1.2, 4), rng.uniform(7, 15)
    kind = rng.choice(["lobes", "lobes", "lobes", "lobes", "box", "box", "dome", "points", "steps", "drum", "drum", "frame"])
    crown = tip + arm * 2 + rng.uniform(0, 4)  # Where the crown starts.
    floor = rng.uniform(58, 71)
    low = rng.uniform(13, 21)
    if kind == "drum":
        _drum(d, crown)
    elif kind != "frame":
        _body(d, floor, low * rng.uniform(0.85, 1.0))
    cap = rng.random()
    if cap < 0.18:  # A box with an X, as in many printed books.
        half = rng.uniform(4.5, 7.5)
        d.mirrored([(50 + half, tip), (50 + half * rng.uniform(0.7, 1.0), tip + half * 2), (50 + half * 0.7, crown + 3)])
        x, y = half * 0.55, tip + half
        d.line((50 - x, y - x), (50 + x, y + x))
        d.line((50 - x, y + x), (50 + x, y - x))
    elif cap < 0.45:
        y = tip + arm * 0.9
        d.bars.append(f"M50 {tip:.2f} L50 {crown + 3:.2f} M{50 - arm:.2f} {y:.2f} L{50 + arm:.2f} {y:.2f}")
    else:
        flare = rng.uniform(0, 2.5)
        y = tip + arm * rng.uniform(0.7, 1.05)
        d.mirrored([(50 + thick + flare, tip), (50 + thick, y - thick), (50 + arm, y - thick - flare * 0.6), (50 + arm, y + thick + flare * 0.6), (50 + thick, y + thick),
                    (50 + thick + flare, crown + 3)])
    if kind == "frame":  # Only the edges of the crown and a bar in the middle.
        wide, thick, shoulder = rng.uniform(24, 37), rng.uniform(4, 7.5), crown + rng.uniform(4, 20)
        floor = s.bottom - rng.choice([0, s.tier_height])
        low = rng.uniform(15, 23)
        d.mirrored([(50, crown), (50 + wide, shoulder), (50 + low, floor)])
        inner = [(50 + thick * 0.5, crown + thick * 1.2), (50 + wide - thick * 1.4, shoulder + thick * 0.7), (50 + low - thick, floor - thick), (50 + thick * 0.7, floor - thick)]
        for side in (inner, [(100 - x, y) for x, y in inner]):
            d.holes.append("M" + " L".join(f"{x:.2f} {y:.2f}" for x, y in side) + " Z")
        if floor < s.bottom:
            d.mirrored([(50 + low * 1.1, floor), (50 + low * 1.1, s.bottom)])
        return d
    if kind == "drum":
        return d
    if kind == "lobes":
        wide, dip = rng.uniform(21, 35), rng.uniform(2, 14)
        high = crown + rng.uniform(-1, 5)
        d.parts.append(f"M50 {high + dip:.2f} C{50 + wide * 0.3:.2f} {high - 5:.2f} {50 + wide * 1.05:.2f} {high - 6:.2f} {50 + wide:.2f} {high + (floor - high) * 0.45:.2f} "
                       f"C{50 + wide * 0.95:.2f} {floor - 8:.2f} {50 + low:.2f} {floor - 6:.2f} {50 + low:.2f} {floor:.2f} L{50 - low:.2f} {floor:.2f} "
                       f"C{50 - low:.2f} {floor - 6:.2f} {50 - wide * 0.95:.2f} {floor - 8:.2f} {50 - wide:.2f} {high + (floor - high) * 0.45:.2f} "
                       f"C{50 - wide * 1.05:.2f} {high - 6:.2f} {50 - wide * 0.3:.2f} {high - 5:.2f} 50 {high + dip:.2f} Z")
        if rng.random() < 0.55:
            d.line((50, high + dip), (50, floor - 3))
        if rng.random() < 0.3:  # A smaller line inside each lobe.
            for side in (-1, 1):
                d.line((50 + side * 4, floor - 7), (50 + side * wide * 0.55, high + (floor - high) * 0.6), (50 + side * wide * 0.5, high + 6), (50 + side * 6, high + dip + 6))
        if rng.random() < 0.3:
            d.mirrored([(50, crown - 1), (50 + rng.uniform(3, 7), high + dip), (50, high + dip + 14)])
    elif kind == "box":
        wide = rng.uniform(15, 28)
        peak = rng.uniform(0, 7)
        d.mirrored([(50, crown), (50 + wide, crown + peak), (50 + low, floor)])
    elif kind == "dome":
        wide = rng.uniform(16, 26)
        d.mirrored([(50 + wide * math.sin(a), crown + (floor - crown) * 0.6 * (1 - math.cos(a))) for a in (math.pi / 2 * i / 8 for i in range(9))] + [(50 + low, floor)])
    elif kind == "points":
        tips = _crown(d, rng.choice([4, 5, 5, 6, 7]), rng.uniform(22, 34), low, crown + 1, rng.uniform(-3, 7), rng.uniform(5, 15), floor, rng.choice([1.0, 0.7]))
        if s.balls and rng.random() < 0.4:
            for x, y in tips:
                d.ellipse(x, y, s.balls * 0.7, s.balls * 0.7)
    else:
        wide = rng.uniform(13, 20)
        middle = (crown + floor) / 2
        d.mirrored([(50 + wide * 0.75, middle - 2), (50 + low * 0.8, floor)])
        d.mirrored([(50 + wide, crown), (50 + wide * 0.8, middle)])
    if rng.random() < 0.12:  # An open crown: one can look through it.
        rx, ry, y = rng.uniform(4, 9), (floor - crown) * rng.uniform(0.18, 0.28), (crown + floor) / 2 + 2
        for x in (50,) if rng.random() < 0.5 else (50 - rx * 1.3, 50 + rx * 1.3):
            d.holes.append(f"M{x - rx:.2f} {y:.2f} A{rx:.2f} {ry:.2f} 0 1 0 {x + rx:.2f} {y:.2f} A{rx:.2f} {ry:.2f} 0 1 0 {x - rx:.2f} {y:.2f} Z")
    for i in range(rng.choice([0, 1, 1, 2])):
        d.across(floor + 1 + 5 * i, low * 0.9)
    return d


# Outlines of horses from the chest over the muzzle and the ears to the back, facing left.
_HORSES: list[Points] = [
    [(30, 80), (32, 70), (41, 59), (45, 50), (37, 52), (29, 57), (23, 53), (22, 46), (28, 36), (35, 27), (37, 17), (45, 23), (58, 24), (69, 34), (75, 50), (75, 66), (73, 80)],
    [(31, 80), (33, 70), (44, 56), (46, 47), (31, 50), (22, 50), (20, 42), (33, 30), (41, 16), (46, 22), (60, 27), (71, 40), (74, 60), (71, 80)],
    [(28, 80), (31, 66), (43, 53), (28, 55), (18, 48), (24, 33), (36, 24), (40, 13), (50, 17), (64, 24), (75, 38), (80, 58), (78, 80)],
    [(33, 80), (36, 66), (42, 55), (31, 60), (24, 56), (27, 44), (36, 28), (47, 20), (60, 23), (68, 33), (70, 47), (65, 60), (67, 80)],
    [(30, 80), (30, 64), (48, 54), (48, 47), (24, 47), (24, 32), (36, 24), (38, 17), (62, 17), (72, 30), (72, 80)],
    [(34, 80), (40, 65), (44, 52), (36, 47), (24, 49), (20, 42), (34, 30), (38, 20), (42, 26), (48, 16), (52, 25), (64, 34), (70, 48), (68, 64), (70, 80)],
    [(27, 80), (30, 68), (39, 58), (43, 49), (33, 48), (22, 54), (17, 46), (25, 32), (33, 22), (41, 20), (43, 12), (49, 19), (62, 22), (73, 33), (80, 52), (80, 80)],
    [(36, 80), (38, 64), (46, 50), (38, 44), (28, 46), (23, 40), (30, 28), (43, 20), (57, 22), (67, 34), (68, 50), (62, 62), (66, 80)],
]


def knight(s: _Set) -> _Drawing:
    d, rng = _Drawing(s), s.rng
    height = s.tiers * s.tier_height
    floor = s.bottom - height
    points = [(x + rng.gauss(0, 1.6), y + rng.gauss(0, 1.6)) for x, y in rng.choice(_HORSES)]
    width, top = rng.uniform(0.85, 1.12), rng.uniform(12, 26)
    first = min(y for _, y in points)
    points = [(50 + (x - 50) * width, top + (y - first) / (80 - first) * (floor - top)) for x, y in points]
    if rng.random() < 0.7:  # Curves through the corners.
        path = f"M{points[0][0]:.2f} {points[0][1]:.2f}"
        k = rng.uniform(0.1, 0.19)
        for i in range(len(points) - 1):
            p, a, b, n = points[max(0, i - 1)], points[i], points[i + 1], points[min(len(points) - 1, i + 2)]
            path += (f" C{a[0] + (b[0] - p[0]) * k:.2f} {a[1] + (b[1] - p[1]) * k:.2f} {b[0] - (n[0] - a[0]) * k:.2f} {b[1] - (n[1] - a[1]) * k:.2f} {b[0]:.2f} {b[1]:.2f}")
        d.parts.append(path + " Z")
    else:
        d.polygon(points)
    for tier in range(s.tiers):
        half = s.base * 1.02 + (tier - s.tiers + 1) * s.tier_step
        d.mirrored([(50 + half, floor + tier * s.tier_height), (50 + half, floor + (tier + 1) * s.tier_height)])
    ear = min(points, key=lambda p: p[1])
    if rng.random() < 0.7:
        x, y = ear[0] - rng.uniform(-3, 3), ear[1] + rng.uniform(13, 18)
        d.line((x, y), (x + 0.6, y + 0.6))
    if s.lines and rng.random() < 0.7:  # The mane.
        back = points[-5:]
        inset = rng.uniform(4, 9)
        d.line(*[(x - inset, y + 2) for x, y in back])
    if rng.random() < 0.35:
        muzzle = min(points, key=lambda p: p[0])
        d.line((muzzle[0] + 3, muzzle[1] + 2), (muzzle[0] + rng.uniform(9, 15), muzzle[1] + rng.uniform(-2, 3)))
    return d


def draw_set(rng: random.Random) -> dict[str, tuple[str, str]]:
    """The six pieces of an invented set, each as (white with black lines, black with white lines)."""
    style = _Set(rng)
    drawn = {"P": pawn(style), "N": knight(style), "B": bishop(style), "R": rook(style), "Q": queen(style), "K": king(style)}
    return {role: (d.svg(False), d.svg(True)) for role, d in drawn.items()}
