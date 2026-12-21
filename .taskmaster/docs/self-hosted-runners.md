# Self-hosted CI runners + local releases

_Why (2026-07-03): the hosted-minute bill (~260 billable min per full CI run, 78% of it
the macOS 10× multiplier) exhausted the GitHub Actions credits during the NS0–NS2 push.
The `windows` and `mac-swift` CI lanes now run on the owner's own machines — free,
unmetered, and the actual target hardware. Releases (signing included) build locally:
`scripts/release-macos.sh` on the Mac, `scripts/release-windows.ps1` on Windows._

## Layout

| Lane | Runs on | Labels |
|---|---|---|
| `windows` | GREMLIN (the Windows dev box), runner in `C:\actions-runner` | `self-hosted, Windows, X64` |
| `windows-arm64` | Windows 11 in Parallels, enabled for releases | `self-hosted, Windows, ARM64` |
| `mac-swift` | Mac, when registered | `self-hosted, macOS, ARM64` |
| `linux-gate` | OrbStack on the same Mac | `self-hosted, macOS, ARM64` |

Runner state persists between runs, so the GitHub cache actions were removed from the
self-hosted lanes: the runner's `_work` tree keeps cargo's target warm, and libheif
lives on disk (`C:\vcpkg-pb`, seeded from `~\vcpkg`; a fresh machine builds it once via
the "Ensure libheif" step). `release.yml` still targets hosted runners — it's dormant
while releases are local, and works again whenever billing does.

## Windows runner (updated 2026-07-11: dedicated `gh-runner` service account)

Registered as `GREMLIN-win` in `C:\actions-runner`, now running as a **Windows service under
a dedicated local `gh-runner` account** (non-admin) instead of the foreground `run.cmd` under
`jdlien` — no terminal tab to keep open, survives reboot/logoff/disconnect, starts
automatically (`Get-Service` shows `Running` / `StartType Auto`). Verified green end-to-end
2026-07-11: a real `workflow_dispatch` run of `ci.yml` passed fmt/clippy/test/libheif on the
`windows` job running as `gh-runner`.

**One-time setup** (this machine already has all of this done; keep this as the reference for
a rebuild or a second Windows box):

1. **Local account**: a dedicated `gh-runner` local user (`New-LocalUser` or Computer
   Management), non-admin, real password. Its own profile/`.cargo`/`.rustup` stay separate
   from `jdlien`'s — avoids lock contention if you build locally while CI runs, same pattern
   the ARM64 VM section below already recommended.
2. **Grant "Log on as a service"** (elevated PowerShell — `config.cmd --runasservice` needs
   the target account to already hold this right):
   ```powershell
   $sid = (Get-LocalUser gh-runner).SID.Value
   secedit /export /cfg $env:TEMP\secpol.cfg /areas USER_RIGHTS
   # append ",*<sid>" to the existing SeServiceLogonRight line (or add the line if absent)
   secedit /configure /db $env:TEMP\secpol.sdb /cfg $env:TEMP\secpol.cfg /areas USER_RIGHTS /quiet
   ```
3. **Install rustup for `gh-runner`** (its own pinned toolchain, per `rust-toolchain.toml`).
   ⚠ **`Start-Process -Credential` does NOT rebuild the environment block for the target
   user** — `$env:USERPROFILE` etc. stay as the *launching* account's, so `rustup-init` tries
   to install into the wrong `.rustup`/`.cargo` (and fails loudly rather than silently
   overwriting an existing one there — that's what happened here; no damage done, just wasted
   a round trip). Use `runas.exe` instead — it does a real profile-loading logon and builds a
   correct environment:
   ```powershell
   runas /user:gh-runner /profile "powershell -NoExit -File C:\Windows\Temp\gh-runner-rustup-install.ps1"
   ```
   where the script is the usual `Invoke-WebRequest` of `rustup-init.exe` +
   `-y --default-toolchain 1.97.0 --profile minimal` + `rustup component add rustfmt clippy
   llvm-tools-preview`. `runas` prompts for the password at its own console prompt — masked,
   never a command-line argument, never in shell history.
