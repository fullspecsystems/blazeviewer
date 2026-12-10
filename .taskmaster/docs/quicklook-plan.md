# Quick Look previews (task #172): implementation plan

**Status:** rev 1 (Mac session, 2026-12-09), written for review. **Review status:** rev 1 → Codex
(gpt-6.2-astra, xhigh, read-only) → rev 2.

**Owner request (2026-12-09):** "a quick look extension that can fill in the gaps for stuff macos
doesn't support would be fantastic. It does handle stl files but not much else for 3d files." On
packaging, the owner chose **one shared copy of the Rust core** for the app and the extension, after
seeing the measured cost of shipping the readers twice (below).

## 1. Goal and non-goals

**Goal.** Press space on a DWG, DXF, 3MF or STEP file in Finder (and PSDs with no composite image,
if Quick Look lets us) and see the drawing or model, drawn by the same readers Blaze Viewer uses.
Fill the gaps; never compete with Apple's previewers for what macOS already shows.

**Non-goals, decided:**

- **No thumbnail extension.** Quick Look thumbnails are written to a persistent system cache
  (`com.apple.QuickLook.thumbnailcache`, confirmed 2026-11-23, see `3d-models-plan.md` § Libraries,
  *Ruled out*). A thumbnail extension would make Finder record every DWG and 3MF a user browses.
  Second Directive: no.
