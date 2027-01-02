# blaze-decode — formats, backends, color, video decode (crate-local context)

Read the [shared guide](../../AGENTS.md) for cross-platform tests, privacy and distribution.
Check `Cargo.toml`, `build.rs` and the active build script for the codecs in a particular binary.

## Stills, documents and models

- **`image` crate** (one dep, `default-features` curated) covers PNG/GIF/BMP/TIFF/
  **WebP**/TGA/QOI/ICO/PNM/HDR/EXR — chosen over the per-format crates (libwebp-sys,
  png+zlib-rs, …) for zero build risk; swap individual formats back behind the seam if
  benchmarks justify it.
- **JXL** `jxl-oxide`; **SVG** `resvg/usvg/tiny-skia` (rasterized at display res; pictures inside the file within the limits in `svg.rs`, never one it links to).
- **RAW** (`raw.rs`). Preview requests can use the largest embedded JPEG. At full quality,
  a long edge of at least `PREVIEW_FULL_MIN` (4000 px) suffices. Otherwise try a demosaic
  via `rawloader` and `imagepipe`. Keep the dedicated 256 MiB stack for deeply recursive
  decoders, including Nikon D800 NEF.
- **AVIF and HEIC stills.** Follow `libheif::route_full_heic` in builds with `heic_libheif`.
  Windows can use libheif for full SDR HEIC, with WIC handling AVIF, HDR HEIC and previews.
  Check OS codec availability for WIC separately from HEVC video. Mac uses Image I/O.
  Linux needs libheif for HEIC, including previews.
