//! Native file and folder pickers. Windows uses the Common Item Dialog
//! directly so both Open and Save can opt out of Recent Items. Linux uses GTK.

use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long the window may wait to hear whether the folder a dialog begins in is there, as the core waits (`is_there`).
const LONG_ENOUGH: Duration = Duration::from_secs(1);

/// The folder a dialog begins in: the one wanted when it answers within a second, otherwise the usual safe one
/// (Pictures, then home). Never none: without a folder Windows opens at the place it remembers, which can show somebody's
/// last folder in spite of a pinned one. The dialog's own look at the folder can't wait for a share that's gone either,
/// as nothing draws while it does (task #403).
fn start_that_answers(wanted: Option<&Path>) -> PathBuf {
    let answers = |dir: &Path| folder_answers(dir, LONG_ENOUGH);
    match wanted.filter(|dir| !dir.as_os_str().is_empty() && answers(dir)) {
        Some(dir) => dir.to_path_buf(),
        None => blaze_app_core::engine::default_picker_dir(answers),
    }
}

/// Whether this is a folder, asked on a thread of its own and waited for no longer than `most`. The disk this computer
/// started from is asked at once, as the core asks it.
fn folder_answers(dir: &Path, most: Duration) -> bool {
    use blaze_app_core::readers::Place;
    if Place::of(dir) == Place::Here {
        return dir.is_dir();
    }
    let (tell, answer) = std::sync::mpsc::channel();
    let dir = dir.to_path_buf();
    let asked = std::thread::Builder::new()
        .name("start folder".into())
        .spawn(move || {
            let _ = tell.send(dir.is_dir());
        });
    asked.is_ok() && answer.recv_timeout(most).unwrap_or(false)
}

pub fn pick_folder(start: Option<&Path>) -> Option<PathBuf> {
    let start = start_that_answers(start);
    #[cfg(windows)]
    return native_open(&start, None)?.pop();
    #[cfg(not(windows))]
    behind::nothing_from(|| rfd::FileDialog::new().set_directory(&start).pick_folder())
}

pub fn pick_files(start: &Path, extensions: &[&str]) -> Option<Vec<PathBuf>> {
    let start = start_that_answers(Some(start));
    #[cfg(windows)]
    return native_open(&start, Some(extensions));
    #[cfg(not(windows))]
    behind::nothing_from(|| {
        rfd::FileDialog::new()
            .add_filter(
                "Images, videos & archives",
                &extensions.iter().map(|e| any_case(e)).collect::<Vec<_>>(),
            )
            .add_filter("All files", &["*"])
            .set_directory(&start)
            .pick_files()
    })
}

/// What was clicked or typed behind a dialog. Blaze's own loop stands still meanwhile, so all of it came at once when the dialog was closed: a click on the toolbar's Trash
/// button there took the photo (Armin on Windows and Rowan on Linux, 2026-12-31). On Windows the dialog's owner takes no clicks. Here they're thrown away, up to the second turn
/// of the loop, as the first one may have begun before the dialog.
#[cfg(not(windows))]
pub mod behind {
    use std::sync::atomic::{AtomicU8, Ordering};
    use winit::event::{ElementState, WindowEvent};

    static TURNS: AtomicU8 = AtomicU8::new(0);

    pub(super) fn nothing_from<T>(dialog: impl FnOnce() -> T) -> T {
        let answer = dialog();
        TURNS.store(2, Ordering::Relaxed);
        answer
    }

    /// The loop has nothing more to hand out for now.
    pub fn turn() {
        let left = TURNS.load(Ordering::Relaxed);
        TURNS.store(left.saturating_sub(1), Ordering::Relaxed);
    }

    /// Whether this event came while a dialog was up. A key or button that's let go always counts.
    pub fn is_from(event: &WindowEvent) -> bool {
        TURNS.load(Ordering::Relaxed) > 0
            && match event {
                WindowEvent::KeyboardInput { event, .. } => event.state == ElementState::Pressed,
                event => crate::waits::waits_for(event) != crate::waits::Then::AsEver,
            }
    }

    #[cfg(test)]
    #[test]
    fn a_click_behind_a_dialog_counts_for_nothing() {
        use winit::event::{DeviceId, MouseButton};
        let click = |state| WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state,
            button: MouseButton::Left,
        };
        let (down, up) = (click(ElementState::Pressed), click(ElementState::Released));
        assert!(!is_from(&down));
        assert_eq!(nothing_from(|| 7), 7);
        assert!(is_from(&down) && !is_from(&up));
        turn();
        assert!(is_from(&down), "the turn that the dialog was in");
        turn();
        assert!(!is_from(&down));
        turn();
        assert!(!is_from(&down));
    }
}

