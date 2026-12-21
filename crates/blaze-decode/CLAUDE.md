# blaze-decode — formats, backends, color, video decode (crate-local context)

Auto-loads when working in `crates/blaze-decode/`. The root `CLAUDE.md` carries the
summary; this file is the detail. Sections below were maintained in the root doc
until 2026-07-19 — keep them current here.

## The provisional library-picks table (historical reference)

The original research starting points (`.taskmaster/docs/`), each provisional and
benchmark-justified — the A/B seams exist so any can be replaced with data. The
"actually wired" section below records where reality diverged.

| Concern | Primary | A/B alternative / notes |
|---|---|---|
| JPEG | `turbojpeg` (libjpeg-turbo, **native scaled decode**) | `zune-jpeg` (pure Rust, SIMD; pair with `fast_image_resize`) |
| PNG/APNG | `png` (image-rs) + `zlib-rs` backend (pure Rust, fastest now) | — (no scaled decode exists for PNG) |
| WebP | `libwebp-sys` (`use_scaling` = true downscale-on-decode) | `image-webp` (pure Rust, no SIMD/scaling) |
| AVIF | stills: Windows WIC / macOS ImageIO; **animated (`avis`): vcpkg dav1d + own demuxer** (task #76) | Linux: FFmpeg (`livephoto`) for animated |
| HEIC | `libheif-rs` | ⚠ **highest** Windows build risk — pin vcpkg ports or ship DLLs |
| JXL | `jxl-oxide` (pure Rust) | `jpegxl-rs` only if native DC downscale needed |
| TIFF / BMP / QOI | `tiff` / `image` / `qoi` (all pure Rust) | — |
| SVG | `resvg`/`usvg` → `tiny-skia` pixmap → texture | rasterize at on-screen res; watch `vello_hybrid` for live-zoom |
| RAW | `kamadak-exif` → extract embedded JPEG preview → JPEG path | full demosaic deferred (100×+ cost); `rawler` optional (LGPL) |
| Color | `moxcms` (pure Rust; 3×3 matrix + TRC in-shader) | `lcms2` behind a flag for exotic CLUT/CMYK profiles |
| GPU decode | **CPU decode pool** — measured 2.5× @ 120 Hz | nvImageCodec/CUDA zero-copy is a gated escalation (ADR-012 kill criterion); benchmark 5090 HW-JPEG first |

### Decode-to-fit value ranking
JPEG ≫ WebP > JXL(C) ≫ everything else. Prioritize the scaled-decode path where
it pays.

## What's actually wired — deviations from the provisional table

Multi-codec dispatch is implemented behind the `ImageDecoder` seam
(`decode_bytes` sniff-registry + extension routing for the ambiguous ones). The
pragmatic crate choices differ from the table above and are the current baseline:

- **`image` crate** (one dep, `default-features` curated) covers PNG/GIF/BMP/TIFF/
  **WebP**/TGA/QOI/ICO/PNM/HDR/EXR — chosen over the per-format crates (libwebp-sys,
  png+zlib-rs, …) for zero build risk; swap individual formats back behind the seam if
  benchmarks justify it.
- **JXL** `jxl-oxide`; **SVG** `resvg/usvg/tiny-skia` (rasterized at display res).
- **RAW** (ARW/NEF/CR2/DNG/…, `raw.rs`): hybrid. If the embedded preview is full-size
  (long edge ≥ `PREVIEW_FULL_MIN`=4000, e.g. Nikon's ≈7360) use it (fast); else **demosaic
  to true sensor res** via `rawloader` + `imagepipe` (e.g. Sony's 1616 thumbnail → 6048).
  Demosaic runs on a **256 MB-stack thread** — some RAW decoders recurse deep enough to
  overflow the default stack (a Nikon D800 NEF does; it's why the preview path exists for
  full-preview cameras). Slower than preview-only; "preview-first then refine" is the
  future optimization. JPEG-segment-parse finds embedded previews (`jpeg_spans`).
- **AVIF + HEIC stills**: **Windows WIC** (`wic.rs`, `cfg(windows)`, `windows` crate) using the
  OS codec extensions — first platform-specific decode backend (macOS mirrors with ImageIO).
  Needs the AV1/HEVC/HEIF Store extensions; absent → graceful decode error. **JPEG-2000 not
  added** (no pure-Rust decoder; OpenJPEG/C, rare).
- **Animated AVIF (`avis`) on Windows** (task #76): the vcpkg static **dav1d** behind
  `--features dav1d` (ship config, like libheif; same pinned tree via `setup-libheif.ps1`).
  WIC exposes only frame 0 and MF can't demux `.avif`, so `avis.rs` demuxes the
  sample tables itself (pure Rust, fuzzed) and feeds dav1d through a **C accessor shim**
  (`csrc/dav1d_shim.c`, compiled by build.rs against the pinned headers — dav1d structs never
  cross the FFI by hand). `probe_avis` is the shared detect/decode decision: avis-only (msf1 =
  HEVC stays still), HDR → the fp16 WIC still path, fragmented/encrypted/stz2 → still; no dead
  play hints. YUV→RGB in `yuv.rs` (identity/601/709/2020, limited+full, 8/10/12-bit); the trak
  `colr` rides as the display `ColorTransform`. Cancellable via `decode_animation_cancellable`
  (the whole animation path now checks the flag). Loops like a GIF; corpus 26-frame 1280×531 ≈
  139 ms release decode.
- **Orientation** (subtle, was buggy): `common::read_orientation` scans **all** EXIF IFDs
  (HEIC/RAW put Orientation outside the primary IFD; a PRIMARY-only lookup wrongly read 1).
  WIC **already applies** the container rotation, so the WIC path passes orientation=1 (re-
  applying double-rotated). imagepipe also self-orients (demosaic path → 1). The RAW
  *preview* path applies the container's orientation to the sensor-order preview.
- Every backend returns full-res RGBA8 → shared `common::finalize`/`finalize_oriented`
  (orientation + Lanczos decode-to-fit). Native scaled-decode (JPEG DCT, WebP) still a TODO.
- **Panic-safety**: `decode_bytes`/`decode_image_file` wrap the decoders in `catch_panics`
  (`catch_unwind`) — a third-party decoder panicking on a hostile file becomes a
  `DecodeError`, not an app crash. **Release profile is `panic = "unwind"`** (changed from
  abort) so this works; the GPU present hot path never panics, so unwind tables don't cost
  it. A hard *stack overflow* (some NEFs) is still uncatchable — mitigated by the demosaic
  big-stack thread, not `catch_unwind`.
- **DXF** (`dxf/`, task #169): our own reader (ASCII + binary) and drawer, not the `dxf` crate
  (0.8 MB of dependencies, and it refused whole files over objects a picture never draws). Routed
  by extension, checked for a leading `0 SECTION`; drawn like an SVG at the display fit (never
  full-res), on an opaque dark sheet. Two walks through one code path: bounds, then tiny-skia with
  a quarter-pixel curve tolerance. Text is the Hershey stroke font (`simplex.rs`, public domain).
  Corpus check: `PB_DXF_CORPUS=<dir> PB_DXF_OUT=<dir> cargo test --release -p blaze-decode
  the_corpus_draws -- --ignored --nocapture`, then compare the PNGs against ezdxf's renders.
- **DWG** (`dxf/dwg.rs`, task #169): **acadrust** (MPL-2.0, pinned `=0.6.9`, no default
  features) reads the DWG (failsafe, a 1 GiB decompression cap, no round-trip bytes) and writes it
  back out as **binary DXF in RAM**, which the DXF reader then reads: one drawing path for both
  formats (`dxf::Format`, codec "DWG"). Binary because it is ~40% quicker to write than text and
  drew pixel-identical over LibreDWG's 131 test DWGs. A read with errors and no entities is
  "the file is damaged", not empty. DWGs carry the picture AutoCAD saved (`dwg::preview`, BMP or
  PNG, read from the header's preview seeker without parsing the drawing): a DWG of 1 MB or more
  shows it for a preview request (`is_preview`, sharpened on landing), and a DWG with nothing we
  draw (only 3D solids, say) shows it for good, codec "DWG (saved preview)". Re-check a bump with
  `spikes/dwg-reader` and the corpus test above (it takes DWGs too); `the_corpus_previews` lists
  the saved pictures. Fuzz target: `fuzz/fuzz_targets/drawing_open.rs`.
- **PDF** (`pdf/`, task #180): the operating system draws the page (`cg.rs` Core Graphics,
  `winrt.rs` `Windows.Data.Pdf` on a WARP surface; none on Linux), behind the `PdfDoc` trait. Never
  from a path: shared bytes in RAM, a fresh document per decode. No fit box means 150 dpi
  (`PAGE_DPI`), which is what Export, Copy and 1:1 get. On Windows, `objects.rs` reads the rest with
  **lopdf** (MIT, pinned `=0.48.0`): Details facts, page labels, and AES-256 documents, which Windows
  refuses, so they are decrypted in RAM and Windows opens the copy. Facts come from the original
  file, never the copy. Fuzz target: `fuzz/fuzz_targets/pdf_objects.rs`. Corpus check:
  `PB_PDF_CORPUS=<dir> cargo test --release -p blaze-decode --lib pdf_corpus -- --ignored --nocapture`.
  A page's own text, for selection on Windows (task #182), comes from `pdf/text.rs` over **our fork
  of pdftext** in `vendor/pdftext` (VENDORED.md): every read metered (memory, steps, time, cancel)
  from opening to the last glyph, recursion bounded, sharing our buffer. It is ours to change; there
  is no upstream to track. A crash there ends the app (a stack overflow or failed allocation gets
  past `catch_unwind`), so every change runs the hostile suite (`cargo test -p blaze-decode --lib
  pdf::text`), the fuzzer (`scripts/pdf-text-fuzz.ps1`) and the corpus check:
  `PB_PDF_TEXT_LIST=<file of paths> cargo test --release -p blaze-decode --lib pdf_text_corpus -- --ignored --nocapture`.
  The app reads it in a **helper process** by default (`pdf/text_helper.rs`: `blazeviewer.exe
  --pdf-text-helper`, in a Job Object capping its memory), where a crash ends only the helper; the
  owner chose it on 2026-12-17 for about 0.3 ms a page. It stays an A/B seam: `PB_PDF_TEXT=inprocess`
  reads in the app, `PB_PERF` prints each read's parts, `--metrics` summarizes each reader, and the
  `pdf_text_bench` example compares the two over a list of PDFs (and fails if they disagree).
- **Sharp zoom** (`vector.rs`, task #169.5): `VectorPicture` keeps an SVG or DXF parsed and draws
  any UV region of it at any size. Regions are measured against the picture as decoded at
  `base` pixels, and both backends derive their map from that size alone (SVG is stretched to its
  rounded pixel size, DXF re-centres on it), so a redraw lands exactly where magnifying would.
- **OpenSCAD** (`scad.rs`, task #171): a `.scad` design is built by the **user's installed
  OpenSCAD**, run headless with the source on stdin and OFF on stdout (`blaze_mesh::parse_off`), then
  drawn like any model. OFF because OpenSCAD's 3MF comes out truncated through a pipe; OFF keeps
  `color()` per face (and alpha, which we don't draw yet). It runs in the design's folder so
  `include`/`use` resolve: callers decode a design under its **path**
  (`blaze_app_core::engine::decode_name`), and `load_model` is the one way any caller turns a model
  item into a mesh, so the still, live view and Export share one RAM-kept build. One build at a
  time, 60 s cap, nothing written to disk. `.scad` is a supported extension only where OpenSCAD
  is found (`PB_OPENSCAD` overrides the search). A file whose top level draws nothing (a parts
  library) is **previewed**: `scad::outline` lexes just enough OpenSCAD to list its top-level
  modules, and each that runs alone (no required argument, no `children()`, not used by another
  of its modules) is built with `name();` appended, laid out by `blaze_mesh::side_by_side`; codec
  "OpenSCAD (module preview)". With nothing to preview it is `DecodeError::NothingToShow`, which
  the app shows as a note ("Nothing to Show", `FailReason::nothing_to_show`), not an error.
  Every build of a design on disk records what it read (`ScadDeps`: the design, then its
  `include`/`use`/`import()`/`surface()` files followed recursively beside the file naming them,
  stamped mtime + length before OpenSCAD runs). `blaze_app_core::scad_watch` polls those stamps off
  the event loop while the design is on screen, drops builds reading a changed file
  (`openscad_forget_builds_reading`) and rebuilds; the core then refreshes it like a saved
  rotation, the live view keeping its camera (`LiveView::keep_camera_of`). Corpus check: `PB_SCAD_CORPUS=<dir>
  PB_SCAD_OUT=<dir> cargo test --release -p blaze-decode the_corpus_builds -- --ignored --nocapture`.
- **TGA is routed by extension** (`.tga`), not content — Targa has no magic number, so
  `image::guess_format` can't sniff it; `decode_image_file` hands it an explicit format hint.

## Color management + wide-gamut + HDR (tasks.json #11) — three layers

1. **In-shader ICC CMS.** `blaze_decode::color` parses the source profile (`moxcms`) to a
   3×3 (source primaries → BT.709) + a 7-param TRC, carried on `DecodedImage::color`.
   Read per backend: JPEG APP2 (zune `icc_profile`), PNG/TIFF/WebP (`image` `icc_profile`),
   JXL `rendered_icc` (but lossy wide-gamut JXL is rendered as linear sRGB and re-encoded
   to its own space by `jxl.rs` `WideGamut`, because jxl-oxide gamut-maps XYB to sRGB
   first: task #156), and — because the Windows HEIF decoder returns **no** WIC color
   contexts — the ISOBMFF `colr` box parsed directly (`prof`/`rICC` ICC or `nclx` CICP) in
   `wic.rs`. sRGB / ~2.2-gamma-sRGB-primaries → passthrough. Fixes oversaturated P3 HEICs.
2. **fp16 scRGB render path.** `blaze-render` renders to an `Rgba16Float` scRGB-linear
   intermediate (no gamut clamp), then a present pass → the surface: SDR 8-bit gets an
   extended-Reinhard tone-map (per-image `peak`) + sRGB-encode; HDR fp16 copies straight.
3. **Wide-gamut + HDR output (pure wgpu, no native D3D12).** A DXGI **fp16 flip swapchain
   is always scRGB**, so `blaze_render::display::primary_hdr()` (DXGI `GetDesc1`) detects an
   HDR desktop and configures an `Rgba16Float` surface. HDR AVIF/HEIC (PQ/HLG) decode to
   fp16 scene-linear via WIC `128bppRGBAFloat` (`PixelFormat::Rgba16F`); brightness is baked
   in the scene pass (SDR×SDR-white-scale, HDR×1.0 absolute). P3 shows wider and HDR gets
   real headroom on a capable panel.

## Video playback (tier 2, task #79 — Windows shipped; Linux/macOS = parity work)

Filesystem videos (one cross-platform container recognition list; per-file playability is
a runtime property of the OS codecs) are **typed items** — `LibraryItemKind`, dispatched
in `decode_item` *before* any `bytes()` read; path-only, never indexed inside archives;
Live-Photo companion `.mov`s are hidden by same-stem-per-directory dedup at scan.
Poster = a **scored walk** (tasks #92/#114/#121), not "the first non-black frame": a cheap
head pass, then — only if that finds nothing genuinely good (bright AND textured) — seeks past
the intro shallow→deep, since a feature film opens on black/logo/fade. Candidates are judged on
a fixed 256 px reduction (`POSTER_JUDGE_WIDTH`) so the gate is resolution-independent and a
thumb-fit walk and a display-fit walk agree. **The policy lives once, in `poster_walk.rs`**
(task #121): a `PosterBackend` supplies only the mechanics (seek, decode, judge), and MF +
FFmpeg are on it. ⚠ **`av_poster.rs` (macOS MP4/MOV) is NOT yet** — it remains the original
first-bright-frame walk with no deep seek, so a clip that opens dark gets a black poster
(pinned by an `#[ignore]`d test in that file; #121 phase 4b closes it). Rotation/color parity
with playback is by construction; panel facts come from a ~20 ms header-only probe.

Playback = a forward-only `VideoSession` (blaze-app-core, injected-time,
fully unit-tested on fake producers) fed by a demand-driven MF reader thread (blaze-decode):
one credit = one frame over a **single merged command channel** (Stop/SeekTo can never be
deafened by backpressure), byte/frame-budgeted queue (constant memory at any clip
length), rebuffer-don't-drift, audio = a **WASAPI** backend (`ae6f412e`; the shell WinRT
`MediaPlayer` it replaced could not play legacy MJPEG-AVI, and MF cannot decode
AC-3/E-AC-3/DTS at all — hence the FFmpeg-first audio path) whose clock is the master via
~4 Hz `AudioClockSample`s. Seek recreates the reader positioned at the target (repositioning a
warm HEVC reader blocks ~1 s — spike-measured); the producer parks after EOS so `P`
replays via seek-to-0. 4K30 software decode is comfortable; 4K60 is borderline — NV12 +
in-shader YUV or hardware decode is the reserved escalation (ADR-012).

**Media Foundation traps (Windows, #146, 2026-12-18).** The Matroska source reports half the
real frame rate, and advanced video processing resamples to the output type's rate, so every
negotiation turns frame-rate conversion off (`mf_poster::keep_source_timing`,
`MF_XVP_DISABLE_FRC`; a 0/1 output rate is rejected once the processor scales). The Matroska
source also reports colour only from the `Colour` element, so `vui.rs` fills gaps from the
HEVC/H.264 SPS; AV1 in Matroska gets no colour at all yet. **HDR never meets a video
processor (#218).** The CPU one returns P010/NV12 with an empty chroma plane when it scales or
rotates; AMD's GPU one rolls off HDR highlights when it scales or rotates (the 4K card's
636/723/855 come back 593/599/599), whatever colour or luminance the output type names; and
any processor takes an untagged output as SDR. So planar HDR, GPU or software, is read
unrotated at its native size, the renderer scales it, and `mf_video_producer::turn_planar`
rotates it as each frame is published (tiled on four threads: about 5 ms a 4K frame in
release). Posters were already native and turned in code. `PB_MF_HDR_PROCESSOR=1` restores the
processor path, the stream's colour named on its output type (`mf_hw::HdrTags`), for A/B; a
tagged output at the native size inserts a processor that softens edges. `PB_MF_ADAPTER=<name>`
puts Media Foundation on a chosen GPU (the CI service on GREMLIN defaults to the AMD iGPU, the
desktop to the RTX), and `hdr_levels_hold_on_every_adapter` checks the HDR card's exact levels
on every hardware adapter, which is the regression test for #218. Every planar session proves its first frame
(`mf_video_producer::prove`: GPU refusal, wrong surface format, empty chroma), and every
negotiation names an output size, or the GPU AV1 decoder hands over its raw P010 surface.

**macOS routing (2026-07-16, macos-video-smoothness plan):** MP4/MOV → `AVPlayer`;
**everything else (MKV/WebM included) → the Session route** (FFmpeg → wgpu → Metal). The
`AVSampleBufferDisplayLayer` "sample-buffer" presenter is **parked, opt-in only**
(`PB_SAMPLE_BUFFER=1`) — it dropped ~3 frames/sec that both other routes play flawlessly;
it is kept as the on-device Dolby-Vision **reference renderer** (DoVi itself is deferred;
detection ships — a DoVi Profile-5 file on the Session route toasts an honest
colors-can't-be-shown warning and the Details panel names every DoVi profile).
`PB_TRACE=1` prints a per-2s Session dropped-frames diag (the `sb-play diag` analog).

**Windows HEVC route (2026-12-21; Dolby Vision only from 2026-12-20):** every HEVC stream
plays, posters and gives Copy/Export frames through FFmpeg, not Media Foundation
(`ffmpeg::dovi::HevcRoute`). FFmpeg's HEVC decoder ships in the app, so HEVC needs no paid Store
extension, and Dolby Vision gets Rowan's shared RPU mapping and enhancement-layer pairing
(`ffmpeg/dovi.rs`), which Media Foundation ignores. The Windows FFmpeg trim carries the HEVC
decoder and its D3D11VA hwaccel for this. A finished Details probe decides (the codec and
`ff_probe_tracks_dovi`'s summary); before it lands, `ff_hevc_header_route` reads the container
header only (0.2 ms local, 20–35 ms SMB, against 0.1–0.5 s for the stream probe). Levers:
`BLAZE_HEVC=dovi` restores Dolby Vision-only routing and `BLAZE_HEVC=mf` none (as does
`BLAZE_DOVI=0`, or an FFmpeg without the HEVC decoder). `BLAZE_MF_HIDE=HEVC` makes Media
Foundation decode as if the Store extension were missing, which is how a PC that has it tests
one that doesn't. FFmpeg posters keep no replay locator (`ff_dovi_poster_select`), so a recut
walks again; measured on six 4K HEVC films over SMB they still came in faster than or level with
Media Foundation's walk, 0.5–2.0 s against 0.9–5.9 s (`hevc_poster_timing`, an ignored test). HEVC Live Photo
motion follows the same route (`ffmpeg/live_motion.rs`, entered from `mf_video::decode_live_motion_streaming`),
in **software** with four frame threads: a D3D11VA device costs ~200 ms to create, more than a whole
clip's decode (first frame 30–44 ms against 225–269 ms on D3D11VA and 75–135 ms on MF). H.264 motion
stays on MF; the Windows FFmpeg has no H.264 decoder. Live Photo audio is still the WinRT
`MediaPlayer` (`blaze-app/src/live_audio.rs`). D3D11VA reads every 4K frame back
synchronously (~15 ms p50 at 4K, HDR10 alone), so the 5090 box decodes FEL in software slightly faster (frame threads, 14.5 ms p50); both
clear 24 fps with room. libavcodec's default is one thread: `hw::software_threads` turns on
frame threading whenever no device is attached.

**Network playback (task #133):** both playback inputs (video producer + audio
decoder — each reads the full interleaved container) get a bounded RAM-only
compressed **read-ahead ring** (`ffmpeg/readahead.rs`, engaged via
`FfInput::open_playback`; 64 MiB/ring default, `PB_READAHEAD_MB` overrides,
`0` = off — the A/B lever). `PB_VIDEO_DIAG=1` adds two per-2s windows: `demux
stall diag` (per-`packet.read` wall time — what the session feels) and `src
read diag` (true source-read latency + MB/s + window %, measured at the ring's
filler). Stream discard (`probe::discard_all_except`) is applied **only** where
the kept stream is video (producer, `VideoDemuxer`) — never in the audio
decoder, whose `-1` default-stream seek it could break; on MKV discard saves
parse work, not bytes (matroskadec reads payloads before the check).

## Known v1 limitations (deliberate)

Radiance-HDR / OpenEXR (image-crate, not WIC) still clamped to SDR; CMYK JPEG
mis-colored; multipage TIFF shows page 1 only; single-file HEIC image sequences (`msf1`, rare —
*not* Live Photos, which are a HEIC + `.mov` pair) stay a still on Windows (dav1d is
AV1-only). *Not* limits: animated GIF / APNG / WebP / AVIF and
Live Photo motion all **play** on `P` (`animation.rs`) — browsing
decodes only frame 1, by design.
LUT/CLUT & CMYK ICC profiles → sRGB passthrough (the `lcms2`-behind-a-flag
escalation). Gray ICC profiles are honoured since 2026-11-24 (their own curve, identity
matrix; a near-sRGB curve stays a passthrough). SDR-white level is a 200-nit default (real value via DisplayConfig =
TODO). ⚠ On an **HDR desktop**, GDI screen capture of the flip swapchain returns
all-white — a Windows limit, not a render bug (use the `offscreen_png` example to
verify rendering).
