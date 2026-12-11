#!/usr/bin/env python3
"""Packs PNG images into one Windows .ico file, each image stored as a PNG.

    python3 ico.py <out.ico> <image.png>...

The size of each entry is read from the PNG's header. Windows Vista and newer
read PNG images inside an ICO at every size. Standard library only, like
crates/koopagit-explorer/icons/generate.py.
"""

import struct
import sys
from pathlib import Path

PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"


def png_size(data):
    """The (width, height) in a PNG's IHDR chunk."""
    if data[:8] != PNG_SIGNATURE or data[12:16] != b"IHDR":
        raise ValueError("not a PNG image")
    return struct.unpack(">II", data[16:24])


def pack(images):
    """The bytes of an ICO holding `images` (PNG bytes), smallest first."""
    entries = sorted(((png_size(d), d) for d in images), key=lambda e: e[0][0])
    header = struct.pack("<HHH", 0, 1, len(entries))
    offset = len(header) + 16 * len(entries)
    directory = b""
    for (w, h), data in entries:
        if w > 256 or h > 256:
            raise ValueError(f"{w}x{h} is larger than an ICO entry can be")
        # 0 means 256 in the one-byte width and height fields.
        directory += struct.pack("<BBBBHHII", w % 256, h % 256, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
    return header + directory + b"".join(d for _, d in entries)


def main(argv):
    if len(argv) < 3:
        print(__doc__.strip().splitlines()[2].strip(), file=sys.stderr)
        return 2
    out = Path(argv[1])
    out.write_bytes(pack([Path(p).read_bytes() for p in argv[2:]]))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
