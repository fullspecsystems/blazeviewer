---
name: cutting-a-release
description: Cut and publish a Blaze Viewer release — Windows (Velopack), macOS (DMG + Sparkle), Linux (AppImage) — build, sign, upload, verify, plus every known release trap (vpk re-runs, cumulative feed, dirty-tree gate, YubiKey ssh, EdDSA key). Use whenever cutting, publishing, retrying, or debugging a release or the update feeds.
---

# Cutting a Blaze Viewer release

All three platforms build + sign **locally** (hosted GitHub Actions is too
expensive; the `v*`-tag auto-build was removed from release.yml). Read the
platform section you're releasing, then the numbered procedure at the end.

## Windows — Velopack

**Windows** ships **Velopack** (per-user installer + auto-update), built + signed **locally**:
`pwsh scripts/release-windows.ps1 -Upload` builds with libheif, signs the exe + `Setup.exe` +
`Update.exe` via Azure Trusted Signing, `vpk pack`s a full release, and rsyncs the flat feed to
`downloads.blazeviewer.app/win`. The app reads that feed over HTTP (`update.rs` `FEED_URL`) and
self-updates — downloads in the background, installs on quit. Version comes from
`crates/blaze-app/Cargo.toml`, so it always matches the app; the Windows *feed* needs **no tag and no
GitHub Release** to work. (We still tag every release — step 2 — but as a record of what was built,
not because Velopack reads it.)

