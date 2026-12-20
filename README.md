# Blaze Viewer

<!-- TODO: Come up with a wordmark and show it here (and in the about screen, and the website -->

Blaze Viewer lets you blaze through images as fast as your monitor refreshes. It is a flexible viewer for images and videos with a central, underlying obsession: everything should feel as fast as possible and the app should never get in your way.

- You almost never wait for images to load
- Everything is controlled with customizable keyboard shortcuts
- Virtually all modern image and video formats just work — even Apple Live Photos and HEIC files
- Movie and disc playback is available on macOS and Windows. On Linux it requires a build with `ffvideo`, which the current AppImage omits.
- During movie playback, move the pointer to the bottom of the window to see the controls. Adjust movie volume on the left, or choose audio and subtitle tracks on the right. Press `M` to mute or restore audio.
- **Settings → Video → Night mode** is off by default. Turn it on and reopen the movie to raise quiet scenes and soften loud ones as you watch. It changes the volume throughout the movie. Leave it off to preserve the contrast between dialogue and action. On Mac it applies to discs, MKV and other video decoded by Blaze. Movies played by Apple's native player, typically MP4 and MOV, are unaffected.
- Open an unencrypted Blu-ray folder and press `P` for the main feature. Compatible full clips play in playlist order. You can browse extras with Space. If Blaze can't identify or play one complete movie, choose **Browse Clips**.
- On Mac and Linux video builds, Blaze can apply Dolby Vision mapping to compatible HEVC files and combine matching layers on Profile 7 UHD discs and MKVs. During playback, Details reports whether Blaze is using the enhancement layer, mapping alone or the base picture. Output uses Blaze’s HDR or SDR rendering. Native Mac playback and Windows Media Foundation use their existing paths.
- Open an unencrypted DVD folder or its `VIDEO_TS` directory. Press `P` to play the selected title, even when it spans several VOB files. Use Space and Backspace to browse the titles. Blaze supports linear titles, chapters, audio languages and DVD picture subtitles. It skips menus, multi-angle titles and incomplete titles.
- On a disc with several playable titles, use **Playback → Titles** or the list button in the movie controls. **Shift+T** shows thumbnails. At the end of an episode, **P** replays it and **Shift+Space** plays the next one if available. **Settings → Video → Play the next episode automatically** is off by default and stops before extras.
- Interlaced DVDs play at field rate by default. To compare with the original, turn off automatic deinterlacing under **Settings → Video → Playback**, then reopen the title. The setting also covers interlaced files played through FFmpeg on Mac and Linux video builds.
- On Mac and Windows, pause on a movie file for a moment, then choose **Playback → Chapters** to start at a specific chapter. Hover over the scrubber for a chapter title and time.
- While playing or paused, hold `⇧⌘` on Mac or `Ctrl+Shift` on Windows and Linux video builds. Press `←` for the previous chapter or `→` for the next. After three seconds, `←` with those modifiers restarts the current chapter.
- During videos and slideshows, the pointer hides after three seconds over the picture. Move it to bring it back. In Settings → General → Hide idle pointer, choose **Always** to include ordinary browsing or **Never** to keep the pointer visible.
- On Mac, Windows and the Linux AppImage, PDFs appear alongside photos. A single page is already in view. On a multi-page PDF, press `P` to browse pages with thumbnails. Use **Go → Go to Page…** (`⌘G` on Mac, `Ctrl+G` elsewhere) to jump by page number. Use Previous Folder or Parent Folder to return to the file.
- Drag across PDF text and press `⌘C` on Mac or `Ctrl+C` on Windows and Linux. Drag elsewhere to pan, or hold Option on Mac or Alt on Windows and Linux to pan over text. Press `T` for the page’s original text.
- On Mac and Windows, you can also right-click a selection and choose **Copy Text**, and the Text tab recognizes text in images. On every platform, the Text tab reads QR codes.
- You can browse nested folders or archives (zip/7z/tar/rar) without extracting them. Encrypted archives are supported.

For a feature or change to ship, it has to pass a simple, evidence-based test:
_will this make it faster, or have near-zero performance impact?_

If not, it doesn't ship.

## About This Project

Blaze Viewer started in July 2025 as a proof of concept: lots of photo viewers feel slow and make you wait for images to load. But what if you just want to _blaze_ through a large photo library at maximum speed? How could one build the fastest photo viewer possible?

Blaze Viewer was born to answer that question, and make viewing photos fast and effortless, yet keep all the flexibility and features you expect from a modern photo viewer at your fingertips.

## How It's Made

Blaze Viewer is written in Rust and renders through [wgpu](https://github.com/gfx-rs/wgpu) (Direct3D 12 on Windows, Metal on macOS, Vulkan on Linux), so the core is cross-platform from the ground up. The image hot path is hand-written wgpu on every platform; the surrounding chrome — settings, dialogs, etc. — uses [egui](https://github.com/emilk/egui) on Windows and Linux, while macOS wraps the same Rust engine in a native SwiftUI shell that follows modern macOS conventions.

The speed comes from the architecture, not from micro-tuning the GPU. Images are decoded no larger than the screen shows, an embedded preview is shown instantly and swapped for the full decode when ready, and a direction-biased ring of neighbours is decoded and uploaded into resident GPU textures _ahead_ of you. By the time you press a key, the next frame is already there. Everything feels instant.

The codebase is a Cargo workspace split into crates:

| Crate | Responsibility |
| --- | --- |
| `blaze-core` | Navigation, prefetch and cache residency |
| `blaze-source` | Reading files and archive entries |
| `blaze-decode` | Image, document and video decoding |
| `blaze-encode`, `blaze-jpegli` | Export codecs and the JPEG encoder bridge |
| `blaze-color` | Color management |
| `blaze-mesh` | 3D model loading and rendering |
| `blaze-render` | GPU presentation and fit-to-screen geometry |
| `blaze-ui`, `blaze-hud` | egui components and viewer overlays |
| `blaze-app-core` | Shared actions, shortcuts, timing and settings |
| `blaze-cli` | Command-line options shared by both shells |
| `blaze-app` | Windows and Linux application built with winit |
| `blaze-mac-ffi` | Shared Rust library for the SwiftUI app and Quick Look extension |

Video support covers modern codecs — using the OS decoders where they suffice and [FFmpeg](https://github.com/FFmpeg/FFmpeg) where they don't — with customizable subtitle support built in.

## Download & Install

Grab a build for your platform from [blazeviewer.app/download](https://blazeviewer.app/download). Windows, macOS, and Linux each auto-update in place, so you only download once.

- **macOS** (Apple silicon, macOS 14+) — [download](https://downloads.blazeviewer.app/latest/mac)
- **Windows** (64-bit, Windows 10/11) — [download](https://downloads.blazeviewer.app/latest/windows) · [ARM64](https://downloads.blazeviewer.app/latest/windows-arm64) · [portable zip](https://downloads.blazeviewer.app/win/BlazeViewer-win-Portable.zip)
- **Linux** (AppImage) — [x86_64](https://downloads.blazeviewer.app/latest/linux) · [aarch64](https://downloads.blazeviewer.app/latest/linux-arm64)

## Building from Source

You'll need the Rust toolchain via [rustup](https://rustup.rs); the exact version is pinned in `rust-toolchain.toml` and installed automatically on first build.

```sh
git clone https://github.com/fullspecsystems/blazeviewer.git
cd blazeviewer
```

**Linux** — a plain Cargo build omits PDFs. For the AppImage feature set, including PDFs, HEIC and Live Photos, run these commands in Bash. For full movie playback and chapters, install the FFmpeg development libraries including `libavfilter-dev` and add `ffvideo` to the feature list. The setup script downloads and verifies a pinned, non-V8 PDFium build for x86_64 or ARM64. The AppImage includes it.

```sh
source scripts/setup-pdfium.sh
cargo run -p blaze-app --release --features livephoto,blaze-decode/libheif,linux-pdf
```

**Windows** — use the build script, not a bare `cargo run`. It enters the VS Developer shell FFmpeg needs and builds with the ship feature set (`libheif,dav1d,ffprobe`):

```powershell
pwsh scripts/build-windows.ps1 -Run          # add -Release for an optimized build
pwsh scripts/build-windows.ps1 -NoNative -Run # skip the native libs (no vcpkg needed)
```

**macOS** — `blaze-app` doesn't build here; the Mac app is the SwiftUI host over the Rust engine:

```sh
scripts/build-swift-host.sh --debug --run   # dev video needs `brew install ffmpeg`
```

On macOS, run `cargo test --workspace --exclude blaze-app` to skip the Windows and
Linux shell. This still runs the headless `blaze-ui` tests for those platforms.
The Mac app uses SwiftUI and AppKit. To test a native package, run a command such
as `swift test --package-path mac/BlazePDFText`.

Common workspace commands:

```sh
cargo test                              # Windows and Linux only. Unit, property, and golden-image tests
cargo clippy --all-targets -- -D warnings
cargo fmt --all
cargo bench                             # Criterion microbenchmarks over the corpus
cargo run -p blaze-ui --example gallery # preview the design system (light/dark/both)
```
