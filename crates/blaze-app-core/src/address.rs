//! What somebody types or pastes into Browse's address bar (task #380), and what can be offered for it. Only text: nothing here asks a disk.

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::Instant;

/// The field while somebody types in it. Nothing of it is kept once it's closed.
#[derive(Default)]
pub(crate) struct Bar {
    pub open: bool,
    /// Another number each time it's opened, and one for whatever a host shows of it.
    pub openings: u64,
    pub version: u64,
    pub text: String,
    /// The folders in the one that the text leads to as far as its last slash, by name.
    pub listed: Option<(PathBuf, Vec<String>)>,
    pub asking: Option<Asking<(PathBuf, Vec<String>)>>,
    pub offers: Vec<String>,
    pub chosen: Option<usize>,
    /// Somebody has gone to the chosen one with an arrow, so that's the one they mean.
    pub moved: bool,
    /// Return was pressed: what's there?
    pub going: Option<Asking<There>>,
    /// That takes a while, and somebody waits for it: a server that's asleep, or gone.
    pub looking: bool,
    pub trouble: Option<&'static str>,
    /// Drives that may be looked at for offers besides the one that's listed. The host knows which are this computer's own.
    pub own_drives: Vec<PathBuf>,
}

/// A question to a disk. Without anybody waiting for the answer it's called off.
pub(crate) struct Asking<T> {
    pub off: Arc<AtomicBool>,
    pub answer: Receiver<T>,
    pub asked: Instant,
}

impl<T> Drop for Asking<T> {
    fn drop(&mut self) {
        self.off.store(true, Ordering::Relaxed);
    }
}

/// What's at an address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum There {
    Folder(PathBuf),
    File(PathBuf),
    Nothing,
}

/// Something is there, and Browse says in its place why it can't be listed: nobody may look in, its server asks who it is, or it's a card reader without a card.
fn browse_says_it(path: &Path, e: &std::io::Error, windows: bool) -> bool {
    use crate::browse_folder::{server_refused, why, Trouble};
    matches!(why(e, windows), Trouble::NotAllowed | Trouble::NoDisk)
        || (windows && server_refused(path, e, |_| false))
}

/// What's at the first of these paths that leads anywhere. On a worker.
pub(crate) fn look(paths: &[PathBuf]) -> There {
    for path in paths {
        match std::fs::metadata(path) {
            Ok(about) if about.is_dir() => return There::Folder(as_spelled(path)),
            Ok(_) => return There::File(as_spelled(path)),
            Err(e) if browse_says_it(path, &e, cfg!(windows)) => {
                return There::Folder(path.clone())
            }
            Err(_) => {}
        }
    }
    There::Nothing
}

/// The path with the capitals that the disk has. Somebody types "/users/me/pictures", and everything else in Blaze goes by the names as they are. A path
/// through a link stays as it is.
fn as_spelled(path: &Path) -> PathBuf {
    let real = std::fs::canonicalize(path).unwrap_or_default();
    let spelled = spelling(&path.to_string_lossy(), &real.to_string_lossy());
    spelled.map_or_else(|| path.to_path_buf(), PathBuf::from)
}

/// The same for the two as text. `None`: they aren't the same path. Windows gives the real one its long form, `\\?\C:\`, which nobody types, and whoever pastes
/// one like that keeps it.
fn spelling(typed: &str, real: &str) -> Option<String> {
    let usual = |text: &str| match text.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(text).to_string(),
    };
    let same = folded(&usual(typed)) == folded(&usual(real));
    same.then(|| match typed.starts_with(r"\\?\") {
        true => real.to_string(),
        false => usual(real),
    })
}

/// As Browse's filter compares names: capitals and accents don't count.
fn folded(name: &str) -> String {
    let mut out = String::new();
    crate::browse::fold(name, &mut out);
    out
}

/// The path that a text means. A path that's copied somewhere comes in many spellings: in quotation marks from Explorer's Copy as path, as a `file:` address
/// from a browser, with `~` from a terminal. `here`: the folder that's listed, for a path without a beginning. `None`: there's nothing in it.
pub(crate) fn read(text: &str, here: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    let line = quoted(line).trim();
    if line.is_empty() {
        return None;
    }
    if let Some(path) = from_file_address(line) {
        return Some(tidy(&from_the_root(path)));
    }
    let line = &*variables(line);
    let after_home = line
        .strip_prefix('~')
        .filter(|rest| rest.is_empty() || rest.starts_with(std::path::is_separator));
    if let (Some(rest), Some(home)) = (after_home, home) {
        let rest = rest.trim_start_matches(std::path::is_separator);
        return Some(tidy(&home.join(rest)));
    }
    let path = from_the_root(line.into());
    match path.is_absolute() {
        true => Some(tidy(&path)),
        false => here.map(|here| tidy(&here.join(path))),
    }
}