- **Animated AVIF (`avis`) on Windows** (task #76): the vcpkg **dav1d** backend behind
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
- Check `PixelFormat`, orientation, original dimensions and fit before touching shared
  finalisation. SDR stills typically use RGBA8. Preserve linear RGBA16F for HDR and
  the colour metadata on NV12/P010 video.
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
- **PDF** (task #180). `src/pdf/mod.rs` dispatches page drawing to Core Graphics on Mac,
  Windows.Data.Pdf on Windows and PDFium with `linux-pdf` on Linux. Use the shared byte buffer,
  keep documents on their owning thread and respect the pixel budget. `PAGE_DPI` governs
  rendering without a fit box. Windows uses `lopdf` for metadata and AES-256 fallback.
  Keep the original bytes for metadata. See the [PDF plan](../../.taskmaster/docs/pdf-plan.md).
- **PDF selection.** Mac uses PDFKit. Windows and Linux read text with
  [our pdftext fork](vendor/pdftext/VENDORED.md). Retain the time, memory, recursion and
  cancellation limits. The default helper in `pdf/text_helper.rs` uses pipes, a Windows Job
  Object or a Linux address-space limit, and a deadline. `PB_PDF_TEXT=inprocess` bypasses
  process isolation for comparison. Test the parser (`cargo test -p blaze-decode --lib pdf::text`)
  and the real child (`cargo test -p blaze-app --test pdf_text_helper`). Add `--features linux-pdf`
  on Linux. For parser changes run `scripts/pdf-text-fuzz.ps1` and the relevant corpus checks
  (`pdf_corpus` with `PB_PDF_CORPUS`, `pdf_text_corpus` with `PB_PDF_TEXT_LIST`, both ignored).
- **Labels** (`label.rs`, `.lbx`): our `lbx-render` lays them out as an SVG with the text as outlines, then `svg.rs` draws it.
  `ModelInfo::label` carries the size on tape and what isn't drawn right, for Details.
- **Apple PICT** (`pict.rs`, `.pict` and `.pct`, and files that begin like one): read by our `blaze-pict` on every system, also on
  the Mac, where Image I/O draws many old ones as a blank white page without an error. A picture in another format inside one
  goes through `decode_bytes_inner`. Text is drawn here, as the crate has no fonts: each run with cosmic-text, which the app has for subtitles, in the named font or one of its kind. The fonts are loaded once, when the first PICT with text comes by (about a quarter of a second, never on the window's thread). A PICT of which nothing could be drawn is `NothingToShow` with what's in it, and what's
  missing from a drawn one is `ModelInfo::pict`, for the "Not drawn" row in Details. The real files stay out of the repository: the
  ignored tests `pict::tests::real_files` here and `real_files_survive_damage` in the crate run over a folder named by
  `BLAZE_PICT_CORPUS`.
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

## Video playback

- Dispatch typed items before generic byte reads. A loose file can be opened by path.
  Archive video uses in-memory input. Keep archive work off the event loop and avoid
  extracting to disk. The scanner pairs a Live Photo with its same-stem MOV.
- `poster_walk.rs` scores candidates at a fixed reduction. Media Foundation and FFmpeg
  share the walk. The AVFoundation path in `av_poster.rs` has its own bounded first-bright
  search. Check the actual route, rotation, colour, selection and replay separately.
- In the shared `VideoSession`, a credit requests one frame. Keep the byte/frame budget,
  seek generations, cancellation and replay after EOF intact. Do not let a full queue
  block Stop or Seek. Match timestamps to the audio clock. Check playing and paused
  seeks, scrubbing, stream switches and disc joins.
- For HDR, run the [card checks](../../scripts/hdr/README.md). For audio, timing and
  seeks see [playback diagnostics](../../scripts/av-sync/README.md).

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

**Mac routing.** Follow `VideoContainer::macos_native` and `start_video_session`.
MP4, MOV, 3GP and AVI normally try AVPlayer. With `ffvideo`, MKV and WebM normally use
the FFmpeg session, which also handles classified native failures. The sample-buffer
presenter is opt-in (`PB_SAMPLE_BUFFER=1`). Session audio uses AVAudioEngine.

**Dolby Vision.** Mapping is implemented for compatible HEVC in the FFmpeg path on
Mac and Windows. See `src/ffmpeg/dovi.rs`, `blaze-color` and the
[disc plan](../../.taskmaster/docs/bluray-plan.md). Check Details for the actual
mapping and enhancement-layer result. Native Mac playback follows AVFoundation.
Linux requires a build with `ffvideo`, which the AppImage has since 0.9.1.

**Windows HEVC route.** The shipping build uses FFmpeg for HEVC playback, posters,
Copy and Export (`ffmpeg::dovi::HevcRoute`). It includes the HEVC decoder and D3D11VA
acceleration. HEVC video works without the paid Store extension. Dolby Vision uses
the shared RPU mapping and enhancement-layer pairing in `ffmpeg/dovi.rs`.
Routing uses the codec and `ff_probe_tracks_dovi` summary from Details if available.
Otherwise `ff_header_route` reads the container header only (0.2 ms local,
20–35 ms SMB, against 0.1–0.5 s for the stream probe).
`BLAZE_HEVC=dovi` restores Dolby Vision-only routing and `BLAZE_HEVC=mf` none (as does
`BLAZE_DOVI=0`, or an FFmpeg without the HEVC decoder). `BLAZE_MF_HIDE=HEVC` makes Media
Foundation decode as if the Store extension were missing, which is how a PC that has it tests
one that doesn't. FFmpeg posters keep no replay locator (`ff_dovi_poster_select`), so a recut
walks again; measured on six 4K HEVC films over SMB they still came in faster than or level with
Media Foundation's walk, 0.5–2.0 s against 0.9–5.9 s (`hevc_poster_timing`, an ignored test). Live
Photo motion plays through the shared video session and its WASAPI audio engine on Windows
by default (task #216.6, 2026-12-21), with HEVC on four software frame threads to avoid
D3D11VA startup. `BLAZE_LIVE_PHOTO=animation` restores the animation route (H.264 through
MF, WinRT audio), which stepping from the still still uses. Mac and Linux default to the
animation route. The Mac keeps automatic decoder selection. See the
[Live Photo plan](../../.taskmaster/docs/live-photo-video-route-plan.md).

**Old films on Windows** (tasks #456 and #458). Flash and RealMedia go to FFmpeg, as Media Foundation can't even open them: by what
the header says (`probe::is_old_film`), not by the name, so an MP4 called `.flv` stays with Media Foundation, and RealVideo in a Matroska file
goes to FFmpeg. The small FFmpeg has no H.264, which most `.flv` files since 2008 hold, so there `PictureDecoder` gives FFmpeg's packets to Windows' own
decoder (`ffmpeg/windows_h264.rs`). Size, pixel shape and colors then come from the stream's own header (`vui::h264_facts`), as FFmpeg would take
them from its decoder. What neither decodes ends in the sentence of `probe::why_no_decoder`, in the player and on the card. `OLD_FILMS=<folder>` with the ignored test `old_films_of_a_folder` of the shared core goes through real files.

**MPEG-1 and MPEG-2 films on Windows** in `.mpg`, `.mpeg` and `.avi` go to FFmpeg as well (`probe::is_mpeg_film`), with the decoders that are there for DVDs. Media Foundation's reader
never comes back from the first picture of some of them, and a decode thread that's stuck in it keeps the closed program alive for the five seconds of `LAST_WAIT`. Transport streams (`.ts`, `.m2ts`)
and Matroska stay with Media Foundation, and so does H.264 in an `.mpg`. Three things about these files in FFmpeg, on all systems: a program stream's header names no streams, so the
route has to look into the first packets. Its index doesn't say which packets have a whole picture, so a jump starts early (`probe::needs_seek_lead`). In an AVI the times are those of the packets, so
the first picture isn't at 0 (`frame_at::first_time`). The poster of an interlaced film is one of the two moments (`deinterlace::still`), whatever the setting for playback says. A copied frame follows the setting.

D3D11VA reads every 4K frame back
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

## Format and capture caveats

Radiance-HDR / OpenEXR (image-crate, not WIC) still clamped to SDR; CMYK JPEG
mis-colored; multipage TIFF shows page 1 only; single-file HEIC image sequences (`msf1`, rare —
*not* Live Photos, which are a HEIC + `.mov` pair) stay a still on Windows (dav1d is
AV1-only). *Not* limits: animated GIF / APNG / WebP / AVIF and
Live Photo motion all **play** on `P` (`animation.rs`) — browsing
decodes only frame 1, by design.
LUT/CLUT & CMYK ICC profiles → sRGB passthrough (the `lcms2`-behind-a-flag
escalation). Gray ICC profiles are honoured since 2026-11-24 (their own curve, identity
matrix; a near-sRGB curve stays a passthrough). Windows reads the SDR white level from
DisplayConfig with a 200-nit fallback. GDI capture on an HDR desktop can yield a white
image. Use the HDR window harness to check presentation.
