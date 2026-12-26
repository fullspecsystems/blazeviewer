#!/usr/bin/env bash
# Build the Quick Look test corpus for task #172 (.taskmaster/docs/quicklook-plan.md).
#
#   scripts/ql-corpus.sh [OUT_DIR]        (default: target/ql-corpus)
#
# Folders, by who previews the file: ours/ (our extension), native/ (macOS by
# itself, kept for regression), malformed/, limits/, privacy/ (token files for the privacy gate)
# and unclaimed/ (archives Blaze opens that nobody previews). OUT_DIR/README.md lists every file,
# what it tests and the expected Quick Look result.
#
# Everything is generated (ffmpeg, ImageMagick, python3) or copied from repo fixtures, except
# LibreDWG's sample drawings and the 3MF Consortium's samples, downloaded once at pinned commits
# into target/ql-corpus-cache. Re-running rebuilds OUT_DIR from scratch and reuses the cache.
# Installs nothing, opens no app, never runs qlmanage. Bash 3.2 compatible.
set -euo pipefail

repo=$(cd "$(dirname "$0")/.." && pwd)
out=${1:-$repo/target/ql-corpus}
cache=$repo/target/ql-corpus-cache
fixtures_mesh=$repo/crates/blaze-mesh/tests/fixtures
fixtures_decode=$repo/crates/blaze-decode/tests/fixtures
fixtures_rar=$repo/crates/blaze-source/tests/fixtures/rar

LIBREDWG_SHA=4de7c128d909b2a8f3e6d81d2b106e60232f1757 # LibreDWG master, 2026-12-10
TMF_SHA=665e20dc4d7777fd4c9702bca86a2d4028440337      # 3mf-samples master, 2018-09-14

# The privacy tokens. The content token is built from halves so this script and the README
# never hold it whole: the gate searches the disk for it, and only the privacy files may match.
NAME_TOK=pgQ7corpus
CONTENT_TOK="pgQ7""content"

DUR=5 # seconds per generated video

say() { printf 'ql-corpus: %s\n' "$*" >&2; }
die() { say "$*"; exit 1; }

# --- tools -------------------------------------------------------------------------------------
missing=""
for t in ffmpeg ffprobe magick zip 7z tar gzip bzip2 xz zstd curl python3 awk sed; do
  command -v "$t" >/dev/null 2>&1 || missing="$missing $t"
done
[ -z "$missing" ] || die "missing required tools:$missing (this script installs nothing)"

# Encoder and format lists, searched with here-strings: `cmd | grep -q` can fail under pipefail.
ENCODERS=$(ffmpeg -hide_banner -encoders 2>/dev/null | awk 'NF > 1 { print $2 }')
MAGICK_FORMATS=$(magick -list format 2>/dev/null)
# Print the ffmpeg encoders among the arguments that this ffmpeg lacks.
missing_enc() {
  local e
  for e in "$@"; do
    grep -qx -- "$e" <<<"$ENCODERS" || printf '%s ' "$e"
  done
}
# magick_writes NAME: whether ImageMagick here can write format NAME.
magick_writes() { grep -Eq "^ *$1 .* rw" <<<"$MAGICK_FORMATS"; }

FONT=""
for f in /System/Library/Fonts/Helvetica.ttc /System/Library/Fonts/SFNS.ttf \
  "/System/Library/Fonts/Supplemental/Arial Bold.ttf" \
  /usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf; do
  if [ -f "$f" ]; then FONT=$f; break; fi
done
[ -n "$FONT" ] || say "no font found: images and pages get no text labels"

# --- output and scratch ------------------------------------------------------------------------
if [ -e "$out" ]; then
  if [ -n "$(ls -A "$out" 2>/dev/null)" ] &&
    [ "$(head -1 "$out/README.md" 2>/dev/null)" != "# Quick Look test corpus" ]; then
    die "refusing to replace $out: it is not empty and holds no corpus README"
  fi
  rm -rf "$out"
fi
mkdir -p "$out"
out=$(cd "$out" && pwd) # absolute: later steps cd into scratch folders
for d in ours native malformed limits privacy unclaimed; do mkdir -p "$out/$d"; done
mkdir -p "$cache"
work=$(mktemp -d "${TMPDIR:-/tmp}/ql-corpus.XXXXXX")
trap 'rm -rf "$work"' EXIT
export COPYFILE_DISABLE=1 # no AppleDouble ._ files in tar archives
export SVT_LOG=1          # SVT-AV1: errors only
start=$(date +%s)

# --- README bookkeeping ------------------------------------------------------------------------
# row PATH TESTS EXPECTED: one README line for OUT/PATH (which must exist). No "|" in the text.
row() {
  [ -f "$out/$1" ] || die "row for a file that was not made: $1"
  printf '%s\t%s\t%s\n' "$1" "$2" "$3" >>"$work/rows-${1%%/*}"
}
# skip PATH REASON: a file that could not be made, for the README's "Not generated" list.
skip() {
  printf -- '- `%s`: %s\n' "$1" "$2" >>"$work/skipped"
  say "skipped $1 ($2)"
}

# Expected Quick Look results (the README's legend explains them).
X_MAC="macOS"
X_OURS="ours"
X_PLAN="ours"
X_REFUSE="ours: refused (blank card)"
X_REFUSE_PLAN="ours: refused (blank card)"
X_NOBODY="nobody (plain card)"

ff() { ffmpeg -hide_banner -loglevel error -nostdin -y "$@"; }
half() { head -c $(($(wc -c <"$1") / 2)) "$1" >"$2"; }
size_of() { wc -c <"$1" | tr -d ' '; }
has_text() { grep -a -q "$2" "$1" || die "$1 should contain $2"; }

# --- python helpers ----------------------------------------------------------------------------
cat >"$work/qlc.py" <<'PY'
# ql-corpus helpers: generators the shell can't do cheaply. Deterministic (fixed seeds/dates).
import math, random, struct, sys, zipfile

ZDATE = (2026, 1, 1, 0, 0, 0)
CT = ('<?xml version="1.0" encoding="UTF-8"?>\n<Types xmlns="http://schemas.openxmlformats.org/'
      'package/2006/content-types"><Default Extension="rels" ContentType="application/'
      'vnd.openxmlformats-package.relationships+xml"/><Default Extension="model" '
      'ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/></Types>')
RELS = ('<?xml version="1.0" encoding="UTF-8"?>\n<Relationships xmlns="http://schemas.'
        'openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" '
        'Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/>'
        '</Relationships>')
NS = 'http://schemas.microsoft.com/3dmanufacturing/core/2015/02'

def zinfo(name, method):
    i = zipfile.ZipInfo(name, ZDATE)
    i.compress_type = method
    i.external_attr = 0o644 << 16
    return i

def put(z, name, data, method=zipfile.ZIP_DEFLATED):
    z.writestr(zinfo(name, method), data)

def garbage(out, n, seed):
    open(out, 'wb').write(random.Random(seed).randbytes(int(n)))

def mini3mf(out, title, stored):
    """A 20 mm cube; title (if any) goes in the metadata and the object name."""
    method = zipfile.ZIP_STORED if stored == '1' else zipfile.ZIP_DEFLATED
    v = [(x, y, z) for z in (0, 20) for y in (0, 20) for x in (0, 20)]
    t = [(0, 2, 1), (1, 2, 3), (4, 5, 6), (5, 7, 6), (0, 1, 4), (1, 5, 4),
         (2, 6, 3), (3, 6, 7), (0, 4, 2), (2, 4, 6), (1, 3, 5), (3, 7, 5)]
    meta = name = ''
    if title:
        meta = ('<metadata name="Title">%s</metadata><metadata name="Description">%s</metadata>'
                % (title, title))
        name = ' name="%s"' % title
    xml = ('<?xml version="1.0" encoding="UTF-8"?>\n<model unit="millimeter" xml:lang="en-US" '
           'xmlns="%s">%s<resources><basematerials id="2"><base name="orange" '
           'displaycolor="#FF4915"/></basematerials><object id="1"%s type="model" pid="2" '
           'pindex="0"><mesh><vertices>%s</vertices><triangles>%s</triangles></mesh></object>'
           '</resources><build><item objectid="1"/></build></model>\n') % (
        NS, meta, name,
        ''.join('<vertex x="%d" y="%d" z="%d"/>' % p for p in v),
        ''.join('<triangle v1="%d" v2="%d" v3="%d"/>' % f for f in t))
    with zipfile.ZipFile(out, 'w') as z:
        put(z, '[Content_Types].xml', CT, method)
        put(z, '_rels/.rels', RELS, method)
        put(z, '3D/3dmodel.model', xml, method)

def no_model_3mf(out):
    """The package parts but no model part: the relationship points at nothing."""
    with zipfile.ZipFile(out, 'w') as z:
        put(z, '[Content_Types].xml', CT)
        put(z, '_rels/.rels', RELS)

def big3mf(out, n):
    """An n x n vertex wavy sheet: 2 (n-1)^2 triangles, streamed so it never sits in memory."""
    n = int(n)
    with zipfile.ZipFile(out, 'w') as z:
        put(z, '[Content_Types].xml', CT)
        put(z, '_rels/.rels', RELS)
        with z.open(zinfo('3D/3dmodel.model', zipfile.ZIP_DEFLATED), 'w', force_zip64=True) as f:
            f.write(('<?xml version="1.0" encoding="UTF-8"?>\n<model unit="millimeter" '
                     'xmlns="%s"><resources><object id="1" type="model"><mesh><vertices>\n'
                     % NS).encode())
            for j in range(n):
                f.write(''.join('<vertex x="%d" y="%d" z="%.2f"/>\n'
                                % (i, j, 8 * math.sin(i / 60.0) * math.cos(j / 45.0))
                                for i in range(n)).encode())
            f.write(b'</vertices><triangles>\n')
            for j in range(n - 1):
                r = j * n
                f.write(''.join('<triangle v1="%d" v2="%d" v3="%d"/>\n'
                                '<triangle v1="%d" v2="%d" v3="%d"/>\n'
                                % (a, a + 1, a + n + 1, a, a + n + 1, a + n)
                                for a in range(r, r + n - 1)).encode())
            f.write(b'</triangles></mesh></object></resources><build><item objectid="1"/>'
                    b'</build></model>\n')

