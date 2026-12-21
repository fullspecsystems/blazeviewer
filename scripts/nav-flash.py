"""Build matching folder and ZIP decks for frame-by-frame navigation checks (#214).

    python scripts/nav-flash.py target/nav-qa

Open cards, then cards.zip, sorted by name ascending. Only 001 is magenta.
Step from 010 to 080, reverse direction, hold to advance, and repeat during
resize. On a miss the old card can stay up. No third number should appear.
The eight blocks across the middle encode the number, least significant bit
on the left. Sample the red channel at the block centers (>128 means 1).
No fonts or dependencies required. Use a new output directory for each run.
"""

import argparse
from pathlib import Path
import struct
import zipfile
import zlib

DIGITS = (
    "75557", "26227", "71747", "71717", "55711",
    "74717", "74757", "71111", "75757", "75717",
)


def chunk(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))


def card(n, scale):
    # Indexed PNG. Enlarge whole rows so even the 4K set is cheap to generate.
    bg = (255, 0, 255) if n == 1 else (16, 60 + n * 59 % 95, 80 + n * 41 % 120)
    palette = bytes((*bg, 0, 0, 0, 255, 255, 255))
    width, height = 128 * scale, 72 * scale
    digits = [DIGITS[int(d)] for d in f"{n:03}"]
    rows = []
    for y in range(72):
        row = bytearray(128)
        if 32 <= y < 40:
            for i in range(8):
                row[16*i:16*i+16] = bytes([1 + ((n >> i) & 1)]) * 16
        elif 6 <= y < 26 or 46 <= y < 66:
            for i, digit in enumerate(digits):
                mask = int(digit[((y - 6) % 40) // 4])
                for bit in range(3):
                    if mask & (4 >> bit):
                        x = 42 + i * 16 + bit * 4
                        row[x:x+4] = b'\x02' * 4
        rows.append((b'\0' + b''.join(bytes([v]) * scale for v in row)) * scale)
    header = struct.pack(">IIBBBBB", width, height, 8, 3, 0, 0, 0)
    return (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', header) + chunk(b'PLTE', palette)
            + chunk(b'IDAT', zlib.compress(b''.join(rows), 1)) + chunk(b'IEND', b''))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--scale", type=int, choices=range(1, 33), default=10,
                        help="10 for 1280x720, 30 for 3840x2160")
    args = parser.parse_args()
    args.output.mkdir(parents=True)
    folder = args.output / 'cards'
    folder.mkdir()
    # Deliberately oppose storage order and name order.
    with zipfile.ZipFile(args.output / 'cards.zip', 'x', zipfile.ZIP_DEFLATED) as archive:
        for n in range(96, 0, -1):
            path = folder / f'{n:03}.png'
            path.write_bytes(card(n, args.scale))
            archive.write(path, path.name)


if __name__ == '__main__':
    main()