/// The same text as a terminal on the Mac or Linux has it: `My\ Photos`. Only worth a look when the text itself leads nowhere, because a name can have a
/// backslash there.
pub(crate) fn without_backslashes(text: &str) -> Option<String> {
    if cfg!(windows) || !text.contains('\\') {
        return None;
    }
    let (mut out, mut signs) = (String::new(), text.chars());
    while let Some(c) = signs.next() {
        out.push(if c == '\\' {
            signs.next().unwrap_or(c)
        } else {
            c
        });
    }
    Some(out)
}

fn quoted(line: &str) -> &str {
    let within = |q: char| line.strip_prefix(q)?.strip_suffix(q);
    within('"').or_else(|| within('\'')).unwrap_or(line)
}

fn from_file_address(line: &str) -> Option<PathBuf> {
    let begins = line.get(..7)?.eq_ignore_ascii_case("file://");
    let rest = begins.then(|| &line[7..])?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let mut bytes = Vec::with_capacity(rest.len());
    let mut left = rest.as_bytes();
    while let [first, more @ ..] = left {
        let code = more.get(..2).filter(|_| *first == b'%');
        let code = code.and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        bytes.push(code.unwrap_or(*first));
        left = if code.is_some() { &more[2..] } else { more };
    }
    let path = String::from_utf8(bytes).ok()?;
    match cfg!(windows) {
        true => {
            let path = path.replace('/', "\\");
            Some(match path.strip_prefix('\\') {
                // file:///C:/Photos, and file://server/share/Photos
                Some(drive) if drive.get(1..2) == Some(":") => drive.into(),
                _ => format!("\\\\{}", path.trim_start_matches('\\')).into(),
            })
        }
        false => Some(path.into()).filter(|p: &PathBuf| p.is_absolute()),
    }
}

/// `%USERPROFILE%\Pictures`, as Explorer takes it.
fn variables(line: &str) -> std::borrow::Cow<'_, str> {
    if !cfg!(windows) || !line.contains('%') {
        return line.into();
    }
    let (mut out, mut rest) = (String::new(), line);
    while let Some((before, after)) = rest.split_once('%') {
        out.push_str(before);
        let value = after
            .split_once('%')
            .and_then(|(name, rest)| Some((std::env::var(name).ok()?, rest)));
        match value {
            Some((value, left)) => {
                out.push_str(&value);
                rest = left;
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    (out + rest).into()
}

/// "D:" is the drive, and "D:Trips" a folder on it, and not whatever folder a program was in there: nobody sees which one that is, and it was the one Blaze was started in.
fn from_the_root(path: PathBuf) -> PathBuf {
    let mut parts = path.components();
    match parts.next() {
        Some(Component::Prefix(drive)) if !path.has_root() => {
            let mut text = drive.as_os_str().to_os_string();
            text.push("\\");
            text.push(parts.as_path());
            text.into()
        }
        _ => path,
    }
}

/// Without `.` and `..`, as a terminal takes them: by the text, wherever a link leads.
pub(crate) fn tidy(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out = with(out, part.as_os_str()),
        }
    }
    out
}

/// One part more, and always after the others. Windows' own way of joining begins anew with a part such as `C:`, wherever it comes in the text, so `D:\Trips\C:` was the drive C
/// (Armin, 2026-12-31). Like this it's a folder that can't exist.
fn with(path: PathBuf, part: &std::ffi::OsStr) -> PathBuf {
    let joined = path.join(part);
    if joined.starts_with(&path) {
        return joined;
    }
    let mut text = path.into_os_string();
    text.push(std::path::MAIN_SEPARATOR_STR);
    text.push(part);
    text.into()
}

/// A text as far as its last folder, which is where the offers come from, and the beginning of a name after it. `~` alone isn't the beginning of a name.
pub(crate) fn split(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    match text.rfind(std::path::is_separator) {
        Some(at) => text.split_at(at + 1),
        None if text == "~" => (text, ""),
        None => ("", text),
    }
}