def pbm_p4(out, w, h):
    """A binary bitmap of 1000 px checkers (w a multiple of 2000)."""
    w, h = int(w), int(h)
    a = (b'\xff' * 125 + b'\x00' * 125) * (w // 2000)
    b = bytes(255 - c for c in a)
    with open(out, 'wb') as f:
        f.write(b'P4\n%d %d\n' % (w, h))
        for band in range(h // 1000):
            f.write((a if band % 2 == 0 else b) * 1000)

def noise_qoi(out, w, h, seed):
    """A valid QOI of random pixels, every one a 4-byte QOI_OP_RGB, so the size is predictable."""
    w, h = int(w), int(h)
    n = w * h
    rgb = random.Random(seed).randbytes(3 * n)
    buf = bytearray(4 * n)
    buf[0::4] = b'\xfe' * n
    buf[1::4] = rgb[0::3]
    buf[2::4] = rgb[1::3]
    buf[3::4] = rgb[2::3]
    with open(out, 'wb') as f:
        f.write(b'qoif' + struct.pack('>II', w, h) + bytes([3, 0]))
        f.write(buf)
        f.write(b'\x00' * 7 + b'\x01')

def bomb(out, kind):
    """A header claiming 100000 x 100000 pixels over a few bytes of data."""
    big = 100000
    if kind == 'pbm':
        data = b'P4\n%d %d\n' % (big, big) + b'\x55' * 64
    elif kind == 'qoi':
        data = (b'qoif' + struct.pack('>II', big, big) + bytes([4, 0]) +
                b'\xfe\x10\x20\x30' * 4 + b'\x00' * 7 + b'\x01')
    elif kind == 'ff':
        data = b'farbfeld' + struct.pack('>II', big, big) + b'\x7f' * 128
    else:
        raise SystemExit('unknown bomb ' + kind)
    open(out, 'wb').write(data)

def pnm_comment(src, out, text):
    """Insert a '# text' comment line after the magic number (PNM and PAM allow them)."""
    data = open(src, 'rb').read()
    magic, rest = data.split(b'\n', 1)
    open(out, 'wb').write(magic + b'\n# ' + text.encode() + b'\n' + rest)

def silent_mod(out, text):
    """A ProTracker module without a note, with the text in its title and its sample names."""
    mod = text.encode()[:20].ljust(20, b'\0')
    for i in range(31):
        mod += (b'%s %d' % (text.encode(), i + 1))[:22].ljust(22, b'\0') + struct.pack('>HBBHH', 0, 0, 0, 0, 1)
    mod += bytes([2, 127]) + bytes(128) + b'M.K.' + bytes(1024)
    open(out, 'wb').write(mod)

def mkv_header_only(src, out):
    """Keep everything before the first Cluster, zero the rest (same length)."""
    data = open(src, 'rb').read()
    at = data.find(b'\x1f\x43\xb6\x75')
    if at < 0:
        raise SystemExit('no Cluster in ' + src)
    open(out, 'wb').write(data[:at] + b'\x00' * (len(data) - at))

def meshes(stl_bin, obj, stl_ascii):
    """A torus as binary STL and OBJ, and a cube as ASCII STL."""
    R, r, nu, nv = 30.0, 10.0, 96, 48
    pts = []
    for i in range(nu):
        u = 2 * math.pi * i / nu
        for j in range(nv):
            v = 2 * math.pi * j / nv
            pts.append(((R + r * math.cos(v)) * math.cos(u), (R + r * math.cos(v)) * math.sin(u),
                        r * math.sin(v)))
    tris = []
    for i in range(nu):
        for j in range(nv):
            a = i * nv + j
            b = ((i + 1) % nu) * nv + j
            c = ((i + 1) % nu) * nv + (j + 1) % nv
            d = i * nv + (j + 1) % nv
            tris += [(a, b, c), (a, c, d)]
    def normal(vs, t):
        p, q, s = (vs[k] for k in t)
        ux, uy, uz = q[0] - p[0], q[1] - p[1], q[2] - p[2]
        vx, vy, vz = s[0] - p[0], s[1] - p[1], s[2] - p[2]
        nx, ny, nz = uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx
        l = math.sqrt(nx * nx + ny * ny + nz * nz) or 1.0
        return nx / l, ny / l, nz / l
    with open(stl_bin, 'wb') as f:
        f.write(b'Blaze Viewer ql-corpus torus'.ljust(80, b' '))
        f.write(struct.pack('<I', len(tris)))
        for t in tris:
            f.write(struct.pack('<12fH', *normal(pts, t), *pts[t[0]], *pts[t[1]], *pts[t[2]], 0))
    with open(obj, 'w') as f:
        f.write('# Blaze Viewer ql-corpus torus\no torus\n')
        f.writelines('v %.4f %.4f %.4f\n' % p for p in pts)
        f.writelines('f %d %d %d\n' % (t[0] + 1, t[1] + 1, t[2] + 1) for t in tris)
    c = [(x, y, z) for z in (0, 20) for y in (0, 20) for x in (0, 20)]
    faces = [(0, 2, 1), (1, 2, 3), (4, 5, 6), (5, 7, 6), (0, 1, 4), (1, 5, 4),
             (2, 6, 3), (3, 6, 7), (0, 4, 2), (2, 4, 6), (1, 3, 5), (3, 7, 5)]
    with open(stl_ascii, 'w') as f:
        f.write('solid cube\n')
        for t in faces:
            f.write('  facet normal %f %f %f\n    outer loop\n' % normal(c, t))
            for k in t:
                f.write('      vertex %f %f %f\n' % c[k])
            f.write('    endloop\n  endfacet\n')
        f.write('endsolid cube\n')

if __name__ == '__main__':
    globals()[sys.argv[1].replace('-', '_')](*sys.argv[2:])
PY
py() { python3 -I "$work/qlc.py" "$@"; }

# --- shared sources ----------------------------------------------------------------------------
say "making base images"
ff -f lavfi -i "testsrc2=s=1280x720:r=30:d=2" -ss 1 -frames:v 1 "$work/base1280.png"
magick "$work/base1280.png" -resize 640x360 "$work/base640.png"
magick "$work/base1280.png" -resize 320x180 "$work/base320.png"

# lab SRC POINTS LABEL DST [magick output options]: SRC with LABEL at the bottom.
lab() {
  local src=$1 pt=$2 text=$3 dst=$4
  shift 4
  if [ -n "$FONT" ]; then
    magick "$src" -font "$FONT" -pointsize "$pt" -fill white -stroke black -strokewidth 2 \
      -gravity south -annotate +0+"$((pt / 2))" "$text" "$@" "$dst"
  else
    magick "$src" "$@" "$dst"
  fi
}
# page DST LABEL COLOUR1 COLOUR2 [WxH]: a comic page with a big label.
page() {
  local dst=$1 text=$2 c1=$3 c2=$4 geo=${5:-800x1200}
  if [ -n "$FONT" ]; then
    magick -size "$geo" "gradient:$c1-$c2" -font "$FONT" -pointsize 150 -fill white \
      -stroke black -strokewidth 4 -gravity center -annotate +0+0 "$text" -quality 85 "$dst"
  else
    magick -size "$geo" "gradient:$c1-$c2" -quality 85 "$dst"
  fi
}
# zipin DST DIR FILE...: zip FILEs (relative to DIR) in the order given, fixed timestamps.
zipin() {
  local dst=$1 dir=$2
  shift 2
  (cd "$dir" && find . -type f -exec touch -t 202601010000 {} + && zip -q -X -D "$dst" "$@")
}

# vid DST SIZE ENCODERS TESTS EXPECTED FFMPEG_OUTPUT_ARGS...: DUR seconds of testsrc2 + 440 Hz.
vid() {
  local p=$1 s=$2 encs=$3 tests=$4 exp=$5 miss
  shift 5
  miss=$(missing_enc $encs)
  if [ -n "$miss" ]; then
    skip "$p" "this ffmpeg has no encoder: $miss"
    return 0
  fi
  ff -f lavfi -i "testsrc2=s=$s:r=30:d=$DUR" \
    -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=$DUR" \
    -map 0:v -map 1:a "$@" "$out/$p"
  row "$p" "$tests" "$exp"
}

mkdir -p "$work/pages"
page "$work/pages/page1.jpg" "Page 1" "#ff4915" "#401000"
page "$work/pages/page2.jpg" "Page 2" "#2a6df4" "#0a1a40"
page "$work/pages/page3.jpg" "Page 3" "#20a060" "#082818"
page "$work/pages/page4.jpg" "Page 4" "#a040c0" "#200830"

# =================================================================================================
say "ours/: CAD and models"
# --- DWG / DXF (LibreDWG samples) ---
for f in example_r14.dwg example_2000.dwg example_2018.dwg example_2000.dxf example_2018.dxf; do
  ext=${f##*.}
  ver=${f%.*}
  ver=$(printf '%s' "${ver#example_}" | tr a-z A-Z)
  dst="ours/$ext-$ver.$ext"
  url="https://raw.githubusercontent.com/LibreDWG/libredwg/$LIBREDWG_SHA/test/test-data/$f"
  got=""
  if [ -s "$cache/libredwg/$f" ]; then
    got="$cache/libredwg/$f"
  else
    mkdir -p "$cache/libredwg"
    if curl -sfL --retry 2 -o "$cache/libredwg/$f.part" "$url"; then
      mv "$cache/libredwg/$f.part" "$cache/libredwg/$f"
      got="$cache/libredwg/$f"
    else
      rm -f "$cache/libredwg/$f.part"
    fi
  fi
  if [ -n "$got" ]; then
    cp "$got" "$out/$dst"
    row "$dst" "LibreDWG sample drawing, $ver release, $(printf '%s' "$ext" | tr a-z A-Z)" "$X_OURS"
  else
    skip "$dst" "download failed: $url"
  fi
done

# A minimal hand-written R12 DXF (lines, circle, arc, text, a 999 comment first).
# dxf_text TEXT: such a DXF on stdout with TEXT in the TEXT entity and the comment.
dxf_text() {
  local t=$1
  printf '999\n%s\n' "Blaze Viewer Quick Look corpus: $t"
  printf '  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\nAC1009\n  0\nENDSEC\n'
  printf '  0\nSECTION\n  2\nENTITIES\n'
  printf '  0\nLINE\n  8\n0\n 62\n1\n 10\n0.0\n 20\n0.0\n 30\n0.0\n 11\n200.0\n 21\n0.0\n 31\n0.0\n'
  printf '  0\nLINE\n  8\n0\n 62\n1\n 10\n200.0\n 20\n0.0\n 30\n0.0\n 11\n200.0\n 21\n120.0\n 31\n0.0\n'
  printf '  0\nLINE\n  8\n0\n 62\n1\n 10\n200.0\n 20\n120.0\n 30\n0.0\n 11\n0.0\n 21\n120.0\n 31\n0.0\n'
  printf '  0\nLINE\n  8\n0\n 62\n1\n 10\n0.0\n 20\n120.0\n 30\n0.0\n 11\n0.0\n 21\n0.0\n 31\n0.0\n'
  printf '  0\nCIRCLE\n  8\n0\n 62\n5\n 10\n60.0\n 20\n60.0\n 30\n0.0\n 40\n35.0\n'
  printf '  0\nARC\n  8\n0\n 62\n3\n 10\n140.0\n 20\n60.0\n 30\n0.0\n 40\n35.0\n 50\n0.0\n 51\n180.0\n'
  printf '  0\nTEXT\n  8\n0\n 62\n2\n 10\n10.0\n 20\n8.0\n 30\n0.0\n 40\n8.0\n  1\n%s\n' "$t"
  printf '  0\nENDSEC\n  0\nEOF\n'
}
dxf_text "minimal R12 DXF" >"$out/ours/dxf-minimal-r12.dxf"
row ours/dxf-minimal-r12.dxf "hand-written R12: line, circle, arc, text, leading 999 comment" "$X_OURS"

# --- 3MF (3MF Consortium samples + one generated) ---
for spec in "examples/core/box.3mf:3mf-box.3mf:sample: a plain box" \
  "examples/core/cube_gears.3mf:3mf-cube-gears.3mf:sample: several gear objects" \
  "examples/material/kinect_scan.3mf:3mf-kinect-scan-colour.3mf:sample: 5 MB colour scan (vertex colours)" \
  "examples/production/box_prod.3mf:3mf-box-production.3mf:sample: production extension (model split across parts)"; do
  src=${spec%%:*}
  rest=${spec#*:}
  dst="ours/${rest%%:*}"
  what=${rest#*:}
  name=${src##*/}
  url="https://raw.githubusercontent.com/3MFConsortium/3mf-samples/$TMF_SHA/$src"
  got=""
  if [ -s "$cache/3mf-samples/$name" ]; then
    got="$cache/3mf-samples/$name"
  else
    mkdir -p "$cache/3mf-samples"
    if curl -sfL --retry 2 -o "$cache/3mf-samples/$name.part" "$url"; then
      mv "$cache/3mf-samples/$name.part" "$cache/3mf-samples/$name"
      got="$cache/3mf-samples/$name"
    else
      rm -f "$cache/3mf-samples/$name.part"
    fi
  fi
  if [ -n "$got" ]; then
    cp "$got" "$out/$dst"
    row "$dst" "3MF Consortium $what" "$X_OURS"
  else
    skip "$dst" "download failed: $url"
  fi
done
py mini3mf "$out/ours/3mf-minimal-cube.3mf" "" 0
row ours/3mf-minimal-cube.3mf "generated: one 20 mm cube with a base material colour" "$X_OURS"

# --- STEP (blaze-mesh fixtures) ---
cp "$fixtures_mesh/box.step" "$out/ours/step-box.step"
row ours/step-box.step "blaze-mesh fixture: B-rep box" "$X_OURS"
cp "$fixtures_mesh/cylinder.step" "$out/ours/step-cylinder.step"
row ours/step-cylinder.step "blaze-mesh fixture: B-rep cylinder (curved faces)" "$X_OURS"
cp "$fixtures_mesh/box.step" "$out/ours/stp-box.stp"
row ours/stp-box.stp "the .stp extension (Blaze checks the first line, SystemTap shares it)" "$X_OURS"

# --- OpenSCAD (shown as source) ---
cat >"$out/ours/scad-design.scad" <<'SCAD'
// Blaze Viewer Quick Look corpus: a small parametric design.
// Shown as highlighted source; Quick Look never runs OpenSCAD.
include <scad-lib.scad>

/* A block comment
   over two lines. */
$fn = 48;
width = 40;      // mm
height = 12.5;
holes = 4;
label = "Say \"hi\"\tthen <stop> & go\\";
echo(str("label: ", label, ", width: ", width));
// </script><script>alert("must show as text")</script>

module plate(w = width, h = 3) {
    difference() {
        cube([w, w, h]);
        for (i = [0 : holes - 1])
            translate([5 + i * 10, w / 2, -1]) cylinder(d = 4, h = h + 2);
    }
}

plate();
translate([width / 2, width / 2, 3]) rounded_post(height);
for (a = [0 : 90 : 270])
    rotate([0, 0, a]) translate([width / 2 - 4, width / 2 - 4, 3]) peg();
SCAD
row ours/scad-design.scad "\`include\`, \`module\`, \`for\`, \`\$fn\`, block comment, string escapes, \`</script>\` in a comment" "ours: highlighted source"
cat >"$out/ours/scad-lib.scad" <<'SCAD'
// Blaze Viewer Quick Look corpus: a parts library with no top-level geometry.
// scad-design.scad includes it. Blaze previews the modules that run alone.

module rounded_post(h = 10, r = 4) {
    cylinder(r = r, h = h);
    translate([0, 0, h]) sphere(r = r);
}

module peg(d = 3, h = 6) {
    cylinder(d = d, h = h, $fn = 24);
}

// A required argument: never previewed on its own.
module needs_size(size) {
    cube(size, center = true);
}
SCAD
row ours/scad-lib.scad "parts library: modules only, the file scad-design.scad includes" "ours: highlighted source"
sed 's/$/\r/' "$out/ours/scad-design.scad" >"$out/ours/scad-crlf.scad"
row ours/scad-crlf.scad "scad-design.scad with CRLF line endings" "ours: highlighted source"

# =================================================================================================
say "ours/: raster formats"
lab "$work/base640.png" 36 "QOI RGB" "$out/ours/qoi-rgb.qoi" -alpha off
row ours/qoi-rgb.qoi "QOI, 3 channels" "$X_PLAN"
magick "$work/base640.png" \( -size 360x640 gradient:white-gray10 -rotate 90 \) -alpha off \
  -compose CopyOpacity -composite "$work/rgba640.png"
lab "$work/rgba640.png" 36 "RGBA" "$work/rgba640-l.png"
magick "$work/rgba640-l.png" "$out/ours/qoi-rgba.qoi"
row ours/qoi-rgba.qoi "QOI, 4 channels, alpha fades left to right" "$X_PLAN"

lab "$work/base320.png" 20 "P1" "pbm:$out/ours/pbm-ascii-p1.pbm" -monochrome -compress none
row ours/pbm-ascii-p1.pbm "PBM ASCII (P1)" "$X_MAC"
lab "$work/base320.png" 20 "P2" "pgm:$out/ours/pgm-ascii-p2.pgm" -colorspace Gray -depth 8 -compress none
row ours/pgm-ascii-p2.pgm "PGM ASCII (P2)" "$X_MAC"
lab "$work/base320.png" 20 "P3" "ppm:$out/ours/ppm-ascii-p3.ppm" -depth 8 -compress none
row ours/ppm-ascii-p3.ppm "PPM ASCII (P3)" "$X_MAC"
lab "$work/base640.png" 36 "P4" "pbm:$out/ours/pbm-binary-p4.pbm" -monochrome
row ours/pbm-binary-p4.pbm "PBM binary (P4), 1 bit" "$X_MAC"
lab "$work/base640.png" 36 "P5" "pgm:$out/ours/pgm-binary-p5.pgm" -colorspace Gray -depth 8
row ours/pgm-binary-p5.pgm "PGM binary (P5)" "$X_MAC"
lab "$work/base640.png" 36 "P6" "ppm:$out/ours/ppm-binary-p6.ppm" -depth 8
row ours/ppm-binary-p6.ppm "PPM binary (P6)" "$X_MAC"
lab "$work/base640.png" 36 "P6 16-bit" "ppm:$out/ours/ppm-16bit.ppm" -depth 16
row ours/ppm-16bit.ppm "PPM binary, maxval 65535 (16 bits per sample)" "$X_MAC"
lab "$work/base640.png" 36 "PNM" "pnm:$out/ours/pnm-p6.pnm" -depth 8
row ours/pnm-p6.pnm "the .pnm extension (P6 inside)" "$X_PLAN"
lab "$work/base640.png" 36 "PAM gray" "pam:$out/ours/pam-gray.pam" -alpha off -colorspace Gray -depth 8
row ours/pam-gray.pam "PAM (P7), TUPLTYPE GRAYSCALE" "$X_PLAN"
lab "$work/base640.png" 36 "PAM RGB" "pam:$out/ours/pam-rgb.pam" -alpha off -depth 8
row ours/pam-rgb.pam "PAM (P7), TUPLTYPE RGB" "$X_PLAN"
magick "$work/rgba640-l.png" -depth 8 "pam:$out/ours/pam-rgba.pam"
row ours/pam-rgba.pam "PAM (P7), TUPLTYPE RGB_ALPHA" "$X_PLAN"
grep -a -q 'TUPLTYPE RGB_ALPHA' "$out/ours/pam-rgba.pam" || die "pam-rgba.pam has no alpha"
lab "$work/rgba640.png" 36 "farbfeld" "farbfeld:$out/ours/farbfeld.ff"
row ours/farbfeld.ff "farbfeld (16-bit RGBA), alpha fades" "$X_PLAN"

# =================================================================================================
say "ours/: comics"
d="$work/cbz-jpeg"
mkdir -p "$d"
cp "$work/pages/page1.jpg" "$d/01.jpg"
cp "$work/pages/page2.jpg" "$d/02.jpg"
cp "$work/pages/page3.jpg" "$d/03.jpg"
cp "$work/pages/page4.jpg" "$d/04.jpg"
printf '<?xml version="1.0"?>\n<ComicInfo><Series>Quick Look corpus</Series><Number>1</Number><PageCount>4</PageCount></ComicInfo>\n' >"$d/ComicInfo.xml"
zipin "$out/ours/comic-jpeg-pages.cbz" "$d" ComicInfo.xml 01.jpg 02.jpg 03.jpg 04.jpg
row ours/comic-jpeg-pages.cbz "4 JPEG pages and a ComicInfo.xml (listed first)" "ours: Page 1"

d="$work/cbz-png"
mkdir -p "$d"
for i in 1 2 3; do magick "$work/pages/page$i.jpg" -resize 50% "$d/page-$i.png"; done
zipin "$out/ours/comic-png-pages.cbz" "$d" page-1.png page-2.png page-3.png
row ours/comic-png-pages.cbz "3 PNG pages" "ours: Page 1"

d="$work/cbz-sort"
mkdir -p "$d/Chapter 01"
page "$d/Chapter 01/p2.jpg" "p2" "#ff4915" "#401000"
page "$d/Chapter 01/p10.jpg" "p10" "#2a6df4" "#0a1a40"
page "$d/Chapter 01/p11.jpg" "p11" "#20a060" "#082818"
cp "$work/cbz-jpeg/ComicInfo.xml" "$d/ComicInfo.xml"
zipin "$out/ours/comic-subfolder-natural-sort.cbz" "$d" \
  "Chapter 01/p10.jpg" "Chapter 01/p11.jpg" "Chapter 01/p2.jpg" ComicInfo.xml
row ours/comic-subfolder-natural-sort.cbz "pages in a subfolder, stored p10, p11, p2: natural sort puts p2 first (plain sort gives p10)" "ours: p2"

cp "$fixtures_rar/lz_nonsolid.rar" "$out/ours/comic-rar5.cbr"
row ours/comic-rar5.cbr "blaze-source fixture lz_nonsolid.rar: RAR5, a.jpg, b.png, notes.txt, sub/c.webp under picture names, but made-up bytes, not pictures" "ours: refused (no page decodes)"
cp "$fixtures_rar/lz_solid.rar" "$out/ours/comic-rar5-solid.cbr"
row ours/comic-rar5-solid.cbr "blaze-source fixture lz_solid.rar: solid RAR5 stored b.png, a.jpg, sub/c.webp (made-up bytes)" "ours: refused (no page decodes)"
cp "$fixtures_rar/rar4_lz_nonsolid.rar" "$out/ours/comic-rar4.cbr"
row ours/comic-rar4.cbr "blaze-source fixture rar4_lz_nonsolid.rar: RAR4, photo.jpg, gradient.bmp among non-images" "ours: gradient.bmp"

# =================================================================================================
say "ours/: videos"
V=640x360
vid ours/mkv-h264-aac.mkv $V "libx264 aac" "MKV, H.264 + AAC" "$X_PLAN" \
  -c:v libx264 -pix_fmt yuv420p -c:a aac -b:a 96k
vid ours/mkv-hevc-10bit.mkv $V "libx265 aac" "MKV, HEVC Main 10 (SDR, BT.709) + AAC" "$X_PLAN" \
  -vf "setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709,format=yuv420p10le" \
  -c:v libx265 -preset fast -x265-params log-level=error -c:a aac -b:a 96k
vid ours/mkv-vp9-opus.mkv $V "libvpx-vp9 libopus" "MKV, VP9 + Opus" "$X_PLAN" \
  -c:v libvpx-vp9 -b:v 600k -deadline realtime -cpu-used 8 -c:a libopus -b:a 64k
vid ours/mkv-av1-opus.mkv $V "libsvtav1 libopus" "MKV, AV1 + Opus" "$X_PLAN" \
  -c:v libsvtav1 -preset 10 -crf 40 -pix_fmt yuv420p -c:a libopus -b:a 64k
vid ours/mkv-hevc-hdr10-pq.mkv 1280x720 "libx265 aac" "MKV, HEVC Main 10 HDR10: BT.2020, PQ, mastering display, MaxCLL" "$X_PLAN" \
  -vf "setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv,format=yuv420p10le" \
  -c:v libx265 -preset fast \
  -x265-params "log-level=error:hdr10=1:hdr10-opt=1:master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,1):max-cll=1000,400" \
  -c:a aac -b:a 96k

miss=$(missing_enc libx264 aac libopus srt)
if [ -z "$miss" ]; then
  printf '1\n00:00:00,500 --> 00:00:02,500\nFirst subtitle line\n\n2\n00:00:03,000 --> 00:00:04,800\nSecond subtitle line\n' >"$work/eng.srt"
  ff -f lavfi -i "testsrc2=s=$V:r=30:d=$DUR" \
    -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=$DUR" \
    -f lavfi -i "sine=frequency=660:sample_rate=48000:duration=$DUR" \
    -i "$work/eng.srt" \
    -map 0:v -map 1:a -map 2:a -map 3:s \
    -c:v libx264 -pix_fmt yuv420p -c:a:0 aac -b:a:0 96k -c:a:1 libopus -b:a:1 64k -c:s srt \
    -metadata:s:a:0 language=eng -metadata:s:a:0 title="English (440 Hz)" \
    -metadata:s:a:1 language=fra -metadata:s:a:1 title="French (660 Hz)" \
    -metadata:s:s:0 language=eng -metadata:s:s:0 title="English" \
    -disposition:a:0 default -disposition:a:1 0 \
    "$out/ours/mkv-two-audio-srt.mkv"
  row ours/mkv-two-audio-srt.mkv "MKV, H.264, two audio tracks (eng AAC 440 Hz, fra Opus 660 Hz), SRT subtitles (eng)" "$X_PLAN"
else
  skip ours/mkv-two-audio-srt.mkv "this ffmpeg has no encoder: $miss"
fi

miss=$(missing_enc libx264 aac)
if [ -z "$miss" ]; then
  ff -f lavfi -i "color=black:s=$V:r=30:d=2" -f lavfi -i "testsrc2=s=$V:r=30:d=3" \
    -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=$DUR" \
    -filter_complex "[0:v][1:v]concat=n=2:v=1:a=0[v]" -map "[v]" -map 2:a \
    -c:v libx264 -pix_fmt yuv420p -c:a aac -b:a 96k "$out/ours/mkv-black-lead-in.mkv"
  row ours/mkv-black-lead-in.mkv "MKV, 2 s of black then the pattern: the poster must not be black" "ours: pattern poster"
else
  skip ours/mkv-black-lead-in.mkv "this ffmpeg has no encoder: $miss"
fi

vid ours/webm-vp8-opus.webm $V "libvpx libopus" "WebM, VP8 + Opus" "$X_PLAN" \
  -c:v libvpx -b:v 800k -deadline realtime -cpu-used 8 -c:a libopus -b:a 64k
vid ours/webm-vp9-opus.webm $V "libvpx-vp9 libopus" "WebM, VP9 + Opus" "$X_PLAN" \
  -c:v libvpx-vp9 -b:v 600k -deadline realtime -cpu-used 8 -c:a libopus -b:a 64k
vid ours/webm-av1-opus.webm $V "libsvtav1 libopus" "WebM, AV1 + Opus" "$X_PLAN" \
  -c:v libsvtav1 -preset 10 -crf 40 -pix_fmt yuv420p -c:a libopus -b:a 64k
vid ours/avi-xvid-mp3.avi $V "mpeg4 libmp3lame" "AVI, MPEG-4 Part 2 tagged XVID + MP3" "$X_PLAN" \
  -c:v mpeg4 -q:v 5 -tag:v XVID -c:a libmp3lame -b:a 128k
vid ours/avi-mjpeg-pcm.avi $V "mjpeg pcm_s16le" "AVI, MJPEG + PCM (camera style)" "macOS (AVFoundation plays MJPEG AVI)" \
  -c:v mjpeg -q:v 5 -pix_fmt yuvj420p -c:a pcm_s16le
vid ours/avi-h264-mp3.avi $V "libx264 libmp3lame" "AVI, H.264 + MP3" "$X_PLAN" \
  -c:v libx264 -pix_fmt yuv420p -c:a libmp3lame -b:a 128k
vid ours/wmv-wmv2-wmav2.wmv $V "wmv2 wmav2" "WMV, Windows Media Video 8 (wmv2) + WMA v2" "$X_PLAN" \
  -c:v wmv2 -b:v 1500k -c:a wmav2 -b:a 128k -f asf
vid ours/asf-wmv2-wmav2.asf $V "wmv2 wmav2" "ASF, wmv2 + wmav2 (the .asf extension)" "$X_PLAN" \
  -c:v wmv2 -b:v 1500k -c:a wmav2 -b:a 128k -f asf

# =================================================================================================
say "native/: images"
N=native
lab "$work/base1280.png" 64 "JPEG" "$out/$N/jpeg.jpg" -quality 88
row $N/jpeg.jpg "JPEG" "$X_MAC"
cp "$out/$N/jpeg.jpg" "$out/$N/jpeg-alias.jpe"
row $N/jpeg-alias.jpe "the .jpe extension (same bytes as jpeg.jpg)" "$X_MAC"
cp "$out/$N/jpeg.jpg" "$out/$N/jpeg-alias.jfif"
row $N/jpeg-alias.jfif "the .jfif extension" "$X_MAC"
lab "$work/base1280.png" 64 "PNG" "$out/$N/png.png"
row $N/png.png "PNG" "$X_MAC"
if [ -z "$(missing_enc gif)" ]; then
  ff -f lavfi -i "testsrc2=s=480x270:r=10:d=2" \
    -vf "split[a][b];[a]palettegen[p];[b][p]paletteuse" -loop 0 "$out/$N/gif-animated.gif"
  row $N/gif-animated.gif "animated GIF, 2 s at 10 fps" "$X_MAC"
else
  skip $N/gif-animated.gif "this ffmpeg has no gif encoder"
fi
lab "$work/base1280.png" 64 "BMP" "$out/$N/bmp.bmp"
row $N/bmp.bmp "BMP" "$X_MAC"
cp "$out/$N/bmp.bmp" "$out/$N/bmp-alias.dib"
row $N/bmp-alias.dib "the .dib extension" "$X_MAC"
lab "$work/base1280.png" 64 "TIFF" "$out/$N/tiff.tiff" -compress lzw
row $N/tiff.tiff "TIFF, LZW" "$X_MAC"
cp "$out/$N/tiff.tiff" "$out/$N/tiff-alias.tif"
row $N/tiff-alias.tif "the .tif extension" "$X_MAC"
lab "$work/base1280.png" 64 "WebP" "$out/$N/webp.webp" -quality 80
row $N/webp.webp "WebP, lossy" "$X_MAC"
lab "$work/base1280.png" 64 "TGA" "$out/$N/tga.tga"
row $N/tga.tga "Targa (no magic number; routed by extension)" "$X_MAC"
if magick_writes HEIC; then
  lab "$work/base1280.png" 64 "HEIC" "$out/$N/heic.heic" -quality 60
  row $N/heic.heic "HEIC, SDR" "$X_MAC"
  cp "$out/$N/heic.heic" "$out/$N/heic-alias.heif"
  row $N/heic-alias.heif "the .heif extension" "$X_MAC"
  cp "$out/$N/heic.heic" "$out/$N/heic-alias.hif"
  row $N/heic-alias.hif "the .hif extension (camera HEIF; not in the macOS survey)" "macOS (unverified)"
else
  skip $N/heic.heic "ImageMagick here cannot write HEIC"
fi
if magick_writes AVIF; then
  lab "$work/base1280.png" 64 "AVIF" "$out/$N/avif.avif" -quality 60
  row $N/avif.avif "AVIF, SDR still" "$X_MAC"
else
  skip $N/avif.avif "ImageMagick here cannot write AVIF"
fi
cp "$fixtures_decode/hdr/pq-card.heic" "$out/$N/heic-hdr-pq.heic"
row $N/heic-hdr-pq.heic "blaze-decode fixture hdr/pq-card.heic: HDR, PQ" "$X_MAC"
cp "$fixtures_decode/hdr/pq-card.avif" "$out/$N/avif-hdr-pq.avif"
row $N/avif-hdr-pq.avif "blaze-decode fixture hdr/pq-card.avif: HDR, PQ" "$X_MAC"
cp "$fixtures_decode/avis/vardur_64x64.avif" "$out/$N/avif-animated.avif"
row $N/avif-animated.avif "blaze-decode fixture avis/vardur_64x64.avif: animated AVIF, sequence only (no still item), 64 px" "macOS (unverified: sips can't read it)"
if command -v cjxl >/dev/null 2>&1; then
  lab "$work/base1280.png" 64 "JPEG XL" "$work/jxl-src.png"
  cjxl -q 85 "$work/jxl-src.png" "$out/$N/jxl.jxl" >/dev/null 2>&1
  row $N/jxl.jxl "JPEG XL, lossy (cjxl)" "$X_MAC"
else
  skip $N/jxl.jxl "no cjxl here; the two fixture JXLs below still cover the format"
fi
cp "$fixtures_decode/jxl/p3-lossless.jxl" "$out/$N/jxl-p3-lossless.jxl"
row $N/jxl-p3-lossless.jxl "blaze-decode fixture jxl/p3-lossless.jxl: Display P3" "$X_MAC"
cp "$fixtures_decode/hdr/pq-card.jxl" "$out/$N/jxl-hdr-pq.jxl"
row $N/jxl-hdr-pq.jxl "blaze-decode fixture hdr/pq-card.jxl: HDR, PQ" "$X_MAC"
lab "$work/base1280.png" 64 "PSD" "$out/$N/psd.psd"
row $N/psd.psd "Photoshop, flattened RGB" "$X_MAC"
cp "$fixtures_decode/solid_3x2_16_rle.psd" "$out/$N/psd-16bit-rle.psd"
row $N/psd-16bit-rle.psd "blaze-decode fixture solid_3x2_16_rle.psd: 16-bit, RLE, 3x2 px" "$X_MAC"
if [ -z "$(missing_enc exr)" ]; then
  lab "$work/base1280.png" 64 "EXR" "$work/exr-src.png"
  ff -i "$work/exr-src.png" -frames:v 1 -pix_fmt gbrpf32le -c:v exr "$out/$N/exr.exr"
  row $N/exr.exr "OpenEXR, 32-bit float, scanline" "$X_MAC"
else
  skip $N/exr.exr "this ffmpeg has no exr encoder"
fi
lab "$work/base1280.png" 64 "Radiance HDR" "$out/$N/radiance.hdr"
row $N/radiance.hdr "Radiance RGBE" "$X_MAC"
lab "$work/base1280.png" 64 "DDS" "$out/$N/dds.dds" -define dds:compression=dxt1
row $N/dds.dds "DirectDraw Surface, DXT1" "$X_MAC"
cp "$repo/crates/blaze-app/icons/blazeviewer.ico" "$out/$N/ico.ico"
row $N/ico.ico "Blaze Viewer's own icon (multi-size ICO)" "$X_MAC"
svg() {
  cat <<SVG
<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" width="1280" height="720" viewBox="0 0 1280 720">
  <defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1">
    <stop offset="0" stop-color="#ff4915"/><stop offset="1" stop-color="#2a6df4"/>
  </linearGradient></defs>
  <rect width="1280" height="720" fill="url(#g)"/>
  <circle cx="640" cy="340" r="220" fill="none" stroke="#fff" stroke-width="24"/>
  <path d="M440 540 L840 140" stroke="#fff" stroke-width="16" stroke-linecap="round"/>
  <text x="640" y="680" font-family="Helvetica, Arial, sans-serif" font-size="64"
        text-anchor="middle" fill="#fff">$1</text>
</svg>
SVG
}
svg SVG >"$out/$N/svg.svg"
row $N/svg.svg "SVG: gradient, stroke, text" "macOS (web previewer)"
svg SVGZ | gzip -9 -n >"$out/$N/svgz.svgz"
row $N/svgz.svgz "gzip-compressed SVG" "macOS (same type as SVG; not in the survey)"
py meshes "$out/$N/stl-binary-torus.stl" "$out/$N/obj-torus.obj" "$out/$N/stl-ascii-cube.stl"
row $N/stl-binary-torus.stl "binary STL, torus, 9216 triangles" "macOS (3D)"
row $N/stl-ascii-cube.stl "ASCII STL, 20 mm cube" "macOS (3D)"
row $N/obj-torus.obj "Wavefront OBJ, the same torus" "macOS (3D)"

say "native/: videos"
vid $N/mp4-h264-aac.mp4 $V "libx264 aac" "MP4, H.264 + AAC, faststart" "$X_MAC" \
  -c:v libx264 -pix_fmt yuv420p -c:a aac -b:a 96k -movflags +faststart
vid $N/mov-hevc-aac.mov $V "libx265 aac" "QuickTime, HEVC (hvc1) + AAC" "$X_MAC" \
  -c:v libx265 -preset fast -x265-params log-level=error -pix_fmt yuv420p -tag:v hvc1 \
  -c:a aac -b:a 96k -movflags +faststart
if [ -f "$out/$N/mov-hevc-aac.mov" ]; then
  cp "$out/$N/mov-hevc-aac.mov" "$out/$N/qt-alias.qt"
  row $N/qt-alias.qt "the .qt extension (same bytes as the MOV)" "$X_MAC"
fi
vid $N/m4v-h264-aac.m4v $V "libx264 aac" "M4V, H.264 + AAC" "$X_MAC" \
  -c:v libx264 -pix_fmt yuv420p -c:a aac -b:a 96k -movflags +faststart
vid $N/mpg-mpeg2-mp2.mpg $V "mpeg2video mp2" "MPEG-2 program stream (VOB style), MPEG-2 video + MP2" "$X_MAC" \
  -c:v mpeg2video -q:v 4 -c:a mp2 -b:a 192k -f vob
vid $N/mpeg-mpeg1-mp2.mpeg $V "mpeg1video mp2" "MPEG-1 system stream, the .mpeg extension" "$X_MAC" \
  -c:v mpeg1video -q:v 4 -c:a mp2 -b:a 192k -f mpeg
vid $N/mts-h264-ac3.mts $V "libx264 ac3" "AVCHD style: M2TS (192-byte packets), H.264 + AC-3, .mts" "$X_MAC" \
  -c:v libx264 -pix_fmt yuv420p -c:a ac3 -b:a 192k -f mpegts -mpegts_m2ts_mode 1
vid $N/m2ts-h264-ac3.m2ts $V "libx264 ac3" "M2TS, H.264 + AC-3, .m2ts" "$X_MAC" \
  -c:v libx264 -pix_fmt yuv420p -c:a ac3 -b:a 192k -f mpegts -mpegts_m2ts_mode 1
vid $N/3gp-h264-aac.3gp 352x288 "libx264 aac" "3GP, H.264 baseline + AAC" "$X_MAC" \
  -c:v libx264 -profile:v baseline -pix_fmt yuv420p -c:a aac -b:a 64k -ac 1 -f 3gp
vid $N/3g2-h264-aac.3g2 352x288 "libx264 aac" "3G2, H.264 baseline + AAC" "$X_MAC" \
  -c:v libx264 -profile:v baseline -pix_fmt yuv420p -c:a aac -b:a 64k -ac 1 -f 3g2

# =================================================================================================
say "unclaimed/: plain archives"
d="$work/arch"
mkdir -p "$d/images"
cp "$work/pages/page1.jpg" "$d/images/01.jpg"
cp "$work/pages/page2.jpg" "$d/images/02.jpg"
printf 'Blaze Viewer Quick Look corpus: an archive Blaze opens as a door.\n' >"$d/readme.txt"
U=unclaimed
zipin "$out/$U/archive.zip" "$d" images/01.jpg images/02.jpg readme.txt
row $U/archive.zip "ZIP with two JPEGs and a text file" "$X_NOBODY"
(cd "$d" && 7z a -bd -bso0 -bsp0 "$out/$U/archive.7z" images readme.txt)
row $U/archive.7z "7z, same contents" "$X_NOBODY"
cp "$fixtures_rar/lz_nonsolid.rar" "$out/$U/archive.rar"
row $U/archive.rar "RAR5 (blaze-source fixture lz_nonsolid.rar)" "$X_NOBODY"
find "$d" -exec touch -t 202601010000 {} +
tar --no-xattrs --no-mac-metadata --uid 0 --gid 0 --uname root --gname wheel \
  -cf "$work/a.tar" -C "$d" images readme.txt
cp "$work/a.tar" "$out/$U/archive.tar"
row $U/archive.tar "tar" "$X_NOBODY"
gzip -9 -n -c "$work/a.tar" >"$out/$U/archive.tar.gz"
row $U/archive.tar.gz "tar + gzip" "$X_NOBODY"
cp "$out/$U/archive.tar.gz" "$out/$U/archive.tgz"
row $U/archive.tgz "the .tgz extension" "$X_NOBODY"
bzip2 -9 -c "$work/a.tar" >"$out/$U/archive.tar.bz2"
row $U/archive.tar.bz2 "tar + bzip2" "$X_NOBODY"
cp "$out/$U/archive.tar.bz2" "$out/$U/archive.tbz2"
row $U/archive.tbz2 "the .tbz2 extension" "$X_NOBODY"
cp "$out/$U/archive.tar.bz2" "$out/$U/archive.tbz"
row $U/archive.tbz "the .tbz extension" "$X_NOBODY"
zstd -q -19 -c "$work/a.tar" >"$out/$U/archive.tar.zst"
row $U/archive.tar.zst "tar + zstd" "$X_NOBODY"
cp "$out/$U/archive.tar.zst" "$out/$U/archive.tzst"
row $U/archive.tzst "the .tzst extension" "$X_NOBODY"
xz -9 -c "$work/a.tar" >"$out/$U/archive.tar.xz"
row $U/archive.tar.xz "tar + xz" "$X_NOBODY"
cp "$out/$U/archive.tar.xz" "$out/$U/archive.txz"
row $U/archive.txz "the .txz extension" "$X_NOBODY"

# =================================================================================================
say "malformed/"
M=malformed
# The valid file each format's truncated copy is cut from (the first that exists).
first_of() {
  local f
  for f in "$@"; do
    if [ -f "$out/$f" ]; then
      printf '%s\n' "$f"
      return 0
    fi
  done
  return 1
}
for ext in dwg dxf 3mf step stp scad qoi pbm pgm ppm pnm pam ff cbz cbr mkv webm avi wmv asf; do
  case $ext in
    dwg) src=$(first_of ours/dwg-2000.dwg ours/dwg-2018.dwg ours/dwg-r14.dwg || true) ;;
    dxf) src=$(first_of ours/dxf-2018.dxf ours/dxf-minimal-r12.dxf || true) ;;
    3mf) src=$(first_of ours/3mf-cube-gears.3mf ours/3mf-minimal-cube.3mf || true) ;;
    step) src=ours/step-cylinder.step ;;
    stp) src=ours/stp-box.stp ;;
    scad) src=ours/scad-design.scad ;;
    qoi) src=ours/qoi-rgb.qoi ;;
    pbm) src=ours/pbm-binary-p4.pbm ;;
    pgm) src=ours/pgm-binary-p5.pgm ;;
    ppm) src=ours/ppm-binary-p6.ppm ;;
    pnm) src=ours/pnm-p6.pnm ;;
    pam) src=ours/pam-rgb.pam ;;
    ff) src=ours/farbfeld.ff ;;
    cbz) src=ours/comic-jpeg-pages.cbz ;;
    cbr) src=ours/comic-rar5.cbr ;;
    mkv) src=$(first_of ours/mkv-h264-aac.mkv ours/mkv-vp9-opus.mkv || true) ;;
    webm) src=$(first_of ours/webm-vp9-opus.webm ours/webm-vp8-opus.webm || true) ;;
    avi) src=$(first_of ours/avi-xvid-mp3.avi ours/avi-h264-mp3.avi || true) ;;
    wmv) src=$(first_of ours/wmv-wmv2-wmav2.wmv || true) ;;
    asf) src=$(first_of ours/asf-wmv2-wmav2.asf || true) ;;
  esac
  case $ext in
    dwg | dxf) x_bad=$X_REFUSE x_cut="ours: refused, or what was read before the cut" ;;
    3mf | step | stp) x_bad=$X_REFUSE x_cut=$X_REFUSE ;;
    scad) x_bad="ours: source view, bytes escaped" x_cut="ours: source view of the first half" ;;
    pbm | pgm | ppm) x_bad="macOS: plain card (ours if claimed: refused)" x_cut=$x_bad ;;
    cbr) x_bad=$X_REFUSE_PLAN x_cut="ours: refused (the RAR5 fixture holds no real pictures)" ;;
    mkv | webm | avi | wmv | asf)
      x_bad=$X_REFUSE_PLAN x_cut="ours: a poster from the half that is there, or refused" ;;
    *) x_bad=$X_REFUSE_PLAN x_cut=$X_REFUSE_PLAN ;;
  esac
  if [ -n "$src" ]; then
    half "$out/$src" "$out/$M/$ext-truncated.$ext"
    row "$M/$ext-truncated.$ext" "first half of ${src#*/}" "$x_cut"
  else
    skip "$M/$ext-truncated.$ext" "no valid $ext to cut (see the other skips)"
  fi
  py garbage "$out/$M/$ext-garbage.$ext" 65536 "ql-corpus-$ext"
  row "$M/$ext-garbage.$ext" "64 KiB of random bytes (seeded)" "$x_bad"
  : >"$out/$M/$ext-empty.$ext"
  [ "$ext" = scad ] && x_empty="ours: empty source view" || x_empty=$x_bad
  row "$M/$ext-empty.$ext" "zero bytes" "$x_empty"
