//! Per-user config location.
//!
//! Shared by the keymap loader ([`crate::keymap`]) and the settings model (in the
//! shell). Read-only path computation here; the callers do the actual I/O.

use std::path::PathBuf;

/// Per-user config directory (created on demand by callers), or `None` if the
/// platform's config location can't be determined. Holds `keymap.toml` and
/// `settings.toml`.
///
/// The directory is named from [`crate::APP_IDENT`] on Windows/macOS (whose
/// conventions favour the readable product name) and [`crate::APP_SLUG`] on Linux
/// (which favours a lowercase dotfile). Renaming either constant **moves this
/// directory**, orphaning an existing install's config — see task #101, where that
/// is the accepted, deliberate outcome (no migration; the keymap is re-created).
pub fn config_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(crate::APP_IDENT))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|h| {
            PathBuf::from(h)
                .join("Library/Application Support")
                .join(crate::APP_IDENT)
        })
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|c| c.join(crate::APP_SLUG))
    }
}

/// Where speech models are kept (task #305): a `models` folder in the app's **local** data folder,
/// since they're large and belong to this computer (`%LOCALAPPDATA%` on Windows, not the roaming
/// `%APPDATA%` that [`config_dir`] uses). Nothing is put there without being asked. On Windows that's
/// `%LOCALAPPDATA%\BlazeViewer Data`, beside Velopack's install folder, which Setup run again replaces
/// whole ([`crate::data_folders`], task #338).
pub fn models_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        windows_places().map(|(models, _)| models.clone())
    }
    #[cfg(target_os = "macos")]
    {
        config_dir().map(|d| d.join("Models"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .map(|d| d.join(crate::APP_SLUG).join("models"))
    }
}

/// Where optional parts of the app are kept once downloaded (JD, 2026-12-26: the core download stays light,
/// heavy features come when first wanted): a `components` folder beside [`models_dir`], one folder each,
/// named for its version and architecture (`speech-1.9.6-x64`).
pub fn components_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        windows_places().map(|(_, components)| components.clone())
    }
    #[cfg(not(windows))]
    {
        models_dir()?.parent().map(|p| p.join("components"))
    }
}

/// On Windows, where the models and the components are this run (task #338): beside Velopack's install folder,
/// unless one couldn't be moved there yet. Each decided on its own, once, after [`crate::data_folders::move_in`] has
/// run at start, so a download never starts in one place and ends in the other.
#[cfg(windows)]
fn windows_places() -> Option<&'static (PathBuf, PathBuf)> {
    use crate::data_folders::{local, place, COMPONENTS, MODELS};
    static PLACES: std::sync::OnceLock<Option<(PathBuf, PathBuf)>> = std::sync::OnceLock::new();
    PLACES
        .get_or_init(|| {
            let local = local()?;
            Some((place(&local, MODELS), place(&local, COMPONENTS)))
        })
        .as_ref()
}

/// Merge `fresh` (a whole config as the app would write it) into `existing` (the file on disk),
/// keeping what a person put there (task #231): comments, formatting and order, keys and
/// tables the app doesn't know (written by a newer version, or by hand), and values that
/// didn't change. A changed value is replaced in place, keeping its trailing comment. A key
/// in `existing` that `fresh` lacks is removed only when `keep_missing` says no: callers keep
/// unknown keys and drop known settings that are now unset (`last_folder` once a folder is
/// pinned). Paths are dotted (`subtitle_style.size_pct`). Arrays are replaced whole.
///
/// `implied` is what a missing key means (the defaults, as TOML): a key the file leaves out
/// is added only when its value differs from that, so a short hand-made file stays short and
/// a save that changes nothing changes no text.
///
/// `None` when either side doesn't parse; the caller then writes `fresh` as a new file.
pub(crate) fn merge_toml(
    existing: &str,
    fresh: &str,
    implied: Option<&str>,
    keep_missing: &dyn Fn(&str) -> bool,
) -> Option<String> {
    let mut old = existing.parse::<toml_edit::Document>().ok()?;
    let new = fresh.parse::<toml_edit::Document>().ok()?;
    let implied = implied.and_then(|t| t.parse::<toml_edit::Document>().ok());
    let implied = implied.as_ref().map(|d| d.as_table());
    merge_table(
        old.as_table_mut(),
        new.as_table(),
        implied,
        "",
        keep_missing,
    );
    Some(old.to_string())
}

