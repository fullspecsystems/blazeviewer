//! A folder on another computer, as somebody writes it (task #432): `smb://attic.local/photos`, `\\attic\photos`, or only `attic/photos` in the field that asks for
//! one. Only text: nothing here asks the network, and a host lets its system connect.
//!
//! The system asks for the name and the password, and keeps them if somebody wants that. So a password in an address is dropped here and goes nowhere, and a pinned
//! share keeps its server and its folder, never a user's name ([`Place::to_keep`]).

use std::fmt::Write;

/// Longer ones are no addresses.
const LONGEST: usize = 2_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    /// Windows, Samba and every Mac. What's meant when nothing else is said.
    Smb,
    /// Old Macs and some network drives.
    Afp,
    Nfs,
    /// These four only on Linux, where the file manager opens them.
    Sftp,
    Ftp,
    Dav,
    Davs,
}

impl Protocol {
    const ALL: [(&'static str, Protocol); 8] = [
        ("smb", Protocol::Smb),
        ("cifs", Protocol::Smb),
        ("afp", Protocol::Afp),
        ("nfs", Protocol::Nfs),
        ("sftp", Protocol::Sftp),
        ("ftp", Protocol::Ftp),
        ("dav", Protocol::Dav),
        ("davs", Protocol::Davs),
    ];

    fn name(self) -> &'static str {
        let named = Self::ALL.iter().find(|(_, p)| *p == self);
        named.map_or("smb", |(name, _)| name)
    }

    /// Whether this system connects to such a place.
    fn works_here(self) -> bool {
        match self {
            Protocol::Smb => true,
            Protocol::Afp | Protocol::Nfs => !cfg!(windows),
            _ => cfg!(target_os = "linux"),
        }
    }
}

/// Where it is.
#[derive(Clone, PartialEq, Eq)]
pub struct Place {
    pub protocol: Protocol,
    /// Only for the system's question, and for no list.
    user: Option<String>,
    /// With `@8123` or `@SSL@8443` at its end for a web server that Windows has as a network drive: that's its name there.
    pub server: String,
    port: Option<u16>,
    /// The share and the folders in it. None: the system asks which share.
    folders: Vec<String>,
}

/// Without the user's name, as this ends up in logs.
impl std::fmt::Debug for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Place({} …, {} folders)",
            self.protocol.name(),
            self.folders.len()
        )
    }
}

/// Why a text is no address of a server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrong {
    /// It's empty, or the name of the server is missing or has signs that no name has.
    NoServer,
    /// This system doesn't connect to such places, or Blaze doesn't know them.
    NotHere,
}

impl Wrong {
    pub fn text(self) -> &'static str {
        match self {
            Wrong::NoServer if cfg!(windows) => r"Type an address such as \\server\share",
            Wrong::NoServer => "Type an address such as smb://server/share",
            Wrong::NotHere => "Blaze can't connect to this kind of address",
        }
    }
}

/// Whether a text in the address bar is meant as such an address, and not as a path. `\\server\share` is a path on Windows and an address everywhere else.
pub fn is_address(text: &str) -> bool {
    let text = text.trim();
    let begins = |(name, _): &(&str, Protocol)| {
        let rest = text.get(name.len()..).unwrap_or_default();
        rest.starts_with("://") && text[..name.len()].eq_ignore_ascii_case(name)
    };
    Protocol::ALL.iter().any(begins) || (!cfg!(windows) && text.starts_with(r"\\"))
}