/// GTK compares names exactly, and most cameras write `.JPG`: `jpg` becomes `[jJ][pP][gG]`.
#[cfg(not(windows))]
fn any_case(extension: &str) -> String {
    let letter = |c: char| match c.is_ascii_alphabetic() {
        true => format!("[{}{}]", c.to_ascii_lowercase(), c.to_ascii_uppercase()),
        false => c.to_string(),
    };
    extension.chars().map(letter).collect()
}

#[cfg(all(test, not(windows)))]
#[test]
fn the_open_dialog_matches_extensions_in_any_case() {
    assert_eq!(any_case("jpg"), "[jJ][pP][gG]");
    assert_eq!(any_case("3mf"), "3[mM][fF]");
}

#[cfg(windows)]
fn open_options(
    defaults: windows::Win32::UI::Shell::FILEOPENDIALOGOPTIONS,
    folder: bool,
) -> windows::Win32::UI::Shell::FILEOPENDIALOGOPTIONS {
    use windows::Win32::UI::Shell::{
        FOS_ALLOWMULTISELECT, FOS_DONTADDTORECENT, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR,
        FOS_PICKFOLDERS,
    };
    defaults
        | FOS_DONTADDTORECENT
        | FOS_FORCEFILESYSTEM
        | FOS_NOCHANGEDIR
        | if folder {
            FOS_PICKFOLDERS
        } else {
            FOS_ALLOWMULTISELECT
        }
}

/// None for extensions selects a single directory. Keep the picker in its
/// own client scope and opt out of Recent Items before showing it.
#[cfg(windows)]
fn native_open(start: &Path, extensions: Option<&[&str]>) -> Option<Vec<PathBuf>> {
    use windows::core::{w, GUID, HSTRING, PCWSTR};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
    };
    const PICKER_ID: GUID = GUID::from_u128(0x16522855_e6bc_48bc_ab4d_aeaa9ba4eba7);

    // SAFETY: modal COM calls on the UI thread. Keep filter strings alive
    // through Show, release the interfaces before balancing COM initialization.
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let result = (|| {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            dialog.SetClientGuid(&PICKER_ID).ok()?;
            dialog
                .SetOptions(open_options(
                    dialog.GetOptions().ok()?,
                    extensions.is_none(),
                ))
                .ok()?;
            let patterns;
            if let Some(exts) = extensions {
                patterns = HSTRING::from(format!("*.{}", exts.join(";*.")));
                dialog
                    .SetFileTypes(&[
                        COMDLG_FILTERSPEC {
                            pszName: w!("Images, videos & archives"),
                            pszSpec: PCWSTR(patterns.as_ptr()),
                        },
                        COMDLG_FILTERSPEC {
                            pszName: w!("All files"),
                            pszSpec: w!("*.*"),
                        },
                    ])
                    .ok()?;
            }
            if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(
                &HSTRING::from(start.as_os_str()),
                None,
            ) {
                let _ = dialog.SetFolder(&item);
            }
            let owner = crate::system_dialog::owner();
            let shown = {
                let _up = crate::system_dialog::up(owner);
                dialog.Show(owner)
            };
            // Best effort on both accept and cancel. Windows 11 can return
            // E_FAIL even for a fresh client. Do not rely on this call to
            // suppress history or discard an otherwise valid selection.
            let _ = dialog.ClearClientData();
            shown.ok()?;
            let items = dialog.GetResults().ok()?;
            let mut paths = Vec::new();
            for i in 0..items.GetCount().ok()? {
                let raw = items
                    .GetItemAt(i)
                    .ok()?
                    .GetDisplayName(SIGDN_FILESYSPATH)
                    .ok()?;
                use std::os::windows::ffi::OsStringExt;
                let path = std::ffi::OsString::from_wide(raw.as_wide());
                CoTaskMemFree(Some(raw.0.cast()));
                paths.push(PathBuf::from(path));
            }
            Some(paths)
        })();
        if init.is_ok() {
            CoUninitialize();
        }
        result
    }
}

/// The dialog's filter name and title for a format's extension (`FormatChoice::extension`).
fn kind_of(extension: &str) -> (&'static str, &'static str) {
    match extension {
        "jpg" => ("JPEG image", "Export as JPEG"),
        "webp" => ("WebP image", "Export as WebP"),
        "avif" => ("AVIF image", "Export as AVIF"),
        "jxl" => ("JPEG XL image", "Export as JPEG XL"),
        "heic" => ("HEIC image", "Export as HEIC"),
        "tif" => ("TIFF image", "Export as TIFF"),
        _ => ("PNG image", "Export as PNG"),
    }
}