4. **⚠ PowerShell 7 (`pwsh`) must be a machine-wide MSI install, not the Microsoft Store
   package.** `ci.yml`'s `shell: pwsh` steps failed with `pwsh: command not found` under
   `gh-runner` even though `pwsh` worked fine for `jdlien` interactively — the Store package
   (`Microsoft.PowerShell_7.x.x.0`) only exposes `pwsh` via a **per-user** app-execution alias
   under `%LOCALAPPDATA%`, which doesn't exist for an account that's never logged in
   interactively. Fix: install the official MSI, which adds `C:\Program Files\PowerShell\7` to
   the **System** PATH (visible to every account):
   ```powershell
   $url = gh api repos/PowerShell/PowerShell/releases/latest --jq '.assets[] | select(.name | test("win-x64.msi$")) | .browser_download_url'
   Invoke-WebRequest -Uri $url -OutFile "C:\Windows\Temp\pwsh.msi"
   Start-Process msiexec.exe -ArgumentList "/i C:\Windows\Temp\pwsh.msi /quiet /norestart ADD_PATH=1" -Wait
   Get-Service actions.runner.*.GREMLIN-win | Restart-Service   # picks up the new machine PATH
   ```
   The service name records the repository at registration time. An older
   registration may still use a previous owner or repository name. Check
   `Get-Service actions.runner.*.GREMLIN-win` before restarting it.
5. **Register (or re-register) the runner as a service.** Tokens are single-use and expire in
   an hour, so fetch a fresh one for each of the remove/register calls:
   ```powershell
   cd C:\actions-runner
   $token = gh api -X POST repos/fullspecsystems/blazeviewer/actions/runners/registration-token --jq .token
   .\config.cmd remove --token $token   # only if already configured under a different account

   $token = gh api -X POST repos/fullspecsystems/blazeviewer/actions/runners/registration-token --jq .token
   # --unattended requires --windowslogonpassword explicitly -- it does NOT prompt for one,
   # it just aborts ("Invalid configuration provided for windowslogonpassword"). Use a masked
   # Read-Host instead of typing the password as a literal argument.
   $securePw = Read-Host -AsSecureString "gh-runner password"
   $plainPw = [System.Net.NetworkCredential]::new("", $securePw).Password
   .\config.cmd --url https://github.com/fullspecsystems/blazeviewer --token $token `
     --name "GREMLIN-win" --unattended `
     --runasservice --windowslogonaccount gh-runner --windowslogonpassword $plainPw
   Remove-Variable plainPw, securePw
   ```
6. **Verify the service and its account.**
   `Get-Service actions.runner.*.GREMLIN-win` → `Running`/`Auto`;
   `Get-CimInstance Win32_Service -Filter "Name LIKE 'actions.runner.%.GREMLIN-win'"
   | select Name,StartName` → `.\gh-runner`; `gh api repos/fullspecsystems/blazeviewer/actions/runners` shows
   it `online`; and a real CI run's `windows` job goes green.

Permissions note: `C:\actions-runner` and `C:\vcpkg-pb` already grant `Authenticated Users:
Modify`, so `gh-runner` needed **no ACL changes** on either — only its own rustup/cargo
profile and the service-logon right were account-specific.

Gotchas learned setting this up (still apply):
- **`shell: bash` resolves to the WSL shim** (`WindowsApps\bash.EXE`) on a stock
  Windows PATH and chokes on the runner's Windows-style script paths. ci.yml prepends
  `C:\Program Files\Git\bin` via `GITHUB_PATH` as its first step — keep that step.
- The job env is the runner process's env: rustup, VS Build Tools, git, and pwsh all
  come from the machine (now machine-wide installs only, so any account resolves them).
  `VCPKG_ROOT=C:\vcpkg-pb` is set by the workflow.
- Jobs run even while the account's hosted billing is broken — the billing lock only
  blocks GitHub-hosted runners.
- Jobs are dispatched to whichever registered self-hosted runner is online and matches the
  `runs-on` labels, independent of where the workflow trigger came from — pushing from the
  Mac, from GREMLIN itself, or via `workflow_dispatch` all land on the same runner pool. There
  is no direct Mac-to-Windows connection; each runner independently long-polls GitHub.

### Checking Windows codecs

