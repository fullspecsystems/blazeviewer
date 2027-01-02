//! "Set as default photo viewer" (task #14) — open Blaze Viewer's **own** page in
//! Windows Settings ▸ Default apps, not the generic list.
//!
//! Windows only gives an app its own Settings page when it's registered under
//! `RegisteredApplications` with a `Capabilities` key naming its file associations;
//! the `ms-settings:defaultapps?registeredApp{Machine,User}=<name>` URI then
//! deep-links straight to that page. The MSI writes the machine-wide (HKLM)
//! registration; installs that predate it (or a portable exe) get a **per-user
//! (HKCU) self-registration** written on demand when the button is clicked — an
//! explicit user command configuring their own machine, the same category as the
//! MSI's registry writes (privacy #2 is about viewing traces, not setup; ADR-018's
//! "never seize the default" still holds — the page only *offers* the switch).
//!
//! Best-effort throughout: any failure falls back to the generic Default-apps page,
//! which is where the old button always went.

/// Open Settings ▸ Default apps, on the app's own page when possible.
pub fn open_default_apps() {
    #[cfg(windows)]
    {
        // The URI names the `RegisteredApplications` *value*, so it must be
        // `APP_IDENT`, not the display `APP_NAME` — the two diverge under task #101
        // ("Blaze Viewer" vs "BlazeViewer"), and a space here would need
        // percent-encoding.
        let key = blaze_app_core::APP_IDENT;
        let uri = if win::machine_registered() {
            format!("ms-settings:defaultapps?registeredAppMachine={key}")
        } else if win::ensure_user_registration().is_ok() {
            format!("ms-settings:defaultapps?registeredAppUser={key}")
        } else {
            "ms-settings:defaultapps".to_string()
        };
        // `explorer.exe` resolves the `ms-settings:` protocol; spawn-and-forget.
        let _ = std::process::Command::new("explorer.exe").arg(uri).spawn();
    }
}

/// Register Blaze Viewer's per-user (HKCU) shell integration — the `BlazeViewer.Image` /
/// `BlazeViewer.Archive` ProgIds (icon + open command → the running exe), the
/// per-extension `OpenWithProgids` candidacy, the folder right-click verb, and the
/// `Capabilities` + `RegisteredApplications` entries. This is the per-user twin of the
/// MSI's HKLM/HKCR registration in `wix/main.wxs`, for the Velopack per-user install: it
/// points the open command at [`std::env::current_exe`] (Velopack's stable
/// `…\current\blazeviewer.exe`). Called from the Velopack `--veloapp-install`/`-updated`
/// hook. Best-effort — failures are logged, not fatal. Like the MSI it never *seizes* a
/// default (ADR-018).
#[cfg(windows)]
pub fn register_shell_integration() {
    if let Err(e) = win::register_shell_integration() {
        eprintln!(
            "{}: file-association registration failed: {e:?}",
            blaze_app_core::APP_NAME
        );
    }
}

/// Remove the per-user shell integration written by [`register_shell_integration`] —
/// the Velopack `--veloapp-uninstall` hook, so uninstall leaves no orphaned HKCU keys.
/// Best-effort: missing keys are ignored, and only *our* entries are pulled from shared
/// keys (each extension's `OpenWithProgids`, `RegisteredApplications`).
#[cfg(windows)]
pub fn unregister_shell_integration() {
    win::unregister_shell_integration();
}

