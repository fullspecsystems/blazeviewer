//! A file Blaze can't show, opened in its usual program (task #411): the host's half of [`blaze_app_core::elsewhere`].
//!
//! Windows says which program a file opens with, and whether opening it starts something, by its ending alone: the file
//! itself isn't touched, so this may be asked on the window's thread. The program is kept by its class (ProgID) when it's
//! asked about, and the file is opened through that class, on a thread of its own: it's the program that was named, even
//! if somebody chooses another one for the ending in between. Blaze itself counts as no program.
//!
//! Linux can't be asked without starting a helper (`xdg-mime`), so nothing is named there, and the question offers only
//! the file manager.

use std::path::{Path, PathBuf};

/// What the system says about a file with this ending.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Usual {
    /// The program, by the name people know. `None`: none is set, it's Blaze, or it can't be told.
    pub program: Option<String>,
    /// The system calls the ending dangerous: opening it starts something.
    pub starts: bool,
    /// The program's class, which the file is opened through.
    pub class: Option<String>,
}

/// What the system says about `path`'s ending. Only the name is looked at.
pub fn usual(path: &Path) -> Usual {
    platform::usual(path)
}

/// Open `path` with the program of `class`, on a thread of its own. A failure goes to stderr, with the reason only.
pub fn open(path: PathBuf, class: String) {
    let started = std::thread::Builder::new()
        .name("open-with".into())
        .spawn(move || platform::open(&path, &class));
    if started.is_err() {
        eprintln!("open-with: no thread to open it on");
    }
}

#[cfg(windows)]
pub use platform::Com;

#[cfg(windows)]
mod platform {
    use super::Usual;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows::core::{w, HSTRING, PCWSTR, PWSTR};
    use windows::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Shell::{
        AssocIsDangerous, AssocQueryStringW, ShellExecuteExW, ASSOCF_INIT_IGNOREUNKNOWN,
        ASSOCF_NOTRUNCATE, ASSOCSTR, ASSOCSTR_EXECUTABLE, ASSOCSTR_FRIENDLYAPPNAME,
        ASSOCSTR_PROGID, SEE_MASK_CLASSNAME, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC,
        SHELLEXECUTEINFOW,
    };

    /// Blaze's own classes (`default_app.rs`).
    const OURS: &str = "BlazeViewer.";

    /// COM for this thread, until it's dropped. What the shell says about an ending comes from libraries that COM has loaded. A thread
    /// without COM of its own borrows that of another one, and when that one ends it, as sound and speech do, Windows unloads
    /// them under the question: 59 of 60 runs of a small program crashed that way, and none with this (Armin, 2027-01-01).
    pub struct Com(bool, std::marker::PhantomData<*const ()>);

    impl Com {
        pub fn start() -> Com {
            Com::of(COINIT_MULTITHREADED)
        }

        /// A thread that has the other kind already, as the window's has, keeps it.
        fn of(kind: COINIT) -> Com {
            // SAFETY: ended by `drop`, on the same thread, as this can't be sent.
            let begun = unsafe { CoInitializeEx(None, kind) };
            Com(begun.is_ok(), std::marker::PhantomData)
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: what `of` has begun.
                unsafe { CoUninitialize() };
            }
        }
    }

    /// One string about the ending, from the registry. `None` when there's none.
    fn ask(what: ASSOCSTR, ending: &HSTRING) -> Option<String> {
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        // SAFETY: the ending ends in a nul, and the buffer's size is given.
        let said = unsafe {
            AssocQueryStringW(
                ASSOCF_NOTRUNCATE | ASSOCF_INIT_IGNOREUNKNOWN,
                what,
                ending,
                PCWSTR::null(),
                Some(PWSTR(buf.as_mut_ptr())),
                &mut len,
            )
        };
        if said.is_err() {
            return None;
        }
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..n])).filter(|s| !s.trim().is_empty())
    }

    pub fn usual(path: &Path) -> Usual {
        let _com = Com::start();
        // Windows leaves out dots and spaces at the end of a name.
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = name.trim_end_matches(['.', ' ']);
        let Some(ending) = Path::new(name).extension() else {
            // No ending: nothing is set for it, and the core decides what that means.
            return Usual::default();
        };
        let ending = HSTRING::from(format!(".{}", ending.to_string_lossy()));
        // SAFETY: an ending, ending in a nul. Only the registry is asked.
        let starts = unsafe { AssocIsDangerous(&ending) }.as_bool();
        let class = ask(ASSOCSTR_PROGID, &ending);
        let ours = class.as_deref().is_some_and(|c| c.starts_with(OURS))
            || ask(ASSOCSTR_EXECUTABLE, &ending).is_some_and(|exe| is_this_program(&exe));
        let program = ask(ASSOCSTR_FRIENDLYAPPNAME, &ending).filter(|_| !ours && class.is_some());
        Usual {
            program,
            starts,
            class: class.filter(|_| !ours),
        }
    }

    fn is_this_program(exe: &str) -> bool {
        std::env::current_exe()
            .is_ok_and(|me| me.as_os_str().to_string_lossy().eq_ignore_ascii_case(exe))
    }

    pub fn open(path: &Path, class: &str) {
        let file: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let class = HSTRING::from(class);
        let _com = Com::of(COINIT_APARTMENTTHREADED);
        // SAFETY: strings that live until the call returns.
        unsafe {
            let mut info = SHELLEXECUTEINFOW {
                cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
                fMask: SEE_MASK_CLASSNAME | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
                lpVerb: w!("open"),
                lpFile: PCWSTR(file.as_ptr()),
                lpClass: PCWSTR(class.as_ptr()),
                nShow: windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL.0,
                ..Default::default()
            };
            if let Err(e) = ShellExecuteExW(&mut info) {
                eprintln!("open-with: Windows didn't open it ({})", e.code());
            }
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::Usual;
    use std::path::Path;

    pub fn usual(_: &Path) -> Usual {
        Usual::default()
    }

    /// Never asked for: with no program named, the question doesn't offer to open it.
    pub fn open(_: &Path, _: &str) {}
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// Windows calls a program dangerous by its ending, and Blaze asks no file for it: this one isn't there.
    #[test]
    fn a_program_starts_something_by_its_ending_alone() {
        let nowhere = Path::new(r"Z:\nowhere\setup.exe");
        assert!(usual(nowhere).starts);
        assert!(!usual(Path::new(r"Z:\nowhere\notes.txt")).starts);
    }

    #[test]
    fn a_name_without_an_ending_names_no_program() {
        assert_eq!(usual(Path::new(r"Z:\nowhere\README")), Usual::default());
    }
}