/// What somebody has typed where an address is asked for. There, a server's name alone is enough.
pub fn read(text: &str) -> Result<Place, Wrong> {
    let text = text.trim();
    if text.len() > LONGEST || text.chars().any(char::is_control) {
        return Err(Wrong::NoServer);
    }
    let (protocol, rest, plain) = match text.split_once("://") {
        Some((name, rest)) => {
            let known = Protocol::ALL.iter();
            let known = known.copied().find(|(n, _)| n.eq_ignore_ascii_case(name));
            (known.ok_or(Wrong::NotHere)?.1, rest, false)
        }
        // Nobody writes %20 for a space in a name like this.
        None => (Protocol::Smb, text.trim_start_matches(['\\', '/']), true),
    };
    if !protocol.works_here() {
        return Err(Wrong::NotHere);
    }
    let divides = |c: char| c == '/' || (plain && c == '\\');
    let (host, path) = rest.split_once(divides).unwrap_or((rest, ""));
    let name = |text: &str| match plain {
        true => Some(text.to_string()),
        false => decoded(text),
    };
    let (user, host) = match host.rsplit_once('@') {
        // What comes after this @ is a port, and nobody's name is before it.
        Some(_) if text.starts_with(r"\\") && without_web_port(host).is_some() => (None, host),
        Some((user, host)) => (user.split(':').next().and_then(name), host),
        None => (None, host),
    };
    let (host, port) = match host.rsplit_once(':') {
        // The colons of an address such as [fe80::1] are its own.
        Some((host, port)) if !port.contains(']') => {
            (host, Some(port.parse().map_err(|_| Wrong::NoServer)?))
        }
        _ => (host, None),
    };
    let server = name(host).ok_or(Wrong::NoServer)?;
    let of_a_name = |c: char| c.is_alphanumeric() || "-._ ()'".contains(c);
    let bare = server.strip_prefix('[').and_then(|s| s.strip_suffix(']'));
    let is_number = bare.is_some_and(|s| s.parse::<std::net::Ipv6Addr>().is_ok());
    let bare_name = without_web_port(&server).unwrap_or(&server);
    let is_name = bare_name.chars().all(of_a_name) && bare_name.contains(char::is_alphanumeric);
    if server.trim() != server || !(is_number || is_name) {
        return Err(Wrong::NoServer);
    }
    let folders = path.split(divides).filter(|f| !f.is_empty()).map(name);
    let folders: Option<Vec<String>> = folders.collect();
    let folders = folders.ok_or(Wrong::NoServer)?;
    // Blaze goes into these once the share is there, and never out of it.
    let odd = |f: &String| f == "." || f == ".." || f.contains(['/', '\\', '\0']);
    if folders.iter().any(odd) {
        return Err(Wrong::NoServer);
    }
    Ok(Place {
        protocol,
        user: user.filter(|u| !u.is_empty()),
        server,
        port,
        folders,
    })
}

/// `attic` of `attic@8123` and of `attic@SSL@8443`, as Windows writes a web server with its port. `None`: it has none.
fn without_web_port(host: &str) -> Option<&str> {
    let (name, more) = host.split_once('@')?;
    let port = |part: &str| part.eq_ignore_ascii_case("ssl") || part.parse::<u16>().is_ok();
    more.split('@').all(port).then_some(name)
}

