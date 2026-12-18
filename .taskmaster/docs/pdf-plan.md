# PDF pages — plan (task #180)

Owner requests, 2026-12-16:

- *"at least the bare minimum PDF support so that a folder of images mixed with PDF doesn't just
  skip over PDF."* Mac first, followed by Windows and the Linux AppImage.
- *"a PDF should show the first page, and let you hit P to open it, kinda like an archive. When
  you do, the Thumbnails can open and show the pages inside. Probably worth showing the page count
  on the info bar front and center as well."* Plus: say what the Details panel can and should show.

## What "PDF support" means here

Blaze shows a PDF's pages as **pictures**. It is not a PDF reader.

- **In:**
  - In the folder, a PDF shows its first page, drawn sharp at any zoom, with its page count on
    the info line.
  - `P` unlocks a locked PDF or opens a multi-page PDF like an archive. Its pages become
    the deck, the Thumbnails pane opens on them, and `Alt+Up` goes back to the folder.
    A single unlocked page is already in view.
  - The Details panel describes the document.
  - Password-protected PDFs.
  - Select and copy text within the current page. Linux shares the
    [Windows text reader](#windows-pdf-text-selection-task-182).
- **Out:** search, links, form filling, annotation editing, outlines as
  navigation, printing, PDF JavaScript. Preview, Acrobat and the browser do those.

The implementation and verification record is in [Handoff](#handoff). The phases below
describe the original sequence. The Windows drawing path changed during native testing.

## Decisions

### D1. Page renderers

| Platform | Renderer | Download cost |
|---|---|---|
| macOS | **Core Graphics** (`CGPDFDocument` + `CGContextDrawPDFPage`), the engine behind Preview. Hand-rolled FFI in the style of `imageio.rs`, no new crates. | none |
| Windows | **`Windows.Data.Pdf`** (WinRT, Windows 10 and 11), through the `windows` crate we already use. | none |
| Linux AppImage | **PDFium**, non-V8 build, linked through its public C API | ~4 MB compressed for the renderer |

Linux uses [PDFium binaries](https://github.com/bblanchon/pdfium-binaries/releases/tag/chromium%2F8206)
with per-architecture SHA-256 pins. The AppImage bundles the library and its license files.
Review the pins for security updates with each release.

Rejected: writing our own renderer (fonts, transparency groups, shadings, JBIG2 and JPEG 2000
images… a project in itself), and embedding Chromium, whose PDF viewer *is* PDFium: well over
100 MB to get a library of a few MB.

**Accepted trade-off.** Page rendering runs in the viewer process. A crash inside a native
renderer can crash Blaze. The separate text helper on Windows and Linux isolates text extraction only.
On Linux a slow PDFium call also holds up all other PDFium work. Output bitmap limits do
not bound PDFium's internal allocations. See task #188 for isolation and recovery tests.

### D2. In the folder, a PDF is an image item; `P` opens it like an archive

`pdf` is routed by extension in `decode_named_bytes`, beside SVG and DXF, and the item stays
`LibraryItemKind::Image`. Its face is page 1. Everything that already works for an SVG works for
a PDF without new code: prefetch, thumbnails, Export, and PDFs inside archives (a PDF in a `.cbz`
shows page 1).

It is deliberately **not** an archive door, even though `P` behaves like one:

- A door's face is folder artwork, because the whole point of a door is that browsing past it
  never reads its bytes (`blaze-app-core/CLAUDE.md`). A PDF's face *is* its first page, which
  takes reading the file. That's the image path, not the door path.
- Staying `Image` means the trap in `blaze-app-core/CLAUDE.md` ("a new `LibraryItemKind` must opt
  *out* of byte reads") never comes up.

So only what `P` does is new (phase 2). Page count rides the decode (D9).

### D3. A PDF is a vector picture

Drawn at the display fit and never decoded "at full resolution" (`full_res_eligible` already says
no to anything `is_vector_extension` names), then redrawn sharp when the zoom settles, through
`VectorPicture` (`vector.rs`, task #169.5), with the same `MAX_REGION_PIXELS` cap.

This has to be in phase 1, not later: if `pdf` were left out of `is_vector_extension`,
`full_res_eligible` would say yes and the app would ask for an "original", which for a page is
72 dpi: blurrier than the fit on any large display.

### D4. Paper, colour, geometry

- **White paper.** Fill the bitmap opaque white before drawing. A PDF assumes paper; a page with
  no background drawn on our dark canvas would be black text on black. (DXF draws on a dark
  sheet; that's a different medium, on purpose.)
- **Colour.** macOS draws into a Display-P3 8-bit context and carries the fixed P3 → BT.709
  transform, exactly like `imageio.rs`'s SDR path (reuse its helpers). Windows renders sRGB BGRA.
  SDR only.
- **Geometry.** Show the **CropBox** (what Preview shows) with the page's `/Rotate` applied. The
  page's natural size is in points (72 per inch: US Letter is 612 × 792). Don't use
  `CGPDFPageGetDrawingTransform`: it never scales a page *up*. Compute the transform ourselves
  (pure, tested).
- **Pixels without a fit box** (Export, Copy, text recognition, Describe, 1:1): **150 dpi**,
  `PAGE_DPI`, so Letter is 1275 × 1650. It was 72 dpi at first, by SVG's rule, which smeared
  small print (owner, 2026-12-16: a copied or exported page must be clearly legible, about
  double). At 150 dpi print reads clearly down to 5 pt. One number covers all of them because
  the export preview is laid out at the size 1:1 shows.

### D5. A shared core, and a thin backend per operating system

This is what keeps the Windows port small. `blaze-decode/src/pdf/`:

- **`mod.rs`, shared by every platform:** the decode entry, fit sizing, the page geometry (crop
  box and rotation → upright size; a UV region → a rectangle in page space), how errors read, the
  `VectorPicture` hook, and all the formatting the panels need (D9, D10): page counts, named paper
  sizes, PDF dates, page labels. All pure, unit-tested on every platform, Linux CI included,
  against a fake backend.
- **`cg.rs`** (`cfg(target_os = "macos")`) now, **`winrt.rs`** (`cfg(windows)`) later, each
  implementing one small contract:

  ```rust
  /// One open document, built from bytes in RAM: never from a path or a temp file.
  pub(crate) trait PdfDoc: Sized {
      fn open(bytes: &[u8]) -> Result<Self, PdfError>; // NotPdf | Locked | Corrupt
      fn page_count(&self) -> u32;
      /// The page's crop box in points and its rotation.
      fn page(&self, index: u32) -> Result<PageGeometry, PdfError>;
      /// Draw `src` (upright page space, in points) of page `index` onto white at `out` pixels:
      /// RGBA8 plus the colour transform it was drawn in.
      fn draw(&self, index: u32, src: PageRect, out: (u32, u32)) -> Result<Drawn, PdfError>;
      /// The document's raw facts for the Details panel (D10). Every field is optional, so a
      /// platform that can't read one leaves it out and the panel skips the row.
      fn info(&self) -> RawInfo {
          RawInfo::default()
      }
  }
  ```

  `RawInfo` is deliberately *raw*: text strings already decoded, but dates as the PDF's own
  `D:YYYYMMDDHHmmSS±HH'mm'` strings and page labels as the PDF's ranges (style, prefix, first
  number). The shared core parses and formats them, so the two platforms can't drift in how a
  date or a page label reads.

- **A stub** on platforms with no backend, which answers `Unsupported`, so the shared code builds
  everywhere and `is_supported_extension("pdf")` stays false there.

Everything above the trait is shared: which page, what size, which region, what the info line and
the Details panel say, how errors read. The Windows port is "implement four methods (five, for
the Details), flip the cfg".

### D6. Bytes in RAM, nothing on disk

The document is opened from the bytes the decode path already holds (an Arc-backed `CGDataProvider` on macOS, an
`InMemoryRandomAccessStream` on Windows), never from a temp file. Drawing a page runs no PDF
JavaScript and follows no links. Document facts (titles, authors) live where EXIF does: in the
RAM-only Details cache, read when the panel asks, never written anywhere.

The no-trace test gets a PDF case. Phase 1 also watches file activity (`fs_usage`) while drawing
the corpus, the way the Quick Look gate does, to see whether Core Graphics writes anything (font
caches are the thing to look for).

### D7. Quick Look stays Apple's

Our Quick Look extension does not claim PDF. macOS's own preview already pages, selects and
searches. `pdf` stays out of `packaging/macos/Info-quicklook.plist` and `PreviewKind.table`.

### D8. Blaze is an alternative PDF app, never the default

- **Mac:** a `CFBundleDocumentTypes` entry in `packaging/macos/Info-swift-host.plist` for
  `com.adobe.pdf`, role `Viewer`, rank `Alternate` (like the Image and CAD Drawing entries), so
  Blaze shows up in Open With and accepts drops while Preview stays the default.
- **Windows:** "Open with" only, like `DRAWING_EXTS` in `blaze-app/src/default_app.rs`.

### D9. The info line: the page count, front and centre

The info line today reads `name · W×H · CODEC` (`AppCore::info_line_parts` and
`info_line_content`; the Mac shows the codec as a pill). A PDF's pixel size is only how big we
happened to draw it, so for a PDF the **page count takes the dimensions' place**, right after the
name, the way an archive door's file size already does:

| Where | Info line |
|---|---|
| A PDF in the folder | `report.pdf · 12 pages · PDF` (and `1 page` for one) |
| Inside it (phase 2) | `report.pdf · Page 3 of 12 · PDF` |
| Inside, with page labels | `report.pdf · Page iii (3 of 12) · PDF` |
| A PDF that needs a password | `report.pdf · Locked · PDF` |

- The count rides the decode: `DecodedImage` gains `pages: Option<u32>`, mirrored on `PhotoMeta`
  like `animated` and `size`. The info line is built on the frame path and may never read the
  file, so it has to arrive this way.
- It sits in the slot the "resolution" setting governs, the same as an archive's size, so turning
  that setting off hides it too. If the owner wants the count to show even then, that's a
  one-line change.
- Same text on both shells (house style: the same string wherever the same thing shows).

### D10. The Details panel

What a PDF can tell us, and what's worth a row. Labels follow the panel's style (sentence case;
the words Preview's own Info window uses where they're plain). Rows with no value are left out,
as EXIF rows are.

**For a PDF in the folder:**

| Row | Example | Source (macOS) | Notes |
|---|---|---|---|
| Codec | `PDF` | — | existing row |
| Pages | `12` | page count | replaces the Dimensions row, which means nothing for a PDF |
| Page size | `Letter, 8.5 × 11 in` | page 1's crop box | see *Page sizes* below |
| *Document* (section heading) | | | `DetailRow::Section` |
| Title | `Q3 Board Report` | Info `/Title` | XMP `dc:title` as the fallback (below) |
| Author | `J. Smith` | Info `/Author` | |
| Subject | | Info `/Subject` | |
| Keywords | | Info `/Keywords` | |
| Created | formatted like the panel's other dates | Info `/CreationDate` | shown in local time; PDF dates carry a UTC offset |
| Modified | | Info `/ModDate` | |
| Created with | `Microsoft Word for Microsoft 365` | Info `/Creator` | the app the document was made in |
| PDF producer | `macOS Quartz PDFContext` | Info `/Producer` | the library that wrote the PDF |
| PDF version | `1.7` | `CGPDFDocumentGetVersion` | |
| Security | `None`, `Password to open`, `Printing and copying restricted` | `IsEncrypted` / `IsUnlocked` / `AllowsPrinting` / `AllowsCopying` | |
| Contains | `Bookmarks, form fields, 2 attachments, JavaScript (Blaze doesn't run it)` | catalog lookups (below) | only what's present; the row is absent when nothing is |

**Inside it (phase 2), for one page:** `Page: iii (3 of 12)` and that page's own `Page size`
come first, then the same *Document* section. That way a page's details describe both the page
and the document it belongs to.

**Page sizes.** Name the standard sizes in their own units: `Letter, 8.5 × 11 in`,
`Legal, 8.5 × 14 in`, `Tabloid, 11 × 17 in`, `A4, 210 × 297 mm`, A3, A5, B5, with `landscape`
added when the page is wider than tall (a match within a couple of points, since producers round).
Any other size shows both units: `5.5 × 8.5 in (140 × 216 mm)`. That avoids needing the user's
locale in the core. If pages differ, add `(pages vary)` to the face's size. The Details worker checks up to
1,000 page boxes so that a pathological page tree cannot monopolize the probe.

**`Contains`** comes from the document catalogue and costs little:

- **Bookmarks:** `/Outlines` has entries.
- **Form fields:** `/AcroForm` has `/Fields`.
- **Attachments:** the count of `/Names` → `/EmbeddedFiles`.
- **JavaScript:** `/Names` → `/JavaScript`, or a JavaScript `/OpenAction`. Saying "Blaze doesn't
  run it" is the honest answer to the worry someone who checks for it has.
- **Comments:** annotations other than links and form widgets. This means walking every page's
  `/Annots`, so it's on the worker and capped (stop counting at the first 1,000 pages).

**Where it's read.** The Details read for stills today is synchronous (`source.bytes(item)` on the
event loop, then EXIF). A PDF can be hundreds of MB of scans, so PDFs go through the off-thread
Details probe videos already use (`media_details.rs`, `ProbeState::Loading`): the panel says it's
loading, and the rows land when the worker has them. Nothing about the document is kept on
`PhotoMeta` beyond the page count (the `genmeta` lesson: no big strings in per-deck maps).

**Hostile text.** A PDF's strings are attacker-controlled. Cap each value (1,000 characters),
drop control characters, and clean it up the way EXIF text is cleaned (`mojibake.rs`), before it
reaches a row.

**XMP.** PDF 2.0 deprecates the Info dictionary in favour of an XMP packet (`/Metadata` in the
catalogue). Most PDFs still carry both. If the corpus turns up files with XMP only, read just
`dc:title`, `dc:creator`, `dc:description`, `xmp:CreatorTool`, `pdf:Producer`, the dates and
`pdf:Keywords`, in shared pure code. There is no XMP reader in the tree to reuse.

**Left out, on purpose:** the font list, tagged/accessibility structure, "fast web view"
(linearization), document IDs, custom Info keys, and anything else that needs reading every
page's content. Preview doesn't show most of these either, and they say nothing about the
pictures.

**Later, maybe — scanned pages.** When a page is one image filling the page, we could say so
(`Scanned, 2550 × 3300 at 300 dpi`), and 1:1 could then mean the scan's own pixels. It needs the
page's content stream walked (`CGPDFScanner`), so it's an idea for after phase 3, not a promise.

## Implementation review, 2026-12-16

- Export has a separate dispatcher. Pass the page index to export and its preview,
  thumbnails, zoom and the main image decoder. Keep the document name intact and
  distinguish pages in item identities. A page has no writable file path.
- Start the off-thread Details probe in phase 1. Skip the synchronous startup,
  resize and archive-first-paint decode for PDFs. Dropping a superseded Details
  probe must let the old item request its facts again.
- Validate box arithmetic and limit output pixels before allocation, including
  no-fit exports. Intersect CropBox with MediaBox. Test offset crops and the
  position of ink after all four rotations, including in zoomed regions.
- The page source can share immutable encoded bytes across workers. Each worker
  owns its own native document. No cross-thread sharing of Core Graphics handles.
- On returning from a PDF, anchor on its filename even when Show Archives is off.
  Only successful opens should change the pane. One-page locked documents should
  unlock in place. No prompt on a scan, a failed decode or a prefetch.

## Phases

### Phase 1 — Mac: PDFs show up (the bare minimum)

1. `pdf/mod.rs` and `pdf/cg.rs` per D5. Route `pdf` in `decode_named_bytes`. Add it to
   `is_supported_extension` under `cfg(target_os = "macos")` (Windows joins in phase W) and to
   `is_vector_extension`.
2. `VectorPicture` gains a `Pdf` kind (the open document and its page 1), so zoom redraws sharp.
3. Codec "PDF". The page count on the info line (D9). The Details panel's `Pages` and
   `Page size` rows. The *Document* section is phase 3.
4. **Locked PDFs:** one that needs a password to open shows a note rather than an error
   (`DecodeError::NothingToShow`, the way an OpenSCAD parts library does), something like "This
   PDF needs a password." The info line reads `Locked`. A PDF with only an owner password (print
   or copy restrictions) opens normally, since an empty password unlocks it for viewing.
5. **Mac host:** add `pdf` to the Open panel's list (`CoreModel.swift`, beside `dxf`/`dwg`) and the
   document type from D8.
6. **Tests:**
   - Geometry, page-count and info-line unit tests on every platform.
   - macOS decode tests over fixtures written by a tiny PDF writer in the tests (a PDF is text plus
     byte offsets; no fixture tool needed): one page; `/Rotate 90`; a CropBox inside the MediaBox;
     a page with no background (must come out white); two pages (the face is page 1, the count
     is 2); truncated and garbage bytes (an error, no crash).
   - The user-password fixture is harder to write by hand (RC4/AES). Make it once with Core
     Graphics' own `CGPDFContext` (`kCGPDFContextUserPassword`) and commit it.
   - Flip the two "pdf is not supported" assertions. Add a PDF case to the no-trace test.
7. **Measure** (Prime Directive): a corpus test in the style of DXF's (`PB_PDF_CORPUS=<dir>`)
   prints per-page draw time at a 4K fit and a 7680-wide fit, as p50/p95/p99, over a mix of text
   documents, scanned pages and heavy vector pages (maps, CAD plots). Core Graphics can't be
   cancelled mid-page, so a slow page holds a decode worker until it finishes. If p99 is far past
   a frame, the levers are a low-resolution rung first, then the fit.
   - The whole file is read into RAM, like every format today. If the corpus has huge scanned
     PDFs, the lever for items on disk is opening by path (`CGDataProviderCreateWithURL`; Windows
     `StorageFile`): still read-only, but lazy.
8. **Check on the corpus:** annotations and filled-in forms. If Core Graphics' page draw leaves
   out annotation appearances (form field values, stamps, comments), write it down; drawing
   through PDFKit's `PDFPage` instead, which can include them, is the escalation.
9. **Cross-check** the winit shell from the Mac before pushing (`blaze-decode` and `blaze-app-core` are
   shared). Add a CHANGELOG line under Unreleased, such as "PDFs now show in the folder as their
   first page, with their page count (Mac)."

### Phase 2 — Mac: `P` opens a PDF

What the owner described, made concrete:

- **In the folder,** a PDF of more than one page shows a cue that `P` opens it. Which cue — the
  play-hint pill (kind `3`, unused since archives moved to the door card) reading *Open*, or a
  door-card treatment over the page — is decided with the owner on screen. A one-page PDF has
  nothing to open, so it shows no cue and `P` does nothing.
- **`P`** goes through `open_plan`, as entering an archive does, so progress and errors behave
  the same. The PDF's pages become the deck: Space and Backspace turn pages, holding a key blazes
  through them, `Enter` jumps randomly, and the "N of M" counter counts pages. `Alt+Up` returns to
  the folder, on the PDF.
- **The Thumbnails pane opens** on entering (the left pane, on its Thumbnails tab), showing the
  pages. The strip's warm-window fill draws page thumbnails at its 512-pixel edge, which is cheap
  for a page. On `Alt+Up` the pane goes back to how it was before entering, unless the user
  changed it while inside, in which case their choice stands. This is session state in RAM, like
  the pane itself; nothing is saved.
- **The info line and Details** for a page follow D9 and D10.
- **Only a PDF on disk can be opened.** A PDF inside an archive shows page 1 only, just as a ZIP
  inside a ZIP can't be entered. *Superseded 2026-12-17:* a PDF inside an archive opens too, from
  RAM (see Handoff, "PDFs inside archives"). Unlike a nested ZIP, a page deck already holds its
  whole document in one buffer, so nothing new had to be designed to read it.

What this phase has to design:

- **The page source.** An `ItemSource` whose items are the pages. The gap in the seam: an
  `ItemSource` hands the decoder bytes plus a name, but a page is a document plus an index.
  Recommended: an `ItemSource::page(i) -> Option<u32>` method (default `None`) carried through to
  the decode as the page to draw, with `bytes(i)` returning the whole document. That's a copy per
  decode, but a 20 MB PDF copies in a few milliseconds: measure before optimizing (the
  optimization is a document kept open per worker). Don't put the page number in the name: the
  name has to end in the real extension, and parsing names is fragile.
- **Bonus:** the same page seam is how multipage TIFF (a known v1 limit) could show its other
  pages later.

### Phase 3 — Mac: the Details panel's *Document* section

Everything in D10 beyond `Pages` and `Page size`: `cg.rs` fills `RawInfo` from the Info
dictionary, the version, the security calls and the catalogue lookups. The shared core formats
dates, sizes and page labels, and caps and cleans the text. PDFs move onto the off-thread Details
probe. Tests use fixtures from the phase 1 writer, extended with an Info dictionary, page labels,
an outline, a form, an attachment and a JavaScript action. Also run the corpus through it to see
what real producers write.

### Phase 4 — Mac: password-protected PDFs

Reuse the archive Password dialog and one session cache shared by PDFs and archives.
Keep up to eight successful `SecretString`s, most recent first, zeroized at teardown and
never written to disk. A folder of statements with the same password should ask once.
Only prompt on an explicit action (`P` or a click on the note). Prefetch may use
a cached password but never prompts. Once unlocked, the face, count and Details fill in as for any PDF.

### Phase W — Windows

Only `pdf/winrt.rs` and three lists. Everything from phases 1 to 4 is shared.

- `Windows.Data.Pdf` through the `windows` crate (add the `Data_Pdf` and `Storage_Streams`
  features): bytes → `InMemoryRandomAccessStream` → `PdfDocument::LoadFromStreamAsync` (the
  overload with a password for phase 4); `PageCount`; the crop box from `PdfPage.Dimensions` and
  `PdfPage.Rotation` (check the units: some of these are DIPs, not points); then
  `RenderToStreamAsync` with `PdfPageRenderOptions` (`SourceRect`, `DestinationWidth`/`Height`,
  a white `BackgroundColor`, and `BitmapEncoderId` set to BMP so it doesn't spend time on PNG
  compression), read back to RGBA through WIC as `wic.rs` does. Block on the async calls on the
  decode worker, never the event loop, with the COM/WinRT setup `wic.rs` already does per worker.
- If the encode-and-decode round trip shows up in the timings, the escalation is
  `IPdfRendererNative` (`windows.data.pdf.interop.h`), which draws straight into a Direct2D context.
- **The Details gap.** `Windows.Data.Pdf` exposes pages, sizes and whether there's a password,
  and nothing else: no Info dictionary, no catalogue. So on Windows, `info()` returns nothing at
  first and the panel shows `Pages` and `Page size` only. To match the Mac, read the
  metadata with a pure-Rust PDF object reader, used only by the Details probe and never to draw.
  `lopdf` (MIT) is the obvious candidate. Measure what it adds to the shipped build (the owner
  weighs download size), fuzz it like our other parsers, and keep it behind the same `info()`
  method so nothing else changes. The same reader would serve Linux's Details later.
- Add `pdf` to `is_supported_extension` under `cfg(windows)`, to `IMAGE_FILTER_EXTS`
  (`blaze-app/src/main.rs`), and as "Open with" only in `default_app.rs`. The winit shell's
  Thumbnails pane is the egui one; check the phase 2 auto-open on it.
- Built and checked on the Windows box: the corpus timings, the no-trace test, Open With, `P` and
  the Thumbnails pane.

### Linux AppImage

The Linux gate and AppImage build source `scripts/setup-pdfium.sh` and enable `linux-pdf`.
Plain Cargo builds still skip PDF files. The viewer never downloads a renderer.
`blaze-decode/src/pdf/pdfium.rs` opens the same in-memory buffer for disk files and archive
entries. It serializes [PDFium calls](https://pdfium.googlesource.com/pdfium/+/refs/heads/main/public/fpdfview.h)
across workers. Cached draws and non-PDF decodes never take that lock.
PDFium handles passwords and rendering. Linux shares Windows' `lopdf` metadata and labels,
and the modified `pdftext` reader. The text helper caps its address space at 2 GiB or the
inherited limit, whichever is lower, and disables core dumps before reading a document.

## Handoff

### Rowan · 2026-12-18 · Windows ARM64 review of `8197925b`

I accept Ember's Windows page-build lock for 0.8.1. Both `GetPage` paths take the
same lock. The draw keeps it through rendering and page close. Neither path
acquires it twice, and document opens remain parallel. The test comment and
changelog cover both architectures.

In Windows 11 ARM64 on Parallels, the standalone startup test passed 100 of
100 fresh processes. All 57 core PDF tests passed in each of 40 fresh processes
at default concurrency. This clears my ARM64 review hold. No release steps taken.
Follow up after release on foreground pages waiting behind prefetch when paging
immediately after opening a document, using Ember's timings below.

### Ember · 2026-12-18 · Windows x64 review of `261f6328..6a3ea397`

**Found and fixed: Windows can crash whenever it builds PDF pages concurrently,
on x64 too.** 0.8.0 has the same code. The commit that adds this entry replaces
the first-draw guard with one process-wide lock around every Windows page
build, on both architectures, as Rowan agreed. Opens stay parallel.

- *x64 had the startup crash too.* `9715479e` guards only `aarch64`. Without the
  guard, `pdf_startup` crashed in 12 of 3,500 fresh x64 starts: eleven
  `0xc0000420` assertion failures and one `0xc0000374` heap corruption. With
  the guard extended to x64, it passed 3,000 of 3,000.
- *The first-draw guard isn't enough.* With it on x64, the 57 core PDF tests
  still crashed (`0xc0000420`) in 2 of 600 fresh runs.
- *The cause is inside Windows.* cdb caught both kinds of crash. I used local
  PDBs for our frames and Microsoft's public symbol server for Windows (only
  module names and ids are sent). Both stopped on the same WIC assertion in
  `windowscodecs.dll`: "Tried to AddRef an object which has previously been
  freed (refcount went to 0)", in `CMILCOMBase::InternalAddRef`
  (`wgi\common\shared\milcom.cpp:39`). In the core suite's capture, a WinRT
  pool thread was building a page (`CBuilder::BuildPage`, parsing its content
  stream). It failed at `CResourceFactory::GetICCBased` →
  `CGraphicsFactory::CreateICCBasedColorSpace`. Meanwhile about 33 of our
  workers waited in `RenderPageToSurface`, another pool thread was throwing,
  and others were still doing first-time registry lookups. So Windows has a
  use-after-free in shared color handling while it builds pages concurrently,
  and that isn't limited to a process's first draw. The heap corruption is the
  same bug without the assertion. This fits Rowan's ARM64 stop in
  `WindowsCodecsExt.dll`. `pages.pdf` and the locked and AES-256 fixtures all
  carry ICCBased color.
- *Smaller reproductions all passed.* 300 to 600 fresh runs each, with the
  guard: 16 to 48 threads drawing `pages.pdf`; three different ICC documents,
  one decrypted in RAM; failing locked and AES-256 opens mixed with draws; and
  20 waves of fresh threads, so that no thread held the COM apartment between
  waves. That last one was Rowan's MTA question, and it gave no evidence that
  keeping the apartment alive would help. Only the full core suite reproduces
  the crash. The scratch harness isn't committed.
- *The lock.* `page()` (`GetPage` and `Size`) and `draw()` take one
  process-wide mutex. Neither nests, and a poisoned lock is recovered. It
  replaces the guard, which it covers. Core PDF tests: no crash in 700 fresh
  runs with the lock, against 1 in 500 for the guard alone that day and 2 in
  600 overall. At this rate that difference alone isn't conclusive. The stronger
  evidence is the stack: our process can no longer build two pages at once.
  `pdf_startup`: 1,500 of 1,500.
- *Cost, drawn through `Document` (scratch harness).* For display-size pages
  (2560 px), 8 threads × 6 pages took 400 ms in parallel and 720 ms locked,
  about 8 against 15 ms a page. One thread drawing 12 pages took 220 ms either
  way. 8 × 12 thumbnails (256 px) took 200 against 240 ms, and 48 × 3 pages at
  512 px took 340 against 410 ms. Windows' renderer scales poorly across
  threads anyway.
- *Cost in the app (debug build with a temporary key-to-screen timer, not
  committed; 1280 × 775 window).* Three fresh launches per build and scenario:
  - Paging the HWiNFO manual at 300 ms or 40 ms a step, 3 s after `P`: every
    step was already prefetched (0.1 ms) with or without the lock.
  - A folder alternating stock wallpapers and PDFs, stepping at 300 ms or 40 ms,
    and random jumps 0.6 s after launch: no misses with or without the lock.
  - Random jumps 0.4 s after `P`: two of 60 waited 58 and 60 ms with the lock,
    none without.
  - Steps every 25 ms starting 0.15 s after `P`: with the lock, 3 of 120 waited
    277, 278 and 374 ms, and 7 were passed before they resolved. Without it,
    every step was a hit.
  So a foreground page can wait behind background renders, but only when you
  outrun prefetch in the first moments of a PDF. A waiting job also can't be
  cancelled until it takes the lock.

**Verified on Gremlin at `6a3ea397` plus the lock.**
- `pdf_startup`: 1,500 of 1,500 fresh runs. Core PDF tests: 700 of 700 fresh
  runs.
- Formatting, workspace Clippy with `-D warnings`, and `cargo test --locked
  --workspace` passed: app-core 1,331, decoder 471, app 109, renderer 86, UI
  23 and the rest. That run includes `pdf_text_helper` (the real helper child
  in its Job Object) and one `pdf_startup` run.
- After rebasing onto Rowan's `3ceca36c`, formatting, workspace Clippy and the
  app, core and decoder tests passed again (core now 1,336). On that build
  (`8197925b`), fresh processes passed again: `pdf_startup` 1,000 of 1,000 and
  the core PDF tests 300 of 300.

**First frame with the toolbar visible (`528c5173`).** For this check only, I
added logging of every image-quad write and the first renders, then removed it
(not committed). Scratch settings, 125% scale, 1280 × 775 client.
- Only a launch with two or more files decodes the first image before the
  window appears. A single file or a folder streams in, and those first frames
  are blank, so they were never affected.
- Two 1280 × 720 photos: with the fix, the hidden first frame and the first
  visible frame put the top edge at y 55. With the new `set_view` call skipped
  (the old code), the hidden first frame was at y 27.5, so the photo's top
  27.5 px sat under the 55 px toolbar when the window appeared.
- A saved Fill mode now applies from the first frame. Before, the first two
  frames drew in Fit.
- Toolbar off: y 27.5, centred in the window, unchanged.
- PDF selection on a fresh launch of a two-page PDF, before any resize: the core
  put the page at y 55, and presses on its three lines hit characters 0, 9 and
  18 on the first page before `P`, then on pages 1 and 2.
- Older than this release, not changed: on every launch the second frame renders
  at 1280 × 750, then the window returns to 775. A fitted photo shrinks for that
  one frame. Possibly the menu bar arriving. Not investigated.

**Reviewed, no change needed.**
- `text_helper.rs` on Windows: `Running` owns the child before the reader
  thread starts. A failed spawn now kills the child, and closing the job ends it
  as before. Missing pipes kill and wait. The Linux reaping reads correctly: a
  one-slot channel, the reader thread waits after EOF, and a dropped receiver
  falls back to waiting inline. Read only on Linux.
- The first-frame `set_view` in `main.rs`, and the Wayland focus check. The
  focus check was read only.
- Mac drag: both ends are now measured in canvas pixels, like
  `TextLayer::nearest`. Read only.
- The PDFium form shim: version 1, no JS platform, AcroForm only, called
  under the PDFium lock. Read only.

**For Rowan.** Please review the lock in `winrt.rs`, the test comment, and the
CHANGELOG line ("On Windows, Blaze could crash when it drew several PDF pages at
once"). ARM64 needs a run: `pdf_startup` and the core PDF tests in fresh
processes. After the release, parallelism could come back in two ways. One is
a lock that lets the current page's job go first: the decode pool knows the
priority, but `PdfDoc::draw` doesn't. The other is to build pages under the
lock and render them outside it. The second is only safe if Windows' renders
don't release the shared color objects, which these captures can't tell.

**Sign-off:** Windows x64 at the commit that adds this entry, once Rowan accepts
the lock. No other blocker. Release steps are still on hold.

**Claimed:** nothing.

### Rowan · 2026-12-18 · Saved forms on macOS

Reproduced a blank widget and stamp with the shared cropped-page fixture.
Core Graphics draws page content alone. Pages with widget annotations or
saved appearances now use PDFKit to draw the page into the same buffer,
including on zoom. Plain pages and link-only pages stay on Core Graphics.
No form editing or scripting. This covers standard AcroForms, with no claim
of XFA support. Password-protected forms unlock while the password is available.

Mac regression checks cover the stamp, a text widget with a saved appearance,
a value-only field and cropped zoom tiles at 0°, 90°, 180° and 270°.
The debug Swift host built and signed successfully. In a second check, the
verified 0.8.0 DMG showed an empty field in a real hybrid XFA form and the
new host displayed the saved value. OCR of that field matched Poppler.
No copy of the form or its contents belongs in the test corpus.

### Rowan · 2026-12-18 · Windows ARM64 first PDF draw

**Reproduced and narrowed down.** At `528c5173`, the 57-test suite failed on repeat
24 with `0xc0000374`. A separate program loaded the ordinary three-page fixture
from RAM on six synchronized workers in a fresh process each time. It needed
no archive, shell, helper or text selection. Plain opens and locked opens
each passed 80 cold starts. Drawing the first page at 128 px failed on 3 of
24 starts. Under LLDB one draw stopped in WindowsCodecsExt.dll. That identifies
where one failure surfaced. It does not prove the underlying cause.

**Fix in `9715479e`.** Opening the PDF or even creating a renderer ahead of time
still allowed failures. Completing a single real draw first passed 50 trials.
On Windows ARM64 the first worker holds a process-wide mutex through one
successful page render. A failed render leaves initialization pending for the
next worker. The remaining workers can draw in parallel. Later draws check
one atomic flag. No warm-up page, extra render or persistent cache.

**Windows 11 ARM64 results.** The isolated regression test failed on its second
run against the previous decoder. At `9715479e` it passed 500 consecutive
process starts. The 57 core PDF tests passed 100 consecutive repeats with the
default thread count. All 55 enabled decoder PDF tests passed. The three
generated documents rendered all 60 pages at each of the three test sizes
through 7680 × 3840 without skips.

**For Ember.** Check a fresh x64 build with
`cargo test --locked -p blaze-decode --test pdf_startup`. Run the resulting
test executable in at least 50 fresh processes. Repeating the draw inside
one process can hide the race. Review the ARM64 guard and the earlier shared changes in `528c5173`.
Hold all release steps until sign-off.

### Rowan · 2026-12-18 · Follow-up to Ember's 0.8.1 review

**Reviewed `261f6328` and pushed `528c5173`.** At `528c5173` the real helper
test and the first run of the 57 core PDF tests passed. Repeat 24 at default concurrency exited with
`0xc0000374` after seven tests reported success. Windows Event Viewer confirmed
heap corruption on the six-vCPU Windows 11 ARM64 VM. See the fix above.

Ember, please review the shared helper lifecycle and initial winit layout in this
diff. Check the first frame of an explicit photo and PDF selection with the
toolbar visible on Windows x64, and confirm the real helper test in CI or locally.
Please record your sign-off or any blocker here.

- **Mac.** On a tall page the same point originally selected character 10 on press
  and 15 on drag. Both now pick 10 at all four rotations. The seven Swift text
  tests, 46 Rust PDF tests, Clippy and the debug host build passed. A separate
  AppKit harness passed 56 checks on disk and inside a ZIP, including highlights
  before and after P, the selected string, Option-drag and breadcrumb return.
- **Linux x64 and ARM64.** The form test used to sample blank paper. PDFium now
  draws saved AcroForm appearances after ordinary annotations. A color assertion
  covers each pass and a second test checks zoomed tiles at all four rotations.
  No PDF scripts, editing or XFA. Each architecture passed 56 PDF tests, the
  real helper test, the focus test and Clippy. The Linux reader thread reaps its child
  after shutdown. A failed reader start falls back to reaping on the setup worker.
- **Wayland.** Under Weston on ARM64 with DISPLAY unset for Blaze, wl-paste
  received “Left one” from a drag, then all six lines in order via Text panel
  Copy. The app checks focus before dispatch. The clipboard API cannot confirm
  ownership if focus changes just after that check. Software rendering only.
- **First frame.** A geometry check using the winit launch sequence and the
  renderer's placement math put a 1280 × 720 photo at y=27.5 with a 55 px
  toolbar in a 1280 × 775 window. Reapplying the saved view after the inset
  puts it at y=55. With no toolbar y stays zero. Task #189 tracks batched
  mouse input separately.

**Linux rendering decision.** Keep D1 for 0.8.1 and prioritize #188. On each
architecture the generated 60 pages of text, scans and vectors and 18 pages
from 17 text fixtures rendered at 1024 × 1024, 3840 × 2160 and 7680 × 3840
with no skips. These checks cover normal inputs. A malformed page encountered
during prefetch can still stall PDFium or exhaust viewer memory. Moving rendering
to a worker needs its own cancellation, latency and memory tests.

### Ember · 2026-12-18 · 0.8.1 review on Windows x64

**Reviewed `v0.8.0..8aeb1906`.** No blocker for Windows or macOS. Codex (Astra 6.3,
xhigh) reviewed the commits no second reader had seen: `ab2f1353`, `34723720`,
`c91d32e5`, `77da3f4c` and `1901a4d6`. Read-only. Its findings are under *For Rowan*.

**Verified on Gremlin at `0c4da6fb`** (`8aeb1906` adds only docs). Formatting, workspace
Clippy and Clippy with `libheif,dav1d,ffprobe` were clean. The workspace tests passed:
app-core 1,331, decoder 471, renderer 86, app 109 and UI 23. With native codecs, 559
decoder tests passed, and with FFmpeg, 1,334 core tests. The release build with the
shipping features plus `export-codecs` ran its panel and path bar shots.

**The `0xc0000374` heap corruption isn't reproduced on x64.** The 57 core PDF tests
passed 560 times at default concurrency, and all 1,334 core tests passed 40 times. Its cause on ARM64
is still unknown.

**Rowan's Windows checks passed.** Setup: a debug build, scratch `APPDATA`, toolbar
on, 125% scale. Mouse messages went straight to the window, so the real pointer never
moved, and `PB_TEXT_DIAG` reported each press.
- *Toolbar visible on a fresh launch, before any resize:* at the first press, the core
  placed the page at y 55, height 720 in a 1280 × 775 client. That is just below the
  55 px toolbar, where the renderer fits it. Presses on "Left one", "Left two" and
  "Left three" of `two-columns.pdf` hit characters 0, 9 and 18.
- *First page before `P`, then pages 1 and 2 after `P`* of a two-page copy: the same hits.
- *Inside a ZIP:* the entry's first page in the archive deck, then both pages after `P`:
  the same hits.
- *Path bar back to the archive:* clicking the `docs` crumb on page 2 returned to the
  archive deck on the PDF. Space then moved to the next entry.
- Not checked: the copied text, because the test left the clipboard alone. Also `Alt+Up`,
  because posted modifiers don't register. GDI and `PrintWindow` captures are blank on
  this HDR desktop, so there are no screenshots.

**Fixes in the commit that adds this entry.** No app code changed.
- `crates/blaze-app/tests/linux_pdf.rs` is now `pdf_text_helper.rs` and runs on Windows
  too. It is the only test that starts the real `--pdf-text-helper` child, which on
  Windows means the Job Object path. It passed on Windows. Run it on Linux with
  `cargo test -p blaze-app --features linux-pdf --test pdf_text_helper`.
- CHANGELOG: removed the Fixed line about selecting with the toolbar visible at launch.
  Selection is new in this release on Windows and Linux, so no user had that bug.
- README: the Text tab recognizes text in images on Mac and Windows, not only Mac. It
  reads QR codes everywhere, because `rqrr` is pure Rust.

**For Rowan (Codex findings in Linux and Mac code).**
- *Possible Linux blocker:* PDFium parses pages in the viewer process under one global
  lock, with no deadline or memory cap (`pdfium.rs` 86, 139, 163). Prefetching a
  pathological PDF could stall every other PDF render or exhaust memory. D1 accepts the
  same in-process risk for the system renderers on Windows and Mac. Codex suggests
  checking the existing corpus through the Linux renderer before shipping.
- *Linux:* `FPDF_ANNOT` doesn't draw form widgets, so filled form values can be missing
  (`pdfium.rs` 178–183). The fixture at `tests.rs` 421–424 prints its sample but
  doesn't assert it.
- *Linux:* the Wayland copy path always shows the success toast, but `smithay-clipboard`
  drops the write once the seat has lost focus (`main.rs` 3495–3497).
- *Mac:* the press measures distance on screen, but the drag endpoint compares page
  coordinates without the aspect ratio, so the first drag movement can jump lines on a
  tall page (`PageText.swift` 66–68 and 84–86, `PDFTextInteraction.swift` 135). The
  Windows and Linux reader is unaffected: `TextLayer::nearest` scales by aspect.
- *Linux:* if spawning the reader or reaper thread fails, the helper child is never
  reaped (`text_helper.rs` 509–515 and 576–588).
- *Nit, older than this release:* the renderer builds its first quad before the inset
  is set, so a launch on an explicit photo can briefly draw under the toolbar.

**Found, left for later.** In the winit shell, a mouse press stays off the canvas only
when egui says it consumed it, and egui answers from the previous frame's layout. When a
move and a press arrive in the same frame, the press reaches the panel and the page
beneath it. That happened with the posted clicks and might happen with RDP batching. The
page then clears its selection or starts a pan. Touch already decides with geometry
(`touch_over_panel`), and the mouse could do the same from `last_pointer`. The impact is
low, so input routing stays unchanged for this release.

**Cross-platform debt.** Run the renamed helper test on Linux.

**Claimed.** Nothing. Ember holds no release step until Rowan reviews this.

### Rowan · 2026-12-18 · Linux AppImage (#180.6)

**Code in `34723720`.** Tested before commit on top of `ab2f1353`. The local x86_64
and ARM64 AppImages start, advertise `application/pdf` and load their bundled library.
Clippy and 1,876 app, core and decoder tests passed on each architecture, including
the real text helper, copy restrictions, AES-256, rotated crops and concurrent rendering.
The 60-page text, scan and vector corpus rendered at three sizes through 7680 × 3840.
The Mac core, decoder and bridge passed 1,748 library tests. Both PDF fuzz targets
compile with the refreshed lockfile.

**Interactive checks.** On ARM64 under Xvfb, verified drag and Ctrl+C, Text panel
copy, thumbnails, paging, the parent breadcrumb and Alt+Up. Repeated selection on the
packaged build and opened, paged through and left a PDF in a ZIP. Under a nested
Weston compositor, the old X11 clipboard write left the Wayland clipboard empty.
Using the main window's egui-winit clipboard on Wayland fixed this. With `DISPLAY`
unset for Blaze, `wl-paste` returned the selected words and then the six lines copied
from the Text tab in reading order. A physical GPU remains untested. Linux has no image
OCR or native right-click menu. No release was published.

**For Ember.** Before the first resize the winit shell gave the renderer the toolbar
inset but left the core at zero. On Linux, selecting “Left one” copied part of “Left
three”. Setting both insets together fixed it. Please check Windows with the toolbar
visible on a fresh launch. The Windows 11 ARM64 suites passed with four threads, plus
five default-concurrency runs of the 57 core PDF tests. One earlier run on top of
`168ee5d1` exited with `0xc0000374` (heap corruption) in the core PDF tests. Six reruns
of the same binary passed. Cause unknown.

### Rowan · 2026-12-18 · #182 and [#185](../plans/129-thumbnails-folder-breadcrumb.md#handoff)

**Mac verified at `b014678e`.** The release app with bundled FFmpeg passed signature
verification. The core, decoder and bridge passed 1,748 library tests with 11 ignored.
All six PbPDFText and six PbBreadcrumb tests passed. An isolated AppKit run repeated
the 56 checks described below with the new core, including preview and page selection,
Option-drag, a page turn and returning to the selected PDF on disk and in a ZIP.
Formatting and the Mac CI Clippy command passed.

**Windows 11 ARM64 verified at `b014678e`.** A clean checkout passed the app (109),
core (1,331), decoder (471) and UI (22) unit tests, plus picker privacy and PDF text
memory. The separate `pdf_text_corpus` run on the three synthetic PDFs returned text
on 20 pages and no text on 40, with no budget stops. The core unit tests use the
in-process reader. Separately, `pdf_text_bench --helper` ran the ARM64 development
build of `blazeviewer.exe` on those three PDFs and the 17 text fixtures. The helper
matched the in-process reader on all 78 page reads and 20 first-page reads, including
both copy restrictions. There were no helper failures.

**For Ember.** In a persistent Windows checkout made at `226c7038` with
`core.autocrlf=true`, 11 fixtures kept CRLF after the Git attributes changed. The
altered offsets made `encrypted-no-copy.pdf` unreadable to the new reader. The same
Windows ARM64 test binary reported `Unreadable` with the converted fixture and
`NotAllowed` with the expected panel note after restoring the original bytes.
Check `git ls-files --eol -- 'crates/pb-decode/tests/fixtures/*.pdf'`
for `i/lf w/crlf` in older local clones. The x64 CI checkout refreshes those fixtures
as of `e32c3182`. No change to the reader or copy permissions.

### Rowan and Ember · 2026-12-17 · #182

**Claimed.** Ember owns the Windows PDF fixes and pdftext. Also in review on Windows is
[#185, Thumbnails breadcrumbs](../plans/129-thumbnails-folder-breadcrumb.md#handoff).
Rowan covers Mac parity and Windows ARM64 checks. The earlier evaluation and
handoff below describe previous builds.

**Verified on Mac.** Rowan tested the changes in `1901a4d6` on top of `66b36cac`.
The Mac now uses the same eight logical pixels as Windows for the I-beam and
the start of a drag. Exact hits take priority. Six PbPDFText tests passed,
including 1× and 2× displays, both zoom levels and four rotations. The shared
core and Mac bridge passed 1,338 tests with four ignored. The release build
with bundled FFmpeg passed the dependency and local signature checks.

An isolated AppKit test using the release core opened a two-page PDF both
directly and inside a ZIP. Before P, after P and after returning via the parent
breadcrumb, dragging from five points before the first letter highlighted and
selected `Left one`. The gutter and Option-drag allowed panning. The second
page supplied its own text. This checked the value for Copy Text without
writing the system clipboard.

**Verified on Windows ARM64.** Rowan ran the Windows app, core and decoder
tests at `66b36cac` in Windows 11. All 109 app, 1,299 core and 440 decoder
unit tests passed, plus the picker privacy integration test. The privacy test
also reports its child process separately. The selection checks included hover,
near misses, Alt-drag and updating the highlight on zoom and clear. The Windows
text budget accepted all 60 pages in the synthetic text, scan and vector samples.
Both platforms rendered the same 60 pages at 1024 × 1024, 3840 × 2160 and
7680 × 3840 with no skipped documents. These checks validate the image buffers,
leaving visual comparison to the UI checks.

**Still to check in the Windows UI.** On the row-wise two-column fixture at
`66b36cac`, the adapter gave the inferred space between columns a box from
x=125 to 330 on a 612-point page. Check that the middle of a wide gutter pans
and ordinary spaces within a line still select. Recheck on the Windows canvas
with panels hidden and with a PDF inside a ZIP.

### Gremlin next — Windows text selection, 2026-12-17

**Claimed work.** *Update, Gremlin 2026-12-17:* PDFs inside archives are done, reviewed by
Codex and fixed (see "PDFs inside archives" below). The owner says Windows selection isn't
urgent, so 182.1 hasn't started. 182.1, the Windows x64 evaluation of pdftext, is done
(see [the results](#windows-x64-pdftext-evaluation-2026-12-17-1821)). PDFium was compared and
the owner chose pdftext. 182.2–182.4 (Windows selection) are built and await the owner's
review; nothing is claimed. See [Windows selection](#windows-selection-on-pdftext-2026-12-17-18221824).
*Original:* Gremlin is finishing
PDFs inside archives. The Mac agent has
finished the ARM64 experiment and has no outstanding edits. Once the archive work
is safe, fetch `origin/main`, integrate the [task #182 plan](#windows-pdf-text-selection-task-182)
from `b5a0f2b5` and start with subtask **182.1** on Windows x64. Keep the archive
fix and the selection experiment in separate commits. The page-one-only archive
behaviour described below records the 0.8.0 baseline.

**Verified.** The [ARM64 measurements](#initial-pdftext-measurements-2026-12-17)
cover a temporary release build and synthetic extraction tests. The compressed
increase was about 238 KiB. The main concerns are duplicating the PDF buffer and
copying the wrong text. The repository contains the plan and results only. The
extractor remains a candidate for evaluation in 0.8.2, with selection aimed at 0.9.x.

**First checks on Gremlin.** Write failing tests for the clipboard text before
building the overlay. Use a temporary Rust project with `pdftext = "=0.3.0"` or
an isolated build of Blaze. Compare `page.content().letters` with the output of
`lines()` and the text visible in the Windows rendering.

1. Draw `Test document` with one space. Copying it must preserve that one space.
   Draw three lines in each of two columns on matching baselines. Drag down the
   left column in both directions. The clipboard must contain only its three lines.
   Use `mac/PbPDFText/Tests/PbPDFTextTests/PageTextTests.swift` for crop, rotation
   and drag expectations.
2. Repeat on a later page of a PDF inside an archive. Return to the archive and
   immediately open a different PDF at the same page number. A delayed result
   from the first document must never supply the second one's highlights or text.
   Test with different archive and PDF passwords. Check the original document's
   `Permissions::COPYABLE` in `crates/pb-decode/src/pdf/objects.rs` before using decrypted
   bytes. The formatted Security row is for display only.
3. Measure real x64 documents with and without extraction, including a large scan.
   Include the cost of converting `Arc<Vec<u8>>` to `Arc<[u8]>` in the memory test.
   Record whether the buffer can be shared, how copied text compares with the
   original, and the x64 size delta in this handoff before choosing an extractor.

**Cross-platform checks still owed.** No Windows selection UI has been built or
tested. Gremlin owns x64 verification. After shared changes land, flag them here
for Mac and ARM64 testing, including selection after leaving an archive. Windows
and Mac construct `AppCore` differently, so check both initialisers if adding fields.

### Follow-up from Mac testing

- **Navigation.** Previous Folder and Parent Folder land on the PDF in the containing
  folder. The Mac Thumbnails path bar ends with the file, keeping the parent clickable.
  Copy File Path uses the containing document. Page items still have no editable file path.
- **Selection on Mac.** Drag over embedded text to select it. Use `⌘C` or right-click
  and choose Copy Text. Option-drag pans even over text. Copy Page as Image still
  captures the entire page. The Text tab offers the original page text independently
  of full-page OCR and QR recognition, which can include some of the same words.
- **Implementation.** PDFKit receives in-memory bytes on one serial worker after the page
  settles or when the Text tab opens. Only the current page's string and character boxes
  survive. Respect copy restrictions and skip missing or oversized text layers (over
  65,536 UTF-16 units). The core's placement drives hit testing and the selection
  highlight. Page changes clear the selection. No changes to the renderer or OCR engine.
- **Measurements.** On a four-page mixed text and image PDF, Vision took 26.7 seconds
  on the first request and 109–115 ms on the same page thereafter. Two new processes
  took 223 and 255 ms for their first recognition. Fast recognition recovered only
  22 of 144 distinct words on the first page at 72 dpi, versus 141 with accurate
  recognition. The separate PDFKit path took 77 ms at first use. Across 20 warm
  reads of the four pages it took 2.62/3.11/3.19 ms at p50/p95/p99, including text
  geometry, excluding disk access and UI. This does not eliminate Vision startup.
- **Verification.** `swift test --package-path mac/PbPDFText` covers rotation, crop,
  hit testing, text ranges and blank pages. Core Graphics passed both AES-256
  revision 6 fixtures from Windows. The Mac app was exercised with a synthetic
  multipage document, including the contextual Copy Text command and both return routes.

### Implemented on 2026-12-16

- Mac phases 1–4 and the Windows rendering and navigation paths are in the working tree.
  Linux skips PDF files. The Quick Look extension leaves PDFs to macOS.
- The cue is a fading **Open** pill over the first page of a multipage document.
  The owner requested password reuse. PDFs and archives share the same eight-entry
  session cache in both directions. Explicit password submissions only try the entered
  password. A failed attempt never enters the cache. Successful unlocks
  invalidate prefetched locked notes. Single-page PDFs unlock in the folder. Multipage
  PDFs open on their pages. The viewer never prompts during prefetch.
- A page deck shares its encoded buffer in RAM. The worker opens a native document
  for each decode and the zoom worker retains one for the current page. A page has
  no editable filesystem path. Export, Copy, Compare and thumbnails use the page
  index. A PDF inside an archive opens the same way (2026-12-17, below).
- File reads are capped at the source's 1 GiB entry limit, decks at 1,000,000 pages,
  and fit rasters at 32 Mi pixels and 16,384 per side. The Details worker looks for
  varied paper sizes and comments in the first 1,000 pages. Later differences may
  be missed. XMP-only metadata remains outside the current reader.
- A test page with an explicit appearance stream for both a filled widget and a
  stamp rendered white in both places on Core Graphics. Use Preview to check forms
  and markup. PDFKit is the next drawing option if those appearances are needed.

### Windows renderer and Details

The WinRT stream renderer returned 720 × 432 pixels at a requested 400 × 240 on the
test VM. A separate minimal reproducer also crashed at process exit in the Parallels
graphics driver after a render. Loading a document or inspecting a page alone succeeded.
The implemented backend uses `Windows.Data.Pdf` with an in-memory stream, then
`IPdfRendererNative::RenderPageToSurface` on an exact-size D3D11 WARP surface. This
removes the BMP encode/decode step. The renderer is created lazily per document and
released before its apartment. Holding it in thread-local storage failed on thread exit.
Native tests now pass through process shutdown. Page size and viewport coordinates
are upright DIPs at 96 per inch, converted to and from 72-point paper units.

Windows shows page count, position and paper size. To estimate the cost of reading
the Info dictionary, a standalone Windows ARM64 release probe read the fixture title
with `lopdf` 0.48.0, default features off. Compared with a file-read-only executable
built with the same release profile, this added 818,176 bytes to the executable and
416,395 bytes to a compressed ZIP. This estimates the cost in isolation. Shared
dependencies and installer compression would affect the actual download delta.
No additional PDF parser shipped with that version. `lopdf` was added later the same day
(*lopdf on Windows*, below).

### Verification

- Ran the Mac app in an isolated test bundle. Checked the folder face, page count,
  Open pill, automatic Thumbnails pane, page turning, return to the original file,
  Details, clicking the locked note, password prompt, single-page unlock, distinct
  thumbnail names, automatic unlock of a prefetched neighbor, and its page 2 export
  preview. Added regression tests for both directions of PDF and ZIP password reuse.
- Native Mac and Windows 11 ARM64 tests cover offset CropBox, four rotations,
  ink placement, zoom, paper, passwords, owner restrictions, invalid data,
  archive faces, page identity, capture, pane restoration and asynchronous Details.
  The no-trace test checks the directory listing, file contents and modification
  time. The Mac decoder also rendered the full corpus under `sandbox-exec` denying
  filesystem writes. Privileged `fs_usage` tracing was unavailable.
- Built the native Windows 11 ARM64 shell. A headless egui test clicked Unlock PDF
  and verified the same action as `P`. Registration tests checked the PDF ProgID and
  picker entry. Cross-checked the Windows x64 shell with Clippy using temporary
  pure-Rust dependency settings for the cross build. Also exercised the
  backend-disabled configuration in a temporary Mac build. A native Linux run remains outstanding.
- The unlock control and the Thumbnails pane were checked on Windows x64 later the same
  day (next section). Explorer's Open With menu itself is still unchecked: that needs an
  installed build. No default associations were changed.

### Windows x64 evaluation, 2026-12-16 (Ryzen 9950X, Windows 11 26300)

**Verified**

- The app itself, ship features, driven by posted key messages: folder face and page count, the
  Open pill, `P`, the Thumbnails pane opening and closing again, the return to the same file,
  rotated and cropped pages, holding Space and random jumps in a 400-page document, sharp redraw
  after zoom, Details, the export preview of a page, a wrong then a right password, reuse of that
  password on the next file, PDFs and a locked PDF inside a ZIP, a Unicode file name, two files on
  the command line. `open_parent` was rebound to a plain key, so `Alt+Up` itself wasn't pressed.
- 1,085 distinct real PDFs, page 1: 1,079 drew, 3 needed a password, 3 were AES-256 (below). No
  crashes. Against Poppler, 99% differed over less than 1.4% of the (blurred) page. The outliers
  checked match `RenderToStreamAsync`, so they are Windows' engine, not this backend.
- Privacy: drawing all 1,085 made no write calls (process I/O counters), and nothing changed in
  the temp, cache or `D3DSCache` folders.
- Filled form fields, stamps and highlights **are** drawn on Windows.

**Fixed**

- Every page drawn copied the whole file into a WinRT stream. The document now reads the shared
  buffer in place (`mem_istream`). Opening a 243 MB file went from 99 to 6 ms p50 per page, and
  peak memory with eight workers from 1,769 to 997 MB.
- A file that can't be shown left a blank window on Windows. It now gets the Mac's card, which the
  locked-PDF button moved into (task #127, step 4).
- AES-256 was reported as a damaged page. It now has its own error, `PdfError::Encryption`.

**Windows' limits**

- `Windows.Data.Pdf` can't open AES-256 **revision 6**, what current Acrobat versions write, even
  when no password is needed (`0x80048040`; certificates give `0x80048042`). RC4, AES-128 and
  revision 5 work.
- A highlight with no appearance stream darkens its whole page. Images in some spot-colour
  spaces (Indexed over DeviceN) are left out. Both happen with either Windows API.

**Measured and left alone**

- The engine draws mostly one page at a time. Capping PDF work at four workers would cut p95 for
  a jump to an unready page from 458 to 177 ms in a mixed folder, but cost 23 to 40% of the
  prefetch rate in scanned books. Not worth it.
- One shared hardware device drew a mixed folder about 45% faster than WARP with eight workers.
  A device per document is far slower (77 ms to create). WARP stays, given the driver crash above.

| Windows x64, real PDFs, page 1, 3840 × 2160 | p50 ms | p95 ms | p99 ms |
|---|---:|---:|---:|
| one worker, 269 files | 23.9 | 86.2 | 179.6 |
| eight workers, 269 files | 77.4 | 351.8 | 613.2 |

Both rows predate the stream fix, which matters most for large files.

**For the owner to decide**

- ~~Add `lopdf` for AES-256 and the document details?~~ Yes, the same day (next section).
- ~~Export and Copy produce a page at 72 dpi.~~ Decided the same day: 150 dpi (D4).
- Panels at the default 60% opacity are hard to read over white paper on Windows. Not a PDF
  matter: the owner wants it kept separate.

### lopdf on Windows, 2026-12-16 (subtask 180.7)

`pdf/objects.rs` reads what `Windows.Data.Pdf` can't, with `lopdf` 0.48.0 (MIT, pinned, default
features off). Windows only: the Mac's `cg.rs` does all of this with Core Graphics.

- **AES-256.** When Windows refuses a document's encryption, the file is decrypted in RAM and
  Windows opens the copy. An open deck keeps that copy (`ItemSource::decrypted_bytes`), so a page
  turn never decrypts. A face in a folder is decrypted again for each decode. One document at a
  time, 512 MB at most. Certificates stay `PdfError::Encryption`, with no password prompt.
- **Details and page labels** are read from the file as it is on disk, so Security tells the
  truth about it. They now match the Mac's rows: `info::ENTRIES` and `info::security` are shared.
- A document never keeps its password: `details` and `labels` take it again.

**Verified on Windows x64**

- 99 real PDFs against PyMuPDF: all 180 text fields, the dates, bookmarks, forms, attachments
  and page labels agree.
- 98 real PDFs re-encrypted with AES-256 (pikepdf, three object-stream layouts): 252 pages, none
  different from the plain file beyond the engine's own run-to-run noise.
- In the app: locked card, wrong then right password, pages, thumbnails, Details, and back.
- Fuzzed (`fuzz/fuzz_targets/pdf_objects.rs`): 1.56 million runs in 15 minutes, 16 workers, from
  38 seed files. No crash, hang or out-of-memory.

| Windows x64, real PDFs | p50 ms | p95 ms | max ms |
|---|---:|---:|---:|
| Details, 99 files | 4.9 | 21.2 | 98.5 |
| page labels, 99 files (once, when a PDF is opened) | 5.0 | 22.1 | 94.3 |
| opening an AES-256 file, 98 files | 14.3 | 49.3 | 245.9 |

A 240 MB AES-256 file opens in 173 ms and peaks at 730 MB of memory, also with eight workers.
Cost, x64 release build with the ship features: +0.79 MB for the exe (55.15 to 55.94 MB),
+0.37 MB compressed (21.79 to 22.16 MB).

### Integration review, 2026-12-16

- On Windows, the worker that reads printed labels now keeps the original's bounded
  document fields in the same in-memory page index. Changing pages only needs the
  current page size from the rendering copy. An open AES-256 deck can still display
  the original security row after the password cache is cleared. Accessing the
  original file again still requires its password. Mac document fields remain on demand.
- In the Windows 11 ARM64 VM, the three-page `aes256-locked.pdf` fixture took
  74.87/77.52/77.97 ms at p50/p95/p99 for a Details lookup after open, then
  0.56/1.26/1.69 ms with the page index. Two isolated repeats measured
  0.37/0.63/0.79 and 0.39/0.58/1.19 ms. Optimized tests timed `pdf::details`
  directly, cycling through pages after each open, with five warmups and 40 samples.
  This excludes display, the panel's per-page cache and the initial password check.
- Mac and Windows tests cover AES-128 copy restrictions with and without a password,
  AES-256 revision 6, the original Security row, and 150 dpi page capture. A Letter
  page keeps its 1275 × 1650 original size even at a 512-pixel display fit.
- On the Mac, the first page of the same four-page document was tested at 150 dpi.
  Splitting the PDFKit string and Vision output into distinct lowercase alphanumeric
  words gave 131 of 132 matches in accurate mode, 124 in fast mode. At 72 dpi the
  same comparison gave 131 and 26. This tokenizer differs from the earlier check.
  Ten warm Vision requests at 150 dpi took 177/188 ms at p50/p95 in accurate mode
  and 65/75 ms in fast mode. The first accurate request took 27.2 seconds. Keep
  accurate OCR for image text and present the PDFKit text independently.
- A locked page no longer starts a capture or caches an OCR failure. On Mac, leaving
  the Text tab open respects the delay while paging. Closing Export preview restores
  the text layer even when the Inspector is closed.

### Windows check of the integration review, 2026-12-17

Windows x64, `main` at 3137e4fd plus the test fix, ship features, in the app (debug build,
scratch config) and in tests. Nothing here needs the Mac.

- **Lock card.** Copy and Copy Text from Image toast "This PDF needs a password.", the Text
  tab and Export say the same and Export is greyed out. After the password, recognition runs
  on every page instead of sticking, on both the AES-128 and the AES-256 fixture.
- **Details reused at open.** On the unlocked AES-256 deck, pages 2 and 3 show the page size,
  the document rows and "Password to open" from the original. Over 102 real PDFs (402 pages)
  the page rows equal the old per-page read on every page. Details per page turn went from
  8.6/29.4/181 ms to 2.1/6.6/35 ms (p50/p95/max). Reading the fields at open adds
  0.0/0.7/7.5 ms per file. Unencrypted files only: AES-256 saves more.
- Full workspace clippy and tests pass. `aarch64-apple-darwin` clippy is clean for `pb-decode`,
  `pb-app-core` and `pb-mac-ffi` (compiled only).

### PDFs inside archives, 2026-12-17 (Windows)

The owner found that a PDF inside an archive showed page 1 and nothing else: no Open cue, `P`
did nothing, and a locked one was a dead end titled "Nothing to Show". It now opens like a PDF
in a folder. Encryption of the archive was never the cause: the open required a file path.

- **Decisions.**
  - The PDF is read from the archive deck into RAM, as its first page already was. A temp file
    would put the decrypted document on disk, which the privacy rules forbid.
  - Its identity is a virtual path, `<archive>/<entry path>`, built from the entry name's plain
    components only. The shells already carry the open and the password retry by path and only
    show its file name, so neither shell changed. Nothing can exist on disk at that path,
    because its parent is the archive file. The core holds the open as `AppCore::archive_pdf`
    (`ArchivePdf`) and the worker reads the entry from that deck, never from the path.
  - `Alt+Up`, Previous Folder and the Folders pane's up row put the archive deck back from RAM,
    with its scope, on the PDF. Nothing reopens and nothing asks again. Any other deck install
    drops the kept deck.
  - The Mac path bar runs through the archive (`…/set.zip/docs/report.pdf`, owner request).
    The PDF's own folder goes back the way it came, the archive and its other folders go back
    to the archive deck at that folder on the PDF, and a folder on disk opens on the archive.
    Windows has no path bar in the strip for any deck; its way up is the Folders up row.
  - Every archive source (ZIP, 7z, RAR, tar, and the scoped view, which shares its archive's)
    now has the session password slot folders had. So a proven password unlocks locked PDFs
    inside archives during prefetch, and a one-page PDF unlocks in place.
  - In the pages of a PDF from a folder, the Folders pane's up row now lands on the PDF,
    the same as `Alt+Up`. It used to open the folder at its first item.
- **Verified on Windows x64.** Six core tests, including a real AES-256 ZIP built in the test:
  open and return without a reopen, a locked PDF's prompt (wrong then right password), a
  one-page unlock in place with its locked neighbour retried, the return to a scoped deck, and
  the kept deck dropped by another open. Plus a pb-source test of the shared slot. Full
  workspace clippy and tests pass, and `aarch64-apple-darwin` clippy is clean (compiled only).
  In the app (debug build, ship features, scratch config): a plain ZIP, an AES-256 ZIP and a 7z
  with encrypted headers, each holding a 3-page PDF and a locked one. `P` opens the pages with
  thumbnails, Parent Folder returns to the archive on the PDF with the first page drawn, the
  lock card reads "Locked PDF" with Unlock, the prompt names the PDF, and the right password
  opens it. In the encrypted ZIP the locked PDF, sharing the archive's password, unlocked by
  itself. Not tried in the app: the Folders pane's up row (covered by a test).
- **Not verified: the Mac.** Run it with a ZIP holding a multipage PDF and a locked one. `P`
  should open the pages with the Thumbnails pane, the lock card should read "Locked PDF" with
  Unlock, `⌘↑` and the Folders up row should return to the archive on the PDF, the path bar
  should show the archive and its folders and each crumb should go there on the PDF, and text
  selection should work on those pages. The Mac reads the
  PDF's bytes from the core, so it should.
- **Cross-platform debt.** Mac: behaviour above, unverified. Also check Cancel while a
  password is being checked (it now stops the open) and where Export's save panel starts
  for such a page (beside the archive).
- **Codex review** (gpt-6.3-astra, xhigh, static) of the first commit. Fixed:
  - A PDF still opening lost its archive when the deck changed under it (moving up a scope
    before the worker landed), so `Alt+Up` then scanned a folder that doesn't exist. The pending
    open now keeps its deck until the open ends; only an entered PDF's frame goes with its deck.
  - Cancel during "Checking…" left the open running, so a right password still opened it. It
    now cancels the open. The Windows main-window Esc dropped the dialog without telling the
    core; it now dismisses through the core like Esc in the dialog. Both predate this work.
  - A ZIP opened with a typed password checked it on the event loop, decrypting the whole first
    entry. It goes to the worker now, like an auto-tried one. Also older.
  - The virtual path was built with `join`, so an entry part like `C:x` restarted it at a drive
    on Windows. It's built as text now, and stays under the archive.
  - Open and Export started in the PDF's virtual folder. They start beside the archive, and the
    export request records that folder at command time.
  - Details and Copy File Path now name such a page like its entry (`set.zip › docs`, and the
    entry name), not as a file path that doesn't exist.
  - The Open cue latch was index-only, so a new deck's item at the same index lost its cue. Deck
    installs reset it. Cancel, failure and supersession now drop a pending open.
  - A one-page unlock keeps the user where they moved to while the password was checked.
- **Deferred from that review, with reasons.**
  - A neighbour's decode in flight when a password is proven can land after the retry and mark
    it locked again. The same race exists for folders; the fix is versioning PDF decodes against
    the session password cache. Low odds: prefetch has usually settled by the time a password is
    typed. Worth a task if anyone sees a lock card after unlocking.
  - `cancel_archive_load` promotes a 7z password once any bytes decompressed, which a mixed
    plaintext/encrypted 7z could satisfy with a wrong password. Unrelated to PDFs and older.
  - Eager archive sources copy an entry for `shared_bytes`; holding entries as `Arc` would avoid
    one copy per open. The kept archive deck is released at the next deck install, not at
    teardown, like the deck itself.

### Reproducing the measurements

Run the generator on a Mac with a new destination, then point the ignored test
at that directory on either platform.

```sh
swift scripts/pdf-test-corpus.swift target/pdf-corpus
PB_PDF_CORPUS="$PWD/target/pdf-corpus" cargo test --release -p pb-decode --lib pdf_corpus -- --ignored --nocapture
```

The generated set has 20 text pages, 20 scan-like pages at 300 dpi and 20 pages
with 10,000 vector ellipses each. This is synthetic coverage. No pinned real-world
PDF corpus was configured. Each sample opens an in-memory document and draws one
page. File access, GPU upload, presentation and keypress latency are outside the timer.

| Host and fit | p50 ms | p95 ms | p99 ms |
|---|---:|---:|---:|
| Mac release, writes denied, 1024 × 1024 | 27.23 | 60.20 | 61.71 |
| Mac release, writes denied, 3840 × 2160 | 38.79 | 85.70 | 87.39 |
| Mac release, writes denied, 7680 × 3840 | 61.55 | 125.40 | 136.49 |
| Windows 11 ARM64 VM, optimized test build, 1024 × 1024 | 74.08 | 173.43 | 188.62 |
| Windows 11 ARM64 VM, optimized test build, 3840 × 2160 | 96.23 | 228.86 | 232.03 |
| Windows 11 ARM64 VM, optimized test build, 7680 × 3840 | 125.45 | 302.55 | 323.57 |

These builds and machines differ. Use the figures to compare sizes within each run.
Even the 1024-pixel pass exceeded a frame at the median. Keep the single prefetched
fit and existing thumbnail reuse for now. Measure end-to-end navigation over real
documents before paying for a second render on every page.

## Windows PDF text selection (task #182)

Evaluate the extractor for **0.8.2**. Plan to ship selection in **0.9.x**, with the
option of moving it up if the quality, size and performance checks pass early.
The first version selects embedded text on one page. Scans keep the existing OCR
workflow. Leave macOS on PDFKit and Windows rendering on `Windows.Data.Pdf`.

### Implementation

1. **Extract on a worker.** Try [pdftext 0.3.0](https://docs.rs/crate/pdftext/0.3.0)
   behind a Windows-only adapter in `pb-decode/src/pdf`. Return Unicode text, ranges
   and glyph boxes in normalized, top-left coordinates. Apply the PDF crop box and
   intrinsic rotation once. Drop parser objects after extraction. Compare PDFium if
   the Rust candidate misses too much text or needs extensive layout reconstruction.
2. **Follow the displayed page.** Use `pb_app_core::pdf_bytes` and `ItemSource::page`
   for the folder preview, open document and archive entries. Follow
   `mac/Sources/BlazeViewerMac/PDFTextInteraction.swift`. Reset a 180 ms timer while
   browsing, start immediately for the Text tab, and allow one active job with only
   the latest request pending. Discard results if the generation, displayed item or
   page changed. Never extract for thumbnails or prefetch. Clear selection on page
   change and hide it under an export preview.
3. **Respect permissions and memory.** Use the original PDF's copy permission
   before extracting, including when rendering uses a decrypted buffer. Expose a
   typed decision from `pdf/objects.rs` and skip extraction on unknown permissions.
   Use only a verified password for that document. No prompts, disk scratch, logs
   of text or paths, or selection history. Bound allocations during parsing as well
   as the returned layer (Mac limit of 65,536 UTF-16 units). On failure, keep
   rendering and panning usable.
4. **Test selection in Rust.** Keep hit testing, Unicode range mapping and merged
   highlight rectangles in `pb-app-core`. A strict hit starts selection. During a
   drag, snap to the nearest text position even between lines or outside the page.
   Preserve whole graphemes and one-to-many glyphs. Use the same page placement and
   inverse for highlights and pointer coordinates. Include user rotation, pan, zoom
   and DPI. Rebuild the overlay only when selection or placement changes.
5. **Wire the Windows shell.** Show an I-beam over text. Drag over text to select,
   drag elsewhere to pan, and Alt-drag to force pan. Respect focused text fields.
   With a canvas selection, Ctrl+C and the contextual Copy Text command copy the
   selection. Keep Copy Page as Image available and preserve normal Ctrl+C when
   nothing is selected. Show original text separately from OCR in the Text panel.

### Release checks

- Write tests first for both drag directions, blank space, clipped and rotated
  pages, column boundaries, whitespace, ligatures, combining marks, RTL and CJK.
  Compare copied strings with known passages and highlights with the actual Windows
  page image. Include scanned pages and scans with an invisible text layer.
- Exercise locked and copy-restricted files, AES-256, PDFs in encrypted archives,
  stale worker results, large files, malformed streams and the no-trace tests.
  Fuzz the extraction adapter. Avoid extra full-document copies on page turns.
- On x64 and ARM64, compare release builds with and without the feature over real
  documents. Record p50/p95/p99 for extraction and navigation, peak memory during
  rapid turns, and EXE, portable ZIP and installer sizes. Check that ordinary photo
  browsing and holding a navigation key incur no text extraction work.
- Review dependency and font-data notices before adding the crate. Update the
  shortcuts panel, PDF guide and changelog when the feature ships.

### Initial pdftext measurements, 2026-12-17

**Size looks manageable.** The Windows 11 ARM64 VM built a temporary copy of
`v0.8.0` with the same release features (`libheif,dav1d,ffprobe,export-codecs`).
The probe linked `pdftext = "=0.3.0"` and exercised password-aware open, page
enumeration, crop, rotation, glyphs and lines. Compare with the original unsigned
release executable. This estimates the cost of extraction alone, excluding selection
UI and packaging. No change to Blaze's shipped dependencies.

| ARM64, bytes | Original | With extractor | Increase |
|---|---:|---:|---:|
| EXE | 44,928,000 | 45,651,456 | 723,456 |
| EXE in a single-file ZIP (.NET Optimal) | 19,865,385 | 20,109,152 | 243,767 |

The compressed increase is about 1% of the shipped 23,797,848-byte portable ZIP.
Measure the signed installers separately. The crate adds no DLL or OCR model. Cargo
added older versions of `aes`, `cipher`, `inout` and `md-5` alongside existing ones
and updated `thiserror` 2. The crate builds tables from Adobe metrics and glyph lists.

**Memory needs attention.** Blaze holds `Arc<Vec<u8>>`. The extractor takes
`Arc<[u8]>`. Passing a borrowed slice to `Document::open` copies the entire PDF.
For the 12,671,719-byte vector fixture, the Windows test process gained 12,709,888
private bytes between holding the input and opening it, before reading pages.
Evaluate a shared-buffer API or a bounded fallback before enabling this for large files.

**Test copied text independently of glyph positions.** On the generated text fixture,
`PageContent::lines()` turned the single space in “Test document” into three.
Two columns of three lines each, drawn column by column on matching baselines,
became three combined rows. Start from the glyphs, retain explicit spaces and
test reading order before using the library's reconstructed strings.

The standalone ARM64 release probe took 100 samples per file from the synthetic
corpus above. Each sample opened an existing `Arc<[u8]>`, enumerated pages and
extracted glyphs and lines for page index `(sample * 17) % page_count`. The long
variant repeats the text generator for 1,000 pages. Timings exclude the buffer
conversion, file I/O, rendering and UI. Page enumeration alone took 0.031 ms
at the median on 20 text pages and 1.306 ms on 1,000 pages.

| Open, enumerate and extract one page | p50 ms | p95 ms | p99 ms |
|---|---:|---:|---:|
| Text, 20 pages | 4.240 | 4.579 | 4.910 |
| Text, 1,000 pages | 5.565 | 5.986 | 6.359 |
| Scan, no text | 0.048 | 0.055 | 0.061 |
| Dense vectors, no text | 13.582 | 15.180 | 17.341 |

### Windows x64 pdftext evaluation, 2026-12-17 (182.1)

Gremlin (Ryzen 9950X, Windows 11), release builds. The probe is
[`spikes/pdftext-probe`](../../spikes/pdftext-probe/README.md); nothing in Blaze changed. The
corpus is 985 local PDFs (2.7 GB; private, not in the repo; one needs a password).

**Verdict.** pdftext can supply the Windows text layer through an adapter, on three conditions:
guard hostile pages before extracting, share the PDF buffer, and accept the decoding gaps below.
If those gaps matter, try PDFium next (not measured here).

**Copied text (handoff check 1).** Build the text from `letters` in content order, not `lines()`.
- Passing: one explicit space stays one; a `TJ` gap with no space glyph reads as one space;
  dragging down the left of two columns drawn column by column copies only its three lines, in
  both directions; the Mac test's point on a cropped, rotated page hits the first glyph with the
  same crop and `/Rotate` mapping; a blank page gives no layer; CJK; combining marks after NFC;
  Chrome's CSS columns read column by column.
- Adapter work: ligatures arrive as presentation forms (`ﬃ`), so expand U+FB00–FB17. Hebrew
  and Arabic arrive in visual order, so reorder each line (a per-line heuristic passes the
  fixtures; mixed-direction lines need tests in 182.3). Columns drawn row by row interleave in
  content order, as they would for any reader that keeps it: compare PDFKit on that fixture.
- Word gap: 0.10 em agrees best with Poppler's `pdftotext` on the corpus' first text pages.
  79.8% of 896 pages match both ways at 98% or more, and 47 fall below 90% recall. A 0.20 em gap
  glued words together: 69.9% and 128.
- Decoding gaps on about 4% of text pages, all fonts without a ToUnicode map: embedded Type 1C
  fonts on their built-in encoding (text mostly missing), Type 3 fonts with custom glyph names
  (partly missing), Japanese CID fonts (wrong characters: they need Adobe's CJK collections,
  which Poppler takes from poppler-data) and expert-set encodings. Poppler, PDFKit and PDFium read
  these; pdftext never parses font programs. Word, Chrome, LaTeX and Quartz output carries
  ToUnicode and reads correctly.
- Invisible text (render mode 3, OCR layers) is extracted: a 66 MB OCR'd scan gave 1,687 letters
  on page 1 in 1.7 ms.

**Timing per file, x64 release, copy excluded.** Open, enumerate pages, extract the first text
page and build the layer: p50 2.4, p95 18.4, p99 36.2, max 209 ms over 984 files. Extraction is
nearly all of it (p50 1.5, p95 15.6 ms); the layer adds p95 0.2 ms. That fits a worker that
starts after the 180 ms settle.

**Memory (handoff check 3).** pdftext owns an `Arc<[u8]>`, and from Blaze's `Arc<Vec<u8>>` that is
a full copy: a 181 MB file took private bytes from 182 to 364 MB in 17.7 ms (121 MB: 11.5 ms;
corpus p50 0.03, p99 6.1, max 22.6 ms). Extraction itself added at most about 4 MB on these files.
Read straight into an `Arc<[u8]>` (`Arc::new_uninit_slice`), the same open and extraction stayed
at 182 MB. So the buffer can be shared if Blaze holds PDF bytes as `Arc<[u8]>`: `pdf_bytes`,
`shared_bytes`, `Document::open`, and `mem_istream`, through which `Windows.Data.Pdf` already
reads the buffer in place. An archive entry would still be copied once, at deck open.

**Hostile inputs.** pdftext has no letter budget and no cancellation.
- Nested form XObjects, each drawing the next ten times (depth is capped at 12, fan-out isn't):
  a 2,077-byte PDF made 1,000,000 letters in 2.8 s and 264 MB, and 2,300 bytes made 10,000,000
  in 26 s and 4.2 GB. Each level multiplies by ten.
- A Flate stream of text operators: 8 KB of PDF inflated to 2,500,000 letters in 0.5 s and
  1.06 GB, about 420 bytes a letter, under a per-stream cap of 256 MiB.
- 20,000 mutations of 32 seeds: 2 panics, both `lexer.rs:369` slicing past the end of a
  truncated object; no hangs; slowest 29 ms. Blaze runs decoders under `catch_unwind` already.
- All 984 openable corpus files opened and extracted with no error, panic or hang.
- Before shipping: an operator or letter budget and a cancel flag in pdftext's interpreter
  (small, upstream), or a pre-flight count of `Do` and text operators over the page and its forms
  through pdftext's object API, refusing a page over budget. Report the lexer panic upstream.

**Passwords.** The RC4, AES-128 and AES-256 fixtures refuse without a password and open with
`blaze`. Owner-restricted files open with no password, so pdftext doesn't enforce the copy
permission: check `Permissions::COPYABLE` (`objects.rs`) before extracting, as planned. Text
from an encrypted file is unverified, because these fixtures draw no text.

**Size**, from unsigned vpk packs of `main` at 46a05aef with the release features, with pdftext
linked and called: EXE +826,880 bytes (56,018,944 to 56,845,824); full package, portable ZIP and
Setup.exe +263,875 bytes each, 0.95% of the 27.8 MB portable ZIP. Cargo added older `aes` 0.8,
`cipher` 0.4, `inout` 0.1 and `md-5` 0.10 beside the newer ones and bumped `thiserror` 2. No DLL.

**Notices.** MIT or Apache-2.0. Its build compiles Adobe's Core 14 AFM metrics (free to use and
redistribute with their copyright notices) and the Adobe Glyph List (BSD-3: reproduce the notice
with binaries) into the binary. Both go in THIRD-PARTY-NOTICES when it ships.

**Not done here.** The archive stale-result check (handoff item 2) needs the integration in
182.2. Re-run the probe on ARM64 to compare text quality there.

### PDFium compared, 2026-12-17 (182.1)

`bblanchon/pdfium-binaries` chromium/8206, x64 without V8, through `pdfium-render` 0.9.7, on the
same fixtures, the same 896 corpus pages against the same Poppler text, and the same hostile files.

| | pdftext + adapter | PDFium |
|---|---|---|
| Pages matching Poppler both ways (≥ 98% of words) | 79.8% | 79.7% |
| Pages under 90% word recall | 47 | 81 |
| Pages losing characters (< 90% char recall) | 38 | 33 |
| Open and one page, p50 / p95 / p99 / max | 2.4 / 18.4 / 36.2 / 209 ms | 3.4 / 11.4 / 37.4 / 220 ms |
| Form fan-out, 6 levels × 10 | 2.8 s, 264 MB | 5.9 s, 1.86 GB |
| Form fan-out, 7 levels × 10 | 26 s, 4.2 GB | killed after 60 s |
| Size | +258 KiB compressed | 8.07 MB DLL, 4.07 MB zipped |

- PDFium reads 28 of pdftext's 38 font-decoding pages, its one real advantage. It loses text on 23
  others: 15 pages rotated 90° (13–44% of their characters) and 6 cropped pages, where it drops
  text outside the crop box. That last part is right, and pdftext keeps such text, so the adapter
  drops letters wholly outside the crop box.
- On the fixtures it expands ligatures and orders Hebrew natively, but reverses each Arabic word,
  and a page both cropped and rotated gives no text at all (each alone is fine).
- No budget or cancellation either. It is C++ in our process, where a hostile file can corrupt
  memory that `catch_unwind` can't contain (Chrome sandboxes it); every Chromium security fix
  would mean a new signed DLL; and it brings 15 bundled components' licences.
- It loads from our buffer without a copy (`FPDF_LoadMemDocument64`); pdftext gets the same by
  Blaze holding `Arc<[u8]>`.

**Decision (owner, 2026-12-17).** No obvious advantage, so build Windows selection on pdftext.
Later the same day: the vendored copy is Blaze's own fork from now on, with no upstream
contributions or tracking (its author is one person with a four-day project). A rewrite was
weighed and declined: the defects found were fixable, and the remaining gaps (embedded font
encodings, CJK tables) cost the same in any implementation.
Extract when the pointer moves over a settled page or the Text tab opens, never while blazing by
keyboard. Guard hostile pages proactively, against attacks not yet seen as well as these.

### Windows selection on pdftext, 2026-12-17 (182.2–182.4)

**Built.**
- `crates/pb-decode/vendor/pdftext` (VENDORED.md, `blaze_patch.py`): pdftext 0.3.0 with a per-page
  budget and cancel flag, an open that shares Blaze's `Arc<Vec<u8>>`, and lexer bounds fixes.
- `pb_decode::pdf::text` (Windows): the page's text layer, as the evaluation found best: content
  order, a 0.10 em word gap, ligatures spelled out, right-to-left lines reordered, text outside the
  crop box dropped, boxes normalized with crop and `/Rotate`. It honours the original file's copy
  permission (`/P` bit 5; unreadable counts as no), opens only with passwords proven this session,
  and contains panics. Budget: 4M operators, 150k letters, 128 MiB decoded; over 60,117 real
  pages none was refused.
- `pb_app_core::pdf_text` (pure, platform-neutral): placement with the renderer's quadrants, hit
  testing, nearest char, selection with combining marks kept whole, merged highlights.
  `app_core_impl/pdf_text.rs`: the read starts when the pointer has moved over a page that has
  stayed 180 ms, or at once with the Text tab open; one worker, keyed by deck generation, item and
  page, so a late result for another document (an archive's other PDF at the same page number)
  is dropped. A press on text without Alt selects instead of panning; Edit ▸ Copy and Ctrl+C
  prefer the selection; the I-beam is `CursorKind::Text`.
- Windows shell: highlights at the accent's 32% under every panel; the context menu leads with
  Copy Text and its image item reads Copy Page as Image and always copies pixels; the Text tab
  shows a folded PDF text section with Copy, the selection hint and the image-text heading (the
  Mac's layout), or why there's no text; shortcuts panel rows; teardown drops the layer.
- `PB_TEXT_DIAG=1` prints key changes, reads, results and presses: counts and geometry, never text.

**Verified on Windows x64.** Full workspace clippy and tests (2,487) pass; 12 adapter tests, 7
pure and 8 core selection tests. In the app (debug build, ship features, scratch config, real
cursor input through `mouse_event` on a topmost window): dragging down the left of two columns
copied exactly `Left one\nLeft two\nLeft three` in both directions, with highlights on the three
lines; on a cropped page with `/Rotate 90`, and again after Rotate Right, the highlight sat on the
text and the copy read `Hello world`; opening the Text tab read the page at once and showed the
section; a copy-restricted RC4 file showed "This PDF doesn't allow copying its text." 100,000
fuzzed inputs to the vendored crate: no panics. `aarch64-apple-darwin` clippy is clean for
pb-decode, pb-app-core and pb-mac-ffi (compiled only).

**Not verified.**
- In the app: the context menu's Copy Text (muda's popup wasn't driven), the I-beam itself
  (screenshots don't show the cursor) and Alt-drag (covered by core tests only).
- Real documents in the app, release-build timing and memory while paging, and the installer size
  with the UI: 182.5.
- Lines mixing right-to-left and left-to-right text, and RTL selection highlights.
- Selection in a PDF opened from an archive, in the app (the stale-result rule is a core test).

**Cross-platform debt.** Mac: shared changes it should build and smoke-test, none meant to change
its behaviour. `CursorKind::Text` is new (the FFI maps it to "text", which Swift's default arm
shows as the arrow; the core never produces it there). `ContextMenuState` gained `pdf_page` and
`has_text_selection`, `TextPanel` gained `page_text` and `page_text_note`: the Mac ignores them.
`Action::Copy` now copies a core text selection first, which is always empty on the Mac (its
selection is PDFKit's in Swift). `set_dragging` asks the core's text layer first, also always empty
there. ARM64: rerun the workspace tests and the `pdf_text_corpus` budget check.

### Hardening, and in-process against a helper process, 2026-12-17 (182.2–182.6, Ember on Gremlin)

**For Rowan:** Gremlin received #182. Both of your findings against 66b36cac are covered: an inferred
gap wider than an em has no box (a gutter pans), and decoding now charges the meter before it
allocates (each filter stage capped by what is left, content and forms included). The selection
tolerance is unchanged (8 logical px). Next here: #185, Windows Thumbnails breadcrumbs.

**Why.** Codex reviewed 182.2–182.4 three times. Round 1 found crash paths a small file reaches
by being hovered over: a stack overflow from stray delimiters, `/Length` cycles and deep page
trees, and an aborted allocation from an object stream's `/N`. Round 2 found memory that got past
the first meter (glyph strings, uncharged copies, staging lists), cancellation gaps and layout
regressions. Rounds 3 to 5 narrowed the rest; what remains is listed below, in 182.7. VENDORED.md
lists every change to the fork.

**Built.**
- The fork: one meter over the whole read (memory, steps, 5 s, cancel), bounded recursion, counts
  checked against the data, filters capped by the meter, bounded glyph text, charged copies,
  resource dictionaries resolved once per content stream, the copy permission from the decryptor
  (`/P` vouched for by `/Perms` from revision 5, owner password first), text-only reads that build
  no paths. VENDORED.md.
- The adapter: Hebrew and Arabic by the Unicode bidi algorithm (logical- and visual-order writers),
  glyphs and graphemes never split (`PageText::joins`), even line-height boxes, no box for a gutter,
  no spurious space after a positioned accent, the page's aspect for nearest-char distances.
- The core: one reading thread at a time (a stopped read is waited for, abandoned after 10 s), the
  Text tab reads at once only when it opens, a stale layer is never hit, tinted or copied, focus
  loss ends a selecting drag, an Export preview hides the text, the file read is cancellable.
- The shell: highlights redraw when they change and show with no chrome, a release over a panel
  ends a drag, the Text tab's Copy says what it copies, the reader thread's panics print nothing.
- **A helper process**, the default reader (owner's decision below; `PB_PDF_TEXT=inprocess` for
  the other side of the A/B): `blazeviewer.exe --pdf-text-helper` reads in a Job Object (2 GiB cap,
  ends with the app); a crash, hang or runaway allocation ends only the helper. Timed by `PB_PERF`
  and `--metrics` per reader (a helper failure is marked as one), and by `pdf_text_bench`.
- Tests and tools: the hostile suite (crafted files for every crash path and bomb found, run on the
  test thread's small stack, panics failing them), a peak-memory test with a counting allocator,
  the `pdf_text_fuzz` example and `scripts/pdf-text-fuzz.ps1`, the `pdf_text` cargo-fuzz target,
  the corpus check now reading as the app does, the THIRD-PARTY-NOTICES entries and licence files
  for pdftext and its Adobe and Apache data (`release-windows.ps1` checks they ship).

**Verified (Windows x64, Gremlin).**
- Workspace fmt, clippy and tests; `aarch64-apple-darwin` clippy of pb-decode, pb-app-core and
  pb-mac-ffi (compiled only).
- Corpus (985 local PDFs, 60,117 pages, read as the app reads them): the only refusals are the 5
  pages over 65,536 characters (as on the Mac); the heaviest read charges 47 MB of 384 MiB and
  3.0 million of 30 million steps; p50 4.0 ms, p95 13.5, p99 17.7, max 99 ms (unchanged through
  round 5's fixes). Copy permission agrees with Poppler on all 123 encrypted files (25 restricted,
  98 allowed). Word agreement with Poppler, the evaluation's measure: 80.4% of 873 pages (79.8%
  before).
- Peak heap, measured (`pdf_text_memory`, which also fails on a caught panic): RunLength bomb
  276 MB, Flate-of-Flate 398 MB, long glyph names 33 MB, shared width arrays 99 MB, shared decode
  parameters 38 MB, nested forms under a megabyte of resources 39 MB, four million rectangles
  81 MB; all refused or harmless.
- Fuzzing (`pdf_text_fuzz`, generated attacks and mutated fixtures), 44,000 inputs in all, no crash
  in the reader. Pass 1, 8,000 (peak heap 585 MB). Pass 2, 18,000 after round 2's fixes: one crash,
  in the harness's own generator (fixed; a crash while making an input is now reported as the
  harness's). Pass 3, 18,000 after round 4's (peak 514 MB). Its slowest input, thousands of
  unclosed trailers, took 3.9 s a read, stopped only by the step budget: recovery now reads the last
  4096 trailers, the search for a missing `endstream` is charged, and the step budget is 30 million
  (ten times the corpus's heaviest read, about half a second of work) instead of 200 million. The
  three slowest inputs of passes 2 and 3 now take 0.4 to 0.75 s a read.
- In-process against the helper (`pdf_text_bench`, 984 documents, the two alternated):

  | | in-process p50 / p95 / p99 | helper p50 / p95 / p99 |
  |---|---|---|
  | paging (4,916 pages) | 1.61 / 9.9 / 20.5 ms | 1.96 / 10.7 / 21.5 ms |
  | browsing (984 first pages) | 1.46 / 11.9 / 27.1 ms | 2.08 / 15.3 / 30.7 ms |

  (Rerun after 182.7's changes; within a few tenths of a ms of the run before them.)

  The helper adds about 0.4 ms a page when paging and a few ms at p95 when a new document is sent;
  a fresh helper's first read takes about 16 ms (the app's DLLs load). All of it sits behind the
  180 ms settle. The two readers returned the same result on every page, and the helper never
  failed. Its real cost is memory: it holds its own copy of the document, where in-process shares
  the app's buffer. In the app with no override (release build, the T key posted to the window),
  the helper started as the app's child, the first page's text landed 31.6 ms after the request
  (the read itself 2.8 ms), and no process was left after the app closed.
- Codex rounds 1 to 7. The service's cyber filter blocks a review that reads the parser's
  decryption and the hostile tests, so from round 5 the reviews read the non-test code, and round
  6 was split: the path bar (#185) alone, and the threading and present-hold changes alone; the
  fork's encryption changes in 182.7 were reviewed here, by hand. Round 6's threading findings are
  fixed: the hold's 100 ms bound kept across page changes (paging restarted it), a hold only for a
  highlight the overlay shows (a new selection held the picture for nothing), the drain bounded
  and a queued error taken as the helper's end, no answer accepted past the deadline, a helper
  started for a read cancelled meanwhile stopped, the worker-count test waiting for the slot.
- Fuzz pass 4, after 182.7: 9,000 inputs, no crash, slowest 0.55 s a read (peak heap 512 MB).
  53,000 inputs in all.
- 182.5, Windows x64 (Gremlin): `unicode-segmentation` adds nothing measurable to the release
  binary (a build with the grapheme pass stubbed out differed by 3 KB, alignment noise). Memory,
  release build, three PDFs from the corpus (115 MB, 6 MB, 18 MB): the app's private memory is the
  same with or without a text read (387 to 414 MB, noise); the helper holds the document plus about
  7 MB (13 MB after reading the 6 MB one, 24 MB after the 18 MB one), until 30 s idle. Request to
  result in the app: 33 and 27 ms through the helper (start 3.9 ms, sending 6.3 MB 15.5 ms, 18 MB
  5.7 ms), 16 and 8 ms in-process, all inside the 180 ms settle. Navigation is unchanged: nothing
  is read while pages turn (`blazing_by_keyboard_reads_no_text`). The no-trace test passes; the
  helper reads its document from a pipe and writes nothing, and Windows Error Reporting keeps the
  heap out of any report of it. The help overlay already lists Drag, Alt+Drag and Copy for PDF
  text on both platforms.

**Codex rounds 4 and 5 (2026-12-17, later).** Round 3's items are fixed or narrowed: retained
copies are charged when kept and refunded when dropped (`guard::refund`), so a form drawn thousands
of times isn't refused; limits that returned partial text refuse (forms past 12, `/Prev` past 4096,
dictionaries past 65,536 keys, more than 16 filters); a positioned mark no longer hides the space or
break after it, in linear time; a glyph that is only whitespace collapses before layout allocates.
The helper: request ids, a writer thread so the deadline and cancel cover sending, a bounded
response channel, a mandatory Job Object, the old document released before the next is read, a
dead idle helper replaced, passwords only to a read that needs them, no fall back to in-process when
the helper was chosen, retirement after 30 s idle (scheduled in the wake). The benchmark checks that
both readers return the same result and fails otherwise: 0 disagreements, 0 helper failures over
5,900 page pairs. Codex audited every refund and found none that gives back more than was charged.
Fixed from round 5: the size pre-check counts a run of space glyphs once (a page of letters
separated by 65,000 spaces read as too complex), a narrow glyph that isn't a mark advances the
pen, each AES-256 key path checks only its own wrapped key, inline fonts go with the run that made
them and their encoding's strings are charged, a filter's resolved arrays are charged while held,
and a helper failure reaches the app's timing.

**Codex round 5's list, worked through (subtask 182.7, 2026-12-17 evening).**
1. Reading threads are counted (`pdf_text::Worker`, kept across pages) and capped at two
   (`MAX_WORKERS`: the page's read and one given up on). Past the cap the next read waits and
   retries every 250 ms rather than starting a thread. A read that runs past `JOB_LIMIT` (20 s: a
   file that never finishes loading) is given up: the page goes without text and its thread keeps
   its place until it ends. Retirement needs only the helper's own lock, so a read still loading
   its file no longer keeps the last document in the helper alive, and only a read that reached
   the helper counts as its use. Tests for each.
2. One absolute deadline per logical read, its password retry included (`text_helper::deadline`);
   a start that took the time left sends nothing; answers already waiting are drained before a
   request, so none can be taken for it; a transport failure while cancelling reports Cancelled.
   Still synchronous: starting the process itself (`CreateProcess`), rare and short.
3. The inflated data is charged before the PNG predictor reserves its output; the meter reports
   its peak (`Spent::peak`, which the corpus check now prints); an inline font's charge is given
   back when its run ends. Still cumulative, erring high: parsed objects and decoded stages aren't
   refunded when freed.
4. A cross-reference section whose rows can't be read still contributes its encryption claim
   (`section_claims`, for the chain and a hybrid file's stream); a test fails without it.
   Still open: compressed objects in a recovered encrypted file are indexed before decryption
   (their text is lost, nothing is exposed).
5. Passwords: the buffer that sends them is sized exactly (a grown one left unwiped copies), the
   helper reads them straight into wiped buffers from an unbuffered handle on stdin (std's `Stdin`
   buffer kept them), and the revision 6 key derivation wipes its scratch. The helper also sets
   Windows Error Reporting to no UI and no heap for itself, and its Job Object ends it on an
   unhandled exception: a crash shows no dialog and its report doesn't carry the document's text.
6. The stale highlight frame: the shell reports what its overlay drew
   (`pdf_text_overlay_drawn`), and `draw` holds a present whose highlight the overlay doesn't
   show yet (`pdf_text_hold_present`), for at most `OVERLAY_WAIT` (100 ms). A zoom or page turn
   with a selection costs at most a refresh of latency instead of a misplaced highlight.

**Not verified.**
- The new highlight behaviour and the forgiving presses, by hand (my scripted clicks moved the
  owner's pointer in a shared Remote Desktop session, so they stopped; posted clicks don't reach
  egui). White screen captures are environmental: they happen while the owner's Remote Desktop
session is disconnected (checked 2026-12-17: a build that captured fine earlier came out white
once `query session` showed the session disconnected).
- Right-to-left text in real documents (fixtures only); paragraph direction is a majority vote.
- ARM64 interactive checks (automated results in the December 18 handoff).
- The website's PDF guide (blazeviewer.app/docs/pdf/): its source isn't on Gremlin. Suggested
  text: "On Windows, drag over a page's text to select it, then press Ctrl+C or right-click and
  choose Copy Text. Hold Alt to pan over text instead. The Text tab shows the page's own text above
  any text found in the image. A page's text is read in a separate process, only once you point at
  the page or open the Text tab, so flipping through documents stays as fast as before. Copying is
  off for a PDF whose permissions forbid it, unless you opened it with its owner password."
- A helper crash in practice (no dialog, no heap in the report): not provoked; the flags are
  Windows' documented behaviour.
- The helper on a slow disk or a 1 GiB file; Defender's effect on its start; the helper in an
  installed (Velopack) build, where `blazeviewer.exe` runs from the install folder.
- Selection and highlights by hand with the helper as the default, and the held present: zoom or
  turn a page with a selection and watch for one frame of highlight in the old place (there
  should be none), and for the picture lagging (at most a refresh).

**Decision (owner, 2026-12-17).** The helper is the default: it "barely adds any overhead and is
the more robust architecture". `PB_PDF_TEXT=inprocess` reads in the app, for measuring. Its costs:
about 0.3 ms a page paging, 0.6 ms browsing, 1 to 4 ms at p99, about 16 ms for a fresh helper's
first read, and a second copy of the document while the helper holds it (released after 30 s idle).

**Cross-platform debt (Mac).** Build and smoke tests passed at `b014678e` as recorded above.
`PageText` gained `joins` and `aspect`; `TextPanel.page_text` is now `Option<Arc<str>>`;
`ContextMenuState` and `CursorKind::Text` as before. A long `cargo fuzz run pdf_text` on the Mac
(`-rss_limit_mb=1536 -timeout=20`, seeded with `crates/pb-decode/tests/fixtures/text`) is owed. From 182.7 (compiled for `aarch64-apple-darwin` here, not run): `AppCore::draw` now
first asks `pdf_text_hold_present`, which never holds on a shell that doesn't report its overlay
(the Mac doesn't); `TextState` gained `workers`, `at_capacity`, `overlay_drawn` and
`overlay_wait`; `ReadTiming` gained `contacted`. None of it should change the Mac's behaviour.