fn merge_table(
    old: &mut toml_edit::Table,
    new: &toml_edit::Table,
    implied: Option<&toml_edit::Table>,
    path: &str,
    keep_missing: &dyn Fn(&str) -> bool,
) {
    let join = |key: &str| {
        if path.is_empty() {
            key.to_string()
        } else {
            format!("{path}.{key}")
        }
    };
    let stale: Vec<String> = old
        .iter()
        .map(|(key, _)| key.to_string())
        .filter(|key| !new.contains_key(key) && !keep_missing(&join(key)))
        .collect();
    for key in stale {
        old.remove(&key);
    }
    for (key, new_item) in new.iter() {
        match old.get_mut(key) {
            Some(toml_edit::Item::Table(old_table)) if new_item.is_table() => {
                let new_table = new_item.as_table().expect("checked is_table");
                let implied = implied.and_then(|t| t.get(key)).and_then(|i| i.as_table());
                merge_table(old_table, new_table, implied, &join(key), keep_missing);
            }
            Some(old_item) if same_value(old_item, new_item) => {}
            Some(old_item) => match (old_item.as_value(), new_item.as_value()) {
                (Some(old_value), Some(new_value)) => {
                    let mut value = new_value.clone();
                    *value.decor_mut() = old_value.decor().clone();
                    *old_item = toml_edit::Item::Value(value);
                }
                _ => *old_item = new_item.clone(),
            },
            None => {
                let means_this = implied
                    .and_then(|t| t.get(key))
                    .is_some_and(|i| same_value(i, new_item));
                if !means_this {
                    old.insert(key, new_item.clone());
                }
            }
        }
    }
}

/// Whether two items hold the same data, whatever their formatting.
fn same_value(a: &toml_edit::Item, b: &toml_edit::Item) -> bool {
    fn data(item: &toml_edit::Item) -> Option<toml::Value> {
        let mut doc = toml_edit::Document::new();
        doc["v"] = item.clone();
        toml::from_str::<toml::Table>(&doc.to_string())
            .ok()?
            .remove("v")
    }
    matches!((data(a), data(b)), (Some(x), Some(y)) if x == y)
}

