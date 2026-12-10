#!/usr/bin/env python3
"""Generates the Explorer overlay icons <Name>Icon.ico next to this script.

Each icon is the badge of the Nautilus emblems
(integrations/nautilus/emblems/emblem-koopagit-<id>.svg): a filled circle in
the emblem's colour, a white ring and a white glyph. The colour is read from
the SVG, so the palette has one source. The glyphs are drawn from strokes,
arcs and rectangles, not from a font, so every machine makes the same bytes.

An overlay icon is a full-size, mostly transparent image drawn over the
item's icon: the badge sits in the bottom-left corner, 9/16 of the image wide.
Sizes 16, 24, 32 and 48 px are 32-bit DIBs; 256 px is a PNG.

    python3 generate.py          write the nine files
    python3 generate.py --check  exit 1 when a committed file differs

--check compares the images, not the compressed bytes: zlib builds (zlib,
zlib-ng) compress the same PNG data differently.

Standard library only.
"""

import math
import re
import struct
import sys
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent
EMBLEMS = HERE.parents[2] / "integrations" / "nautilus" / "emblems"

# (Overlay::icon_name, Overlay::id), in Overlay::ALL order.
OVERLAYS = [
    ("Conflict", "conflict"),
    ("Modified", "modified"),
    ("Deleted", "deleted"),
    ("ReadOnly", "readonly"),
    ("Locked", "locked"),
    ("Added", "added"),
    ("Normal", "normal"),
    ("Ignored", "ignored"),
    ("Unversioned", "unversioned"),
]

SIZES = [16, 24, 32, 48, 256]
PNG_SIZES = {256}
BADGE = 9 / 16  # badge diameter, as a share of the image
RING = 1.5  # ring width, in badge units (the badge is 16 units wide)
SAMPLES = 4  # 4x4 coverage samples per pixel
WHITE = (255, 255, 255)

# ---- glyphs, in badge units: 16 x 16, centre (8, 8), y down ----------------