/// Run the save dialog for `extension`'s file type. `None` = cancelled (or the dialog
/// couldn't be shown).
#[cfg(windows)]
pub fn save_export(
    owner: Option<isize>,
    start_dir: &Path,
    suggested_name: &str,
    extension: &str,
) -> Option<PathBuf> {
    use windows::core::{w, HSTRING};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FileSaveDialog, IFileSaveDialog, IShellItem, SHCreateItemFromParsingName,
        FOS_DONTADDTORECENT, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_OVERWRITEPROMPT,
        FOS_STRICTFILETYPES, SIGDN_FILESYSPATH,
    };

    let start_dir = &start_that_answers(Some(start_dir));
    // SAFETY: standard COM usage on the UI thread; every interface is released by its
    // wrapper's Drop, the returned PWSTR is freed with CoTaskMemFree, and COM is balanced.
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let result = (|| -> Option<PathBuf> {
            let dialog: IFileSaveDialog =
                CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let options = dialog.GetOptions().ok()?;
            dialog
                .SetOptions(
                    options
                        | FOS_OVERWRITEPROMPT
                        | FOS_STRICTFILETYPES
                        | FOS_FORCEFILESYSTEM
                        | FOS_NOCHANGEDIR
                        | FOS_DONTADDTORECENT,
                )
                .ok()?;
            let (kind, title) = kind_of(extension);
            let (kind, spec) = (HSTRING::from(kind), HSTRING::from(format!("*.{extension}")));
            let filters = [COMDLG_FILTERSPEC {
                pszName: windows::core::PCWSTR(kind.as_ptr()),
                pszSpec: windows::core::PCWSTR(spec.as_ptr()),
            }];
            dialog.SetFileTypes(&filters).ok()?;
            dialog.SetDefaultExtension(&HSTRING::from(extension)).ok()?;
            let _ = dialog.SetTitle(&HSTRING::from(title));
            let _ = dialog.SetOkButtonLabel(w!("Export"));
            let _ = dialog.SetFileName(&HSTRING::from(suggested_name));
            if let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(
                &HSTRING::from(start_dir.as_os_str()),
                None,
            ) {
                let _ = dialog.SetFolder(&folder);
            }
            let owner = owner.map(|h| HWND(h as *mut core::ffi::c_void));
            {
                let _up = crate::system_dialog::up(owner);
                dialog.Show(owner).ok()?; // Err = cancelled
            }
            let item = dialog.GetResult().ok()?;
            let raw = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path = raw.to_string().ok();
            CoTaskMemFree(Some(raw.0 as *const core::ffi::c_void));
            path.map(PathBuf::from)
        })();
        if init.is_ok() {
            CoUninitialize();
        }
        result
    }
}

/// Run the save dialog. `None` = cancelled.
#[cfg(not(windows))]
pub fn save_export(
    _owner: Option<isize>,
    start_dir: &Path,
    suggested_name: &str,
    extension: &str,
) -> Option<PathBuf> {
    let (kind, title) = kind_of(extension);
    let start = start_that_answers(Some(start_dir));
    behind::nothing_from(|| {
        rfd::FileDialog::new()
            .set_title(title)
            .set_directory(start)
            .set_file_name(suggested_name)
            .add_filter(kind, &[extension])
            .save_file()
    })
}

#[cfg(all(test, windows))]
#[test]
fn open_dialog_keeps_defaults_and_excludes_files_and_folders_from_recent_items() {
    use windows::Win32::UI::Shell::{
        FOS_ALLOWMULTISELECT, FOS_DONTADDTORECENT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM,
        FOS_NOCHANGEDIR, FOS_PICKFOLDERS,
    };
    for folder in [true, false] {
        let flags = open_options(FOS_FILEMUSTEXIST, folder);
        assert!(flags.contains(
            FOS_DONTADDTORECENT | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR | FOS_FILEMUSTEXIST
        ));
        assert_eq!(flags.contains(FOS_PICKFOLDERS), folder);
        assert_eq!(flags.contains(FOS_ALLOWMULTISELECT), !folder);
    }
}

/// A dialog doesn't wait for a share that's gone to begin there, and doesn't open where Windows remembers either: at the
/// usual folder (#403). An address nobody has stands for the share.
#[cfg(all(test, windows))]
#[test]
fn a_dialog_begins_elsewhere_when_its_folder_does_not_answer() {
    let gone = Path::new(r"\\192.0.2.1\nobody\photos");
    let asked = std::time::Instant::now();
    let start = start_that_answers(Some(gone));
    assert!(asked.elapsed() < LONG_ENOUGH * 3, "{:?}", asked.elapsed());
    assert_ne!(start, gone);
    assert!(!start.as_os_str().is_empty());
    let here = std::env::temp_dir();
    assert_eq!(
        start_that_answers(Some(&here)),
        here,
        "a folder that answers is kept"
    );
}
