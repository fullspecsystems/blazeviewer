//! Folders on other computers (task #432), as Windows and Linux connect to them. Blaze only asks the system for it: who signs in, and with what, stays between it and the
//! person, and Blaze keeps no list of what was connected.
//!
//! Connecting can stand still for most of a minute, so each time it has a thread of its own. Nobody can call it off there. Somebody who has closed our sheet has changed
//! their mind, though, so an answer that comes later leads nowhere ([`Network::sheet_is`]).

use crate::network_sheet::{About, Sheet};
use blaze_app_core::network_place::Refused;
use std::path::PathBuf;
use std::sync::mpsc;

/// What the system said in the end.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    /// The drive it's at now. None: it's connected without a letter, or nobody says where.
    #[cfg_attr(not(windows), allow(dead_code))]
    Connected(Option<PathBuf>),
    Refused(Refused),
    /// Somebody has closed the system's question.
    #[cfg_attr(not(windows), allow(dead_code))]
    Cancelled,
    /// Linux: the file manager has the address, and does the rest.
    #[cfg_attr(windows, allow(dead_code))]
    HandedOver,
}

/// What's being asked of the system now.
pub struct Network {
    /// The last one. An answer to one before it is late.
    asked: u64,
    waits: bool,
    /// Our sheet asked, and not the menu for Windows' own dialog.
    of_sheet: bool,
    answers: mpsc::Receiver<(u64, Answer)>,
    tell: mpsc::Sender<(u64, Answer)>,
}

impl Default for Network {
    fn default() -> Self {
        let (tell, answers) = mpsc::channel();
        Self {
            asked: 0,
            waits: false,
            of_sheet: false,
            answers,
            tell,
        }
    }
}

impl Network {
    /// Ask the system on a thread, and `wake` the app when it has answered. Not while another question is open. `of_sheet`: our sheet waits for it.
    pub fn ask(
        &mut self,
        of_sheet: bool,
        wake: std::sync::Arc<dyn Fn() + Send + Sync>,
        ask: impl FnOnce() -> Answer + Send + 'static,
    ) {
        if self.waits {
            return;
        }
        self.asked += 1;
        self.of_sheet = of_sheet;
        let (number, tell) = (self.asked, self.tell.clone());
        let thread = std::thread::Builder::new().name("network-drive".into());
        let started = thread.spawn(move || {
            // Whoever asked may be gone. Nobody wants to know then.
            _ = tell.send((number, ask()));
            wake();
        });
        self.waits = started.is_ok();
    }

    /// Our sheet is open or not. When it has gone, however that was, nobody waits for its answer any more, and what comes now is late.
    pub fn sheet_is(&mut self, open: bool) {
        self.waits &= open || !self.of_sheet;
    }

    /// The answer, if it has come and somebody still wants it.
    pub fn take(&mut self) -> Option<Answer> {
        while let Ok((number, answer)) = self.answers.try_recv() {
            if self.waits && number == self.asked {
                self.waits = false;
                return Some(answer);
            }
        }
        None
    }
}

/// `photos` of `\\attic\photos`, or the server if that's all there is.
pub fn share_name(at: &str) -> &str {
    let mut parts = at.split(['\\', '/']).filter(|part| !part.is_empty());
    parts.next_back().unwrap_or(at)
}

/// `attic` from `\\attic\photos`, and from a WebDAV server's `\\attic@SSL@8443\photos`, where the port belongs to the name.
pub fn server_name(at: &str) -> &str {
    let mut parts = at.split(['\\', '/']).filter(|part| !part.is_empty());
    let server = parts.next().unwrap_or(at);
    server.split('@').next().unwrap_or(server)
}

/// What a mapped drive is called in the sidebar, connected or not: `photos (P:)`.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn name(at: &str, root: &str) -> String {
    format!("{} ({})", share_name(at), root.trim_end_matches('\\'))
}

/// A drive letter that leads to a folder on another computer.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct Mapped {
    /// `P:\`. Empty: it has no letter.
    pub root: String,
    /// `\\attic\photos`
    pub at: String,
}

#[cfg(windows)]
pub use system::*;