done

awk -v bad="#9999 = CARTESIAN_POINT('bad', ('bad'));" \
  '/^ENDSEC;/ { n++; if (n == 2) print bad } { print }' \
  "$fixtures_mesh/box.step" >"$out/$M/step-one-bad-record.step"
has_text "$out/$M/step-one-bad-record.step" "#9999"
row $M/step-one-bad-record.step "box.step plus one refused record (#9999, the monstertruck eprintln path)" "ours: the box (the bad record is skipped)"
printf '0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n' >"$out/$M/dxf-no-entities.dxf"
row $M/dxf-no-entities.dxf "a valid DXF with nothing to draw" "ours: refused (empty drawing)"
py no_model_3mf "$out/$M/3mf-missing-model.3mf"
row $M/3mf-missing-model.3mf "3MF package whose relationship points at a model part that is not there" "$X_REFUSE"

d="$work/cbz-noimg"
mkdir -p "$d"
printf 'No pages in here.\n' >"$d/readme.txt"
zipin "$out/$M/cbz-no-images.cbz" "$d" readme.txt
row $M/cbz-no-images.cbz "CBZ holding only a .txt" "ours: refused (no pages)"
d="$work/cbz-mixed"
mkdir -p "$d"
printf '// Not a page.\ncube(10);\n' >"$d/a-model.scad"
printf 'Not a page either.\n' >"$d/b-notes.txt"
page "$d/c-page.jpg" "JPEG" "#20a060" "#082818"
zipin "$out/$M/cbz-scad-txt-jpeg.cbz" "$d" a-model.scad b-notes.txt c-page.jpg
row $M/cbz-scad-txt-jpeg.cbz "a .scad and a .txt listed before the one JPEG: the .scad is never a page" "ours: the JPEG page"
d="$work/cbz-enc"
mkdir -p "$d"
cp "$work/pages/page1.jpg" "$d/01.jpg"
cp "$work/pages/page2.jpg" "$d/02.jpg"
(cd "$d" && touch -t 202601010000 01.jpg 02.jpg && zip -q -X -D -P test "$out/$M/cbz-encrypted.cbz" 01.jpg 02.jpg)
row $M/cbz-encrypted.cbz "ZIP encrypted with password 'test' (ZipCrypto), renamed .cbz" "ours: refused (no password prompt)"
cp "$fixtures_rar/encrypted.rar" "$out/$M/cbr-encrypted.cbr"
row $M/cbr-encrypted.cbr "blaze-source fixture encrypted.rar: RAR5, encrypted entries" "ours: refused"
cp "$fixtures_rar/hdr_encrypted.rar" "$out/$M/cbr-header-encrypted.cbr"
row $M/cbr-header-encrypted.cbr "blaze-source fixture hdr_encrypted.rar: RAR5, encrypted headers (-hp)" "ours: refused"
mkv_src=$(first_of ours/mkv-h264-aac.mkv ours/mkv-vp9-opus.mkv || true)
if [ -n "$mkv_src" ]; then
  py mkv_header_only "$out/$mkv_src" "$out/$M/mkv-header-only.mkv"
  row $M/mkv-header-only.mkv "${mkv_src#*/} with everything from the first Cluster on zeroed" "ours: refused (no frames)"
