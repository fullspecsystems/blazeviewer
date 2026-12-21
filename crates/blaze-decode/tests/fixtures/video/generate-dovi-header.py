"""Write dovi_p5.mp4: hdr_pq.mp4 with a Dolby Vision Profile 5 configuration box.

Only the container header changes. The HEVC pictures carry no RPU, so this
fixture tests detection and routing, never colour mapping. hdr_pq.mp4 keeps
its moov after mdat, so growing moov moves no sample offset.

    python generate-dovi-header.py
"""

import os
import struct

HERE = os.path.dirname(os.path.abspath(__file__))


def boxes(data, start, end):
    at = start
    while at < end:
        size, kind = struct.unpack(">I4s", data[at : at + 8])
        yield at, size, kind
        at += size


def find(data, start, end, kind):
    return next(b for b in boxes(data, start, end) if b[2] == kind)


def main():
    data = bytearray(open(os.path.join(HERE, "hdr_pq.mp4"), "rb").read())
    # Version 1.0, profile 5, level 6, RPU and base layer present, no EL,
    # base-layer compatibility 0 (Profile 5's IPTPQc2), then reserved bytes.
    fields = (5 << 9) | (6 << 3) | (1 << 2) | 1
    record = struct.pack(">BBHB", 1, 0, fields, 0 << 4) + bytes(19)
    dvcc = struct.pack(">I4s", 8 + len(record), b"dvcC") + record

    path = []
    start, end = 0, len(data)
    for kind, header in [
        (b"moov", 8),
        (b"trak", 8),
        (b"mdia", 8),
        (b"minf", 8),
        (b"stbl", 8),
        (b"stsd", 16),
        (b"hvc1", 8 + 78),
    ]:
        at, size, _ = find(data, start, end, kind)
        path.append(at)
        start, end = at + header, at + size
    hvcc_at, hvcc_size, _ = find(data, start, end, b"hvcC")
    insert = hvcc_at + hvcc_size
    for at in path:
        (size,) = struct.unpack(">I", data[at : at + 4])
        data[at : at + 4] = struct.pack(">I", size + len(dvcc))
    data[insert:insert] = dvcc
    open(os.path.join(HERE, "dovi_p5.mp4"), "wb").write(data)


if __name__ == "__main__":
    main()
