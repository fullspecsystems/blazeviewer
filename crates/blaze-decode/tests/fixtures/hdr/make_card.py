#!/usr/bin/env python3
"""Write a synthetic HDR test card (task #146) as a 16-bit RGB PNG of flat grey patches.

Each patch is a known display brightness in nits, encoded with the exact PQ (SMPTE ST 2084)
or HLG (ARIB STD-B67, BT.2100 1000-nit OOTF) code value, and the PNG carries a `cICP` chunk
(BT.2020 primaries, the transfer, RGB, full range) so encoders that read it tag correctly.
The decoders under test must turn patch *k* back into `nits[k] / 203` (1.0 = 203-nit SDR
reference white, BT.2408) — see `hdr_audit.rs`.

Standard library only, so the card is independent of every decoder we test.

    make_card.py pq  out.png
    make_card.py hlg out.png
    make_card.py pq --yuv FRAMES [--bits 8|10] [--every N] OUT|-
    make_card.py pq --color out.png | --yuv ...

`--yuv` writes the card as raw limited-range BT.2020 YUV 4:2:0 frames (yuv420p10le, or
yuv420p for 8 bits) for an encoder to read: grey, so Y carries the code value and chroma is
neutral. ffmpeg's own RGB to 10-bit limited-range conversion scales by about 879.7 rather
than 876, which lands each patch 2 to 4 codes high, so the clips are made from these
frames. Down the last 12 columns runs a frame counter, eight 8-row cells with bit zero at the
top, black where frame // N has that bit set (see scripts/hdr/check.rs).

`--color` adds a row of six colour patches (`COLOR`) under the unchanged grey row. They test
what grey cannot: the BT.2020 to BT.709 primaries, the YUV matrix (the BT.2020
non-constant-luminance one, worked out here rather than by an encoder), the hue of a
highlight above reference white, and colour outside BT.709. Their HLG codes invert the
BT.2100 reference EOTF, whose OOTF scales all three channels by the scene luminance; a
per-channel curve agrees on grey but shows saturated colours a quarter or more too bright.
"""
import math
import struct
import sys
import zlib

# Keep in step with `PQ_NITS` / `HLG_NITS` in crates/blaze-decode/src/hdr_audit.rs.
PQ_NITS = [0, 100, 203, 400, 1000, 4000]
HLG_NITS = [0, 50, 100, 203, 400, 1000]
PATCH = 64  # px; even, and a whole number of 8x8 / 16x16 coding blocks

# The colour row: linear BT.709 display light in multiples of the 203-nit reference white,
# the scRGB value Blaze should show before any highlight roll-off. Keep in step with `COLOR`
# in crates/blaze-decode/src/hdr_audit.rs and scripts/hdr/measure.rs.
COLOR = [
    (0.75, 0.0, 0.0),  # BT.709 red, green and blue
    (0.0, 0.75, 0.0),
    (0.0, 0.0, 0.75),
    (0.6, 0.4, 0.3),  # a warm mid tone
    (2.4, 0.8, 0.0),  # orange above reference white
    (-0.3526, 0.6797, -0.0603),  # BT.2020 green at 0.6, outside BT.709
]
BT709 = [(0.64, 0.33), (0.30, 0.60), (0.15, 0.06)]
BT2020 = [(0.708, 0.292), (0.170, 0.797), (0.131, 0.046)]


def to_xyz(primaries, white=(0.3127, 0.3290)):
    """RGB to XYZ for primaries (x, y) and a white point, white at Y = 1."""
    m = [[(x / y, 1.0, (1 - x - y) / y)[i] for x, y in primaries] for i in range(3)]
    wx, wy = white
    scale = apply(inverse(m), (wx / wy, 1.0, (1 - wx - wy) / wy))
    return [[m[i][j] * scale[j] for j in range(3)] for i in range(3)]


def inverse(m):
    (a, b, c), (d, e, f), (g, h, i) = m
    det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g)
    return [
        [(e * i - f * h) / det, (c * h - b * i) / det, (b * f - c * e) / det],
        [(f * g - d * i) / det, (a * i - c * g) / det, (c * d - a * f) / det],
        [(d * h - e * g) / det, (b * g - a * h) / det, (a * e - b * d) / det],
    ]


def apply(m, v):
    return [sum(m[i][j] * v[j] for j in range(3)) for i in range(3)]


def to_2020(rgb):
    """Linear BT.709 to linear BT.2020, to four decimals like COLOR, so the last patch is
    exactly BT.2020 green (0, 0.6, 0) rather than carrying COLOR's rounding."""
    xyz = apply(to_xyz(BT709), rgb)
    return [max(0.0, round(v, 4)) for v in apply(inverse(to_xyz(BT2020)), xyz)]


def pq_encode(nits):
    """Inverse PQ EOTF: absolute luminance → code value in [0, 1]."""
    m1, m2 = 2610 / 16384, 2523 / 4096 * 128
    c1, c2, c3 = 3424 / 4096, 2413 / 4096 * 32, 2392 / 4096 * 32
    y = (nits / 10000) ** m1
    return ((c1 + c2 * y) / (1 + c3 * y)) ** m2


def hlg_oetf(scene):
    """The HLG OETF: scene light in [0, 1] → code value."""
    a, b, c = 0.17883277, 0.28466892, 0.55991073
    if scene <= 1 / 12:
        return math.sqrt(3 * scene)
    return a * math.log(12 * scene - b) + c


