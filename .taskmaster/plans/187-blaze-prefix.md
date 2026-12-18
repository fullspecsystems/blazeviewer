# Internal crate and bridge names (#187)

On 2026-12-18 the owner chose `blaze-` for the internal packages. This supersedes the
internal naming decision in the [July product rename](../docs/rename-blazeviewer.md).
Older tags, design notes and test logs still describe the paths at the time.

| Before | Current |
| --- | --- |
| `crates/pb-*`, `cargo test -p pb-core` | `crates/blaze-*`, `cargo test -p blaze-core` |
| `pb_app_core::pb_key::PbKey` | `blaze_app_core::blaze_key::BlazeKey` |
| `PbBreadcrumb`, `PbPDFText`, `PbQuickLookPages`, `PbSeek` | `BlazeBreadcrumb`, `BlazePDFText`, `BlazeQuickLookPages`, `BlazeSeek` |
| `PbMacFfi`, `PbCore`, `PBCatch` | `BlazeMacFfi`, `BlazeCore`, `BlazeCatch` |
| `libpb_mac_ffi.dylib`, `pb_preview.h`, `pb_preview_*` | `libblaze_mac_ffi.dylib`, `blaze_preview.h`, `blaze_preview_*` |

After pulling, run `scripts/build-swift-host.sh` before opening the Mac package in
Xcode. It regenerates the bridge and stages the one shared library used by the viewer
and its Quick Look extension. The Windows and Linux launch scripts keep their names.

## Compatibility

- The app name, executable, installer identities, file associations, config paths,
  version, update channels, feeds and signing identities stay the same.
- Keep `BlazeViewerToolbar` and the saved `pb.*` item identifiers. AppKit uses them
  to restore the user's toolbar. The Windows single-instance message tag stays `PB14`.
- Keep `PB_*` environment variables, the `PBBuildID` plist field, `--pb-open`,
  `--pb-door-shot` and `--pb-f-smoke`. The private Quick Look constants now begin
  with `BLAZE_PREVIEW_`. The existing `PB_PREVIEW_OUT` test variable is independent.
- Keep the `photoblaze-notary` Keychain profile, the `vcpkg-pb` install path and
  the old patch markers detected by `scripts/setup-libheif.ps1`. No one needs to
  recreate a signing profile or reinstall codecs.
- Use the old paths for links to old commits. To trace a renamed file, use
  `git log --follow -- crates/blaze-core/src/lib.rs`.

## Handoff

**Rowan, 2026-12-18.** The rename is `c91d32e5`, based on `84ff7bc8`. The separate
test-only change `21efaab6` measures flat capitals across fonts and keeps the original
Windows sample. Both snapshots showed the same 0.64 px mismatch for a P in the Mac
font at 125% scale. The test tolerance and production drawing code are unchanged.

**Compatibility checks.** Compared all 14 renamed crates, their targets, features
and dependencies. Both Cargo dependency graphs match after mapping the names.
The 91 environment and build keys matched. Using an isolated home, the 0.8.0 core
saved a pinned path, toolbar visibility, slideshow interval and F5 shortcut. The
renamed core read them without changing either TOML file. All 26 Mac toolbar
identifiers and both bundle manifests matched the 0.8.0 tag. An isolated AppKit
test saved a seven-item custom layout with the 0.8.0 toolbar controller and
restored the same order with the renamed controller. The harness passed the
configuration directly, with autosaving off to protect the real preferences.

**Mac.** The bundled release app and extension passed ad hoc signature verification,
load the same renamed library and have no external FFmpeg dependency. A C caller
linked the shipped dylib through the new header, rendered a two-pixel PNM, checked
both colours and released the preview. The Mac workspace excluding the winit app,
the FFmpeg demux tests, all four Swift suites, Clippy and formatting passed.
A clean checkout of `21efaab6` also built the debug app without FFmpeg. On that
revision, 2,310 Rust workspace tests, 14 demux tests and 65 Swift tests passed.
The Mac app has no egui dependency. The workspace runs the headless UI tests
for the other two platforms as well. Rebuilt the bundled release at `e01c2e57`,
checked its build ID and signatures, repeated the Quick Look render and compared
`--help` to the 0.8.0 DMG. The archive card's native Open button appears as a
placeholder in `--pb-door-shot` on 0.7.0, 0.8.0 and the renamed build. In an
isolated AppKit panel the actual SwiftUI card drew the button and one click
invoked its action exactly once.

**Linux.** At `c91d32e5` the Linux gate passed on both architectures (Clippy,
1,982 tests apiece, release build). Built both AppImages in separate clean
checkouts. Their `--help` output matched the respective 0.8.0 downloads, and
`--version` gave the expected build ID. Checked desktop PDF registration, the
PDFium notice and library resolution, including bundled PDFium, FFmpeg and
libheif. All 23 headless UI tests passed on each architecture at `21efaab6`.
Run the builds one at a time on a memory-constrained host.

**Windows.** [Gremlin x64](https://github.com/fullspecsystems/blazeviewer/actions/runs/50348134152/job/155318026859)
passed the full Windows CI job on `21efaab6` including the native codec variants.
On Windows ARM64, a clean checkout of `c91d32e5` passed the workspace tests,
including 86 renderer tests run serially. Another 560 decode tests with the native
codecs and 1,335 app-core tests with FFmpeg passed. The latter needed a serial
relink after concurrent MSVC linkers ran low on space. Built the ARM64 release
with the full codecs, staged its seven native DLLs from the import tables and
ran the executable with only system directories on PATH. Verified the ARM64
machine type, product metadata, clean build ID and CLI help. All 23 UI tests
also passed on ARM64 at `21efaab6`, including both breadcrumb samples.

**Other checks.** Checked fuzz targets, shell and PowerShell syntax, documentation
links and the move verification script. In `0296b8c5`, refreshed the standalone
PDF probe's lockfile for an existing dependency. All 14 probe tests passed.

**Cross-platform debt.** At release, test the signed upgrade from 0.8.0 via
Sparkle and both Windows channels. On Mac, check the saved toolbar after a real
update and check Finder's Quick Look registration. On Windows, check the installed
file associations and single-instance handoff. On Linux, open a PDF from a
desktop file manager on the new AppImage. No new interaction needs porting.

**Claimed.** No active edits. The remaining checks belong to the next release.
