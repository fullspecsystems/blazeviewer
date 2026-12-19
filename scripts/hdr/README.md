# HDR window checks · #146

Run these from the repo root. The **decoder audit** measures the decoded pixels
before presentation. The **window check** measures the operating system's capture
of a real Blaze window. A display meter is still needed for physical nits.

## Decoder audit

```sh
cargo test --locked -p blaze-decode --lib hdr_audit::report -- --ignored --nocapture
cargo test --locked -p blaze-decode --lib hdr_audit -- --include-ignored --nocapture
```

The first command prints the full table, including the native video posters
(on Windows, MP4 and an MKV with no container colour tags). The second asserts
the individual backends. Add `--features ffvideo` before `--lib` for the FFmpeg
path where available.

The audit and playback clips use exact limited-range YUV samples from
`make_card.py`. Encoding from RGB previously moved the 10-bit patches two to
four codes high and hid a matching conversion error in FFmpeg poster decoding.
Run `cargo test -p blaze-decode --features ffvideo --lib ffmpeg_exact_motion`
to check both the poster brightness and the planar playback codes.

## Window check

Build Blaze first. The runner creates one temporary test profile and window per
card. Keep the test window visible and on one display. Quit the test by letting
it finish. The runner closes the processes it starts and removes the scratch
profiles. It transfers floating-point pixels through a pipe and prints only
numbers. The viewer gains no dependency or capture permission.

### Mac

Use Apple silicon, macOS 15 or newer and a current Xcode. The terminal needs
Screen Recording access. Automated playback also uses Accessibility to press
Play/Pause in the test process's menu.

```sh
app='target/swift-host/release/Blaze Viewer.app/Contents/MacOS/Blaze Viewer'
./scripts/hdr/check.sh --app "$app"
target/hdr-check/check --app "$app" --cases pq.png,hlg.heic --preview
```

The second run reuses the compiled tools. It compares each still with a new
background Preview instance on the same display. Preview has its own tone
mapping. Its measurements are informative. Use `--canonical` to request
ScreenCaptureKit's canonical HDR intent in place of the local display intent.

### Windows

Use native PowerShell on the HDR desktop, with Visual Studio C++ tools and a
current Windows SDK. From an existing Developer shell skip the first line.
Use `-Arch arm64` on Windows ARM.

```powershell
.\scripts\vs-dev-env.ps1 -Arch x64
.\scripts\hdr\check.ps1 --app .\target\release\blazeviewer.exe
.\target\hdr-check\check.exe --app .\target\release\blazeviewer.exe --cases 'pq.png,hlg.avif'
```

This uses Windows Graphics Capture with an FP16 D3D11 texture and checks the
DXGI output containing the test window. It sends P to the test window only.
A remote desktop or VM may expose only an SDR output. Recheck on a local HDR
desktop before drawing conclusions about brightness.

### Control a run

- Both wrappers support `--self-test`. CI compiles the tools and runs the
  synthetic tests without touching a window, monitor, input device or card.
- The default matrix is PQ and HLG in PNG, AVIF, HEIC and four HEVC clips:
  10-bit MP4 (`pq.mp4`), the same stream in MKV with no container colour tags
  (`pq.mkv`), 8-bit (`pq.8bit.mp4`) and 4K60 (`pq.4k.mp4`, which Windows
  decodes on the GPU). Use `--cases pq.heic,hlg.mp4` for a subset. JXL is an explicit diagnostic
  (`pq.jxl` or `hlg.jxl`) while its decoder produces SDR.
- Increase `--wait-ms 2000` on a slow launch. A missing card is retried
  twice. A measured error is never retried to get a pass.
- For a second monitor, open a card, move the window there, then run
  `target/hdr-check/check --pid 12345 --cases pq.png`. Repeat on each display.
  PID mode samples once and never sends input or closes that window. Specify
  only a process displaying a test card, with that window largest. An optional
  `--reference-pid 23456` compares a second viewer showing the same card on the
  same display. Use `--rect x,y,width,height` in captured pixels for the full
  six-patch strip if automatic placement fails.
- Stills come from `crates/blaze-decode/tests/fixtures/hdr`. Run
  `scripts/hdr/motion.sh` with python3 and FFmpeg (libx265) to regenerate the
  silent clips. Their right edge carries an eight-bit frame counter. The runner
  checks it advances on play and stays at a nonzero value on pause.

## Interpreting the measurements

Exit 0 means the requested checks passed. Exit 1 indicates a measured failure.
Exit 2 means incomplete or unavailable, including a flat capture, unreadable
frame counter, missing permission or SDR-only display. The runner records the
display on every capture. On Mac the two EDR values are current and potential
headroom. Screen Sharing can change both. For a repeatable baseline, leave
brightness fixed and disable any utility that boosts ordinary white into the
HDR range. Record the utility and mode if you test with it on. A hardware
brightness change may happen downstream of the captured pixels.

If macOS starts a process without a visible window, use an active local
desktop, open the app normally and retry. A visible window can also be sampled
directly with `--pid`.

The six numbers are linear RGB means in order of increasing source luminance.
The PQ card has 0, 100, 203, 400, 1000 and 4000 nits. HLG has 0, 50, 100, 203,
400 and 1000. The detector takes per-channel medians inside each patch. It
checks the absolute level, so a uniform white-scale error stays visible.

Blaze's reference is nits / 203 in multiples of SDR white, with the shader's
highlight curve above it. On Mac SDR white is EDR 1.0 and the curve's headroom is
the display's potential EDR. On Windows the runner divides each capture by SDR white
(Windows' SDR content brightness, in scRGB units) and uses the panel's peak over SDR
white as the headroom. The output line shows both. `PB_HDR_LEGACY=1` restores
Blaze's earlier Windows mapping (reference white at 80 nits, no curve) for A/B, and
fails this check.
The check allows 6% or 0.02 absolute error for captures and 3% or 0.015 for
channel drift on neutral patches. The decoder tests retain their tighter
tolerances. Mac native playback goes through AVPlayerLayer, which owns its
display transform. Check extended range, clipping, neutrality and pause
stability there. Inspect the reported playback-to-poster differences separately.
Keep the exact build, display, capture intent and OS with any results.