#[cfg(windows)]
mod system {
    use super::{Answer, Mapped};
    use blaze_app_core::network_place::Refused;
    use std::path::PathBuf;
    use windows::core::{HSTRING, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{HANDLE, HWND, NO_ERROR};
    use windows::Win32::NetworkManagement::WNet::*;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

    /// The mapped drives that Windows remembers for this person, connected or not. Its own notes say that: no server is asked. Not for the thread that draws, all the same.
    pub fn remembered() -> Vec<Mapped> {
        let mut all = Vec::new();
        let mut list = HANDLE::default();
        // SAFETY: Windows opens a list, which is closed below.
        let opened = unsafe {
            WNetOpenEnumW(
                RESOURCE_REMEMBERED,
                RESOURCETYPE_DISK,
                WNET_OPEN_ENUM_USAGE::default(),
                None,
                &mut list,
            )
        };
        if opened != NO_ERROR {
            return all;
        }
        // Room for the entry and its texts, which are at most a few hundred characters. Of a `u64`, so that it begins where such a structure may.
        let mut room = vec![0u64; 2048];
        loop {
            let mut count = 1;
            let mut size = (room.len() * 8) as u32;
            // SAFETY: the buffer is as large as it says. One entry at a time.
            let got =
                unsafe { WNetEnumResourceW(list, &mut count, room.as_mut_ptr().cast(), &mut size) };
            if got != NO_ERROR || count == 0 {
                break;
            }
            // SAFETY: Windows has put one entry at the beginning, and its texts are in the same buffer.
            let (letter, at) = unsafe {
                let entry = &*room.as_ptr().cast::<NETRESOURCEW>();
                (text(entry.lpLocalName), text(entry.lpRemoteName))
            };
            // Without a letter it's a share that somebody has signed in to, and no drive.
            if letter.len() == 2 && letter.ends_with(':') && !at.is_empty() {
                let root = format!("{}\\", letter.to_uppercase());
                all.push(Mapped { root, at });
            }
        }
        // SAFETY: the list from above, once.
        unsafe { _ = WNetCloseEnum(list) };
        all
    }

    /// # Safety
    /// Null, or a text with a nul at its end.
    unsafe fn text(text: PWSTR) -> String {
        match text.is_null() {
            true => String::new(),
            false => unsafe { text.to_string() }.unwrap_or_default(),
        }
    }

    /// Where a connected drive leads to. Windows knows it, and asks no server.
    pub fn leads_to(root: &str) -> Option<String> {
        let letter = HSTRING::from(root.trim_end_matches('\\'));
        let mut room = [0u16; 1024];
        let mut size = room.len() as u32;
        // SAFETY: a buffer as large as it says.
        let got = unsafe { WNetGetConnectionW(&letter, Some(PWSTR(room.as_mut_ptr())), &mut size) };
        let end = room.iter().position(|&c| c == 0)?;
        (got == NO_ERROR && end > 0).then(|| String::from_utf16_lossy(&room[..end]))
    }

    /// Windows' own dialog, Map Network Drive: it asks for the letter, the folder and the password, and connects. It's modal for `owner`, the viewer's window.
    pub fn dialog(owner: isize) -> Answer {
        let _com = Com::new();
        let mut drive = NETRESOURCEW {
            dwType: RESOURCETYPE_DISK,
            ..Default::default()
        };
        let mut ask = CONNECTDLGSTRUCTW {
            cbStructure: std::mem::size_of::<CONNECTDLGSTRUCTW>() as u32,
            hwndOwner: HWND(owner as *mut core::ffi::c_void),
            lpConnRes: &mut drive,
            ..Default::default()
        };
        // SAFETY: both structures live until it returns. It runs a loop of its own on this thread.
        let said = unsafe { WNetConnectionDialog1W(&mut ask) };
        match said.0 {
            0 => Answer::Connected(root_of(ask.dwDevNum)),
            said => answer(said, None),
        }
    }

    /// The letter as Windows counts them, from 1. For a share without one it has another number.
    pub(super) fn root_of(number: u32) -> Option<PathBuf> {
        let letter = u8::try_from(number).ok().filter(|n| (1..=26).contains(n))?;
        Some(PathBuf::from(format!(
            "{}:\\",
            char::from(b'A' + letter - 1)
        )))
    }

    /// Bring a remembered drive back. Windows asks for the password if it has to, over `owner`, and has the name from the last time.
    pub fn connect(owner: isize, drive: &Mapped) -> Answer {
        let _com = Com::new();
        let letter = HSTRING::from(drive.root.trim_end_matches('\\'));
        let at = HSTRING::from(&drive.at);
        let user = user_of(&letter).map(HSTRING::from);
        let letter_or_none = match letter.is_empty() {
            true => PWSTR::null(),
            false => PWSTR(letter.as_ptr().cast_mut()),
        };
        let to = NETRESOURCEW {
            dwType: RESOURCETYPE_DISK,
            lpLocalName: letter_or_none,
            lpRemoteName: PWSTR(at.as_ptr().cast_mut()),
            ..Default::default()
        };
        let user = user.as_ref().map_or(PCWSTR::null(), |u| PCWSTR(u.as_ptr()));
        let owner = HWND(owner as *mut core::ffi::c_void);
        // SAFETY: the texts live until it returns, and it only reads them.
        let said = unsafe {
            WNetAddConnection3W(Some(owner), &to, PCWSTR::null(), user, CONNECT_INTERACTIVE)
        };
        let root = (!drive.root.is_empty()).then(|| PathBuf::from(&drive.root));
        answer(said.0, root)
    }

    /// The name somebody signed in with, from Windows' notes on this drive. Only for Windows.
    fn user_of(letter: &HSTRING) -> Option<String> {
        use windows::core::w;
        use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
        let letter = letter.to_string();
        let key = HSTRING::from(format!("Network\\{}", letter.trim_end_matches(':')));
        let mut room = [0u16; 512];
        let mut size = std::mem::size_of_val(&room) as u32;
        // SAFETY: a buffer as large as it says.
        let got = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                &key,
                w!("UserName"),
                RRF_RT_REG_SZ,
                None,
                Some(room.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        let end = room.iter().position(|&c| c == 0)?;
        (got == NO_ERROR && end > 0).then(|| String::from_utf16_lossy(&room[..end]))
    }

    /// What a number of Windows' means. Its dialog has one of its own for Cancel.
    pub(super) fn answer(said: u32, root: Option<PathBuf>) -> Answer {
        // Already connected, as Explorer can have done it meanwhile.
        const ALREADY: u32 = 85;
        match said {
            0 | ALREADY => Answer::Connected(root),
            u32::MAX => Answer::Cancelled,
            _ => Refused::of_windows(said).map_or(Answer::Cancelled, Answer::Refused),
        }
    }

    /// The shell's dialogs want this on their thread.
    struct Com(bool);

    impl Com {
        fn new() -> Self {
            // SAFETY: a thread of our own, and taken back below on the same one.
            Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: as above.
                unsafe { CoUninitialize() };
            }
        }
    }
}

/// Give the address to the file manager, which connects and asks for the password.
#[cfg(not(any(target_os = "macos", windows)))]
pub fn hand_over(address: &str) -> Answer {
    use std::process::{Command, Stdio};
    // `gio` says when no program takes such an address. `xdg-open` is there where `gio` isn't, as with KDE.
    for program in [&["gio", "open"][..], &["xdg-open"][..]] {
        let mut command = Command::new(program[0]);
        command.args(&program[1..]).arg(address);
        command.stdin(Stdio::null());
        command.stdout(Stdio::null()).stderr(Stdio::null());
        if command.status().is_ok_and(|status| status.success()) {
            return Answer::HandedOver;
        }
    }
    Answer::Refused(Refused::NoProgram)
}

/// What the window does with it.
impl crate::App {
    /// The Go menu's command, and the last row under Browse's drives: Windows' own dialog, or on Linux our sheet for an address.
    pub(crate) fn connect_to_server(&mut self) {
        #[cfg(windows)]
        {
            let window = self.window.as_deref().and_then(crate::hwnd_of);
            let Some(owner) = window else {
                return;
            };
            self.network
                .ask(false, self.wake.clone(), move || dialog(owner));
        }
        #[cfg(not(windows))]
        self.open_network_sheet(Sheet::new(About::Address));
    }

