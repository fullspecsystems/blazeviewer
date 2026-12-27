//! Exercise both settings persistence and live folder navigation without touching
//! the developer's config or changing the environment of a running test process.
use blaze_app_core::{
    config_dir, engine::default_picker_dir, settings::Settings, AppCore, CoreEffect, Viewport,
};
use std::{
    fs,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

// Start a real folder walk through the same effects the two shells drain.
// Only poll after any intervening Settings change, regardless of worker speed.
fn begin_walk(core: &mut AppCore) {
    let (source, cursor, remember) = core
        .effects
        .drain(..)
        .find_map(|e| match e {
            CoreEffect::BeginDirScan {
                source,
                cursor,
                remember_folder,
            } => Some((source, cursor, remember_folder)),
            _ => None,
        })
        .expect("a folder scan");
    core.begin_dir_scan(source, cursor, remember);
}

fn finish_walk(core: &mut AppCore) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while core.scan_status().is_some() {
        assert!(Instant::now() < deadline);
        core.poll_dir_scan();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(core.scan_bootstrapped);
}

/// Make saving `path` fail until this is dropped. False when nothing can, as for root on Linux.
/// The folder is only needed on Unix, to give its permissions back; Windows holds the file.
#[cfg_attr(windows, allow(dead_code))]
struct Blocked<'a>(bool, &'a Path, Option<fs::File>);

#[cfg(unix)]
fn block_saving<'a>(config: &'a Path, _: &Path) -> Blocked<'a> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(config, fs::Permissions::from_mode(0o500)).unwrap();
    let probe = config.join("probe");
    let works = fs::write(&probe, "").is_err();
    let _ = fs::remove_file(probe);
    Blocked(works, config, None)
}

/// A file someone else has open without sharing it can't be replaced.
#[cfg(windows)]
fn block_saving<'a>(config: &'a Path, path: &Path) -> Blocked<'a> {
    use std::os::windows::fs::OpenOptionsExt;
    let only_reading = 1;
    let mut open = fs::OpenOptions::new();
    let file = open.read(true).share_mode(only_reading).open(path);
    Blocked(true, config, Some(file.unwrap()))
}

impl Drop for Blocked<'_> {
    fn drop(&mut self) {
        self.2 = None;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(self.1, fs::Permissions::from_mode(0o700)).unwrap();
        }
    }
}

