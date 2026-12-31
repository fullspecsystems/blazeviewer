# Blaze Viewer

Shared project instructions for Codex, Claude Code and human contributors. Edit this file once.
The root `CLAUDE.md` imports it. Check the relevant crate's `CLAUDE.md` for local conventions.

**Make the user's next likely action feel instant. Keep viewing private.**
Each change should improve a likely interaction or have negligible performance cost.
Blaze is a keyboard-first viewer for photos, videos, archives, PDFs, discs and 3D models.
Treat browsing speed, quality after stopping, responsive controls and uninterrupted playback
as separate things to measure.

## Start here

1. Check `git status -sb`, fetch `origin/main` and read recent changes. On shared `main`,
   fast-forward when safe. Preserve other work, including unrelated edits in a file you need.
   Check the diff before staging, stage selectively and fetch again before pushing.
2. Find the task in [Taskmaster](.taskmaster/tasks/tasks.json) and read the relevant plan's
   **Handoff** in `.taskmaster/docs/`. Check who owns shared files. For parallel work, record
   your scope before overlapping changes. Rowan normally covers Mac and the Windows ARM64 VM,
   Ember covers Windows x64 on Gremlin, and the site team works in `../blazeviewer-site`.
3. Read [Where code goes](docs/where-code-goes.md) before adding a subsystem or extending
   `AppCore`. Follow current code, manifests, scripts and tests when historical plans disagree.
4. **Test first.** Reproduce a bug or write the failing test before changing behaviour. For a
   performance change, capture a baseline with the same corpus, build profile and hardware.

## Where to work

| Concern | Starting point |
|---|---|
| Pure playlist, shuffle, navigation, prefetch, residency, thumbnails | `crates/blaze-core`. Keep this deterministic, free of I/O, GPU, platform branches and unsafe code. |
| Shared behaviour | `crates/blaze-app-core/src/`. Put decisions in a testable subsystem and orchestration in the matching `app_core_impl/<concern>.rs`. Add both halves together. Keep new feature methods out of `app_core_impl.rs`. |
| Input and commands | `blaze-cli` parses arguments. Follow `action.rs`, `keymap.rs`, events, effects and menu state in `blaze-app-core` through both hosts. Check held keys, focus loss and context-specific bindings. |
| Sources and media | `blaze-source` owns item access and archives. `blaze-decode` owns decoding, posters and media probes. `blaze-dvd` reads DVD title and clock data. `blaze-tags` reads audio tags and hides them from FFmpeg. `blaze-mesh` handles model geometry and camera logic. `blaze-photos` talks to Apple's Photos (Mac only). |
| Colour, presentation and export | `blaze-color` for colour math, `blaze-render` for wgpu, textures and presentation, `blaze-hud` for overlays, `blaze-encode` and `blaze-jpegli` for export. |
| Mac | `crates/blaze-mac-ffi/src/lib.rs` bridges Rust to `mac/Sources/BlazeViewerMac/` (SwiftUI/AppKit). `CoreModel.swift` drives the core. The app and Quick Look extension share the Rust dylib. Regenerate the bridge via the host build script. |
| Windows and Linux | `crates/blaze-app/src/` owns the winit shell, platform integrations and egui UI. `blaze-ui` owns reusable controls and design tokens. `blaze-fonts` finds the PC's fonts for scripts the interface font lacks. |

Keep policy shared and OS APIs behind small platform helpers. Check **both** the winit
`AppCore` literal in `blaze-app/src/main.rs` and `AppCore::new_host` when adding state.
A green Mac build can miss a broken winit initialiser. Outside macOS the Mac bridge is a stub.

Read local notes when relevant, especially for [item kinds](crates/blaze-app-core/CLAUDE.md),
[archives](crates/blaze-source/CLAUDE.md), [decoders](crates/blaze-decode/CLAUDE.md),
[HUD icons](crates/blaze-hud/CLAUDE.md) and [egui components](crates/blaze-ui/CLAUDE.md).
Check the feature gates and the actual producer chosen on each platform.

## Performance

