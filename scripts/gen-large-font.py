#!/usr/bin/env python3
"""Generate the face of the cutaway's double-size text from a pinned open
bitmap font: crates/pixtuoid-scene/fonts/terminus-bold-8x16.bin, and its license
beside it. Terminus Bold's 8x16 box is two of `display/text.rs`'s 4x8 cells
each way, so a line keeps its size whichever face draws it.

Usage: python3 scripts/gen-large-font.py

The format is gen-fonts.py's: the rows per glyph; a u16 LE glyph count n; n u16
LE code points, ascending; then n glyphs, a byte a row, the high bit leftmost.
"""

import hashlib
import io
import sys
import tarfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FONTS = ROOT / "crates/pixtuoid-scene/fonts"
VERSION = "4.49.1"
URL = (
    "https://downloads.sourceforge.net/project/terminus-font/"
    f"terminus-font-4.49/terminus-font-{VERSION}.tar.gz"
)
SHA256 = "d961c1b781627bf417f9b340693d64fc219e0113ad3a3af1a3424c7aa373ef79"
W, H = 8, 16
# ASCII, Latin, Greek and Cyrillic, punctuation, the icons' shapes.
RANGES = [
    (0x20, 0x7E),
    (0xA0, 0x24F),
    (0x370, 0x4FF),
    (0x2010, 0x205E),
    (0x25A0, 0x25FF),
]


def glyphs(bdf):
    """{code point: its H rows}, of a font whose every glyph fills its box."""
    found, cp, rows = {}, None, None
    for line in bdf.splitlines():
        key, _, rest = line.partition(" ")
        if key == "ENCODING":
            cp = int(rest)
        elif key == "BBX":
            assert rest.split()[:2] == [str(W), str(H)], rest
        elif key == "BITMAP":
            rows = []
        elif key == "ENDCHAR":
            found[cp], rows = bytes(rows), None
        elif rows is not None:
            rows.append(int(key, 16))
    return found


def main():
    with urllib.request.urlopen(URL, timeout=60) as r:
        data = r.read()
    if (got := hashlib.sha256(data).hexdigest()) != SHA256:
        sys.exit(f"{URL}: sha256 {got}, pinned {SHA256}")
    with tarfile.open(fileobj=io.BytesIO(data)) as tar:
        read = lambda name: tar.extractfile(f"terminus-font-{VERSION}/{name}").read()
        face, license_text = glyphs(read("ter-u16b.bdf").decode()), read("OFL.TXT")
    kept = sorted(cp for cp in face if any(lo <= cp <= hi for lo, hi in RANGES))
    out = bytearray([H]) + len(kept).to_bytes(2, "little")
    for cp in kept:
        out += cp.to_bytes(2, "little")
    for cp in kept:
        out += face[cp]
    (FONTS / "terminus-bold-8x16.bin").write_bytes(out)
    (FONTS / "OFL-Terminus.txt").write_bytes(license_text)
    print(f"{len(kept)} glyphs, {len(out)} bytes")


if __name__ == "__main__":
    main()
