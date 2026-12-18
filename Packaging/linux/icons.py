#!/usr/bin/env python3
"""Les icônes de Fouine.icns, en PNG rangés à la manière de hicolor : <dossier>/<N>x<N>/apps/<nom>.png.

Usage : icons.py Fouine.icns <dossier> <nom>
"""
import struct
import sys
from pathlib import Path

SIZES = {32, 64, 128, 256, 512}


def main(icns: Path, out: Path, name: str) -> None:
    data = icns.read_bytes()
    if data[:4] != b"icns":
        sys.exit(f"{icns}: not an icns file")
    at, done = 8, set()
    while at + 8 <= len(data):
        length = struct.unpack(">I", data[at + 4:at + 8])[0]
        body = data[at + 8:at + length]
        at += max(length, 8)
        # Les entrées modernes sont des PNG entiers ; leur taille est dans l'en-tête IHDR.
        if body[:8] != b"\x89PNG\r\n\x1a\n":
            continue
        width, height = struct.unpack(">II", body[16:24])
        if width != height or width not in SIZES or width in done:
            continue
        target = out / f"{width}x{width}" / "apps" / f"{name}.png"
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(body)
        done.add(width)
    missing = SIZES - done
    if missing:
        sys.exit(f"{icns}: no PNG of size {sorted(missing)}")


if __name__ == "__main__":
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    main(Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3])