- **While blazing**, aim for keypress to photon within one refresh (~8.3 ms at 120 Hz).
  Prefetch in the direction of travel. A keypress rebinds a resident texture. Keep decoding,
  uploads, I/O, waits and per-frame heap allocation off this path. Reuse staging buffers.
  Hold-to-blaze advances to ready frames at display cadence, with a preview when necessary.
- **When parked**, measure both response and time to full quality. Refine from embedded preview
  to display fit to original as needed. Anticipate zoom, 1:1, rotate, compare, fullscreen, Details
  and Play. Reuse results within an enforced RAM/VRAM budget. Check costs before allocating.
- Run expensive work on cancellable, prioritised workers. Reject stale completions by item,
  generation and requested geometry. Keep the UI thread and Swift main actor responsive.
  Never read a whole archive or film to show its tile. Check new item kinds against every
  byte-read path, including metadata and background prefetch.
- The UI thread never asks another drive anything, not even whether a file is there. On the Mac that includes
  `URL(fileURLWithPath:)`. `scripts/fs-trace` shows who asks.
- Compare alternatives behind a swappable boundary. Report interaction, sample count,
  hardware, fit, cold/prepared state and p50/p95/p99. Separate draw submission, presentation
  and physical display latency. Use `--metrics` for stages, `PB_PERF=1` for interactions,
  `PB_VIDEO_DIAG=1` for playback, `PB_STALL_DIAG=1` (Windows) for each time the window's thread stood still, with its
  stack, and `ab_report` in `blaze-render` for resampling comparisons.

## Privacy

- Passive viewing must leave no app-maintained viewing history. Keep pixels, metadata, search
  results, resume positions and derived previews in RAM/VRAM. No recent-files list, content
  logs, thumbnail database, extracted archive files or exit-time cache writes. Audit new I/O
  and helper processes. Preserve the `viewing_a_*_writes_nothing_to_disk` tests.
- The picker may remember **one folder** after an explicit open (`last_folder`, ADR-022).
  Pinning `picker_dir` clears it from memory and disk, including on upgrade. This holds even
  when the pin is unavailable. Unpinning starts empty. Keep the live navigation root separate.
- Look at files beside an item only when its source allows it (`ItemSource::beside`, ADR-025).
- Explicit edits, saves, exports and preference changes may write the requested data. Preserve
  destructive-action confirmations. Keep archive/PDF password reuse session-only, use
  redacted `SecretString`, prompt only on explicit action and clear secrets on teardown.
- Sending viewing content or metadata off-device requires informed opt-in. Explain the
  destination and payload. Check the configured AI backend and auto-describe setting.
  Keep results in memory. Do not promise control over OS traces such as Windows ShellBags.
- Use synthetic fixtures, disposable profiles and read-only access to personal media.
  Keep private samples, screenshots, paths, logs and credentials out of commits. Scope test
  input to the test window and mute automated playback unless listening was requested.
  See [privacy decisions](.taskmaster/docs/decisions.md) and the relevant plan for exceptions.

## Interface and copy

Keep controls discoverable and dismissible. Default to centred fit without cropping. Share
actions across keys, menus, toolbar and context menus. Treat the keymap as authoritative.
Check empty, loading, error, paused, resized and fullscreen states where applicable.

- **Shortcuts: a combination works everywhere, and a bare key is for viewing.** Combinations with Command
  or Ctrl do the same beside the photo and while a list has the keys. Bare letters and numbers belong to
  the photo, because in Browse's list they find a name. So:
  - Whatever people want in both places has a combination, and menus show that one. A bare key may do the same.
    No new command gets only a bare key.
  - A command that would be about something else than the selected rows, such as Export or Recursive, does nothing
    from the list and says where the keys are.
  - A bare letter or number never moves, copies, renames or deletes a file. 1 to 5 are kept free for ratings.
  - Esc closes Blaze at once, in the file browser too. Only a dialog, typing and work that would be sad to
    lose come first.
  - Use what the system's own programs use, don't add a second key where there are enough, and try French and
    German keyboards. All keys and decisions are in the [shortcuts plan](.taskmaster/docs/shortcuts-plan.md).
- **Mac** uses native SwiftUI/AppKit conventions. Before Mac UI design or review, read the
  [Mac app skill](.claude/skills/mac-arsed-mac-app/SKILL.md) and the
  [native UI plan](.taskmaster/docs/macos-native-ui-plan.md).
