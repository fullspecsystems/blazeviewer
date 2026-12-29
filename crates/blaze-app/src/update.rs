//! Auto-update surface. Three platform implementations sit behind **one four-function API** that
//! `main()` calls uniformly ([`velopack_startup`], [`start_background_check`], [`newly_ready`],
//! [`apply_on_quit`]); only the current target's module does real work:
//!
//!   * **Windows** ([`win`]) — Velopack: a per-user install with built-in background auto-update.
//!   * **Linux** ([`linux`]) — a JSON-feed *self-replace* updater for the AppImage: poll
//!     `latest.json`, download the newer AppImage, verify its sha256, then swap `$APPIMAGE` on quit
//!     (the next launch is the new version). The Windows/macOS mental model, ported to AppImage.
//!   * **macOS** ([`stub`]) — ships a notarized DMG with native **Sparkle** auto-update, which lives
//!     in the Swift host, not here — so these four calls are no-ops.
//!
//! Gating the heavy deps per target also keeps `velopack` (and the OpenSSL its `native-tls` chain
//! drags in) out of the non-Windows build, and `ureq`/`sha2` out of the non-Linux one.

#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(not(any(windows, target_os = "linux")))]
pub use stub::*;
#[cfg(windows)]
pub use win::*;

/// No-op auto-update surface for macOS (DMG + native Sparkle) and any other non-Windows/non-Linux
/// target. Keeps `main()` platform-agnostic while the updater deps stay off those builds.
#[cfg(not(any(windows, target_os = "linux")))]
mod stub {
    pub fn velopack_startup() {}
    pub fn start_background_check() {}
    pub fn newly_ready() -> bool {
        false
    }
    pub fn apply_on_quit() {}
}

/// Pure feed model + version/arch selection — no I/O. Compiled on Linux (where the [`linux`] module
/// drives it) **and** under `cargo test` on any host, so the selection logic is unit-tested even on
/// the macOS dev box where the surrounding download/swap code doesn't compile.
#[cfg(any(target_os = "linux", test))]
mod feed {
    use serde::Deserialize;
    use std::collections::BTreeMap;

    /// The `latest.json` the release upload script (`scripts/release-linux-upload.sh`) publishes:
    /// the newest version plus a per-arch asset (url + sha256 + size). Unknown fields are ignored.
    #[derive(Deserialize)]
    pub struct Manifest {
        pub version: String,
        #[serde(default)]
        pub assets: BTreeMap<String, Asset>,
    }

    /// One downloadable AppImage for a given arch key (`"x86_64"` / `"aarch64"`, matching
    /// [`std::env::consts::ARCH`]).
    #[derive(Deserialize, Clone)]
    pub struct Asset {
        #[allow(dead_code)] // informational; the URL is what we fetch.
        pub file: String,
        pub url: String,
        pub sha256: String,
        #[serde(default)]
        #[allow(dead_code)]
        // reserved (progress UI / free-space check); not required to update.
        pub size: u64,
    }

    /// Parse a dotted version (`"0.1.1"`, `"1.2.3-beta.4"`) into a `(major, minor, patch)` triple,
    /// dropping any `-pre`/`+build` suffix. Missing or non-numeric components read as 0 — never
    /// panics on malformed input from the network.
    fn semver_triple(v: &str) -> (u64, u64, u64) {
        let core = v.trim().split(['-', '+']).next().unwrap_or("");
        let mut it = core.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
        (
            it.next().unwrap_or(0),
            it.next().unwrap_or(0),
            it.next().unwrap_or(0),
        )
    }

    /// True iff `candidate` is a strictly newer release than `current` by numeric
    /// major.minor.patch. A pre-release suffix is ignored, so `0.1.2-beta.1` counts as newer than
    /// `0.1.1`, and `0.1.1-rc.1` is *not* newer than `0.1.1` (same core).
    pub fn is_newer(current: &str, candidate: &str) -> bool {
        semver_triple(candidate) > semver_triple(current)
    }