    /// A mapped drive that isn't connected was clicked.
    #[cfg(windows)]
    pub(crate) fn ask_about_away(&mut self, root: PathBuf) {
        // It can have come back since the click.
        match crate::browse_places::address_of(&root) {
            Some(at) => {
                let root = Some(root);
                self.open_network_sheet(Sheet::new(About::Drive { root, at }));
            }
            None => self.core.browse_to(root),
        }
    }

    /// Connect, in the list of a folder that's on another computer: its drive isn't connected, or its server has refused.
    pub(crate) fn connect_listed(&mut self) {
        let view = self.core.browse_view();
        let (Some(folder), Some(address)) = (view.folder, view.connect) else {
            return;
        };
        #[cfg(windows)]
        let about = {
            let drive = self.core.browse_away(&folder);
            let of = drive.as_ref().map_or(&address, |drive| &drive.address);
            let Ok(place) = blaze_app_core::network_place::read(of) else {
                return;
            };
            About::Drive {
                // What's mapped can be a folder in a share, and without a letter Windows connects to the share itself.
                at: match drive {
                    Some(_) => place.for_windows(),
                    None => place.share_for_windows(),
                },
                root: drive.map(|drive| drive.at),
            }
        };
        #[cfg(not(windows))]
        let about = About::Address;
        self.open_network_sheet(Sheet::for_the_list(about, folder, address));
    }

