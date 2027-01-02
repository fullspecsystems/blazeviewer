# Third-party notices

Blaze Viewer bundles the third-party components below. The LGPL ones written in C and C++ are **dynamically
linked**, the three LGPL ones for RAW photos are Rust crates and compiled in, and so are the permissive export
encoders. This file is the human-readable summary: what is
used, how it is linked, and why that linkage complies. The verbatim upstream license texts live
in `licenses/` beside it — that is the legal text; this is the map.

Both ship with every binary distribution, and each release script **hard-fails** if they are
missing rather than shipping a binary without them:

| Platform | This file + `licenses/` land in |
|---|---|
| Windows | next to the exe inside the Velopack package (`scripts/release-windows.ps1`) |
| macOS | `Blaze Viewer.app/Contents/Resources/licenses` (`scripts/build-swift-host.sh`) |
| Linux | `usr/share/licenses` in the AppImage (`scripts/release-linux.sh`) |

## Versions (pinned)

| Library | Version | Where the pin lives |
|---|---|---|
| libheif | **1.23.7** | Windows: the vcpkg port at commit `a0400024` (`scripts/setup-libheif.ps1 -VcpkgRef`), moved to the version + source SHA512 in `scripts/decode-libs-windows.psd1` |
| libde265 | **1.1.3** | same as libheif |
| dav1d | **1.5.5** | same as libheif, with one fix from 1.6.0 (`scripts/patches/blaze-dav1d-emu-edge.patch`) |
| FFmpeg | **8.1.4** | Windows: the vcpkg port, moved to the version + source SHA512 in `scripts/ffmpeg-windows.psd1` · macOS and Linux: pinned tarball + sha256 in `scripts/build-ffmpeg-macos.sh` |
| Sparkle (macOS only) | 2.11.0 | `mac/Package.resolved` (SwiftPM) |
| libwebp (export) | 1.6.0 | vendored in the `libwebp-sys` 0.14.4 crate (`Cargo.lock`) |
| libjxl (export) | 0.12.0 | vendored in the `jxl-sys` 0.1.12+libjxl-0.12.0 crate (`Cargo.lock`), with its Highway, Brotli and skcms |
| jpegli (JPEG export) | libjxl v0.10.2 | vendored in `crates/blaze-jpegli/vendor` (with libjpeg-turbo 2.1.5.1's API headers), built against the Highway above (`vendor/README.md`) |
| rav1e / ravif / avif-serialize (export) | 0.8.1 / 0.13.0 / 0.8.9 | `Cargo.lock` |
| kamadak-exif / mutate_once (EXIF read + export metadata) | 0.6.1 / 0.1.2 | `Cargo.lock` |
| acadrust (DWG reading) | 0.6.9 | exact pin (`=0.6.9`) in `crates/blaze-decode/Cargo.toml` |
| PDFium (Linux AppImage) | Chromium 8206, without V8 | SHA-256 pins for x86_64 and ARM64 in `scripts/setup-pdfium.sh` |
| rawloader / imagepipe / multicache (RAW photos) | 0.37.1 / 0.5.0 / 0.6.1 | `Cargo.lock` |
| lopdf (PDF details on Windows and Linux, decryption on Windows) | 0.48.0 | exact pin (`=0.48.0`) in `crates/blaze-decode/Cargo.toml` |
| libopenmpt (tracker modules) | 0.8.11 | vendored in `crates/blaze-modules/vendor` with miniz, minimp3 and stb_vorbis, SHA-256 of the release in its `refresh.sh` |
| pdftext (PDF text selection, Windows and Linux) | 0.3.0, modified | `crates/blaze-decode/vendor/pdftext` |

The Linux AppImage bundles libheif, libde265, dav1d and FFmpeg as shared objects.
`scripts/build-linux-libs.sh` builds them from the same pinned versions as Windows and macOS.

## How the LGPL obligations are met

Six of these libraries are LGPL: libheif, libde265 (LGPL-3.0) and FFmpeg (LGPL-2.1), which points 1 to 4 are
about, and the three crates that develop RAW photos, which are in point 5.
The Windows build uses FFmpeg for container reading, film audio, subtitles, DVD video, and old Flash and RealMedia films.

**1. Relink — LGPL-3.0 §4(d)(1) / LGPL-2.1 §6(b).** Every LGPL library is linked **dynamically
against a shared library the user can replace**. Dropping in a modified, ABI-compatible build
relinks the application, which is exactly what the licenses require:

| Platform | Mechanism |
|---|---|
| Windows | loose DLLs beside the exe, from vcpkg's **DLL** triplets (`x64-windows` / `arm64-windows`) |
| macOS | shared dylibs in `Blaze Viewer.app/Contents/Frameworks`, loaded via `@rpath` (by Blaze Viewer's own core, `libblaze_mac_ffi.dylib` in the same folder, since task #172) |
| Linux | shared `.so` files in the AppImage's `usr/lib` |

> **macOS: re-sign after replacing a library.** The released app is signed with Apple's
> hardened runtime, whose library validation loads only libraries signed by the same developer,
> so macOS refuses a replaced dylib until the app is re-signed by whoever replaced it. Signing it
> *ad hoc* (no certificate needed) turns that validation off and keeps the Quick Look
> extension's sandbox:
>
> ```sh
> cd "/Applications/Blaze Viewer.app/Contents"
> cp /path/to/your/libavcodec.62.dylib Frameworks/        # same soname as the one it replaces
> codesign --force --sign - Frameworks/libavcodec.62.dylib
> codesign --force --sign - --preserve-metadata=entitlements PlugIns/BlazeQuickLook.appex
> codesign --force --sign - --preserve-metadata=entitlements ..
> ```
>
> The app is then no longer notarized, so macOS may ask once before opening it (System Settings
> › Privacy & Security), and an automatic update replaces it with the released build again.

> The Windows DLL set is computed per release by a `dumpbin` transitive-import walk, not by hand:
> `heif`, `libde265`, `dav1d`, `avcodec-62`, `avformat-62`, `avutil-60`, `swresample-6`.
> `swscale` is deliberately absent — Windows only reads containers, so the scaler is never
> imported. All of them are Authenticode-signed alongside the exe.
>
> ⚠ `blaze-decode/build.rs` links these dynamically **by default**. `PB_VCPKG_STATIC=1` forces a
> static link and exists for A/B measurement only — it is the non-compliant configuration by
> definition and **must never ship**. The same applies to re-adding `features = ["static"]` to
> the `ffmpeg-next` dependency, which silently returns FFmpeg to a static link.

**2. License text — LGPL-3.0 §4(b) / LGPL-2.1 §6.** Both licenses require the text itself to
travel with the binary. `licenses/` carries the verbatim upstream `COPYING` files (libheif and
libde265 ship the LGPL-3.0 **and** the GPL-3.0 it builds on, as §4(b) demands), plus dav1d's
BSD-2 text. See `licenses/README.md`.

**3. Attribution — LGPL-3.0 §4(c).** Triggered because the About panel displays a copyright
line: it names each bundled library with its copyright and points at the licenses folder.

**4. Corresponding source — LGPL-2.1 §4 / LGPL-3.0 §4 (via GPL-3.0 §6).** Shipping the DLLs
means distributing the libraries themselves in object form, which obliges us to make their
source available. **The libraries are unmodified upstream releases** at the versions pinned
above — only build *configuration* differs (decode-only flags; no source patches beyond the
upstream-packaged vcpkg portfile adjustments, which are themselves published in the pinned
vcpkg tree; on Windows the FFmpeg port is additionally moved to the upstream release pinned in
`scripts/ffmpeg-windows.psd1`, and the libheif, libde265 and dav1d ports to the upstream
releases pinned in `scripts/decode-libs-windows.psd1`, whose patches apply unchanged). The exact configuration is reproducible from
`scripts/setup-libheif.ps1` (Windows) and `scripts/build-ffmpeg-macos.sh` (macOS).

> **Written offer.** For three years from the date you received this binary, we will provide,
> on request, the complete corresponding machine-readable source code for the LGPL libraries
> distributed with it (libheif, libde265, FFmpeg), for no more than our cost of physically
> performing the distribution. Contact **jd@jdlien.com**. The same source is available directly
> from each project's upstream at the pinned versions listed above.

**5. The crates for RAW photos.** rawloader (LGPL-2.1), imagepipe and multicache (LGPL-3.0), © Pedro Côrte-Real,
are Rust crates and compiled into Blaze, so there's no file of theirs to replace. Whoever wants to use a changed
version builds Blaze with it: the whole source of Blaze and its build scripts are public at
https://github.com/fullspecsystems/blazeviewer, `Cargo.lock` names the exact versions, and a `[patch.crates-io]`
entry in `Cargo.toml` takes a changed one (LGPL-2.1 §6(a), LGPL-3.0 §4(d)(0)). They're unmodified, their source is
at https://github.com/pedrocr and https://crates.io, and their license texts are in `licenses/`. (Missing here
until 0.12; found in our own review of December 2026.)

## dav1d (AV1 decoder) — BSD-2-Clause

Shipped as `dav1d.dll` on Windows (`--features dav1d`, task #76) for animated AVIF playback, and in
the Linux AppImage, where FFmpeg and libheif use it. Not used on macOS, which has Image I/O. BSD-2-Clause
is attribution-only — linkage is legally irrelevant here, and the DLL is simply a consequence of
the shared vcpkg tree. Homepage: https://code.videolan.org/videolan/dav1d

License text (reproduced as the license requires for binary distribution):

```
Copyright © 2018-2025, VideoLAN and dav1d authors
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE LIABLE FOR
ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
(INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## Image export encoders (task #89 rung 4) — BSD-3-Clause, BSD-2-Clause, MIT

Export writes JPEG, WebP, AVIF and JPEG XL (and the EXIF it copies) through these, all **statically
linked** and all permissive — the house rule is that we encode only with permissive code
(CLAUDE.md, *Licensing*), and every crate in each chain was checked before it landed
(export-plan.md rung 4). Their license texts, verbatim, are in `licenses/`.

- **libwebp** 1.6.0 (WebP) — BSD-3-Clause, plus Google's additional patent grant for VP8
  (`libwebp-PATENTS.txt`). Built from the source the `libwebp-sys` crate (MIT) vendors.
  Homepage: https://chromium.googlesource.com/webm/libwebp
- **libjxl** 0.12.0 (JPEG XL) — BSD-3-Clause, plus Google's patent grant (`libjxl-PATENTS.txt`),
  with its bundled **Highway** (SIMD; dual Apache-2.0 / BSD-3-Clause, used under BSD-3-Clause),
  **Brotli** (MIT) and **skcms** (colour management; BSD-3-Clause). Built from the source the
  `jxl-sys` crate (MIT OR Apache-2.0) vendors — never `jpegxl-rs` / `jpegxl-sys`, which are GPL.
  Homepage: https://github.com/libjxl/libjxl
- **jpegli** (JPEG, in the builds with the C codecs: the Mac, and Windows) — libjxl v0.10.2's
  JPEG encoder, BSD-3-Clause with the same patent grant (the `libjxl-*` texts; identical in
  v0.10.2). Vendored in `crates/blaze-jpegli` and built against the Highway above, so the app links
  one Highway. It implements the libjpeg API, so it compiles against **libjpeg-turbo** 2.1.5.1's
  API headers (`jpeglib.h`, `jmorecfg.h`, `jerror.h`), which are under the IJG License
  (`libjpeg-turbo-README.ijg.txt`). As that license asks: *this software is based in part on
  the work of the Independent JPEG Group.*
  Homepage: https://github.com/google/jpegli
- **rav1e** 0.8.1 (AV1 encoding for AVIF) — BSD-2-Clause, plus the Alliance for Open Media Patent
  License 1.0 (`rav1e-PATENTS.txt`). Rust, built with its hand-written assembly on the Mac (ARM64)
  and on Windows when nasm is present (x86-64); much of that assembly comes from dav1d and carries
  its own BSD-2-Clause notices — VideoLAN and the dav1d authors, Two Orioles, Martin Storsjo,
  Janne Grunau and others — listed in `rav1e-asm-NOTICES.txt`.
  Homepage: https://github.com/xiph/rav1e
- **ravif** 0.13.0 and **avif-serialize** 0.8.9 (the AVIF encoder and container) — BSD-3-Clause.
- **kamadak-exif** 0.6.1 (reads EXIF for display orientation and the Details panel, and writes
  the fresh, allowlisted EXIF block an export carries when *Strip metadata* is off) and its one
  dependency **mutate_once** 0.1.2, both BSD-2-Clause, © KAMADA Ken'ichi.
  Homepage: https://github.com/kamadak/exif-rs

The macOS HEIC export uses the system's Image I/O encoder: an operating-system component (see
below), not redistributed.

## Sonic (playback speed)

Films and songs play faster or slower through `crates/blaze-decode/src/speed.rs`, a port to Rust of the speed change in
[Sonic](https://github.com/waywardgeek/sonic), Copyright 2010 Bill Cox, under the Apache License 2.0
(`licenses/apache-2.0.txt`). The file says what was changed.

## Tracker modules — BSD-3-Clause, MIT, CC0

MOD, XM, IT, S3M and other tracker modules are played by **libopenmpt** 0.8.11 (© 2004-2026 OpenMPT
Project Developers and Contributors, © 1997-2003 Olivier Lapicque), **statically linked** and unmodified,
BSD-3-Clause. It brings three small decoders for the compressed samples in some modules: **miniz** (MIT,
© 2013-2014 RAD Game Tools and Valve Software, © 2010-2014 Rich Geldreich and Tenacious Software LLC),
**stb_vorbis** (used under its MIT licence, © 2017 Sean Barrett) and **minimp3** (CC0). The licence texts
are in `licenses/`. Homepage: https://lib.openmpt.org

## Speech to words (transcription, Windows and Linux) — MIT, and the models' own licences

In builds with transcription (task #305; not in a release yet), speech is recognized by **whisper.cpp** 1.9.6 with
**ggml** (© 2023-2026 The ggml authors, MIT), shipped as its own unmodified DLLs beside the app
(`whisper.dll`, `parakeet.dll`, `ggml*.dll`) and called through a small C shim. The licence text is
`licenses/whisper.cpp-LICENSE.txt`. Homepage: https://github.com/ggml-org/whisper.cpp

**Silero VAD** 6.2.0 (© 2020-present Silero Team, MIT), as converted for whisper.cpp by ggml-org
(`ggml-silero-v6.2.0.bin`), comes with the engine and tells Whisper where somebody speaks, so it doesn't write words
over music or silence. The licence text is `licenses/silero-vad-LICENSE.txt`. Homepage: https://github.com/snakers4/silero-vad

The models are not shipped: a person downloads one from Hugging Face when they choose it in Settings.
**Whisper** is OpenAI's (MIT); **Parakeet TDT 0.6B v3** is NVIDIA's (CC BY 4.0), credited where it's offered.

## STEP CAD kernel (3D models) — Apache-2.0

STEP files (`.step` / `.stp`, CAD exchange) hold exact surfaces rather than triangles, so the app
meshes them with **monstertruck** 0.4.3, a pure-Rust B-rep kernel (the maintained fork of RICOS's
truck), **statically linked**: its `monstertruck-io` (the STEP reader), `-meshing`,
`-topology`, `-assembly`, `-geometry`, `-modeling`, `-mesh`, `-core`, `-traits` and `-derive`
crates, with **step-p21** 0.1.1 (the ISO 10303-21 parser). All Apache-2.0; the license texts are
in `licenses/` (neither project ships a NOTICE file). Only the reader and mesher are used.
Homepage: https://github.com/virtualritz/monstertruck

## DWG reader (2D CAD) — MPL-2.0, with MIT code from ACadSharp

DWG drawings (`.dwg`, AutoCAD's own format) are read by **acadrust** 0.6.9 (© Hakan AK), a pure-Rust
DXF/DWG library, **statically linked** (task #169). It turns a DWG into DXF in memory, which the
app's own DXF code draws; only its DWG reader and DXF writer are used. Pinned exactly, and its
`parallel` feature is off. Homepage and source: https://github.com/hakanaktt/acadrust (the
published crate: https://crates.io/crates/acadrust/0.6.9).

MPL-2.0 is a **file-level** copyleft: it covers acadrust's own source files, not the app that
links them, so it sits beside Blaze Viewer's own license and the permissive licenses above without changing either.
What it asks of a binary distribution (§3.2) is met as follows:

- **Source.** We ship acadrust **unmodified**, as published; its source code form is available
  from the crate and the repository linked above, at the version pinned here. Were we ever to
  modify one of its files, that file's changes would have to be published under MPL-2.0 too.
- **Notices.** Its license text and its own `THIRD_PARTY_NOTICES.md` ship in `licenses/`
  (`acadrust-LICENSE.txt`, `acadrust-THIRD_PARTY_NOTICES.txt`). The latter carries the MIT
  notice of **ACadSharp** (© 2021 Albert Domenech, https://github.com/DomCR/ACadSharp), the C#
  library acadrust's DWG reader and writer were ported from.

Its dependencies new to the app are permissive and statically linked: `encoding_rs` (Apache-2.0
or MIT, with BSD-3-Clause WHATWG index data), `oem_cp`, `phf` and `phf_shared` (MIT),
`whichever` and `whichever-macros`, `core_detect` and `multiversion_no_op` (MIT or Apache-2.0).

## PDF renderer (Linux AppImage)

Linux AppImages dynamically link **PDFium** (© 2014 The PDFium Authors) from
[the non-V8 Chromium 8206 builds](https://github.com/bblanchon/pdfium-binaries/releases/tag/chromium%2F8206).
The AppImage includes the binary package license in `usr/share/licenses/pdfium/LICENSE`,
PDFium’s BSD license in `usr/share/licenses/pdfium/pdfium.txt` and the accompanying
third-party notices in the same directory. [PDFium source](https://pdfium.googlesource.com/pdfium/).

## PDF object reader (Windows and Linux) — MIT

**lopdf** 0.48.0 (© 2016 Junfeng Liu) reads document details and printed page labels
on Windows and Linux. On Windows it also decrypts AES-256 documents in memory for the
system renderer. Blaze links this Rust library statically. Unmodified, pinned exactly, default features off. Its license text ships in `licenses/`
(`lopdf-LICENSE.txt`). Homepage and source: https://github.com/J-F-Liu/lopdf

Its dependencies new to the app are permissive and statically linked: `ecb`, `md-5` and
`stringprep` (MIT or Apache-2.0), and `unicode-normalization` and `unicode-properties` (MIT or
Apache-2.0, with Unicode-3.0 data).

## PDF text reader (Windows and Linux) — MIT, with Adobe and Apache data

On **Windows and Linux**, a PDF page's own text, for selecting and copying it, is read by **pdftext** 0.3.0
(© Ryan Sayer, MIT or Apache-2.0; we use it under MIT), **statically linked** and **modified**
(task #182): Blaze maintains it as a fork in `crates/blaze-decode/vendor/pdftext`, whose
`VENDORED.md` lists every change. Its license text ships in `licenses/` (`pdftext-LICENSE-MIT.txt`).
Original source: https://github.com/Ryan-Sayer/pdftext (https://crates.io/crates/pdftext/0.3.0).

It compiles three sets of data into the app, each with its own terms:

- **The Adobe Glyph List** and its **ITC Zapf Dingbats** list (© 1997–2010 Adobe Systems
  Incorporated), BSD-3-Clause. Their copyright, conditions and disclaimer ship in `licenses/`
  (`adobe-glyph-list-LICENSE.txt`).
- **Glyph metrics from Adobe's Core 14 AFM files** (© 1985–1997 Adobe Systems Incorporated),
  distributed with their copyright notices retained and Adobe's ReadMe, both in `licenses/`
  (`adobe-core14-afm-ReadMe.txt`). Helvetica and Times are trademarks of Linotype-Hell AG; ITC
  Zapf Dingbats is a trademark of International Typeface Corporation.
- **An additional glyph list from Apache PDFBox** (© The Apache Software Foundation), Apache-2.0.
  This product includes software developed at The Apache Software Foundation
  (https://www.apache.org/). The license text ships in `licenses/` (`apache-2.0.txt`).

Its dependencies new to the app are permissive and statically linked: `aes`, `md-5`, `sha2` and
`miniz_oxide` were already in the app; `thiserror` (MIT or Apache-2.0); and, for its reading order
and grapheme boundaries, `unicode-segmentation` (MIT or Apache-2.0).

## Hershey stroke font (DXF text) — public domain

DXF drawings' text is drawn in the **Hershey "simplex" font**, the single-stroke vector face CAD's
own `txt` and `romans` fonts imitate, embedded as data in `crates/blaze-decode/src/dxf/simplex.rs`
(task #169). The glyphs are Dr. A. V. Hershey's, made at the U.S. National Bureau of Standards
and in the public domain, in the 95-character ASCII subset Paul Bourke compiled
(https://paulbourke.net/dataformats/hershey/). No license text is required; this is
acknowledgement.

## VGA fonts (scene art) — public domain, BSD-2-Clause

ANSI art, BinaryText, XBIN and DOS text are drawn in **VGA's 8x16, 8x14 and 8x8 fonts**, embedded as data
in `crates/blaze-ansi/src/fonts` (task #173). IBM drew them for the VGA's ROM. The tables are the
ones in the VGA BIOS that Bochs, QEMU and SeaBIOS share (`vgafonts.h`), which says they come from
Joseph Gil's `fntcol16.zip` and that "the individual fonts are public domain". No license text is
required for those; this is acknowledgement.

With cells 8 pixels wide, **42 glyphs of the 8x16 font** are drawn as the font of MS-DOS's code page 437
has them, which is what ANSI art is drawn with today. They were taken from
[libansilove](https://github.com/ansilove/libansilove)'s `font_pc_80x25.h` (BSD-2-Clause, © 2011-2026 Stefan Vogt,
Brian Cassidy and Frederic Cambus, `licenses/libansilove-LICENSE.txt`). The same table is in Linux as
`lib/fonts/font_8x16.c`. Neither project drew the letters, and nobody has made a statement about the letters
themselves. What was compared, and what was left out for want of any statement (the Amiga fonts), is in
`crates/blaze-ansi/src/fonts/README.md`.

## StuffIt's code tables — Apache-2.0

StuffIt's method 13 has five ready-made sets of code lengths built in, and a fixed code for writing a set down. Its
method 15 has a table of 256 steps for blocks that are "randomized". Every reader of such archives needs the same
numbers. Ours are embedded as data in `crates/blaze-sit/src/tables13.rs` and `tables15.rs` (task #423) and were taken from
[sit-algos](https://codeberg.org/cyco/sit-rs) 0.3.0 (Apache-2.0, `licenses/apache-2.0.txt`). The decoders that use them
are our own.

## Sparkle (macOS auto-update) — MIT

Embedded as `Sparkle.framework` in `Blaze Viewer.app/Contents/Frameworks` (task #65). **macOS
only** — Windows updates via Velopack and Linux via the self-updating AppImage, so no other
platform carries it. Homepage: https://sparkle-project.org

MIT asks only that the copyright notice and permission notice travel with the binary; there is
no relink or source obligation, and no on-screen notice requirement (unlike the LGPL libraries
above, which is why the About panel names FFmpeg but not Sparkle). The version is pinned by
`mac/Package.resolved` rather than a build script, so it moves when that file does.

Its `LICENSE` also carries the notices for the code Sparkle vendors — **bsdiff 4.3**
(BSD-2-Clause, © 2003-2005 Colin Percival) and **sais-lite** (MIT) — so shipping that one file
verbatim discharges all three at once. It is copied into `Contents/Resources/licenses/
sparkle-LICENSE.txt` straight from the resolved SwiftPM artifact that gets embedded, so it
cannot drift from the version actually shipped; `scripts/build-swift-host.sh` hard-fails if it
is missing.

> Historical note: Sparkle was bundled from task #65 but appeared in neither this file nor the
> app bundle's `licenses/` folder until task #77 — the same per-artifact gap as the macOS
> attribution, found the same way. The bundle-time guard in `scripts/build-swift-host.sh` now
> walks `Contents/Frameworks` and fails on any binary whose license text is not staged, which
> covers frameworks and dylibs alike.

## libheif (HEIF/HEIC container) — LGPL-3.0-or-later

Shipped as `heif.dll` on Windows (`--features libheif`); bundled as a shared library in the
Linux AppImage; **not used on macOS**, which decodes HEIC via Apple Image I/O — so macOS carries
no libheif exposure at all. Homepage: https://github.com/strukturag/libheif

Its plugin loader is compiled **off** (`-DENABLE_PLUGIN_LOADING=OFF` via the pinned portfile),
so nothing is `dlopen`'d outside the shipped libraries. The Linux AppImage is built the same way.

Relink, license text, attribution and source: see *How the LGPL obligations are met* above.

## libde265 (HEVC decoder, libheif dependency) — LGPL-3.0-or-later

Shipped as `libde265.dll` on Windows beside libheif (it is `heif.dll`'s own dependency rather
than one the app imports directly); bundled in the Linux AppImage.
Homepage: https://github.com/strukturag/libde265

> Build trap, recorded because it cost real time: libde265's **import** library is `de265.lib`
> while its **static** library is `libde265.lib` — the vcpkg triplets disagree on that one name
> (`heif.lib` and `dav1d.lib` are stable across both, and the DLL is `libde265.dll` either way).
> The link name must track the triplet, not just the link kind.

## FFmpeg (video/audio decode; container reading on Windows) — LGPL-2.1-or-later

Provides cross-platform video playback and the macOS codec fallback (MKV/WebM/VP8/VP9/AV1 and
their audio; task #84). On **Windows** it reads container metadata *only* — the audio and
subtitle track table Media Foundation cannot enumerate (task #100) — while Media Foundation
still performs every decode there. That narrow role does **not** narrow the obligation: LGPL
attaches to linkage and distribution, not to call volume.

| Platform | FFmpeg | Linkage | LGPL §6 relink condition |
|---|---|---|---|
| macOS | yes | **shared dylibs** in `Blaze Viewer.app/Contents/Frameworks` | satisfied |
| Linux | yes | **shared `.so`** in the AppImage's `usr/lib` | satisfied |
| Windows | yes (demux/metadata, audio, DVD MPEG-2, Dolby Vision HEVC, and old Flash and RealMedia films) | **shared DLLs** (vcpkg `x64-windows` / `arm64-windows`) | satisfied |

Built from **pinned sources with a decode-only, LGPL configuration** — no `--enable-gpl`, no
`--enable-nonfree` — by `scripts/build-ffmpeg-macos.sh` (macOS, which asserts LGPL at the end of
the build) and the AppImage build (Linux). The Windows build comes from the pinned vcpkg tree,
patched to a trimmed decode-only configuration by `scripts/setup-libheif.ps1` (demuxers, audio and
subtitle decoders, MPEG-2 for DVDs, HEVC with D3D11VA for Dolby Vision playback, and the decoders of
Flash and RealMedia films); vcpkg's `gpl` and
`nonfree` features are opt-in and stay off, and FFmpeg's own configure reports
`License: LGPL version 2.1 or later`. We only ever **decode** — the GPL-only encoders and
filters (x264, x265, GPL avfilter) are irrelevant to a viewer and are excluded, so nothing is
given up by staying LGPL. Homepage: https://ffmpeg.org

> **Patent note (orthogonal to the copyright license):** FFmpeg's H.264/HEVC/etc. *decoders* are
> LGPL-licensed, but those codecs are patent-encumbered. Patent licensing is a separate question
> from the software license and is an owner consideration before any public or commercial
> distribution — the same posture as the OS-codec paths on Windows/macOS.

A full per-component compliance manifest (configure flags, enabled decoders/demuxers, license
map) lives in `.taskmaster/docs/ffmpeg-compliance.md`.

## Linux AppImage bundled libraries

The AppImage bundles FFmpeg, libheif, libde265 and dav1d as *shared* libraries, built from pinned
sources by `scripts/build-linux-libs.sh`. That FFmpeg is LGPL and decode-only, and the script stops
if a GPL or nonfree part is enabled. Because the libraries are shared files in `usr/lib`, a user can
replace them, which satisfies the relink condition above. The GTK libraries come from the build
distro, Ubuntu 22.04.

## Speaker models (not bundled, downloaded on request)

Telling speakers apart in a transcript uses models that Blaze Viewer downloads from
[Hugging Face](https://huggingface.co/FluidInference/speaker-diarization-coreml) when somebody asks for it. They are
pyannote's [speaker-diarization-community-1](https://huggingface.co/pyannote/speaker-diarization-community-1),
converted to Core ML and modified by Fluid Inference, used under
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). The segmentation model is by pyannote (Hervé Bredin, CNRS and
pyannoteAI), the voice prints are from [WeSpeaker](https://github.com/wenet-e2e/wespeaker), and the PLDA parameters are from
BUT Speech@FIT, Brno University of Technology. Blaze Viewer's own code groups the voices by the VBx method that BUT Speech@FIT
published.

- Alexis Plaquet and Hervé Bredin, "Powerset multi-class cross entropy loss for neural speaker diarization", INTERSPEECH 2023.
- Hongji Wang, Chengdong Liang, Shuai Wang, Zhengyang Chen, Binbin Zhang, Xu Xiang, Yanlei Deng and Yanmin Qian, "Wespeaker: A
  research and production oriented speaker embedding learning toolkit", ICASSP 2023.
- Federico Landini, Ján Profant, Mireia Diez and Lukáš Burget, "Bayesian HMM clustering of x-vector sequences (VBx) in speaker
  diarization: theory, implementation and analysis on standard tasks", Computer Speech & Language, 2022.

## Microsoft Visual C++ runtime (Windows) — Visual Studio Distributable Code

The Windows package carries Microsoft's Visual C++ runtime in its own folder: `vcruntime140.dll`,
`vcruntime140_1.dll` and `msvcp140.dll`, and on x64 `vcomp140.dll`, the OpenMP runtime the
downloaded speech engine uses. They are Distributable Code from Visual Studio's `Redist` folder,
which the Visual Studio license terms allow an application to ship beside its program, unchanged.
Copyright (c) Microsoft Corporation. They keep Microsoft's signature, and each Blaze update brings
the copies from the Visual Studio it was built with, so Setup no longer installs Microsoft's
package first.

## Operating-system codecs (not bundled)

Windows AVIF/HEIC still decode uses the user-installed Microsoft Store AV1/HEVC/HEIF extensions
via WIC; macOS uses Image I/O and VideoToolbox. These are components of the user's operating
system — nothing is redistributed by Blaze Viewer, so nothing is licensed here.

## Font Awesome Free icons

Most UI icons in `crates/blaze-hud/icons` and `crates/blaze-ui/icons` are from
[Font Awesome Free](https://fontawesome.com) 7.3.1, Copyright 2026 Fonticons, Inc., used under
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Each file names its source, and
files that Blaze Viewer modified say so. The remaining icons there were drawn for Blaze Viewer.

## Nimbus Sans (labels) — OFL-1.1

Where P-touch Editor's Helsinki isn't installed, labels are drawn in Nimbus Sans and Nimbus Sans Narrow, which are built into
Blaze through `lbx-render`. Copyright (c) 2014, 2015 by (URW)++ Design & Development, used under the SIL Open Font License 1.1.
These are changed versions, with fewer characters, other widths for digits and symbols, and no kerning. The licence is in
`licenses/nimbus-sans-OFL.txt`.

Brother and P-touch are trademarks of Brother Industries, Ltd. Blaze Viewer isn't affiliated with Brother, and has none of
its fonts, borders or clip art in it.

## GeoNames (names of places)

The names and time zones for where a photo was taken come from [GeoNames](https://www.geonames.org), used under
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). `crates/blaze-app-core/assets/places.bin` is made from
its `cities500`, `admin1CodesASCII` and `countryInfo` files of 2026-12-23 by `scripts/build-places.py`, which leaves
out abandoned places and shortens the names of some city districts.

## Text files and program code — MIT, BSD, Apache-2.0

- **Colours for code** come from [syntect](https://github.com/trishume/syntect) (MIT, © 2016 Tristan Hume,
  `licenses/syntect-LICENSE.txt`) with the Sublime Text grammars that [bat](https://github.com/sharkdp/bat) and
  [two-face](https://github.com/CosmicHorrorDev/two-face) collect. Their authors' licences, all of them MIT, BSD, Apache-2.0 or freer,
  are in `licenses/syntax-grammars-LICENSES.md`, which a test compares with the grammars that are built in.
- **The two themes** are variants of [Dracula](https://draculatheme.com) (MIT, `licenses/dracula-LICENSE.txt`).
- **Markdown** is read with [pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark) (MIT), and **old encodings** with
  [encoding_rs](https://github.com/hsivonen/encoding_rs) ((Apache-2.0 OR MIT) AND BSD-3-Clause) and
  [chardetng](https://github.com/hsivonen/chardetng) (Apache-2.0 OR MIT).

## Rust crate dependencies

Blaze uses [oxideav-dvd 0.0.6](https://crates.io/crates/oxideav-dvd/0.0.6)
for DVD title indexes and picture subtitles, with default features disabled.
Copyright © 2026 Karpelès Lab Inc. The MIT license and copyright notice
are included in `licenses/oxideav-dvd-MIT.txt`.

The Rust dependency graph is predominantly MIT OR Apache-2.0 (permissive; no text-in-binary
requirement beyond attribution norms). A complete generated inventory (`cargo about` /
`cargo license`) is still an open item — tracked under task #77.