    /// The update asset for `arch`, but only if the manifest advertises a newer version than
    /// `current`. `None` when already up to date or the manifest lacks this arch.
    pub fn pick_update<'a>(m: &'a Manifest, arch: &str, current: &str) -> Option<&'a Asset> {
        if !is_newer(current, &m.version) {
            return None;
        }
        m.assets.get(arch)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn newer_detection() {
            assert!(is_newer("0.1.1", "0.1.2"));
            assert!(is_newer("0.1.1", "0.2.0"));
            assert!(is_newer("0.9.9", "1.0.0"));
            assert!(is_newer("0.1.9", "0.1.10")); // numeric, not lexical
            assert!(!is_newer("0.1.1", "0.1.1"));
            assert!(!is_newer("0.1.2", "0.1.1"));
            // A pre-release of a higher patch is still newer; a suffix on the same core is not.
            assert!(is_newer("0.1.1", "0.1.2-beta.1"));
            assert!(!is_newer("0.1.1", "0.1.1-beta.1"));
            // Garbage never panics and never falsely triggers an update.
            assert!(!is_newer("0.1.1", "not-a-version"));
        }

        fn manifest(json: &str) -> Manifest {
            serde_json::from_str(json).expect("manifest parses")
        }

        #[test]
        fn parses_real_manifest_shape() {
            // Exactly the schema scripts/release-linux-upload.sh writes.
            let m = manifest(
                r#"{
                  "product": "Blaze Viewer",
                  "version": "0.1.2",
                  "platform": "linux",
                  "assets": {
                    "x86_64":  { "file": "BlazeViewer-0.1.2-x86_64.AppImage",  "url": "https://x/a", "sha256": "aa", "size": 1 },
                    "aarch64": { "file": "BlazeViewer-0.1.2-aarch64.AppImage", "url": "https://x/b", "sha256": "bb", "size": 2 }
                  }
                }"#,
            );
            assert_eq!(m.version, "0.1.2");
            assert_eq!(m.assets["x86_64"].url, "https://x/a");
            assert_eq!(m.assets["aarch64"].sha256, "bb");
        }

        #[test]
        fn pick_requires_newer_and_matching_arch() {
            let m = manifest(
                r#"{ "version": "0.1.2", "assets": {
                    "x86_64": { "file": "f", "url": "u", "sha256": "s", "size": 1 } } }"#,
            );
            // Newer + arch present → picked.
            assert_eq!(
                pick_update(&m, "x86_64", "0.1.1").map(|a| a.url.as_str()),
                Some("u")
            );
            // Newer but arch absent → none.
            assert!(pick_update(&m, "aarch64", "0.1.1").is_none());
            // Same version → none even though the arch is present.
            assert!(pick_update(&m, "x86_64", "0.1.2").is_none());
            // Older feed than us → none.
            assert!(pick_update(&m, "x86_64", "0.2.0").is_none());
        }
    }
}

/// Linux AppImage self-replace updater. Polls the JSON feed, downloads + verifies the newer
/// AppImage in the background, and swaps `$APPIMAGE` on quit (mirroring the Windows "installs when
/// you quit" flow).
#[cfg(target_os = "linux")]
mod linux {
    use std::io::Read;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;

    use sha2::{Digest, Sha256};

    use super::feed::{pick_update, Manifest};

    /// The public Linux release feed: the flat directory holding `latest.json` + the versioned
    /// AppImages, published by `scripts/release-linux-upload.sh`. `PB_UPDATE_FEED` overrides the
    /// base URL for testing an update loop against a local HTTP server.
    const FEED_BASE: &str = "https://downloads.blazeviewer.app/linux";

    /// A verified, executable AppImage downloaded this session, waiting to replace `$APPIMAGE` on
    /// quit. `None` until a background download completes and passes its checksum.
    struct Staged {
        tmp: PathBuf,
        target: PathBuf,
        /// What was there when the download began.
        was: Option<Which>,
    }

    /// A file's number, size and time: another one after somebody has replaced it.
    type Which = (u64, u64, std::time::SystemTime);

    fn which(path: &Path) -> Option<Which> {
        use std::os::unix::fs::MetadataExt;
        let file = std::fs::metadata(path).ok()?;
        Some((file.ino(), file.len(), file.modified().ok()?))
    }

    /// Where this Blaze keeps its download. Another one that runs has a name of its own: they'd write into each other's.
    fn part(dir: &Path, version: &str) -> PathBuf {
        let (slug, me) = (blaze_app_core::APP_SLUG, std::process::id());
        dir.join(format!(".{slug}-update-{version}-{me}.AppImage.part"))
    }