- **Windows/Linux** use `blaze-ui` components and tokens. Compose dialogs in `dialog.rs`.
  Add reusable controls to `blaze-ui` and its gallery, then check both themes with
  `cargo run -p blaze-ui --example gallery`. Preserve the guarded brand accent, neutral
  secondary actions and danger styling for destructive actions.
- Use Font Awesome **Free** solid for HUD and egui icons, never Pro: the repo is public
  and `include_str!` ships the SVG text. If Free lacks a glyph, adapt a Free one or draw it.
  Rebuild overlays only when content changes. Check redistribution rights before bundling
  other assets.
- Use **US English** in both UIs, help, errors and the changelog. Match wording across hosts,
  use Title Case section headings and sentence-case settings, and avoid em dashes in app copy.
  Use Canadian English in internal prose. Preserve identifiers and matched error strings.

## Build and test

Run from the repository root. Use the pinned Rust toolchain and `--locked` for verification.
Before chasing a strange capture, timing or test window, read [testing pitfalls](docs/testing-pitfalls.md).
Select tests for the actual code paths changed. See [CI](.github/workflows/ci.yml) for exact
jobs and [runner notes](.taskmaster/docs/self-hosted-runners.md) for machine setup.

```sh
cargo fmt --all --check
cargo test --locked -p blaze-core -p blaze-app-core
cargo clippy --locked -p blaze-core -p blaze-app-core --all-targets -- -D warnings
```

Cargo never removes old build output, and it once filled 1.5 TB. `scripts/clean-caches.sh` shows how
large the caches are, and `--delete` empties those over 100 GB. Run it about once a week.

Use property tests for navigation and cache invariants, headless render comparisons for
pixel changes and fuzz targets for untrusted formats. The coverage goal is above 80% using
`cargo llvm-cov`. Run relevant ignored or device tests explicitly and report skips.

### Mac

```sh
scripts/build-swift-host.sh --debug --ffvideo
swift test --package-path mac
cargo test --locked -p blaze-mac-ffi -p blaze-app-core -p blaze-decode --features ffvideo
```

Build the Swift host before Swift tests, especially after changing the bridge. For changes
to a standalone Swift package also run `swift test --package-path mac/<package>`.
The normal CI app build uses `--no-ffvideo`. Exercise both configurations for routing changes.
Dev `--ffvideo` can use Homebrew. For a local optimised build with the pinned libraries use

```sh
scripts/build-swift-host.sh --release --bundle-ffmpeg
open "$PWD/target/swift-host/release/Blaze Viewer.app"
```

### Windows and Linux

- Windows uses native PowerShell. Run `pwsh -NoProfile -File scripts/build-windows.ps1 -Release -Run`
  for a representative local build with codecs. A bare Cargo build omits important media paths.
  Follow the script for the matching vcpkg DLL triplet and Visual Studio environment.
  Run `cargo test --workspace --locked` and, in the configured developer shell,
  `cargo test --locked -p blaze-decode --features libheif,dav1d,ffprobe` and
  `cargo test --locked -p blaze-app-core --features ffprobe` as relevant.
- Linux uses the container gate `scripts/check-linux.sh amd64` with Docker or OrbStack.
  It tests winit with the selected Linux features. Check the AppImage feature list before
  claiming playback parity. Keep Linux support practical when changing shared behaviour.
- Test on the target OS. Before pushing from a Mac or Linux, `scripts/check-windows-types.sh` checks what only
  Windows compiles, tests included, in about a minute. Avoid temporary edits to
  tracked manifests for a cross-check. Distinguish ARM64 VM, native x64, GPU and software results.
- The ARM64 VM is the owner's working desktop. From the Mac, start every console command in it
  through `C:\Tools\runhidden.exe`: `prlctl exec "Windows 11" --current-user
  C:\Tools\runhidden.exe pwsh.exe -NoProfile -EncodedCommand <base64>`, and detach long jobs with
  `Start-Process C:\Tools\runhidden.exe -ArgumentList 'pwsh.exe ...'`. A bare `pwsh` or
  `powershell` (or `Start-Process pwsh`) opens a Terminal window on the owner's screen that stays
  until it exits. `runhidden` passes stdout, stderr and the exit code through, and GUI apps it
  starts still show.

