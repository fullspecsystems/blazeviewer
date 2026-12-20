# Release checklist (cross-platform)

Go top-to-bottom. A full release ships **5 artifacts from 3 physical machines**, each
to its own **independent** feed under `downloads.blazeviewer.app/` — there is no
single atomic "publish". Each platform self-updates only within its own channel.

| Seat | Produces | Feed dir | Auto-update |
|---|---|---|---|
| **This Mac** | macOS DMG + **both** Linux AppImages | `/mac`, `/linux` | Sparkle / JSON-feed |
| **GREMLIN** (Windows x64) | `win` Velopack channel | `/win` | Velopack |
| **Parallels VM** (Windows ARM64) | `win-arm64` Velopack channel | `/win` | Velopack |

> Linux x86_64 + aarch64 are **one command from the Mac** (OrbStack) — not two seats.
> x86_64 builds under Rosetta, aarch64 native.

For the release process and platform prerequisites see the
[release runbook](../../.claude/skills/cutting-a-release/SKILL.md) and
[runner setup](self-hosted-runners.md). The scripts publish separate feeds.
Each upload hook can also update the website. Coordinate the download page
with the site maintainer before the first upload.

---

## 0. Pre-flight — once, on the Mac (the hub)

- [ ] **Decide the version.** Set the version in `crates/blaze-app/Cargo.toml` to the
      numeric part of the release tag. Keep any `-beta.N` suffix **only on the git tag**.
- [ ] **Roll `CHANGELOG.md`.** Move `## [Unreleased]` → `## [<version>] - YYYY-MM-DD`,
      leave a fresh empty `[Unreleased]`, update the compare links at the bottom. Write
      **real, curated, user-facing** notes — `changelog-section.sh` reads this for release
      notes. (Never `generate_release_notes`.)
- [ ] **Write the `### Highlights` block** (first subsection of the version, above `### Added`):
      a ~7-line plain-English "what's new" for regular users. **macOS Sparkle shows *only* this**
      in the update dialog (`generate-mac-appcast.sh` extracts it; falls back to the full section
      if absent). Keep the full `Added/Changed/Fixed` detail for the curious + the GitHub release.
- [ ] **Check the [guide and Help links](searchable-help-plan.md#1-links-and-the-08-release).**
      Compare the guide to the candidate on each platform. Run
      `python3 scripts/check-doc-links.py --public-dir ../blazeviewer-site/public`
      on the generated site, then `python3 scripts/check-doc-links.py --live`
      after deployment and before distributing the app.
- [ ] Fetch and integrate any changes from the other machine. Update
      `Cargo.lock` as well as the app version. Check the working tree and
      build ID. Even untracked files can produce a dirty build.
- [ ] Run the local Mac checks and Linux gate. If the Mac runner is offline,
      the queued GitHub jobs provide no test results.
- [ ] Before the release push, bring up the Parallels VM and check that both
      Windows runners are online. Enable `WIN_ARM64_RUNNER` for the release.
- [ ] Commit and tag the release per the runbook. Push the commit and tag
      together. Keep main frozen and the VM awake through both Windows jobs.
      Check the results for the tagged commit, including the native codec
      suites. Check out the same tag in a clean tree on each build machine.

---

## 1. macOS — on this Mac

Needs: Developer ID cert + notarization creds + the **EdDSA signing key in the login
keychain** (Sparkle; back it up — losing it breaks auto-update).

- [ ] `./scripts/release-macos.sh --release`
      — builds → signs (re-signs Sparkle's nested helpers inside-out) → notarizes →
      EdDSA-signs the DMG → writes `dist/appcast.xml`.
- [ ] *(optional)* Verify the seed updates itself: `./scripts/test-sparkle-update.sh dist/BlazeViewer-<version>.dmg`
- [ ] `./scripts/release-mac-upload.sh`
      — scp's DMG **+ appcast** to jdlien.com, repoints `BlazeViewer-latest.dmg`.
- [ ] **Verify:**
  - [ ] `xcrun stapler validate dist/BlazeViewer-<version>.dmg`
  - [ ] `spctl -a -t open --context context:primary-signature -vv dist/BlazeViewer-<version>.dmg` → `source=Notarized Developer ID`
  - [ ] `curl` the feed's `appcast.xml` shows the new version; a launched older build detects → downloads → installs-on-quit.

---

## 2. Linux (x86_64 **and** aarch64) — on this Mac via OrbStack

Needs: OrbStack running; your ssh keys (the scp step runs host-side). Unsigned, but
self-updates via `latest.json`.

- [ ] `./scripts/release-linux-docker.sh both --upload`
      — runs the Linux gate first (clippy + tests + release build; stops the release on failure), then builds both AppImages in an Ubuntu 26.04 container (`--features livephoto,blaze-decode/libheif,linux-pdf`),
      then publishes both + `.sha256` sidecars + shared `latest.json`, repoints
      `BlazeViewer-latest-<arch>.AppImage` symlinks.
- [ ] **Verify:** `curl -sSL https://downloads.blazeviewer.app/latest/linux` (x86_64)
      and `…/latest/linux-arm64` resolve to the new build; `latest.json` lists both arches.

---

## 3. Windows x64 on GREMLIN and ARM64 on Parallels

Use native PowerShell on each machine. Check that signing is set up and
the target viewer is closed so it cannot keep old DLLs loaded.

| Machine | vcpkg DLL triplet | Pack and upload | Feed manifest |
|---|---|---|---|
| GREMLIN | `x64-windows` | `pwsh scripts/release-windows.ps1 -Arch x64 -Upload` | `releases.win.json` |
| Parallels | `arm64-windows` | `pwsh scripts/release-windows.ps1 -Arch arm64 -Upload` | `releases.win-arm64.json` |

- [ ] Verify the selected vcpkg tree has libheif, dav1d and the pinned
      FFmpeg with DVD codecs for this architecture. If needed use
      `pwsh scripts/setup-libheif.ps1 -Triplet <triplet>` on the same tree.
      CI uses `C:\vcpkg-pb`. See the runbook for the release tree.
- [ ] Check `dist\feed` contains only the intended channel before packing.
      Publish signed artifacts only. If the version is already packed, verify
      and reuse it. After an upload failure retry only the upload from
      `dist\feed`, with packages and installer before the manifests.
      A second pack of the same version can fail.
- [ ] Verify the public manifest, package length and hash, installer
      signatures, and update from the previous version in each channel.

## 4. Wrap-up on the Mac

- [ ] Verify the five public downloads, update feeds, and the version and
      release notes on `https://blazeviewer.app/download`. Check that
      the Help links pass against the live site.
- [ ] Return `WIN_ARM64_RUNNER` to 0 after the release. Restore the original
      branches on the build machines and record any outstanding checks.
- [ ] Leave the paid, hosted release workflow dormant. Publishing to the
      platform feeds does not require running it.