    fn open_network_sheet(&mut self, sheet: Sheet) {
        use crate::dialog::DialogKind;
        let kind = match sheet.about {
            About::Drive { .. } => DialogKind::NetworkDrive,
            About::Address => DialogKind::ConnectServer,
        };
        self.network_sheet = Some(sheet);
        self.open_dialog(kind);
    }

    /// Our sheet has its window now. One that somebody has pressed Connect for already goes on by itself.
    pub(crate) fn network_sheet_opened(&mut self) {
        let sheet = self.dialog.as_mut().and_then(|d| d.network());
        if sheet.is_some_and(|sheet| std::mem::take(&mut sheet.starts)) {
            self.network_connect();
        }
    }

    /// Connect, in our sheet.
    pub(crate) fn network_connect(&mut self) {
        let Some(window) = self.dialog.as_mut() else {
            return;
        };
        #[cfg(windows)]
        let owner = window.hwnd();
        let Some(sheet) = window.network() else {
            return;
        };
        // What's wrong with an address, the sheet says.
        let place = sheet.place();
        #[cfg(windows)]
        if let (Some(owner), About::Drive { root, at }, Ok(_)) = (owner, &sheet.about, &place) {
            let root = root.as_ref().map(|root| root.to_string_lossy());
            let drive = Mapped {
                root: root.unwrap_or_default().into_owned(),
                at: at.trim_end_matches('\\').to_string(),
            };
            sheet.connects();
            let ask = move || connect(owner, &drive);
            self.network.ask(true, self.wake.clone(), ask);
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        if let Ok(place) = place {
            sheet.connects();
            let address = place.address();
            self.network
                .ask(true, self.wake.clone(), move || hand_over(&address));
        }
        #[cfg(target_os = "macos")]
        let _ = place;
        if let Some(window) = self.dialog.as_ref() {
            window.request_redraw();
        }
    }

    /// Each turn of the app's loop: what the system said, if it has.
    pub(crate) fn network_turn(&mut self) {
        use crate::dialog::DialogKind;
        let ours = [DialogKind::NetworkDrive, DialogKind::ConnectServer];
        let open = (self.dialog.as_ref()).is_some_and(|d| ours.contains(&d.kind()));
        self.network.sheet_is(open);
        let Some(answer) = self.network.take() else {
            return;
        };
        // Windows' own dialog runs on another thread than our window, and another program comes to the front when it closes. Whoever closed it was working in Blaze.
        if let (false, Some(window)) = (self.network.of_sheet, self.window.as_deref()) {
            crate::foreground::bring_forward(window, true);
        }
        match answer {
            Answer::Connected(root) => {
                crate::browse_places::drives_changed();
                let sheet = self.dialog.as_mut().and_then(|d| d.network());
                let goes_to = sheet.and_then(|sheet| sheet.goes_to.take());
                if open {
                    self.close_dialog();
                }
                // There's something to look at now.
                if let Some(root) = goes_to.or(root) {
                    if !self.core.browse_on_screen() {
                        self.core.toggle_browse();
                    }
                    self.core.browse_to(root);
                }
            }
            Answer::HandedOver if open => self.close_dialog(),
            Answer::HandedOver => {}
            Answer::Refused(why) => {
                match self.dialog.as_mut().and_then(|d| d.network()) {
                    Some(sheet) => sheet.failed(why),
                    // Windows' own dialog has said it already.
                    None => return,
                }
            }
            Answer::Cancelled => {
                if let Some(sheet) = self.dialog.as_mut().and_then(|d| d.network()) {
                    sheet.waits_again();
                }
            }
        }
        if let Some(window) = self.dialog.as_ref() {
            window.request_redraw();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};
    use std::time::{Duration, Instant};

    #[test]
    fn a_drive_is_called_what_its_share_is() {
        for (at, name) in [
            (r"\\attic\photos", "photos"),
            (r"\\attic\photos\", "photos"),
            (r"\\attic\photos\2024 May", "2024 May"),
            (r"\\attic@8123\DavWWWRoot\photos", "photos"),
            (r"\\attic", "attic"),
            ("", ""),
        ] {
            assert_eq!(share_name(at), name, "{at}");
        }
        assert_eq!(name(r"\\attic\photos", "P:\\"), "photos (P:)");
    }

    fn until(network: &mut Network) -> Option<Answer> {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            match network.take() {
                None if Instant::now() < end => std::thread::sleep(Duration::from_millis(1)),
                answer => return answer,
            }
        }
    }

    /// Somebody closes our sheet while the system still asks, and tries another drive. The first answer leads nowhere, and the second one is theirs (Rowan had this on
    /// the Mac, 2027-01-02).
    #[test]
    fn a_late_answer_leads_nowhere() {
        let mut network = Network::default();
        let (first, second) = (Arc::new(Barrier::new(2)), Arc::new(Barrier::new(2)));
        let woken = Arc::new(Barrier::new(2));
        let wake = {
            let woken = woken.clone();
            move || _ = woken.wait()
        };
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let there = |letter: &str| Answer::Connected(Some(PathBuf::from(letter)));
        let goes = first.clone();
        network.ask(true, wake.clone(), move || {
            goes.wait();
            there("P:\\")
        });
        // One at a time.
        network.ask(true, wake.clone(), || {
            unreachable!("while the first is asked")
        });
        network.sheet_is(true);
        assert!(network.waits && network.take().is_none());
        network.sheet_is(false);
        let goes = second.clone();
        network.ask(true, wake, move || {
            goes.wait();
            there("Q:\\")
        });
        first.wait();
        woken.wait();
        assert_eq!(network.take(), None, "that was the first drive's");
        assert!(network.waits);
        second.wait();
        woken.wait();
        assert_eq!(until(&mut network), Some(there("Q:\\")));
        assert!(!network.waits && network.take().is_none());
    }

    /// The Go menu opens Windows' own dialog, and there's no sheet of ours that could be closed.
    #[test]
    fn windows_own_dialog_needs_no_sheet() {
        let mut network = Network::default();
        network.ask(false, Arc::new(|| ()), || Answer::Cancelled);
        network.sheet_is(false);
        assert_eq!(until(&mut network), Some(Answer::Cancelled));
    }

    #[cfg(windows)]
    #[test]
    fn windows_numbers_are_read() {
        use system::{answer, root_of};
        let p = || Some(PathBuf::from("P:\\"));
        assert_eq!((root_of(16), root_of(0), root_of(27)), (p(), None, None));
        assert_eq!(root_of(u32::MAX), None);
        assert_eq!(answer(0, p()), Answer::Connected(p()));
        assert_eq!(answer(85, p()), Answer::Connected(p()));
        for cancelled in [u32::MAX, 1223] {
            assert_eq!(answer(cancelled, p()), Answer::Cancelled);
        }
        assert_eq!(answer(53, p()), Answer::Refused(Refused::Unreachable));
        assert_eq!(answer(1326, p()), Answer::Refused(Refused::NotLetIn));
    }

    /// Only looks: whatever this account has is read without a fall, and quickly, as no server is asked.
    #[cfg(windows)]
    #[test]
    fn what_windows_remembers_is_read_at_once() {
        let begun = Instant::now();
        for drive in remembered() {
            assert!(drive.root.ends_with(":\\") && !drive.at.is_empty());
        }
        assert_eq!(leads_to("C:\\"), None, "a drive of this computer");
        assert!(begun.elapsed() < Duration::from_secs(5));
    }
}
