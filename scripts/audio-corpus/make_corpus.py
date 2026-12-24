#!/usr/bin/env python3
"""Make Blaze Viewer's audio test corpus (task #179).

Everything in it is made here: music from tones and noise, sweeps, speech from the system's own
voices, and cover art that is drawn. Nobody's recordings or pictures go in, so the corpus can be
shared freely. It is not checked in: run this script to make it.

    python scripts/audio-corpus/make_corpus.py --out <corpus folder> --tools <folder with the extra encoders>

Needs FFmpeg with libmp3lame, libopus, libvorbis, libspeex, libopencore-amr, libvo-amrwbenc and
libgsm (any "full" build), Python with numpy, Pillow and mutagen, and for the formats FFmpeg can't
write: flac, wavpack, opusenc, MP4Box (GPAC), MAC (Monkey's Audio), mpcenc and mppenc (Musepack
SV8 and SV7), Takc (TAK) and shorten. A tool that isn't found is skipped, and the manifest says so.
Speech uses Windows' SpeechSynthesizer, or `say` on a Mac; without either, chapters get tones.

The corpus is described in manifest.json (one entry per file: what it is and what a player should
do with it) and README.md, both written next to it.
"""
import argparse, base64, json, os, random, shutil, struct, subprocess, sys, zipfile
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFont
import mutagen
from mutagen import id3, flac, mp4, oggvorbis, oggopus, apev2, asf, wave as mwave, aiff as maiff

P = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
P.add_argument("--out", required=True, type=Path)
P.add_argument("--tools", type=Path, help="a folder searched for the encoders FFmpeg lacks")
P.add_argument("--quick", action="store_true", help="skip the hour-long files")
P.add_argument("--only", help="make only the sections named, comma-separated")
P.add_argument("--readme-only", action="store_true", help="rewrite README.md from manifest.json and stop")
P.add_argument("--refresh", action="store_true", help="recompute expectations and mutagen's reading in manifest.json, then stop")
A = P.parse_args()
OUT: Path = A.out.resolve()
WORK = OUT / "_work"
MANIFEST = []
SKIPPED = []
EXE = ".exe" if os.name == "nt" else ""


# ---------------------------------------------------------------- tools
def tool(name):
    found = shutil.which(name)
    if found:
        return found
    if A.tools:
        for p in A.tools.rglob(name + EXE):
            return str(p)
    return None


FFMPEG = tool("ffmpeg")
if not FFMPEG:
    sys.exit("ffmpeg is needed")
TOOLS = {n: tool(n) for n in ["flac", "wavpack", "opusenc", "MP4Box", "MAC", "mpcenc", "mppenc", "Takc", "shorten", "7z"]}


def run(args, **kw):
    r = subprocess.run([str(a) for a in args], capture_output=True, text=True, errors="replace", **kw)
    if r.returncode != 0:
        raise RuntimeError(f"{Path(str(args[0])).name} failed: {(r.stderr or r.stdout)[-600:]}")
    return r


def ff(*args):
    run([FFMPEG, "-hide_banner", "-loglevel", "error", "-y", *args])


def need(*names):
    missing = [n for n in names if not TOOLS.get(n)]
    return not missing, missing


# ---------------------------------------------------------------- signals
def midi(m):
    return 440.0 * 2 ** ((m - 69) / 12)


def music(sec, rate, key=0, bpm=96, seed=1):
    """A short piece: chords, bass, a drum pattern and a pentatonic tune, in stereo."""
    rng = np.random.default_rng(seed)
    n = int(sec * rate)
    out = np.zeros((n, 2), np.float64)
    beat = 60.0 / bpm
    bar = 4 * beat
    prog = [0, 7, 9, 5]
    for b in range(int(sec / bar) + 1):
        s, e = int(b * bar * rate), min(n, int((b + 1) * bar * rate))
        if s >= n:
            break
        tt = np.arange(e - s) / rate
        deg = prog[b % 4]
        root = 48 + key + deg
        chord = [0, 4, 7] if deg in (0, 5, 7) else [0, 3, 7]
        env = np.minimum(1, tt / 0.04) * np.exp(-tt * 0.7)
        for i, q in enumerate(chord):
            f = midi(root + 12 + q)
            for h, a in ((1, 1.0), (2, 0.3), (3, 0.12)):
                out[s:e, 0] += 0.07 * a * env * np.sin(2 * np.pi * f * h * 1.003 * tt + i)
                out[s:e, 1] += 0.07 * a * env * np.sin(2 * np.pi * f * h * tt + 2 * i)
        out[s:e] += (0.22 * np.minimum(1, tt / 0.01) * np.exp(-tt * 1.5) * np.sin(2 * np.pi * midi(root - 12) * tt))[:, None]
    penta = [0, 2, 4, 7, 9, 12, 14]
    for k in range(int(sec / beat) * 2 + 2):
        s = int(k * beat / 2 * rate)
        if s >= n:
            break
        L = min(n - s, int(0.35 * rate))
        tt = np.arange(L) / rate
        if k % 4 == 0:
            ph = 2 * np.pi * np.cumsum(50 + 90 * np.exp(-tt * 30)) / rate
            out[s:s + L] += (0.55 * np.exp(-tt * 9) * np.sin(ph))[:, None]
        elif k % 4 == 2:
            out[s:s + L] += (0.25 * np.exp(-tt * 18) * rng.standard_normal(L))[:, None]
        HL = min(n - s, int(0.04 * rate))
        hat = np.diff(rng.standard_normal(HL + 1)) * np.exp(-np.arange(HL) / rate * 80)
        out[s:s + HL, 1] += 0.06 * hat
        out[s:s + HL, 0] += 0.025 * hat
        if rng.random() < 0.6:
            b = int(k / 8)
            f = midi(60 + key + prog[b % 4] + penta[rng.integers(len(penta))])
            pan = rng.random()
            tone = 0.12 * np.exp(-tt * 4) * np.minimum(1, tt / 0.005) * np.sin(2 * np.pi * f * tt)
            out[s:s + L, 0] += tone * (1 - pan)
            out[s:s + L, 1] += tone * pan
    return out / np.max(np.abs(out)) * 0.7


def sweep(sec, rate, f0=20.0):
    f1 = min(20000.0, rate * 0.45)
    t = np.arange(int(sec * rate)) / rate
    k = np.log(f1 / f0)
    x = 0.5 * np.sin(2 * np.pi * f0 * sec / k * (np.exp(t / sec * k) - 1))
    return np.stack([x, x], 1)


def channel_tones(rate, channels, each=2.0):
    """Each channel in turn: its own pitch, so a wrong channel map is heard (and seen)."""
    n = int(each * rate)
    out = np.zeros((n * channels, channels))
    for c in range(channels):
        t = np.arange(n) / rate
        out[c * n:(c + 1) * n, c] = 0.5 * np.sin(2 * np.pi * (220 * (c + 1)) * t) * np.minimum(1, t / 0.02)
    return out


SPEECH = None


def wav_seconds(path):
    import wave as pywave
    with pywave.open(str(path), "rb") as w:
        return w.getnframes() / w.getframerate()


def speech(text, path: Path, voice=0):
    """Synthesized speech as a WAV, or a two-tone chime when the system has no voices."""
    global SPEECH
    if SPEECH is None:
        SPEECH = "sapi" if os.name == "nt" else ("say" if shutil.which("say") else "")
    if SPEECH == "sapi":
        ps = ("Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; "
              f"$v = $s.GetInstalledVoices() | ForEach-Object {{ $_.VoiceInfo.Name }}; $s.SelectVoice(@($v)[{voice} % @($v).Count]); "
              f"$s.SetOutputToWaveFile('{path}'); $s.Speak($env:BLAZE_SPEECH); $s.Dispose()")
        run(["powershell", "-NoProfile", "-Command", ps], env={**os.environ, "BLAZE_SPEECH": text})
    elif SPEECH == "say":
        run(["say", "-o", str(path), "--data-format=LEI16@22050", text])
    else:
        rate = 22050
        t = np.arange(int(1.5 * rate)) / rate
        x = 0.4 * np.sin(2 * np.pi * np.where(t < 0.75, 660, 880) * t)
        write_wav(path, np.stack([x], 1), rate)
    return path


# ---------------------------------------------------------------- files
def write_raw(name, x, rate):
    """Keep a float master; FFmpeg reads it back as f32le."""
    WORK.mkdir(parents=True, exist_ok=True)
    p = WORK / f"{name}.f32"
    x.astype("<f4").tofile(p)
    return {"path": p, "rate": rate, "ch": x.shape[1]}


def raw_in(m):
    return ["-f", "f32le", "-ar", str(m["rate"]), "-ac", str(m["ch"]), "-i", m["path"]]


def write_wav(path, x, rate, codec="pcm_s16le"):
    m = write_raw("tmp_" + Path(path).stem, x, rate)
    ff(*raw_in(m), "-c:a", codec, path)


def wav_of(m, name, codec="pcm_s16le", rate=None, ch=None, extra=()):
    p = WORK / f"{name}.wav"
    args = [*raw_in(m)]
    if rate:
        args += ["-ar", str(rate)]
    if ch:
        args += ["-ac", str(ch)]
    ff(*args, "-c:a", codec, *extra, p)
    return p


FONT = None


def font(size):
    for f in ["C:/Windows/Fonts/arialbd.ttf", "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
              "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"]:
        if os.path.exists(f):
            return ImageFont.truetype(f, size)
    return ImageFont.load_default()