def hlg_encode(nits):
    """Inverse of the 1000-nit BT.2100 OOTF (gamma 1.2, black 0), then the HLG OETF.
    For a grey patch the luminance OOTF and the per-channel form agree."""
    return hlg_oetf((nits / 1000) ** (1 / 1.2))


def pq_rgb(rgb):
    """A linear BT.2020 colour in multiples of 203 nits → PQ R'G'B'."""
    return [pq_encode(203 * v) for v in rgb]


def hlg_rgb(rgb):
    """A linear BT.2020 colour in multiples of 203 nits → HLG R'G'B', through the BT.2100
    1000-nit OOTF: display light = Ys^0.2 × scene light per channel, with Ys the scene
    luminance, so scene light = display light × Yd^(-0.2 / 1.2)."""
    fd = [203 * v / 1000 for v in rgb]
    yd = 0.2627 * fd[0] + 0.6780 * fd[1] + 0.0593 * fd[2]
    if yd <= 0:
        return [0.0] * 3
    k = yd ** (-0.2 / 1.2)
    return [hlg_oetf(f * k) for f in fd]


def chunk(kind, data):
    body = kind + data
    return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))


def yuv_frames(rows, frames, bits, every):
    """Raw 4:2:0 frames of the card at `bits` (8 or 10), limited range, with the counter.
    `rows` holds each row of patches as encoded R'G'B'; grey patches keep exact codes."""
    black, span, neutral, cspan = (64, 876, 512, 896) if bits == 10 else (16, 219, 128, 224)
    pack = (lambda v: struct.pack("<H", v)) if bits == 10 else (lambda v: bytes([v]))

    def ycc(rgb):
        r, g, b = rgb
        if r == g == b:
            return round(black + span * r), neutral, neutral
        y = 0.2627 * r + 0.6780 * g + 0.0593 * b
        cb, cr = (b - y) / 1.8814, (r - y) / 1.4746
        return round(black + span * y), round(neutral + cspan * cb), round(neutral + cspan * cr)

    codes = [[ycc(rgb) for rgb in row] for row in rows]
    width, height = PATCH * len(rows[0]), PATCH * len(rows)
    lines = [[c[x // PATCH][0] for x in range(width)] for c in codes]
    cb = b"".join(pack(codes[2 * y // PATCH][2 * x // PATCH][1])
                  for y in range(height // 2) for x in range(width // 2))
    cr = b"".join(pack(codes[2 * y // PATCH][2 * x // PATCH][2])
                  for y in range(height // 2) for x in range(width // 2))
    for n in range(frames):
        count = n // every
        out = []
        for y in range(height):
            cell = y // 8
            dark = cell < 8 and count >> cell & 1
            row = list(lines[y // PATCH])
            if dark:
                row[width - 12:] = [black] * 12
            out.append(b"".join(pack(v) for v in row))
        yield b"".join(out) + cb + cr


def main():
    transfer, out = sys.argv[1], sys.argv[-1]
    nits, encode, encode_rgb, tc = {
        "pq": (PQ_NITS, pq_encode, pq_rgb, 16),
        "hlg": (HLG_NITS, hlg_encode, hlg_rgb, 18),
    }[transfer]
    rows = [[[encode(n)] * 3 for n in nits]]
    if "--color" in sys.argv:
        rows.append([encode_rgb(to_2020(c)) for c in COLOR])
    if "--yuv" in sys.argv:
        opt = lambda name, default: int(sys.argv[sys.argv.index(name) + 1]) if name in sys.argv else default
        frames = opt("--yuv", 1)
        bits, every = opt("--bits", 10), opt("--every", 1)
        sink = sys.stdout.buffer if out == "-" else open(out, "wb")
        for frame in yuv_frames(rows, frames, bits, every):
            sink.write(frame)
        sink.flush()
        return
    codes = [[[round(v * 65535) for v in rgb] for rgb in row] for row in rows]
    width, height = PATCH * len(nits), PATCH * len(rows)
    raw = b""
    for row in codes:
        line = b"".join(struct.pack(">HHH", *rgb) * PATCH for rgb in row)
        raw += b"".join(b"\x00" + line for _ in range(PATCH))
    png = b"\x89PNG\r\n\x1a\n"
    png += chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 16, 2, 0, 0, 0))
    # cICP: primaries 9 (BT.2020), transfer 16 (PQ) / 18 (HLG), matrix 0 (RGB), full range.
    png += chunk(b"cICP", bytes([9, tc, 0, 1]))
    png += chunk(b"IDAT", zlib.compress(raw, 9))
    png += chunk(b"IEND", b"")
    with open(out, "wb") as f:
        f.write(png)
    for n, rgb in zip(nits, codes[0]):
        print(f"{transfer} {n:>5} nits -> code {rgb[0] / 65535:.4f}")
    for c, rgb in zip(COLOR, codes[1:][0] if len(codes) > 1 else []):
        bt2020 = ", ".join(f"{v:.4f}" for v in to_2020(c))
        print(f"{transfer} {c} = BT.2020 ({bt2020}) -> {[round(v / 65535, 4) for v in rgb]}")


if __name__ == "__main__":
    main()