else
  skip $M/mkv-header-only.mkv "no MKV was made"
fi
py bomb "$out/$M/pbm-dimension-bomb.pbm" pbm
row $M/pbm-dimension-bomb.pbm "P4 header claiming 100000 x 100000 over 64 bytes" "macOS: plain card (ours if claimed: refused before allocating)"
py bomb "$out/$M/qoi-dimension-bomb.qoi" qoi
row $M/qoi-dimension-bomb.qoi "QOI header claiming 100000 x 100000 over a few pixels" "ours: refused before allocating"
py bomb "$out/$M/ff-dimension-bomb.ff" ff
row $M/ff-dimension-bomb.ff "farbfeld header claiming 100000 x 100000" "ours: refused before allocating"

# =================================================================================================
say "limits/"
L=limits
py noise_qoi "$out/$L/qoi-over-64mib.qoi" 4200 4200 ql-corpus-noise
row $L/qoi-over-64mib.qoi "valid 4200 x 4200 QOI of noise, $(size_of "$out/$L/qoi-over-64mib.qoi") bytes: over the 64 MiB input cap" "ours: refused (too large)"
py pbm_p4 "$out/$L/pnm-p4-20000x20000.pnm" 20000 20000
row $L/pnm-p4-20000x20000.pnm "P4 bitmap, 20000 x 20000 (400 MP) in 50 MB: under the byte cap, huge in pixels" "ours: refused (over the 100 MP pixel cap)"
py big3mf "$out/$L/3mf-4m-triangles.3mf" 1415
row $L/3mf-4m-triangles.3mf "wavy sheet, 3998792 triangles, 2 M vertices (269 MB of XML, deflated): under the byte cap, over the 3 M triangle cap" "ours: refused (too many triangles)"
d="$work/cbz-big"
mkdir -p "$d"
if [ -z "$(missing_enc mjpeg)" ]; then
  ff -f lavfi -i "testsrc2=s=12000x12000:d=1" -frames:v 1 -c:v mjpeg -q:v 4 -pix_fmt yuvj420p "$d/001.jpg"
  cp "$work/pages/page2.jpg" "$d/002.jpg"
  (cd "$d" && touch -t 202601010000 001.jpg 002.jpg && zip -q -X -D -0 "$out/$L/cbz-12000px-first-page.cbz" 001.jpg 002.jpg)
  row $L/cbz-12000px-first-page.cbz "first page a 12000 x 12000 JPEG (144 MP), stored" "ours: refused (over the 100 MP pixel cap)"