The two Windows jobs report the four Store extensions visible to the account
running the tests. Look for HEVC Video, AV1 Video, HEIF Image and MPEG-2 Video
in **Report Windows codecs registered for the runner**. Run
`pwsh -NoProfile -File scripts/windows-codec-report.ps1` in a desktop session
to compare. Installing a codec for the desktop user may leave it unavailable
to the service. The inventory is diagnostic. The WIC and Media Foundation
tests check actual decoding, including the MPEG-2 still in a Blu-ray stream.
If the registrations match, compare actual decoding in the two sessions.

After a workspace test failure, look at the native setup and test steps too.
The vcpkg DLLs are separately provisioned. The DVD check inspects the
configured codecs even when the FFmpeg version already matches. A passing
native suite cannot override a failed workspace suite.

**GREMLIN, 2026-12-20.** [Windows x64 job 156308950558](https://github.com/fullspecsystems/blazeviewer/actions/runs/50656319801/job/156308950558)
on `34b132c2` reported all four registrations missing for `gh-runner` in
session 0. Both default and native runs failed the same 13 decoder tests.
The native setup rebuilt the x64 FFmpeg 8.1.3 DLLs with DVD support in
`C:\vcpkg-pb`. Both Clippy checks passed, as did all 1,414 core tests with
`ffprobe`. After provisioning, compare the inventory and both decoder suites
in the actual service job. The desktop account is a separate test.

**After registration, 2026-12-20.** [Windows x64 job 156317524523](https://github.com/fullspecsystems/blazeviewer/actions/runs/50659050320/job/156317524523)
on `7822db5f` saw all four registrations as OK under the service identity.
Eleven failures cleared without restarting the service. Both suites now
fail only `gpu_hdr_scaled_to_the_window_keeps_its_levels` and
`rotated_hdr_is_upright_and_in_colour`. Both report P010 luma levels
`65 509 567 593 599 599` for `64 509 573 636 723 855`. Unscaled GPU HDR
and software scaling pass. Compare the service's video processor and color
negotiation with a desktop run before changing machine setup. Keep the
level checks exact. All 1,414 core tests with `ffprobe` passed.

**Cause found, 2026-12-21.** The service's default D3D11 adapter is GREMLIN's AMD Radeon
iGPU, while the desktop session gets the RTX 5090, and AMD's video processor rolls off scaled
HDR highlights. `PB_MF_ADAPTER=AMD` reproduces it at the desktop. Task #218 fixed it: HDR no
longer goes through a video processor, the two tests are exact again with no skip, and
`hdr_levels_hold_on_every_adapter` checks every hardware adapter on the machine, so the
desktop session catches what only the service used to see.

## Windows ARM64 runner (task #75)

The Parallels VM runs the workspace tests natively on Windows 11 ARM64.
The runner uses the `arm64-windows` DLL triplet for libheif, dav1d and FFmpeg.
It runs the render tests serially to fit the VM GPU budget. The x64 lane
handles formatting and Clippy. Keep ARM64 disabled between releases.

**⚠ `ring` needs `clang` on this target, not just MSVC.** The `ring` crate (pulled in
transitively — rustls/reqwest etc.) hard-requires clang to compile its assembly on
`aarch64-pc-windows-msvc`; `cl.exe` alone fails deep in `cargo test` with "failed to
find tool clang". GREMLIN (x64) never hit this because ring doesn't need clang there.
The bootstrap script installs the VS "C++ Clang Compiler for Windows" component
(`Microsoft.VisualStudio.Component.VC.Llvm.Clang`) and adds its bin dir to the
machine-wide PATH automatically (ring doesn't auto-discover the VS-bundled copy — it
has to be resolvable on PATH). If a runner predates this fix, rerun just the VS Build
Tools winget line with that component added, `Get-ChildItem` for `clang.exe` under
`...\BuildTools\VC\Tools\Llvm`, add its folder to the machine PATH, and
`Restart-Service actions.runner.*`.

**⚠ Foreground runner, not a service — by design.** A personal Windows install today is
very likely signed into a Microsoft account (unlocked with a Hello PIN), and the
GREMLIN-style Windows-service registration needs the account's real *password* for
`--windowslogonpassword` — a PIN doesn't work there, and `--unattended` can't prompt for
one, so it fails *after* already registering the runner (hit this twice, on two separate
VM rebuilds). The bootstrap script's default now skips the service entirely: it
registers the runner, then you run `.\run.cmd` yourself in a normal window and leave it
open. `-AsService` is still there for a deliberately-local-account VM with a real
password.

**Preferred for a "set up properly" VM: a dedicated local service account** (e.g.
`gh-runner`, local admin, real password — created once regardless of whether your own
login is MS-account-tied). Run the script from **your own** elevated session (repo
already cloned there, no need to switch users) with
`-AsService -ServiceAccount gh-runner` — installing a *service* only needs admin rights
in the invoking session (standard Windows model: an admin configures a service to log on
as a different account), so this works fine. The one thing that does NOT carry over:
rustup is per-user, so it's installed for whoever ran the script, not for
`-ServiceAccount` — if they differ, the script prints exactly what to do (log into the
service account once and rerun the two-line rustup install, or point
`CARGO_HOME`/`RUSTUP_HOME` at a shared machine-wide folder as System env vars — the more
robust fix if more accounts join later).

Setup, in order:

1. **VM**: Windows 11 ARM64 ISO (not the default x64 one), UEFI Secure Boot ON, the
   vTPM's partial VM encryption, local account via `start ms-cxh:localonly` at OOBE
   (Shift+F10) *if you want a local account* — otherwise a Microsoft-account sign-in is
   completely fine for this runner (see above; it just means the foreground path, not
   the service). License recycled from the Microsoft account via Settings → Activation →
   Troubleshoot → "I changed hardware on this device recently".
   **Rebuilds: skip the whole OOBE gauntlet** (MS-account push, privacy-toggle parade,
   OEM/upsell screens) with `scripts/windows-arm64-autounattend.xml` — instructions in
   the file's header comment (attach as a tiny second CD image; creates the local
   admin directly, declines every "express setting"). Only relevant if you're deliberately
   going local-account; skip it entirely for an MS-account install.
2. **Bootstrap** (installs Git + VS Build Tools ARM64 + rustup + downloads/registers the
   runner): generate a token on the Mac —
   `gh api -X POST repos/fullspecsystems/blazeviewer/actions/runners/registration-token --jq .token`
   — then in an **elevated** PowerShell in the VM:
   `.\scripts\setup-windows-arm64-runner.ps1 -Token <paste>` (grab the script via a
   shared folder or `Invoke-WebRequest` from the repo). When it finishes it prints the
   next step: open a **new, non-elevated** PowerShell (so the runner sees the same PATH
   a real build would), `cd C:\actions-runner`, run `.\run.cmd`, and leave that window
   open — it prints "Listening for Jobs" when ready. If a prior attempt left a
   half-registered/offline runner behind, `.\config.cmd remove --token <fresh token>`
   before retrying (or remove it from the Mac: `gh api -X DELETE
   repos/fullspecsystems/blazeviewer/actions/runners/<id>`).
3. **Enable the lane**: `gh variable set WIN_ARM64_RUNNER --body 1 --repo fullspecsystems/blazeviewer`.
   The `windows-arm64` job is `if`-gated on that variable so a paused/unregistered VM
   never leaves CI runs queued open — **set it back to `0` whenever the VM will be off
   for a while**, and jobs skip cleanly instead of hanging.
4. Check the codec inventory and decoder results as on x64. Keep the VM
   running while testing. A suspended VM appears offline.

## macOS runner (to do on the Mac)

```bash
mkdir -p ~/actions-runner && cd ~/actions-runner
ver=$(gh api repos/actions/runner/releases/latest --jq '.tag_name' | tr -d v)
curl -o runner.tar.gz -L "https://github.com/actions/runner/releases/download/v${ver}/actions-runner-osx-arm64-${ver}.tar.gz"
tar xzf runner.tar.gz && rm runner.tar.gz
token=$(gh api -X POST repos/fullspecsystems/blazeviewer/actions/runners/registration-token --jq .token)
./config.sh --url https://github.com/fullspecsystems/blazeviewer --token "$token" \
  --name "$(hostname -s)-mac" --unattended
./svc.sh install && ./svc.sh start   # launchd service, runs at login
```

The default labels (`self-hosted, macOS, ARM64`) match the `mac-swift` lane already.
The lane needs Xcode CLTs + rustup, which the machine has. Until this runner is
registered, `mac-swift` jobs queue for up to 24 h and then fail — expected, not a code
failure.

## Orphaned `Runner.Worker` processes (2026-08-11)

_Why: found nine of them on the Mac runner, 8–20 days old, each pinning a core at ~90%.
About 5.9 of 12 cores gone, load average 89, and no obvious culprit — the machine was
just slow, and Blaze Viewer hadn't been touched in days. Total burn: ~145 CPU-days._

**A cancelled job can leak one spinning process, permanently.** The count was exactly one
per `haven't exit within cancellation timout` line in the listener log — 9 for 9, so treat
this as systemic rather than bad luck. Both a `timeout-minutes` expiry and a
`cancel-in-progress` supersede reach the same cancellation path.

**Recognizing one.** It is *not* the worker, which is why the runner's own cleanup misses it.
It's the `fork()` half of .NET's `Process.Start` (fork + execve) that never finished its exec,
frozen where it still carries the parent's argv:

| Tell | Orphan stub | Real `Runner.Worker` |
| --- | --- | --- |
| `PPID` | `1` (launchd) | the `Runner.Listener` pid |
| threads | **1** | dozens |
| footprint | ~2 MB | 100+ MB |
| argv | `Runner.Worker spawnclient <fd> <fd>` | same (indistinguishable by argv alone) |
| `_diag` log | holds the real worker's FDs, never writes | writes its own |

```bash
# Anything with PPID 1 here is debris:
ps -Ao pid,ppid,%cpu,etime,args | grep 'Runner\.Worker' | grep -v grep
```

**Why three supervisors all miss it.** `timeout-minutes` is enforced server → listener →
worker, and the stub is off that chain. The listener's force-kill targets the *worker's*
process tree, so the stub survives the SIGKILL that does land on the worker (exit 137, visible
in the listener log). launchd adopts it as an orphan, and adopting is all launchd does. Nothing
in the runner will ever clean this up.

**Killing by hand** needs `-9`. These ignore cancel and terminate by construction; the
listener's log says so itself before it resorts to a tree kill. Plain `pkill` does nothing:

```bash
pkill -9 -f 'Runner\.Worker spawnclient'   # leaves runsvc.sh + Runner.Listener alive
```

**The standing fix** is a 5-minute LaunchAgent, because the fork/exec race is an upstream
runner bug that config can't close:

```bash
scripts/reap-orphan-runner-workers.sh --install     # every 300 s, logs only when it acts
scripts/reap-orphan-runner-workers.sh --dry-run     # what would it kill right now
scripts/reap-orphan-runner-workers.sh --status
scripts/reap-orphan-runner-workers.sh --uninstall
```

Log: `~/Library/Logs/blazeviewer-runner-reaper.log` (silent on a clean sweep on purpose — at
288 sweeps a day a heartbeat line would bury the entries that matter). It only kills a process
that is *all* of: `PPID 1`, named `Runner.Worker`, under `~/actions-runner`, and older than
`MIN_AGE_SECONDS` (120). A live worker is a child of the listener and can never match. If the
listener genuinely died mid-job, that worker's job is unrecoverable anyway.

**The trigger, fixed separately.** All nine traced to `linux-gate` hanging on a
stopped/half-booted OrbStack: `check-linux.sh` gated on `command -v docker`, which only proves
OrbStack's CLI shim is installed, not that its VM is up. A half-up socket makes the CLI *block*
rather than error, so the job printed zero bytes for 44 minutes and rode its full 45-minute
timeout into the cancellation path. `scripts/docker-preflight.sh` now probes the daemon under a
hard 10 s cap (both `check-linux.sh` and `release-linux-docker.sh` use it), turning that hang
into an actionable failure. Keep both fixes: the preflight cuts the rate, the reaper closes the
class.

## Cutting a release locally

Use the [release checklist](release-checklist.md) for the five artifacts,
including both Windows Velopack channels. Keep hosted release builds off.