impl Place {
    /// The place of a path such as `\\attic\photos\2024`, also in Windows' long form, `\\?\UNC\attic\photos\2024`. `None`: it isn't on a server.
    pub fn of_windows_path(path: &str) -> Option<Place> {
        const LONG: &str = r"\\?\UNC\";
        let begins = path.get(..LONG.len());
        let plain = match begins.is_some_and(|b| b.eq_ignore_ascii_case(LONG)) {
            true => format!(r"\\{}", &path[LONG.len()..]),
            false => path.to_string(),
        };
        // These two are this computer's own.
        let own = plain.starts_with(r"\\?\") || plain.starts_with(r"\\.\");
        let place = (plain.starts_with(r"\\") && !own).then(|| read(&plain).ok())??;
        place.share().is_some().then_some(place)
    }

    /// What people call the server.
    pub fn server_name(&self) -> &str {
        without_web_port(&self.server).unwrap_or(&self.server)
    }

    /// For the system, which shows the user's name in its question.
    pub fn address(&self) -> String {
        self.written(self.user.as_deref(), &self.folders)
    }

    /// The share alone: that's what's connected, and the folders in it are gone into afterwards.
    pub fn share_address(&self) -> String {
        let share = &self.folders[..self.folders.len().min(1)];
        self.written(self.user.as_deref(), share)
    }

    /// What a pinned share keeps.
    pub fn to_keep(&self) -> String {
        self.written(None, &self.folders)
    }

    pub fn share(&self) -> Option<&str> {
        self.folders.first().map(String::as_str)
    }

    /// What a drive that leads there is called.
    pub fn last_folder(&self) -> Option<&str> {
        self.folders.last().map(String::as_str)
    }

    /// Further into the share.
    pub fn go_into(&mut self, folders: impl Iterator<Item = String>) {
        self.folders.extend(folders);
    }

    /// The folders in the share, for after it's connected.
    pub fn inside(&self) -> &[String] {
        self.folders.get(1..).unwrap_or_default()
    }

    /// `\\attic\photos\2024`, as Windows writes it. It has no place for a port, except for a web server's.
    pub fn for_windows(&self) -> String {
        self.path(&self.folders)
    }

    /// `\\attic\photos\`, for the share alone. What's shared on a web server is a folder at its top, which Windows calls `DavWWWRoot`: nobody can connect to all of it.
    pub fn share_for_windows(&self) -> String {
        let top = self
            .share()
            .is_some_and(|s| s.eq_ignore_ascii_case("DavWWWRoot"));
        let share = if top { 2 } else { 1 };
        self.path(&self.folders[..self.folders.len().min(share)]) + r"\"
    }

    fn path(&self, folders: &[String]) -> String {
        let mut path = format!(r"\\{}", self.server);
        for folder in folders {
            path.push('\\');
            path.push_str(folder);
        }
        path
    }

    fn written(&self, user: Option<&str>, folders: &[String]) -> String {
        let mut out = format!("{}://", self.protocol.name());
        if let Some(user) = user {
            encode(user, &mut out);
            out.push('@');
        }
        match self.server.starts_with('[') {
            true => out.push_str(&self.server),
            false => encode(&self.server, &mut out),
        }
        if let Some(port) = self.port {
            _ = write!(out, ":{port}");
        }
        for folder in folders {
            out.push('/');
            encode(folder, &mut out);
        }
        out
    }
}

/// `%20` for a space. `None`: it isn't a text then.
fn decoded(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut left = text.as_bytes();
    while let [first, more @ ..] = left {
        let hex = more.get(..2).filter(|_| *first == b'%');
        let hex = hex.filter(|hex| hex.iter().all(u8::is_ascii_hexdigit));
        let code = hex.and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        bytes.push(code.unwrap_or(*first));
        left = if code.is_some() { &more[2..] } else { more };
    }
    let text = String::from_utf8(bytes).ok()?;
    (!text.contains(char::is_control)).then_some(text)
}

fn encode(text: &str, out: &mut String) {
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'$' => {
                out.push(byte as char)
            }
            _ => _ = write!(out, "%{byte:02X}"),
        }
    }
}

/// Why a server couldn't be connected to. Somebody who closes the system's question has changed their mind, and nothing is said then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    Unreachable,
    NotLetIn,
    /// The server is there, and has no share with this name.
    NoShare,
    /// Linux: nothing opens such an address.
    NoProgram,
    Other,
}

impl Refused {
    /// A short sentence, and what to do about it.
    pub fn says(self, place: &Place) -> (String, String) {
        let here = match cfg!(target_os = "macos") {
            true => "this Mac",
            false => "this computer",
        };
        let server = place.server_name();
        let share = place.share().unwrap_or_default();
        match self {
            Refused::Unreachable => (
                format!("Can't reach \u{201c}{server}\u{201d}"),
                format!("Check that it's turned on, and that {here} is on the same network."),
            ),
            Refused::NotLetIn => (
                format!("\u{201c}{server}\u{201d} didn't let you in"),
                "It didn't accept the name or the password.".into(),
            ),
            Refused::NoShare => (
                format!("\u{201c}{server}\u{201d} has no \u{201c}{share}\u{201d}"),
                "Check the name after the server, or leave it out to see what there is.".into(),
            ),
            Refused::NoProgram => (
                "No app here opens this address".into(),
                "Install a file manager that connects to servers, such as Files.".into(),
            ),
            Refused::Other => (
                format!("Can't connect to \u{201c}{server}\u{201d}"),
                "Try it in your file manager, which may say more about it.".into(),
            ),
        }
    }