else
  skip $L/cbz-12000px-first-page.cbz "this ffmpeg has no mjpeg encoder"
fi
{
  printf '// Blaze Viewer Quick Look corpus: about 600 KB of OpenSCAD, over the 512 KB display cap.\n'
  printf '// The top level draws one cube; the modules below all need an argument, so none runs.\n'
  printf 'cube(10);\n\n'
  awk 'BEGIN {
    for (i = 1; i <= 2450; i++) {
      printf "// Block %04d: repeated filler so the file passes the cap.\n", i
      printf "module filler_%04d(size, label = \"part %04d\") {\n", i, i
      printf "    for (k = [0 : 3]) translate([k * size, %d * 0.5, 0]) cube([size, size, 1.5]);\n", i
      printf "    echo(str(\"filler \", label, \" with $fn = \", $fn));\n"
      printf "}\n\n"
    }
  }'
  printf '// Last line: past the 512 KB cap, so a capped view never shows it.\n'
} >"$out/$L/scad-600kb.scad"
row $L/scad-600kb.scad "$(size_of "$out/$L/scad-600kb.scad") bytes of OpenSCAD: over the 512 KB display cap" "ours: source view cut at 512 KB, with a note"

# =================================================================================================
say "privacy/"
P=privacy
T=$CONTENT_TOK
CT_NOTE="content token"
dxf_text "$T" >"$out/$P/dxf-$NAME_TOK.dxf"
has_text "$out/$P/dxf-$NAME_TOK.dxf" "$T"
row "$P/dxf-$NAME_TOK.dxf" "$CT_NOTE in a TEXT entity and the 999 comment" "$X_OURS"
dwg_src=$(first_of ours/dwg-2018.dwg ours/dwg-2000.dwg ours/dwg-r14.dwg || true)
if [ -n "$dwg_src" ]; then
  cp "$out/$dwg_src" "$out/$P/dwg-$NAME_TOK.dwg"
  row "$P/dwg-$NAME_TOK.dwg" "name only (copy of ${dwg_src#*/}; no DWG writer here)" "$X_OURS"
