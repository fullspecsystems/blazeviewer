# PDF pages — plan (task #180)

Owner request, 2026-12-16: *"at least the bare minimum PDF support so that a folder of images
mixed with PDF doesn't just skip over PDF."* Mac first, with the Windows port kept a small,
separate job; Linux pending.

## What "PDF support" means here

Blaze shows a PDF's pages as **pictures**. It is not a PDF reader.

- **In:** page 1 as the PDF's face in the deck, drawn sharp at any zoom; later every page,
  blazed through like any deck; then password-protected PDFs.
- **Out:** text selection, search, links, form filling, annotation editing, outlines, printing,
  PDF JavaScript. Preview, Acrobat and the browser do those.

Today PDFs are invisible. `pb_decode::is_supported_extension` doesn't list `pdf`, so the scanner
skips them, and two tests say so on purpose: `the_archive_predicate_unions_images_and_video_containers`
(`pb-app-core/src/scan.rs`) and `vector_extensions_are_svg_and_dxf` (`pb-decode/src/vector.rs`).
Both flip in phase 1.

## Decisions

### D1. The operating system draws the page

| Platform | Renderer | Download cost |
|---|---|---|
| macOS | **Core Graphics** (`CGPDFDocument` + `CGContextDrawPDFPage`), the engine behind Preview. Hand-rolled FFI in the style of `imageio.rs`, no new crates. | none |
| Windows | **`Windows.Data.Pdf`** (WinRT, Windows 10 and 11), through the `windows` crate we already use. | none |
| Linux | pending (below) | — |

When Linux comes up, the candidates are **PDFium** (BSD-3; the `pdfium-render` crate plus a
prebuilt library of a few MB) or a pure-Rust renderer if one has matured by then (hayro was the
one to watch). Not poppler (GPL) and not MuPDF (AGPL): neither can ship under our LGPL discipline
(root `CLAUDE.md`, *Licensing*).

Rejected: writing our own renderer (fonts, transparency groups, shadings, JBIG2 and JPEG 2000
images… a project in itself), and embedding Chromium, whose PDF viewer *is* PDFium: well over
100 MB to get a library of a few MB.

**Accepted trade-off:** the OS parser runs in our process, unsandboxed. A hostile PDF that
crashes Core Graphics crashes Blaze, and `catch_panics` can't catch a crash in C. It is the
parser Preview, Safari and Quick Look use, so it is well hardened, but it is not ours to fuzz.

### D2. A PDF is an image item, not a new item kind

`pdf` is routed by extension in `decode_named_bytes`, beside SVG and DXF, and the item stays
`LibraryItemKind::Image`. So everything that already works for an SVG works for a PDF without new
code: prefetch, thumbnails (a byproduct of the decode), the Info panel, Export, and PDFs inside
archives (a PDF in a `.cbz` shows page 1). It also means the trap in `pb-app-core/CLAUDE.md`
("a new `LibraryItemKind` must opt *out* of byte reads") never comes up. A many-page PDF stays an
image item in phase 2 as well: only what `P` does changes.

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
  page's natural size is in points (72 per inch: US Letter is 612 × 792), which is what the Info
  panel reports and what a decode with no fit box draws. Showing inches or millimetres instead is
  polish for later. Don't use `CGPDFPageGetDrawingTransform`: it never scales a page *up*.
  Compute the transform ourselves (pure, tested).

### D5. A shared core, and a thin backend per operating system

This is what keeps the Windows port small. `pb-decode/src/pdf/`:

- **`mod.rs`, shared by every platform:** the decode entry, fit sizing, the page geometry (crop
  box and rotation → upright size; a UV region → a rectangle in page space), how errors read, and
  the `VectorPicture` hook. All pure, unit-tested on every platform, Linux CI included, against a
  fake backend.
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
  }
  ```

- **A stub** on platforms with no backend, which answers `Unsupported`, so the shared code builds
  everywhere and `is_supported_extension("pdf")` stays false there.

Everything above the trait (which page, what size, which region, what the Info panel says, how
errors read) is shared. The Windows port is "implement four methods, flip the cfg".

### D6. Bytes in RAM, nothing on disk

The document is opened from the bytes the decode path already holds (a `CFData` on macOS, an
`InMemoryRandomAccessStream` on Windows), never from a temp file. Drawing a page runs no PDF
JavaScript and follows no links. The no-trace test gets a PDF case, and phase 1 watches file
activity (`fs_usage`) while drawing the corpus, the way the Quick Look gate does, to see whether
Core Graphics writes anything (font caches are the thing to look for).

### D7. Quick Look stays Apple's

Our Quick Look extension does not claim PDF. macOS's own preview already pages, selects and
searches. `pdf` stays out of `packaging/macos/Info-quicklook.plist` and `PreviewKind.table`.

### D8. Blaze is an alternative PDF app, never the default

- **Mac:** a `CFBundleDocumentTypes` entry in `packaging/macos/Info-swift-host.plist` for
  `com.adobe.pdf`, role `Viewer`, rank `Alternate` (like the Image and CAD Drawing entries), so
  Blaze shows up in Open With and accepts drops while Preview stays the default.
- **Windows:** "Open with" only, like `DRAWING_EXTS` in `pb-app/src/default_app.rs`.

## Phases

### Phase 1 — Mac: PDFs show up (the bare minimum)

1. `pdf/mod.rs` and `pdf/cg.rs` per D5. Route `pdf` in `decode_named_bytes`. Add it to
   `is_supported_extension` under `cfg(target_os = "macos")` (Windows joins in phase W) and to
   `is_vector_extension`.
2. `VectorPicture` gains a `Pdf` kind (the open document and its page 1), so zoom redraws sharp.
3. Codec "PDF". The Info panel shows the page size from D4.
4. **Locked PDFs:** one that needs a password to open shows a note rather than an error
   (`DecodeError::NothingToShow`, the way an OpenSCAD parts library does), something like "This
   PDF is password-protected." A PDF with only an owner password (print or copy restrictions)
   opens normally, since an empty password unlocks it for viewing.
5. **Mac host:** add `pdf` to the Open panel's list (`CoreModel.swift`, beside `dxf`/`dwg`) and the
   document type from D8.
6. **Tests:**
   - Geometry unit tests on every platform.
   - macOS decode tests over fixtures written by a tiny PDF writer in the tests (a PDF is text plus
     byte offsets; no fixture tool needed): one page; `/Rotate 90`; a CropBox inside the MediaBox;
     a page with no background (must come out white); two pages (the face is page 1); truncated
     and garbage bytes (an error, no crash).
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
9. **Cross-check** the winit shell from the Mac before pushing (`pb-decode` is shared), and add a
   CHANGELOG line under Unreleased, such as "PDFs now show in the folder as their first page (Mac)."

### Phase 2 — Mac: every page

`P` on a PDF with more than one page shows its pages as a deck, the way `P` enters an archive:
Space and Backspace turn pages, holding a key blazes through them, the thumbnail strip shows pages,
and `Alt+Up` goes back to the folder. A one-page PDF has nothing to enter.

What this phase has to design:

- **The affordance.** The face needs to know the page count, so the decode carries it
  (`DecodedImage` or the item's cached facts). Then: the play-hint pill (kind `3` is free since
  archives moved to the door card) or a door-card treatment. Decide with the owner on screen.
- **The source.** A page source (`ItemSource`) whose items are the pages. The gap in the seam:
  `ItemSource` hands the decoder bytes plus a name, but a page is a document plus an index.
  Recommended: an `ItemSource::page(i) -> Option<u32>` method (default `None`) carried through to
  the decode as the page to draw, with `bytes(i)` returning the whole document. That's a copy per
  decode, but a 20 MB PDF copies in a few milliseconds: measure before optimizing (the
  optimization is a document kept open per worker). Don't put the page number in the name: the
  name has to end in the real extension, and parsing names is fragile.
- **Entering** goes through `open_plan`, as for archives, so progress and errors behave the same.
  Only a PDF on disk can be entered. A PDF inside an archive shows page 1 only, just as a ZIP
  inside a ZIP can't be entered.
- **Bonus:** the same page seam is how multipage TIFF (a known v1 limit) could show its other
  pages later.

### Phase 3 — Mac: password-protected PDFs

Reuse the archive password flow: the Password dialog, and the session password cache
(`AppCore::archive_passwords`: `SecretString`s, zeroized at teardown, never written to disk), tried
automatically so a folder of statements with the same password asks once. Ask only on an explicit
action (`P`, or a click on the note), never while blazing. Prefetch may use a cached password but
never prompts.

### Phase W — Windows

Only `pdf/winrt.rs` and three lists. Everything from phases 1 to 3 is shared.

- `Windows.Data.Pdf` through the `windows` crate (add the `Data_Pdf` and `Storage_Streams`
  features): bytes → `InMemoryRandomAccessStream` → `PdfDocument::LoadFromStreamAsync` (the
  overload with a password for phase 3); `PageCount`; the crop box from `PdfPage.Dimensions` and
  `PdfPage.Rotation` (check the units: some of these are DIPs, not points); then
  `RenderToStreamAsync` with `PdfPageRenderOptions` (`SourceRect`, `DestinationWidth`/`Height`,
  a white `BackgroundColor`, and `BitmapEncoderId` set to BMP so it doesn't spend time on PNG
  compression), read back to RGBA through WIC as `wic.rs` does. Block on the async calls on the
  decode worker, never the event loop, with the COM/WinRT setup `wic.rs` already does per worker.
- If the encode-and-decode round trip shows up in the timings, the escalation is
  `IPdfRendererNative` (`windows.data.pdf.interop.h`), which draws straight into a Direct2D context.
- Add `pdf` to `is_supported_extension` under `cfg(windows)`, to `IMAGE_FILTER_EXTS`
  (`pb-app/src/main.rs`), and as "Open with" only in `default_app.rs`.
- Built and checked on the Windows box: the corpus timings, the no-trace test, Open With.

### Linux — pending

`pdf` stays unadvertised on Linux, so scans skip it there as they do today, until a renderer is
chosen (D1).

## Handoff

**Verified:** nothing has been built; this is a plan. The code facts it rests on were checked on
2026-12-16 against `main` at `cd1358d8`: where `pdf` is excluded (the two tests above), the routing
in `decode_named_bytes`, `is_supported_extension`, `VectorPicture` and its one consumer
(`pb-app-core/src/vector_detail.rs`), `full_res_eligible`'s vector rule, the scan predicates, the
Mac document types and Open panel list, the Windows picker list and `DRAWING_EXTS`, and that the
Quick Look types list has no PDF.

**Not verified:**
- Whether `CGContextDrawPDFPage` draws annotation appearances (phase 1, item 8).
- The units of `Windows.Data.Pdf`'s page boxes (phase W).
- Whether Core Graphics writes anything to disk while drawing (D6).

**Decisions / corrections:** D1–D8 above. Owner, 2026-12-16: Mac first; keep the Windows backend
simple to add later; Linux pending.

**Cross-platform debt:** none yet. Phase 1 is Mac-only on purpose (`pdf` gated to macOS); when it
lands, record here that Windows still skips PDFs until phase W.

**Claimed:** nobody.
