//! Native file and folder pickers. Windows uses the Common Item Dialog
//! directly so both Open and Save can opt out of Recent Items. Linux uses GTK.

use std::path::{Path, PathBuf};

pub fn pick_folder(start: Option<&Path>) -> Option<PathBuf> {
    #[cfg(windows)]
    return native_open(start, None)?.pop();
    #[cfg(not(windows))]
    {
        let mut dialog = rfd::FileDialog::new();
        if let Some(dir) = start {
            dialog = dialog.set_directory(dir);
        }
        dialog.pick_folder()
    }
}

pub fn pick_files(start: &Path, extensions: &[&str]) -> Option<Vec<PathBuf>> {
    #[cfg(windows)]
    return native_open(Some(start), Some(extensions));
    #[cfg(not(windows))]
    rfd::FileDialog::new()
        .add_filter(
            "Images, videos & archives",
            &extensions.iter().map(|e| any_case(e)).collect::<Vec<_>>(),
        )
        .add_filter("All files", &["*"])
        .set_directory(start)
        .pick_files()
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
fn native_open(start: Option<&Path>, extensions: Option<&[&str]>) -> Option<Vec<PathBuf>> {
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
            if let Some(dir) = start {
                if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(
                    &HSTRING::from(dir.as_os_str()),
                    None,
                ) {
                    let _ = dialog.SetFolder(&item);
                }
            }
            let shown = dialog.Show(None);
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
            dialog.Show(owner).ok()?; // Err = cancelled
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
    rfd::FileDialog::new()
        .set_title(title)
        .set_directory(start_dir)
        .set_file_name(suggested_name)
        .add_filter(kind, &[extension])
        .save_file()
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
