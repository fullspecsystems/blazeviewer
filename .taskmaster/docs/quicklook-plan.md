# Quick Look previews (task #172): implementation plan

**Status:** rev 2 (Mac session, 2026-12-09). **Review status:** rev 1 → Codex (gpt-6.2-astra,
xhigh, read-only, of `3cb4f163`; 2 blockers, 7 major, 1 minor, all taken, see § Review) → rev 2.
Next: Phase 0. Nothing here is built yet.

**Owner request (2026-12-09):** "a quick look extension that can fill in the gaps for stuff macos
doesn't support would be fantastic. It does handle stl files but not much else for 3d files." On
packaging, the owner chose **one shared copy of the Rust core** for the app and the extension, after
seeing the measured cost of shipping the readers twice (§2).

## 1. Goal and non-goals

**Goal.** Press Space on a DWG, DXF, 3MF or STEP file in Finder and see the drawing or model,
drawn by the same readers Blaze Viewer uses. Fill the gaps; never compete with Apple's previewers
for what macOS already shows.

**Widened 2026-12-10 (owner):** after the format survey (§ Handoff) the owner asked for every
Blaze format macOS shows nothing for: MKV, WebM, Xvid/DivX AVI and WMV/ASF (a poster frame and the
Details panel's facts, never playback; an AVI Apple's player can play is handed back to it), CBZ
and CBR (the first page), and QOI, PNM/PAM and farbfeld ("if qoi pnm and shit like that are
trivial, then wtf, let's do it"). Archive listings (ZIP, 7z, RAR, tar) stay out: "doing
compression formats feels a little out of scope - I suspect there are good apps that already do
quickview to show a file listing". `.scad` shows its source, highlighted (see below).

**Non-goals, decided:**

- **No thumbnail extension.** Quick Look thumbnails are written to a persistent system cache
  (`com.apple.QuickLook.thumbnailcache`, confirmed 2026-11-23, `3d-models-plan.md` § Libraries,
  *Ruled out*). A thumbnail extension would make Finder record every DWG and 3MF a user browses.
- **No PSD (review).** Composited and layer-only PSDs share one UTI, so claiming PSD means
  competing with Apple for every PSD, and Blaze's layer-only path only finds Photoshop's small
  embedded JPEG (`psd.rs:79`), the same picture Finder already shows.
- **`.scad` is shown as its source, never built (owner, 2026-12-10).** A sandboxed extension
  can't run the user's OpenSCAD or read a design's includes, builds take 0.2–1.4 s, and a design
  is a program: building one because Finder selected it is the one resource hog this feature
  could have. Instead the extension returns the code as highlighted HTML (§4.4), which beats
  macOS's generic card. The model itself: open it in Blaze. The Rust core never sees a `.scad`
  (§4.2 dispatches by an explicit format id, not by file name).
- **No live 3D view (owner, 2026-12-10).** The preview is a still; to orbit a model, open it in
  Blaze. A view-based extension (the still first, a GPU view started on the first drag) was
  offered and declined. 3MF is the owner's main win; STEP's still is a bonus.
- **No video playback, no archive listings.** Videos get a still and their facts (above).
- **No Windows counterpart in this task** (§8). The Windows and Linux targets get no source or
  dependency change beyond the shared, tested `blaze-decode` module.

## 2. What is already known (measured 2026-12-09 unless dated)

| Fact | Source |
|---|---|
| Apple's `SceneKitQLPreviewExtension` claims **`public.3d-content`**: STL, OBJ and anything that conforms. | its `Info.plist` |
| On this Mac `.3mf`/`.step` resolve to Bambu Studio's `com.bambulab.3mf`/`com.bambulab.step` (conform only to `public.data`): SceneKit doesn't match them. Without Bambu Studio they resolve to Blaze's imported `io.3mf.3mf`/`org.iso.step`, which conform to `public.3d-content`: SceneKit and we would both match. | `UTType` probe |
| `.dxf`/`.dwg` resolve to Blaze's imported `com.autodesk.dxf`/`com.autodesk.dwg`; no installed extension claims them. | `UTType`, `pluginkit` |
| A third-party preview extension can claim dynamic UTIs (QLMarkdown does). | its `Info.plist` |
| No Apple documentation found that defines which preview extension wins when several match (review). | Codex, § Review 1 |
| Extension-only Rust as a standalone binary: **13.6 MB unpacked, ~5.9 MB on the DMG**; every pure-Rust reader: 15.3 MB / ~6.6 MB. acadrust alone ~3.5 MB of code. The shipped main binary is 42 MB; the next DMG ~31 MB. | arm64 release probes, UDZO |
| The Mac app is **not sandboxed** (Developer ID, hardened runtime, no entitlements). An app extension **must** be. | `release-macos.sh` |
| The Mac frame pump calls `core.tick()`, drains effects and may call `core.render()` **every display-link tick**: the Swift/Rust boundary *is* crossed per frame (a few calls). | `CoreModel.swift` `pump()` (rev 1 said otherwise; wrong) |
| `blaze-decode` dispatch: `decode_named_bytes` routes DXF/DWG and models by extension, but a `.psd` name falls through to the content-sniffing registry; a meshless 3MF falls back to its embedded thumbnail even with `allow_preview = false`; the Image I/O path yields premultiplied Display-P3. | `lib.rs:787`, `model.rs:91`, `imageio.rs:266` |
| The readers' safety limits are sized for the app, not an extension: models 10 M triangles and 1 GiB per part (`blaze-mesh` `Limits::default`), DWG 1 GiB decompression, STEP meshes parts before the triangle limit applies. | `blaze-mesh/src/lib.rs:311`, `dwg.rs`, `step.rs:124` |
| `monstertruck-io` `eprintln!`s every refused STEP record (document-derived text); Rust's default panic hook prints before `catch_unwind` returns. | `monstertruck-io` `step/load/mod.rs:1055` |
| `bundle-ffmpeg-macos.sh`'s audit checks that load commands resolve inside the bundle; it passes for Homebrew's GPL FFmpeg too (says so itself), and `ffmpeg-sys-next` honours `FFMPEG_DIR` before pkg-config. | `bundle-ffmpeg-macos.sh:20`, `ffmpeg-sys-next` `build.rs:1164` |
| `release-macos.sh` runs `spctl … \|\| true`. | `release-macos.sh` |
| Mac CI builds `build-swift-host.sh --debug --no-ffvideo`. `blaze-app` embeds the git commit, so no Windows binary is ever byte-identical across commits. | `ci.yml`, `blaze-app/build.rs` |
| The Rust config dir on macOS is `$HOME/Library/Application Support/…`, so running the executable with a scratch `HOME` gives a disposable profile. | `config.rs` |

**Not yet known** (Phase 0): whether anything the OS does with a preview reply persists; which
extension wins for 3MF/STEP on a slicer-less Mac; Quick Look's memory and time limits; whether the
real core loads and runs inside the sandboxed extension, signed both ways.

## 3. Shape

```
Blaze Viewer.app/Contents/
  MacOS/Blaze Viewer                 Swift host; links the core dynamically; no Rust inside
  Frameworks/
    libblaze_mac_ffi.dylib              THE Rust core: AppCore, every reader, the preview entry point
    libavcodec.*.dylib …             pinned LGPL FFmpeg, as today (now a dependency of the core)
    Sparkle.framework
  PlugIns/
    BlazeQuickLook.appex/Contents/
      MacOS/BlazeQuickLook           tiny Swift extension; links the core; no Rust inside
      Info.plist                     NSExtension: com.apple.quicklook.preview, data-based
```

## 4. Design

### 4.1 The shared core: `blaze-mac-ffi` as a dylib

Today `blaze-mac-ffi` builds as a `staticlib` (+ `rlib`); `create-package` (swift-bridge-build) wraps
the `.a` in an xcframework-backed SwiftPM package `BlazeMacFfi`; `build-swift-host.sh` passes the
FFmpeg link flags and the frameworks the Rust code needs (`mac/Package.swift`: Vision,
AVFoundation, CoreMedia, ImageIO, …) at the Swift link, because a staticlib carries none.

1. **Build the cdylib from the Mac script only:** `cargo rustc -p blaze-mac-ffi --target
   aarch64-apple-darwin --crate-type cdylib $FEATURE_ARGS [--release] -- -C
   link-arg=-Wl,-install_name,@rpath/libblaze_mac_ffi.dylib -C link-arg=-Wl,-rpath,@loader_path -C
   link-arg=-Wl,-application_extension`. `Cargo.toml` doesn't change. Debug and release both;
   Mac CI's `--debug --no-ffvideo` exercises the dylib path.
2. **The core declares its own link needs.** Every framework the Rust side calls (today supplied
   by `Package.swift`) must be linked into the cdylib (`#[link(kind = "framework")]` in the
   crates that use them, or `-C link-arg=-framework …`); the cdylib link fails loudly where one is
   missing. `-application_extension` makes ld refuse APIs an extension may not use; fix or isolate
   any it finds. Check `otool -L` and `nm -u` of the result and that `LC_BUILD_VERSION` says
   minos 14.0.
3. **FFmpeg links into the core.** `ffmpeg-sys-next`'s link directives apply at the cdylib link,
   so `FF_LINK_ARGS` leaves the Swift link. **Pin it:** in `--bundle-ffmpeg` builds, unset
   `FFMPEG_DIR` and keep the existing `PKG_CONFIG_LIBDIR` pin, so headers and libraries come only
   from `third_party/ffmpeg/<arch>`.
4. **Swift links the dylib. Try (B) first, (A) if it fails** (review):
   - **(B)** Keep `create-package`, feed it the `.dylib` (swift-bridge-build passes `-library`
     through to `xcodebuild -create-xcframework`, which accepts a bare dylib on macOS); change only
     the hard-coded `.a` path; keep the `@retroactive` patch.
   - **(A)** A C module target (swift-bridge's headers + modulemap) plus a Swift target for the
     generated glue, linked with `-Xlinker -L<dir> -Xlinker -lblaze_mac_ffi`.
   Either way, static and dynamic artifacts are staged in **separate directories** handed to the
   link, so a stale `.a` can never be picked (ld64 prefers `.dylib` within one directory).
5. **Embed and guard.** Copy the dylib into `Contents/Frameworks` (the app already has
   `-rpath @executable_path/../Frameworks`). The Frameworks licence guard gains an "own code"
   case. Positive checks, failing the build: both Swift executables carry `LC_LOAD_DYLIB
   @rpath/libblaze_mac_ffi.dylib`; the dylib exports the bridge's symbols and `blaze_preview_*`
   (`nm -gU`); neither Swift executable defines Rust symbols (one Rust runtime per process: two
   copies of `std` or of `MODEL_COLOR` would be a real bug).
6. **FFmpeg bundling and audits follow the core** (review). `bundle-ffmpeg-macos.sh` rewrites and
   audits the core dylib instead of the app executable, and resolves dependencies and rpaths from
   **both** shipped executables. New provenance checks: the bundled libraries came from the pin's
   prefix and match its `.ffmpeg-version` stamp, and `libavcodec`'s embedded configuration string
   contains no `--enable-gpl`/`--enable-nonfree`. FFmpeg imports must be present in video builds
   and absent in `--no-ffvideo` builds. **The CLAUDE.md "Homebrew trap" audit (`otool -L` on the
   main executable) would pass vacuously after this change**: CLAUDE.md, `release-macos.sh` and the
   `cutting-a-release` skill must audit the core and the `.appex`. Re-check the LGPL relink
   procedure (`THIRD-PARTY-NOTICES.md`) against the signed layout.
7. **Revert lever (house rule 3).** `build-swift-host.sh --static-core` builds the host product
   only (no `.appex`, which needs the dylib), restores the old FFmpeg/framework link line, and
   links the `.a` from its own staging directory. Kept until one release has shipped on the dylib
   and the owner has used it; the Handoff names when to delete it. It also makes the Phase 1 A/B
   a same-commit comparison.

**Performance, expected (measured in Phase 1):** decode, upload and rendering stay inside Rust;
the per-frame Swift→Rust calls (`tick`, effect drain, `render`) each gain an indirect branch
through a stub, nanoseconds against an 8.3 ms frame; rustc still runs thin LTO over the Rust graph
for a cdylib; there was never cross-language LTO to lose. Real costs to measure: dyld mapping and
binding one more large image at launch, page-fault and resident-memory changes from the new layout,
and exported entry points keeping code the executable's link used to dead-strip.

### 4.2 Preview logic: `blaze-decode/src/preview.rs`

In `blaze-decode` (review): it owns format dispatch, decode limits and pixel conversion; Swift owns the
file grant and the Quick Look reply. Shell-neutral (an Explorer preview handler would call it too).
No `AppCore` involvement.

```rust
#[repr(u32)]
pub enum PreviewFormat { Dxf = 1, Dwg = 2, ThreeMf = 3, Step = 4 }   // the whole allow-list

pub struct PreviewLimits { pub max_input_bytes: usize, pub max_w: u32, pub max_h: u32,
                           pub mesh: blaze_mesh::Limits, pub dwg_max_inflate: usize }

pub struct PreviewImage {
    pub width: u32, pub height: u32,
    /// Premultiplied sRGB RGBA8, tightly packed (kCGImageAlphaPremultipliedLast).
    pub rgba: Box<[u8]>,
}

pub enum PreviewError { TooLarge, Unreadable, Empty }      // fixed, content-free

pub fn render(format: PreviewFormat, bytes: &[u8], limits: &PreviewLimits)
    -> Result<PreviewImage, PreviewError>;
```

- **Explicit dispatch** (review): each format calls its reader directly (`dxf::decode` for DXF and
  DWG, `model::decode_model` for 3MF and STEP), never `decode_named_bytes` or the sniff registry.
  No file name crosses into Rust, so nothing can route a `.scad` (or anything else) to a reader
  the extension shouldn't run.
- **Preview limits** (review): `bytes.len()` is checked before anything is parsed (the Swift side
  checks the file size before reading, too), and the readers take preview-sized limits threaded
  through: a lower DWG inflate cap, lower triangle and per-part caps, and STEP enforcing the
  triangle budget per part as it meshes instead of only at the end. This needs small API changes
  in `dxf::dwg`, `model.rs` and `blaze-mesh::step`; the app keeps its current limits. Starting values
  are set in Phase 4 from the corpora and Phase 0's measured ceilings.
- **Fallbacks:** a meshless 3MF may still show its embedded thumbnail (it's a real picture of the
  part), but through the same normalization as everything else.
- **Normalize once** (review): every result goes through one function that converts to sRGB RGBA8
  using the existing CPU conversion (`thumb.rs` `derive_rgba8`'s TRC → matrix → sRGB bake) and then
  premultiplies, whatever the reader returned (straight or premultiplied, sRGB, P3 or tagged).
  Not `export_source_from_decoded`: it relabels an unrecognized transform as sRGB. So the reply is
  always sRGB and no ICC crosses the ABI.
- **Errors are fixed codes** with no reader text, so nothing document-derived reaches Swift or a
  log.
- **Model look:** default colours (the extension can't read the app's Settings). An App Group is
  §9.

### 4.3 The C ABI: `blaze-mac-ffi/src/preview.rs`

Beside the swift-bridge surface; the extension uses only this.

```c
typedef struct BlazePreview BlazePreview;                      // opaque; owns the pixels

void            blaze_preview_init(void);                   // extension only: silent panic hook
int32_t         blaze_preview_render(uint32_t format, const uint8_t *bytes, size_t len,
                                  uint32_t max_w, uint32_t max_h, BlazePreview **out);
const uint8_t  *blaze_preview_pixels(const BlazePreview *p, size_t *len);
uint32_t        blaze_preview_width(const BlazePreview *p);
uint32_t        blaze_preview_height(const BlazePreview *p);
void            blaze_preview_free(BlazePreview *p);
```

- `#[repr(C)]` where shared; `*out` is set to null on every error path before returning; the
  owner is a `Box<PreviewImage>` (boxed slice, so no `Vec` capacity to reconstruct); lengths are
  checked; every body runs under `catch_unwind` (unwinding out of `extern "C"` aborts).
- `blaze_preview_init` installs a **silent panic hook**. Process-global, so only the extension calls
  it; the app never does.
- Ownership across Quick Look's escaping draw closure (review): Swift wraps the handle in a final
  class whose `deinit` calls `blaze_preview_free`, and builds the `CGImage` from a `CGDataProvider`
  whose release callback releases that wrapper. The pixels live exactly as long as CoreGraphics
  needs them, however late Quick Look draws. Tests: delayed draw, cancellation, partial failure.

### 4.4 The extension

- **Target:** a SwiftPM `executableTarget` `BlazeQuickLook` plus a C module `BlazePreviewC`
  (`blaze_preview.h` + modulemap); no dependency on `BlazeMacFfi`. Swift flag `-application-extension`;
  linker: `-e _NSExtensionMain`, `-rpath @executable_path/../../../../Frameworks`, the core's
  `-L`/`-l`. If SwiftPM's own `_main` alias conflicts with the `-e` entry, the extension gets its
  own link step in the build script (review). `build-swift-host.sh` already hand-assembles the app
  from a SwiftPM executable; the `.appex` is the same pattern.
- **`.scad` source (Swift only, `ScadHTML.swift` in the spike).** The extension claims
  `dyn.ah62d4rv4ge81g25bqu`, the dynamic type for a bare `.scad` (OpenSCAD declares no UTI, so
  nothing is imported and nothing is retyped for other apps; if OpenSCAD ever declares one, add
  it), reads at most 512 KB, and replies with `QLPreviewReply(dataOfContentType: .html, …)`: a
  `<pre>` with line numbers and a span per token (comment, string or `include` path, number,
  keyword, built-in, `$` variable), light and dark by `prefers-color-scheme`, every byte escaped,
  and a CSP of `default-src 'none'` so the page can load nothing. Phase 3 lands it test-first
  (the spike's edge cases: empty, unterminated comment and string, `<` as an operator vs a path,
  `</script>` in a comment, invalid UTF-8, CRLF, the cap).
- **The core is linked at launch, never `dlopen`ed (measured 2026-12-10).** dyld maps launch-time
  libraries before the App Sandbox starts; after that, the extension may read its own `.appex` but
  not the rest of the container app. A `dlopen` of `Contents/Frameworks` worked from
  `/Applications` (macOS 15, the VM) and failed from `~/Applications` (macOS 27.2: "file system
  sandbox blocked open()"). The same goes for anything else the extension might want from the app
  bundle at run time: no resources outside the `.appex`.
- **Principal class:** `@objc(BlazeQuickLookPreviewProvider) final class PreviewProvider:
  QLPreviewProvider, QLPreviewingController`, and the plist names the literal runtime name
  `BlazeQuickLookPreviewProvider` (no module-qualified guessing).
- **At start:** `blaze_preview_init()`, and fd 2 is pointed at `/dev/null` (`dup2`) before any reader
  runs: `monstertruck-io`'s `eprintln!` and any other stray diagnostic go nowhere (review).
- **One request at a time, off the cooperative pool** (review): a serial `DispatchQueue` (not
  `Task.detached`, which still runs on Swift's cooperative pool) does stat → read → render, bridged
  with a checked continuation. A request whose task was cancelled while queued is dropped before
  it reads or allocates; `Task.isCancelled` is checked again after the read. The Rust work itself
  isn't cancellable in v1.
  ```swift
  func providePreview(for request: QLFilePreviewRequest) async throws -> QLPreviewReply {
      let url = request.fileURL       // QLFilePreviewRequest carries only this (macOS 12+ SDK)
      let type = try url.resourceValues(forKeys: [.contentTypeKey]).contentType
      guard let format = PreviewFormat(conformingTo: type) else { throw Unsupported }
      let owned = try await worker.render(url, format, maxPixels: 2560)  // stat, read, render
      let image = try owned.makeCGImage()                                // provider retains owned
      let size = owned.pointSize                                         // pixels / 2
      return QLPreviewReply(contextSize: size, isBitmap: true) { ctx, _ in
          ctx.draw(image, in: CGRect(origin: .zero, size: size))
      }
  }
  ```
- **Render size:** fit into a 2560 px long edge (≤ 26 MB RGBA), shown as 1280 pt. A data-based
  reply is one bitmap Quick Look scales, so full screen blurs; Phase 4 sets the final number; a PDF
  reply for drawings is §9.
- **`Info.plist`:** `CFBundleIdentifier` `ca.fullspec.BlazeViewer.QuickLook`;
  `CFBundlePackageType` `XPC!`; `CFBundleExecutable` `BlazeQuickLook`; versions in lockstep with
  the app's (same `sed`); `LSMinimumSystemVersion` 14.0; `CFBundleDisplayName` "Blaze Viewer".
  `NSExtension`: `NSExtensionPointIdentifier` `com.apple.quicklook.preview`,
  `NSExtensionPrincipalClass` `BlazeQuickLookPreviewProvider`, `NSExtensionAttributes`:
  `QLIsDataBasedPreview` true, `QLSupportsSearchableItems` false, `QLSupportedContentTypes`:
  `com.autodesk.dwg`, `com.autodesk.dxf`, `org.libreoffice.dxf-document`, `io.3mf.3mf`,
  `com.bambulab.3mf`, `org.iso.step`, `com.bambulab.step` (the app's document types, minus what
  Phase 0.2 rules out).
- **Entitlements:** `com.apple.security.app-sandbox` and, as Xcode's Quick Look template does,
  `com.apple.security.files.user-selected.read-only`; Phase 0.3 checks whether the second is
  needed for a real, never-opened file outside any container, and keeps the minimum that works.
  No `network.client`: the sandbox makes egress impossible.
- **Logging:** durations only, via signposts; no names, paths, sizes or reader text. No defaults
  writes.

### 4.5 Bundle, signing, registration

- **Signing lands with each component** (review): Phase 1 signs the dylib (ad-hoc in dev;
  Developer ID with `--options runtime --timestamp` in `release-macos.sh`); Phase 3 signs the
  `.appex` with its entitlements. Release order, inside-out: Sparkle, FFmpeg dylibs, the core, the
  `.appex`, the app executable, the app; `codesign --verify --deep --strict` as today.
- **Release gate** (review): the DMG must be notarized **and stapled**, and `spctl` must pass;
  for this release the `|| true` on `spctl` goes, and a build that skipped notarization can't be
  published. A Finder preview must work after a **Sparkle upgrade** from the previous release, not
  just a fresh install.
- **Registration:** LaunchServices registers the `.appex` with the app. Users can turn it off in
  System Settings ▸ General ▸ Login Items & Extensions ▸ Quick Look.
- **Dev runbook** (corrected by review):
  - `pluginkit -m -A -D -v -i ca.fullspec.BlazeViewer.QuickLook` lists **every** registered copy
    (the dev build in `target/swift-host` and the installed app both carry one).
    `pluginkit -e ignore` would disable all copies with that id: pick by unregistering the
    unwanted app (`lsregister -u`) instead, and confirm which binary actually ran (its PID's path).
  - `qlmanage -r` reloads Quick Look's list; it doesn't guarantee a cold extension. For cold
    timing, kill the extension process and confirm a new PID.
  - `qlmanage -p <file>` previews from a shell (opens a window). **Not `qlmanage -p -o <dir>`**
    (measured 2026-12-10, macOS 27.2): it never runs an app extension. For a file our extension
    handles, `qlmanage` itself crashed in ExtensionFoundation (`key cannot be nil`) and showed the
    owner a crash report; for files macOS handles it only writes a `Preview.url` pointing at the
    file, whether or not the built-in viewer can show it. Visual regression = `qlmanage -p` plus a
    capture of that one window (`screencapture -l <window id>`).
  - **Never `qlmanage -t`**: the thumbnail path writes the persistent cache.

### 4.6 Privacy

- **What we control.** The extension writes nothing: `preview.rs` and the C ABI take bytes and
  return pixels (added to the static audit: no `fs::write`/`File::create` on the preview path);
  Swift writes no files, no defaults, logs no names or reader text; stderr is `/dev/null` and the
  panic hook is silent; errors are fixed codes. The sandbox forbids the network. A core-level
  no-trace test runs `preview::render` over the fixtures in a sandbox directory and diffs it.
- **What the OS does with our reply: the Phase 0.1 gate, done so it can't pass falsely**
  (review):
  1. A disposable macOS user account or VM, never the owner's own account.
  2. A synthetic DWG and 3MF with a unique, searchable name and a distinctive drawn pattern.
  3. A baseline run with the extension disabled, then runs with it enabled, through every
     surface: Space, the column-view preview pane, Gallery view, Get Info's preview, Spotlight's
     preview. Each run confirms our provider actually executed (its signpost).
  4. Trace writes from **all** processes during and after each run (`sudo fs_usage -w -f
     filesys`, unfiltered, then searched), including temporary files and the extension's own
     container, and inspect what changed **inside** existing databases and WAL files (SQLite
     diffs of `com.apple.QuickLook.thumbnailcache`, its `com.apple.quicklook.ThumbnailsAgent/`
     parent, and anything else that changed), after dismissal and after the processes exit.
  5. A trace is anything that encodes the picture **or** identifies the file: a path, the unique
     name, metadata.
  6. Repeat with malformed files (the STEP diagnostics and panic paths).
  7. macOS 27 and, if a macOS 14 VM is available, macOS 14; otherwise record 14 as untested.
  Anything found stops the task and goes to the owner.
- RAM caching inside Quick Look's own processes is the OS's and process-scoped, the same as
  pressing Space on any JPEG today: noted, not fought.

## 5. Phases

Each phase ends green on its own; nothing user-visible ships before Phase 5.

**Phase 0: gates and spikes.**
- 0.1 **Privacy gate** (§4.6), with a stub `.appex` that draws a synthetic pattern. **Blocking.**
- 0.2 **Precedence:** with real Finder files, for 3MF **and STEP**, on a Mac (VM) with no slicer
  and on one with Bambu Studio installed (a scratch account still sees `/Applications`). If
  SceneKit takes `io.3mf.3mf`/`org.iso.step`, the options (drop `public.3d-content` from our
  imported declarations, a system-wide typing change; or accept it) go to the owner.
- 0.3 **The real core in the extension** (review): build the actual shipping-feature cdylib (§4.1
  steps 1–3), load it from the stub `.appex`, ad-hoc signed and in a Developer ID trial build
  (memory `trial-mac-release-build`), on a Mac (VM) with **no Homebrew and no Xcode**. Settles the
  entry point, the principal-class name, the entitlements and whether ad-hoc signing registers.
- 0.4 **Limits:** the extension's memory ceiling and request timeout on this machine (allocate
  until killed; sleep until cancelled). An observation, not a guarantee: budgets keep a wide margin.
- **Exit:** a go/no-go in the Handoff with the format list, the limits, the entry/entitlement
  answers.

**Phase 1: the shared core (app only).** §4.1 in full, with signing, guards, audits and the
revert lever.
- **Measure, same commit, alternating `--static-core` and dylib builds**, disposable `HOME`:
  - **Launch:** process start → first photo on screen. PB_PERF's open episode starts inside
    `AppCore` and misses dyld (review), so add a `launch` episode that starts at the
    OS-reported process start time (`sysctl` `KERN_PROC_PID` on macOS; `GetProcessTimes` on
    Windows if wanted later) and ends at the first *successful* present. Check the review's note
    that the open episode can record a terminal failure as resolved, and fix it if so.
    ≥ 20 cold runs each, p50/p95.
  - **The pump:** a 10 s hold-to-blaze, counting display-link intervals over 1.5× the refresh
    (missed refreshes) plus the per-stage `--metrics` p50/p95/p99.
  - **Size and memory:** binary + dylib, installed, UDZO DMG; resident memory after opening the
    same folder.
- **Exit:** launch p95 within 5 ms of static (proposed), no new missed refreshes, size within
  noise; the owner uses the dylib build as their daily copy before Phase 5.

**Phase 2: preview logic in Rust.** `preview.rs` test-first: dispatch per format, the limit
threading (each reader refuses at the preview cap), fit, normalization (straight and premultiplied
inputs, a profiled embedded 3MF thumbnail, a partially transparent model edge against known
pixels), oversize and corrupt input per format, fixed error codes, no-trace. Then the C ABI:
null/zero-length, null `*out` on every error, free-after-error, panic containment. Runs on every
platform's CI.

**Phase 3: the extension.** §4.4/§4.5: target, link, bundle assembly, entitlements, `Info.plist`,
`PreviewProvider`, the serial worker, signposts, the runbook. Owner smoke on the physical console
(memory `owner-display-setup`).

**Phase 4: measure and tune.** In-extension signposts (request → read → render → draw) plus the
extension process's start time for its launch cost; end to end spot-checked with a screen
recording. **Cold** (new extension PID) and **warm**, p50/p95/p99 per format, over the corpora:
LibreDWG's 131 test DWGs (`spikes/dwg-reader/fetch-corpus.sh`), the DXF/DWG pairs, NIST's STEP
parts (the 35-file set), the 3MF fixtures. Peak and aggregate memory while arrowing quickly
through a folder in Finder. The extension's download cost. Budgets (proposed, revised by Phase
0.4): warm p95 ≤ 150 ms for files ≤ 2 MB, cold p95 ≤ 400 ms, peak memory under half the measured
ceiling. Set the preview limits and render size from these.

**Phase 5: release and docs.** `release-macos.sh` (signing, the stapled/`spctl` gate, the audits),
`bundle-ffmpeg-macos.sh`, the `cutting-a-release` skill, CLAUDE.md (architecture: the core is a
dylib; the Homebrew audit), CHANGELOG (US English: "Quick Look now previews DWG, DXF, 3MF and STEP
files: select one in Finder and press Space."), the Handoff. A Developer ID trial build, then the
Sparkle-upgrade check, before the real release.

## 6. Testing summary

| Layer | Tests |
|---|---|
| `blaze-decode::preview` (all platforms) | dispatch, limits per reader, fit, normalization, corrupt input, fixed errors, no-trace |
| C ABI | null/zero-length, null `*out` on error, free-after-error, panic containment, delayed-draw ownership |
| Build guards | `LC_LOAD_DYLIB` of the core in both executables; expected exports; no Rust symbols in either Swift executable; `.appex` executable < 2 MB; every `Contents/Frameworks` item named; FFmpeg provenance + no-GPL configure string; FFmpeg present/absent per build kind; no `/opt/homebrew` anywhere in a release |
| Extension | Phase 0/4 protocols; visual regression on synthetic fixtures (`qlmanage -p` + a window capture, §4.5) |
| Privacy | the Phase 0.1 protocol, re-run as a release checklist item |

## 7. Risks

- **The dylib switch is the risky part, not the extension**: it changes every Mac build and the
  release. Hence Phase 1 alone, A/B-measured, with the static lever.
- **Precedence goes against us** for 3MF/STEP on slicer-less Macs: the feature shrinks to
  DWG/DXF there. Still the main gaps.
- **FFmpeg loads into the extension** although previews never use it (weak-linking doesn't stop
  dyld loading a library that is present). Measured in Phase 4; if it matters, the remedy is
  structural (FFmpeg-touching code in a second dylib the app alone loads), decided from numbers.
- **Quick Look's limits** may cut off big STEP meshes or huge DWGs: the preview limits refuse
  them cleanly first.
- **Ad-hoc signing** may not register a sandboxed extension: then dev needs an Apple Development
  certificate (Phase 0.3).

## 8. Windows

No Windows/Linux source or dependency changes except `blaze-decode/src/preview.rs`, which compiles
and is tested everywhere; `blaze-mac-ffi` is empty off macOS and its `Cargo.toml` doesn't change;
`blaze-app` stays one statically linked `.exe`. The criterion is "native builds and tests pass, runtime
dependencies unchanged" (`blaze-app` embeds its commit, so byte-identity was never the bar). A Windows
counterpart would be an Explorer **preview handler** (a COM DLL in `prevhost.exe`) calling the
same `preview::render`, and would raise the same one-copy-or-two question. Thumbnail providers are
out for the same reason as on the Mac (`thumbcache_*.db`). Not in this task.

## 9. Later (not v1)

PDF replies for drawings (sharp at any zoom); CBZ/CBR first page and QOI (dynamic UTIs, readers
already in the core); the user's model colour via an App Group; cancellation inside the readers.

## Review

### Round 1 — Codex CLI, gpt-6.2-astra, xhigh, read-only, of `3cb4f163` (2026-12-09)

Verdict: "keep #172 at Phase 0. The privacy test can pass while a viewing trace exists, and the
proposed launch benchmark misses the part of startup the dylib changes." Every finding was checked
against the code before it was taken (the facts it cites are in §2); all ten were taken.

| # | Sev. | Finding | Where it went |
|---|---|---|---|
| 1 | blocker | The privacy gate could pass falsely: in-place DB/WAL changes, a missed cache parent, no proof the provider ran, no baseline, owner's own account. | §4.6 protocol |
| 2 | blocker | STEP's `eprintln!` and the default panic hook emit document-derived text the stub never exercises. | §4.3 `blaze_preview_init`, §4.4 stderr, §4.2 fixed errors, §4.6 step 6 |
| 3 | major | 2560 px bounds only the output; reader limits are app-sized; `Task.detached` is still the cooperative pool; Swift reads before admission. | §4.2 preview limits, §4.4 serial worker |
| 4 | major | The FFmpeg audit passes for GPL Homebrew builds; `FFMPEG_DIR` beats pkg-config. | §4.1 steps 3 and 6 |
| 5 | major | A toy dylib doesn't qualify the real core for an extension (frameworks, extension-safe APIs, minos, no Homebrew); signing and the release gate too loose. | Phase 0.3, §4.1 step 2, §4.5 |
| 6 | major | PB_PERF misses dyld; the hot-path-never-crosses claim was false (the pump crosses every tick); restore-the-settings is fragile. | §2, §4.1 performance, Phase 1 |
| 7 | major | `.psd` sniffs; meshless 3MF falls back to a thumbnail; per-format sRGB assertion invalid; export relabels unknown transforms. | PSD dropped (§1), §4.2 dispatch and normalization |
| 8 | major | ABI ownership vs `Vec` capacity and Quick Look's escaping draw closure; pass a format id, not a name. | §4.3 |
| 9 | major | The static lever must actually build; stale-`.a` selection; positive dylib checks; CI's debug build; byte-identity is the wrong Windows bar. | §4.1 steps 1, 4, 5, 7; §8 |
| 10 | minor | `pluginkit -e ignore` hits all copies; `qlmanage -r` isn't a cold start; `qlmanage -p -o` exists. | §4.5 runbook |

Its answers to rev 1's open questions: precedence is undocumented (test it, drop PSD); try the
xcframework-with-dylib route first; `_NSExtensionMain` entry, `-application-extension`, the literal
runtime class name, Xcode's template entitlements; `blaze-decode` is the home; the privacy gate was
missing paths; the dylib can cost launch and memory in ways to measure. All adopted above. Not
verified by it (its PlugInKit query failed in the read-only sandbox): provider selection, real
preview persistence, notarization of the new bundle. Phase 0 is where those get answered.

## Handoff

### Rowan · 2026-12-28 · labels (#330) on macOS 27 · `430a5ab6`

- A clean macOS 27.3.1 VM, release build (`--bundle-ffmpeg`), one made-up `.lbx` with the name token and the content token.
  Space opens it through `BlazeQuickLook.appex`, and it looks as it does in the app.
- `fs_usage` over three previews: 3,670 lines from the extension, and the only files it opened for writing are `/dev/null` and
  `/dev/dtracehelper`. Neither token is in the 13 files changed under `/private/var`, `/Library` and `/private/tmp`, or in the
  unified log. The user's `~/Library` was left alone, so what macOS itself keeps there isn't covered.
- **Still owed on macOS 27:** the whole gate (`scripts/quicklook-gate.sh`, which drives Finder by script), column view, Gallery and
  Get Info.
- How: `open` the folder, type the file's first letter, then Space. `open -R` alone came up without a window, and a trace of that
  looks just as clean. Check with `ps` that `BlazeQuickLook` runs before believing a result.

### Rowan · 2026-12-18 · #175 short dark clips · `d6e0ec83`

The shared FFmpeg and Media Foundation poster walk tries one midpoint seek
when the short clip's opening candidate is effectively black and there is time
to seek. A failed attempt preserves the first candidate. This is a heuristic.

On Mac the five-second MKV with two seconds of black showed a scene in 0/12
baseline runs and 12/12 after the change. Its p50 moved from 34.4 to 36.5 ms.
Across 11 local Quick Look corpus clips × 12 runs at a 480 px fit, p50/p95/p99
went from 5.4/34.4/38.4 ms to 5.5/36.5/41.5 ms. These are decoder runs, not
Finder timing. Windows ARM64 and Linux ARM64 passed the shared policy tests.

### 2026-12-11 — 0.7.0 released with the extension (Mac session)

Tagged `v0.7.0` at `41c79c6c`; CI windows + windows-arm64 green (WIN_ARM64_RUNNER back to 0);
the owner tested video on Windows x64 (audio tracks, subtitles, MKV: fine). Mac: `release-macos.sh
--release` → notarized + stapled, `Notarized Developer ID`, build id `41c79c6c (clean)`, the FFmpeg
audit before and after signing; app, appex, core and FFmpeg all hardened runtime under team
A93Q7MKECL, the appex sandboxed. DMG 32.4 MB. Uploaded 08:22 UTC; the live DMG's sha256 matches.

Verified on the notarized build, in the VM from `clean-15.8.3`:
- **Upgrade, swapped by hand** (three times): 0.6.0 installed from its DMG and run, the 0.7.0
  bundle moved into place over it, the app reopened. macOS registered the 0.7.0 extension with
  nothing done by hand, and Space on a QOI in Finder ran it from `/Applications`.
- **The real Sparkle update, after upload:** 0.6.0 with its last check backdated found 0.7.0 on the
  live feed within 5 s, downloaded it, and installed it on quit (silent install, no relaunch).
  **Before the app was opened again** pluginkit listed the 0.7.0 extension and Space ran it, so
  users who update in the background get the previews without opening the app.
- **The privacy gate**: passes (runs A and D: no token in any changed file or the log; 42 renders,
  all code 0). Getting there took four script fixes, all to the harness, not the product: the
  verdict loop's "AD" label, the results collection outlasting a prlctl exec (now run in the
  background in the VM: a subshell, since nohup refuses there), a retry on the corpus copy, and the
  collection script's own tokens (excluded now). The VM's activity traces were 200 MB to 1 GB this
  time, on a freshly booted VM with a newly installed notarized app.

Linux: built from a clone of the tag in the scratchpad (a worktree's `.git` points outside the
container's mount), `release-linux-docker.sh both --upload`: the Linux gate passed, both AppImages
built clean, and the live `latest.json` says 0.7.0 with matching sizes and hashes. The download
page was already at 0.7.0 from the Mac upload (from the clone, the site repo isn't found).

**#172 is done.** Left over, in #177: the privacy gate on macOS 27 (needs a macOS 27 VM) and real
RAR5 comics in the corpus. The owner's console pass over the corpus is #168.

**Windows, the same day:** x64 from GREMLIN by the Windows session (Azure signing Valid on the exe,
7 DLLs and Setup.exe; rsync exit 12, the scp fallback uploaded). ARM64 from this Mac, driving the
"Windows 11" VM over prlctl (the recipe is in the cutting-a-release skill): tag checkout, clean
build id, 10/10 files signed, a 0.6.0 → 0.7.0 delta, 18 files uploaded. Both
`releases.win*.json` list 0.7.0 full + delta. **0.7.0 is live on all four artifacts.**

### 2026-12-11 — the VM has a new base, the owner is trying the corpus (Mac session)

**The VM's snapshots changed (owner, 00:31-00:49).** Restoring `owner-state-2026-12-10` from the
Parallels app worked, so only `prlctl`'s restores of a running snapshot failed (the VM trap
below). The owner then switched to `clean` and updated it to macOS 15.8.3. That release carries
time zone data 2026f, so the VM shows Alberta's permanent UTC-6 ("CST -0600"); 15.6.1 had 2024a
and ran an hour slow. `test` now logs in automatically, and prltoolsd may drive Finder (the
gate's one consent, granted). Saved **stopped** as **`clean-15.8.3`**, which is now the base for
every VM test: no dev tools, no Homebrew, Safari only. The owner deleted `pre-ql-gate` and
`owner-state-2026-12-10`; `clean` (15.6.1) and `ql-spike-demo` remain. Because the snapshot is
stopped, re-running the gate is unattended now: switch to `clean-15.8.3`, start the VM, wait for
the `test` console session, `scripts/quicklook-gate.sh push`, `run`, then switch back to
`clean-15.8.3` to discard the run.

**The privacy gate on the fixed build (the night-3 build, `44d1a1d3`): passes**, macOS 15.8.3,
unattended from `clean-15.8.3`. Run A (extension off, baseline token): 425 files changed, none
holding the token. Run D (extension on): 119 changed, none holding the name or content token; the
token in the unified log 0/0; 42 renders, all code 0. The extension's own traces are unchanged
from night 2: its container's `containermanagerd` metadata and Metal shader caches under
`/var/folders/…/C/ca.fullspec.BlazeViewer.QuickLook/`, with no names or content in either. Safe
Browsing refreshed again. **Owner decision (2026-12-11): ship the HTML pages as they are.** No
file name or content leaves the machine. Drawing them as PDF, so WebKit never starts, is the
deferred follow-up #176. The script printed
"GATE FAILED" anyway: its verdict loop took `RUNS=AD` as one label, "AD", whose files don't
exist. That only bites with both runs at once, the default (night 2 ran A and D separately). It
checks each letter now, and replaying the verdict over this run's files passes. Still owed: the
gate on macOS 27, which needs a macOS 27 VM.

**Corpus finding (owner):** `ours/comic-rar5-solid.cbr` shows no page. That's by design (README
row: "refused"), but a bad design: both RAR5 comics are pb-source test fixtures whose members
carry picture names over made-up bytes, so nothing in them can be drawn and they read as
failures. Solid RAR works: `quicklook_bench` on the RAR4 solid fixture renamed to `.cbr` finds
`gradient.bmp` (0.9 ms), and the RAR5 decompressor is checked byte-exact by pb-source's tests.
Owed: real-picture RAR5 comics (solid and not) need a RAR writer (WinRAR on Windows, or RARLAB's
`rar` here, the owner's call). Move the two fixture copies out of `ours/` and add the RAR4 solid
comic in the same change, after the owner has finished going through the corpus.

**Trap:** launching a scratch copy of the app registers it with Launch Services, and its
`BlazeQuickLook.appex` with pluginkit, where it competes with the installed test copy. A copy
that dies in dyld also leaves a "cannot be opened" dialog on the owner's screen (23:00, the
re-sign test). After any scratch app test: `pluginkit -r <appex>`, `lsregister -u <app>`, delete
it, and check `pluginkit -mAvvv -p com.apple.quicklook.preview | grep Path` shows only the test
copy. Cleaned up on 2026-12-11.

### 2026-12-10 (night 3) — Codex review of the night's work (gpt-6.2-astra, xhigh), all but one fixed

Verdict was "hold the release" on two blockers. Each finding was checked against the code
before acting; all held up. Fixed test-first unless noted:

1. **Blocker, real, and older than #172: undefined behaviour reading track metadata.**
   ffmpeg-next 9.1's `DictionaryRef::get` (and its iterator) builds `&str` with
   `from_utf8_unchecked` over bytes FFmpeg copied from the file. The app's track list (#99) has
   read titles and languages that way since it shipped; the preview facts did too. Now
   `tracks::metadata` calls `av_dict_get` and converts lossily. The red test showed the UB
   itself: a 0xFF in a title decoded as U+1F3803, swallowing the next two characters. That was
   the only such read: subtitles already used a lossy helper, and every other unchecked string
   in ffmpeg-next is one of FFmpeg's own static names.
2. **Blocker: a dated log line per preview.** `log.notice` is persisted, so every preview left
   "format 10 at 21:28". Now `.debug` (kept nowhere unless turned on for the subsystem); the gate
   turns it on in the VM (`log config … persist:debug`) and resets it after.
3. **Release could publish an unnotarized DMG / stale appcast.** `release-mac-upload.sh` now
   refuses a DMG that fails `stapler validate` or `spctl`, and an appcast that doesn't name this
   DMG with its byte length; `--check` runs only the gates. Checked: the shipped 0.6.0 DMG
   passes, an unnotarized DMG and an old DMG against the new appcast are refused. The `.ps1`
   twin has no gates (noted in the skill).
4. **The FFmpeg audit could pass a bundle dyld can't load.** Rewritten as a load-chain resolver
   (`@rpath` against each image's and its loaders' rpaths, `@loader_path`, `@executable_path`,
   per executable incl. the extension), otool failures fatal, names with spaces kept, bash 3.2.
   Sabotage tests on copies of the bundled build: the extension without its rpath, the core
   pointed at Homebrew, a missing `libswresample`: each fails, the real bundle passes.
5. **Markup through a combining mark.** `"<\u{338}"` is one Swift Character, unequal to `"<"`.
   One scalar-wise `HTML.escape` now serves both pages (also escapes `'`).
6. **The comic page pixel cap failed open** for JXL/AVIF/HEIC (no `image` header reader; JXL and
   ImageIO decode full size). Sizes now come from jxl-oxide's header and ImageIO's properties,
   and a page whose size can't be read is never drawn (also the QOI/PNM/ff path).
7. **Archive limits too late.** CBZ: the directory is measured from the end record
   (`pb_source::zip_directory`, ZIP64 included) and refused past 10,000 entries or 4 MiB before
   the zip crate reads it whole. CBR: `RarSource::open_for_preview` with `OpenLimits::preview()`
   (10,000 entries, 1 MiB of names, 512 MiB of solid work instead of 64 GiB); the per-entry
   ceiling is unchanged so a big cover is still seen. RAR4's packed buffer was already bounded
   by the file length (checked).
8. **Cancellation and the video deadline.** The worker re-checks after reading the file and
   before returning; the provider no longer swallows `CancellationError` with `try?`.
   `FfInput::open_within` arms the deadline before the open (the old watchdog store now
   `fetch_min`s, and the callback compares with `>=`); the preview poster's 3 s and the facts'
   new 1 s now include opening and probing, so a video preview is bounded at ~4 s instead of
   ~43 s (20 s probe watchdog twice + the walk). The app's posters keep their old timing.
9. **Swift input cap and errors.** One open file handle, at most 64 MiB + 1 read (no size-check
   race); every error leaving the extension is a code (`PreviewFailure`) or cancellation, never
   a Foundation error carrying the path.
10. **The gate could pass on warnings.** Failed keys/Finder steps/fetches, a missing trace, a
    token hit or too few renders now fail it (`GATE FAILED`, nonzero exit).
11. **The LGPL relink text ignored library validation.** THIRD-PARTY-NOTICES now gives the
    macOS re-sign procedure (ad hoc, `--preserve-metadata=entitlements`). Tested on a copy signed
    with the hardened runtime: dyld refused a library from another team (Sparkle, as it
    happened: "different Team IDs"); after the procedure the app launched and the extension kept
    its sandbox entitlement. **Not verified:** the extension running after re-signing, a real
    Developer ID build.
12. **Not fixed (minor):** a cover over 1 GiB isn't indexed by `ZipSource`, so page two would
    stand in for it. Not a real comic; left.
13. **My mistake, fixed:** tonight's bench had overwritten task #89's export `preview_bench`
    example (`6816e32f`). Restored; the Quick Look bench is `examples/quicklook_bench.rs`.

**After the fixes, on the owner's Mac (macOS 27.2), the final `--bundle-ffmpeg` build installed as
"Blaze QL Test.app":** 21 corpus files through `qlmanage -p`, results read live with
`/usr/bin/log stream --level debug` (zsh's builtin `log` shadows it): drawings, models, the new
rasters, comics and the MKV/WebM/WMV pages drew (code 0); the 12000 px cover, the 20000² PNM and
the farbfeld dimension bomb were refused as too large (2), the garbage CBZ and the made-up RAR5
pages as unreadable (3); the 70 MiB QOI was refused by the capped read before the core. **`log
show --info --debug` over those ten minutes finds none of it: nothing persisted.** The
`qlmanage` restore-prompt default was removed again. Windows clippy cross-check of `pb-app`
(all targets, `-D warnings`) clean; the Mac CI lane's steps pass locally.

**Owed, unchanged by the review:** the owner on the console (Space, preview pane, Gallery), the
Developer ID build and notarization, Quick Look after a Sparkle upgrade, the privacy gate on
macOS 27 and re-run on the fixed build (the VM run above predates the fixes; the debug-log change
needs the new gate script), Spotlight, launch → first photo with the display awake. **The VM is
stopped on the test branch**: restore `owner-state-2026-12-10` from Parallels (see the VM trap).
A cold boot of the test branch stops at the login window (tried at 23:09; shut down again), so
re-running the gate needs a running snapshot or the owner at the login screen.

### 2026-12-10 (night 2) — Phases 1-5 implemented, the format list widened (Mac session, autonomous; owner asleep)

Owner, before bed: widen the list (above, §1), build a test corpus, "work through all the phases".
Commits: `2db27ad0` (formats + ABI), `ae7a6ece` (the shared core + the extension), `d3a2d70e`
(STEP budget, launch timer, docs), `6816e32f` (bench, comic fix, gate script).

**Formats (Phase 2 widened).** `pb-decode::preview` ids 5-10: QOI, PNM/PAM, farbfeld from bytes
(header-checked against a 100 MP cap), `render_page` (a comic page only by a page extension: a
`.scad` or model in an archive never reaches OpenSCAD or a model reader), `from_decoded`.
`pb-app-core::file_preview` (new): CBZ via `ZipSource`, CBR via `RarSource` with a 192 MiB solid
budget, the natural first page (`p2` before `p10`), AppleDouble litter skipped, passwords and a
too-large cover refused (page 2 never stands in); the video poster through
`ff_decode_video_poster_within` (3 s budget, not the app's 15 s) and `video_facts`, the Details
panel's rows. ABI: `pb_preview_render_file`, `pb_preview_video_facts`/`pb_preview_text_free`.

**Phase 1, the shared core.** `build-swift-host.sh`: `cargo rustc --crate-type cdylib` (install
name `@rpath/libpb_mac_ffi.dylib`, rpath `@loader_path`, `-application_extension`), staged per
kind, packaged by `create-package --lib` (which also adds `pb_preview.h` to the module and a
`PbCore` product: the Rust library alone, for the extension). Guards (positive): both
executables load the core and define no Rust symbols; the core exports the bridge and
`pb_preview_*`; minos 14.0; the extension < 2 MB; FFmpeg in the core exactly for video builds.
Ad-hoc signing inside-out in dev. `--static-core` builds the old layout (no extension).
`bundle-ffmpeg-macos.sh` rewrites and audits the core (and audits the extension), refuses a GPL
or nonfree FFmpeg. **Trap found and fixed:** under `set -o pipefail`, `tool | grep -q` fails when
grep matches early (the tool dies on a closed pipe); it bit the new guards and also sat in the
older rpath check (`! otool -l | grep | grep -q`, which could add a duplicate rpath). Outputs are
captured first now.

Same-commit A/B on the owner's Mac (M5 Ultra, macOS 27.2), 20 alternating launches each,
disposable `HOME`:

| | static | dylib |
|---|---|---|
| launch → core built (`PB_PERF launch->core`) p50 / p95 | 108.6 / 147.6 ms | 105.5 / 130.1 ms |
| heap (Malloc small + large) | ~62 + 17 MB | ~60 + 17 MB |
| installed / UDZO DMG (Homebrew FFmpeg, not bundled) | 53.7 / 22.84 MB | 51.5 / 23.40 MB |
| app executable / core / extension | 50.4 MB / – / – | 6.0 / 41.8 / 0.23 MB |

The display was asleep and the screen locked during the A/B, so **launch → first photo and the
pump (missed refreshes while blazing) could not be measured**: the display link doesn't tick.
`launch->core` is the part the dylib changes (dyld). Graphics memory (IOSurface, GPU) varied
280 MB-1.1 GB run to run in both variants with the display asleep: not attributable, re-measure
awake.

**Phase 3, the extension** (`mac/Sources/BlazeQuickLook`, `mac/PbQuickLookPages`): as §4.4, plus
videos answer with an HTML page (the poster as a `cid:poster` attachment, never a file, above the
facts; CSP admits only the attachment), and a video AVFoundation can play (an MJPEG AVI) is handed
back to Quick Look (`QLPreviewReply(fileURL:)`). The plist claims only what macOS shows nothing
for, checked against `PreviewKind.table` by a test; the `dyn.` identifiers were computed with the
dynamic-UTI encoding, verified against seven known values. `scripts/quicklook-dev-install.sh`
installs a dev build as "Blaze QL Test.app" in `~/Applications` (own bundle ids, no document
types, no update checks), so the owner's installed Blaze is untouched.

**Verified on the owner's Mac (macOS 27.2, Bambu Studio's UTIs, IINA's `io.iina.mkv`):** all 51
claimed corpus files through the extension with the expected codes (the RAR5 comics' made-up
pages refused), screenshots checked: drawings, models, the new rasters, comics (natural sort,
RAR4), `.scad`, video pages with poster and facts (two-track audio, SRT, HEVC 10-bit, HDR10, AV1,
VP9, Xvid, WMV). Not seen by eye: WebM and WMV pages (`screencapture` can't capture those
windows; the log shows code 0). No crashes.

**Phase 4.** `pb-app-core/examples/quicklook_bench` (the extension's calls and sizes, best of 3):
corpus (ours + malformed + limits) worst 261 ms (the 5.3 MB colour scan), every oversize input
refused in < 7 ms, peak 345 MB; LibreDWG's 283 drawings DWG p50/p95/p99/max 2.6/6.5/28/72 ms,
DXF 0.0/4.2/5.4/32 ms, peak 165 MB; video posters p95 18 ms (640x360 corpus clips). Limits kept
(64 MiB, 3 M triangles, 100 MP, 2560x1600, posters 1600 px in 3 s). STEP now stops meshing at the
cap (a budget shared by the parallel workers), the Phase 2 follow-up.

**Phase 5.** `release-macos.sh`: signs the core, then the extension with its entitlements, then
the app; audits every Mach-O after signing (load commands and rpaths, not a string search: the
core rightly names `/opt/homebrew/bin/openscad`); `spctl` is a gate. CLAUDE.md, the
cutting-a-release skill, CHANGELOG ("Quick Look on Mac") and THIRD-PARTY-NOTICES updated.

**Privacy gate, the real extension (`scripts/quicklook-gate.sh`): pass on macOS 15.6.1.** The
`--bundle-ffmpeg` release build in the VM's `/Applications`, run A (extension disabled, 12 copies
renamed with `pgQ7basel`) against run D (enabled, the corpus's 12 `pgQ7corpus` files: `.scad`,
MKV, WebM, AVI, WMV, CBZ, CBR, QOI, PAM, PNM, farbfeld, DXF), each through Space, the column
view's preview pane, Gallery and Get Info. Run D: 42 renders, all code 0.
- **The name token and the content token are in no changed file and not in the unified log.**
- **The extension's own writes:** stderr, into `/dev/null`; and a **Metal shader cache** in its own
  sandboxed cache folder (`…/C/ca.fullspec.BlazeViewer.QuickLook/com.apple.metal/`), made while it
  decoded the first video poster (VideoToolbox). It holds compiled GPU code, the same for any
  file, the kind Phase 0 accepted for QuickLookUIService's own cache; it says the extension once
  decoded a video, not which. Its container holds only containermanagerd's metadata.
- **Thumbnail cache:** still unreadable even to root; the trace shows `ThumbnailsAgent` only made
  and removed its `dirty` marker (31 times), no data writes, as in Phase 0.
- **Finder's `Cache.db`** (an URL cache) was created, empty: no cached responses.
- **Owner decision needed — WebKit's Safe Browsing refresh.** One second after the first HTML
  reply (the `.scad` page), Safari's Safe Browsing service began refreshing its lists (Google's and
  Apple's blocklists, about 90 s of writes; none in run A, none in Phase 0, which had no HTML).
  WebKit does this whenever it starts, for Apple's own HTML previews too. It sends no content and
  no file name (our pages load nothing: CSP `default-src 'none'`), but it is a network fetch that
  viewing a file set off. Avoiding it means drawing the `.scad` and video pages without WebKit (a
  bitmap reply, or RTF); not changed overnight, the owner liked the `.scad` page as it is.
- Also new in run D, Apple's own: `mediaanalysisd`'s Metal cache (image analysis of the image
  previews), the icon cache. Unchanged: Spotlight, Get Info, the system log.

**VM trap:** a snapshot taken by `prlctl snapshot` while the VM runs (`owner-state-2026-12-10`,
22:08) would not restore at 22:35, twice: Virtualization.framework `VZErrorDomain Code=12`
"failed to restore with error permission denied" (`parallels.log`). The VM was left **stopped**,
still on the test branch (`ql-spike-demo` + the gate); the snapshot's files are intact (9.1 GB
`.sav`). Owner: restore it from Parallels' snapshot manager; if that fails too, the disk can be
kept by discarding the saved memory state.

**`qlmanage` traps found tonight:** `-p` on any AVFoundation-playable video crashes it in AVKit
(macOS 27.2), and after crashes it stops on "reopen windows" until answered; set
`defaults write com.apple.quicklook.qlmanage ApplePersistenceIgnoreState -bool YES` while testing
(and delete it after). A background `qlmanage` window's WebKit page goes blank ~4 s after loading
(`markLayersVolatile`): capture HTML previews within ~2 s.

**Findings, not bugs of this task:** a 5 s clip with a 2 s black lead-in gets a black poster, in
Blaze too (`POSTER_DEEP_MIN` skips the deep seeks for short clips). Blaze's own archive view
doesn't skip `__MACOSX/._*` entries either.

**Not verified / owed:**
- The owner on the physical console: Space, column view's preview pane, Gallery on the corpus
  (`target/ql-corpus`, made by `scripts/ql-corpus.sh`), especially WebM and WMV pages.
- Launch → first photo and the pump A/B with the display awake; the owner using the dylib build
  as their daily copy before a release (plan Phase 1 exit).
- A Developer ID + hardened-runtime build and notarization (keychain prompt possible), Quick
  Look after a Sparkle upgrade, the privacy gate on macOS 27 (the VM is 15.6.1), Spotlight's
  preview.
- Memory while arrowing quickly through a folder in Finder.
- **Cross-platform debt:** none. `pb-decode`/`pb-app-core` changes pass the Windows clippy
  cross-check (`pb-app`, `x86_64-pc-windows-msvc`); `pb-mac-ffi`'s Cargo.toml is unchanged.
- **Claimed:** nobody.

### 2026-12-10 — which of Blaze's formats Quick Look still can't show (Mac session, macOS 27.2)

Owner asked which formats are left without a preview once macOS and our extension are combined,
and what else the extension could take. Method: a sample of every `is_supported_extension`,
`VideoContainer` and `archive_kind` extension (synthetic, `ffmpeg`/ImageMagick/archivers; no RAW
samples), checked three ways: a `qlmanage -p` window capture per file, Image I/O and AVFoundation
decoding each sample directly, and `qlmanage -m` / `pluginkit` for who claims each type.

| Shown by | Formats |
|---|---|
| macOS (Image I/O) | JPEG, PNG, GIF, BMP/DIB, TIFF, WebP, TGA, PBM/PGM/PPM, HDR, EXR, DDS, JXL, PSD, AVIF, HEIC, ICO; camera RAW by type (ARW, NEF, CR2, CR3, DNG, RAF, RW2, SRW, PEF, RAW; ORF's type isn't on Image I/O's list, untested) |
| macOS (web previewer) | SVG (`Web.qlgenerator` claims `public.svg-image`); SVGZ has the same type, not looked at |
| macOS (AVFoundation player) | MP4, M4V, MOV, QT, MPEG-1/2 (`.mpg`/`.mpeg`), MTS/M2TS, 3GP/3G2, MJPEG AVI |
| macOS (3D) | STL, OBJ |
| our extension | DWG, DXF, 3MF, STEP/STP; `.scad` as source |
| **nobody (the generic card)** | **MKV, WebM, WMV/ASF, Xvid/DivX AVI; QOI, farbfeld, PNM, PAM** (Image I/O decodes PNM and PAM by content, but their extensions have only dynamic types, so Quick Look never asks it); **ZIP, CBZ, 7z, RAR, CBR, the tar family** |

**Two more `qlmanage` traps (macOS 27.2):** every AVFoundation-playable video crashed `qlmanage
-p` in AVKit (`-[AVPlayerItem setHighlightedTimeRanges:]`, 11 crash reports, crash notices on
the owner's screen), and after those crashes each launch stopped on "unexpectedly quit while
reopening windows" until answered. Finder's Quick Look is a different process and was
unaffected. So: never `qlmanage -p` a video; decode-check videos with AVFoundation instead.

**Candidates offered to the owner, none decided:** a poster frame plus Blaze's media details for
MKV/WebM/AVI/WMV (the core already makes posters with FFmpeg); the first page of CBZ/CBR (§9);
QOI/PNM/PAM/farbfeld through the core (trivial, rare); a contents list for archives. Not
offered: video playback in Quick Look.

### 2026-12-10 — `.scad` shown as highlighted source (Mac session)

Owner: "showing scad source code would still be a big improvement over what we get today", then
"can we at least get syntax highlighting". The spike now does it (§4.4): on the owner's Mac a
678-byte design became a 3 KB page in 0.2 ms, Quick Look showed it (dark mode screenshot checked:
every token class, line numbers, the escaped `<&>` in a string), and `.scad` still types as
`dyn.ah62d4rv4ge81g25bqu` with Blaze Viewer still its default app. Light mode not looked at.
**Owed:** the privacy gate on this path. Quick Look renders the HTML in its own WebKit (in
QuickLookUIService, not our process), so gate run C must include a `.scad` with a token in its
content and confirm WebKit writes nothing that holds it.

### 2026-12-10 — the owner's first run on macOS 27.2: every preview was the checkerboard

The owner ran `install-local.sh` on their own Mac (macOS 27.2, Bambu Studio installed) and got the
placeholder checkerboard for every file. **Cause:** the spike `dlopen`ed the core after launch,
and the app was in `~/Applications`, where the sandbox blocks the extension from opening anything
outside its `.appex` (dyld: "file system sandbox blocked open()"). The VM run had installed to
`/Applications`, which the sandbox lets it read, so Phase 0's "the core loads in the extension"
was true only there. **Correction to the 2026-12-09 entry:** the `dlopen` timings stand, but
`dlopen` is not a load path the product can use (§4.4 now says so).

**Fix (spike):** `build.sh --frameworks` weakly links the core into the extension with
`-rpath @executable_path/../../../../Frameworks`, and `Core.swift` finds the ABI with
`dlsym(RTLD_DEFAULT, …)`; a core-less build still runs (the checkerboard). `Core.swift` now logs
dyld's reason on a failed load, with the bundle path shortened.

**Verified on the owner's Mac (macOS 27.2), from `~/Applications`:** the ten public samples
(`qlmanage -p`, a new process each), every one code 0:

| file | render | drawn after process start |
|---|---|---|
| DWG ×3 | 10.0–14.4 ms | 106–110 ms |
| DXF ×2 | 7.9–9.4 ms | 117–118 ms |
| 3MF box / cube_gears / kinect_scan | 19.0 / 38.7 / 306.8 ms | 121 / 137 / 394 ms |
| STEP box / cylinder | 11.0 / 42.1 ms | 141 / 143 ms |

The core now loads before the first request, so its load time is inside "drawn after process
start" rather than logged separately; Phase 4 measures that properly.

**0.2 precedence on 27 with a slicer:** the samples type as `com.bambulab.3mf` and
`com.bambulab.step` (Bambu Studio's UTIs, not Blaze's) and **still came to our extension** (the
owner's checkerboard on a `.step` showed the same before the fix). DWG and DXF type as
`com.autodesk.dwg` / `com.autodesk.dxf`.

Still owed: the owner looking at the real previews (verified here through the log, not by eye);
Spotlight; Developer ID + hardened runtime.

### 2026-12-09 (night) — Phase 0 in progress (Mac session, autonomous; owner asleep)

Spike: `spikes/quicklook/` (a SwiftPM placeholder extension + container app, `build.sh`, and
`vm.sh`, which drives the VM from the host). Test bed: the VM "macOS 15" switched to the owner's
`clean` snapshot (fresh 15.6.1, before AK820); the AK820 state is preserved in `pre-ql-gate`, to
be switched back to at the end.

**0.3 mechanics: answered (macOS 15.6.1, ad-hoc signed).**
- A SwiftPM executable whose `main.swift` calls `NSExtensionMain` (`@_silgen_name`) works as the
  `.appex` executable; no `-e` link games needed. `-application-extension` (Swift) and
  `-application_extension` (ld) build cleanly. The executable is 138 KB.
- `NSExtensionPrincipalClass` = the literal `@objc(…)` name works.
- **Sandbox only** (`com.apple.security.app-sandbox`) is enough to read the previewed file (a
  plain file in `~/qlspike`); `files.user-selected.read-only` was not needed.
- **Ad-hoc signing registers and runs** the sandboxed extension: no Development certificate.
- **Registration needs the container app launched once.** Until then LaunchServices marks it
  `launch-disabled` and `pluginkit` hides the extension (visible only with `-A`); Quick Look
  shows its generic card. First launch clears it, and macOS posts "Quick Look Previewer Extension
  Added". For Blaze: fine on install (users open the app) and after a Sparkle update (Sparkle
  relaunches it), but the Phase 5 upgrade check must confirm it.

**0.2 precedence: answered for the no-slicer case.** With Blaze's imported UTIs (`.3mf` →
`io.3mf.3mf`, `.step`/`.stp` → `org.iso.step`, both conforming to `public.3d-content`, which
SceneKit's previewer claims), **all five test files (DWG, DXF, 3MF, STEP, STP) went to our
extension**, screenshot-confirmed for 3MF. Observed behaviour, not documented: recheck on 27.

**Cold start of the bare extension** (no Rust): the request arrives 50–90 ms after the extension
process starts; drawing the 1280×800 pt reply takes ~2 ms. Closing the panel ends the process (a
new one per open); **while the panel stays open the process is reused** (9 previews across every
Finder surface in the gate came from one PID), so arrowing through files is warm.

**0.3 the real core in the extension: loads.** `pb-mac-ffi` built as a cdylib from the Mac
script's way (`cargo rustc --crate-type cdylib`, release, `export-codecs,avif-asm,ffvideo`,
pinned LGPL FFmpeg via `PKG_CONFIG_LIBDIR`, separate `CARGO_TARGET_DIR`): **40.1 MB**, links in
2m08s with no Swift-side framework list (the crates declare Vision, AVFoundation, AppKit, Metal…
themselves), install name `@rpath/libpb_mac_ffi.dylib`, rpath `@loader_path`, minos 14.0, 468
exports (455 swift-bridge). `-Wl,-application_extension` accepted; the core is marked
`APP_EXTENSION_SAFE`, the pinned FFmpeg dylibs are not (link-time only; add the flag to
`build-ffmpeg-macos.sh` in Phase 1). Loaded from the container's `Contents/Frameworks` inside the
sandboxed, ad-hoc-signed extension on the clean VM (no Homebrew, no Xcode): **`dlopen` 7.0 ms
first, then 2.7–3.0 ms**, symbol resolved. Not yet done: a Developer ID + hardened-runtime build
(library validation). Signing may raise a keychain prompt, so it waits for the owner.

**0.4 limits: the OS imposes none that protect us.** No memory ceiling: the extension reached the
spike's own cap, **17.2 GB resident** (70% of the VM's 24 GB), and still drew. No timeout: a
request was still pending at **103 s**. Closing the panel **killed** the extension process rather
than cancelling the task (no cancellation was observed). So every limit in §4.2 is ours to
enforce, and a hung or huge preview is our bug, not something Quick Look cleans up while the panel
is open.

**0.1 privacy gate (`gate.sh`): pass for the placeholder on macOS 15.6.1.** Run A (extension
disabled, token `pgA7m3x`) vs run B (enabled, token `pgB4n8q`), each: Space open/close, column
view's preview pane, gallery view, Get Info, for a DWG and a 3MF. Finder's preview pane and
gallery **do** show the extension's output (screenshots), so they were the real risk. Run B, with
9 previews served by the extension:
- **Changed files** (`find -newer`): Finder's `.DS_Store` and `com.apple.finder.plist` (both runs;
  the plist holds the folder name in both, Finder's own recents), QuickLookUIService's Metal shader
  cache (`com.apple.metal/…`: compiled UI shaders, content-independent), `systemstats`.
- **Thumbnail cache:** unreadable even to root (privacy-protected), so the file scan can't see
  inside it; the kernel trace can. `ThumbnailsAgent` only created and unlinked its `dirty` marker,
  in both runs; **no data writes** (`write`/`pwrite`) to the cache in either.
- **The extension wrote nothing** (its only `open` was `/dev/dtracehelper`); its container holds
  only containermanagerd's metadata plist.
- **Unified log:** token count 0 in both runs (paths are redacted).
- `fs_usage`: 72,562 / 63,089 lines, no dropped-event warnings.

**Phase 2 landed (`f47e26fb`): `pb-decode::preview` + the C ABI** (`pb-mac-ffi/src/preview.rs`,
`include/pb_preview.h`; codes 0 ok, 1 unsupported, 2 too large, 3 unreadable, 4 empty, 5 bad
argument). Test-first in `pb-decode` (9 tests: dispatch per format, the cap before parsing, mesh
limits reaching the reader, empty drawings, garbage per format, premultiplication); 4 ABI tests
(ownership, `*out` null on every failure, null handles, init twice). The DWG decompression cap and
the mesh limits are now parameters (`dxf::decode_capped`, `model::decode_model_with`); the app
keeps its defaults. Provisional preview limits: 64 MiB input, 256 MiB DWG inflate, 3 M triangles,
256 MiB per part, 512 parts. **Follow-up:** STEP still meshes every part before the triangle
limit applies (`pb-mesh::step`); per-part enforcement is owed before Phase 4's numbers.

**End to end in the VM: real files preview through Blaze's readers.** The spike (`Core.swift`)
dlopens the core, sends stderr to `/dev/null`, calls `pb_preview_init`, renders on a serial queue,
and hands Quick Look a `CGImage` over the Rust pixels (a `CGDataProvider` whose release callback
frees them). Public samples (LibreDWG's `example_r14/2000/2018.dwg`, `example_2000/2018.dxf`, the
3MF Consortium's `box`, `cube_gears` and the 5.3 MB `kinect_scan`, `pb-mesh`'s `box`/`cylinder`
STEP), cold (new process each), render at a 2560×1600 box:

| file | render | drawn after process start |
|---|---|---|
| DWG ×3 (149–583 KB) | 11.8–12.4 ms | 74–88 ms |
| DXF ×2 (0.8–1.4 MB) | 6.7–7.0 ms | 70–71 ms |
| 3MF box / cube_gears / kinect_scan (5.3 MB) | 32.6 / 49.1 / 363.4 ms | 99 / 116 / 426 ms |
| STEP box / cylinder | 15.0 / 50.1 ms | 77 / 116 ms |

Core `dlopen` 2.8–6.2 ms each time. Screenshots checked: the DWG on the dark sheet, the colour
Kinect scan, the shaded cylinder on Quick Look's own translucent background, the gears.

**Gate run C (`GATE_RUNS=C gate.sh`): malformed files through the real readers, pass.** A STEP
with one refused record (`#9999=CARTESIAN_POINT('pgC5r1t-in-content',('bad'))`, the
`monstertruck-io` `eprintln!` path), a garbage DWG and a garbage 3MF, each with the token in its
name and its content, through every surface: 15 requests (STEP drew, code 0; DWG/3MF refused, code
3). **The in-content marker is in no changed file and not in the unified log; the name token only
in Finder's own `com.apple.finder.plist`** (as in run A). Changed files besides Finder's: the
system icon cache (`iconservicesd`, one type icon for `.step`; run A cached 11 with the extension
off), `powerlogd`, `systemstats`.

Gaps, still owed before release: macOS 27, Spotlight's preview (needs ⌘-Space), a Developer ID +
hardened-runtime build (library validation), the panic path (no reader was made to panic). The gate needed
one interactive consent in the VM: prltoolsd → Finder automation (answered Allow with a Return
keystroke; System Events was denied by mistake and isn't needed).

**Driving Quick Look in a VM (for whoever does this next):**
- `prlctl exec --current-user` runs outside the user's login session: per-user XPC services
  (pkd, Quick Look, the pasteboard) are unreachable, so `pluginkit` says "Connection invalid" and
  `qlmanage -p` silently falls back to a generic card. Use root + `launchctl asuser <uid> sudo -u
  <user> /usr/bin/qlmanage -p FILE`, launched directly: with `sudo -H` or a bash wrapper it threw
  in `-[QLPreviewView backingScaleFactor]`.
- `~/Desktop` is invisible to `prlctl exec` (privacy protection): test files live in `~/qlspike`.
- Never run `swift`, `python3`, `git` or `clang` in the VM: each pops the "Install Command Line
  Developer Tools" prompt, and it downloads. (It happened once; the VM was reset to `clean`.)
- `log show` through `prlctl` intermittently fails (`PrlJob_GetRetCode`); write it to a file in
  the VM first, then read the file.

### 2026-12-09 — rev 2 after Codex round 1 (Mac session)

- **Verified:** the facts in §2 (probes and code reads on this Mac, macOS 27.2), including each
  fact the review cited.
- **Not verified:** everything in Phase 0.
- **Decisions:** owner, 2026-12-09: the shared-dylib route; Blaze winning a default where
  LaunchServices picks it is fine (`3d-models-plan.md` Handoff). From review: PSD out of v1,
  `pb-decode` as the home, xcframework route tried first.
- **Cross-platform debt:** none yet (no code).
- **Claimed:** nobody.
- **PSD, confirmed out:** with no Photoshop installed, Image I/O decodes all five PSD fixtures
  (`pb-decode/tests/fixtures/*.psd`): macOS previews composited PSDs on its own. Only layer-only
  PSDs go blank, and for those Blaze has nothing better than the embedded JPEG.
- **Phase 0 test bed (owner, 2026-12-09):** the Parallels VM "macOS 15" (15.6.1, user `test`, no
  Homebrew, no Xcode, no slicer, Parallels Tools installed). Driven from the host with
  `prlctl exec "macOS 15" --current-user …` (or without `--current-user` for root, e.g.
  `fs_usage`); nothing to install in it. Take a snapshot before the gate and revert to it after,
  so the VM stays disposable. It covers the no-slicer precedence case and 0.3's "no Homebrew, no
  Xcode". macOS 27 still needs its own run (a 27 VM, or a scratch user on the host), not the
  owner's account.