else
  skip "$P/dwg-$NAME_TOK.dwg" "no DWG was downloaded"
fi
py mini3mf "$out/$P/3mf-$NAME_TOK.3mf" "$T" 1
has_text "$out/$P/3mf-$NAME_TOK.3mf" "$T"
row "$P/3mf-$NAME_TOK.3mf" "$CT_NOTE in the Title and Description metadata and the object name (stored, not deflated)" "$X_OURS"
sed -e "s/^FILE_DESCRIPTION(('[^']*')/FILE_DESCRIPTION(('$T description')/" \
  -e "s/^FILE_NAME('',/FILE_NAME('$T-file-name',/" \
  -e "s/PRODUCT('','',''/PRODUCT('$T','$T product',''/" \
  "$fixtures_mesh/box.step" >"$out/$P/step-$NAME_TOK.step"
[ "$(grep -c "$T" "$out/$P/step-$NAME_TOK.step")" -ge 3 ] || die "privacy STEP is missing the content token"
row "$P/step-$NAME_TOK.step" "$CT_NOTE in FILE_DESCRIPTION, FILE_NAME and PRODUCT strings" "$X_OURS"
cp "$out/$P/step-$NAME_TOK.step" "$out/$P/stp-$NAME_TOK.stp"
row "$P/stp-$NAME_TOK.stp" "the same with the .stp extension" "$X_OURS"
awk -v bad="#9999 = CARTESIAN_POINT('$T-refused-record', ('bad'));" \
  '/^ENDSEC;/ { n++; if (n == 2) print bad } { print }' \
  "$fixtures_mesh/box.step" >"$out/$P/step-refused-record-$NAME_TOK.step"
