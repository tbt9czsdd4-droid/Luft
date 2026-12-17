#!/usr/bin/env python3
"""Regenerate platform icon assets (PNG, ICO, ICNS) from assets/icons/luft.svg.

Requires ImageMagick (`magick` with RSVG) or `rsvg-convert`, plus Python 3.
"""

from __future__ import annotations

import os
import shutil
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ICONS_DIR = ROOT / "assets" / "icons"
SVG_PATH = ICONS_DIR / "luft.svg"
PNG_DIR = ICONS_DIR / "png"
ICO_PATH = ICONS_DIR / "luft.ico"
ICNS_PATH = ICONS_DIR / "luft.icns"

# Linux freedesktop hicolor sizes (also used to build .ico and .icns).
HICOLOR_SIZES = [16, 32, 48, 64, 128, 256, 512]
# Windows multi-resolution .ico sizes.
ICO_SIZES = [16, 24, 32, 48, 64, 128, 256]
# macOS .icns PNG chunk types (1x and @2x Retina).
ICNS_CHUNKS: list[tuple[bytes, int]] = [
    (b"icp4", 16),
    (b"icp5", 32),
    (b"icp6", 64),
    (b"ic07", 128),
    (b"ic08", 256),
    (b"ic09", 512),
    (b"ic10", 1024),
    (b"ic11", 32),   # 16x16@2x
    (b"ic12", 64),   # 32x32@2x
    (b"ic13", 256),  # 128x128@2x
    (b"ic14", 512),  # 256x256@2x
]


def render_png(svg: Path, size: int, out_path: Path) -> None:
    """Render SVG to a transparent RGBA PNG of `size x size` pixels."""
    if shutil.which("rsvg-convert"):
        subprocess.run(
            ["rsvg-convert", "-w", str(size), "-h", str(size), "-o", str(out_path), str(svg)],
            check=True,
        )
        return

    magick = shutil.which("magick")
    if not magick:
        raise RuntimeError("Neither `rsvg-convert` nor ImageMagick `magick` was found on PATH.")

    # Render at 1024x1024 (density 192 for 512x512 SVG viewBox) then Lanczos-downsample
    # for crisp anti-aliasing at small sizes.
    cmd = [
        magick,
        "-background",
        "none",
        "-density",
        "192",
        f"RSVG:{svg}",
    ]
    if size != 1024:
        cmd.extend(["-filter", "Lanczos", "-resize", f"{size}x{size}"])
    cmd.extend(["-strip", f"PNG32:{out_path}"])
    subprocess.run(cmd, check=True)


def build_ico(png_bytes_by_size: dict[int, bytes], out_path: Path) -> None:
    """Pack PNG frames into a standard Win32 multi-resolution .ico file."""
    entries: list[tuple[int, bytes]] = [(s, png_bytes_by_size[s]) for s in ICO_SIZES]
    header = struct.pack("<HHH", 0, 1, len(entries))
    offset = 6 + 16 * len(entries)
    directory = bytearray()
    payloads = bytearray()

    for size, data in entries:
        dim = 0 if size >= 256 else size
        directory.extend(
            struct.pack(
                "<BBBBHHII",
                dim,         # bWidth (0 = 256)
                dim,         # bHeight (0 = 256)
                0,           # bColorCount
                0,           # bReserved
                1,           # wPlanes
                32,          # wBitCount
                len(data),   # dwBytesInRes
                offset,      # dwImageOffset
            )
        )
        payloads.extend(data)
        offset += len(data)

    out_path.write_bytes(header + bytes(directory) + bytes(payloads))


def build_icns(png_bytes_by_size: dict[int, bytes], out_path: Path) -> None:
    """Pack PNG chunks into an Apple .icns file (macOS 10.7+ PNG chunks)."""
    body = bytearray()
    for chunk_type, size in ICNS_CHUNKS:
        data = png_bytes_by_size[size]
        body.extend(chunk_type)
        body.extend(struct.pack(">I", 8 + len(data)))
        body.extend(data)

    total_len = 8 + len(body)
    out_path.write_bytes(b"icns" + struct.pack(">I", total_len) + bytes(body))


def main() -> int:
    if not SVG_PATH.is_file():
        print(f"Missing master SVG: {SVG_PATH}", file=sys.stderr)
        return 1

    PNG_DIR.mkdir(parents=True, exist_ok=True)
    needed_sizes = sorted(set(HICOLOR_SIZES) | set(ICO_SIZES) | {s for _, s in ICNS_CHUNKS})
    png_bytes: dict[int, bytes] = {}

    with tempfile.TemporaryDirectory(prefix="luft-icons-") as tmp:
        tmp_dir = Path(tmp)
        for size in needed_sizes:
            target = (
                PNG_DIR / f"luft-{size}.png"
                if size in HICOLOR_SIZES
                else tmp_dir / f"luft-{size}.png"
            )
            render_png(SVG_PATH, size, target)
            png_bytes[size] = target.read_bytes()

    build_ico(png_bytes, ICO_PATH)
    build_icns(png_bytes, ICNS_PATH)

    print(f"Generated {len(HICOLOR_SIZES)} PNGs in {PNG_DIR.relative_to(ROOT)}")
    print(f"Generated {ICO_PATH.relative_to(ROOT)} ({ICO_PATH.stat().st_size} bytes)")
    print(f"Generated {ICNS_PATH.relative_to(ROOT)} ({ICNS_PATH.stat().st_size} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