#[test]
fn pinned_picker_privacy() {
    const SANDBOX: &str = "PB_TEST_PICKER_CONFIG";
    let Some(home) = std::env::var_os(SANDBOX) else {
        let home = std::env::temp_dir().join(format!("blaze-picker-{}", std::process::id()));
        fs::create_dir(&home).unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "pinned_picker_privacy", "--nocapture"])
            .env(SANDBOX, &home)
            .env("HOME", &home)
            .env("APPDATA", &home)
            .env("XDG_CONFIG_HOME", &home)
            .status();
        fs::remove_dir_all(home).unwrap();
        assert!(status.unwrap().success());
        return;
    };
    let home = Path::new(&home);
    let config = config_dir().unwrap();
    assert!(config.starts_with(home));
    fs::create_dir_all(&config).unwrap();
    let path = config.join("settings.toml");
    let read = || fs::read_to_string(&path).unwrap();

    // A config with no pin needs no migration.
    let unpinned = "# user note\nlast_folder = 'old'\n";
    fs::write(&path, unpinned).unwrap();
    assert_eq!(
        Settings::load().last_folder.as_deref(),
        Some(Path::new("old"))
    );
    assert_eq!(read(), unpinned);

    // Upgrade a 0.7.0 config even if the pin is offline. Preserve unrelated
    // preferences, including values this version doesn't know how to write.
    let legacy = "picker_dir = 'offline'\nlast_folder = 'private-old'\n# keep\nfuture_option = 43\nfullscreen = false\n";
    fs::write(&path, legacy).unwrap();
    // A failed write still clears memory and the next launch retries.
    {
        let blocked = block_saving(&config, &path);
        assert_eq!(Settings::load().last_folder, None);
        assert!(!blocked.0 || read() == legacy);
    }
    fs::write(&path, legacy).unwrap();
    let migrated = Settings::load();
    assert_eq!(migrated.picker_dir.as_deref(), Some(Path::new("offline")));
    assert!(!migrated.fullscreen);
    assert!(migrated.last_folder.is_none());
    assert_eq!(read(), legacy.replace("last_folder = 'private-old'\n", ""));

    // A pin holds through a value this version doesn't know, and through a typo. The damaged
    // file is kept.
    let odd = "picker_dir = 'offline'\nappearance_mode = 'sepia'\n";
    fs::write(&path, odd).unwrap();
    let loaded = Settings::load();
    assert!(loaded.load_notice && loaded.picker_dir.is_some());
    assert!(loaded.save());
    assert_eq!(read(), odd);
    let typo = "picker_dir = 'offline'\nfullscreen = = true\n";
    fs::write(&path, typo).unwrap();
    let loaded = Settings::load();
    assert!(loaded.load_notice && loaded.picker_dir.is_some());
    assert_eq!(read(), typo, "loading changes nothing");
    assert!(loaded.save());
    assert!(read().contains("picker_dir"));
    assert_eq!(
        fs::read_to_string(config.join("settings.toml.bad")).unwrap(),
        typo
    );
    // A file that can't be read is never replaced.
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(!Settings::load().save());
    fs::remove_dir(&path).unwrap();
    fs::write(&path, legacy.replace("last_folder = 'private-old'\n", "")).unwrap();

    let mut stale = migrated;
    stale.last_folder = Some("private-stale".into());
    assert!(stale.save());
    assert!(!read().contains("last_folder"));

    let mut core = AppCore::headless(Viewport {
        width: 1,
        height: 1,
        scale_factor: 1.,
    });
    core.persist_prefs = true;
    let open = |core: &mut AppCore, dir: &Path| {
        core.open_dir(dir.into());
        begin_walk(core);
        finish_walk(core);
    };
    let pin = |core: &mut AppCore, folder: Option<&Path>| {
        let mut new = core.settings.clone();
        new.picker_dir = folder.map(Path::to_owned);
        new.clamp(); // both settings dialogs do this before applying the draft
        core.apply_settings(new);
    };
    let forgotten = |core: &AppCore| {
        assert_eq!(core.settings.last_folder, None);
        assert!(!read().contains("last_folder"));
        assert_eq!(Settings::load().last_folder, None);
    };

    let first = home.join("private-first");
    let current = home.join("private-current");
    for folder in [&first, &current] {
        fs::create_dir(folder).unwrap();
        fs::write(folder.join("photo.jpg"), b"").unwrap();
    }
    open(&mut core, &first);
    assert_eq!(Settings::load().last_folder.as_ref(), Some(&first));
    pin(&mut core, Some(home));
    forgotten(&core);
    let pinned = read();
    open(&mut core, &current);
    forgotten(&core);
    assert_eq!(read(), pinned);
    assert_eq!(core.scan_root.as_ref(), Some(&current));
    assert_eq!(core.root, current);
    core.open_picker(false);
    assert!(
        matches!(core.effects.last(), Some(CoreEffect::OpenFilePanel { start_dir }) if start_dir == home)
    );

    pin(&mut core, Some(&home.join("unmounted")));
    forgotten(&core);
    core.effects.clear();
    core.open_picker(false);
    core.open_picker(true);
    let fallback = default_picker_dir(std::path::Path::is_dir);
    assert!(matches!(&core.effects[..], [
        CoreEffect::OpenFilePanel { start_dir: f },
        CoreEffect::OpenFolderPanel { start_dir: d }
    ] if f == &fallback && d == &fallback));
    forgotten(&core);

    // Neither a delayed open from the pinned period nor a rescan counts
    // as the user's next explicit open after unpinning.
    core.open_dir(first.clone());
    begin_walk(&mut core);
    pin(&mut core, None);
    finish_walk(&mut core);
    assert_eq!(core.root, first);
    forgotten(&core);
    core.rescan_current_folder();
    begin_walk(&mut core);
    finish_walk(&mut core);
    forgotten(&core);

    // Pinning also invalidates a previously unpinned walk still in flight.
    core.open_dir(current.clone());
    begin_walk(&mut core);
    pin(&mut core, Some(home));
    pin(&mut core, None);
    finish_walk(&mut core);
    assert_eq!(core.root, current);
    forgotten(&core);

    // Reopening that exact same folder explicitly does count.
    open(&mut core, &current);
    assert_eq!(Settings::load().last_folder.as_ref(), Some(&current));
}