has_text "$out/$P/step-refused-record-$NAME_TOK.step" "$T"
row "$P/step-refused-record-$NAME_TOK.step" "$CT_NOTE only in a record the reader refuses (the eprintln path, as gate run C)" "ours: the box"
{
  printf '// %s: in a comment\n' "$T"
  printf 'label = "%s in a string";\n' "$T"
  printf 'echo(label);\n$fn = 32;\ncylinder(d = 20, h = 10);\n'
} >"$out/$P/scad-$NAME_TOK.scad"
has_text "$out/$P/scad-$NAME_TOK.scad" "$T"
row "$P/scad-$NAME_TOK.scad" "$CT_NOTE in a comment and a string (Quick Look's WebKit renders this one)" "ours: highlighted source"
cp "$out/ours/qoi-rgb.qoi" "$out/$P/qoi-$NAME_TOK.qoi"
row "$P/qoi-$NAME_TOK.qoi" "name only (QOI has no text)" "$X_PLAN"
for spec in pbm:pbm-binary-p4.pbm pgm:pgm-binary-p5.pgm ppm:ppm-binary-p6.ppm pnm:pnm-p6.pnm pam:pam-rgb.pam; do
  ext=${spec%%:*}
  py pnm_comment "$out/ours/${spec#*:}" "$out/$P/$ext-$NAME_TOK.$ext" "$T"
  has_text "$out/$P/$ext-$NAME_TOK.$ext" "$T"
  case $ext in pbm | pgm | ppm) x=$X_MAC ;; *) x=$X_PLAN ;; esac
  row "$P/$ext-$NAME_TOK.$ext" "$CT_NOTE in a header comment line" "$x"