def art(name, title, sub="", size=(1000, 1000), hue=0, fmt="JPEG", mode="RGB", **save):
    """Drawn cover art: a gradient, rings and the title. Returns (path, bytes, mime)."""
    w, h = size
    yy, xx = np.mgrid[0:h, 0:w]
    r = (np.sin(xx / w * 3 + hue) * 0.5 + 0.5) * 255
    g = (np.sin(yy / h * 3 + hue * 2) * 0.5 + 0.5) * 200
    b = (np.cos((xx + yy) / (w + h) * 4 + hue) * 0.5 + 0.5) * 255
    img = Image.fromarray(np.stack([r, g, b], 2).astype(np.uint8), "RGB")
    d = ImageDraw.Draw(img)
    for i in range(1, 7):
        rad = min(w, h) * i / 14
        d.ellipse([w / 2 - rad, h / 2 - rad, w / 2 + rad, h / 2 + rad], outline=(255, 255, 255), width=max(1, w // 250))
    f = font(max(8, w // 11))
    d.text((w / 2, h * 0.42), title, fill=(255, 255, 255), font=f, anchor="mm", stroke_width=max(1, w // 300), stroke_fill=(0, 0, 0))
    if sub:
        d.text((w / 2, h * 0.6), sub, fill=(255, 255, 230), font=font(max(6, w // 22)), anchor="mm")
    if mode == "RGBA":
        img = img.convert("RGBA")
        a = Image.new("L", size, 255)
        ImageDraw.Draw(a).ellipse([w * 0.05, h * 0.05, w * 0.95, h * 0.95], fill=255)
        mask = Image.new("L", size, 0)
        ImageDraw.Draw(mask).ellipse([0, 0, w, h], fill=255)
        img.putalpha(mask)
    elif mode == "CMYK":
        img = img.convert("CMYK")
    p = WORK / f"art_{name}.{ 'jpg' if fmt == 'JPEG' else fmt.lower()}"
    WORK.mkdir(parents=True, exist_ok=True)
    img.save(p, fmt, **save)
    mime = {"JPEG": "image/jpeg", "PNG": "image/png", "WEBP": "image/webp", "GIF": "image/gif", "BMP": "image/bmp"}[fmt]
    return p, p.read_bytes(), mime


def entry(path: Path, kind, **facts):
    rel = path.relative_to(OUT).as_posix()
    MANIFEST.append({"file": rel, "kind": kind, "bytes": path.stat().st_size if path.exists() else 0, **facts})
    print(f"  {rel}")


def dest(section, name):
    d = OUT / section
    d.mkdir(parents=True, exist_ok=True)
    p = d / name
    if p.exists():
        p.unlink()
    return p


def skip(section, name, why):
    SKIPPED.append({"file": f"{section}/{name}", "why": why})
    print(f"  (skipped {section}/{name}: {why})")


# ---------------------------------------------------------------- tags
def basic(title, n=1, of=12, album="Blaze Test Album", artist="Blaze Test Band", year="2026", genre="Electronic"):
    return dict(title=title, artist=artist, album=album, track=f"{n}/{of}", year=year, genre=genre)


def tag_id3(path, t, pics=(), v2=4, extra=(), container=None):
    """ID3v2 on an MP3, or, with `container`, in a WAV, AIFF or DSF's own ID3 chunk."""
    if container is not None:
        if container.tags is None:
            container.add_tags()
        tags = container.tags
    else:
        try:
            tags = id3.ID3(path)
        except id3.ID3NoHeaderError:
            tags = id3.ID3()
    enc = 3 if v2 == 4 else 1
    tags.add(id3.TIT2(encoding=enc, text=t["title"]))
    tags.add(id3.TPE1(encoding=enc, text=t["artist"]))
    tags.add(id3.TALB(encoding=enc, text=t["album"]))
    tags.add(id3.TRCK(encoding=enc, text=t["track"]))
    tags.add((id3.TDRC if v2 == 4 else id3.TYER)(encoding=enc, text=t["year"]))
    tags.add(id3.TCON(encoding=enc, text=t["genre"]))
    for kind, data, mime, desc in pics:
        tags.add(id3.APIC(encoding=enc, mime=mime, type=kind, desc=desc, data=data))
    for f in extra:
        tags.add(f)
    if container is not None:
        container.save(v2_version=v2)
    else:
        tags.save(path, v2_version=v2, v1=0)


def tag_vorbis(obj, t, pics=(), extra=None):
    obj["TITLE"] = t["title"]
    obj["ARTIST"] = t["artist"]
    obj["ALBUM"] = t["album"]
    num, of = t["track"].split("/")
    obj["TRACKNUMBER"] = num
    obj["TRACKTOTAL"] = of
    obj["DATE"] = t["year"]
    obj["GENRE"] = t["genre"]
    for k, v in (extra or {}).items():
        obj[k] = v
    if pics:
        blocks = []
        for kind, data, mime, desc in pics:
            pic = flac.Picture()
            pic.type, pic.mime, pic.desc, pic.data = kind, mime, desc, data
            im = Image.open(__import__("io").BytesIO(data))
            pic.width, pic.height, pic.depth = im.width, im.height, 24
            blocks.append(pic)
        if isinstance(obj, flac.FLAC):
            for pic in blocks:
                obj.add_picture(pic)
        else:
            obj["METADATA_BLOCK_PICTURE"] = [base64.b64encode(p.write()).decode() for p in blocks]


def tag_ape(path, t, pics=(), extra=None):
    try:
        tags = apev2.APEv2(path)
    except apev2.APENoHeaderError:
        tags = apev2.APEv2()
    tags["Title"], tags["Artist"], tags["Album"] = t["title"], t["artist"], t["album"]
    tags["Track"], tags["Year"], tags["Genre"] = t["track"], t["year"], t["genre"]
    for k, v in (extra or {}).items():
        tags[k] = v
    names = {3: "Cover Art (Front)", 4: "Cover Art (Back)", 8: "Cover Art (Artist)"}
    for kind, data, mime, desc in pics:
        ext = "png" if mime == "image/png" else "jpg"
        tags[names.get(kind, "Cover Art (Other)")] = apev2.APEValue(f"cover.{ext}".encode() + b"\0" + data, apev2.BINARY)
    tags.save(path)


def tag_mp4(path, t, pics=(), extra=None):
    m = mp4.MP4(path)
    m["\xa9nam"], m["\xa9ART"], m["\xa9alb"] = t["title"], t["artist"], t["album"]
    n, of = t["track"].split("/")
    m["trkn"] = [(int(n), int(of))]
    m["\xa9day"], m["\xa9gen"] = t["year"], t["genre"]
    for k, v in (extra or {}).items():
        m[k] = v
    if pics:
        m["covr"] = [mp4.MP4Cover(d, mp4.MP4Cover.FORMAT_PNG if mime == "image/png" else mp4.MP4Cover.FORMAT_JPEG) for _, d, mime, _ in pics]
    m.save()


def wm_picture(kind, data, mime, desc=""):
    return struct.pack("<BI", kind, len(data)) + (mime + "\0").encode("utf-16-le") + (desc + "\0").encode("utf-16-le") + data


def tag_asf(path, t, pics=()):
    m = asf.ASF(path)
    m["Title"], m["Author"], m["WM/AlbumTitle"] = t["title"], t["artist"], t["album"]
    m["WM/TrackNumber"], m["WM/Year"], m["WM/Genre"] = t["track"].split("/")[0], t["year"], t["genre"]
    m["WM/AlbumArtist"] = t["artist"]
    if pics:
        m["WM/Picture"] = [asf.ASFByteArrayAttribute(wm_picture(k, d, mi, de)) for k, d, mi, de in pics]
    m.save()


# ---------------------------------------------------------------- DSD
def to_dsd(x, rate):
    """First-order sigma-delta at 64 × 44.1 kHz: rough, but every bit is real DSD."""
    dsd_rate = 2822400
    up = np.empty((int(len(x) * dsd_rate / rate), x.shape[1]))
    t = np.arange(up.shape[0]) * rate / dsd_rate
    for c in range(x.shape[1]):
        up[:, c] = np.interp(t, np.arange(len(x)), x[:, c])
    v = np.cumsum((up * 0.5 + 0.5), axis=0)
    bits = np.diff(np.floor(v), axis=0, prepend=0).astype(np.uint8)
    return bits, dsd_rate


def write_dsf(path, bits, dsd_rate):
    ch = bits.shape[1]
    nsamp = bits.shape[0]
    block = 4096
    nbytes = (nsamp + 7) // 8
    nblocks = (nbytes + block - 1) // block
    data = bytearray()
    packed = [np.packbits(np.pad(bits[:, c], (0, nblocks * block * 8 - nsamp)), bitorder="little") for c in range(ch)]
    for b in range(nblocks):
        for c in range(ch):
            data += packed[c][b * block:(b + 1) * block].tobytes()
    fmt = struct.pack("<4sQIIIIIIQI", b"fmt ", 52, 1, 0, 2 if ch == 2 else 1, ch, dsd_rate, 1, nsamp, block) + b"\0" * 4
    dat = struct.pack("<4sQ", b"data", 12 + len(data)) + bytes(data)
    total = 28 + len(fmt) + len(dat)
    hdr = struct.pack("<4sQQQ", b"DSD ", 28, total, 0)
    path.write_bytes(hdr + fmt + dat)


def write_dff(path, bits, dsd_rate):
    ch = bits.shape[1]
    inter = np.packbits(bits, axis=0, bitorder="big")  # byte n of each channel, MSB first
    data = inter.reshape(-1).tobytes()  # byte-interleaved: L, R, L, R ...
    def chunk(cid, body):
        pad = b"\0" if len(body) % 2 else b""
        return cid + struct.pack(">Q", len(body)) + body + pad
    chnl = struct.pack(">H", ch) + b"".join([b"SLFT", b"SRGT"][:ch])
    prop = b"SND " + chunk(b"FS  ", struct.pack(">I", dsd_rate)) + chunk(b"CHNL", chnl) + chunk(b"CMPR", b"DSD " + b"\x0enot compressed" + b"\0")
    body = b"DSD " + chunk(b"FVER", struct.pack(">I", 0x01050000)) + chunk(b"PROP", prop) + chunk(b"DSD ", data)
    path.write_bytes(b"FRM8" + struct.pack(">Q", len(body)) + body)


# ---------------------------------------------------------------- Ogg repagination
def ogg_crc(page: bytes) -> int:
    crc = 0
    for b in page:
        crc ^= b << 24
        for _ in range(8):
            crc = ((crc << 1) ^ 0x04C11DB7) & 0xFFFFFFFF if crc & 0x80000000 else (crc << 1) & 0xFFFFFFFF
    return crc


def ogg_pages(data: bytes):
    i = 0
    while True:
        j = data.find(b"OggS", i)
        if j < 0:
            return
        flags, granule, serial, seq = data[j + 5], *struct.unpack_from("<qII", data, j + 6)
        nseg = data[j + 26]
        lac = list(data[j + 27:j + 27 + nseg])
        body = data[j + 27 + nseg:j + 27 + nseg + sum(lac)]
        yield flags, granule, serial, seq, lac, body
        i = j + 27 + nseg + sum(lac)


def ogg_page(flags, granule, serial, seq, pieces):
    """pieces: [(bytes, completes_packet)] -> one page with a valid CRC."""
    lac, body = [], b""
    for b, done in pieces:
        n = len(b)
        lac += [255] * (n // 255) + ([n % 255] if done else [])
        body += b
    assert len(lac) <= 255
    hdr = b"OggS\0" + bytes([flags]) + struct.pack("<qIII", granule, serial, seq, 0) + bytes([len(lac)]) + bytes(lac)
    page = bytearray(hdr + body)
    struct.pack_into("<I", page, 22, ogg_crc(bytes(page)))
    return bytes(page)


def opus_samples(packet: bytes) -> int:
    """Samples at 48 kHz in one Opus packet, from its TOC byte (RFC 6716, 3.1)."""
    toc = packet[0]
    config = toc >> 3
    if config < 12:
        ms = [10, 20, 40, 60][config % 4]
    elif config < 16:
        ms = [10, 20][config % 2]
    else:
        ms = [2.5, 5, 10, 20][config % 4]
    frames = {0: 1, 1: 2, 2: 2, 3: (packet[1] & 0x3F) if len(packet) > 1 else 1}[toc & 3]
    return int(ms * 48 * frames)


def repaginate_partial(src: bytes, per_page: int = 10) -> bytes:
    """An Opus stream rewritten so that every audio page holds `per_page` whole packets and the first
    255 bytes of the next, so no page ends on a packet boundary and FFmpeg's Ogg buffer never drains
    (plan §5.4). Granules are computed per packet from the TOC byte; the header pages are kept byte for
    byte and the last page keeps the original final granule, so end trimming is unchanged."""
    pages = list(ogg_pages(src))
    packets, first_audio_granule, cur, count = [], None, b"", 0
    head_bytes = 0
    for flags, granule, serial, seq, lac, body in pages:
        at = 0
        for v in lac:
            cur += body[at:at + v]
            at += v
            if v < 255:
                packets.append(cur)
                cur = b""
        if len(packets) <= 2:
            head_bytes += 27 + len(lac) + len(body)
            head_seq = seq
        elif first_audio_granule is None:
            first_audio_granule = (granule, len(packets) - 2)
    serial, final_granule = pages[0][2], pages[-1][1]
    audio = packets[2:]
    durations = [opus_samples(pk) for pk in audio]
    g_first, n_first = first_audio_granule
    base = g_first - sum(durations[:n_first])
    # The final granule must be at or past every earlier page's, and within one packet of the total.
    total = base + sum(durations)
    assert total - max(durations) <= final_granule <= total, (final_granule, total)
    out = bytearray(src[:head_bytes])
    seq, carried, at, done = head_seq + 1, 0, 0, 0
    while at < len(audio):
        group = audio[at:at + per_page]
        pieces = [(group[0][carried:], True)] + [(pk, True) for pk in group[1:]]
        flags = 0x01 if carried else 0
        nxt = at + len(group)
        last = nxt >= len(audio)
        carried = 0
        if not last and len(audio[nxt]) > 255:
            pieces.append((audio[nxt][:255], False))
            carried = 255
        granule = final_granule if last else base + sum(durations[:nxt])
        out += ogg_page(flags | (0x04 if last else 0), granule, serial, seq, pieces)
        seq += 1
        at = nxt
    return bytes(out)


def ogg_flac_with_padding(src: bytes, blocks: int, size: int) -> bytes:
    """Insert `blocks` FLAC PADDING metadata blocks, each its own header packet on its own page, after
    the first header packet of an Ogg FLAC stream; renumber the pages and fix the CRCs."""
    if not src:
        return b""
    pages = list(ogg_pages(src))
    serial = pages[0][2]
    first_flags, first_gran, _, _, first_lac, first_body = pages[0]
    head = bytearray(first_body)  # 0x7F 'FLAC' major minor count(2) 'fLaC' STREAMINFO
    count = struct.unpack_from(">H", head, 7)[0]
    struct.pack_into(">H", head, 7, count + blocks)
    out = bytearray(ogg_page(first_flags, first_gran, serial, 0, [(bytes(head), True)]))
    seq = 1
    rest = pages[1:]
    # The next page holds the Vorbis comment block, the last metadata block: clear its 'last' flag
    # and give that flag to the final padding block.
    flags, gran, _, _, lac, body = rest[0]
    comment = bytearray(body)
    comment[0] &= 0x7F
    out += ogg_page(flags, gran, serial, seq, [(bytes(comment), True)])
    seq += 1
    for k in range(blocks):
        last = k == blocks - 1
        pad = bytes([0x01 | (0x80 if last else 0)]) + size.to_bytes(3, "big") + bytes(size)
        out += ogg_page(0, 0, serial, seq, [(pad, True)])
        seq += 1
    for flags, gran, _, _, lac, body in rest[1:]:
        page = bytearray(b"OggS\0" + bytes([flags]) + struct.pack("<qIII", gran, serial, seq, 0) + bytes([len(lac)]) + bytes(lac) + body)
        struct.pack_into("<I", page, 22, ogg_crc(bytes(page)))
        out += page
        seq += 1
    return bytes(out)


# ---------------------------------------------------------------- sections
def masters():
    M = {}
    M["m44"] = write_raw("m44", music(30, 44100), 44100)
    M["m48"] = write_raw("m48", music(30, 48000, key=2, seed=2), 48000)
    hi = music(30, 96000, key=5, seed=3)
    t = np.arange(len(hi)) / 96000
    hi += 0.01 * np.sin(2 * np.pi * 30000 * t)[:, None]
    M["m96"] = write_raw("m96", hi, 96000)
    hi = music(15, 192000, key=7, seed=4)
    t = np.arange(len(hi)) / 192000
    hi += 0.01 * np.sin(2 * np.pi * 60000 * t)[:, None]
    M["m192"] = write_raw("m192", hi, 192000)
    M["sweep"] = write_raw("sweep", sweep(20, 48000), 48000)
    M["mc51"] = write_raw("mc51", channel_tones(48000, 6), 48000)
    M["mc71"] = write_raw("mc71", channel_tones(48000, 8), 48000)
    sp = speech("This is the Blaze Viewer test podcast. Everything you hear was made by a computer, for testing.", WORK / "speech_intro.wav")
    M["speech"] = sp
    return M


def lossy(M):
    S = "lossy"
    cover = art("lossy", "Lossy", "test cover")
    pic = [(3, cover[1], cover[2], "Front")]
    w44 = wav_of(M["m44"], "m44_16")
    jobs = [
        ("mp3_cbr_320k.mp3", ["-c:a", "libmp3lame", "-b:a", "320k"], "MP3 CBR 320k, LAME header", "id3"),
        ("mp3_vbr_v0.mp3", ["-c:a", "libmp3lame", "-q:a", "0"], "MP3 VBR V0 with a Xing/LAME header (gapless info)", "id3"),
        ("mp3_vbr_no_xing.mp3", ["-c:a", "libmp3lame", "-q:a", "4", "-write_xing", "0"], "VBR with no Xing header: duration and seeking must be estimated", "id3"),
        ("mp3_mono_8khz_24k.mp3", ["-c:a", "libmp3lame", "-ac", "1", "-ar", "8000", "-b:a", "24k"], "MPEG-2.5 layer 3, mono 8 kHz", "id3"),
        ("mp3_22khz_joint.mp3", ["-c:a", "libmp3lame", "-ar", "22050", "-b:a", "64k"], "MPEG-2 layer 3, 22.05 kHz", "id3"),
        ("mp2_384k.mp2", ["-c:a", "mp2", "-b:a", "384k"], "MPEG-1 layer 2", "id3"),
        ("aac_lc_256k.m4a", ["-c:a", "aac", "-b:a", "256k"], "AAC-LC in MP4 (.m4a), iTunes tags and cover", "mp4"),
        ("aac_lc_adts.aac", ["-c:a", "aac", "-b:a", "160k", "-f", "adts"], "raw ADTS AAC: no container tags", None),
        ("aac_lc_5.1.m4a", None, "AAC-LC 5.1", "mp4"),
        ("aac_audio_only.mp4", ["-c:a", "aac", "-b:a", "128k"], "audio only, .mp4 extension: must play as audio, not fail as a video", "mp4"),
        ("aac_audio_only.mov", ["-c:a", "aac", "-b:a", "128k", "-f", "mov"], "audio only, .mov extension", None),
        ("aac_fragmented.m4a", ["-c:a", "aac", "-b:a", "128k", "-movflags", "frag_keyframe+empty_moov"], "fragmented MP4 audio (no sample table up front)", None),
        ("vorbis_q6.ogg", ["-c:a", "libvorbis", "-q:a", "6"], "Ogg Vorbis, Vorbis comments and METADATA_BLOCK_PICTURE", "vorbis"),
        ("vorbis_5.1.ogg", None, "Ogg Vorbis 5.1", None),
        ("vorbis_audio_only.webm", ["-c:a", "libvorbis", "-q:a", "4", "-f", "webm"], "Vorbis in WebM, no video: .webm extension", None),
        ("opus_audio_only.webm", ["-c:a", "libopus", "-b:a", "128k", "-f", "webm"], "Opus in WebM, no video", None),
        ("opus_5.1.opus", None, "Opus 5.1 (mapping family 1)", None),
        ("opus_in.mka", ["-c:a", "libopus", "-b:a", "128k", "-f", "matroska"], "Opus in Matroska audio (.mka)", None),
        ("wma_v2_192k.wma", ["-c:a", "wmav2", "-b:a", "192k"], "Windows Media Audio 2, ASF tags and WM/Picture", "asf"),
        ("wma_v1_64k.wma", ["-c:a", "wmav1", "-b:a", "64k"], "Windows Media Audio 1", None),
        ("ac3_640k_5.1.ac3", None, "Dolby Digital 5.1, raw", None),
        ("eac3_5.1.eac3", None, "Dolby Digital Plus 5.1, raw", None),
        ("dts_5.1.dts", None, "DTS core 5.1, raw", None),
        ("mp3_in.wav", ["-c:a", "libmp3lame", "-b:a", "128k", "-f", "wav"], "MP3 inside a WAV (WAVE_FORMAT_MPEGLAYER3)", None),
        ("mp3_in.avi", ["-c:a", "libmp3lame", "-b:a", "128k", "-f", "avi"], "audio-only AVI", None),
    ]
    for name, args, what, tagger in jobs:
        p = dest(S, name)
        src = raw_in(M["m48"]) if name.endswith((".opus", ".webm", ".mka")) else ["-i", w44]
        if name in ("aac_lc_5.1.m4a", "vorbis_5.1.ogg", "opus_5.1.opus", "ac3_640k_5.1.ac3", "eac3_5.1.eac3", "dts_5.1.dts"):
            src = raw_in(M["mc51"])
            codec = {"m4a": ["-c:a", "aac", "-b:a", "384k"], "ogg": ["-c:a", "libvorbis", "-q:a", "5"],
                     "opus": ["-c:a", "libopus", "-b:a", "256k", "-mapping_family", "1"], "ac3": ["-c:a", "ac3", "-b:a", "640k"],
                     "eac3": ["-c:a", "eac3", "-b:a", "768k"], "dts": ["-c:a", "dca", "-strict", "-2", "-b:a", "1509k"]}[name.rsplit(".", 1)[1]]
            args = ["-af", "channelmap=channel_layout=5.1"] + codec
        try:
            ff(*src, *args, p)
        except RuntimeError as e:
            skip(S, name, str(e)[:160])
            continue
        t = basic(Path(name).stem, len(MANIFEST) % 12 + 1)
        if tagger == "id3":
            tag_id3(p, t, pic)
        elif tagger == "mp4":
            tag_mp4(p, t, pic)
        elif tagger == "vorbis":
            o = oggvorbis.OggVorbis(p)
            tag_vorbis(o, t, pic)
            o.save()
        elif tagger == "asf":
            tag_asf(p, t, pic)
        entry(p, "audio", what=what, tags=bool(tagger), art=bool(tagger))
    # Opus through opusenc: its own tags and picture.
    ok, miss = need("opusenc")
    if ok:
        p = dest(S, "opus_128k_opusenc.opus")
        run([TOOLS["opusenc"], "--quiet", "--bitrate", "128", "--title", "Opus from opusenc", "--artist", "Blaze Test Band",
             "--album", "Blaze Test Album", "--date", "2026", "--genre", "Electronic", "--comment", "TRACKNUMBER=4",
             "--picture", cover[0], w44, p])
        entry(p, "audio", what="Opus by opusenc, OpusTags with a picture", tags=True, art=True)
        sp16 = WORK / "speech16.wav"
        ff("-i", M["speech"], "-ar", "16000", "-ac", "1", sp16)
        p = dest(S, "opus_voip_12k_speech.opus")
        run([TOOLS["opusenc"], "--quiet", "--bitrate", "12", "--framesize", "60", "--title", "Speech at 12 kbps", sp16, p])
        entry(p, "audio", what="Opus speech at 12 kbps, 60 ms frames", src_seconds=wav_seconds(sp16))
    else:
        skip(S, "opus_128k_opusenc.opus", f"missing {miss}")
    if TOOLS["mpcenc"]:
        p = dest("lossy", "musepack_sv8.mpc")
        run([TOOLS["mpcenc"], "--silent", "--standard", w44, p])
        tag_ape(p, basic("Musepack SV8", 7), pic)
        entry(p, "audio", what="Musepack SV8, APEv2 with a cover", tags=True, art=True)
    else:
        skip("lossy", "musepack_sv8.mpc", "missing mpcenc")
    if TOOLS["mppenc"]:
        p = dest("lossy", "musepack_sv7.mpc")
        run([TOOLS["mppenc"], "--silent", "--standard", w44, p])
        tag_ape(p, basic("Musepack SV7", 8))
        entry(p, "audio", what="Musepack SV7 (older stream version)", tags=True)
    else:
        skip("lossy", "musepack_sv7.mpc", "missing mppenc")
    # Speech codecs, the old and the obscure: candidates to leave out.
    for name, args, what in [
        ("speex_wb.spx", ["-ar", "16000", "-ac", "1", "-c:a", "libspeex", "-f", "ogg"], "Speex wideband in Ogg"),
        ("amr_nb_12k2.amr", ["-ar", "8000", "-ac", "1", "-c:a", "libopencore_amrnb", "-b:a", "12.2k"], "AMR-NB (old phones)"),
        ("amr_wb_23k85.awb", ["-ar", "16000", "-ac", "1", "-c:a", "libvo_amrwbenc", "-b:a", "23.85k", "-f", "amr"], "AMR-WB"),
        ("gsm_610.gsm", ["-ar", "8000", "-ac", "1", "-c:a", "libgsm", "-f", "gsm"], "GSM 06.10, raw"),
        ("gsm_ms_in.wav", ["-ar", "8000", "-ac", "1", "-c:a", "libgsm_ms"], "GSM 06.10 in WAV (Microsoft)"),
        ("realaudio_14k4.ra", ["-ar", "8000", "-ac", "1", "-c:a", "real_144", "-f", "rm"], "RealAudio 1.0 (14.4)"),
        ("codec2_3200.c2", ["-ar", "8000", "-ac", "1", "-c:a", "libcodec2", "-mode", "3200", "-f", "codec2"], "Codec 2 (ham radio)"),
        ("adpcm_g722.g722", ["-ar", "16000", "-ac", "1", "-c:a", "g722", "-f", "g722"], "G.722 ADPCM, raw"),
    ]:
        p = dest("obscure", name)
        try:
            ff("-i", M["speech"], *args, p)
            entry(p, "audio", what=what, candidate="may be left out", src_seconds=wav_seconds(M["speech"]))
        except RuntimeError as e:
            skip("obscure", name, str(e)[:120])


def lossless(M):
    S = "lossless"
    cover = art("lossless", "Lossless", "test cover", hue=1.5)
    back = art("lossless_back", "Back", "back cover", size=(600, 600), hue=2.5)
    pic = [(3, cover[1], cover[2], "Front")]
    w16 = wav_of(M["m44"], "l16")
    w24_96 = wav_of(M["m96"], "l24_96", "pcm_s24le")
    w24_192 = wav_of(M["m192"], "l24_192", "pcm_s24le")
    wf32 = wav_of(M["m48"], "lf32", "pcm_f32le")
    w71 = wav_of(M["mc71"], "l71", "pcm_s24le", extra=["-af", "channelmap=channel_layout=7.1"])
    if TOOLS["flac"]:
        for name, src, args, what in [
            ("flac_16_44.flac", w16, ["-8"], "FLAC 16/44.1, front and back pictures"),
            ("flac_24_96.flac", w24_96, ["-8"], "FLAC 24/96 with a 30 kHz tone"),
            ("flac_24_192.flac", w24_192, ["-5"], "FLAC 24/192 with a 60 kHz tone"),
            ("flac_7.1_24_48.flac", w71, ["-5"], "FLAC 7.1, each channel its own pitch"),
        ]:
            p = dest(S, name)
            run([TOOLS["flac"], "-s", "-f", *args, "-o", p, src])
            o = flac.FLAC(p)
            tag_vorbis(o, basic(Path(name).stem, 2), pic + ([(4, back[1], back[2], "Back")] if "16_44" in name else []))
            o.save()
            entry(p, "audio", what=what, tags=True, art=True)
    else:
        skip(S, "flac_*.flac", "missing flac")
    p = dest(S, "flac_in_ogg.oga")
    ff("-i", w16, "-c:a", "flac", "-f", "ogg", p)
    entry(p, "audio", what="FLAC in Ogg (.oga)")
    for name, src, codec, fmt, what in [
        ("alac_16_44.m4a", w16, "alac", None, "Apple Lossless 16/44.1"),
        ("alac_24_96.m4a", w24_96, "alac", None, "Apple Lossless 24/96"),
        ("alac.caf", w16, "alac", "caf", "Apple Lossless in CAF"),
        ("pcm.caf", w16, "pcm_s16be", "caf", "PCM in CAF"),
        ("tta.tta", w16, "tta", None, "True Audio"),
        ("wavpack_ffmpeg.wv", w16, "wavpack", None, "WavPack by FFmpeg's encoder"),
        ("truehd_5.1.thd", None, "truehd", "truehd", "Dolby TrueHD 5.1, raw"),
        ("mlp_stereo.mlp", w16, "mlp", "mlp", "MLP, raw"),
    ]:
        p = dest(S, name)
        try:
            if src is None:
                ff(*raw_in(M["mc51"]), "-af", "channelmap=channel_layout=5.1", "-c:a", codec, "-strict", "-2", p)
            else:
                ff("-i", src, "-c:a", codec, "-strict", "-2", *(["-f", fmt] if fmt else []), p)
        except RuntimeError as e:
            skip(S, name, str(e)[:120])
            continue
        if name.endswith(".m4a"):
            tag_mp4(p, basic(Path(name).stem, 3), pic)
        entry(p, "audio", what=what, tags=name.endswith(".m4a"))
    # Monkey's Audio, every level: "Insane" is much slower to decode, which the waveform feels.
    if TOOLS["MAC"]:
        for level, label in [(1000, "fast"), (2000, "normal"), (3000, "high"), (4000, "extra_high"), (5000, "insane")]:
            p = dest(S, f"ape_{label}.ape")
            run([TOOLS["MAC"], w16, p, f"-c{level}"])
            tag_ape(p, basic(f"APE {label}", 4), pic)
            entry(p, "audio", what=f"Monkey's Audio, {label} (-c{level}), APEv2 with a cover", tags=True, art=True)
    else:
        skip(S, "ape_*.ape", "missing MAC")
    if TOOLS["wavpack"]:
        for name, src, args, what in [
            ("wavpack_lossless.wv", w16, ["-hh"], "WavPack lossless, very high"),
            ("wavpack_hybrid.wv", w16, ["-b256", "-c"], "WavPack hybrid: lossy .wv plus correction .wvc beside it"),
            ("wavpack_float.wv", wf32, ["-h"], "WavPack 32-bit float"),
            ("wavpack_24_96.wv", w24_96, ["-h"], "WavPack 24/96"),
        ]:
            p = dest(S, name)
            run([TOOLS["wavpack"], "-q", "-y", *args, src, "-o", p])
            tag_ape(p, basic(Path(name).stem, 5), pic)
            entry(p, "audio", what=what, tags=True, art=True)
            if p.with_suffix(".wvc").exists():
                entry(p.with_suffix(".wvc"), "sidecar", what="WavPack correction file: lossy .wv + .wvc = lossless")
    else:
        skip(S, "wavpack_*.wv", "missing wavpack")
    if TOOLS["Takc"]:
        p = dest(S, "tak_p2.tak")
        run([TOOLS["Takc"], "-e", "-p2", "-overwrite", "-silent", w16, p])
        tag_ape(p, basic("TAK", 6), pic)
        entry(p, "audio", what="TAK, preset 2, APEv2", tags=True, art=True)
    else:
        skip(S, "tak_p2.tak", "missing Takc")
    if TOOLS["shorten"]:
        p = dest(S, "shorten.shn")
        run([TOOLS["shorten"], w16, p])
        entry(p, "audio", what="Shorten (old lossless, common on concert-trading sites)")
    else:
        skip(S, "shorten.shn", "missing shorten")


def pcm(M):
    S = "pcm"
    for name, src, args, what in [
        ("wav_16_44.wav", "m44", ["-c:a", "pcm_s16le"], "WAV 16/44.1 with RIFF INFO and an id3 chunk"),
        ("wav_24_96.wav", "m96", ["-c:a", "pcm_s24le"], "WAV 24/96"),
        ("wav_32f_48.wav", "m48", ["-c:a", "pcm_f32le"], "WAV 32-bit float"),
        ("wav_64f_48.wav", "m48", ["-c:a", "pcm_f64le"], "WAV 64-bit float"),
        ("wav_8bit_u8.wav", "m44", ["-c:a", "pcm_u8", "-ar", "22050"], "WAV 8-bit unsigned, 22.05 kHz"),
        ("wav_24_384.wav", "m192", ["-c:a", "pcm_s24le", "-ar", "384000", "-t", "5"], "WAV 24/384 (5 s)"),
        ("wav_5.1_extensible.wav", "mc51", ["-af", "channelmap=channel_layout=5.1", "-c:a", "pcm_s24le"], "WAVE_FORMAT_EXTENSIBLE 5.1"),
        ("wav_rf64.wav", "m48", ["-c:a", "pcm_s24le", "-rf64", "always"], "RF64 (the 4 GB-safe WAV)"),
        ("wav_w64.w64", "m48", ["-c:a", "pcm_s24le", "-f", "w64"], "Sony Wave64"),
        ("wav_bwf_bext.wav", "m48", ["-c:a", "pcm_s24le", "-write_bext", "1", "-metadata", "description=Broadcast test", "-metadata", "originator=Blaze", "-metadata", "origination_date=2026-12-24"], "Broadcast WAV with a bext chunk"),
        ("wav_alaw.wav", "m44", ["-ar", "8000", "-ac", "1", "-c:a", "pcm_alaw"], "A-law 8 kHz"),
        ("wav_mulaw.wav", "m44", ["-ar", "8000", "-ac", "1", "-c:a", "pcm_mulaw"], "mu-law 8 kHz"),
        ("wav_ima_adpcm.wav", "m44", ["-c:a", "adpcm_ima_wav"], "IMA ADPCM"),
        ("wav_ms_adpcm.wav", "m44", ["-c:a", "adpcm_ms"], "Microsoft ADPCM"),
        ("aiff_16_44.aiff", "m44", ["-c:a", "pcm_s16be"], "AIFF with an ID3 chunk"),
        ("aifc_sowt.aifc", "m44", ["-c:a", "pcm_s16le", "-f", "aiff"], "AIFF-C, little-endian 'sowt'"),
        ("aiff_24_96.aif", "m96", ["-c:a", "pcm_s24be"], "AIFF 24/96, .aif"),
        ("sun_au.au", "m44", ["-c:a", "pcm_s16be"], "Sun/NeXT .au"),
        ("creative.voc", "m44", ["-ar", "22050", "-ac", "1", "-c:a", "pcm_u8"], "Creative Voice .voc"),
        ("sweep_20hz_20khz.wav", "sweep", ["-c:a", "pcm_s16le"], "log sweep, for the spectrogram"),
        ("silence_digital.wav", "m44", ["-af", "volume=0", "-c:a", "pcm_s16le"], "digital silence: a waveform must show a line, not noise"),
        ("quiet_minus60db.wav", "m44", ["-af", "volume=-60dB", "-c:a", "pcm_s16le"], "very quiet: a waveform must not look empty"),
        ("clipping_square.wav", "m44", ["-af", "volume=20dB,alimiter=limit=1:level=false", "-c:a", "pcm_s16le"], "heavily clipped, full scale"),
        ("mono_44.wav", "m44", ["-ac", "1", "-c:a", "pcm_s16le"], "mono"),
    ]:
        p = dest(S, name)
        try:
            ff(*raw_in(M[src]), *args, p)
        except RuntimeError as e:
            skip(S, name, str(e)[:120])
            continue
        if name == "wav_16_44.wav":
            tag_id3(p, basic("WAV with id3", 9), [(3, *art("wav", "WAV")[1:], "Front")], v2=3, container=mwave.WAVE(p))
        if name == "aiff_16_44.aiff":
            tag_id3(p, basic("AIFF with ID3", 10), [(3, *art("aiff", "AIFF")[1:], "Front")], v2=4, container=maiff.AIFF(p))
        entry(p, "audio", what=what)


def dsd(M):
    S = "dsd"
    x = np.fromfile(M["m44"]["path"], "<f4").reshape(-1, 2)[: 44100 * 10]
    bits, rate = to_dsd(x.astype(np.float64), 44100)
    p = dest(S, "dsd64.dsf")
    write_dsf(p, bits, rate)
    try:
        tag_id3(p, basic("DSD64 in DSF", 11), [(3, *art("dsd", "DSD64")[1:], "Front")], v2=3, container=mutagen.File(p))
        entry(p, "audio", what="DSD64 (2.8224 MHz, 1 bit) in DSF, ID3v2 at the end", tags=True, art=True)
    except Exception as e:
        entry(p, "audio", what="DSD64 in DSF (untagged: " + str(e)[:60] + ")")
    p = dest(S, "dsd64.dff")
    write_dff(p, bits, rate)
    entry(p, "audio", what="DSD64 in DSDIFF (.dff), no tags")
    if TOOLS["wavpack"]:
        q = dest(S, "dsd64_wavpack.wv")
        try:
            run([TOOLS["wavpack"], "-q", "-y", OUT / S / "dsd64.dsf", "-o", q])
            entry(q, "audio", what="DSD in WavPack 5")
        except RuntimeError as e:
            skip(S, "dsd64_wavpack.wv", str(e)[:120])


def tags(M):
    S = "tags"
    w = wav_of(M["m44"], "tags_src")
    base = WORK / "tags_base.mp3"
    ff("-i", w, "-t", "12", "-c:a", "libmp3lame", "-b:a", "192k", "-id3v2_version", "0", base)
    cover = art("tags", "Tags", "front")
    backc = art("tags_back", "Back", "back", hue=3)
    artist = art("tags_artist", "Artist", "photo", size=(500, 700), hue=4)

    def mp3(name):
        p = dest(S, name)
        shutil.copy(base, p)
        return p

    p = mp3("id3v1_only.mp3")
    v1 = b"TAG" + b"ID3v1 only title".ljust(30, b"\0") + b"Blaze Test Band".ljust(30, b"\0") + b"Blaze Test Album".ljust(30, b"\0") + b"2026" + b"v1.1 comment".ljust(28, b"\0") + b"\0\x05" + bytes([52])
    p.write_bytes(p.read_bytes() + v1)
    entry(p, "audio", what="only an ID3v1.1 tag (track 5, genre 52 = Electronic)", tags=True)

    p = mp3("id3v22.mp3")
    def f22(fid, text):
        body = b"\0" + text.encode("latin-1")
        return fid + len(body).to_bytes(3, "big") + body
    jpg = cover[1]
    pic22 = b"\0JPG\x03\0" + jpg
    frames = f22(b"TT2", "ID3v2.2 title") + f22(b"TP1", "Blaze Test Band") + f22(b"TAL", "Old Tags") + f22(b"TYE", "2001") + f22(b"TRK", "2/9") + b"PIC" + len(pic22).to_bytes(3, "big") + pic22
    size = len(frames)
    syncsafe = bytes([(size >> 21) & 0x7F, (size >> 14) & 0x7F, (size >> 7) & 0x7F, size & 0x7F])
    p.write_bytes(b"ID3\x02\x00\x00" + syncsafe + frames + p.read_bytes())
    entry(p, "audio", what="ID3v2.2 (three-letter frames, PIC with a JPG)", tags=True, art=True)

    p = mp3("id3v23_full.mp3")
    tag_id3(p, basic("ID3v2.3 with many frames", 3), [(3, cover[1], cover[2], "Front"), (4, backc[1], backc[2], "Back"), (8, artist[1], artist[2], "Band")], v2=3, extra=[
        id3.TPE2(encoding=1, text="Various Artists"), id3.TPOS(encoding=1, text="1/2"), id3.TCOM(encoding=1, text="A. Composer"),
        id3.TBPM(encoding=1, text="96"), id3.TKEY(encoding=1, text="C"), id3.COMM(encoding=1, lang="eng", desc="", text="A comment."),
        id3.USLT(encoding=1, lang="eng", desc="", text="Line one of the words\nLine two of the words"),
        id3.TXXX(encoding=1, desc="REPLAYGAIN_TRACK_GAIN", text="-6.20 dB"), id3.TXXX(encoding=1, desc="REPLAYGAIN_TRACK_PEAK", text="0.988"),
        id3.TXXX(encoding=1, desc="MusicBrainz Album Id", text="00000000-0000-4000-8000-000000000179"),
        id3.POPM(email="rating@example.invalid", rating=196, count=3), id3.TCMP(encoding=1, text="1"),
        id3.TSOP(encoding=1, text="Test Band, Blaze"), id3.WXXX(encoding=1, desc="Home", url="https://example.invalid/blaze"),
        id3.TCON(encoding=1, text="(52)Electronic")])
    entry(p, "audio", what="ID3v2.3: front, back and artist pictures, lyrics, ReplayGain, rating, sort names, genre '(52)Electronic'", tags=True, art=True)

    p = mp3("id3v24_utf8_multi.mp3")
    tag_id3(p, basic("ID3v2.4 UTF-8", 4, artist="Blaze Test Band"), [(3, cover[1], cover[2], "")], v2=4, extra=[
        id3.TPE1(encoding=3, text=["First Artist", "Second Artist"]), id3.TCON(encoding=3, text=["Electronic", "Ambient"]),
        id3.TDRC(encoding=3, text="2026-12-24T10:30"), id3.SYLT(encoding=3, lang="eng", format=2, type=1, text=[("One", 1000), ("Two", 4000)])])
    entry(p, "audio", what="ID3v2.4: two artists and two genres in one frame, a full date, synced lyrics", tags=True, art=True)

    p = mp3("unicode_titles.mp3")
    tag_id3(p, dict(title="日本語のタイトル — 🎵 ünïcödé", artist="فرقة الاختبار", album="Ελληνικά · Кириллица · עברית",
                    track="1/1", year="2026", genre="World"), [], v2=4, extra=[
        id3.COMM(encoding=3, lang="eng", desc="", text="A very long comment. " * 60)])
    entry(p, "audio", what="Japanese, Arabic (right to left), Greek, Cyrillic, Hebrew, emoji; a 1,300-character comment", tags=True)

    p = mp3("mojibake_cp1251_as_latin1.mp3")
    t = id3.ID3()
    t.add(id3.TIT2(encoding=0, text="Ïðîâåðêà"))
    t.add(id3.TPE1(encoding=0, text="Òåñò"))
    t.save(p, v2_version=3)
    entry(p, "audio", what="ID3v2.3 marked Latin-1 but written in Windows-1251 (Cyrillic): shows as gibberish in most players", tags=True)

    p = mp3("id3v2_and_v1_disagree.mp3")
    tag_id3(p, basic("Title from ID3v2", 6), [], v2=3)
    p.write_bytes(p.read_bytes() + b"TAG" + b"Title from ID3v1".ljust(30, b"\0") + b"Other".ljust(30, b"\0") + b"Other".ljust(30, b"\0") + b"1999" + b"".ljust(30, b"\0") + bytes([0]))
    entry(p, "audio", what="ID3v2 and ID3v1 with different titles: ID3v2 should win", tags=True)

    p = mp3("apev2_on_mp3.mp3")
    tag_ape(p, basic("APEv2 on an MP3", 7), [(3, cover[1], cover[2], "")])
    entry(p, "audio", what="an APEv2 tag at the end of an MP3 (foobar2000 does this)", tags=True, art=True)

    for name, im, what in [
        ("art_huge_6000px.mp3", art("huge", "Huge", "6000 px PNG", size=(6000, 6000), fmt="PNG"), "a 6000x6000 PNG cover: must be shown scaled, within the image budget"),
        ("art_png_alpha.mp3", art("alpha", "Alpha", "round PNG", fmt="PNG", mode="RGBA"), "a PNG cover with transparency"),
        ("art_progressive.mp3", art("prog", "Progressive", "JPEG", progressive=True), "a progressive JPEG cover"),
        ("art_cmyk.mp3", art("cmyk", "CMYK", "JPEG", mode="CMYK"), "a CMYK JPEG cover"),
        ("art_tiny_64px.mp3", art("tiny", "64", "", size=(64, 64)), "a 64x64 cover"),
        ("art_webp.mp3", art("webp", "WebP", "cover", fmt="WEBP"), "a WebP cover (not in the ID3 standard, but seen)"),
        ("art_wide_banner.mp3", art("wide", "Wide", "3:1", size=(1500, 500)), "a cover three times as wide as tall"),
    ]:
        p = mp3(name)
        tag_id3(p, basic(name, 1), [(3, im[1], im[2], "")], v2=3)
        entry(p, "audio", what=what, tags=True, art=True)
    p = mp3("art_broken_data.mp3")
    tag_id3(p, basic("Broken picture", 1), [(3, os.urandom(20000), "image/jpeg", "")], v2=3)
    entry(p, "audio", what="APIC says JPEG but holds random bytes: no crash, no picture", tags=True, art="broken")
    p = mp3("art_mime_lies_png_in_jpeg.mp3")
    png = art("lies", "Lies", "PNG named JPEG", fmt="PNG")
    tag_id3(p, basic("Mislabeled picture", 1), [(3, png[1], "image/jpeg", "")], v2=3)
    entry(p, "audio", what="APIC says image/jpeg but holds a PNG: read the bytes, not the label", tags=True, art=True)
    p = mp3("art_two_fronts.mp3")
    tag_id3(p, basic("Two fronts", 1), [(3, cover[1], cover[2], "one"), (3, backc[1], backc[2], "two"), (0, artist[1], artist[2], "other")], v2=4)
    entry(p, "audio", what="two front covers and an 'other' picture: pick the first front", tags=True, art=True)

    # Other containers' own tags.
    src = WORK / "tags_m4a.m4a"
    ff("-i", w, "-t", "12", "-c:a", "aac", "-b:a", "128k", src)
    p = dest(S, "m4a_itunes_full.m4a")
    shutil.copy(src, p)
    tag_mp4(p, basic("iTunes atoms", 5), [(3, cover[1], cover[2], ""), (3, png[1], "image/png", "")], extra={
        "aART": "Various Artists", "disk": [(1, 2)], "cpil": True, "tmpo": [96], "\xa9wrt": "A. Composer",
        "\xa9lyr": "Words for the test", "\xa9cmt": "A comment.", "desc": "A short description",
        "soar": "Test Band, Blaze", "rtng": [0], "pgap": True,
        "----:com.apple.iTunes:REPLAYGAIN_TRACK_GAIN": [mp4.MP4FreeForm(b"-6.20 dB")],
        "----:com.apple.iTunes:iTunSMPB": [mp4.MP4FreeForm(b" 00000000 00000840 00000000 0000000000000000")]})
    entry(p, "audio", what="M4A: album artist, disc, compilation, tempo, lyrics, freeform atoms, JPEG and PNG covers", tags=True, art=True)
    src = WORK / "tags_flac.flac"
    ff("-i", w, "-t", "12", "-c:a", "flac", src)
    p = dest(S, "flac_vorbis_multi.flac")
    shutil.copy(src, p)
    o = flac.FLAC(p)
    tag_vorbis(o, basic("Vorbis comments", 6), [(3, cover[1], cover[2], ""), (4, backc[1], backc[2], ""), (8, artist[1], artist[2], ""), (6, png[1], png[2], "disc")],
               extra={"ARTIST": ["First Artist", "Second Artist"], "genre": ["Electronic", "Ambient"], "ALBUMARTIST": "Various Artists",
                      "DISCNUMBER": "1", "DISCTOTAL": "2", "COMPOSER": "A. Composer", "LYRICS": "Words for the test",
                      "REPLAYGAIN_TRACK_GAIN": "-6.20 dB", "MUSICBRAINZ_ALBUMID": "00000000-0000-4000-8000-000000000179",
                      "CUSTOM_FIELD": "anything", "DESCRIPTION": "A comment."})
    o.save()
    entry(p, "audio", what="FLAC: two ARTIST fields, lowercase 'genre', front, back, artist and media pictures", tags=True, art=True)
    p = dest(S, "wma_tags.wma")
    ff("-i", w, "-t", "12", "-c:a", "wmav2", "-b:a", "128k", p)
    tag_asf(p, basic("ASF attributes", 7), [(3, cover[1], cover[2], "")])
    entry(p, "audio", what="WMA: ASF attributes and WM/Picture", tags=True, art=True)
    p = dest(S, "mka_tags_attachment.mka")
    ff("-i", w, "-t", "12", "-attach", cover[0], "-metadata:s:t", "mimetype=image/jpeg", "-metadata:s:t", "filename=cover.jpg",
       "-c:a", "libopus", "-b:a", "96k", "-metadata", "title=Matroska tags", "-metadata", "artist=Blaze Test Band",
       "-metadata", "album=Blaze Test Album", "-metadata", "DATE_RELEASED=2026", p)
    entry(p, "audio", what="Matroska audio: tags, and the cover as an attachment named cover.jpg", tags=True, art=True)
    p = dest(S, "ogg_chained.ogg")
    a, b = WORK / "chain_a.ogg", WORK / "chain_b.ogg"
    ff("-i", w, "-t", "6", "-c:a", "libvorbis", "-metadata", "title=First link", a)
    ff("-i", w, "-ss", "6", "-t", "6", "-c:a", "libvorbis", "-ar", "48000", "-metadata", "title=Second link", b)
    p.write_bytes(a.read_bytes() + b.read_bytes())
    entry(p, "audio", what="a chained Ogg: two streams, two titles, two sample rates, one after the other", tags=True)


def chapter_text(n):
    return [f"Chapter {i + 1}: " + ["Welcome", "The first topic", "An interview", "Listener questions", "News",
                                    "The second topic", "A short break", "Reviews", "Tips", "Corrections", "Next time", "Goodbye"][i % 12]
            for i in range(n)]


def chaptered(name, chapters, each, rate=44100, voice=0, seed=10, music_level=0.35):
    """Speech saying each chapter's name, then music: one WAV, and the chapter start times."""
    pieces, starts, t = [], [], 0.0
    for i, title in enumerate(chapters):
        sp = speech(f"{title}.", WORK / f"{name}_sp{i}.wav", voice + i)
        mus = write_raw(f"{name}_mu{i % 6}", music(30, rate, key=i % 7, bpm=80 + (i * 7) % 50, seed=seed + i % 6) * music_level, rate)
        piece = WORK / f"{name}_ch{i}.wav"
        ff("-i", sp, "-stream_loop", "-1", *raw_in(mus), "-filter_complex",
           f"[0:a]aresample={rate},pan=stereo|c0=c0|c1=c0,apad[s];[s][1:a]amix=inputs=2:duration=shortest:normalize=0[m]",
           "-map", "[m]", "-t", str(each), "-c:a", "pcm_s16le", "-ar", str(rate), "-ac", "2", piece)
        pieces.append(piece)
        starts.append(t)
        t += each
    lst = WORK / f"{name}_list.txt"
    lst.write_text("".join(f"file '{p.as_posix()}'\n" for p in pieces))
    out = WORK / f"{name}.wav"
    ff("-f", "concat", "-safe", "0", "-i", lst, "-c", "copy", out)
    return out, starts, t


def id3_chapters(p, titles, starts, total, images, v2=4, urls=True):
    tags = id3.ID3(p)
    ids = [f"ch{i}" for i in range(len(titles))]
    enc = 3 if v2 == 4 else 1
    tags.add(id3.CTOC(element_id="toc", flags=id3.CTOCFlags.TOP_LEVEL | id3.CTOCFlags.ORDERED, child_element_ids=ids,
                      sub_frames=[id3.TIT2(encoding=enc, text="Chapters")]))
    for i, (cid, title) in enumerate(zip(ids, titles)):
        end = starts[i + 1] if i + 1 < len(starts) else total
        sub = [id3.TIT2(encoding=enc, text=title)]
        if images:
            im = images[i % len(images)]
            sub.append(id3.APIC(encoding=enc, mime=im[2], type=0, desc=f"chapter {i + 1}", data=im[1]))
        if urls:
            sub.append(id3.WXXX(encoding=enc, desc="link", url=f"https://example.invalid/chapter/{i + 1}"))
        tags.add(id3.CHAP(element_id=cid, start_time=int(starts[i] * 1000), end_time=int(end * 1000), sub_frames=sub))
    tags.save(p, v2_version=v2)


def ffmeta_chapters(path, titles, starts, total, title):
    lines = [";FFMETADATA1", f"title={title}", "artist=Blaze Test Podcast", "album=Blaze Test Podcast", "genre=Podcast"]
    for i, t in enumerate(titles):
        end = starts[i + 1] if i + 1 < len(starts) else total
        lines += ["[CHAPTER]", "TIMEBASE=1/1000", f"START={int(starts[i] * 1000)}", f"END={int(end * 1000)}", f"title={t}"]
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return path


def nero_chapters(path, titles, starts):
    out = []
    for i, (t, s) in enumerate(zip(titles, starts), 1):
        h, m, sec = int(s // 3600), int(s % 3600 // 60), s % 60
        out += [f"CHAPTER{i:02d}={h:02d}:{m:02d}:{sec:06.3f}", f"CHAPTER{i:02d}NAME={t}"]
    path.write_text("\n".join(out) + "\n", encoding="utf-8")
    return path


def chapters(M):
    S = "chapters"
    titles = chapter_text(4)
    wav, starts, total = chaptered("pod", titles, 25.0)
    show = art("podcast", "Test Podcast", "episode 7", hue=0.7)
    images = [art(f"chap{i}", f"Chapter {i + 1}", t.split(": ")[1], size=(800, 800), hue=i) for i, t in enumerate(titles)]
    for name, v2, what in [("podcast_id3v24_chapter_art.mp3", 4, "ID3v2.4 CTOC and CHAP, each chapter with its own picture and link"),
                           ("podcast_id3v23_chapter_art.mp3", 3, "the same in ID3v2.3, as many podcast hosts write it")]:
        p = dest(S, name)
        ff("-i", wav, "-c:a", "libmp3lame", "-b:a", "128k", p)
        tag_id3(p, dict(title="Episode 7: Chapters", artist="Blaze Test Podcast", album="Blaze Test Podcast", track="7/7", year="2026", genre="Podcast"),
                [(3, show[1], show[2], "")], v2=v2)
        id3_chapters(p, titles, starts, total, images, v2=v2)
        entry(p, "audio", what=what, tags=True, art=True, chapters=len(titles), chapter_art=True)
    p = dest(S, "podcast_chapters_no_art.mp3")
    ff("-i", wav, "-c:a", "libmp3lame", "-b:a", "96k", p)
    tag_id3(p, basic("Chapters without pictures", 1), [], v2=4)
    id3_chapters(p, titles, starts, total, [], urls=False)
    entry(p, "audio", what="CHAP frames with titles only", tags=True, chapters=len(titles))
    meta = ffmeta_chapters(WORK / "pod.ffmeta", titles, starts, total, "Audiobook with chapters")
    p = dest(S, "audiobook_qt_chapters.m4b")
    ff("-i", wav, "-i", meta, "-map_metadata", "1", "-map_chapters", "1", "-c:a", "aac", "-b:a", "64k", "-f", "ipod", p)
    tag_mp4(p, dict(title="Audiobook with chapters", artist="A. Narrator", album="A Test Book", track="1/1", year="2026", genre="Audiobook"), [(3, show[1], show[2], "")])
    entry(p, "audio", what="M4B: QuickTime chapter (text) track, as Apple Books writes", tags=True, art=True, chapters=len(titles))
    if TOOLS["MP4Box"]:
        p = dest(S, "audiobook_nero_chapters.m4b")
        ff("-i", wav, "-c:a", "aac", "-b:a", "64k", "-f", "ipod", p)
        run([TOOLS["MP4Box"], "-quiet", "-chap", nero_chapters(WORK / "pod_nero.txt", titles, starts), p])
        tag_mp4(p, dict(title="Nero chapters", artist="A. Narrator", album="A Test Book", track="1/1", year="2026", genre="Audiobook"), [(3, show[1], show[2], "")])
        entry(p, "audio", what="M4B: Nero 'chpl' chapters only", tags=True, art=True, chapters=len(titles))
    else:
        skip(S, "audiobook_nero_chapters.m4b", "missing MP4Box")
    p = dest(S, "opus_vorbis_comment_chapters.opus")
    ff("-i", wav, "-c:a", "libopus", "-b:a", "64k", p)
    o = oggopus.OggOpus(p)
    tag_vorbis(o, basic("Opus with chapters", 1), [(3, show[1], show[2], "")])
    for i, (t, s) in enumerate(zip(titles, starts), 1):
        h, m, sec = int(s // 3600), int(s % 3600 // 60), s % 60
        o[f"CHAPTER{i:03d}"] = f"{h:02d}:{m:02d}:{sec:06.3f}"
        o[f"CHAPTER{i:03d}NAME"] = t
    o.save()
    entry(p, "audio", what="Opus with CHAPTERxxx comments (the Vorbis chapter extension)", tags=True, art=True, chapters=len(titles))
    p = dest(S, "matroska_chapters.mka")
    ff("-i", wav, "-i", meta, "-map_metadata", "1", "-map_chapters", "1", "-attach", show[0], "-metadata:s:t", "mimetype=image/jpeg",
       "-metadata:s:t", "filename=cover.jpg", "-c:a", "flac", p)
    entry(p, "audio", what="Matroska: chapters, FLAC audio, cover attachment", tags=True, art=True, chapters=len(titles))
    # A CD image: one FLAC and a cue sheet, embedded and beside it.
    cue = ["REM GENRE Electronic", "REM DATE 2026", 'PERFORMER "Blaze Test Band"', 'TITLE "Album Image"', 'FILE "album_image.flac" WAVE']
    for i, (t, s) in enumerate(zip(titles, starts), 1):
        frames = int(round(s * 75))
        cue += [f"  TRACK {i:02d} AUDIO", f'    TITLE "{t}"', f"    INDEX 01 {frames // 4500:02d}:{frames // 75 % 60:02d}:{frames % 75:02d}"]
    cue_path = dest(S, "album_image.cue")
    cue_path.write_text("\r\n".join(cue) + "\r\n", encoding="utf-8")
    p = dest(S, "album_image.flac")
    if TOOLS["flac"]:
        run([TOOLS["flac"], "-s", "-f", "-8", f"--cuesheet={cue_path}", "-o", p, wav])
    else:
        ff("-i", wav, "-c:a", "flac", p)
    entry(p, "audio", what="one FLAC holding a whole CD, with a CUESHEET block, and album_image.cue beside it", chapters=len(titles))
    entry(cue_path, "sidecar", what="cue sheet for album_image.flac")


def folder_art(M):
    S = "folder-art"
    w = wav_of(M["m44"], "fa_src")
    def tracks(sub, n, prefix):
        d = OUT / S / sub
        d.mkdir(parents=True, exist_ok=True)
        out = []
        for i in range(1, n + 1):
            p = d / f"{i:02d} {prefix} {i}.mp3"
            ff("-y", "-i", w, "-ss", str(i * 3), "-t", "8", "-c:a", "libmp3lame", "-b:a", "128k", "-id3v2_version", "0", p)
            tag_id3(p, basic(f"{prefix} {i}", i, n, album=sub.split("/")[0]), [], v2=3)
            out.append(p)
        return d, out
    d, ts = tracks("Album with folder.jpg", 3, "Track")
    shutil.copy(art("f1", "folder.jpg", "beside the tracks", hue=5)[0], d / "folder.jpg")
    for t in ts:
        entry(t, "audio", what="no embedded art: folder.jpg beside it is the cover", tags=True)
    entry(d / "folder.jpg", "image", what="the folder's cover: also a photo in the deck")
    d, ts = tracks("Album with cover.png and more", 3, "Song")
    shutil.copy(art("f2", "cover.png", "", fmt="PNG", hue=6)[0], d / "cover.png")
    shutil.copy(art("f3", "front.jpg", "", hue=7)[0], d / "front.jpg")
    shutil.copy(art("f4", "back.jpg", "", hue=8)[0], d / "back.jpg")
    small = d / "AlbumArtSmall.jpg"
    shutil.copy(art("f5", "small", "", size=(75, 75))[0], small)
    big = d / "AlbumArt_{00000000-0000-0000-0000-000000000179}_Large.jpg"
    shutil.copy(art("f6", "WMP", "large", size=(200, 200))[0], big)
    if os.name == "nt":
        for f in (small, big):
            subprocess.run(["attrib", "+h", str(f)], check=False)
    for t in ts:
        entry(t, "audio", what="no embedded art: which of cover.png, front.jpg, back.jpg and the hidden Windows Media Player files wins", tags=True)
    for f, what in [(d / "cover.png", "should win"), (d / "front.jpg", "second choice"), (d / "back.jpg", "never the cover"),
                    (small, "hidden, Windows Media Player's small art: last resort"), (big, "hidden, Windows Media Player's large art: last resort")]:
        entry(f, "image", what=f"folder art: {what}")
    d, ts = tracks("Album with mixed art", 3, "Piece")
    shutil.copy(art("f7", "folder.jpg", "loses", hue=9)[0], d / "folder.jpg")
    own = art("f8", "Embedded", "wins")
    tag_id3(ts[1], basic("Piece 2", 2, 3, album="Album with mixed art"), [(3, own[1], own[2], "")], v2=3)
    for t in ts:
        entry(t, "audio", what="track 2 has its own cover, which beats folder.jpg; 1 and 3 use folder.jpg", tags=True)
    entry(d / "folder.jpg", "image", what="folder art, loses to track 2's own cover")
    for disc in (1, 2):
        d, ts = tracks(f"Two Disc Album/CD{disc}", 2, f"Disc {disc} track")
        for t in ts:
            entry(t, "audio", what="the cover is one folder up, in the album folder", tags=True)
    shutil.copy(art("f9", "Two Discs", "cover.jpg one level up", hue=10)[0], OUT / S / "Two Disc Album" / "cover.jpg")
    entry(OUT / S / "Two Disc Album" / "cover.jpg", "image", what="the album's cover, for both disc folders")
    d = OUT / S / "Photos with a voice memo"
    d.mkdir(parents=True, exist_ok=True)
    for i in range(3):
        shutil.copy(art(f"ph{i}", f"Photo {i + 1}", "a photo", size=(1600, 1200), hue=i)[0], d / f"IMG_{1000 + i}.jpg")
    p = d / "Voice memo.m4a"
    sp = speech("This is a voice memo recorded next to some photos.", WORK / "memo.wav", 1)
    ff("-y", "-i", sp, "-c:a", "aac", "-b:a", "64k", p)
    entry(p, "audio", what="a folder of photos with one audio file: does it join the deck by default?", src_seconds=wav_seconds(sp))
    for i in range(3):
        entry(d / f"IMG_{1000 + i}.jpg", "image", what="a photo beside the voice memo")


def gapless(M):
    """One unbroken tone cut into three parts at exact sample boundaries, in four formats, with the
    whole tone kept as the reference. FLAC parts joined must equal it exactly; lossy parts must
    present exactly their intended lengths where the container can say so."""
    S = "gapless"
    rate = 44100
    n = 12 * rate
    t = np.arange(n) / rate
    x = 0.4 * np.sin(2 * np.pi * 440 * t + 2 * np.pi * 2 * np.sin(2 * np.pi * 0.25 * t))
    tone = np.stack([x, x], 1)
    cuts = [0, round(4.123 * rate), round(8.5 * rate), n]
    # Quantized once to 24 bits, so the reference and the FLAC parts hold the same integers.
    q = (np.round(tone * (2 ** 23 - 1)).astype(np.int64) << 8).astype("<i4")
    def raw24(name, a):
        WORK.mkdir(parents=True, exist_ok=True)
        path = WORK / f"{name}.s32"
        a.tofile(path)
        return ["-f", "s32le", "-ar", str(rate), "-ac", "2", "-i", path]
    ref = dest(S, "reference_24bit.wav")
    ff(*raw24("gap_all", q), "-c:a", "pcm_s24le", ref)
    entry(ref, "reference", what="the whole tone, 24-bit: the FLAC parts joined must equal it sample for sample",
          samples=n, cuts=cuts)
    trims = {"mp3": "LAME header: start and end trimmed", "opus": "pre-skip and granule: start and end trimmed",
             "flac": "lossless", "m4a": "FFmpeg's MP4 muxer trims the start (edit list) but not the end"}
    for i in range(3):
        part = raw24(f"gap{i}", q[cuts[i]:cuts[i + 1]])
        for ext, args in [("mp3", ["-c:a", "libmp3lame", "-b:a", "192k"]), ("m4a", ["-c:a", "aac", "-b:a", "192k"]),
                          ("opus", ["-c:a", "libopus", "-b:a", "128k"]), ("flac", ["-c:a", "flac", "-sample_fmt", "s32"])]:
            p = dest(S + "/" + ext, f"{i + 1:02d} gapless part {i + 1}.{ext}")
            ff(*part, *args, p)
            length = cuts[i + 1] - cuts[i]
            entry(p, "audio", what=f"part {i + 1} of one unbroken tone ({trims[ext]})",
                  part_of="gapless/reference_24bit.wav", part_samples=[cuts[i], cuts[i + 1]],
                  presents=(round(length * 48000 / rate) if ext == "opus" else length), trimming=trims[ext])


def broken(M):
    S = "broken"
    w = wav_of(M["m44"], "br_src")
    good_mp3 = WORK / "good.mp3"
    ff("-i", w, "-t", "10", "-c:a", "libmp3lame", "-b:a", "128k", good_mp3)
    tag_id3(good_mp3, basic("Broken test", 1), [(3, *art("br", "Broken")[1:], "")], v2=3)
    good_flac = WORK / "good.flac"
    ff("-i", w, "-t", "10", "-c:a", "flac", good_flac)
    good_m4a = WORK / "good.m4a"
    ff("-i", w, "-t", "10", "-c:a", "aac", "-movflags", "+faststart", good_m4a)
    late_m4a = WORK / "late.m4a"
    ff("-i", w, "-t", "10", "-c:a", "aac", late_m4a)
    mp3b, flacb = good_mp3.read_bytes(), good_flac.read_bytes()
    rnd = random.Random(179)
    def put(name, data, what):
        p = dest(S, name)
        p.write_bytes(data)
        entry(p, "broken", what=what)
    put("zero_bytes.mp3", b"", "empty file")
    put("truncated_half.mp3", mp3b[: len(mp3b) // 2], "cut off half way: plays the half there is")
    put("truncated_in_id3.mp3", mp3b[:200], "cut off inside the ID3 tag")
    put("truncated_header.flac", flacb[:100], "cut off inside STREAMINFO")
    put("truncated_half.flac", flacb[: len(flacb) // 2], "cut off half way")
    put("random_bytes.flac", bytes(rnd.getrandbits(8) for _ in range(65536)), "64 KB of random bytes named .flac")
    put("random_after_id3.mp3", mp3b[:mp3b.find(b"\xff\xfb") if b"\xff\xfb" in mp3b else 2000] + bytes(rnd.getrandbits(8) for _ in range(65536)), "a valid ID3 tag, then noise")
    mid = bytearray(mp3b)
    for i in range(len(mid) // 2, len(mid) // 2 + 8192):
        mid[i] = rnd.getrandbits(8)
    put("corrupt_middle.mp3", bytes(mid), "8 KB of noise in the middle: should skip, not stop")
    mid = bytearray(flacb)
    for i in range(len(mid) // 2, len(mid) // 2 + 4096):
        mid[i] ^= 0x5A
    put("corrupt_middle.flac", bytes(mid), "bit flips in the middle: CRC errors")
    big = bytearray(mp3b)
    if big[:3] == b"ID3":
        big[6:10] = bytes([0x7F, 0x7F, 0x7F, 0x7F])
    put("id3_size_beyond_file.mp3", bytes(big), "the ID3 header claims 256 MB: must not read past the end or allocate it")
    t = id3.ID3(good_mp3)
    p = dest(S, "id3_padding_20mb.mp3")
    shutil.copy(good_mp3, p)
    t.save(p, v2_version=3, padding=lambda info: 20 << 20)
    entry(p, "broken", what="20 MB of ID3 padding before the audio: reading tags must stay cheap")
    put("leading_junk.mp3", bytes(rnd.getrandbits(8) for _ in range(3000)) + mp3b, "3 KB of junk before the first frame")
    put("flac_named.mp3", flacb, "a FLAC with an .mp3 name")
    put("mp3_named.m4a", mp3b, "an MP3 with an .m4a name")
    put("wav_named.flac", Path(w).read_bytes()[:2_000_000], "a WAV with a .flac name")
    adts = WORK / "x.aac"
    ff("-i", w, "-t", "10", "-c:a", "aac", "-f", "adts", adts)
    put("aac_named.mp3", adts.read_bytes(), "raw ADTS AAC with an .mp3 name")
    lb = late_m4a.read_bytes()
    moov = lb.rfind(b"moov")
    put("m4a_moov_missing.m4a", lb[: moov - 4] if moov > 0 else lb[: len(lb) // 2], "the index (moov) at the end was cut off: unplayable, must say so")
    put("m4a_moov_at_end.m4a", lb, "valid, index at the end: a network share must read the end first")
    # Headers that claim a huge picture or attachment: FFmpeg allocates the claimed size before it
    # reads, so these test that nothing over the cover budget is ever allocated (plan §5.4).
    HUGE = 200 << 20
    def id3_frame(fid, body):
        return fid + struct.pack(">I", len(body)) + b"\0\0" + body
    def syncsafe(n):
        return bytes([(n >> 21) & 0x7F, (n >> 14) & 0x7F, (n >> 7) & 0x7F, n & 0x7F])
    plain = WORK / "plain.mp3"
    ff("-i", w, "-t", "10", "-c:a", "libmp3lame", "-b:a", "128k", "-id3v2_version", "0", plain)
    audio = plain.read_bytes()
    apic = b"\0image/jpeg\0\x03\0" + b"\xff\xd8" + os.urandom(4096)
    lie = b"APIC" + struct.pack(">I", HUGE) + b"\0\0" + apic
    body = id3_frame(b"TIT2", b"\3Claims 200 MB") + lie
    put("lie_apic_200mb.mp3", b"ID3\x03\0\0" + syncsafe(len(body)) + body + audio,
        "an ID3v2.3 APIC frame header claiming 200 MB inside a small tag: must not allocate it")
    big = os.urandom(70 << 20)
    body = id3_frame(b"TIT2", b"\3A real 70 MB picture") + id3_frame(b"APIC", b"\0image/jpeg\0\x03\0\xff\xd8" + big)
    put("real_apic_70mb.mp3", b"ID3\x03\0\0" + syncsafe(len(body)) + body + audio,
        "a real 70 MB picture in the ID3 tag: over the 64 MB budget, so carded, and never allocated by FFmpeg")
    fl = bytearray(flacb)
    # After 'fLaC' and STREAMINFO (4 + 38 bytes), insert a PICTURE block whose length claims ~16 MB
    # (the field's maximum) but holds 4 KB.
    head, rest = bytes(fl[:42]), bytes(fl[42:])
    pic_body = struct.pack(">I", 3) + struct.pack(">I", 10) + b"image/jpeg" + struct.pack(">I", 0) + struct.pack(">IIII", 1, 1, 24, 0) + struct.pack(">I", 0xFFFFF0) + os.urandom(4096)
    first = bytearray(head)
    first[4] &= 0x7F  # STREAMINFO is no longer the last block
    put("lie_flac_picture_16mb.flac", bytes(first) + bytes([6]) + (0xFFFFFF).to_bytes(3, "big") + pic_body + rest,
        "a FLAC PICTURE block claiming 16 MB (the most the field holds) with 4 KB in it")
    mka = WORK / "att.mka"
    ff("-i", w, "-t", "10", "-attach", art("att", "att")[0], "-metadata:s:t", "mimetype=image/jpeg",
       "-metadata:s:t", "filename=cover.jpg", "-c:a", "libopus", "-b:a", "96k", mka)
    mk = bytearray(mka.read_bytes())
    i = mk.find(b"\x46\x5C")  # FileData; its size follows as an EBML number
    if i > 0:
        mk[i + 2:i + 10] = b"\x01" + (200 << 20).to_bytes(7, "big")  # an 8-byte size claiming 200 MB
        put("lie_mkv_attachment_200mb.mka", bytes(mk), "a Matroska attachment whose FileData claims 200 MB")
    # Controls: structurally valid but oversized metadata, and metadata that arrives mid-stream.
    blob = WORK / "big_cover.jpg"
    blob.write_bytes(b"\xff\xd8" + os.urandom(70 << 20))
    p = dest(S, "real_mkv_attachment_70mb.mka")
    ff("-i", w, "-t", "10", "-attach", blob, "-metadata:s:t", "mimetype=image/jpeg", "-metadata:s:t", "filename=cover.jpg",
       "-c:a", "libopus", "-b:a", "96k", p)
    entry(p, "broken", what="a valid Matroska attachment of 70 MB named cover.jpg: over the budget, never allocated by FFmpeg")
    p = dest(S, "real_ogg_comment_70mb.ogg")
    ff("-i", w, "-t", "10", "-c:a", "libvorbis", "-q:a", "4", p)
    o = oggvorbis.OggVorbis(p)
    pc = flac.Picture()
    pc.type, pc.mime, pc.desc, pc.data, pc.width, pc.height, pc.depth = 3, "image/jpeg", "", blob.read_bytes(), 1, 1, 24
    o["TITLE"] = "A 70 MB picture in the comment packet"
    o["METADATA_BLOCK_PICTURE"] = [base64.b64encode(pc.write()).decode()]
    o.save()
    entry(p, "broken", what="an Ogg Vorbis comment packet of about 93 MB (a 70 MB picture, base64): FFmpeg grows a buffer for it")
    adts = WORK / "inline.aac"
    ff("-i", w, "-t", "10", "-c:a", "aac", "-b:a", "128k", "-f", "adts", adts)
    a = adts.read_bytes()
    cut = a.find(b"\xff\xf1", len(a) // 2)
    if cut > 0:
        big_apic = id3_frame(b"APIC", b"\0image/jpeg\0\x03\0\xff\xd8" + os.urandom(20 << 20))
        tag = b"ID3\x03\0\0" + syncsafe(len(big_apic)) + big_apic
        put("inline_id3_20mb.aac", a[:cut] + tag + a[cut:],
            "raw ADTS AAC with a 20 MB ID3 tag between two frames in the middle: FFmpeg assembles whole inline tags")
    long_ogg = WORK / "ten_minutes.opus"
    ff("-stream_loop", "19", *raw_in(M["m44"]), "-t", "600", "-c:a", "libopus", "-b:a", "256k", long_ogg)
    put("ogg_never_drains.opus", repaginate_partial(long_ogg.read_bytes()),
        "10 minutes of Opus whose audio pages, all but the last, end inside a packet, so FFmpeg's Ogg buffer never drains")
    links = []
    loop = np.fromfile(M["m44"]["path"], "<f4").reshape(-1, 2)
    for k, seconds in enumerate([180, 175, 140]):
        n = seconds * 44100
        x = np.tile(loop, (n // len(loop) + 1, 1))[:n]
        part = WORK / f"link{k}.opus"
        ff(*raw_in(write_raw(f"link{k}", x, 44100)), "-c:a", "libopus", "-b:a", "256k", "-metadata", f"title=Link {k + 1}", part)
        links.append(repaginate_partial(part.read_bytes()))
    put("chained_never_drains.opus", b"".join(links),
        "three chained Opus links (6.97, 6.78 and 5.42 MB) whose audio pages, all but each link's last, end inside a packet: each link alone is under 8 MB")
    ogg_flac = WORK / "ogg_flac.oga"
    ff("-i", w, "-t", "30", "-c:a", "flac", "-f", "ogg", ogg_flac)
    put("ogg_flac_300_header_blocks.oga", ogg_flac_with_padding(ogg_flac.read_bytes(), blocks=300, size=60000),
        "Ogg FLAC with 300 metadata blocks of 60 KB (18 MB) before the audio, each on a page that ends on its packet")
    two = WORK / "two_streams.ogg"
    ff(*raw_in(M["m48"]), *raw_in(M["m44"]), "-map", "0:a", "-map", "1:a", "-c:a", "libopus", "-b:a", "96k", "-f", "ogg", two)
    put("ogg_two_streams.opus", two.read_bytes(), "two Opus streams interleaved in one Ogg: only the first is admitted")
    p = dest(S, "ape_damaged_header.ape")
    if TOOLS["MAC"]:
        run([TOOLS["MAC"], w, p, "-c2000"])
        d = bytearray(p.read_bytes())
        for i in range(8, 60):
            d[i] = 0xFF
        p.write_bytes(bytes(d))
        entry(p, "broken", what="Monkey's Audio with its header overwritten")


def archives(M):
    S = "archives"
    d = WORK / "zipalbum"
    d.mkdir(exist_ok=True)
    w = wav_of(M["m44"], "zip_src")
    files = []
    for i in range(1, 4):
        p = d / f"{i:02d} Zipped track {i}.mp3"
        ff("-i", w, "-ss", str(i * 4), "-t", "8", "-c:a", "libmp3lame", "-b:a", "128k", p)
        tag_id3(p, basic(f"Zipped track {i}", i, 3, album="Album in a zip"), [], v2=3)
        files.append(p)
    cover = art("zip", "Album in a zip", "cover.jpg")[0]
    p = dest(S, "Album in a zip.zip")
    with zipfile.ZipFile(p, "w", zipfile.ZIP_STORED) as z:
        for f in files:
            z.write(f, f"Album in a zip/{f.name}")
        z.write(cover, "Album in a zip/cover.jpg")
    entry(p, "archive", what="three MP3s and cover.jpg in a zip, stored: play from RAM, never extract")
    p = dest(S, "Album deflated.zip")
    with zipfile.ZipFile(p, "w", zipfile.ZIP_DEFLATED) as z:
        for f in files:
            z.write(f, f"Album deflated/{f.name}")
        z.write(cover, "Album deflated/cover.jpg")
    entry(p, "archive", what="the same, deflated: a tail tag can't be read without inflating the whole entry")
    import tarfile
    p = dest(S, "Album.tar.gz")
    with tarfile.open(p, "w:gz") as t:
        for f in files:
            t.add(f, f"Album/{f.name}")
    entry(p, "archive", what="the same, as tar.gz")
    if TOOLS["7z"]:
        p = dest(S, "Album encrypted (password blaze).zip")
        run([TOOLS["7z"], "a", "-bso0", "-tzip", "-mem=AES256", "-pblaze", p, *files])
        entry(p, "archive", what="AES-256 ZIP, password 'blaze': checking the password must not read a large entry whole")
        big = WORK / "Long take.wav"
        ff("-stream_loop", "29", *raw_in(M["m44"]), "-t", "900", "-c:a", "pcm_s16le", big)
        p = dest(S, "Big encrypted (password blaze).zip")
        run([TOOLS["7z"], "a", "-bso0", "-tzip", "-mx=1", "-mem=AES256", "-pblaze", p, big])
        entry(p, "archive", what="AES-256 ZIP whose only entry is a 15-minute WAV (159 MB): the smallest encrypted entry is big")
    if TOOLS["7z"] and TOOLS["flac"]:
        fl = []
        for i in range(1, 3):
            q = WORK / f"{i:02d} Lossless {i}.flac"
            run([TOOLS["flac"], "-s", "-f", "-o", q, w])
            fl.append(q)
        p = dest(S, "Lossless album.7z")
        run([TOOLS["7z"], "a", "-bso0", "-mx=5", p, *fl])
        entry(p, "archive", what="two FLACs in a solid 7z")


def long_files(M):
    S = "long"
    titles = chapter_text(12)
    wav, starts, total = chaptered("hour", titles, 300.0, voice=0, seed=30)
    show = art("long", "One Hour", "podcast", hue=1.1)
    images = [art(f"lchap{i}", f"Part {i + 1}", "", size=(600, 600), hue=i * 0.5) for i in range(12)]
    p = dest(S, "podcast_60min_chapters.mp3")
    ff("-i", wav, "-c:a", "libmp3lame", "-b:a", "128k", p)
    tag_id3(p, dict(title="One hour with chapters", artist="Blaze Test Podcast", album="Blaze Test Podcast", track="1/1", year="2026", genre="Podcast"),
            [(3, show[1], show[2], "")], v2=3)
    id3_chapters(p, titles, starts, total, images, v2=3)
    entry(p, "audio", what="60 minutes, 12 chapters with pictures: the waveform's time budget", tags=True, art=True, chapters=12, chapter_art=True)
    if TOOLS["flac"]:
        p = dest(S, "music_60min.flac")
        run([TOOLS["flac"], "-s", "-f", "-5", "-o", p, wav])
        entry(p, "audio", what="60 minutes of FLAC 16/44.1 (about 300 MB): waveform cost on a big lossless file")
    if TOOLS["MAC"]:
        p = dest(S, "music_60min_insane.ape")
        run([TOOLS["MAC"], wav, p, "-c5000"])
        entry(p, "audio", what="the same hour as Monkey's Audio Insane: the slowest common decode")
    p = dest(S, "music_60min_vbr.mp3")
    ff("-i", wav, "-c:a", "libmp3lame", "-q:a", "2", "-write_xing", "0", p)
    entry(p, "audio", what="an hour of VBR MP3 with no Xing header: seeking and duration have to be estimated")
    titles3 = chapter_text(30)
    wav3, starts3, total3 = chaptered("book", titles3, 360.0, rate=22050, voice=1, seed=50, music_level=0.15)
    meta = ffmeta_chapters(WORK / "book.ffmeta", titles3, starts3, total3, "Three hour audiobook")
    p = dest(S, "audiobook_3h.m4b")
    ff("-i", wav3, "-i", meta, "-map_metadata", "1", "-map_chapters", "1", "-ac", "1", "-c:a", "aac", "-b:a", "48k", "-f", "ipod", p)
    tag_mp4(p, dict(title="Three hour audiobook", artist="A. Narrator", album="A Long Test Book", track="1/1", year="2026", genre="Audiobook"), [(3, *art("book", "Long Book")[1:], "")])
    entry(p, "audio", what="3 hours, 30 chapters, mono AAC 48k", tags=True, art=True, chapters=30)
    p = dest(S, "quiet_10h.opus")
    ff("-f", "lavfi", "-i", "anoisesrc=color=pink:amplitude=0.002:sample_rate=48000", "-t", "36000", "-ac", "1", "-c:a", "libopus", "-b:a", "6k", p)
    entry(p, "audio", what="10 hours of faint noise at 6 kbps: progress bar, duration and seeking at length")


# ---------------------------------------------------------------- expectations
# (pattern, seconds, decoded rate, channels, lossless). Decoded rate: Opus always decodes at 48 kHz;
# DSD64 decodes to PCM at 352.8 kHz. "lossless" means the decoded sample count is exact.
EXPECT = [
    ("lossy/mp3_mono_8khz_24k.mp3", 30, 8000, 1, False), ("lossy/mp3_22khz_joint.mp3", 30, 22050, 2, False),
    ("lossy/*5.1*", 12, 48000, 6, False), ("lossy/opus_voip*", None, 48000, 1, False), ("lossy/*opus*", 30, 48000, 2, False), ("lossy/*.webm", 30, 48000, 2, False),
    ("lossy/*.mka", 30, 48000, 2, False), ("lossy/*", 30, 44100, 2, False),
    ("obscure/speex*", None, 16000, 1, False), ("obscure/amr_wb*", None, 16000, 1, False), ("obscure/adpcm_g722*", None, 16000, 1, False),
    ("obscure/*", None, 8000, 1, False),
    ("lossless/flac_24_96.flac", 30, 96000, 2, True), ("lossless/flac_24_192.flac", 15, 192000, 2, True),
    ("lossless/flac_7.1_24_48.flac", 16, 48000, 8, True), ("lossless/alac_24_96.m4a", 30, 96000, 2, True),
    ("lossless/wavpack_24_96.wv", 30, 96000, 2, True), ("lossless/wavpack_float.wv", 30, 48000, 2, True),
    ("lossless/truehd_5.1.thd", 12, 48000, 6, True), ("lossless/wavpack_hybrid.wv", 30, 44100, 2, False),
    ("lossless/*.wvc", None, None, None, None), ("lossless/*", 30, 44100, 2, True),
    ("pcm/wav_24_96.wav", 30, 96000, 2, True), ("pcm/aiff_24_96.aif", 30, 96000, 2, True),
    ("pcm/wav_32f_48.wav", 30, 48000, 2, True), ("pcm/wav_64f_48.wav", 30, 48000, 2, True),
    ("pcm/wav_rf64.wav", 30, 48000, 2, True), ("pcm/wav_w64.w64", 30, 48000, 2, True), ("pcm/wav_bwf_bext.wav", 30, 48000, 2, True),
    ("pcm/wav_8bit_u8.wav", 30, 22050, 2, True), ("pcm/creative.voc", 30, 22050, 1, True),
    ("pcm/wav_24_384.wav", 5, 384000, 2, True), ("pcm/wav_5.1_extensible.wav", 12, 48000, 6, True),
    ("pcm/wav_alaw.wav", 30, 8000, 1, True), ("pcm/wav_mulaw.wav", 30, 8000, 1, True),
    ("pcm/wav_*adpcm*", 30, 44100, 2, False), ("pcm/sweep*", 20, 48000, 2, True), ("pcm/mono_44.wav", 30, 44100, 1, True),
    ("pcm/*", 30, 44100, 2, True),
    ("dsd/*", 10, 352800, 2, False),
    ("tags/ogg_chained.ogg", 12, None, 2, False), ("tags/mka_tags_attachment.mka", 12, 48000, 2, False),
    ("tags/flac_vorbis_multi.flac", 12, 44100, 2, True), ("tags/*", 12, 44100, 2, False),
    ("chapters/opus*", 100, 48000, 2, False), ("chapters/*.flac", 100, 44100, 2, True), ("chapters/*.mka", 100, 44100, 2, True),
    ("chapters/*.cue", None, None, None, None), ("chapters/*", 100, 44100, 2, False),
    ("folder-art/Photos with a voice memo/*", None, 22050, 1, False), ("folder-art/*", 8, 44100, 2, False),
    ("gapless/*/01 *", 4.123, 44100, 2, None), ("gapless/*/02 *", 4.377, 44100, 2, None), ("gapless/*/03 *", 3.5, 44100, 2, None),
    ("long/audiobook_3h.m4b", 10800, 22050, 1, False), ("long/quiet_10h.opus", 36000, 48000, 1, False),
    ("long/music_60min.flac", 3600, 44100, 2, True), ("long/music_60min_insane.ape", 3600, 44100, 2, True),
    ("long/*", 3600, 44100, 2, False),
]


CONTAINER_RATE = {"pcm/creative.voc": 22222}  # VOC stores a rate divisor: 22,050 Hz can't be written
FRAME = {"mp3": 1152, "mp2": 1152, "aac": 1024, "opus": 960, "vorbis": 2048, "wmav1": 2048, "wmav2": 2048,
         "ac3": 1536, "eac3": 1536, "dts": 512, "musepack7": 1152, "musepack8": 1152, "amr_nb": 160,
         "amr_wb": 320, "gsm": 160, "gsm_ms": 320, "speex": 320, "ra_144": 160, "codec2": 160,
         "adpcm_ima_wav": 2048, "adpcm_ms": 2048, "adpcm_g722": 160, "dsd_lsbf_planar": 4096, "dsd_msbf": 4096,
         "wavpack": 0}
LAYOUT = {1: "mono", 2: "stereo", 6: "5.1", 8: "7.1"}
# The Dolby and DTS encoders write their 5.1 with side surrounds (5.1(side), mask 0x60f); AAC,
# Vorbis, Opus and WAV keep the back surrounds the source had (5.1, mask 0x3f). Different speakers,
# so each fixture expects its own. A mono or stereo file that names no layout (plain WAV, AIFF) is
# taken as mono or stereo by the player, which is a separate rule, not a synonym.
SIDE_SURROUND = {"ac3", "eac3", "dts", "truehd"}
OUTCOME = {
    "broken/zero_bytes.mp3": "refused", "broken/truncated_in_id3.mp3": "refused",
    "broken/truncated_header.flac": "refused", "broken/random_bytes.flac": "refused",
    "broken/random_after_id3.mp3": "refused", "broken/m4a_moov_missing.m4a": "refused",
    "broken/ape_damaged_header.ape": "refused", "broken/id3_size_beyond_file.mp3": "refused in v1",
    "broken/truncated_half.mp3": "plays the part there is", "broken/truncated_half.flac": "plays the part there is",
    "broken/corrupt_middle.mp3": "plays through, skipping the damage", "broken/corrupt_middle.flac": "plays through, skipping the damage",
    "broken/id3_padding_20mb.mp3": "plays", "broken/leading_junk.mp3": "plays", "broken/m4a_moov_at_end.m4a": "plays",
    "broken/flac_named.mp3": "plays: the content decides", "broken/mp3_named.m4a": "plays: the content decides",
    "broken/wav_named.flac": "plays: the content decides", "broken/aac_named.mp3": "plays: the content decides",
    "broken/lie_apic_200mb.mp3": "plays, with the card; no allocation over 64 MB",
    "broken/real_apic_70mb.mp3": "plays, with the card; no allocation over 64 MB",
    "broken/lie_flac_picture_16mb.flac": "refused: the block's real end can't be known, so it can't be masked",
    "broken/lie_mkv_attachment_200mb.mka": "plays or is refused; no allocation over 64 MB",
    "broken/real_mkv_attachment_70mb.mka": "plays, with the card; no allocation over 64 MB",
    "broken/real_ogg_comment_70mb.ogg": "refused: its 93 MB comment packet comes before the Vorbis setup header, over the cap",
    "broken/inline_id3_20mb.aac": "plays through; the inline tag is hidden, not assembled",
    "broken/chained_never_drains.opus": "plays all three links (180, 175 and 140 s, 495 s), each in a fresh demuxer; retained memory doesn't add up",
    "broken/ogg_two_streams.opus": "plays the first stream; the second stream's pages are never delivered",
    "broken/ogg_flac_300_header_blocks.oga": "refused: 18 MB of header packets before the first audio, over the 8 MB that FFmpeg's buffer holds before it can drain",
    "broken/ogg_never_drains.opus": "plays until 8 MB have gone by with no page ending on a packet, then ends with a message",
}


def expectation(e):
    import fnmatch
    if e["kind"] == "broken":
        return {"outcome": OUTCOME.get(e["file"], "refused")}
    if e["kind"] != "audio":
        return None
    for pat, sec, rate, ch, exact in EXPECT:
        if not fnmatch.fnmatch(e["file"], pat):
            continue
        sec = e.get("src_seconds", sec)
        codec = (e.get("ffprobe") or {}).get("codec")
        if e["file"].startswith("gapless/"):
            fmt = e["file"].split("/")[1]
            out = {"source_samples": e["part_samples"][1] - e["part_samples"][0], "source_rate": 44100,
                   "decoded_rate": 48000 if fmt == "opus" else 44100, "channels": 2, "layout": "stereo",
                   "lossless": fmt == "flac", "presents_samples": e["presents"], "trimming": e["trimming"]}
            return out
        src_samples = round(sec * rate) if sec and rate else None
        out = {"source_seconds": round(sec, 6) if sec else None, "source_rate": rate,
               "container_rate": CONTAINER_RATE.get(e["file"], rate), "channels": ch,
               "layout": "5.1(side)" if ch == 6 and codec in SIDE_SURROUND else LAYOUT.get(ch),
               "layout_may_be_unnamed": ch in (1, 2), "lossless": bool(exact)}
        if src_samples:
            if exact or codec == "wavpack":
                out["decoded_samples"] = {"exact": src_samples}
            else:
                f = FRAME.get(codec, 2048)
                out["decoded_samples"] = {"min": src_samples - f, "max": src_samples + 2 * f,
                                          "why": f"lossy: up to two {codec} frames of padding where the container can't say"}
        if e["file"] == "tags/ogg_chained.ogg":
            out["links"] = [{"seconds": 6, "rate": 44100, "title": "First link"}, {"seconds": 6, "rate": 48000, "title": "Second link"}]
        return out
    return None


def mutagen_view(p):
    """An independent reading of the tags, pictures and chapters (mutagen, not FFmpeg, not Blaze)."""
    import hashlib
    try:
        f = mutagen.File(p)
    except Exception as ex:
        return {"error": str(ex)[:80]}
    if f is None:
        return None
    out, pics, chaps = {}, [], []
    try:
        easy = mutagen.File(p, easy=True)
        if easy is not None and easy.tags is not None:
            for k in ("title", "artist", "album", "tracknumber", "date", "genre", "albumartist"):
                if k in easy.tags:
                    out[k] = list(easy.tags[k])
    except Exception:
        pass
    def pic(kind, mime, data):
        pics.append({"type": kind, "mime": mime, "bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()[:16]})
    tags = f.tags
    if tags is None and str(p).lower().endswith(".mp3"):
        try:
            tags = apev2.APEv2(p)  # an APEv2 tag at the end of an MP3, which mutagen.File doesn't look for
            for k in ("Title", "Artist", "Album", "Track", "Year", "Genre"):
                if k in tags:
                    out[k.lower()] = [str(tags[k])]
        except Exception:
            tags = None
    if isinstance(tags, id3.ID3):
        for fr in tags.getall("APIC"):
            pic(fr.type, fr.mime, fr.data)
        for ch in tags.getall("CHAP"):
            title = ch.sub_frames.getall("TIT2")
            apic = ch.sub_frames.getall("APIC")
            chaps.append({"start_ms": ch.start_time, "end_ms": ch.end_time, "title": str(title[0]) if title else None,
                          "picture": {"bytes": len(apic[0].data), "sha256": hashlib.sha256(apic[0].data).hexdigest()[:16]} if apic else None})
    if isinstance(f, flac.FLAC):
        for pc in f.pictures:
            pic(pc.type, pc.mime, pc.data)
        if f.cuesheet is not None:
            out["cuesheet"] = [{"track": t.track_number, "offset_samples": t.start_offset} for t in f.cuesheet.tracks]
    if isinstance(f, mp4.MP4):
        for c in (tags or {}).get("covr", []):
            pic(3, "image/png" if c.imageformat == mp4.MP4Cover.FORMAT_PNG else "image/jpeg", bytes(c))
        try:
            chaps += [{"start_ms": int(c.start * 1000), "title": c.title} for c in (f.chapters or [])]
        except Exception:
            pass
    if isinstance(tags, apev2.APEv2):
        for k, v in tags.items():
            if k.lower().startswith("cover art") and v.kind == apev2.BINARY:
                pic(k, "", bytes(v.value).split(b"\0", 1)[-1])
    if tags is not None and hasattr(tags, "get") and not isinstance(tags, (id3.ID3, apev2.APEv2)):
        try:
            for b in tags.get("METADATA_BLOCK_PICTURE", []) or []:
                pc = flac.Picture(base64.b64decode(b))
                pic(pc.type, pc.mime, pc.data)
            i = 1
            while f"CHAPTER{i:03d}" in tags:
                chaps.append({"start": tags[f"CHAPTER{i:03d}"][0], "title": (tags.get(f"CHAPTER{i:03d}NAME") or [None])[0]})
                i += 1
        except Exception:
            pass
    if isinstance(f, asf.ASF):
        for v in (tags or {}).get("WM/Picture", []):
            raw = bytes(v.value)  # type, size, MIME and description in UTF-16, then the image
            kind, size = struct.unpack_from("<BI", raw)
            at = 5
            texts = []
            for _ in range(2):
                end = at
                while raw[end:end + 2] != b"\0\0":
                    end += 2
                texts.append(raw[at:end].decode("utf-16-le"))
                at = end + 2
            pic(kind, texts[0], raw[at:at + size])
    if pics:
        out["pictures"] = pics
    if chaps:
        out["chapters"] = chaps
    return out or None


# ---------------------------------------------------------------- verify + write
def verify():
    """FFmpeg's own view of each file: does it open, how long is it, and does all of it decode?"""
    ffprobe = tool("ffprobe")
    for e in MANIFEST:
        if e["kind"] not in ("audio", "broken"):
            continue
        p = OUT / e["file"]
        if e["kind"] == "audio":
            mv = mutagen_view(p)
            if mv:
                e["mutagen"] = mv
        r = subprocess.run([ffprobe, "-v", "error", "-show_entries", "format=format_name,duration,bit_rate:stream=codec_name,sample_rate,channels,codec_type",
                            "-of", "json", p], capture_output=True, text=True, errors="replace")
        try:
            j = json.loads(r.stdout or "{}")
        except json.JSONDecodeError:
            j = {}
        a = [s for s in j.get("streams", []) if s.get("codec_type") == "audio"]
        e["ffprobe"] = {"format": j.get("format", {}).get("format_name"), "duration": j.get("format", {}).get("duration"),
                        "codec": a[0].get("codec_name") if a else None, "rate": a[0].get("sample_rate") if a else None,
                        "channels": a[0].get("channels") if a else None, "video_streams": len([s for s in j.get("streams", []) if s.get("codec_type") == "video"])}
        if e["bytes"] < 200 << 20:
            d = subprocess.run([FFMPEG, "-v", "error", "-i", p, "-map", "0:a:0?", "-f", "null", "-"], capture_output=True, text=True, errors="replace", timeout=600)
            e["ffmpeg_decode"] = "clean" if d.returncode == 0 and not d.stderr.strip() else ("errors" if d.returncode == 0 else "fails")
    for e in MANIFEST:
        ex = expectation(e)
        if ex:
            e["expect"] = ex


README_HEAD = """# Blaze Viewer audio test corpus

Made by `scripts/audio-corpus/make_corpus.py` in the Blaze Viewer repository (task #179). Everything
here is synthesized: tones, noise, sweeps, a computer voice and drawn covers. It can be shared and
remade at will; don't put real recordings in this folder.

`manifest.json` has one entry per file: what it is for (`what`), and FFmpeg's view of it (`ffprobe`:
format, codec, rate, channels, and how many picture streams it shows; `ffmpeg_decode`: clean,
errors or fails). Files under `broken/` are meant to fail in the ways their notes say.
`long/quiet_10h.opus` reports one timestamp error at its very end from FFmpeg's null output; it decodes.
"""


def write_readme():
    data = json.loads((OUT / "manifest.json").read_text(encoding="utf-8"))
    out = [README_HEAD]
    section = None
    for e in data["files"]:
        top = e["file"].split("/")[0]
        if top != section:
            section = top
            out.append(f"\n## {section}\n")
        out.append(f"- `{e['file']}`: {e.get('what', '')}")
    if data.get("skipped"):
        out.append("\n## Not made\n")
        out += [f"- `{k['file']}`: {k['why']}" for k in data["skipped"]]
    (OUT / "README.md").write_text("\n".join(out) + "\n", encoding="utf-8")


SECTIONS = {"lossy": lossy, "lossless": lossless, "pcm": pcm, "dsd": dsd, "tags": tags, "chapters": chapters,
            "folder-art": folder_art, "gapless": gapless, "broken": broken, "archives": archives, "long": long_files}


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    if A.readme_only:
        return write_readme()
    if A.refresh:
        data = json.loads((OUT / "manifest.json").read_text(encoding="utf-8"))
        for e in data["files"]:
            if e["kind"] == "audio":
                mv = mutagen_view(OUT / e["file"])
                if mv:
                    e["mutagen"] = mv
            ex = expectation(e)
            if ex:
                e["expect"] = ex
        (OUT / "manifest.json").write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        return write_readme()
    print("making masters")
    M = masters()
    only = set(A.only.split(",")) if A.only else None
    for name, fn in SECTIONS.items():
        if only and name not in only:
            continue
        if name == "long" and A.quick:
            continue
        print(name)
        fn(M)
    print("verifying")
    verify()
    old = json.loads((OUT / "manifest.json").read_text(encoding="utf-8")) if only and (OUT / "manifest.json").exists() else {"files": []}
    made = {e["file"] for e in MANIFEST}
    keep = [e for e in old.get("files", []) if e["file"] not in made and e["file"].split("/")[0] not in (only or set())]
    data = {"made_by": "scripts/audio-corpus/make_corpus.py", "tools": {k: bool(v) for k, v in TOOLS.items()},
            "files": sorted(keep + MANIFEST, key=lambda e: e["file"]),
            "skipped": [k for k in old.get("skipped", []) if k["file"] not in made] + SKIPPED if only else SKIPPED}
    listed = {e["file"] for e in data["files"]}
    on_disk = {q.relative_to(OUT).as_posix() for q in OUT.rglob("*")
               if q.is_file() and WORK not in q.parents} - {"manifest.json", "README.md"}
    data["unlisted"] = sorted(on_disk - listed)
    data["missing"] = sorted(listed - on_disk)
    (OUT / "manifest.json").write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    if data["unlisted"] or data["missing"]:
        print("manifest and disk disagree:", data["unlisted"][:10], data["missing"][:10])
    shutil.rmtree(WORK, ignore_errors=True)
    write_readme()
    total = sum(e["bytes"] for e in data["files"])
    print(f"{len(data['files'])} files, {total / 1e6:.0f} MB, {len(SKIPPED)} skipped")


if __name__ == "__main__":
    main()