### Media checks

Check the actual feature set and playback route before diagnosing a codec problem.

- Mac tries AVPlayer for native containers. MKV and WebM normally use FFmpeg. Windows
  uses FFmpeg for HEVC and Media Foundation for other common video codecs.
- Dolby Vision mapping is implemented in `crates/blaze-decode/src/ffmpeg/dovi.rs` with
  `ffvideo` or Windows `ffprobe`. Check the Playback row in Details for the actual path.
  The [Linux AppImage](scripts/release-linux.sh) includes `ffvideo` since 0.9.1. Enabling
  `livephoto` alone does not enable movie playback.
- PDFs render with Core Graphics, Windows.Data.Pdf or PDFium (`linux-pdf`). Check text
  selection separately. Mac uses PDFKit and the other hosts run the vendored `pdftext`
  reader in a bounded helper process by default.

Use [playback diagnostics](scripts/av-sync/README.md) for timing and
[HDR checks](scripts/hdr/README.md) for levels. Verify decoder selection, poster, playback,
paused seeks, audio, subtitles and end/replay as applicable. An SDR Screen Sharing display
cannot verify XDR output. Distinguish measured pixels, visible playback and audible checks.
See the [PDF](.taskmaster/docs/pdf-plan.md), [disc](.taskmaster/docs/bluray-plan.md) and
[Live Photo](.taskmaster/docs/live-photo-video-route-plan.md) plans for fixtures and handoffs.

## Finish and hand off

- Review `git diff`, `git diff --cached` and `git diff --check`. Confirm only intended files
  changed. Keep existing unrelated work intact.
- Update the plan's `## Handoff` with the revision, platform, checks, decisions and specific
  work still owed on another shell. Only clear a check after verifying it. For uncertain
  cross-platform UI changes, keep a way to restore the old behaviour. Document the
  fallback, how to compare it and when to remove it.
  Use direct coordination for blockers. A queued message does not establish receipt.
- When a strange result turns out to come from the environment, a tool or a quirk rather than
  the code (or a stubborn bug has a cause worth knowing), add it to
  [testing pitfalls](docs/testing-pitfalls.md): the symptom as it looked, the real cause and
  the quick check that tells them apart. Keep it general; the repository is public.
- Taskmaster uses `master.tasks[]` with numeric task, subtask and dependency IDs. Check both
  [active tasks](.taskmaster/tasks/tasks.json) and the [completion archive](.taskmaster/archive.json)
  before assigning IDs. Preserve history, descriptions, status, priority and dependencies.
- For user-visible changes, update the relevant section under Unreleased in [CHANGELOG.md](CHANGELOG.md)
  and [website handoff](docs/website-handoff.md) with platform differences and affected
  guides or screenshots. Skip changelog entries for internal refactors, tests and CI.
  For help links, run `python3 scripts/check-doc-links.py --public-dir ../blazeviewer-site/public`
  against the site build or use `--live` after deployment.

## Licensing and releases

Follow [LICENSE.md](LICENSE.md), [third-party notices](THIRD-PARTY-NOTICES.md) and the
[FFmpeg compliance notes](.taskmaster/docs/ffmpeg-compliance.md). Audit new dependencies,
including transitive encoder dependencies. Keep shipped encoders permissively licensed,
LGPL components dynamically replaceable and GPL/nonfree builds out of distribution.
Check the actual bundled libraries, including the Mac core dylib, with
`scripts/bundle-ffmpeg-macos.sh "target/swift-host/release/Blaze Viewer.app" --audit-only`.
Windows uses dynamic vcpkg triplets. Keep the codec scripts and notices in sync.

A local release-profile test build is separate from publishing. For an authorised release,
read the [release skill](.claude/skills/cutting-a-release/SKILL.md) first. Use a clean tree,
the platform scripts and the documented verification steps. Mac ships a notarized DMG with
Sparkle, Windows ships Velopack x64 and ARM64, and Linux ships an AppImage. A tag records
the release. The hosted [release workflow](.github/workflows/release.yml) is manual and paid.
Do not dispatch it as part of the local procedure.
