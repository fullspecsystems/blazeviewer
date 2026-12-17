"""Synthetic PDFs for the pdftext evaluation (task 182.1). Standard-14 Helvetica, no embedded fonts."""
import sys, pathlib

def pdf(pages, path):
    """pages: list of (content_bytes, extra_page_dict_entries)."""
    objs = []
    def add(b): objs.append(b); return len(objs)
    font = add(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>")
    pages_id = len(objs) + 1 + 2 * len(pages)  # placeholder index computed after
    kids = []
    page_ids = []
    content_ids = []
    for content, extra in pages:
        cid = add(b"<< /Length %d >>\nstream\n" % len(content) + content + b"\nendstream")
        content_ids.append(cid)
        page_ids.append(add(b"PLACEHOLDER"))
    pages_id = add(b"PLACEHOLDER")
    for (content, extra), cid, pid in zip(pages, content_ids, page_ids):
        objs[pid - 1] = (b"<< /Type /Page /Parent %d 0 R /MediaBox [0 0 612 792] %s /Resources << /Font << /F1 %d 0 R >> >> /Contents %d 0 R >>"
                         % (pages_id, extra, font, cid))
    objs[pages_id - 1] = b"<< /Type /Pages /Kids [%s] /Count %d >>" % (b" ".join(b"%d 0 R" % p for p in page_ids), len(page_ids))
    catalog = add(b"<< /Type /Catalog /Pages %d 0 R >>" % pages_id)
    out = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for i, o in enumerate(objs, 1):
        offsets.append(len(out)); out += b"%d 0 obj\n" % i + o + b"\nendobj\n"
    x = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
    for off in offsets: out += b"%010d 00000 n \n" % off
    out += b"trailer\n<< /Size %d /Root %d 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, catalog, x)
    pathlib.Path(path).write_bytes(bytes(out))

def text(x, y, s, size=18): return b"BT /F1 %d Tf %d %d Td (%s) Tj ET\n" % (size, x, y, s)

out = pathlib.Path(sys.argv[1])
# 1. One explicit space.
pdf([(text(60, 700, b"Test document"), b"")], out / "one-space.pdf")
# 2. Same words with no space glyph: a TJ gap, then two separate shows on one baseline.
pdf([(b"BT /F1 18 Tf 60 700 Td [(Test) -300 (document)] TJ ET\n" + text(60, 650, b"Second") + text(140, 650, b"line"), b"")],
    out / "gap-space.pdf")
# 3. Two columns, three lines each, matching baselines, drawn column by column.
L = [b"Left one", b"Left two", b"Left three"]; R = [b"Right one", b"Right two", b"Right three"]
cols = b"".join(text(60, 700 - 30 * i, s) for i, s in enumerate(L)) + b"".join(text(330, 700 - 30 * i, s) for i, s in enumerate(R))
pdf([(cols, b"")], out / "two-columns.pdf")
# 4. The same two columns drawn row by row (content order interleaves the columns).
rows = b"".join(text(60, 700 - 30 * i, l) + text(330, 700 - 30 * i, r) for i, (l, r) in enumerate(zip(L, R)))
pdf([(rows, b"")], out / "two-columns-rowwise.pdf")
# 5. Cropped and rotated page, like the Mac round-trip test: crop origin (30,20), /Rotate 90.
pdf([(text(60, 300, b"Hello world"), b"/CropBox [30 20 280 370] /Rotate 90")], out / "crop-rotate.pdf")
# 5b. The crop alone and the rotation alone, to tell which one a reader trips on.
pdf([(text(60, 300, b"Hello world"), b"/CropBox [30 20 280 370]")], out / "crop-only.pdf")
pdf([(text(60, 300, b"Hello world"), b"/Rotate 90")], out / "rotate-only.pdf")
# 6. A blank first page and text on the second, like the Mac fixture.
pdf([(b"", b""), (text(60, 700, b"Hello world"), b"")], out / "blank-then-text.pdf")
print("ok")