    /// What a Blaze that crashed has left there. A download takes minutes, so one from yesterday is nobody's.
    fn sweep(dir: &Path) {
        const OLD: Duration = Duration::from_secs(24 * 60 * 60);
        let ours = format!(".{}-update-", blaze_app_core::APP_SLUG);
        for file in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = file.file_name();
            let name = name.to_string_lossy();
            let old = || file.metadata().ok()?.modified().ok()?.elapsed().ok();
            if name.starts_with(&ours)
                && name.ends_with(".AppImage.part")
                && old().is_some_and(|age| age > OLD)
            {
                let _ = std::fs::remove_file(file.path());
            }
        }
    }

    /// Put the download in place. Not when another Blaze has replaced the program since: that one may be newer, and if it
    /// isn't, the next start finds this version again.
    fn put_in_place(s: &Staged) -> std::io::Result<()> {
        if which(&s.target) != s.was {
            return std::fs::remove_file(&s.tmp);
        }
        std::fs::rename(&s.tmp, &s.target).inspect_err(|_| {
            let _ = std::fs::remove_file(&s.tmp);
        })
    }

    static STAGED: OnceLock<Mutex<Option<Staged>>> = OnceLock::new();
    /// Set once the "update ready" toast has fired, so [`newly_ready`] returns true exactly once.
    static TOASTED: AtomicBool = AtomicBool::new(false);

    fn staged() -> &'static Mutex<Option<Staged>> {
        STAGED.get_or_init(|| Mutex::new(None))
    }

    /// No install/uninstall lifecycle hooks on Linux (that's Velopack's job on Windows); present so
    /// `main()` can call the same four functions on every platform.
    pub fn velopack_startup() {}

    /// Spawn the background check + download. Cheap, non-blocking, safe on every launch: a raw
    /// `cargo run` (no `$APPIMAGE`), being offline, or already being up to date all just exit the
    /// thread quietly. Updates must never interrupt viewing, so every failure stays silent in
    /// release (a stderr breadcrumb helps when launched from a terminal).
    pub fn start_background_check() {
        let _ = std::thread::Builder::new()
            .name("blaze-update-check".into())
            .spawn(|| {
                if let Err(e) = check_and_stage() {
                    eprintln!("{}: update check skipped: {e}", blaze_app_core::APP_NAME);
                }
            });
    }

    /// Fetch the manifest and, if it advertises a newer build for this arch, download it next to
    /// `$APPIMAGE`, verify its sha256, mark it executable, and stage it for the on-quit swap.
    fn check_and_stage() -> Result<(), String> {
        // Self-gate: only a real AppImage launch sets `$APPIMAGE` (to the .AppImage path). Without
        // it there's nothing to replace — a dev build / extracted run — so do nothing (the Linux
        // analogue of Velopack failing to construct on a non-installed Windows build).
        let target = std::env::var_os("APPIMAGE")
            .map(PathBuf::from)
            .ok_or("not running as an AppImage ($APPIMAGE unset)")?;

        let base = std::env::var("PB_UPDATE_FEED").unwrap_or_else(|_| FEED_BASE.to_string());
        let manifest_url = format!("{}/latest.json", base.trim_end_matches('/'));

        let agent = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .timeout_connect(Some(Duration::from_secs(10)))
                .timeout_global(Some(Duration::from_secs(600)))
                .build(),
        );

        let mut resp = agent.get(&manifest_url).call().map_err(|e| e.to_string())?;
        let manifest: Manifest = resp.body_mut().read_json().map_err(|e| e.to_string())?;

        let current = env!("CARGO_PKG_VERSION");
        let arch = std::env::consts::ARCH; // "x86_64" | "aarch64" — matches the manifest keys.
        let Some(asset) = pick_update(&manifest, arch, current) else {
            return Ok(()); // up to date, or no build for this arch
        };

        // We self-replace by renaming a sibling temp over `$APPIMAGE` (atomic — same directory, so
        // same filesystem). That needs the AppImage's directory to be writable; if it isn't (e.g.
        // installed to /opt as root), we simply don't stage — the user can re-download from the
        // feed. (A toast-based "update available" notify for the read-only case is a future add.)
        let dir = target.parent().ok_or("$APPIMAGE has no parent directory")?;
        sweep(dir);
        let (tmp, was) = (part(dir, &manifest.version), which(&target));

        let staged_result = (|| -> Result<(), String> {
            download_to(&agent, &asset.url, &tmp)?;
            let got = sha256_hex(&tmp)?;
            if !got.eq_ignore_ascii_case(&asset.sha256) {
                return Err(format!(
                    "sha256 mismatch (expected {}, got {got}) — discarding",
                    asset.sha256
                ));
            }
            set_executable(&tmp)?;
            Ok(())
        })();

        if let Err(e) = staged_result {
            let _ = std::fs::remove_file(&tmp); // never leave a partial/corrupt file behind
            return Err(e);
        }

        *staged().lock().unwrap() = Some(Staged { tmp, target, was });
        eprintln!(
            "{}: update {} downloaded; it installs when you quit.",
            blaze_app_core::APP_NAME,
            manifest.version
        );
        Ok(())
    }

    /// Stream a URL to a file (the AppImage is ~75 MB, so don't buffer it in RAM).
    fn download_to(agent: &ureq::Agent, url: &str, dest: &Path) -> Result<(), String> {
        let mut resp = agent.get(url).call().map_err(|e| e.to_string())?;
        let mut reader = resp.body_mut().as_reader();
        let mut file =
            std::fs::File::create(dest).map_err(|e| format!("create {}: {e}", dest.display()))?;
        std::io::copy(&mut reader, &mut file).map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Hex-encoded SHA-256 of a file, streamed in 64 KiB chunks.
    fn sha256_hex(path: &Path) -> Result<String, String> {
        let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = file.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        let digest = hasher.finalize();
        let mut hex = String::with_capacity(digest.len() * 2);
        for b in digest {
            use std::fmt::Write;
            let _ = write!(hex, "{b:02x}");
        }
        Ok(hex)
    }

    /// Mark the downloaded file 0755 so the swapped-in AppImage is runnable.
    fn set_executable(path: &Path) -> Result<(), String> {
        use std::os::unix::fs::PermissionsExt;
        let mut perm = std::fs::metadata(path)
            .map_err(|e| e.to_string())?
            .permissions();
        perm.set_mode(0o755);
        std::fs::set_permissions(path, perm).map_err(|e| e.to_string())
    }

    /// Main-thread poll: `true` exactly once, when a background download has finished staging. The
    /// shell shows the "Update ready. It installs when you quit." toast in response.
    pub fn newly_ready() -> bool {
        if TOASTED.load(Ordering::Relaxed) {
            return false;
        }
        if staged().lock().unwrap().is_some() {
            TOASTED.store(true, Ordering::Relaxed);
            true
        } else {
            false
        }
    }

    /// If an update was staged this session, swap it in now (called from the quit path). The rename
    /// is atomic (same directory). The running process keeps its own open fd / FUSE mount, so
    /// replacing the file's path is safe; the *next* launch of the AppImage is the new version. On
    /// failure the old AppImage is left untouched.
    pub fn apply_on_quit() {
        let Some(s) = staged().lock().unwrap().take() else {
            return;
        };
        if let Err(e) = put_in_place(&s) {
            eprintln!(
                "{}: applying the downloaded update failed: {e}",
                blaze_app_core::APP_NAME
            );
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Two Blazes that run at the same time find the same update, or one of them finds a newer one.
        #[test]
        fn only_the_first_of_two_replaces_the_program() {
            let dir = tempfile::tempdir().unwrap();
            let target = dir.path().join("Blaze.AppImage");
            std::fs::write(&target, "1").unwrap();
            let stage = |name: &str, says: &str| {
                let tmp = part(dir.path(), name);
                std::fs::write(&tmp, says).unwrap();
                let (target, was) = (target.clone(), which(&target));
                Staged { tmp, target, was }
            };
            let (old, new) = (stage("2", "2"), stage("3", "3"));
            put_in_place(&new).unwrap();
            put_in_place(&old).unwrap();
            assert_eq!(std::fs::read_to_string(&target).unwrap(), "3");
            assert_eq!(
                std::fs::read_dir(dir.path()).unwrap().count(),
                1,
                "nothing is left"
            );
            // One that crashed yesterday, and one that's at work.
            let (left, busy) = (part(dir.path(), "4"), part(dir.path(), "5"));
            for part in [&left, &busy] {
                std::fs::write(part, "").unwrap();
            }
            let yesterday = std::time::SystemTime::now() - Duration::from_secs(25 * 60 * 60);
            let file = std::fs::File::options().write(true).open(&left).unwrap();
            file.set_modified(yesterday).unwrap();
            sweep(dir.path());
            assert!(!left.exists() && busy.exists() && target.exists());
        }
    }
}

#[cfg(windows)]
mod win {
    //! Velopack: per-user installer lifecycle hooks + background auto-update.
    //!
    //! Blaze Viewer ships on Windows as a per-user Velopack install (replacing the old WiX/MSI):
    //! a ~5 s, no-UAC install with built-in auto-update. This module is the app-side glue.
    //!
    //!   * [`velopack_startup`] runs **first thing in `main()`**. Velopack invokes the app with a
    //!     lifecycle arg (`--veloapp-install` / `-updated` / `-uninstall` / `-obsolete`) during
    //!     install / update / uninstall; the Rust binding's `VelopackApp::run()` only *exits* on
    //!     these, so we intercept them to (un)register Blaze Viewer's per-user (HKCU) file
    //!     associations (see [`crate::default_app::register_shell_integration`]). A no-op for a
    //!     normal launch, so `cargo run` and a not-yet-installed build behave as before.
    //!   * [`start_background_check`] spawns a low-priority thread that checks the release feed and,
    //!     if a newer version exists, downloads it in the background. Self-gating: on a dev build /
    //!     non-Velopack install `UpdateManager::new` fails locally (no network) and the thread exits.
    //!   * [`newly_ready`] is a main-thread poll: true exactly once, when a download has finished
    //!     staging → the shell shows a toast.
    //!   * [`apply_on_quit`] is called from `begin_exit`: if an update is staged it hands it to
    //!     Update.exe with `--norestart` (the app stays closed; the next launch is the new version)
    //!     and exits; otherwise it returns and quit proceeds.
    //!
    //! **Update source.** The Rust binding has no `GithubSource` (only `HttpSource` / `FileSource`),
    //! so the app reads the feed over plain HTTP from a **flat directory** ([`FEED_URL`]) holding
    //! `releases.win.json` (the index) + the `.nupkg` packages — the native `HttpSource` layout. We
    //! host that directory on our own web space (a DigitalOcean droplet / Space) rather than GitHub
    //! Releases, whose per-release asset layout `HttpSource` can't walk (a flat dir also keeps delta
    //! updates working). `PB_UPDATE_FEED` overrides the source with a local `FileSource` directory,
    //! for testing an update loop offline (see scripts/spike-velopack.ps1).

    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, OnceLock};

    use velopack::sources::{FileSource, HttpSource, UpdateSource};
    use velopack::{UpdateInfo, UpdateManager, VelopackApp};

    /// The release feed: a flat HTTP directory holding `releases.win.json` + the `.nupkg` packages.
    /// `HttpSource` fetches `<FEED_URL>/releases.win.json` and the referenced `.nupkg` from here.
    ///
    /// Hosted on a Caddy static server (DigitalOcean) behind a domain **we own**, which is the
    /// whole point: this URL is compiled into every installed binary and can never move without
    /// orphaning that install, so moving the *bytes* elsewhere later (e.g. GitHub Releases for
    /// free bandwidth) must stay a server-side config change.
    const FEED_URL: &str = "https://downloads.blazeviewer.app/win";

    /// A downloaded, staged update waiting to be applied on quit (`None` until a download completes).
    static STAGED: OnceLock<Mutex<Option<UpdateInfo>>> = OnceLock::new();
    /// Set once the "update ready" toast has been shown, so [`newly_ready`] fires exactly once.
    static TOASTED: AtomicBool = AtomicBool::new(false);

    fn staged() -> &'static Mutex<Option<UpdateInfo>> {
        STAGED.get_or_init(|| Mutex::new(None))
    }

    /// Run Velopack's startup logic. **Must be the first thing in `main()`.** On an install / update /
    /// uninstall hook invocation it (un)registers the file associations and exits; on a normal launch
    /// it's a no-op.
    pub fn velopack_startup() {
        // Velopack runs the app with a lifecycle arg during install / update / uninstall, expecting
        // per-app setup then an exit. We intercept them to (un)register the per-user associations —
        // real install AND uninstall hooks out of the minimal binding.
        for arg in std::env::args() {
            match arg.to_ascii_lowercase().as_str() {
                // Fresh install or in-place update: (re)write associations → the current exe.
                "--veloapp-install" | "--veloapp-updated" => {
                    // The speech models and components (task #338). Setup over an install has set the old
                    // install folder aside and deletes it once this hook returns: take them from there first.
                    // Otherwise they're moved from the install folder, as at any start.
                    if let Some(local) = blaze_app_core::data_folders::local() {
                        if arg.eq_ignore_ascii_case("--veloapp-install") {
                            blaze_app_core::data_folders::rescue(&local);
                        }
                        blaze_app_core::data_folders::move_in(&local);
                    }
                    crate::default_app::register_shell_integration();
                    std::process::exit(0);
                }
                // Uninstall: remove the HKCU keys we added (leave other apps' entries intact), and the speech
                // models and components, which are kept beside the install folder (task #338).
                "--veloapp-uninstall" => {
                    crate::default_app::unregister_shell_integration();
                    if let Some(local) = blaze_app_core::data_folders::local() {
                        blaze_app_core::data_folders::remove(&local);
                    }
                    std::process::exit(0);
                }
                // A superseded version being cleaned up: nothing app-specific to do.
                "--veloapp-obsolete" => std::process::exit(0),
                _ => {}
            }
        }

        VelopackApp::build().run();
        hand_off_to_an_update_in_progress();
    }

    /// Set on the Update.exe this launch hands itself to, so the Blaze it starts doesn't hand off again.
    const HANDED_OFF: &str = "BLAZE_AFTER_UPDATE";

    /// Opened again in the seconds after quitting with an update ready: Update.exe ends every Blaze of the
    /// install while it puts the new files in, and `--norestart` keeps it from starting one again, so this
    /// window would never come (0.11.1 review). A copy of Update.exe starts the new version instead, with
    /// the same arguments, once the one at work is done. A copy outside the install, since the one at work
    /// ends everything running from there, an Update.exe waiting to start Blaze included. A launch that
    /// Update.exe makes itself (its hooks, `start`) is its child.
    fn hand_off_to_an_update_in_progress() {
        if std::env::var_os(HANDED_OFF).is_some() {
            std::env::remove_var(HANDED_OFF); // not for whatever this Blaze starts later
            return;
        }
        let waiters = std::env::temp_dir().join("BlazeViewer-handoff");
        let Ok(install) = velopack::locator::auto_locate() else {
            return; // not installed: a dev build, or a copy somewhere else
        };
        let Some(updater) = updater_at_work(&install.update_exe_path) else {
            // The copies of earlier hand-offs, if any: one still waiting is in use, and stays.
            if waiters.exists() {
                let _ = std::fs::remove_dir_all(&waiters);
            }
            return;
        };
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let waiter = waiters
            .join(std::process::id().to_string())
            .join("Update.exe");
        let copied = waiter
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::copy(&install.update_exe_path, &waiter));
        if copied.is_err() {
            return; // then as before
        }
        let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
        let started = std::process::Command::new(&waiter)
            .args(start_args(updater, &install.root_app_dir, &args))
            .env(HANDED_OFF, "1")
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
        if started.is_ok() {
            std::process::exit(0);
        }
    }

    /// Update.exe's command line: start the version installed in `root` with `args` once process `pid` has
    /// exited.
    fn start_args(
        pid: u32,
        root: &std::path::Path,
        args: &[std::ffi::OsString],
    ) -> Vec<std::ffi::OsString> {
        let mut all: Vec<std::ffi::OsString> = vec![
            "start".into(),
            "--rootDir".into(),
            root.into(),
            "--waitPid".into(),
            pid.to_string().into(),
        ];
        if !args.is_empty() {
            all.push("--".into());
            all.extend(args.iter().cloned());
        }
        all
    }

    /// A process running `update_exe` that didn't start this one, if there is one.
    fn updater_at_work(update_exe: &std::path::Path) -> Option<u32> {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        };
        use windows::Win32::System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION,
        };
        let name = update_exe.file_name()?.to_string_lossy().to_lowercase();
        let wanted = update_exe.to_string_lossy().to_lowercase();
        let me = std::process::id();
        let mut found = Vec::new();
        let mut parent = 0;
        // SAFETY: a snapshot walked with a correctly sized entry, and closed.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
            let mut e = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut more = Process32FirstW(snap, &mut e).is_ok();
            while more {
                let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
                let exe = String::from_utf16_lossy(&e.szExeFile[..len]).to_lowercase();
                if e.th32ProcessID == me {
                    parent = e.th32ParentProcessID;
                } else if exe == name {
                    found.push(e.th32ProcessID);
                }
                more = Process32NextW(snap, &mut e).is_ok();
            }
            let _ = CloseHandle(snap);
        }
        let path_of = |pid: u32| -> Option<String> {
            // SAFETY: the handle is only queried, then closed.
            unsafe {
                let h: HANDLE = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
                let mut buf = [0u16; 1024];
                let mut len = buf.len() as u32;
                let ok = QueryFullProcessImageNameW(
                    h,
                    PROCESS_NAME_WIN32,
                    windows::core::PWSTR(buf.as_mut_ptr()),
                    &mut len,
                )
                .is_ok();
                let _ = CloseHandle(h);
                ok.then(|| String::from_utf16_lossy(&buf[..len as usize]).to_lowercase())
            }
        };
        found
            .into_iter()
            .filter(|&pid| pid != parent)
            .find(|&pid| path_of(pid).as_deref() == Some(wanted.as_str()))
    }

    /// Spawn the background update check + download. Cheap and non-blocking; returns immediately.
    /// Safe to call on every launch — a dev build / non-Velopack install fails `UpdateManager::new`
    /// locally (before any network) and the thread exits.
    pub fn start_background_check() {
        let _ = std::thread::Builder::new()
            .name("blaze-update-check".into())
            .spawn(|| {
                // `PB_UPDATE_FEED` (a local folder) overrides the GitHub feed for offline testing.
                let checked = match std::env::var("PB_UPDATE_FEED") {
                    Ok(dir) => check_and_download(FileSource::new(dir)),
                    Err(_) => check_and_download(HttpSource::new(FEED_URL)),
                };
                if let Ok(Some(update)) = checked {
                    *staged().lock().unwrap() = Some(update);
                    eprintln!(
                        "{}: update downloaded; it installs when you quit.",
                        blaze_app_core::APP_NAME
                    );
                }
                // No update, or any error (offline, private feed, not a Velopack install): stay quiet.
                // Updates must never interrupt viewing.
            });
    }

    /// Check the feed and, if a newer version is available, download it. Returns the staged asset.
    fn check_and_download<S: UpdateSource>(source: S) -> Result<Option<UpdateInfo>, String> {
        let um = UpdateManager::new(source, None).map_err(|e| e.to_string())?;
        match um.check_for_updates().map_err(|e| e.to_string())? {
            Some(info) => {
                um.download_updates(&info, |_| {})
                    .map_err(|e| e.to_string())?;
                Ok(Some(info))
            }
            None => Ok(None),
        }
    }

    /// Main-thread poll: `true` exactly once, when a background download has finished staging an
    /// update. The shell shows a toast in response.
    pub fn newly_ready() -> bool {
        if TOASTED.load(Ordering::Relaxed) {
            return false;
        }
        if staged().lock().unwrap().is_some() {
            TOASTED.store(true, Ordering::Relaxed);
            true
        } else {
            false
        }
    }

    /// If an update was downloaded this session, install it now (the next launch is the new version)
    /// and exit the process. A no-op if nothing is staged. Called from the quit path (`begin_exit`).
    pub fn apply_on_quit() {
        let Some(update) = staged().lock().unwrap().take() else {
            return;
        };
        // On success this exits the process; Update.exe installs once it's gone.
        if let Err(e) = apply(&update) {
            eprintln!(
                "{}: applying the downloaded update failed: {e}",
                blaze_app_core::APP_NAME
            );
        }
    }

    /// Hand the staged package to Update.exe and exit; it installs once this process is gone,
    /// and the app stays closed.
    ///
    /// Not `UpdateManager::apply_updates_and_exit`: binding 0.0.70 asks for "no relaunch" by
    /// leaving `--restart` off, but the Update.exe that vpk 1.2 packs relaunches by default and
    /// stays down only for `--norestart`, so quitting with an update ready brought the app straight
    /// back (seen on the 0.5.0 → 0.6.0 update). The binding's own command line, plus that flag.
    /// Moving to a matching 1.2 binding would also fix it, but its HTTP source adds a persistent
    /// per-install id to every feed request.
    fn apply(update: &UpdateInfo) -> Result<(), String> {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let install = velopack::locator::auto_locate().map_err(|e| e.to_string())?;
        let package = install
            .packages_dir
            .join(&update.TargetFullRelease.FileName);
        std::process::Command::new(&install.update_exe_path)
            .args(apply_args(std::process::id(), &package))
            .current_dir(&install.root_app_dir)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| e.to_string())?;
        std::process::exit(0);
    }

    /// Update.exe's command line: install `package` once process `pid` has exited, and don't
    /// relaunch the app afterwards.
    fn apply_args(pid: u32, package: &std::path::Path) -> Vec<std::ffi::OsString> {
        vec![
            "apply".into(),
            "--waitPid".into(),
            pid.to_string().into(),
            "--package".into(),
            package.into(),
            "--norestart".into(),
        ]
    }

    #[cfg(test)]
    mod tests {
        use std::path::Path;

        /// A Blaze opened while an update goes in hands its files to Update.exe, which starts the new
        /// version with them once the one at work has finished.
        #[test]
        fn a_launch_during_an_update_is_started_again_after_it() {
            let args = ["--new-window".into(), r"D:\x\é 中.jpg".into()];
            let root = Path::new(r"C:\Users\u\AppData\Local\BlazeViewer");
            let all: Vec<String> = super::start_args(4242, root, &args)
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            let root = root.to_string_lossy();
            assert_eq!(all[..5], ["start", "--rootDir", &root, "--waitPid", "4242"]);
            assert_eq!(all[5..], ["--", "--new-window", r"D:\x\é 中.jpg"]);
            let bare = super::start_args(7, Path::new("r"), &[]);
            assert_eq!(bare.len(), 5, "no `--` without arguments");
        }

        /// The updater is found by its path, not its name: another app's Update.exe isn't ours.
        #[test]
        fn the_updater_at_work_is_the_one_of_this_install() {
            let dir = std::env::temp_dir().join(format!("blaze-updater-{}", std::process::id()));
            let (ours, theirs) = (dir.join("ours"), dir.join("theirs"));
            for d in [&ours, &theirs] {
                std::fs::create_dir_all(d).unwrap();
            }
            // Something that runs a few seconds and then ends by itself, by the updater's name.
            let ping = Path::new(r"C:\Windows\System32\PING.EXE");
            std::fs::copy(ping, ours.join("Update.exe")).unwrap();
            let mut running = std::process::Command::new(ours.join("Update.exe"))
                .args(["-n", "30", "127.0.0.1"])
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap();
            let found = super::updater_at_work(&ours.join("Update.exe"));
            let other = super::updater_at_work(&theirs.join("Update.exe"));
            let _ = running.kill();
            let _ = running.wait();
            let _ = std::fs::remove_dir_all(&dir);
            assert_eq!(found, Some(running.id()));
            assert_eq!(other, None);
        }

        /// Quitting installs the update and stays quit: Update.exe from vpk 1.2 relaunches the
        /// app after an apply unless it is told `--norestart`.
        #[test]
        fn the_apply_command_installs_without_relaunching() {
            let package = Path::new(
                r"C:\Users\u\AppData\Local\BlazeViewer\packages\BlazeViewer-0.6.1-full.nupkg",
            );
            let args: Vec<String> = super::apply_args(4242, package)
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            assert_eq!(args[0], "apply");
            let after = |flag: &str| {
                let i = args
                    .iter()
                    .position(|a| a == flag)
                    .unwrap_or_else(|| panic!("{flag} missing"));
                args[i + 1].clone()
            };
            assert_eq!(after("--waitPid"), "4242", "waits for this process to exit");
            assert_eq!(
                after("--package"),
                package.to_string_lossy(),
                "the staged package"
            );
            assert!(
                args.iter().any(|a| a == "--norestart"),
                "no relaunch: {args:?}"
            );
            assert!(!args.iter().any(|a| a == "--restart"), "{args:?}");
        }
    }
}