    /// What `NetFSMountURLAsync` answers: an errno, or a number below zero of the framework's own. `None`: somebody has cancelled.
    pub fn of_macos(status: i32) -> Option<Refused> {
        Some(match status {
            -128 | 89 => return None,
            // No such file: the share isn't there. -6003: the server has none for this person.
            2 | -6003 | -5998 => Refused::NoShare,
            // Not permitted, and NetFS.h's own numbers: a password that has to be changed, an account with limits, no way to sign in.
            1 | 13 | 80 | 81 | -5045 | -5046 | -5999 | -5997 | -6004 => Refused::NotLetIn,
            50 | 51 | 53 | 54 | 57 | 60 | 61 | 64 | 65 => Refused::Unreachable,
            _ => Refused::Other,
        })
    }

    /// What Windows answers. `None`: somebody has cancelled.
    pub fn of_windows(error: u32) -> Option<Refused> {
        Some(match error {
            1223 => return None,
            67 | 2 | 3 => Refused::NoShare,
            5 | 86 | 1219 | 1326 | 1327 | 1329..=1331 | 1907 | 1909 | 2202 => Refused::NotLetIn,
            51 | 53 | 54 | 59 | 64 | 121 | 1203 | 1222 | 1231 | 1232 => Refused::Unreachable,
            _ => Refused::Other,
        })
    }
}

/// For a host that isn't written in Rust: what somebody has typed, and why it's no address.
#[derive(serde::Serialize)]
struct Said {
    address: String,
    share: String,
    server: String,
    inside: Vec<String>,
    wrong: &'static str,
}

pub fn json(text: &str) -> String {
    let said = match read(text) {
        Ok(place) => Said {
            address: place.address(),
            share: place.share_address(),
            inside: place.inside().to_vec(),
            server: place.server,
            wrong: "",
        },
        Err(why) => Said {
            address: String::new(),
            share: String::new(),
            server: String::new(),
            inside: Vec::new(),
            wrong: why.text(),
        },
    };
    serde_json::to_string(&said).unwrap_or_default()
}