/// Replace `path` with `body` atomically (a temp file, then rename), creating the folder.
/// Never under `cfg(test)`: tests run under the developer's own APPDATA/HOME, and a stray
/// toggle once reset a user's file.
pub(crate) fn write_atomic(path: &std::path::Path, body: &str) -> bool {
    if cfg!(test) {
        return false;
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // Its own name each time: another Blaze can be saving too, and one of them would put the
    // other's unfinished file in place.
    let tmp = crate::export_worker::temp_path(path, "save");
    let saved = write_new(&tmp, body).and_then(|()| std::fs::rename(&tmp, path));
    if saved.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    saved.is_ok()
}

/// Write a file of our own under a fixed name. Whatever has that name goes first: writing into it
/// would change another file too, if that name is a link to one.
fn write_new(path: &std::path::Path, body: &str) -> std::io::Result<()> {
    use std::io::Write as _;
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    std::fs::File::create_new(path)?.write_all(body.as_bytes())
}

/// Keep a copy of a file the app can't read as `<name>.bad`, so a new one can take its place.
/// `false` if that didn't work, and then the file must not be written over.
pub(crate) fn set_aside(path: &std::path::Path) -> bool {
    let mut bad = path.as_os_str().to_owned();
    bad.push(".bad");
    let Ok(text) = std::fs::read(path) else {
        return false;
    };
    let text = without_history(&String::from_utf8_lossy(&text));
    write_new(std::path::Path::new(&bad), &text).is_ok()
}

/// The text without the folder last opened. The app forgets that folder when the picker is
/// pinned, and a copy nothing cleans up mustn't remember it (ADR-022).
fn without_history(text: &str) -> String {
    let names_it = |l: &&str| match toml::from_str::<toml::Table>(l) {
        Ok(line) => line.contains_key("last_folder"),
        // Damaged. A key can also be spelled with escapes.
        Err(_) => {
            let keys = l.rsplit_once('=').map_or("", |(keys, _)| keys);
            l.contains("last_folder") || keys.contains('\\')
        }
    };
    // Written over several lines, there's no telling where it ends in a damaged file.
    let lines = || text.split_inclusive('\n');
    if lines()
        .filter(names_it)
        .any(|l| l.contains("\"\"\"") || l.contains("'''"))
    {
        return String::new();
    }
    lines().filter(|l| !names_it(l)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_file_is_kept_without_the_last_folder() {
        let dir = std::env::temp_dir().join(format!("blaze_aside_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.toml");
        let text = "start = = 1\n  last_folder = \"/private\"\npicker_dir = \"/Pinned\"\nlast_folder = \"/priv";
        std::fs::write(&file, text).unwrap();
        assert!(set_aside(&file));
        let kept = std::fs::read_to_string(dir.join("settings.toml.bad")).unwrap();
        assert_eq!(kept, "start = = 1\npicker_dir = \"/Pinned\"\n");
        assert!(!set_aside(&dir.join("missing.toml")));
        assert_eq!(without_history("\"last_folder\" = \"/x\"\na = 1"), "a = 1");
        assert_eq!(without_history("'last_folder' = '/x'\na = 1"), "a = 1");
        let escaped = "\"last\\u005ffolder\" = \"/x\"\na = 1";
        assert_eq!(without_history(escaped), "a = 1");
        let both = "\"last\\u005ffolder\" = = \"/x\"\na = 1"; // and damaged as well
        assert_eq!(without_history(both), "a = 1");
        let joined = "fullscreen = falselast_folder = \"/x\"\na = 1";
        assert_eq!(without_history(joined), "a = 1");
        let path = "folder = \"C:\\Users\"\n"; // what the copy is for
        assert_eq!(without_history(path), path);

        // A link that has the copy's name isn't written through.
        let (other, bad) = (dir.join("other.txt"), dir.join("s.toml.bad"));
        let _ = std::fs::remove_file(&bad);
        std::fs::write(&other, "mine").unwrap();
        std::fs::hard_link(&other, &bad).unwrap();
        std::fs::write(dir.join("s.toml"), "a = = 1").unwrap();
        assert!(set_aside(&dir.join("s.toml")));
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "mine");
        assert_eq!(
            without_history("a = 1\nlast_folder = \"\"\"\n/x\"\"\"\n"),
            ""
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    const HAND_EDITED: &str = r#"# My Blaze settings, tuned by hand
start_speed = 12.0 # faster than the default
mute_live_audio = false
future_key = "from a newer version"

# Paths I like
last_folder = "C:/Photos"

[subtitle_style]
size_pct = 5 # big enough to read from the couch
experimental = true

[unknown_table]
anything = 1
"#;

    /// A key the app knows, judged the way settings.rs does it: everything except the ones
    /// serde ignored.
    fn known(path: &str) -> bool {
        !matches!(
            path,
            "future_key" | "unknown_table" | "subtitle_style.experimental"
        )
    }

    #[test]
    fn a_merge_keeps_comments_unknown_keys_and_unchanged_values() {
        let fresh = r#"start_speed = 12.0
mute_live_audio = true
last_folder = "C:/Photos"

[subtitle_style]
size_pct = 5
"#;
        let out = merge_toml(HAND_EDITED, fresh, None, &|p| !known(p)).expect("both parse");
        let expected = HAND_EDITED.replace("mute_live_audio = false", "mute_live_audio = true");
        assert_eq!(out, expected, "only the changed value differs");
    }

    #[test]
    fn a_changed_value_keeps_its_comment_and_an_unset_known_key_goes() {
        // A pinned picker folder clears last_folder: fresh lacks it, and it is known.
        let fresh = r#"start_speed = 20.0
mute_live_audio = false

[subtitle_style]
size_pct = 5
"#;
        let out = merge_toml(HAND_EDITED, fresh, None, &|p| !known(p)).expect("both parse");
        assert!(
            out.contains("start_speed = 20.0 # faster than the default"),
            "{out}"
        );
        assert!(
            !out.contains("last_folder"),
            "an unset known key is removed: {out}"
        );
        assert!(out.contains(r#"future_key = "from a newer version""#));
        assert!(out.contains(
            "[unknown_table]
anything = 1"
        ));
        assert!(out.contains("experimental = true"));
        assert!(out.starts_with(
            "# My Blaze settings, tuned by hand
"
        ));
    }

    #[test]
    fn a_new_key_and_a_new_table_are_added() {
        let fresh = r#"start_speed = 12.0
mute_live_audio = false
last_folder = "C:/Photos"
show_toolbar = true

[subtitle_style]
size_pct = 5

[export]
format = "png"
"#;
        let out = merge_toml(HAND_EDITED, fresh, None, &|p| !known(p)).expect("both parse");
        let back: toml::Table = toml::from_str(&out).expect("still valid TOML");
        assert_eq!(back["show_toolbar"], toml::Value::Boolean(true));
        assert_eq!(back["export"]["format"], toml::Value::String("png".into()));
        assert_eq!(
            back["future_key"],
            toml::Value::String("from a newer version".into())
        );
    }

    #[test]
    fn nothing_changed_gives_back_the_file_byte_for_byte() {
        let fresh = r#"start_speed = 12.0
mute_live_audio = false
last_folder = "C:/Photos"

[subtitle_style]
size_pct = 5
"#;
        let out = merge_toml(HAND_EDITED, fresh, None, &|p| !known(p)).unwrap();
        assert_eq!(out, HAND_EDITED);
    }

    /// A key the file leaves out is added only when it differs from what leaving it out
    /// already means, so a short hand-made file stays short.
    #[test]
    fn a_missing_key_at_its_default_is_not_added() {
        let defaults = "start_speed = 8.0\nshow_toolbar = true\n\n[export]\nformat = \"png\"\n";
        let short = "# short\nstart_speed = 12.0\n";
        let fresh = "start_speed = 12.0\nshow_toolbar = true\n\n[export]\nformat = \"png\"\n";
        assert_eq!(
            merge_toml(short, fresh, Some(defaults), &|_| true).unwrap(),
            short
        );
        let fresh = "start_speed = 12.0\nshow_toolbar = false\n\n[export]\nformat = \"png\"\n";
        let out = merge_toml(short, fresh, Some(defaults), &|_| true).unwrap();
        assert_eq!(out, "# short\nstart_speed = 12.0\nshow_toolbar = false\n");
    }

    #[test]
    fn a_damaged_file_is_not_merged() {
        let damaged = "start_speed = = 3\n[";
        assert_eq!(merge_toml(damaged, "a = 1\n", None, &|_| true), None);
    }

    /// Keep the config directory in sync with the platform's app name constant.
    #[test]
    fn config_dir_is_named_from_the_app_constants() {
        let Some(dir) = config_dir() else { return };
        let leaf = dir.file_name().unwrap().to_string_lossy().into_owned();
        let expected = if cfg!(any(windows, target_os = "macos")) {
            crate::APP_IDENT
        } else {
            crate::APP_SLUG
        };
        assert_eq!(
            leaf, expected,
            "config dir leaf must come from the constants"
        );
    }

    /// macOS must sit under `Application Support`, not the Linux/XDG shape. The
    /// previous code built this as one joined literal, so a rename could plausibly
    /// have mangled the parent path too.
    #[test]
    #[cfg(target_os = "macos")]
    fn macos_config_dir_lives_under_application_support() {
        let dir = config_dir().expect("HOME is set under test");
        assert!(
            dir.ends_with(format!("Library/Application Support/{}", crate::APP_IDENT)),
            "unexpected macOS config path: {}",
            dir.display()
        );
    }
}