#[cfg(windows)]
mod win {
    use windows::core::{w, PCWSTR};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE,
        REG_OPTION_NON_VOLATILE, REG_SZ,
    };
    // Registry deletion is used only by the Velopack `--veloapp-uninstall` cleanup.
    use windows::Win32::System::Registry::{
        RegDeleteKeyValueW, RegDeleteKeyW, RegDeleteTreeW, RegQueryInfoKeyW,
    };

    use windows::Win32::UI::Shell::AssocIsDangerous;

    use blaze_app_core::{APP_IDENT, APP_NAME};
    use std::collections::BTreeSet;

    /// Every ProgId we own: `(extensions, ProgId, Explorer label, multi_select_player)`.
    ///
    /// **All four** ProgId call sites walk this one list — register, register's
    /// per-extension `OpenWithProgids`, unregister, and unregister's `OpenWithProgids`.
    /// That symmetry is load-bearing: a ProgId written by one and missed by the other
    /// orphans in HKCU **forever** and keeps showing up in Explorer's "Open with" list.
    /// They used to be four separate literal arrays, which is exactly the drift a rename
    /// would have introduced (task #101).
    ///
    /// `multi_player` sets `MultiSelectModel=Player` on the open verb (task #14): with it,
    /// Explorer collapses a multi-select "Open" into **one** launch carrying every selected
    /// path (like a media player) instead of one process per file — which the single-instance
    /// election then reuses. Images and videos get it; archives do not (a multi-select of
    /// `.zip`s has no meaningful playlist and would decode zip bytes as images).
    fn progids() -> [(&'static [&'static str], String, String, bool); 9] {
        [
            (
                IMAGE_EXTS,
                format!("{APP_IDENT}.Image"),
                format!("{APP_NAME} Image"),
                true,
            ),
            (
                ARCHIVE_EXTS,
                format!("{APP_IDENT}.Archive"),
                format!("{APP_NAME} Archive"),
                false,
            ),
            (
                VIDEO_EXTS,
                format!("{APP_IDENT}.Video"),
                format!("{APP_NAME} Video"),
                true,
            ),
            (
                AUDIO_EXTS,
                format!("{APP_IDENT}.Audio"),
                format!("{APP_NAME} Audio"),
                true,
            ),
            (
                MODEL_EXTS,
                format!("{APP_IDENT}.Model"),
                format!("{APP_NAME} 3D Model"),
                true,
            ),
            (
                &[".pdf"],
                format!("{APP_IDENT}.PDF"),
                format!("{APP_NAME} PDF Document"),
                true,
            ),
            (
                DRAWING_EXTS,
                format!("{APP_IDENT}.Drawing"),
                format!("{APP_NAME} CAD Drawing"),
                true,
            ),
            (
                LABEL_EXTS,
                format!("{APP_IDENT}.Label"),
                format!("{APP_NAME} P-touch Label"),
                true,
            ),
            (
                PICT_EXTS,
                format!("{APP_IDENT}.Pict"),
                format!("{APP_NAME} PICT Image"),
                true,
            ),
        ]
    }

    /// The `SOFTWARE\<APP_IDENT>` registry tree holding our `Capabilities`.
    fn capabilities_key() -> String {
        format!("SOFTWARE\\{APP_IDENT}\\Capabilities")
    }

    /// The two folder-verb keys (right-click a folder, and a folder's background).
    fn folder_verb_keys() -> [String; 2] {
        [
            format!("Software\\Classes\\Directory\\shell\\{APP_IDENT}"),
            format!("Software\\Classes\\Directory\\Background\\shell\\{APP_IDENT}"),
        ]
    }

    /// The image extensions the viewer handles, each mapped to the
    /// `<APP_IDENT>.Image` ProgId on the Capabilities page. Mirrors the MSI's
    /// `Associations` component — keep the two lists in sync.
    const IMAGE_EXTS: &[&str] = &[
        ".jpg", ".jpeg", ".jpe", ".jfif", ".png", ".gif", ".bmp", ".tif", ".tiff", ".webp",
        ".heic", ".heif", ".avif", ".jxl",
    ];
    /// Browseable archives → the `BlazeViewer.Archive` ProgId (never the default
    /// out of the box; the Settings page just offers the option). The tar family
    /// (#102) is **deliberately absent** — plan rev2 §8: no new OS association
    /// surface for tar/gz suffixes in v1 (a bare `.gz` isn't even necessarily an
    /// archive we open); those files open via the picker, drag-drop, and the CLI.
    /// `.7z` and disc images (`.iso`, task #421) are [`SUPPORTED_ONLY_EXTS`] instead. `.bin`
    /// isn't registered at all: it can be anything, and Blaze finds out by looking inside, so it
    /// opens through the Open dialog and by dropping it on Blaze.
    const ARCHIVE_EXTS: &[&str] = &[".zip"];
    /// Types Blaze is offered for under Open with only by the program's own list of what it
    /// opens (`Applications\<exe>\SupportedTypes`), not as one of the type's programs
    /// (`OpenWithProgids`) or on the Default apps page. As one of its programs, a double-click on
    /// a .7z or an .iso asked "Select an app to open this file" instead of opening or mounting it,
    /// 3 of 3, on 0.11.2 as well (Armin, 2026-12-31, task #426): Windows gives every account a
    /// default for .zip, but for these two Explorer is only the fallback.
    ///
    /// The old Macs' archives (task #423) are here as well: `.sit`, `.sea` and `.hqx`. Windows has no program for them, so
    /// a double-click asks which one to use, and Blaze is in that list. It's never set as theirs.
    const SUPPORTED_ONLY_EXTS: &[&str] = &[".7z", ".iso", ".sit", ".sea", ".hqx"];

    /// Everything that's offered only by the program's own list: [`SUPPORTED_ONLY_EXTS`], and each ending that the core knows a text by.
    /// A text opens in the editor that somebody has for it, and Blaze is one click further away.
    ///
    /// Not what Windows runs, merges, installs or mounts when it's double-clicked (`.bat`, `.js`, `.reg`, `.inf`, `.vhd`): whoever
    /// chose Blaze there for good would lose that. Windows says itself which these are.
    fn supported_only() -> BTreeSet<String> {
        let _com = crate::open_with::Com::start();
        let runs = |ext: &String| unsafe { AssocIsDangerous(PCWSTR(wide(ext).as_ptr())) }.as_bool();
        let texts = blaze_app_core::text_file::names::endings().map(|e| format!(".{e}"));
        let claimed = |ext: &String| {
            let mut all = progids().into_iter();
            all.any(|(exts, ..)| exts.contains(&ext.as_str()))
        };
        let mut all: BTreeSet<String> = texts.filter(|e| !claimed(e) && !runs(e)).collect();
        all.extend(SUPPORTED_ONLY_EXTS.iter().map(|e| e.to_string()));
        all
    }

    /// The program's own key under `Applications`, by the name of its exe.
    fn application_key() -> String {
        let exe = std::env::current_exe()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "blazeviewer.exe".to_string());
        format!("Software\\Classes\\Applications\\{exe}")
    }
    /// Video containers the library lists (task #79) → the `BlazeViewer.Video` ProgId.
    /// Open-With candidacy only, never the default (ADR-018) — Blaze Viewer must not
    /// steal video files from the user's actual video player. Mirrors the one
    /// cross-platform recognition list (`blaze_app_core::video::VideoContainer`).
    const VIDEO_EXTS: &[&str] = &[
        ".mp4", ".m4v", ".mov", ".qt", ".mkv", ".webm", ".avi", ".wmv", ".asf", ".mpg", ".mpeg",
        ".mts", ".m2ts", ".3gp", ".3g2", ".f4v", ".flv", ".rm", ".rmvb",
    ];
    /// Audio files (task #179) → the `<APP_IDENT>.Audio` ProgId. Open-With candidacy only, never
    /// the default, as for videos. Mirrors `blaze_app_core::audio`'s list, the usual tracker
    /// modules (task #294), and karaoke graphics (`.cdg`, `.mcg`, task #418), played with the
    /// song beside them.
    const AUDIO_EXTS: &[&str] = &[
        ".mp3", ".mp2", ".mpa", ".m4a", ".m4b", ".m4r", ".aac", ".adts", ".ogg", ".oga", ".opus",
        ".spx", ".flac", ".wav", ".wave", ".w64", ".rf64", ".bwf", ".aif", ".aiff", ".aifc",
        ".caf", ".au", ".snd", ".voc", ".ape", ".mpc", ".mp+", ".wv", ".tta", ".tak", ".shn",
        ".dsf", ".dff", ".wma", ".mka", ".weba", ".ac3", ".eac3", ".ec3", ".dts", ".dtshd", ".thd",
        ".mlp", ".amr", ".awb", ".gsm", ".mod", ".xm", ".it", ".s3m", ".mptm", ".mo3", ".cdg",
        ".mcg", ".ra",
    ];
    /// 3D models (task #151) → the `<APP_IDENT>.Model` ProgId. Open-With candidacy only,
    /// never the default (owner decision D5, 2026-11-23): a slicer owns `.3mf`, a CAD tool
    /// owns `.stl`. Mirrors `blaze_mesh::ModelFormat`, plus OpenSCAD designs (task #171), which
    /// OpenSCAD itself owns. Registered whether or not OpenSCAD is installed: without it, a
    /// design opened this way says "OpenSCAD isn't installed" rather than failing silently.
    const MODEL_EXTS: &[&str] = &[".stl", ".obj", ".3mf", ".step", ".stp", ".scad"];
    /// 2D CAD drawings (task #169) → the `<APP_IDENT>.Drawing` ProgId. Open-With candidacy
    /// only, never the default, as for models: a CAD tool owns `.dxf` and `.dwg`.
    const DRAWING_EXTS: &[&str] = &[".dxf", ".dwg"];
    /// Brother P-touch labels → the `<APP_IDENT>.Label` ProgId. Open-With candidacy only: P-touch Editor owns `.lbx`.
    const LABEL_EXTS: &[&str] = &[".lbx"];
    /// The old Macs' pictures (task #457) → the `<APP_IDENT>.Pict` ProgId. Open-With candidacy only, never the default, as
    /// for everything but the usual images. Windows has nothing of its own for them, so most PCs have no program for these
    /// files at all. Not in [`IMAGE_EXTS`], which mirrors the installer's list.
    const PICT_EXTS: &[&str] = &[".pict", ".pct"];

    /// An owned `HKEY` that always closes (registry handles leak silently otherwise).
    struct Key(HKEY);
    impl Drop for Key {
        fn drop(&mut self) {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    /// UTF-16 (NUL-terminated) bytes of `s`, as the `REG_SZ` byte payload.
    fn utf16_bytes(s: &str) -> Vec<u8> {
        s.encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(|c| c.to_le_bytes())
            .collect()
    }

    fn set_string(key: HKEY, name: PCWSTR, value: &str) -> windows::core::Result<()> {
        unsafe { RegSetValueExW(key, name, None, REG_SZ, Some(&utf16_bytes(value))).ok() }
    }

    fn create_key(root: HKEY, path: PCWSTR) -> windows::core::Result<Key> {
        let mut key = HKEY::default();
        unsafe {
            RegCreateKeyExW(
                root,
                path,
                None,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut key,
                None,
            )
            .ok()?;
        }
        Ok(Key(key))
    }

    /// Whether the MSI's machine-wide registration is present (an HKLM
    /// `RegisteredApplications` value named [`APP_IDENT`]).
    pub fn machine_registered() -> bool {
        let name = wide(APP_IDENT);
        unsafe {
            let mut key = HKEY::default();
            if RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                w!("SOFTWARE\\RegisteredApplications"),
                None,
                KEY_QUERY_VALUE,
                &mut key,
            )
            .is_err()
            {
                return false;
            }
            let key = Key(key);
            RegQueryValueExW(key.0, PCWSTR(name.as_ptr()), None, None, None, None).is_ok()
        }
    }

    /// Write the per-user (HKCU) registration: a `Capabilities` key naming the app +
    /// its file associations, and the `RegisteredApplications` pointer to it.
    /// Idempotent — re-running just rewrites the same values.
    pub fn ensure_user_registration() -> windows::core::Result<()> {
        let caps_path = capabilities_key();
        let caps = create_key_str(HKEY_CURRENT_USER, &caps_path)?;
        // `ApplicationName` is *displayed* on the Default-apps page, so it takes the
        // display name; the registration key below takes the identifier. They diverge
        // under task #101 ("Blaze Viewer" vs "BlazeViewer").
        set_string(caps.0, w!("ApplicationName"), APP_NAME)?;
        set_string(
            caps.0,
            w!("ApplicationDescription"),
            blaze_app_core::TAGLINE,
        )?;

        let assoc = create_key_str(HKEY_CURRENT_USER, &format!("{caps_path}\\FileAssociations"))?;
        for (exts, progid, _, _) in progids() {
            for ext in exts {
                let name: Vec<u16> = ext.encode_utf16().chain(std::iter::once(0)).collect();
                set_string(assoc.0, PCWSTR(name.as_ptr()), &progid)?;
            }
        }
        withdraw_supported_only(CLASSES, &format!("{caps_path}\\FileAssociations"));

        let registered = create_key(HKEY_CURRENT_USER, w!("SOFTWARE\\RegisteredApplications"))?;
        let name = wide(APP_IDENT);
        set_string(registered.0, PCWSTR(name.as_ptr()), &caps_path)
    }

    /// UTF-16 (NUL-terminated) buffer for a runtime-built key path or value name.
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// `create_key` for a runtime-built (`format!`) path. The wide buffer only has to
    /// outlive the `RegCreateKeyExW` call (which copies the path), so binding it here is
    /// safe — the returned `Key` owns the opened handle.
    fn create_key_str(root: HKEY, path: &str) -> windows::core::Result<Key> {
        create_key(root, PCWSTR(wide(path).as_ptr()))
    }

    /// Set a key's **default** (unnamed) value — the ProgId label, icon, and command.
    fn set_default(key: HKEY, value: &str) -> windows::core::Result<()> {
        set_string(key, PCWSTR::null(), value)
    }

    /// Where this user's file types are, below `HKEY_CURRENT_USER`.
    const CLASSES: &str = "Software\\Classes";

    /// Take Blaze out of the programs of every type in [`SUPPORTED_ONLY_EXTS`]. Up to 0.11.2 it was
    /// one of .7z's, and registering only writes: after an update the old entry stayed, a
    /// double-click went on asking, and uninstalling left the entry behind for good (Armin,
    /// 2027-01-01). `classes` is where the file types are, `associations` the list behind the
    /// Default apps page. Other programs' entries stay, and so does the choice of whoever set Blaze for .7z
    /// on purpose: that names the archive ProgId, which stays registered.
    fn withdraw_supported_only(classes: &str, associations: &str) {
        for ext in SUPPORTED_ONLY_EXTS {
            let open_with = format!("{classes}\\{ext}\\OpenWithProgids");
            for (_, progid, _, _) in progids() {
                delete_value(HKEY_CURRENT_USER, &open_with, &progid);
            }
            delete_if_empty(HKEY_CURRENT_USER, &open_with);
            delete_if_empty(HKEY_CURRENT_USER, &format!("{classes}\\{ext}"));
            delete_value(HKEY_CURRENT_USER, associations, ext);
        }
    }

    /// Write the full per-user (HKCU) shell integration: ProgIds + open command + icon,
    /// per-extension `OpenWithProgids`, the folder verb, and the Default-apps
    /// registration. Mirrors `wix/main.wxs` under `HKCU\Software\Classes`, pointing the
    /// commands at the running exe (Velopack's stable `…\current\blazeviewer.exe`).
    /// Idempotent — re-running just rewrites the same values.
    pub fn register_shell_integration() -> windows::core::Result<()> {
        let exe = std::env::current_exe()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let icon = format!("\"{exe}\",0");
        let open_cmd = format!("\"{exe}\" \"%1\"");
        let folder_cmd = format!("\"{exe}\" \"%V\"");

        // ── ProgIds: label + FriendlyTypeName + DefaultIcon + shell\open\command.
        // See `progids()` for the `multi_player` rationale.
        for (_, progid, label, multi_player) in progids() {
            let base = format!("Software\\Classes\\{progid}");
            let k = create_key_str(HKEY_CURRENT_USER, &base)?;
            set_default(k.0, &label)?;
            set_string(k.0, w!("FriendlyTypeName"), &label)?;
            set_default(
                create_key_str(HKEY_CURRENT_USER, &format!("{base}\\DefaultIcon"))?.0,
                &icon,
            )?;
            let open = create_key_str(HKEY_CURRENT_USER, &format!("{base}\\shell\\open"))?;
            if multi_player {
                set_string(open.0, w!("MultiSelectModel"), "Player")?;
            }
            set_default(
                create_key_str(HKEY_CURRENT_USER, &format!("{base}\\shell\\open\\command"))?.0,
                &open_cmd,
            )?;
        }

        // ── Candidate "Open with" associations (never the default; ADR-018): list the
        // ProgId under each extension's OpenWithProgids (value name = ProgId, empty data).
        for (exts, progid, _, _) in progids() {
            for ext in exts {
                let k = create_key_str(
                    HKEY_CURRENT_USER,
                    &format!("Software\\Classes\\{ext}\\OpenWithProgids"),
                )?;
                let name = wide(&progid);
                set_string(k.0, PCWSTR(name.as_ptr()), "")?;
            }
        }

        // ── Offered under Open with by the program's own list only (task #426).
        let app = application_key();
        let k = create_key_str(HKEY_CURRENT_USER, &app)?;
        set_string(k.0, w!("FriendlyAppName"), APP_NAME)?;
        set_default(
            create_key_str(HKEY_CURRENT_USER, &format!("{app}\\shell\\open\\command"))?.0,
            &open_cmd,
        )?;
        // What an older Blaze offered and this one doesn't goes.
        delete_tree(HKEY_CURRENT_USER, &format!("{app}\\SupportedTypes"));
        let types = create_key_str(HKEY_CURRENT_USER, &format!("{app}\\SupportedTypes"))?;
        for ext in supported_only() {
            let name = wide(&ext);
            set_string(types.0, PCWSTR(name.as_ptr()), "")?;
        }

        // ── Folder right-click verb ("Open with <app>" → browse recursively). %V is
        // the folder path; also on the folder background (right-click empty space).
        let verb_label = format!("Open with {APP_NAME}");
        for base in folder_verb_keys() {
            let k = create_key_str(HKEY_CURRENT_USER, &base)?;
            set_default(k.0, &verb_label)?;
            set_string(k.0, w!("Icon"), &icon)?;
            set_default(
                create_key_str(HKEY_CURRENT_USER, &format!("{base}\\command"))?.0,
                &folder_cmd,
            )?;
        }

        // ── Capabilities + RegisteredApplications → our own Default-apps page.
        ensure_user_registration()
    }

    /// Delete a key and all its subkeys (best-effort; a missing key is fine).
    fn delete_tree(root: HKEY, path: &str) {
        unsafe {
            let _ = RegDeleteTreeW(root, PCWSTR(wide(path).as_ptr()));
        }
    }

    /// Delete a single named value from a subkey (best-effort).
    fn delete_value(root: HKEY, subkey: &str, name: &str) {
        let subkey = wide(subkey);
        let name = wide(name);
        unsafe {
            let _ = RegDeleteKeyValueW(root, PCWSTR(subkey.as_ptr()), PCWSTR(name.as_ptr()));
        }
    }

    /// Delete `path` only if it holds nothing at all: no values (the default included) and no
    /// subkeys. What registering created for an extension nobody else knew (an
    /// `OpenWithProgids` holding only our value, and the extension key above it) goes with us;
    /// a key another app also uses stays.
    fn delete_if_empty(root: HKEY, path: &str) {
        let wpath = wide(path);
        unsafe {
            let mut key = HKEY::default();
            if RegOpenKeyExW(
                root,
                PCWSTR(wpath.as_ptr()),
                None,
                KEY_QUERY_VALUE,
                &mut key,
            )
            .is_err()
            {
                return;
            }
            let (mut subkeys, mut values) = (0u32, 0u32);
            let ok = RegQueryInfoKeyW(
                key,
                None,
                None,
                None,
                Some(&mut subkeys),
                None,
                None,
                Some(&mut values),
                None,
                None,
                None,
                None,
            )
            .is_ok();
            let _ = RegCloseKey(key);
            if ok && subkeys == 0 && values == 0 {
                let _ = RegDeleteKeyW(root, PCWSTR(wpath.as_ptr()));
            }
        }
    }

    /// Reverse of [`register_shell_integration`]: drop the ProgIds, folder verb, and
    /// Capabilities tree, and pull our ProgId out of each extension's `OpenWithProgids`
    /// and out of `RegisteredApplications` — leaving other apps' entries in those shared
    /// keys untouched.
    pub fn unregister_shell_integration() {
        for (exts, progid, _, _) in progids() {
            delete_tree(HKEY_CURRENT_USER, &format!("Software\\Classes\\{progid}"));
            for ext in exts {
                let open_with = format!("Software\\Classes\\{ext}\\OpenWithProgids");
                delete_value(HKEY_CURRENT_USER, &open_with, &progid);
                // Keys registering created for this extension go too, once nothing is left.
                delete_if_empty(HKEY_CURRENT_USER, &open_with);
                delete_if_empty(HKEY_CURRENT_USER, &format!("Software\\Classes\\{ext}"));
            }
        }
        withdraw_supported_only(
            CLASSES,
            &format!("{}\\FileAssociations", capabilities_key()),
        );
        for base in folder_verb_keys() {
            delete_tree(HKEY_CURRENT_USER, &base);
        }
        // The program's own key: once it's gone, nothing it says can be opened.
        delete_tree(HKEY_CURRENT_USER, &application_key());
        delete_tree(HKEY_CURRENT_USER, &format!("Software\\{APP_IDENT}"));
        delete_value(
            HKEY_CURRENT_USER,
            "Software\\RegisteredApplications",
            APP_IDENT,
        );
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Register and unregister must cover the *same* ProgIds. They walk one list now,
        /// so this mostly guards the invariant against someone re-introducing a literal:
        /// a ProgId written but never deleted orphans in HKCU forever (task #101).
        #[test]
        fn progids_derive_from_the_app_ident() {
            for (_, progid, label, _) in progids() {
                assert!(
                    progid.starts_with(APP_IDENT),
                    "ProgId {progid} must derive from APP_IDENT ({APP_IDENT})"
                );
                assert!(
                    !progid.contains(' '),
                    "ProgId {progid} must not contain a space"
                );
                assert!(
                    label.starts_with(APP_NAME),
                    "label {label} must derive from APP_NAME ({APP_NAME})"
                );
            }
        }

        /// Every extension we advertise must be covered exactly once — a duplicate would
        /// make the later ProgId silently win the `OpenWithProgids` write.
        #[test]
        fn pdf_is_a_separate_open_with_candidate_and_picker_type() {
            assert!(crate::IMAGE_FILTER_EXTS.contains(&"pdf"));
            assert!(progids()
                .iter()
                .any(|(exts, progid, _, _)| exts.contains(&".pdf")
                    && progid == &format!("{APP_IDENT}.PDF")));
        }

        /// The old Macs' pictures are offered under Open with and in the Open dialog, by a ProgId of their own, and no ending
        /// is claimed by two of our ProgIds: the later one would win without a word.
        #[test]
        fn pict_is_an_open_with_candidate_and_a_picker_type() {
            for ext in ["pict", "pct"] {
                assert!(crate::IMAGE_FILTER_EXTS.contains(&ext), "{ext}");
                let dotted = format!(".{ext}");
                let ours: Vec<_> = progids()
                    .into_iter()
                    .filter(|(exts, ..)| exts.contains(&dotted.as_str()))
                    .map(|(_, progid, ..)| progid)
                    .collect();
                assert_eq!(ours, [format!("{APP_IDENT}.Pict")], "{ext}");
            }
            let mut seen = BTreeSet::new();
            for (exts, progid, ..) in progids() {
                for ext in exts {
                    assert!(
                        seen.insert(*ext),
                        "{ext} is claimed twice, the second time by {progid}"
                    );
                }
            }
        }

        /// Windows offers Blaze for the same films as its own Open dialog, without the parts of a disc.
        #[test]
        fn windows_offers_blaze_for_every_film_it_plays() {
            let films = crate::VIDEO_FILTER_EXTS.iter().map(|ext| format!(".{ext}"));
            let films: BTreeSet<_> = films.filter(|e| e != ".bdmv" && e != ".ifo").collect();
            let ours = VIDEO_EXTS.iter().map(|ext| ext.to_string());
            assert_eq!(ours.collect::<BTreeSet<_>>(), films);
        }

        /// 0.11.2 made Blaze one of .7z's programs. An update has to take that back, in the file type
        /// and in the list for the Default apps page, and leave what belongs to others.
        #[test]
        fn what_an_older_blaze_said_about_7z_is_taken_back() {
            struct Scratch(String);
            impl Drop for Scratch {
                fn drop(&mut self) {
                    delete_tree(HKEY_CURRENT_USER, &self.0);
                    delete_if_empty(HKEY_CURRENT_USER, &self.0);
                }
            }
            let scratch = Scratch(format!("Software\\{APP_IDENT}-test-{}", std::process::id()));
            let (classes, list) = (
                format!("{}\\Classes", scratch.0),
                format!("{}\\List", scratch.0),
            );
            let put = |key: &str, name: &str, value: &str| {
                let key = create_key_str(HKEY_CURRENT_USER, key).expect("a scratch key");
                let name = wide(name);
                set_string(key.0, PCWSTR(name.as_ptr()), value).expect("a scratch value");
            };
            // The value's name, or the key itself when there is none.
            let there = |path: &str, name: Option<&str>| unsafe {
                let mut key = HKEY::default();
                let path = wide(path);
                let found = RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(path.as_ptr()),
                    None,
                    KEY_QUERY_VALUE,
                    &mut key,
                );
                if found.is_err() {
                    return false;
                }
                let key = Key(key);
                name.is_none_or(|name| {
                    let name = wide(name);
                    RegQueryValueExW(key.0, PCWSTR(name.as_ptr()), None, None, None, None).is_ok()
                })
            };
            let ours = format!("{APP_IDENT}.Archive");
            let of = |ext: &str| format!("{classes}\\{ext}\\OpenWithProgids");
            for ext in [".7z", ".iso", ".zip"] {
                put(&of(ext), &ours, "");
                put(&list, ext, &ours);
            }
            put(&of(".7z"), "Another.Program", "");

            withdraw_supported_only(&classes, &list);

            assert!(
                !there(&of(".7z"), Some(&ours)),
                "still one of .7z's programs"
            );
            assert!(
                there(&of(".7z"), Some("Another.Program")),
                "another program's entry is gone"
            );
            assert!(
                !there(&format!("{classes}\\.iso"), None),
                "an empty key stays behind"
            );
            assert!(!there(&list, Some(".7z")), "still on the Default apps page");
            assert!(
                there(&of(".zip"), Some(&ours)) && there(&list, Some(".zip")),
                ".zip has to stay"
            );
        }

        /// Rowan, 2026-12-31: karaoke graphics with the audio. A .7z and a disc image only by
        /// the program's own list, as Windows asks instead of opening one on a double-click when
        /// Blaze is one of its programs (task #426), and `.bin` nowhere, as it can be anything.
        #[test]
        fn karaoke_is_offered_and_7z_and_disc_images_only_by_the_programs_list() {
            let of = |ext: &str| {
                progids()
                    .into_iter()
                    .find(|(exts, _, _, _)| exts.contains(&ext))
                    .map(|(_, progid, _, _)| progid)
            };
            assert_eq!(of(".cdg"), Some(format!("{APP_IDENT}.Audio")));
            assert_eq!(of(".mcg"), Some(format!("{APP_IDENT}.Audio")));
            assert_eq!(of(".iso"), None);
            assert_eq!(of(".7z"), None);
            let listed = supported_only();
            assert!(listed.contains(".7z") && listed.contains(".iso"));
            // The old Macs' archives, which the core opens by these endings.
            for ext in [".sit", ".sea", ".hqx"] {
                assert!(listed.contains(ext), "{ext} isn't offered");
                let kind = blaze_source::archive_kind(std::path::Path::new(&format!("a{ext}")));
                assert_eq!(kind, Some(blaze_source::ArchiveKind::StuffIt), "{ext}");
            }
            assert!(listed.iter().all(|e| of(e).is_none()));
            assert_eq!(of(".bin"), None);
            // Every audio type the core knows by its name is offered (the tracker modules are
            // the usual ones only, task #294).
            for ext in ["mp3", "flac", "cdg", "mcg", "gsm"] {
                assert!(
                    blaze_app_core::audio::AudioContainer::from_extension(ext).is_some(),
                    "{ext} isn't audio in the core"
                );
                assert!(of(&format!(".{ext}")).is_some(), ".{ext} isn't offered");
            }
        }

        /// JD, 2027-01-01: Blaze is among the programs for a text, and never the one that opens it.
        #[test]
        fn texts_are_offered_only_by_the_programs_list() {
            let listed = supported_only();
            for ext in [
                ".txt", ".md", ".json", ".rs", ".log", ".html", ".py", ".nfo", ".diz",
            ] {
                assert!(listed.contains(ext), "{ext} isn't offered");
                let claimed = progids().iter().any(|(exts, ..)| exts.contains(&ext));
                assert!(!claimed, "{ext} is one of its type's programs");
            }
            // Windows does something else with these: it runs, merges, installs or mounts them.
            for ext in [
                ".bat", ".cmd", ".js", ".vbs", ".ps1", ".reg", ".inf", ".crt", ".vhd",
            ] {
                assert!(!listed.contains(ext), "{ext} is offered");
            }
            for ext in &listed {
                assert!(ext.starts_with('.') && !ext.contains(['\\', ' ']), "{ext}");
            }
        }

        /// Windows unloads what it answers with when the last thread with COM ends it. Without COM of its own this ends the whole
        /// test program (0xc0000005), and it once did so by chance, one time in five.
        #[test]
        fn another_thread_may_end_com_while_windows_is_asked() {
            use std::sync::atomic::{AtomicBool, Ordering};
            use windows::Win32::System::Com::{
                CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED,
            };
            let asked = AtomicBool::new(false);
            std::thread::scope(|s| {
                s.spawn(|| {
                    while !asked.load(Ordering::Relaxed) {
                        // SAFETY: begun and ended on this thread, as sound and speech do.
                        unsafe {
                            if CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() {
                                std::thread::yield_now();
                                CoUninitialize();
                            }
                        }
                    }
                });
                let askers = [0, 1].map(|_| s.spawn(supported_only));
                let said = askers.map(|t| t.join().unwrap());
                asked.store(true, Ordering::Relaxed);
                assert_eq!(said[0], said[1]);
            });
        }

        #[test]
        fn extensions_are_not_claimed_twice() {
            let mut seen = std::collections::BTreeSet::new();
            for (exts, progid, _, _) in progids() {
                for ext in exts {
                    assert!(
                        seen.insert(*ext),
                        "{ext} is claimed by more than one ProgId (last: {progid})"
                    );
                    assert!(ext.starts_with('.'), "{ext} should start with a dot");
                }
            }
        }
    }
}