/// What to say about it, in two lines, when macOS hasn't connected to this address. Nothing: somebody has closed its question.
pub fn refused_by_macos(status: i32, text: &str) -> String {
    let (Some(why), Ok(place)) = (Refused::of_macos(status), read(text)) else {
        return String::new();
    };
    let (title, more) = why.says(&place);
    format!("{title}\n{more}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn kept(text: &str) -> Result<String, Wrong> {
        read(text).map(|p| p.to_keep())
    }

    #[test]
    fn every_way_to_write_a_share() {
        let want = Ok("smb://attic.local/photos".to_string());
        for text in [
            "smb://attic.local/photos",
            "  SMB://attic.local/photos/ ",
            "cifs://attic.local//photos",
            "attic.local/photos",
            "//attic.local/photos",
            r"\\attic.local\photos",
            r"\\attic.local\photos\",
            "smb://robin@attic.local/photos",
            "smb://WORKGROUP;robin:secret@attic.local/photos",
        ] {
            assert_eq!(kept(text), want, "{text}");
        }
        assert_eq!(
            kept("attic"),
            Ok("smb://attic".into()),
            "the system asks which share"
        );
        assert_eq!(
            kept("smb://10.0.0.7:4450/a%20b"),
            Ok("smb://10.0.0.7:4450/a%20b".into())
        );
        assert_eq!(kept("smb://[fe80::1]/x"), Ok("smb://[fe80::1]/x".into()));
        let found = "smb://My%20Attic._smb._tcp.local/Fotos%20f%C3%BCr%20alle";
        assert_eq!(kept(found), Ok(found.into()));
    }

    #[test]
    fn a_share_is_what_windows_connects_to() {
        for (text, share) in [
            (r"\\attic\photos\2024\May", r"\\attic\photos\"),
            (r"\\attic\photos", r"\\attic\photos\"),
            (
                r"\\attic@8123\DavWWWRoot\photos\May",
                r"\\attic@8123\DavWWWRoot\photos\",
            ),
            (r"\\attic@SSL\davwwwroot", r"\\attic@SSL\davwwwroot\"),
            (r"\\attic@8123\photos\May", r"\\attic@8123\photos\"),
        ] {
            assert_eq!(read(text).unwrap().share_for_windows(), share);
        }
    }

    /// Windows writes a web server's port after an `@`, where every other address has a name before it.
    #[test]
    fn a_port_after_an_at_is_only_in_windows_own_form() {
        for (text, name) in [
            (r"\\attic@8123\DavWWWRoot\photos\May 2024", "attic"),
            (r"\\attic.local@SSL@8443\photos", "attic.local"),
            (r"\\attic@ssl\photos", "attic"),
        ] {
            let place = read(text).unwrap();
            assert_eq!((place.server_name(), &place.user), (name, &None), "{text}");
            assert_eq!(place.for_windows(), text);
            // And so it is after it was kept.
            let again = read(&place.to_keep()).unwrap();
            assert_eq!(again.for_windows(), text, "{}", place.to_keep());
            assert!(again == place);
            let (title, _) = Refused::NotLetIn.says(&place);
            assert!(
                title.contains(&format!("\u{201c}{name}\u{201d}")),
                "{title}"
            );
        }
        for (text, user, server) in [
            (r"\\robin@attic\photos", "robin", "attic"),
            ("smb://robin@8123/photos", "robin", "8123"),
            ("robin@8123/photos", "robin", "8123"),
        ] {
            let place = read(text).unwrap();
            let who = place.user.as_deref();
            assert_eq!((who, &*place.server), (Some(user), server), "{text}");
            assert!(!place.to_keep().contains("robin"));
        }
        for text in [r"\\@8123\photos", "smb://%408123/x", "smb://attic%40x/y"] {
            assert_eq!(kept(text), Err(Wrong::NoServer), "{text}");
        }
    }

    #[test]
    fn a_path_of_windows_says_whether_its_on_a_server() {
        let of = |path: &str| Place::of_windows_path(path).map(|p| p.to_keep());
        let want = Some("smb://attic/photos/2024".to_string());
        assert_eq!(of(r"\\attic\photos\2024"), want);
        assert_eq!(of(r"\\?\UNC\attic\photos\2024"), want);
        assert_eq!(of(r"\\?\unc\attic\photos\2024\"), want);
        assert_eq!(of(r"\\a\b"), Some("smb://a/b".into()));
        assert_eq!(of(r"\\ö\ü"), Some("smb://%C3%B6/%C3%BC".into()));
        for path in [
            r"C:\photos\2024",
            r"\\?\C:\photos\2024",
            r"\\.\PhysicalDrive0",
            r"\\?\Volume{1}\x",
            r"\\attic",
            r"\\attic\",
            r"\photos\2024\May",
            "/home/robin/photos",
            r"\\",
            "ä\u{20ac}\u{20ac}ä",
            "",
        ] {
            assert_eq!(of(path), None, "{path}");
        }
    }

    #[test]
    fn a_name_is_for_the_system_and_a_password_for_nobody() {
        let place = read("smb://robin:se%40cret@attic/photos/2024/may").unwrap();
        assert_eq!(place.address(), "smb://robin@attic/photos/2024/may");
        assert_eq!(place.share_address(), "smb://robin@attic/photos");
        assert_eq!((place.share(), place.inside().len()), (Some("photos"), 2));
        assert_eq!(place.for_windows(), r"\\attic\photos\2024\may");
        let all = format!("{place:?} {} {}", place.address(), place.to_keep());
        assert!(!all.contains("cret") && !place.to_keep().contains("robin"));
        assert!(!format!("{place:?}").contains("robin"));
    }

    #[test]
    fn what_is_no_address() {
        for text in [
            "",
            "   ",
            "smb://",
            "smb:///photos",
            "//",
            r"\\",
            "smb://a b:x/",
            "smb://attic:no/x",
            "smb://at<tic/x",
            "smb://attic/../etc",
            "smb://attic/a%2F..%2Fb",
            "smb://attic/%00",
            "smb://attic/%FF",
            "smb:// attic/x",
            "...",
            "smb://%61%0Ab/x",
        ] {
            assert_eq!(kept(text), Err(Wrong::NoServer), "{text:?}");
        }
        for text in [
            "https://example.com/x",
            "file:///etc",
            "javascript://x",
            "gopher://x/y",
        ] {
            assert_eq!(kept(text), Err(Wrong::NotHere), "{text}");
        }
        assert_eq!(
            kept(&format!("attic/{}", "x".repeat(LONGEST))),
            Err(Wrong::NoServer)
        );
    }

    #[test]
    fn in_the_address_bar_a_path_stays_a_path() {
        for text in [
            "/Users/robin",
            "attic/photos",
            "//attic/photos",
            "~/x",
            "smb",
            "smb:",
            "https://a.b",
            "C:\\x",
            "",
        ] {
            assert!(!is_address(text), "{text}");
        }
        assert!(is_address(" smb://attic/photos") && is_address("SFTP://attic"));
        assert_eq!(is_address(r"\\attic\photos"), !cfg!(windows));
    }

    #[test]
    fn each_trouble_has_its_words() {
        let place = read("smb://attic.local/photos").unwrap();
        assert_eq!(Refused::of_macos(-128), None);
        assert_eq!(Refused::of_windows(1223), None);
        let (title, more) = Refused::of_macos(65).unwrap().says(&place);
        assert_eq!(title, "Can't reach \u{201c}attic.local\u{201d}");
        assert!(more.contains("turned on"));
        assert_eq!(Refused::of_windows(1326), Some(Refused::NotLetIn));
        assert_eq!(Refused::of_macos(2), Some(Refused::NoShare));
        assert_eq!(Refused::of_macos(-9999), Some(Refused::Other));
    }

    proptest! {
        #[test]
        fn any_text_is_read_without_a_fall(text in "\\PC{0,60}") {
            _ = (is_address(&text), Place::of_windows_path(&text));
            _ = Place::of_windows_path(&format!(r"\\{text}"));
            if let Ok(place) = read(&text) {
                // What's kept reads as the same place, and as often as somebody likes.
                let again = read(&place.to_keep()).unwrap();
                prop_assert_eq!(again.to_keep(), place.to_keep());
                prop_assert_eq!(read(&place.address()).unwrap().address(), place.address());
            }
        }

        #[test]
        fn a_folder_keeps_its_name(name in "[^/\\\\\\pC]{1,30}") {
            prop_assume!(name != "." && name != "..");
            let mut text = String::from("smb://attic/");
            encode(&name, &mut text);
            let place = read(&text).unwrap();
            prop_assert_eq!(place.share(), Some(&*name));
        }
    }

    /// What the Mac's sheet reads. A password goes nowhere, not even to the system: it asks.
    #[test]
    fn a_host_gets_the_share_and_the_folders_in_it() {
        let said: serde_json::Value = serde_json::from_str(&json(
            "smb://robin:secret@attic.local/photos/2024/Spring Trip",
        ))
        .unwrap();
        assert_eq!(said["share"], "smb://robin@attic.local/photos");
        assert_eq!(said["server"], "attic.local");
        assert_eq!(said["inside"], serde_json::json!(["2024", "Spring Trip"]));
        assert_eq!(said["wrong"], "");
        assert!(!said.to_string().contains("secret"));
        let none: serde_json::Value = serde_json::from_str(&json("")).unwrap();
        assert!(none["share"] == "" && none["wrong"] != "");
    }

    #[test]
    fn what_macos_says_is_told_in_two_lines() {
        let away = refused_by_macos(60, "smb://cellar.local/scans");
        let (title, more) = away.split_once('\n').unwrap();
        assert!(title.contains("cellar.local") && !more.is_empty() && !more.contains('\n'));
        // Somebody has closed the question.
        assert_eq!(refused_by_macos(89, "smb://cellar.local/scans"), "");
        assert_eq!(refused_by_macos(-128, "smb://cellar.local/scans"), "");
    }
}
