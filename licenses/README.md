# Bundled library licenses

These are the **upstream license texts, verbatim**, for the native libraries the app links.
They ship with every binary distribution (Windows, macOS, Linux) — see the release scripts.

This is not courtesy attribution. Both licenses require the text itself to travel with the
binary, in words that leave no room:

- **LGPL-2.1 §6** (FFmpeg): *"You must supply a copy of this License."*
- **LGPL-3.0 §4(b)** (libheif, libde265): *"Accompany the Combined Work with a copy of the GNU
  GPL and this License."* — both documents, which is why those two files are large: upstream's
  `COPYING` concatenates the LGPL-3.0 **and** the GPL-3.0 it builds on.
- **BSD-2-Clause / BSD-3-Clause / MIT** (dav1d; export's encoders — libwebp, libjxl and its
  Highway / Brotli / skcms, jpegli (libjxl's, so libjxl's texts cover it), rav1e, ravif,
  avif-serialize, and kamadak-exif with mutate_once, which write export's EXIF): binary
  redistribution must reproduce the copyright notice and disclaimer. libwebp, libjxl and rav1e
  also carry patent grants (their `PATENTS` files), shipped beside them.
- **Apache-2.0 §4(a)** (monstertruck and step-p21, which read STEP files): *"You must give any
  other recipients of the Work or Derivative Works a copy of this License."*
- **MPL-2.0 §3.2** (acadrust, which reads DWG files): distributing it in executable form means
  telling recipients where its source is (`THIRD-PARTY-NOTICES.md` does) and keeping its notices,
  which include the MIT notice of ACadSharp, the C# library its DWG code is ported from.
- **IJG License** (libjpeg-turbo's libjpeg API headers, which jpegli compiles against): the
  product documentation must say the software is based in part on the work of the Independent
  JPEG Group (`THIRD-PARTY-NOTICES.md` does), and the IJG README travels with it.

`THIRD-PARTY-NOTICES.md` at the repo root is the human-readable summary (what is used, how it
is linked, and why that linkage complies). It points here; this is the legal text.

| File | Library | License |
|---|---|---|
| `libheif-COPYING.txt` | libheif 1.23.7 | LGPL-3.0-or-later (+ GPL-3.0, + MIT for samples) |
| `libde265-COPYING.txt` | libde265 1.1.3 | LGPL-3.0-or-later (+ GPL-3.0, + MIT for samples) |
| `ffmpeg-COPYING.LGPLv2.1.txt` | FFmpeg 8.1.3 (Windows + macOS) | LGPL-2.1-or-later |
| `rawloader-LICENSE.txt` | rawloader 0.37.1 (RAW photos) | LGPL-2.1 |
| `imagepipe-LICENSE.txt`, `multicache-LICENSE.txt` | imagepipe 0.5.0 and multicache 0.6.1 (RAW photos); the GPL-3.0 they build on is in `libheif-COPYING.txt` | LGPL-3.0 |
| `dav1d-COPYING.txt` | dav1d 1.5.5 | BSD-2-Clause |
| `libwebp-COPYING.txt`, `libwebp-PATENTS.txt` | libwebp 1.6.0 (WebP export) | BSD-3-Clause + Google's patent grant |
| `libjxl-LICENSE.txt`, `libjxl-PATENTS.txt` | libjxl 0.12.0 (JPEG XL export) and jpegli (libjxl v0.10.2's JPEG encoder; the same texts) | BSD-3-Clause + Google's patent grant |
| `libjpeg-turbo-README.ijg.txt` | libjpeg-turbo 2.1.5.1's libjpeg API headers (jpegli builds against them) | IJG License |
| `highway-LICENSE-BSD3.txt` | Highway (libjxl's SIMD) | BSD-3-Clause (dual Apache-2.0; BSD chosen) |
| `brotli-LICENSE.txt` | Brotli (libjxl's compression) | MIT |
| `skcms-LICENSE.txt` | skcms (libjxl's colour management) | BSD-3-Clause |
| `rav1e-LICENSE.txt`, `rav1e-PATENTS.txt` | rav1e 0.8.1 (AVIF export's AV1 encoder) | BSD-2-Clause + AOM Patent License 1.0 |
| `rav1e-asm-NOTICES.txt` | rav1e's assembly (much of it from dav1d: VideoLAN, Two Orioles, Martin Storsjo, …) | BSD-2-Clause; the notices generated from the files' own headers |
| `ravif-LICENSE.txt` | ravif 0.13.0 (AVIF export) | BSD-3-Clause |
| `avif-serialize-LICENSE.txt` | avif-serialize 0.8.9 (AVIF container) | BSD-3-Clause |
| `kamadak-exif-LICENSE.txt` | kamadak-exif 0.6.1 (EXIF reading; export's EXIF writer) | BSD-2-Clause |
| `mutate_once-LICENSE.txt` | mutate_once 0.1.2 (kamadak-exif's dependency) | BSD-2-Clause |
| `monstertruck-LICENSE.txt` | monstertruck 0.4.3 (STEP reading and meshing; all its crates) | Apache-2.0 |
| `step-p21-LICENSE.txt` | step-p21 0.1.1 (monstertruck's ISO 10303-21 parser) | Apache-2.0 |
| `acadrust-LICENSE.txt` | acadrust 0.6.9 (DWG reading) | MPL-2.0 |
| `lopdf-LICENSE.txt` | lopdf 0.48.0 (PDF document details and decryption, Windows) | MIT |
| `acadrust-THIRD_PARTY_NOTICES.txt` | ACadSharp (the source of acadrust's DWG code), as acadrust's notices file carries it | MIT |
| `pdftext-LICENSE-MIT.txt` | pdftext 0.3.0, Blaze's fork (PDF text selection, Windows) | MIT (dual Apache-2.0; MIT chosen) |
| `adobe-glyph-list-LICENSE.txt` | The Adobe Glyph List and ITC Zapf Dingbats list, compiled into pdftext | BSD-3-Clause, as each file states it |
| `adobe-core14-afm-ReadMe.txt` | Glyph metrics from Adobe's Core 14 AFM files, compiled into pdftext: their copyright notices and Adobe's ReadMe | Adobe's AFM terms |
| `apache-2.0.txt` | Apache PDFBox's additional glyph list, compiled into pdftext | Apache-2.0 |
| `libopenmpt-LICENSE.txt` | libopenmpt 0.8.11 (tracker modules) | BSD-3-Clause |
| `miniz-LICENSE.txt` | miniz, in libopenmpt (compressed modules) | MIT |
| `minimp3-LICENSE.txt` | minimp3, in libopenmpt (MP3 samples) | CC0 |
| `stb_vorbis-LICENSE.txt` | stb_vorbis, in libopenmpt (Ogg Vorbis samples) | MIT (or public domain; MIT chosen) |
| `whisper.cpp-LICENSE.txt` | whisper.cpp 1.9.6 with ggml (transcription on Windows and Linux; only in builds with it) | MIT |
| `silero-vad-LICENSE.txt` | Silero VAD 6.2.0, the voice detector downloaded with the speech engine (as ggml-org converted it) | MIT |
| `libansilove-LICENSE.txt` | libansilove, for 42 glyphs of its 8x16 font table (ANSI art with cells 8 pixels wide) | BSD-2-Clause |

## Provenance

`oxideav-dvd-MIT.txt` is the unmodified `LICENSE` from the oxideav-dvd 0.0.6 crate.

`libansilove-LICENSE.txt` is the unmodified `LICENSE` of <https://github.com/ansilove/libansilove>, fetched on 1 January 2027
with the font table the glyphs were taken from (`crates/blaze-ansi/src/fonts/README.md` has the trace).

Copied verbatim from the pinned upstream sources — the same trees the shipped binaries are
built from (the vcpkg commit recorded in `scripts/setup-libheif.ps1 -VcpkgRef`, the pinned
FFmpeg tarball in `scripts/build-ffmpeg-macos.sh`, and for export's encoders the sources
vendored in the crates `Cargo.lock` pins: `libwebp-sys` 0.14.4, `jxl-sys` 0.1.12+libjxl-0.12.0,
`rav1e`, `ravif`, `avif-serialize`, `kamadak-exif` 0.6.1, `mutate_once` 0.1.2; monstertruck's
from its repository at the 0.4.3 release (its crates don't package one) and `step-p21` 0.1.1's
from the crate; acadrust 0.6.9's `LICENSE` and `THIRD_PARTY_NOTICES.md`, and lopdf 0.48.0's `LICENSE`, from the
crates; rawloader 0.37.1's, imagepipe 0.5.0's and multicache 0.6.1's `LICENSE` from the crates; pdftext 0.3.0's `LICENSE-MIT` and `LICENSE-APACHE`, and the terms and notices its data
files carry (`crates/blaze-decode/vendor/pdftext/data`), from the crate; and jpegli's
in `crates/blaze-jpegli/vendor`, from libjxl tag v0.10.2 and libjpeg-turbo `8ecba36`; and libopenmpt's, miniz's and minimp3's from
`crates/blaze-modules/vendor`, with stb_vorbis's cut from the end of its source). Not fetched
from the web, not retyped. The
FFmpeg text was re-checked against 8.1.3's `COPYING.LGPLv2.1` when Windows moved to that pin
(task #141): identical apart from line endings.

**When a pinned version moves, re-copy these.** A license text is only correct for the version
it shipped with, and an upstream project can relicense between releases. Versions above must
match `THIRD-PARTY-NOTICES.md`.

## Not covered here

- **Sparkle** (macOS auto-update, MIT) — deliberately not in this folder, because everything
  here is copied to Windows and Linux too and Sparkle is macOS-only. Its `LICENSE` is staged
  into the app bundle as `sparkle-LICENSE.txt` at build time, copied from the resolved SwiftPM
  artifact so it tracks `mac/Package.resolved` automatically (`scripts/build-swift-host.sh`,
  which hard-fails if it is missing). See `THIRD-PARTY-NOTICES.md`.
- **Rust crates** — predominantly MIT/Apache-2.0. A generated inventory (`cargo about`) is still
  an open item; see `THIRD-PARTY-NOTICES.md`.
- **OS codecs** (Windows WIC / Media Foundation, macOS Image I/O + VideoToolbox) — components of
  the user's operating system. Nothing is redistributed, so nothing is licensed here.
- **Patents.** Orthogonal to these copyright licenses and not addressed by them.
