"""Build matching folder and ZIP decks for frame-by-frame navigation checks (#214).

    python scripts/nav-flash.py target/nav-qa
    python scripts/nav-flash.py --check target/nav-qa/trace.log

Open cards, then cards.zip, sorted by name ascending. Only 001 is magenta.
Step from 010 to 080, reverse direction, hold to advance, and repeat during
resize. On a miss the old card can stay up. No third number should appear.
The eight blocks across the middle encode the number, least significant bit
on the left. Sample the red channel at the block centers (>128 means 1).
For the optional automated check, capture the viewer's stderr with
PB_DOOR_DIAG=1 while browsing only these cards. The trace includes names.
Checks renderer bindings on presented frames, not monitor scanout.
No fonts or dependencies required. Use a new output directory for each run.
"""

import argparse
from pathlib import Path
import re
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


def check(path):
    """Compare the actual texture with the last displayed card, even on a miss."""
    render = re.compile(r'\[door-diag\] render source=(\w+).* texture=(.*)')
    draw = re.compile(r'\[door-diag\] draw displayed=Some\((\d+)\) name=Some\(".*?'
                      r'(\d{3})\.(?:png|jpg)"\).* content_gen=(\d+) presented=true')
    bound = re.compile(r'item: (\d+), content_gen: (\d+)')
    checked = failures = 0
    live = pending = None
    with path.open(encoding='utf-8-sig', errors='replace') as log:
        for line_no, line in enumerate(log, 1):
            if match := render.search(line):
                pending = match.groups()
            elif '[door-diag] draw ' in line:
                frame, pending = pending, None
                match = draw.search(line)
                if not frame or not match:
                    continue
                item, card, generation = map(int, match.groups())
                source, texture = frame
                stamp = bound.search(texture)
                actual = tuple(map(int, stamp.groups())) if stamp else None
                # The startup image or a previous deck can legitimately stay
                # visible until the first resident frame of this deck lands.
                if live != generation:
                    if source != 'RingSlot':
                        continue
                    live = generation
                checked += 1
                if actual != (item, generation) or card != item + 1:
                    failures += 1
                    if failures <= 5:
                        print(f'Line {line_no}: card {card:03}, item {item}, '
                              f'generation {generation}, drew {source} {texture.strip()}')
    if not checked:
        raise SystemExit("No presented cards found. Check PB_DOOR_DIAG, build and UTF-8 input.")
    print(f'{checked} presented frames, {failures} mismatches')
    if failures:
        raise SystemExit(1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path, help="new output folder or existing trace with --check")
    parser.add_argument("--check", action="store_true", help="check a UTF-8 diagnostic trace")
    parser.add_argument("--scale", type=int, choices=range(1, 33), default=10,
                        help="10 for 1280x720, 30 for 3840x2160")
    args = parser.parse_args()
    if args.check:
        return check(args.path)
    args.path.mkdir(parents=True)
    folder = args.path / 'cards'
    folder.mkdir()
    # Deliberately oppose storage order and name order.
    with zipfile.ZipFile(args.path / 'cards.zip', 'x', zipfile.ZIP_DEFLATED) as archive:
        for n in range(96, 0, -1):
            path = folder / f'{n:03}.png'
            path.write_bytes(card(n, args.scale))
            archive.write(path, path.name)


if __name__ == '__main__':
    main()
