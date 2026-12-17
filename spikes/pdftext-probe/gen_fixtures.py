"""Synthetic PDFs for the pdftext evaluation (task 182.1). Standard-14 Helvetica, no embedded fonts."""
import sys, pathlib

import hashlib

PAD = bytes.fromhex("28BF4E5E4E758A4164004E56FFFA01082E2E00B6D0683E802F0CA9FE6453697A")

def rc4(key, data):
    s = list(range(256)); j = 0
    for i in range(256):
        j = (j + s[i] + key[i % len(key)]) % 256; s[i], s[j] = s[j], s[i]
    i = j = 0; out = bytearray()
    for b in data:
        i = (i + 1) % 256; j = (j + s[i]) % 256; s[i], s[j] = s[j], s[i]
        out.append(b ^ s[(s[i] + s[j]) % 256])
    return bytes(out)

def pdf(pages, path, font_extra=b"", extra_objs=(), permissions=None, owner_password=b""):
    """pages: list of (content_bytes, extra_page_dict_entries). extra_objs: bodies appended after
    the font, numbered from 2. permissions: a /P value to RC4-encrypt with an empty user password."""
    objs = []
    def add(b): objs.append(b); return len(objs)
    font = add(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica " + (font_extra or b"/Encoding /WinAnsiEncoding") + b" >>")
    streams = set()
    for body in extra_objs:
        streams.add(add(body))
    page_ids, content_ids = [], []
    for content, extra in pages:
        cid = add((content,)); streams.add(cid); content_ids.append(cid)
        page_ids.append(add(b"PLACEHOLDER"))
    pages_id = add(b"PLACEHOLDER")
    for (content, extra), cid, pid in zip(pages, content_ids, page_ids):
        objs[pid - 1] = (b"<< /Type /Page /Parent %d 0 R /MediaBox [0 0 612 792] %s /Resources << /Font << /F1 %d 0 R >> >> /Contents %d 0 R >>"
                         % (pages_id, extra, font, cid))
    objs[pages_id - 1] = b"<< /Type /Pages /Kids [%s] /Count %d >>" % (b" ".join(b"%d 0 R" % p for p in page_ids), len(page_ids))
    catalog = add(b"<< /Type /Catalog /Pages %d 0 R >>" % pages_id)
    file_id = hashlib.md5(path.name.encode()).digest()
    key = None
    if permissions is not None:
        owner = hashlib.md5((owner_password + PAD)[:32]).digest()[:5]
        o_entry = rc4(owner, PAD)
        key = hashlib.md5(PAD + o_entry + (permissions & 0xFFFFFFFF).to_bytes(4, "little") + file_id).digest()[:5]
        u = rc4(key, PAD)
    def body(i, o):
        if isinstance(o, tuple):  # a stream: (data,)
            data = o[0]
            if key is not None:
                data = rc4(hashlib.md5(key + i.to_bytes(3, "little") + b"\0\0").digest()[:10], data)
            return b"<< /Length %d >>\nstream\n" % len(data) + data + b"\nendstream"
        return o
    out = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for i, o in enumerate(objs, 1):
        offsets.append(len(out)); out += b"%d 0 obj\n" % i + body(i, o) + b"\nendobj\n"
    enc = b""
    if key is not None:
        offsets.append(len(out))
        enc_id = len(objs) + 1
        out += b"%d 0 obj\n<< /Filter /Standard /V 1 /R 2 /O <%s> /U <%s> /P %d >>\nendobj\n" % (enc_id, o_entry.hex().encode(), u.hex().encode(), permissions)
        enc = b" /Encrypt %d 0 R" % enc_id
    n = len(offsets) + 1
    x = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % n
    for off in offsets: out += b"%010d 00000 n \n" % off
    out += b"trailer\n<< /Size %d /Root %d 0 R%s /ID [<%s> <%s>] >>\nstartxref\n%d\n%%%%EOF\n" % (n, catalog, enc, file_id.hex().encode(), file_id.hex().encode(), x)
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
# 7. A ligature glyph: Helvetica's /fi and /fl by name, which the Adobe Glyph List maps to U+FB01/2.
pdf([(text(60, 700, b"\\256ne \\257ow"), b"")], out / "ligature-glyphs.pdf",
    font_extra=b"/Encoding << /BaseEncoding /WinAnsiEncoding /Differences [174 /fi /fl] >>")
# 8. Hebrew drawn in visual order (left to right), its letters given by a ToUnicode map:
#    logical "\u05e9\u05dc\u05d5\u05dd \u05e2\u05d5\u05dc\u05dd" is drawn as "\u05dd\u05dc\u05d5\u05e2 \u05dd\u05d5\u05dc\u05e9".
cmap = (b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /Hebrew def /CMapType 2 def\n"
        b"1 begincodespacerange <00> <FF> endcodespacerange\n"
        b"6 beginbfchar <61> <05DD> <62> <05D5> <63> <05DC> <64> <05E9> <65> <05E2> <20> <0020> endbfchar\n"
        b"endcmap CMapName currentdict /CMap defineresource pop end end")
pdf([(text(60, 700, b"acbe abcd"), b"")], out / "hebrew-visual.pdf", font_extra=b"/ToUnicode 2 0 R", extra_objs=[(cmap,)])
# 9. RC4-encrypted with an empty user password: copying allowed (P -4), and not (P -20, bit 5 clear).
pdf([(text(60, 700, b"Secret but copyable"), b"")], out / "encrypted-copyable.pdf", permissions=-4)
pdf([(text(60, 700, b"Secret and not copyable"), b"")], out / "encrypted-no-copy.pdf", permissions=-20)
# 10. The same Hebrew, drawn glyph by glyph right to left in logical order (as many writers do).
#     Helvetica's widths: a b d e 556, c 500 (thousandths of an em), at 18 pt.
WIDTH = {b"a": 556, b"b": 556, b"c": 500, b"d": 556, b"e": 556, b"f": 0}
def leftwards(words, right=400, y=700, size=18):
    content = b"BT /F1 %d Tf\n" % size
    x = right
    for n, word in enumerate(words):
        if n:
            x -= 10
        for g in word:
            g = bytes([g])
            x -= WIDTH[g] * size / 1000
            content += b"1 0 0 1 %.3f %d Tm (%s) Tj\n" % (x, y, g)
    return content + b"ET\n"
pdf([(leftwards([b"dcba", b"ebca"]), b"")], out / "hebrew-logical.pdf", font_extra=b"/ToUnicode 2 0 R", extra_objs=[(cmap,)])
# 11. Hebrew with a number, drawn visually: logical "\u05e9\u05dc\u05d5\u05dd 123" shows as "123 \u05dd\u05d5\u05dc\u05e9".
pdf([(text(60, 700, b"123 abcd"), b"")], out / "hebrew-number.pdf", font_extra=b"/ToUnicode 2 0 R", extra_objs=[(cmap,)])
# 12. An English line with a Hebrew word, drawn visually: logical "HELLO \u05e9\u05dc\u05d5\u05dd". (Capitals: the
#     map gives a to e Hebrew.)
pdf([(text(60, 700, b"HELLO abcd"), b"")], out / "hebrew-in-english.pdf", font_extra=b"/ToUnicode 2 0 R", extra_objs=[(cmap,)])
# 13. Hebrew with a vowel mark: logical "\u05e9\u05b8\u05dc\u05d5\u05dd", drawn visually, the mark (f, no advance)
#     drawn after the letter it sits on.
cmap_marks = cmap.replace(b"6 beginbfchar", b"7 beginbfchar <66> <05B8>")
pdf([(text(60, 700, b"abcdf"), b"")], out / "hebrew-mark.pdf",
    font_extra=b"/ToUnicode 2 0 R /FirstChar 97 /LastChar 102 /Widths [556 556 500 556 556 0]", extra_objs=[(cmap_marks,)])
# 14. Copying not allowed (P -20), with an owner password "own" that lifts it.
pdf([(text(60, 700, b"Owner may copy"), b"")], out / "encrypted-owner.pdf", permissions=-20, owner_password=b"own")
print("ok")