- **No `.scad`.** A sandboxed extension can't run the user's OpenSCAD or read the files a design
  includes, and builds take 0.2–1.4 s. (A `.scad` must never reach `decode_named_bytes` from the
  extension at all: that path would try to launch OpenSCAD. See §4.2's allow-list.)
- **No video, no archives in v1.** CBZ/CBR first pages and QOI are cheap candidates for later
  (§9); video is not.
- **No Windows counterpart in this task.** An Explorer preview handler is a separate decision
  (§8). Windows and Linux builds must come out of this task byte-for-byte unchanged.

## 2. What is already known (measured 2026-12-09 unless dated)

| Fact | Source |
|---|---|
| Apple's `SceneKitQLPreviewExtension` claims **`public.3d-content`**, so it covers STL and OBJ and anything that conforms. | its `Info.plist` |
| On this Mac `.3mf`/`.step` resolve to Bambu Studio's `com.bambulab.3mf`/`com.bambulab.step`, which conform only to `public.data`, so SceneKit doesn't claim them. On a Mac without Bambu they resolve to Blaze's imported `io.3mf.3mf`/`org.iso.step`, which **do** conform to `public.3d-content`, so SceneKit and we would both match. | `UTType` probe |
| `.dxf`/`.dwg` resolve to Blaze's imported `com.autodesk.dxf`/`com.autodesk.dwg`; no installed extension claims them. | `UTType` probe, `pluginkit` |
| `.psd` is `com.adobe.photoshop-image`, which conforms to `public.image`: Apple's built-in image preview handles composited PSDs. | `UTType` probe |
| A third-party preview extension **can** claim dynamic UTIs (QLMarkdown claims several `dyn.*` types). | its `Info.plist` |
| A data-based preview extension (`QLIsDataBasedPreview`) is what QLMarkdown ships; macOS 12+. Blaze's floor is macOS 14. | `Info.plist`, ADR-021 |
| Extension-only Rust, as a standalone binary: **13.6 MB unpacked, ~5.9 MB on the DMG** (DXF/DWG, 3MF/OBJ/STEP, PSD readers). Every pure-Rust reader: 15.3 MB / ~6.6 MB. acadrust alone is ~3.5 MB of code. | arm64 release probes, UDZO |
| The shipped 0.6.0 main binary is 42 MB; the next DMG is ~31 MB. | `/Applications`, `3d-models-plan.md` |
| The Mac app is **not sandboxed**: Developer ID, hardened runtime, no entitlements (`release-macos.sh`). An app extension **must** be sandboxed. | `release-macos.sh` |
| The DXF reader reads from bytes only and draws text with its own built-in simplex font (no system fonts); drawings are drawn on an opaque dark sheet. Models render on a transparent background with colours from two process-wide atomics (`MODEL_COLOR`, `CUT_COLOR`) the app sets from Settings. | `pb-decode/src/dxf`, `model.rs` |

**Not yet known** (Phase 0 answers these): whether a preview extension's output is ever persisted
by Finder or Quick Look; which extension wins when ours claims an exact type and SceneKit claims its
parent, and when ours and Apple's built-in image previewer both claim PSD; the memory and time
limits Quick Look imposes on preview extensions; whether a sandboxed `.appex` loads a dylib from its
containing app's `Contents/Frameworks` in both the ad-hoc dev build and the Developer ID release.

## 3. Shape

```
Blaze Viewer.app/Contents/
  MacOS/Blaze Viewer                 Swift host (links the core dynamically; no Rust inside)
  Frameworks/
    libpb_mac_ffi.dylib              THE Rust core: AppCore + every reader + the preview entry point
    libavcodec.*.dylib …             pinned LGPL FFmpeg, as today (now a dependency of the core)
    Sparkle.framework
  PlugIns/
    BlazeQuickLook.appex/Contents/
      MacOS/BlazeQuickLook           tiny Swift extension; links the core dylib; no Rust inside
      Info.plist                     NSExtension: com.apple.quicklook.preview, data-based
```

One copy of the Rust core on disk, loaded by both processes. The extension's own executable holds
only Swift glue, so the extension costs well under 1 MB of download (to be measured, §6).

## 4. Design

### 4.1 The shared core: `pb-mac-ffi` as a dylib

Today `pb-mac-ffi` builds as a `staticlib` (+ `rlib`); `create-package` (swift-bridge-build)
wraps the `.a` in an xcframework-backed SwiftPM package `PbMacFfi`, and `build-swift-host.sh`
passes the FFmpeg link flags at `swift build` time because a staticlib carries none.

Change:

1. **Build the cdylib from the Mac script only:**
   `cargo rustc -p pb-mac-ffi --release --target aarch64-apple-darwin --crate-type cdylib
   $FEATURE_ARGS -- -C link-arg=-Wl,-install_name,@rpath/libpb_mac_ffi.dylib
   -C link-arg=-Wl,-rpath,@loader_path`. `Cargo.toml`'s `crate-type` is **not** touched, so
   Windows/Linux workspace builds (where `pb-mac-ffi` is an empty crate) don't change.
2. **FFmpeg links into the core, not the app.** `ffmpeg-sys-next`'s `rustc-link-lib` directives
   now apply at the cdylib link, so `FF_LINK_ARGS` leaves the `swift build` line. In the release
   build (`--bundle-ffmpeg`) the pinned FFmpeg is found through the existing `PKG_CONFIG_LIBDIR`
   pin; the core's `@loader_path` rpath resolves the `@rpath/libav*.dylib` names beside it.
3. **Swift links the dylib.** Two options; the Phase 1 spike picks one:
   - **(A, preferred)** Replace the xcframework binary target with a plain SwiftPM **C module
     target** (swift-bridge's generated headers + a `module.modulemap`) and a Swift target for
     the generated glue (including today's `@retroactive` patch), and link with
     `-Xlinker -L<target dir> -Xlinker -lpb_mac_ffi` at `swift build`, exactly the way
     `FF_LINK_ARGS` works today. A small in-repo packager replaces swift-bridge-build's
     `create_package`. ld64 prefers `.dylib` over `.a` in the same directory, so the static
     revert lever (below) passes the `.a` by full path, never `-l`.
   - **(B)** Keep `create_package` and feed it the `.dylib` (`xcodebuild -create-xcframework
     -library` accepts dylibs). Less code if SwiftPM links a dylib inside an xcframework
     cleanly; that is the open question.
4. **Embed it.** `build-swift-host.sh` copies the dylib into `Contents/Frameworks` (the app
   already has `-rpath @executable_path/../Frameworks`). The Frameworks guard loop (every item
   there must name its licence) gains an "own code" case: the core's third-party crates are
   already covered by `THIRD-PARTY-NOTICES.md` and `licenses/`.
5. **FFmpeg bundling follows the core.** `bundle-ffmpeg-macos.sh` currently rewrites and audits
   the **app executable's** load commands (`BIN=…/MacOS/…`). After this change the app executable
   has no FFmpeg dependency; the script must rewrite and audit `libpb_mac_ffi.dylib` (and audit
   the `.appex` executable's closure). **The CLAUDE.md "Homebrew trap" audit (`otool -L` on the
   main executable) would then pass vacuously** — it must check the core dylib and the `.appex`
   too, in CLAUDE.md, `release-macos.sh` and the `cutting-a-release` skill.
6. **One Rust runtime per process.** Nothing else in the app or the extension may statically
   link Rust (two copies of `std`, two sets of globals such as `MODEL_COLOR`). Guard in the build
   script: fail if `nm` finds Rust symbols (e.g. `rust_begin_unwind`, `__rust_alloc`) in either
   Swift executable.
7. **Revert lever (house rule 3).** Keep the static build behind `build-swift-host.sh
   --static-core` (the old `.a` + xcframework path, unchanged) until one release has shipped on
   the dylib and the owner has used it; the Handoff names when to delete it.

**Performance expectations** (to be measured in Phase 1, not assumed): hot paths (decode, upload,
render, key → photon) never cross the Swift/Rust boundary and are unchanged; each Swift→Rust call
gains one indirect branch through a stub; there is no cross-language LTO today to lose (rustc still
runs thin LTO over the Rust graph when it links the cdylib, exactly as for the staticlib); launch
gains one image for dyld to map and bind, on top of the six `@rpath` images already loaded.
Thread-locals in a Mach-O dylib use the same `tlv_get_addr` path as in an executable.

### 4.2 Preview logic: `pb-app-core/src/file_preview.rs`

A pure module (where-code-goes step 1: a function of its arguments, testable without an
`AppCore`). Shell-neutral on purpose: an Explorer preview handler would call the same function.
No `app_core_impl/` half, because `AppCore` never calls it — the two-halves rule is about modules
`AppCore` owns; state that in the module doc so nobody adds one by reflex.

```rust
pub struct PreviewImage {
    pub width: u32,
    pub height: u32,
    /// Premultiplied RGBA8, tightly packed (CoreGraphics' kCGImageAlphaPremultipliedLast).
    pub rgba: Vec<u8>,
    /// The pixels' colour profile; empty means sRGB.
    pub icc: Vec<u8>,
    pub codec: &'static str,
}

pub enum PreviewError { Unsupported, TooLarge, Decode(String) }

/// Whether `ext` (lowercase, no dot) is one the preview surface takes. THE allow-list:
/// dxf, dwg, 3mf, step, stp (+ psd if Phase 0 allows). Never scad.
pub fn previewable(ext: &str) -> bool;

/// Render `bytes` (a file named `name`) to fit inside `max_w` x `max_h` pixels.
pub fn render(name: &str, bytes: &[u8], max_w: u32, max_h: u32) -> Result<PreviewImage, PreviewError>;
```

- `render` refuses anything not `previewable` **before** calling into `pb-decode`, then calls
  `pb_decode::decode_named_bytes(name, bytes, Some(FitBox{..}), allow_preview = false)`.
  `allow_preview = false`: a DWG's saved preview picture is ~256×100, too small for Quick Look's
  window. (Quick Look shows one reply; there is no refinement ladder here.)
- **Colour.** For the formats in scope the decode is `PixelFormat::Rgba8` with an identity
  `ColorTransform`. Anything else (a PSD with a profile, a future HDR format) goes through the
  export pipeline's existing CPU path — `pb_decode::export::export_source_from_decoded` then
  `pb_encode::prepare` to 8-bit with its profile — so `icc` is never a lie. Debug-assert and test
  the identity case per format.
- **Alpha.** Confirm `DecodedImage`'s alpha convention per format and premultiply here if it is
  straight; CoreGraphics bitmaps are premultiplied.
- **Bytes in, never paths.** `name` is the file name (routing only); the extension reads the
  file. Nothing here touches the filesystem, so the privacy audit stays a grep.
- **Model look.** The extension can't read the app's Settings (sandbox), so models use the
  defaults the atomics start with. Sharing the user's model colour via an App Group is a later
  option (§9), not v1.

### 4.3 The C ABI: `pb-mac-ffi/src/preview.rs`

A plain C ABI beside the swift-bridge surface, so the extension needs no swift-bridge glue:

```c
// pb_preview.h
typedef struct {
    uint8_t *rgba; size_t rgba_len;
    uint8_t *icc;  size_t icc_len;      // icc_len == 0: sRGB
    uint32_t width, height;
} PbPreview;

// 0 = ok; 1 = unsupported; 2 = too large; 3 = could not read. On 0, release with pb_preview_free.
int32_t pb_preview_render(const char *name_utf8, const uint8_t *bytes, size_t len,
                          uint32_t max_w, uint32_t max_h, PbPreview *out);
void    pb_preview_free(PbPreview *p);
```

`catch_unwind` around the body (the decoders already `catch_panics`; this is the FFI's own
belt-and-braces, since unwinding out of `extern "C"` aborts). Null/invalid UTF-8/zero-size inputs
return an error, never UB. Buffers are allocated by Rust and freed by Rust.

### 4.4 The extension

- **Target:** a SwiftPM `executableTarget` `BlazeQuickLook` in `mac/Package.swift` with a C
  module target `PbPreviewC` (`pb_preview.h` + modulemap). It does **not** depend on `PbMacFfi`.
  Linker flags: `-application_extension`, `-rpath @executable_path/../../../../Frameworks`, and
  the same `-L … -lpb_mac_ffi` as the app.
- **Entry point:** SwiftPM can't build an `.appex`, but it builds executables, and
  `build-swift-host.sh` already hand-assembles the app bundle from one. The extension is the same
  pattern. The entry is Foundation's `NSExtensionMain`: either a `main.swift` trampoline
  (`@_silgen_name("NSExtensionMain")` then `exit(NSExtensionMain(argc, argv))`) or
  `-Xlinker -e -Xlinker _NSExtensionMain` with no `main.swift`. Phase 0 picks whichever
  `pluginkit` and Quick Look accept.
- **Principal class:** `PreviewProvider: QLPreviewProvider, QLPreviewingController`
  (`NSExtensionPrincipalClass` = `BlazeQuickLook.PreviewProvider`; the module name is the target
  name).
  ```swift
  func providePreview(for request: QLFilePreviewRequest) async throws -> QLPreviewReply {
      let url = request.fileURL
      let bytes = try Data(contentsOf: url, options: .mappedIfSafe)
      let px = try await render(name: url.lastPathComponent, bytes, max: targetPixels())
      let image = try makeCGImage(px)            // premultipliedLast, sRGB or the ICC space
      return QLPreviewReply(contextSize: pointSize(of: image), isBitmap: true) { ctx, _ in
          ctx.draw(image, in: CGRect(origin: .zero, size: pointSize(of: image)))
      }
  }
  ```
  `render` runs the C call off the cooperative pool (a detached task or a dedicated queue) and
  checks `Task.isCancelled` before and after. The Rust work itself isn't cancellable; accepted in
  v1, revisited if Phase 4 shows wasted work when users arrow through Finder.
- **Render size.** A data-based reply is one static bitmap that Quick Look scales; a full-screen
  Quick Look of a drawing would blur. v1: fit into a **2560 px** long edge (≤ 26 MB RGBA at worst)
  and report it as 1280 pt. Phase 4 sets the final number from memory and sharpness. A PDF reply
  for drawings (sharp at any zoom) is §9.
- **`Info.plist`:**
  - `CFBundleIdentifier` `ca.fullspec.BlazeViewer.QuickLook` (must be prefixed by the app's);
    `CFBundlePackageType` `XPC!`; `CFBundleExecutable` `BlazeQuickLook`; versions substituted in
    lockstep with the app's, by the same `sed`; `LSMinimumSystemVersion` 14.0;
    `CFBundleDisplayName` "Blaze Viewer" (what System Settings ▸ Login Items & Extensions ▸ Quick
    Look lists).
  - `NSExtension`: `NSExtensionPointIdentifier` `com.apple.quicklook.preview`;
    `NSExtensionAttributes`: `QLIsDataBasedPreview` true, `QLSupportsSearchableItems` false,
    `QLSupportedContentTypes`: `com.autodesk.dwg`, `com.autodesk.dxf`,
    `org.libreoffice.dxf-document`, `io.3mf.3mf`, `com.bambulab.3mf`, `org.iso.step`,
    `com.bambulab.step` (+ `com.adobe.photoshop-image` only if Phase 0 shows it doesn't take over
    every PSD from Apple). The same UTIs the app's document types already list.
- **Entitlements (the extension only):** `com.apple.security.app-sandbox` = true and nothing
  else. Quick Look hands the extension read access to the previewed file. No
  `network.client`: the sandbox makes egress impossible, which enforces the Second Directive
  rather than promising it.
- **Logging:** durations only, via `os_signpost`/`Logger` with no file names, paths or sizes
  that could identify a file. No `UserDefaults` writes.

### 4.5 Bundle, signing, registration

- `build-swift-host.sh`: after the app executable, assemble
  `Contents/PlugIns/BlazeQuickLook.appex/Contents/{Info.plist,MacOS/BlazeQuickLook}`; ad-hoc sign
  it **with** `packaging/macos/BlazeQuickLook.entitlements` (a sandboxed binary without its
  entitlements isn't sandboxed and `pluginkit` should refuse it), then the app.
- `release-macos.sh`, inside-out: Sparkle, FFmpeg dylibs, **the core dylib**, **the `.appex`
  (with its entitlements, `--options runtime --timestamp`)**, the app executable, the app;
  `codesign --verify --deep --strict` as today. Library validation (hardened runtime) accepts the
  core because it carries the same Team ID; the dev build is ad-hoc and has no library
  validation. Notarization covers the `.appex` inside the DMG; no new Apple step.
- **Registration:** LaunchServices registers the `.appex` with the app (on first launch or when
  copied to `/Applications`). Sparkle updates replace it with the app. Users can turn it off in
  System Settings ▸ General ▸ Login Items & Extensions ▸ Quick Look.
- **Dev runbook** (goes in the Handoff once it works): `pluginkit -m -v -i
  ca.fullspec.BlazeViewer.QuickLook` shows which copy is active (the dev build in
  `target/swift-host` and the installed app both carry one); `pluginkit -e ignore -i …` /
  `pluginkit -a <appex>` to pick; `qlmanage -r` to reset Quick Look; `qlmanage -p <file>` to
  preview from a shell (opens a window). **Never `qlmanage -t`**: that is the thumbnail path and
  writes the persistent cache.

### 4.6 Privacy

- The extension writes nothing. Rust side: `file_preview` and the C ABI take bytes and return
  pixels; add both to the static audit (no `fs::write`/`File::create` on the preview path). Swift
  side: no file writes, no defaults writes, no name/path logging.
- The sandbox forbids network access (no entitlement).
- **What the OS does with our output** is the Phase 0 gate: thumbnails are known to persist;
  previews are not known. Method: `sudo fs_usage -w -f filesys` on `QuickLookUIService`,
  `ThumbnailsAgent`, `Finder` and the extension's process, plus before/after listings of
  `$(getconf DARWIN_USER_CACHE_DIR)com.apple.QuickLook.thumbnailcache` and
  `~/Library/Caches/com.apple.QuickLook*`, while previewing through every surface: space bar,
  Finder's preview pane (column view), Gallery view, Get Info's preview, Spotlight's preview.
  Anything on disk that encodes the preview stops the task and goes to the owner.
- RAM caching inside Quick Look's own processes is the OS's, process-scoped, and the same as
  pressing space on any JPEG today; it is noted, not fought.
- A core-level no-trace test: `file_preview::render` over the fixtures inside a sandbox
  directory, before/after diff, asserting nothing created or modified (the export no-trace test's
  pattern, `app_core_impl/export.rs`).

## 5. Phases

Each phase ends green on its own; nothing user-visible ships before Phase 5.

**Phase 0: gates and spikes (no product code).** A stub `.appex` (returns a flat colour) built
the way §4.4/4.5 describe, against a throwaway UTI and then the real ones.
- 0.1 Privacy gate (§4.6). **Blocking.**
- 0.2 Precedence: exact `io.3mf.3mf` (ours) vs parent `public.3d-content` (SceneKit), on a Mac
  user account without Bambu Studio's UTI (or with Bambu's claim removed via a scratch user);
  ours vs Apple's image preview for a composited PSD and for a layer-only PSD. Decides the UTI
  list. If SceneKit wins on `io.3mf.3mf`, options: drop `public.3d-content` from our imported
  3MF/STEP declarations (system-wide typing change: owner call) or accept it.
- 0.3 Mechanics: `NSExtensionMain` entry choice; ad-hoc dev signing with the sandbox entitlement
  registers and runs; a sandboxed `.appex` loads `Contents/Frameworks/libpb_mac_ffi.dylib` (and
  the FFmpeg dylibs it pulls) in dev and in a Developer ID trial build (`trial-mac-release-build`
  memory: back up `dist`, bogus `NOTARY_PROFILE`).
- 0.4 Limits: the extension's memory ceiling and request timeout (allocate until killed; sleep
  until cancelled), logged.
- **Exit:** a written go/no-go in the Handoff with the UTI list and the limits.

**Phase 1: the shared core (app only, no extension yet).** §4.1 in full, including the bundling,
guard, audit and revert-lever changes.
- **Measure before and after**, same machine, same build otherwise: app binary + dylib sizes,
  installed size, UDZO DMG size; cold launch to first photo (PB_PERF's open episode, ≥20 runs,
  p50/p95, never means); a blaze-mode hold with `--metrics` (frame stages p50/p95/p99) to show
  the hot path didn't move. ⚠ `open -n … FILE` writes `last_folder` into the owner's real
  `settings.toml` (memory `mac-test-instance-writes-last-folder`): note it first, restore after.
- **Exit:** sizes within noise of today's; launch p95 regression ≤ 5 ms (proposed); the owner
  runs the dylib build as their daily copy before Phase 5.

**Phase 2: preview logic in Rust.** `file_preview` (§4.2) test-first: allow-list (incl. "scad is
refused before any decode"), fit maths, colour/alpha per format, oversize refusal, garbage bytes
per format → `Decode`, the no-trace test. Then the C ABI (§4.3) with null/UTF-8/zero-length tests.
Runs on every platform's CI (shared code).

**Phase 3: the extension.** §4.4/4.5: target, bundle assembly, entitlements, `Info.plist`,
`PreviewProvider`, signposts, the dev runbook. Owner smoke on the physical console (not Screen
Sharing, memory `owner-display-setup`).

**Phase 4: measure and tune.** Latency from request to reply, **cold** (first preview after
`qlmanage -r` / extension process killed) and **warm**, p50/p95/p99 per format, over the corpora:
LibreDWG's 131 test DWGs (`spikes/dwg-reader/fetch-corpus.sh`), the DXF/DWG pairs, NIST's STEP
parts (the 35-file set from the STEP pick), the 3MF and PSD fixtures. Peak memory per file. The
extension's own download cost (UDZO delta). Proposed budgets, revised by Phase 0's limits: warm p95
≤ 150 ms for files ≤ 2 MB; cold p95 ≤ 400 ms; peak memory under half the measured ceiling.
Tune the render size; decide whether huge drawings fall back to the saved preview with a note.

**Phase 5: release plumbing and docs.** `release-macos.sh` signing order, the audits (§4.1.5),
the `cutting-a-release` skill, CLAUDE.md (architecture tree: the core is a dylib; the Homebrew
audit), CHANGELOG (US English, e.g. "Quick Look now previews DWG, DXF, 3MF and STEP files: press
Space on one in Finder."), the Handoff. A trial Developer ID build verified end to end before the
real release.

## 6. Testing summary

| Layer | Tests |
|---|---|
| `file_preview` (Rust, all platforms) | allow-list, fit, colour, alpha, oversize, corrupt input, no-trace |
| C ABI | null/UTF-8/zero-length, free-after-error, panic containment |
| Build guards | no Rust symbols in either Swift executable; `.appex` executable < 2 MB; every `Contents/Frameworks` item named in the guard; no `/opt/homebrew` in the core, the `.appex` or the app in a release build |
| Extension | Phase 0/4 protocols (manual: Quick Look can't be driven headless without `qlmanage -p` windows) |
| Privacy | Phase 0.1 protocol, re-run as a release checklist item |

## 7. Risks

- **Precedence goes against us** for 3MF on slicer-less Macs or for PSD: the feature shrinks to
  DWG/DXF/STEP(+3MF where Bambu's UTI applies). Still the main gaps.
- **The dylib switch is the risky part, not the extension**: it touches every Mac build and the
  release. Hence Phase 1 alone, measured, with the static lever kept.
- **FFmpeg loads into the extension** (the core depends on it) though previews never use it:
  extra map/bind work on each cold start. Measured in Phase 4; if it matters, weak-link FFmpeg in
  the core or split FFmpeg-touching code (bigger change).
- **Quick Look's limits** (memory, time) may cut off large STEP meshes or huge DWGs: then a
  size/complexity cap with a clear "too large to preview" reply.
- **Dev registration confusion** between the dev build's and the installed app's extension:
  the runbook.
- **Ad-hoc signing** may not satisfy `pluginkit` for a sandboxed extension: then dev needs an
  Apple Development certificate. Phase 0.3 finds out.

## 8. Windows

Unaffected: `pb-mac-ffi` is empty off macOS and its `Cargo.toml` doesn't change; `pb-app` stays one
statically linked `.exe`. `file_preview` compiles and tests everywhere. A Windows counterpart would
be an Explorer **preview handler** (a COM DLL in `prevhost.exe`) calling the same `file_preview`;
it would raise the same "one copy or two" question (`pb-app` as `.exe` + core DLL). Thumbnail
providers are out for the same reason as on the Mac (`thumbcache_*.db`). Not in this task.

## 9. Later (not v1)

PDF replies for drawings (sharp at any zoom); CBZ/CBR first page and QOI (dynamic UTIs, readers
already in the core, ~0.7 MB is the whole remaining pure-Rust set); the user's model colour via an
App Group; cancellation inside the Rust readers.

## 10. Open questions for review

1. Does Quick Look prefer an exact-type claim over a parent-type claim (ours on `io.3mf.3mf` vs
   SceneKit on `public.3d-content`), and a third-party claim over Apple's built-in image preview
   for `com.adobe.photoshop-image`? (Phase 0.2 tests it; prior knowledge welcome.)
2. §4.1.3: C module + `-l` (A) or an xcframework holding the dylib (B) for SwiftPM?
3. §4.4: any known traps building an `.appex` from a SwiftPM executable (principal-class lookup,
   `-application_extension`, the entry point)?
4. Is `pb-app-core` the right home for `file_preview`, or `pb-decode`?
5. Is anything in §4.6 missing: a Quick Look or Finder path that persists preview output?
6. Anything in the dylib switch (§4.1) that would cost the app performance beyond what is listed?

## Handoff

### 2026-12-09 — rev 1 written (Mac session)

- **Verified:** the facts in §2 (probes on this Mac, macOS 27.2).
- **Not verified:** everything in Phase 0.
- **Cross-platform debt:** none yet (no code).
- **Claimed:** nobody.