def seg_dist(px, py, ax, ay, bx, by):
    """Distance from (px, py) to the segment a-b."""
    dx, dy = bx - ax, by - ay
    t = ((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)
    t = max(0.0, min(1.0, t))
    return math.hypot(px - (ax + t * dx), py - (ay + t * dy))


def arc_dist(px, py, cx, cy, r, start, sweep):
    """Distance to an arc from angle `start` (degrees, counter-clockwise, y up)
    over `sweep` degrees."""
    a = math.degrees(math.atan2(cy - py, px - cx))
    if (a - start) % 360 <= sweep:
        return abs(math.hypot(px - cx, py - cy) - r)
    ends = [start, start + sweep]
    return min(
        math.hypot(
            px - (cx + r * math.cos(math.radians(e))),
            py - (cy - r * math.sin(math.radians(e))),
        )
        for e in ends
    )


def stroke(*points, width):
    """A polyline of round-capped strokes."""
    segs = list(zip(points, points[1:]))
    half = width / 2
    return lambda x, y: any(seg_dist(x, y, *a, *b) <= half for a, b in segs)


def arc(cx, cy, r, start, sweep, width):
    return lambda x, y: arc_dist(x, y, cx, cy, r, start, sweep) <= width / 2


def dot(cx, cy, r):
    return lambda x, y: math.hypot(x - cx, y - cy) <= r


def rect(x0, y0, x1, y1):
    return lambda x, y: x0 <= x <= x1 and y0 <= y <= y1


def union(*shapes):
    return lambda x, y: any(s(x, y) for s in shapes)


def asterisk():
    arms = []
    for deg in (90, 30, -30):
        dx = 3.6 * math.cos(math.radians(deg))
        dy = 3.6 * math.sin(math.radians(deg))
        arms.append(stroke((8 - dx, 8 + dy), (8 + dx, 8 - dy), width=1.7))
    return union(*arms)


GLYPHS = {
    "Conflict": union(stroke((8, 4.2), (8, 8.8), width=2.0), dot(8, 11.6, 1.15)),
    "Modified": asterisk(),
    "Deleted": union(
        stroke((5.2, 5.2), (10.8, 10.8), width=1.9),
        stroke((10.8, 5.2), (5.2, 10.8), width=1.9),
    ),
    "ReadOnly": union(
        stroke((5.8, 4.2), (5.8, 11.8), width=1.7),
        stroke((5.8, 4.2), (8.2, 4.2), width=1.7),
        arc(8.2, 6.2, 2.0, -90, 180, 1.7),
        stroke((8.2, 8.2), (5.8, 8.2), width=1.7),
        stroke((7.9, 8.2), (10.3, 11.8), width=1.7),
    ),
    "Locked": rect(5.0, 5.0, 11.0, 11.0),
    "Added": union(
        stroke((8, 4.4), (8, 11.6), width=2.0),
        stroke((4.4, 8), (11.6, 8), width=2.0),
    ),
    "Normal": stroke((4.8, 8.4), (7.1, 10.7), (11.3, 5.4), width=1.9),
    "Ignored": union(
        arc(8, 8, 3.1, 0, 360, 1.4),
        stroke((5.0, 11.0), (11.0, 5.0), width=1.4),
    ),
    "Unversioned": union(
        arc(8, 6.3, 2.2, -45, 225, 1.7),
        stroke((9.56, 7.86), (8, 9.3), (8, 10.0), width=1.7),
        dot(8, 12.1, 1.05),
    ),
}

# ---- rendering ---------------------------------------------------------------


def colour_of(overlay_id):
    svg = (EMBLEMS / f"emblem-koopagit-{overlay_id}.svg").read_text(encoding="utf-8")
    m = re.search(r'<circle[^>]*fill="#([0-9a-fA-F]{6})"', svg)
    if not m:
        raise SystemExit(f"no circle fill in emblem-koopagit-{overlay_id}.svg")
    h = m.group(1)
    return tuple(int(h[i : i + 2], 16) for i in (0, 2, 4))


def render(size, fill, glyph):
    """RGBA rows, top first: a list of `size` lists of (r, g, b, a)."""
    diameter = size * BADGE
    unit = diameter / 16  # pixels per badge unit
    top = size - diameter
    transparent = (0, 0, 0, 0)
    rows = [[transparent] * size for _ in range(size)]
    reach = math.ceil(diameter)
    for py in range(max(0, math.floor(top)), size):
        for px in range(min(size, reach)):
            hits = 0
            sums = [0, 0, 0]
            for sy in range(SAMPLES):
                for sx in range(SAMPLES):
                    x = (px + (sx + 0.5) / SAMPLES) / unit
                    y = (py + (sy + 0.5) / SAMPLES - top) / unit
                    r = math.hypot(x - 8, y - 8)
                    if r > 8:
                        continue
                    colour = WHITE if r >= 8 - RING or glyph(x, y) else fill
                    hits += 1
                    for c in range(3):
                        sums[c] += colour[c]
            if hits:
                alpha = round(255 * hits / SAMPLES**2)
                rows[py][px] = tuple(round(s / hits) for s in sums) + (alpha,)
    return rows


def dib(size, rows):
    header = struct.pack("<IiiHHIIiiII", 40, size, size * 2, 1, 32, 0, 0, 0, 0, 0, 0)
    pixels = b"".join(
        bytes((b, g, r, a)) for row in reversed(rows) for (r, g, b, a) in row
    )
    mask_row = ((size + 31) // 32) * 4
    mask = bytes(mask_row * size)
    header = header[:20] + struct.pack("<I", len(pixels) + len(mask)) + header[24:]
    return header + pixels + mask


def png(size, rows):
    def chunk(kind, data):
        return (
            struct.pack(">I", len(data))
            + kind
            + data
            + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
        )

    raw = b"".join(b"\x00" + bytes(v for px in row for v in px) for row in rows)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


def icon(name, overlay_id):
    fill = colour_of(overlay_id)
    glyph = GLYPHS[name]
    images = []
    for size in SIZES:
        rows = render(size, fill, glyph)
        images.append((size, png(size, rows) if size in PNG_SIZES else dib(size, rows)))
    out = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    for size, data in images:
        side = 0 if size >= 256 else size
        out += struct.pack("<BBBBHHII", side, side, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
    return out + b"".join(data for _, data in images)


def canonical(ico):
    """The ICO with each PNG entry's IDAT data decompressed, for --check."""
    count = struct.unpack_from("<H", ico, 4)[0]
    parts = [ico[:6]]
    for i in range(count):
        entry = ico[6 + 16 * i : 22 + 16 * i]
        size, offset = struct.unpack_from("<II", entry, 8)
        image = ico[offset : offset + size]
        if image.startswith(b"\x89PNG"):
            idat, at = b"", 8
            while at < len(image):
                length = struct.unpack_from(">I", image, at)[0]
                kind = image[at + 4 : at + 8]
                data = image[at + 8 : at + 8 + length]
                idat += data if kind == b"IDAT" else b""
                parts.append(kind + (data if kind == b"IHDR" else b""))
                at += 12 + length
            image = zlib.decompress(idat)
            entry = entry[:8]
        parts.append(entry)
        parts.append(image)
    return parts


def main(argv):
    check = "--check" in argv[1:]
    differ = []
    for name, overlay_id in OVERLAYS:
        path = HERE / f"{name}Icon.ico"
        data = icon(name, overlay_id)
        if check:
            try:
                same = canonical(path.read_bytes()) == canonical(data)
            except (OSError, struct.error, zlib.error):
                same = False
            if not same:
                differ.append(path.name)
        else:
            path.write_bytes(data)
    if differ:
        print("out of date: " + ", ".join(differ), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