done
cp "$out/ours/farbfeld.ff" "$out/$P/ff-$NAME_TOK.ff"
row "$P/ff-$NAME_TOK.ff" "name only (farbfeld has no text)" "$X_PLAN"
d="$work/cbz-priv"
mkdir -p "$d"
cp "$work/pages/page1.jpg" "$d/$T-page-1.jpg"
cp "$work/pages/page2.jpg" "$d/page-2.jpg"
(cd "$d" && touch -t 202601010000 ./*.jpg &&
  printf '%s zip comment\n' "$T" | zip -q -X -D -z "$out/$P/cbz-$NAME_TOK.cbz" "$T-page-1.jpg" page-2.jpg)
has_text "$out/$P/cbz-$NAME_TOK.cbz" "$T"
row "$P/cbz-$NAME_TOK.cbz" "$CT_NOTE in the first page's file name and the ZIP comment" "ours: Page 1"
cp "$fixtures_rar/rar4_lz_nonsolid.rar" "$out/$P/cbr-$NAME_TOK.cbr"
row "$P/cbr-$NAME_TOK.cbr" "name only (no RAR writer here; rar4_lz_nonsolid.rar)" "ours: gradient.bmp"

# Music plays by itself in Quick Look (task #303), so these two are silent.
py silent_mod "$out/$P/mod-$NAME_TOK.mod" "$T"
has_text "$out/$P/mod-$NAME_TOK.mod" "$T"
row "$P/mod-$NAME_TOK.mod" "$CT_NOTE in the title and the sample names; silent" "ours: notes and names"
if [ -z "$(missing_enc libopus)" ]; then
  ff -f lavfi -i "anullsrc=r=48000:cl=stereo" -t $DUR -c:a libopus -metadata title="$T title" -metadata artist="$T artist" "$out/$P/mka-$NAME_TOK.mka"
  has_text "$out/$P/mka-$NAME_TOK.mka" "$T"
  row "$P/mka-$NAME_TOK.mka" "$CT_NOTE in the title and artist tags; silent" "ours: facts and a player"
else
  skip "$P/mka-$NAME_TOK.mka" "this ffmpeg has no encoder: libopus"
fi

miss=$(missing_enc libx264 aac srt)
if [ -z "$miss" ]; then
  printf '1\n00:00:00,500 --> 00:00:04,500\n%s subtitle line\n' "$T" >"$work/priv.srt"
  ff -f lavfi -i "testsrc2=s=$V:r=30:d=$DUR" \
    -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=$DUR" -i "$work/priv.srt" \
    -map 0:v -map 1:a -map 2:s -c:v libx264 -pix_fmt yuv420p -c:a aac -b:a 96k -c:s srt \
    -metadata title="$T title" -metadata comment="$T comment" \
    -metadata:s:a:0 title="$T audio" -metadata:s:s:0 language=eng \
    "$out/$P/mkv-$NAME_TOK.mkv"
  has_text "$out/$P/mkv-$NAME_TOK.mkv" "$T"
  row "$P/mkv-$NAME_TOK.mkv" "$CT_NOTE in the title and comment tags, the audio track title and the subtitle text" "$X_PLAN"
else
  skip "$P/mkv-$NAME_TOK.mkv" "this ffmpeg has no encoder: $miss"
fi
vid "$P/webm-$NAME_TOK.webm" $V "libvpx-vp9 libopus" "$CT_NOTE in the title tag" "$X_PLAN" \
  -c:v libvpx-vp9 -b:v 600k -deadline realtime -cpu-used 8 -c:a libopus -b:a 64k -metadata title="$T title"
vid "$P/avi-$NAME_TOK.avi" $V "mpeg4 libmp3lame" "$CT_NOTE in the INFO title (INAM)" "$X_PLAN" \
  -c:v mpeg4 -q:v 5 -tag:v XVID -c:a libmp3lame -b:a 128k -metadata title="$T title"
vid "$P/wmv-$NAME_TOK.wmv" $V "wmv2 wmav2" "$CT_NOTE in the title (UTF-16LE in ASF)" "$X_PLAN" \
  -c:v wmv2 -b:v 1500k -c:a wmav2 -b:a 128k -f asf -metadata title="$T title"
vid "$P/asf-$NAME_TOK.asf" $V "wmv2 wmav2" "$CT_NOTE in the title (UTF-16LE in ASF)" "$X_PLAN" \
  -c:v wmv2 -b:v 1500k -c:a wmav2 -b:a 128k -f asf -metadata title="$T title"
for f in "$P/webm-$NAME_TOK.webm" "$P/avi-$NAME_TOK.avi"; do
  if [ -f "$out/$f" ]; then has_text "$out/$f" "$T"; fi
done

# =================================================================================================
say "writing README.md"
human() { awk -v b="$1" 'BEGIN { if (b < 1024) printf "%d B", b; else if (b < 1048576) printf "%.1f KiB", b / 1024; else printf "%.1f MiB", b / 1048576 }'; }
table() { # SECTION: the rows of one folder as a table, with sizes
  local f=$work/rows-$1 p t x
  [ -f "$f" ] || { printf '(none)\n\n'; return 0; }
  printf '| File | Size | Tests | Expected |\n|---|---|---|---|\n'
  while IFS="$(printf '\t')" read -r p t x; do
    printf '| `%s` | %s | %s | %s |\n' "${p#*/}" "$(human "$(size_of "$out/$p")")" "$t" "$x"
  done <"$f"
  printf '\n'
}
total=$(du -sk "$out" | awk '{ printf "%.0f MiB", $1 / 1024 }')
rev=$(git -C "$repo" rev-parse --short HEAD 2>/dev/null || echo unknown)
{
  cat <<EOF
# Quick Look test corpus

Made by \`scripts/ql-corpus.sh\` at commit $rev (task #172). Don't edit it: change the script and
re-run it. About $total. Open a folder in Finder and press Space through it.

## Expected results

- **macOS**: macOS previews it by itself (Image I/O, AVFoundation, its web or 3D previewer).
- **ours**: Blaze Viewer's Quick Look extension draws it (DWG, DXF, 3MF, STEP, QOI, PNM/PAM,
  farbfeld, a CBZ/CBR's first page, a video's poster with its details; \`.scad\` as highlighted
  source). Without the extension installed you get the plain card.
- **refused (blank card)**: our extension declines it, so Quick Look shows its plain card (icon,
  name, size). Never a crash, a hang or a spinner.
- **nobody (plain card)**: Blaze opens it, nobody previews it, and no plan claims it yet.

Quick Look picks a previewer by file type, so a \`.pbm\`, \`.pgm\` or \`.ppm\` goes to macOS
(Image I/O reads every variant here, ASCII and 16-bit included) unless the extension claims the
type. \`.pnm\` and \`.pam\` have only dynamic types, which our extension claims.

## Privacy tokens

Every file in \`privacy/\` has the name token \`$NAME_TOK\` in its file name. Where the format
holds text, the file also carries the content token, which is \`pgQ7\` followed by \`content\`
(written in two halves here so this README doesn't contain it). The Tests column says where it
is; "name only" means the format has no place for it. The content token should appear in no
file outside this corpus after a Quick Look session, and the name token only where macOS itself
records names (Finder's own preferences). The ASF/WMV titles hold it as UTF-16LE, so search
those encodings too.

## ours/

Formats our extension handles.

EOF
  table ours
  printf '## native/\n\nFormats macOS previews by itself, kept for regression.\n\n'
  table native
  printf '## malformed/\n\nBroken files: for each ours format a truncated copy (first half), 64 KiB of seeded random\nbytes and a zero-byte file, then specific cases.\n\n'
  table malformed
  printf '## limits/\n\nOversize inputs for the preview limits (64 MiB input, 3 M triangles, 512 KB of .scad\nsource). The ~4 M triangle model is a 3MF rather than an STL: it is ours (macOS previews STL),\nand 31 MB instead of 200 MB.\n\n'
  table limits
  printf '## privacy/\n\nSee "Privacy tokens" above.\n\n'
  table privacy
  printf '## unclaimed/\n\nArchives Blaze opens as doors that nobody previews.\n\n'
  table unclaimed
  printf '## Not generated\n\n'
  printf -- '- Camera RAW (ARW, NEF, CR2, CR3, DNG, RAF, RW2, ORF, SRW, PEF, RAW): no generator here,\n  and the corpus takes nothing from personal folders. macOS previews most by type.\n'
  [ -f "$work/skipped" ] && cat "$work/skipped"
  cat <<EOF

## Sources

- LibreDWG test drawings, commit $LIBREDWG_SHA
  (https://github.com/LibreDWG/libredwg, test/test-data). Test data only, never shipped.
- 3MF Consortium samples, commit $TMF_SHA
  (https://github.com/3MFConsortium/3mf-samples, BSD-2-Clause).
- Repo fixtures: crates/blaze-mesh/tests/fixtures (STEP), crates/blaze-decode/tests/fixtures (HDR
  HEIC/AVIF/JXL, animated AVIF, PSD), crates/blaze-source/tests/fixtures/rar (CBR/RAR),
  crates/blaze-app/icons/blazeviewer.ico.
- Everything else is generated by the script (ffmpeg testsrc2 and sine, ImageMagick, python3).
EOF
} >"$out/README.md"

# Every file has a README row, and nothing else is in the corpus.
find "$out" -type f ! -name README.md ! -name .DS_Store | sed "s|^$out/||" | sort >"$work/files"
cat "$work"/rows-* | cut -f1 | sort >"$work/listed"
if ! cmp -s "$work/files" "$work/listed"; then
  say "README and folder disagree (< only on disk, > only in the README):"
  diff "$work/files" "$work/listed" >&2 || true
  exit 1
fi

n=$(wc -l <"$work/files" | tr -d ' ')
say "done: $n files, $total, in $(($(date +%s) - start)) s -> $out"
[ -f "$work/skipped" ] && say "skipped: $(grep -c '' "$work/skipped") (see README, Not generated)"
exit 0