*Architecture:* the script defaults to the host arch and takes `-Arch x64|arm64`. **x64** ships as the
historical `win` Velopack channel; **ARM64** as `win-arm64` — both land in the same flat feed dir, and
an install only ever auto-updates within its own channel (Velopack tracks the channel the app was
installed from, so `update.rs` needs no arch logic and the two never cross). Each arch is built on its
own **native** box (no cross toolchain wired up), after building that arch's native decode libs
(libheif, dav1d, **and FFmpeg** — tasks #76 / #100) once with `scripts/setup-libheif.ps1 -Triplet
<arch>-windows` — the **DLL** triplet, *not* `-static-md` (task #77: LGPL relink; a static build
cannot ship, and `release-windows.ps1` throws if it can't find `installed\<triplet>\bin\heif.dll`).
The script pins the vcpkg tree to a recorded commit (`-VcpkgRef`) and installs all three ports;
`blaze-decode/build.rs` picks the vcpkg triplet from the target arch. The ship
feature set is `--features libheif,dav1d,ffprobe`. The VC++ runtime ships beside the exe (step 6a'' of the script), so Setup installs nothing first.

> **`ffprobe` needs a VS Developer shell — it's the first feature that does.** FFmpeg's
> `bindgen` runs its own clang, which reads `INCLUDE` to find `stdint.h`; a plain `cargo build`
> never needed that, because rustc finds the MSVC linker itself. `scripts/vs-dev-env.ps1` handles
> it (release script + both CI lanes call it; it no-ops if you're already in a dev shell), and VS
> already ships the required libclang at `VC\Tools\Llvm\{x64,ARM64}\bin` — nothing extra to install.
> It also needs `VCPKG_ROOT` **exported**: the `vcpkg` crate `ffmpeg-sys-next` uses has no `~/vcpkg`
> fallback, unlike our own build.rs. FFmpeg here is **demux/metadata only** (MF still decodes
> everything) — the setup script patches the port to a trimmed build, which is the difference
> between **+3.06 MB** and +16.42 MB on the exe.

## macOS — DMG + Sparkle

**macOS** is **built locally on the owner's Mac** via `scripts/release-macos.sh` (Developer ID +
notarization), then published to `downloads.blazeviewer.app/mac` with
`scripts/release-mac-upload.sh` — which scp's the DMG + appcast **straight from the Mac** to
jdlien.com and repoints the `BlazeViewer-latest.dmg` symlink (the remote `mac/` dir is
jdlien-owned, no sudo). No Windows detour: `scripts/release-mac-upload.ps1` is the equivalent for
running the upload from the Windows box, but the whole Mac release now stays on the Mac. Hosted
GitHub Actions is too expensive to use, so `.github/workflows/release.yml` — which builds the DMG
on a hosted `macos-15` runner — is **`workflow_dispatch`-only (dormant)**; a `v*` tag no longer
auto-triggers it. A GitHub Release for the DMG, if wanted, is created manually. Signing setup is
in `.taskmaster/docs/release-signing.md`.

macOS **auto-updates via Sparkle** (task #65) — the in-app equivalent of Windows' Velopack. The
`.app` embeds `Sparkle.framework` (assembled by `build-swift-host.sh`, since a SwiftPM executable
has no Xcode "Embed Frameworks" phase) and reads an EdDSA-signed `appcast.xml` next to the DMG
(`SUFeedURL` in `Info-swift-host.plist`). `release-macos.sh` re-signs Sparkle's nested helpers with
the Developer ID (inside-out, before the app) and, after notarizing, EdDSA-signs the DMG and writes
`dist/appcast.xml` (`scripts/generate-mac-appcast.sh`); `release-mac-upload.ps1` publishes that
appcast alongside the DMG. The **private EdDSA signing key lives only in the release Mac's login
keychain** (generated once via Sparkle's `generate_keys`; the public `SUPublicEDKey` is committed in
the plist) — **back it up** (`generate_keys -x`); losing it means no future build can be signed for
auto-update without shipping a new public key via a stopgap manual update.

## Linux — AppImage

**Linux** ships a self-contained **AppImage** — one executable the user downloads, `chmod +x`es, and
runs; **no `apt install`, no dependency hunt.** Built locally with `scripts/release-linux.sh` (→
`dist/BlazeViewer-<version>-<arch>.AppImage`). It builds the full-feature release binary
(`--features ffvideo,livephoto,blaze-decode/libheif,linux-pdf`) and uses **linuxdeploy** (fetched to `dist/appimage-tools`)
to bundle the *specialized* decode libraries — libheif, FFmpeg, and the AV1/HEVC codecs — while
leaving the ~universal system stack (glibc, GTK, Mesa/GL, X11, Wayland) to the host, per the AppImage
excludelist. Our libraries come from
`scripts/build-linux-libs.sh`, with libheif's decoders built in, and the launcher sets no
`LD_LIBRARY_PATH`, which every program Blaze starts would inherit. **Sound** goes through the desktop's
own `libpulse-simple.so.0`, loaded when first needed, so it isn't bundled. PipeWire answers to it too.
**Unsigned** (no Developer-ID/GPG equivalent yet), but it **does self-update** (below).
`dist/` is git-ignored, so the artifacts never get committed.

`release-linux.sh` builds for the **host arch**, so from a Mac/Windows box (no Linux VM needed) use
**`scripts/release-linux-docker.sh [amd64|arm64|both] [--upload] [--skip-gate]`** — it builds an **Ubuntu 22.04**
container (`scripts/appimage.Dockerfile`, with our own FFmpeg, libheif, libde265 and dav1d) and
runs `release-linux.sh` inside it. `both` builds x86_64 then aarch64; `--upload` publishes the
result afterwards (see below). On **Apple Silicon + OrbStack** `linux/amd64` runs under **Rosetta**,
so the **x86_64** artifact (what most Linux users need) builds at near-native speed; `arm64` is
native. It uses a container-only `CARGO_TARGET_DIR` (a cached volume) so it never clashes with the
host's macOS `target/`, and `APPIMAGE_EXTRACT_AND_RUN=1` so no FUSE/`--privileged` is required. The
build distro sets the glibc floor: 2.35, so Ubuntu 22.04 and later. The build stops if the bundle
needs more. Then `scripts/test-appimage.sh` opens the package on Ubuntu 22.04, 24.04 and 26.04.
Don't publish one that fails there: the build image can't show what breaks on a user's system. **AppImages can only be built on Linux** (the container
*is* that Linux) — there's no native macOS/Windows AppImage build. ⚠ The container build image
pre-installs the Rust toolchain via `rustup-init`, whose `--component` takes a **comma-separated**
list (`rustfmt,clippy,…`) — a space-separated list makes it reject the second component.

**Publishing + auto-update (Linux) — the JSON-feed self-replace model** (the Velopack/Sparkle analog
for AppImages). `scripts/release-linux-upload.sh` (or `release-linux-docker.sh … --upload`) scp's the
versioned AppImage(s) + a `.sha256` sidecar each to `downloads.blazeviewer.app/linux`, writes a
shared `latest.json` manifest (version + per-arch url/sha256/size), and repoints the
`BlazeViewer-latest-<arch>.AppImage` symlinks; Caddy redirects `/latest/linux` (x86_64) and
`/latest/linux-arm64` (aarch64) at them. The app's `update.rs` `linux` module reads
`latest.json` in a background thread, and if it advertises a newer build for this arch it downloads
the AppImage, **verifies the sha256**, and swaps `$APPIMAGE` in place on quit (atomic rename — the
next launch is the new version). Self-gates when `$APPIMAGE` is unset (a `cargo run` / extracted
binary) or the AppImage's directory isn't writable (installed read-only) — then it just stays put.
`PB_UPDATE_FEED` overrides the feed base URL for offline testing.

## The clean-tree gate (enforced, not remembered)

> `crates/blaze-app/build.rs` stamps the build id `-dirty` on **any** `git status --porcelain`
> output — **untracked files included** — and that ships in the About dialog. Every release
> script refuses to run from a dirty tree; `scripts/release-preflight.sh` is the shared bash
> gate (release-windows.ps1 mirrors it inline — PowerShell can't source bash).
>
> ⚠️ **Why the gate is two-sided — a pre-flight `git status` is NOT enough.** Bumping
> `crates/blaze-app/Cargo.toml` changes `blaze-app`'s entry in `Cargo.lock`, but *nothing rewrites
> the lockfile until a cargo command runs* — which is the release build itself. So a tree that
> is genuinely clean when checked goes dirty **mid-build**, and the DMG ships
> `0.2.1 (abc1234-dirty)` having been verified clean minutes earlier (hit on 0.2.1,
> 2026-07-14). Hence:
> 1. **`release_preflight`** runs `cargo metadata` *first* to settle the lockfile, *then*
>    checks — turning that mid-build rewrite into an up-front, actionable failure.
> 2. **`assert_build_id_clean` / `assert_tree_clean_after_build`** run *after* the build and
>    assert what was actually stamped, so causes we haven't thought of still get caught.
>    Placed **before** codesign/notarize, so a doomed build never costs an Apple round-trip.
>
> Both honour an escape hatch — `--allow-dirty` (mac), `PB_ALLOW_DIRTY=1` (linux),
> `-AllowDirty` (windows) — for a deliberate throwaway build. **Never for a real release:** it
> only downgrades the abort to a warning; the artifact is still stamped `-dirty`.

> **Never let a tool auto-invoke a paid CI run.** Hosted runners cost real money (a macOS run is
> billed at 10×), so releases are scripted and run locally — the `v*`-tag trigger was removed from
> release.yml precisely so a tag push (or `gh release create`) can't quietly start a hosted build.
> Don't re-add an automatic hosted trigger; script the build instead.

## Which machine builds what

A release is built on **four machines**, and only one of the four artifacts comes off the
Windows desktop. Plan for that: the release is not a single sitting at one keyboard.

| Artifact | Built on | Command |
|---|---|---|
| **Windows x64** (`win` channel) | the **Windows desktop** | `pwsh scripts/release-windows.ps1 -Upload` |
| **Windows ARM64** (`win-arm64`) | a **Windows VM on the Mac** | `pwsh scripts/release-windows.ps1 -Arch arm64 -Upload` |
| **macOS** (DMG + appcast) | the **Mac**, natively | `./scripts/release-macos.sh --release` |
| **Linux** (both AppImages) | **OrbStack containers on the Mac** | `./scripts/release-linux-docker.sh both --upload` |

> **The ARM64 VM can be driven from a Mac session**, with nobody at its keyboard (0.7.0, 2026-12-11),
> as long as the owner is signed in to Windows in it. Send each script as `C:\Tools\runhidden.exe
> pwsh.exe -NoProfile -EncodedCommand <base64 of UTF-16LE>` through `prlctl exec "Windows 11"
> --current-user`, which avoids prlctl's quoting. Keep the `runhidden.exe` prefix: the owner works
> in that VM, and a bare `pwsh` opens a Terminal window on their desktop for as long as it runs
> (`runhidden` passes stdout, stderr and the exit code through). Inside the VM: `git fetch --tags;
> git checkout v<version>`, then start `release-windows.ps1 -Arch arm64 -Upload` with
> `Start-Process C:\Tools\runhidden.exe -ArgumentList 'pwsh.exe ...'` (it outlives the exec; a bare
> `Start-Process pwsh` opens a window too) from a small wrapper that writes the log and a done
> marker, and poll the marker. A long build held open in
> one `prlctl exec` gets "PrlJob_GetRetCode: Invalid argument". That error can also mean a command
> never ran, so look before retrying a start. Put the VM's repo back on `main` afterwards.

So the Mac (host + its VM + its containers) produces **three of the four**. There is no cross
toolchain for either Windows arch — each is built on a native Windows box, which is what the VM
is for.

> **This is exactly why step 2 tags before building.** Four machines must build the *same
> commit*, and the only thing that guarantees that is a pushed tag each one checks out —
> `git fetch --tags && git checkout v<version>`. Bumping the version separately on each box, or
> letting the Mac build from whatever `main` happens to be that evening, is how the ARM64 and
> x64 packages silently diverge. Tag, push, then fan out.

## Publishing from the Mac (0.9.0, 2026-12-21)

This worked with the owner away, and it kept unfinished releases private. Prefer it.

- **Build everywhere without uploading, test, then tag and publish.** Push the release commit and
  freeze main, and have every machine build that exact commit. Add the tag once all packages pass,
  so a problem found in testing doesn't leave a tag behind. This replaces tagging before the
  build in step 2: check out the commit ID instead of the tag.
- **Set `BLAZEVIEWER_SITE_DIR` to a path that doesn't exist for every build and upload.** Otherwise
  the upload hook commits to the site checkout beside the repo and may push whatever is waiting
  there. Publish the site once, by hand, after the downloads are live: `update-site-version.sh
  --version <v> --no-push` on the site's `main`, review, push.
- **Never upload a Windows `releases.*.json` as built.** `dist\feed` lists every version the build
  box has packed, but old packages are pruned from the server. Publish the new entries plus the
  ones still live. Upload packages first and the manifest last (#236 has the scripts).
- **Test the update from the real previous release on every platform.** Windows and Linux take
  `PB_UPDATE_FEED`. On the Mac, repoint `SUFeedURL` in a re-signed copy, or use the clean macOS VM
  against the live feed. After publishing, repeat it on the public feed.
- **A new Sparkle version needs the owner once.** Its `sign_update` is a new program, so macOS asks
  on the release Mac's screen whether it may use the update key. Get that answered before release
  day, with Always Allow. Check with `sign_update <any file>`, which must return at once.
- **The Mac update test on the clean VM (0.9.1).** Sparkle doesn't check the first time an app
  ever runs, so open it, quit, clear `SULastCheckTime` and open it again. macOS 15 keeps apps
  off the local network without asking, so serve a test feed from inside the VM
  (`/Library/WebServer/Documents`, `apachectl start` as root) and point a re-signed old app at
  `http://localhost/appcast.xml`. After publishing, repeat it with the public DMG and feed.
- **A Windows update test registers file types** in the account it runs in, pointing at the test
  copy. Put them back afterwards: rerun the installed app's `--veloapp-updated`, or the test
  copy's uninstall clean-up when Blaze isn't installed. Check on both Windows machines.
- **Windows downloads the full package** even with a delta in the feed (velopack 0.0.70), so the
  full package has to be there before the manifest.
- **Every picture for the guides is taken before the launch, the Windows ones too** (owner,
  2026-12-25: "This one has been a bit of a mess trying to get all the documentation pages done").
  Windows pictures need the owner at Gremlin's own screens: over Remote Desktop its displays aren't
  there, and captures come out blank or in the wrong size. So agree on a day for them before the
  release commit, and change nothing visible after it, or those pictures have to be taken again.
  Ask the docs team for "all pictures done" before asking for the go.
- **Guides and pictures go in the same publish.** Tell the docs team when the release commit is
  made. They need the signed build for pictures and can finish while the packages build.
- **What took the time on 0.10.0 (2026-12-24, about an hour from the go to live).** The ARM64 suites
  compile for 20 minutes and more in the VM, so start them on the candidate before the release
  commit, and don't repeat them when only the version and the changelog changed. The x64 machine
  needs the owner's confirmation in its own session, and so does the site push: ask for both along
  with the go. If the share with the x64 files isn't mounted on the release Mac, the ARM64 VM can
  copy them over.
- **What took the time on 0.11.0 (2026-12-28, from the release commit to live: 75 minutes, ARM64 90).** A late fix after the release commit
  means every package again, so ask the owner "anything else?" before it. The ARM64 session didn't get a single message after the VM was
  restarted, and nobody noticed for an hour. So after a restart, and before counting on another session, get an answer from it. A session
  that's listed as idle while it should be building hasn't heard you.
- **Building ARM64 from the Mac** takes 8 minutes with everything compiled: tests, signed package, try, update. `prlctl exec` cuts long
  commands short and comes back before the output is written, so send scripts as files over `\\Mac\Home` and wait for a marker file. The 0.11.0
  scripts are in `.taskmaster/local/release-0.11.0`. The GitHub job for ARM64 is red for lack of codecs (#336): run blaze-decode in the
  owner's account.
- **Compare the registry after an update with the one after a fresh install,** on Windows, line by line. Registering only writes, so what an older version
  registered and the new one doesn't stays behind for everybody who updates. Unit tests and a fresh install looked right, and every package had to be built again. (0.12.0)
- **Two working copies with one Cargo target folder share the commit in the program.** `release-windows.ps1` refuses such a package before it signs. Build from one
  checkout, or clean our own crates first. (0.12.0)
- **Rehearse on the candidate.** Each machine builds, signs and tries the release commit once while the Windows check runs or before the last fixes are in. Whatever is found goes into
  the final commit, and the second round is short. From the owner's "ready" to live: two hours, with a new picture, five fixes and two rounds. (0.12.0)
- **Check the native libraries against their own repositories, not only against advisories.** dav1d 1.6.0's fix for a write past its memory had no CVE. A pin in `decode-libs-windows.psd1`
  can have a `Patch` and a `PortVersion` now, for a single fix without a whole new version. (0.12.0)
- **Platforms can go live one after another.** Each has its own feed. Publish what has passed, and the site when the downloads are there.
- **Try the first start on a new Mac, before publishing:** switch the macOS VM to its clean snapshot, start it up, install the package and open
  it. Do that at least three times with the Mac on for two minutes before, three times right after its startup, and three times with
  `open -g`. 0.11.0 went out with a crash that showed in three of three starts after two minutes and in none right after the startup.
- **Notarization is skipped without a word that stands out** when `release-macos.sh` runs from a worktree: it only looks for
  `.env.release` beside itself. Source the main checkout's file into the environment of that one command, and look for
  `Notarized + stapled` and `Sparkle appcast` in the log. Without them there's no appcast.xml either. (0.11.2)
- **The ARM64 CI job fails on 15 HDR and HEVC tests**, and then runs no others: its account lacks Microsoft's video extensions
  (#336). Compare the list with the last one, and run the suites in the owner's account in that VM. (0.11.0, 0.11.2)
- **The AppImages need a whole clone,** because a worktree's `.git` is a file that points outside the container.
- **A patch release keeps the news of the big one:** `update-site-version.sh` replaces What's New on the download page. For 0.11.1 the notes
  of 0.11.0 were put back by hand, with one line about the patch above them. No list of crashes there (the owner, 2026-12-28).
- **Quit it every way there is, and look for crash reports:** Esc, Command-Q, Command-W and the red button, with and without Settings open.
  Command-W and the red button crashed 0.10.0 and 0.11.0 every time, and the window was gone as expected, so nobody noticed.
- **Start it many times:** `scripts/mac-launch-check.sh "target/swift-host/release/Blaze Viewer.app"` with a new Mac's settings and into
  full screen. 0.11.0 couldn't be opened anymore on some Macs once it had been quit in full screen.
- **Hide it while it works:** Play Folder with three short songs, then Command-H. `PB_AUDIO_TRACE=1` shows whether the next one starts.
- **A fresh Mac download needs a person's way of opening it.** `open` from `prlctl exec` is refused
  for a quarantined app, and Spotlight with injected keys works. On macOS 27 the question about the
  photo library takes only the mouse, so try the library with the signed build on the macOS 15 VM.
- **Check the native libraries for security fixes** as well as Cargo.lock: libheif, libde265,
  dav1d and FFmpeg don't show up in a RustSec or OSV check of the lock file.

## The procedure

0. **Downloadable parts (#308).** If a component's table changed since the last release, or a signed list was uploaded
   (`components/parts.txt`), the compiled-in tables have to say the same or something newer, and `BUILT_IN` in
   `crates/blaze-app-core/src/parts_list.rs` gets at least the list's number. All three release scripts refuse to build otherwise.
1. **Roll the `CHANGELOG.md`.** Move `## [Unreleased]` into `## [<version>] - <YYYY-MM-DD>`,
   leave a fresh empty `[Unreleased]`, and update the compare links at the bottom. The crate
   version (`crates/blaze-app/Cargo.toml`) must match the tag's numeric core (a `-beta.N` suffix
   lives only on the tag). **Write a `### Highlights` block** (a ~7-line, plain-English "what's
   new" — regular users, not contributors) as the first subsection of the version, above
   `### Added` — the macOS **Sparkle** update dialog shows *only* that block
   (`generate-mac-appcast.sh` extracts it; it falls back to the whole section if absent), while the
   full `Added/Changed/Fixed` detail stays in the file for the curious and the GitHub release body.
2. **Commit the bump, then tag it — before any build.** Run `cargo metadata` first so the
   lockfile settles into the *same* commit (see the clean-tree gate above), then commit
   `crates/blaze-app/Cargo.toml` + `Cargo.lock` + `CHANGELOG.md` together and tag that commit:

   ```sh
   cargo metadata --format-version 1 >/dev/null      # settle Cargo.lock
   git add crates/blaze-app/Cargo.toml Cargo.lock CHANGELOG.md
   git commit -m "release: <version> — <one-line theme>"
   git tag -a v<version> -m "Blaze Viewer <version>"
   git push origin main v<version>
   ```

   > **ARM64 tests ride this push.** `release-windows.ps1` runs no tests, so the ARM64 suites come
   > from CI's `windows-arm64` lane, which is switched off between releases (`WIN_ARM64_RUNNER=0`,
   > owner decision 2026-11-29). Before `git push`: start the ARM64 VM, check its runner is online
   > (`gh api repos/fullspecsystems/blazeviewer/actions/runners`; if GitHub dropped it after ~2 weeks
   > offline, re-register per `.taskmaster/docs/self-hosted-runners.md`), then
   > `gh variable set WIN_ARM64_RUNNER --body 1`. The release commit touches `Cargo.toml`, so the
   > push runs CI, ARM64 included, on exactly what ships. Set it back to `0` after the release.
   > **Keep main frozen and the VM awake until that run finishes.** `ci.yml` cancels an
   > in-progress run when the branch gets a newer push, and a suspended VM takes the runner
   > offline. On 0.6.0 a fix pushed mid-run cut the ARM64 job off, and the VM had been suspended,
   > so the suites had to run again on the next commit.

   > **Tag every release. This is not optional.** The tag is the only durable record of
   > *which commit* an artifact was built from — the repo is private and the binaries ship
   > from `downloads.blazeviewer.app`, so there is no GitHub Release doing that job for us.
   > Without it, "what shipped in 0.2.1?" is unanswerable a month later. (0.1.1 was the last
   > tagged release; 0.2.0 and 0.2.1 shipped untagged and were backfilled after the fact.)
   >
   > **Tag before building, not after.** The clean-tree gate stamps the build id from
   > `git describe`/`git status`, so building from the tagged commit is what makes the shipped
   > About-dialog string and the tag agree. Tagging afterwards risks pointing the tag at a
   > commit that isn't what you signed.
   >
   > Pushing a tag is safe: `release.yml` no longer auto-builds on `v*` (that trigger was
   > removed deliberately — see the paid-CI warning above), so a tag push cannot start a
   > billed hosted run.

3. **Windows:** `pwsh scripts/release-windows.ps1 -Upload` (with `.env.release` signing creds) —
   on the **x64 desktop**, or `-Arch arm64` on the **ARM64 VM**. **Run it from native PowerShell,
   not the Bash tool / Git Bash.**
   > **Why native PowerShell — and where it actually bites.** On the **x64 desktop** the ssh
   > config's YubiKey `Match exec` hook has a Windows path that Git Bash mangles, so `-Upload`
   > fails `Permission denied (publickey)`; build + sign + pack still succeed there, only the
   > scp/rsync needs native PowerShell. **The ARM64 VM has no such hook** — plain
   > `IdentityFile ~/.ssh/jdlien_com` + `IdentitiesOnly yes`, a bare `ssh-ed25519` key, so the
   > upload runs unattended with no touch prompt (verified cutting ARM64 0.3.0, 2026-07-18).
   > Native PowerShell is still the house rule on both boxes — it costs nothing and the two
   > configs are free to drift.
   > ⚠️ **A re-run is NOT upload-only.** `-Upload` is the last step of the *whole* pipeline, and
   > `vpk pack` **hard-fails** on a second run — *"There is a release in channel win which is equal
   > or greater to the current version"* — because the version it just packed is sitting in
   > `dist\feed`. So if the pack succeeded and only the upload failed, do **not** re-run the script:
   > `scp` the already-signed feed yourself (`cd dist\feed; scp * jdlien.com:/var/www/downloads.blazeviewer.app/win/`).
   > Re-running means clearing `dist\feed` first, which re-signs everything for no gain (hit on 0.2.1).

   > ⚠️ **A box with two vcpkg trees builds from the first one it finds.** With `VCPKG_ROOT`
   > unset, `release-windows.ps1` takes `C:\vcpkg-pb` before `~\vcpkg`. So if you rebuilt the
   > native libs (say FFmpeg, after a pin bump) with `VCPKG_ROOT` pointing at the *other* tree,
   > run the release with that same `VCPKG_ROOT`, or bring both trees up to date. **Don't delete
   > `C:\vcpkg-pb`:** it's the self-hosted CI runners' fixed tree (`ci.yml` sets it), so update it
   > (`setup-libheif.ps1 -Triplet <arch>-windows` with `VCPKG_ROOT=C:\vcpkg-pb`; vcpkg's binary
   > cache makes that near-instant when the other tree already built the same port). The FFmpeg
   > pin check refuses a stale tree before anything is built or packed, so this costs a re-run,
   > not a bad release (hit on the ARM64 VM cutting 0.5.0: `C:\vcpkg-pb` still had 8.1.2). CI
   > now makes the same pin check and re-runs setup on a mismatch.

   > ⚠️ **`dist\feed` is a *cumulative* feed, and `vpk` merges whatever it finds there — including a
   > different product.** During the 0.2.1 rename, old packages left in this directory
   > caused a delta across package IDs. Upload sends the whole directory, so
   > that would have published the old product to the new feed. `vpk` keys deltas on channel+version,
   > **not packId**. Check `dist\feed` holds only this product before packing.

   Prune superseded packages on the server periodically.
4. **macOS (all on your Mac** — start with `git fetch --tags && git checkout v<version>`**):** `./scripts/release-macos.sh --release` builds the signed +
   notarized DMG **and** EdDSA-signs it into `dist/appcast.xml` (Sparkle auto-update, task #65),
   then `./scripts/release-mac-upload.sh` scp's the DMG **and the appcast** to jdlien.com and
   repoints `BlazeViewer-latest.dmg` — no Windows box needed. Since task #172 it refuses a DMG
   that isn't stapled or that Gatekeeper rejects, and an `appcast.xml` that doesn't name this DMG
   with its exact byte length (a stale appcast from an earlier build); `--check` runs only those
   gates and uploads nothing. (`release-mac-upload.ps1` has no such gates: prefer the `.sh`.) (Optionally verify the seed's updater
   first with `./scripts/test-sparkle-update.sh dist/BlazeViewer-<version>.dmg`.) A GitHub Release is
   **optional and manual** — nothing auto-builds from a tag:
   `gh release create v<version> dist/BlazeViewer-<version>.dmg* --notes-file <(bash
   scripts/changelog-section.sh <version>)`. Write **real, curated, user-facing** CHANGELOG notes
   before tagging so `changelog-section.sh` has a body. **Never** enable `generate_release_notes`.
   > ⚠️ **Notarization HTTP 403 "A required agreement is missing or has expired"** means Apple
   > has new developer terms. Only the owner can clear it: sign in at developer.apple.com →
   > Account and accept the agreement, then re-run notarization; the signed DMG can be reused.
   > Nothing is uploaded until notarization passes, so the Mac just ships late (hit on 0.5.0).
5. **Linux (from your Mac via OrbStack):** `./scripts/release-linux-docker.sh both --upload` first
   runs the **Linux gate** (`check-linux.sh`: clippy `-D warnings`, the test suites and a release
   build, ~5 min under Rosetta) and stops if it fails, then builds both AppImages and publishes them
   + `latest.json` to the feed (repointing the `latest-<arch>` symlinks). The gate is there because
   nothing else tests Linux: the AppImage build runs no tests and CI's linux-gate lane needs a Mac
   runner that is usually offline (owner decision 2026-11-29: check Linux at release time). Never
   pass `--skip-gate` for a release. Needs your ssh keys for the scp step (it runs host-side, after
   the container work). A launched older AppImage then self-updates on next quit.
   > **macOS since task #172 (the shared core + Quick Look):** the Rust core is
   > `Contents/Frameworks/libblaze_mac_ffi.dylib`, loaded by the app and by
   > `Contents/PlugIns/BlazeQuickLook.appex`. FFmpeg is the **core's** dependency now, so the
   > Homebrew audit is `scripts/bundle-ffmpeg-macos.sh "<app>" --audit-only` over every Mach-O
   > (`release-macos.sh` runs it after signing, plus a check that no Mach-O loads from or
   > searches `/opt/homebrew`), not `otool -L` of the app executable. Signing order, inside-out:
   > Sparkle's helpers, FFmpeg, the core, the extension **with**
   > `packaging/macos/BlazeQuickLook.entitlements` (an extension must be sandboxed), the app.
   > **The first release that ships them** also needs: Quick Look working after a **Sparkle
   > upgrade** from the previous release (not only a fresh install: macOS enables an app's
   > extension once the app has run), and the privacy gate (quicklook-plan §4.6) re-run on that
   > build. `build-swift-host.sh --static-core` rebuilds the old single-executable layout (no
   > extension) if the dylib has to be backed out.
6. **Verify:** the Windows feed serves the new `releases.win.json` + `.nupkg` (and a launched build
   self-updates); the macOS DMG is genuinely notarized — `xcrun stapler validate <dmg>` and
   `spctl -a -t open --context context:primary-signature -vv <dmg>` → `source=Notarized Developer
   ID` (`release-macos.sh` now fails on it rather than reporting it); the macOS feed serves the
   new `appcast.xml` (curl it) and a launched older build detects → downloads → installs-on-quit
   the update; the Linux feed serves the new `latest.json` +
   `latest-<arch>` symlinks (curl `…/latest/linux`). A `-` in a tag marks a pre-release; a
   clean `vX.Y.Z` is a full release.