/// Which of the folders' `names` begin like that, the one that's called exactly that first. Hidden ones only for somebody who types the dot.
pub(crate) fn offers<'a>(names: &'a [String], begins: &str) -> Vec<&'a str> {
    let fold = folded;
    let wanted = fold(begins);
    let fits = |name: &&String| {
        fold(name).starts_with(&wanted) && (begins.starts_with('.') || !name.starts_with('.'))
    };
    let mut offers: Vec<&str> = names.iter().filter(fits).map(String::as_str).collect();
    offers.sort_by(|a, b| {
        let exactly = |name: &str| fold(name) != wanted;
        exactly(a)
            .cmp(&exactly(b))
            .then_with(|| blaze_source::order::name_cmp(a, b))
    });
    offers.truncate(MOST);
    offers
}

/// Nobody reads more than that. Another letter leaves fewer.
const MOST: usize = 50;

#[cfg(test)]
mod tests {
    use super::*;

    /// On Windows this failed for every path in the long form, which is how a test's own folder is written there.
    #[test]
    fn the_disk_knows_the_capitals() {
        let real = r"\\?\C:\Trips\2026\Été";
        let is = |typed: &str| spelling(typed, real);
        assert_eq!(
            is(r"c:\trips\2026\été").as_deref(),
            Some(r"C:\Trips\2026\Été")
        );
        assert_eq!(is(r"\\?\C:\trips\2026\ete").as_deref(), Some(real));
        assert_eq!(is(r"C:\Trips\2025"), None, "another folder, through a link");
        let share = spelling(r"\\nas\media\trips", r"\\?\UNC\NAS\Media\Trips");
        assert_eq!(share.as_deref(), Some(r"\\NAS\Media\Trips"));
        assert_eq!(
            spelling("/users/me", "/Users/me").as_deref(),
            Some("/Users/me")
        );
        assert_eq!(spelling("/gone", ""), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn a_path_in_any_spelling() {
        let (here, home) = (Path::new("/Volumes/Trips/Iceland"), Path::new("/Users/me"));
        let read = |text: &str| read(text, Some(here), Some(home)).map(|p| p.display().to_string());
        for (text, path) in [
            ("/Volumes/Trips", "/Volumes/Trips"),
            ("  /Volumes/Trips/  ", "/Volumes/Trips"),
            ("\n/Volumes/Trips\n/tmp\n", "/Volumes/Trips"),
            ("\"/Volumes/My Trips\"", "/Volumes/My Trips"),
            ("'/Volumes/My Trips'", "/Volumes/My Trips"),
            ("~", "/Users/me"),
            ("~/Pictures", "/Users/me/Pictures"),
            ("~other/Pictures", "/Volumes/Trips/Iceland/~other/Pictures"),
            ("Day 2", "/Volumes/Trips/Iceland/Day 2"),
            ("..", "/Volumes/Trips"),
            ("../Rome/./a.jpg", "/Volumes/Trips/Rome/a.jpg"),
            ("/a/../../..", "/"),
            (
                "file:///Volumes/My%20Trips/%C3%89t%C3%A9",
                "/Volumes/My Trips/Été",
            ),
            ("FILE://localhost/tmp/100%25.jpg", "/tmp/100%.jpg"),
            ("file:///tmp/50%", "/tmp/50%"),
            ("%HOME%/x", "/Volumes/Trips/Iceland/%HOME%/x"),
        ] {
            assert_eq!(read(text).as_deref(), Some(path), "{text:?}");
        }
        for nothing in ["", "  \n ", "\"\"", "''"] {
            assert_eq!(read(nothing), None, "{nothing:?}");
        }
        assert_eq!(super::read("Day 2", None, Some(home)), None);
        assert_eq!(
            without_backslashes(r"/a/My\ Trips\ \(1\)").as_deref(),
            Some("/a/My Trips (1)")
        );
        assert_eq!(without_backslashes("/a/b"), None);
    }

    #[cfg(windows)]
    #[test]
    fn a_path_in_any_spelling() {
        let (here, home) = (Path::new(r"D:\Trips\Iceland"), Path::new(r"C:\Users\me"));
        std::env::set_var("BLAZE_TEST_PLACE", r"E:\Place");
        let read = |text: &str| read(text, Some(here), Some(home)).map(|p| p.display().to_string());
        for (text, path) in [
            (r#""D:\My Trips\a.jpg""#, r"D:\My Trips\a.jpg"),
            ("D:", r"D:\"),
            ("D:Trips", r"D:\Trips"),
            (r"D:Trips\..\Rome", r"D:\Rome"),
            ("file:///D:Trips", r"D:\Trips"),
            ("D:/Trips/Rome", r"D:\Trips\Rome"),
            (r"~\Pictures", r"C:\Users\me\Pictures"),
            ("Day 2", r"D:\Trips\Iceland\Day 2"),
            (r"..\Rome", r"D:\Trips\Rome"),
            (r"%BLAZE_TEST_PLACE%\x", r"E:\Place\x"),
            (r"D:\100% sure", r"D:\100% sure"),
            ("file:///D:/My%20Trips/a.jpg", r"D:\My Trips\a.jpg"),
            (r"\\server\share\x", r"\\server\share\x"),
        ] {
            assert_eq!(read(text).as_deref(), Some(path), "{text:?}");
        }
    }

    /// Whatever somebody types, it stays under where it begins.
    #[test]
    fn no_part_leads_somewhere_else() {
        let begin = if cfg!(windows) { r"D:\Trips" } else { "/Trips" };
        for part in ["C:", "C:/Users", "c:name", "D:", "a:b"] {
            let text = format!("{begin}/{part}/x");
            let path = read(&text, None, None).unwrap();
            assert!(path.starts_with(begin), "{text}: {}", path.display());
            assert!(path.ends_with("x"), "{text}: {}", path.display());
        }
    }

    #[test]
    fn offers_begin_like_what_was_typed() {
        assert_eq!(split("~/Pictures/Tr"), ("~/Pictures/", "Tr"));
        assert_eq!(split("/a/"), ("/a/", ""));
        assert_eq!(split("~"), ("~", ""));
        assert_eq!(split("Day"), ("", "Day"));
        let names = ["Trips 10", "Trips 2", "trips", "Été", ".git", "Rome"].map(String::from);
        assert_eq!(offers(&names, "TRIPS"), ["trips", "Trips 2", "Trips 10"]);
        assert_eq!(offers(&names, "e\u{301}"), ["Été"]);
        assert_eq!(offers(&names, "."), [".git"]);
        assert_eq!(offers(&names, "").len(), 5);
        assert!(offers(&names, "x").is_empty());
    }

    proptest::proptest! {
        /// Whatever is pasted is a path without `..`, or none.
        #[test]
        fn anything_can_be_pasted(text in "(file://|~|%|/|\\\\|\\.\\.|[a-z\u{e9}\u{5d0}%\"' :\n]){0,14}") {
            let root = if cfg!(windows) { r"C:\x" } else { "/x" };
            if let Some(path) = read(&text, Some(Path::new(root)), Some(Path::new(root))) {
                proptest::prop_assert!(!path.components().any(|c| c == Component::ParentDir), "{:?}", path);
            }
            let (folder, begins) = split(&text);
            proptest::prop_assert!(!begins.contains(std::path::is_separator) && text.contains(folder));
            without_backslashes(&text);
        }
    }

    /// The letter of an empty card slot isn't in This PC, but somebody can still type it. "Nothing at this address" would sound like a typing mistake.
    #[test]
    fn a_drive_without_a_card_is_no_typing_mistake() {
        let error = std::io::Error::from_raw_os_error;
        let own = Path::new(r"E:\photos");
        assert!(browse_says_it(own, &error(21), true));
        // A wrong password, or none: that's about a server, and only Windows gives such a number.
        let share = Path::new(r"\\attic\photos");
        assert!(browse_says_it(share, &error(1326), true));
        assert!(!browse_says_it(share, &error(1326), false));
        assert!(!browse_says_it(share, &error(53), true), "it's off");
        assert!(!browse_says_it(own, &error(1326), true));
        assert!(browse_says_it(own, &error(1112), true));
        assert!(!browse_says_it(own, &error(21), false));
        for (kind, says) in [
            (std::io::ErrorKind::PermissionDenied, true),
            (std::io::ErrorKind::NotFound, false),
        ] {
            assert_eq!(browse_says_it(own, &kind.into(), true), says, "{kind:?}");
        }
    }
}
