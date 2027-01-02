//! A double-click in Browse on a file that Blaze can't show (task #411, the owner on 2026-12-30): somebody is asked before another program gets it, because that
//! program may keep a list of what it had open, and Blaze never does. Programs and scripts are never started from here. Their folder can be shown instead.
//!
//! What a file is goes by its name's ending, like everything in the list, so nothing asks its drive. The host adds what its system says about that ending
//! (`AssocIsDangerous` on Windows, the uniform types on the Mac), and which program would open it.

use std::path::Path;

/// What starts something when it's opened, on any of the systems: a file from Windows can lie on a Mac's drive, and what it would do there isn't Blaze's to try.
const STARTS: &[&str] = &[
    // Windows
    "exe",
    "com",
    "scr",
    "pif",
    "bat",
    "cmd",
    "msi",
    "msp",
    "mst",
    "msix",
    "msixbundle",
    "appx",
    "appxbundle",
    "appinstaller",
    "application",
    "appref-ms",
    "cpl",
    "dll",
    "gadget",
    "hta",
    "inf",
    "ins",
    "isp",
    "job",
    "js",
    "jse",
    "vb",
    "vbe",
    "vbs",
    "ws",
    "wsc",
    "wsf",
    "wsh",
    "ps1",
    "ps1xml",
    "ps2",
    "psc1",
    "psc2",
    "psd1",
    "psm1",
    "msh",
    "msc",
    "reg",
    "rgs",
    "sct",
    "shb",
    "shs",
    "lnk",
    "url",
    "library-ms",
    "search-ms",
    "settingcontent-ms",
    "diagcab",
    "chm",
    "hlp",
    "xll",
    "xlam",
    "xla",
    "wll",
    "ppam",
    "ppa",
    "ade",
    "adp",
    "mde",
    "jnlp",
    // The Mac
    "app",
    "command",
    "tool",
    "terminal",
    "term",
    "workflow",
    "action",
    "shortcut",
    "scpt",
    "scptd",
    "applescript",
    "osax",
    "pkg",
    "mpkg",
    "prefpane",
    "saver",
    "webloc",
    "inetloc",
    "fileloc",
    "ftploc",
    "afploc",
    "mobileconfig",
    "configprofile",
    "kext",
    "plugin",
    "bundle",
    "qlgenerator",
    "wdgt",
    "dylib",
    // Linux, and what runs anywhere
    "desktop",
    "appimage",
    "run",
    "bin",
    "deb",
    "rpm",
    "flatpakref",
    "flatpak",
    "snap",
    "so",
    "sh",
    "bash",
    "zsh",
    "fish",
    "csh",
    "ksh",
    "tcsh",
    "py",
    "pyc",
    "pyw",
    "pyz",
    "pl",
    "rb",
    "php",
    "lua",
    "tcl",
    "tk",
    "jar",
    "class",
    "air",
    "swf",
    "ipa",
    "apk",
    "xpi",
    "crx",
];

/// Whether opening it could start a program. One without an ending is a program on the Mac and on Linux as often as not.
pub(crate) fn starts_something(name: &str) -> bool {
    // Windows leaves out dots and spaces at the end.
    let name = name.trim_end_matches(['.', ' ']);
    match Path::new(name).extension() {
        Some(ending) => STARTS.contains(&ending.to_string_lossy().to_lowercase().as_str()),
        None => true,
    }
}

/// What the host's system says about a file with this ending.
#[derive(Clone, Copy, Debug, Default)]
pub struct Usual<'a> {
    /// The program that it opens with, by the name that people know. `None`: none is set, or it's Blaze itself.
    pub program: Option<&'a str>,
    /// The system knows that opening it starts something, whatever [`starts_something`] says.
    pub starts: bool,
}

/// What's asked. The buttons: `open`, if there is one, Show in Finder or File Explorer, and Cancel. The first one there is goes with Return.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub title: String,
    pub text: String,
    /// "Open in Preview". `None`: it isn't opened from here.
    pub open: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Open,
    /// In Finder or File Explorer.
    Show,
    Cancel,
}

/// What the button says that shows a file there.
pub const SHOW: &str = if cfg!(target_os = "macos") {
    "Show in Finder"
} else if cfg!(target_os = "windows") {
    "Show in File Explorer"
} else {
    "Show in File Manager"
};

/// What the card says that stands in the viewer for such a file (task #452), and its button.
pub(crate) fn card_words(name: &str, usual: Usual) -> (String, Option<String>) {
    let app = crate::APP_NAME;
    let place = SHOW.trim_start_matches("Show in ");
    if usual.starts || starts_something(name) {
        let why = match Path::new(name).extension() {
            Some(_) => "It could start something on this computer.",
            None => "Its name has no ending, so it could be a program.",
        };
        return (
            format!("{why} If you trust it, open it from {place}."),
            None,
        );
    }
    match usual.program {
        Some(program) => (
            format!("{app} can’t show this file. {program} may remember that you opened it."),
            Some(format!("Open in {program}")),
        ),
        None => (
            format!("{app} can’t show this file, and no other app is set to open it. You can choose one in {place}."),
            None,
        ),
    }
}

pub(crate) fn question(path: &Path, usual: Usual) -> Question {
    let app = crate::APP_NAME;
    let whole = crate::engine::file_name_of(&path.to_string_lossy());
    let name = crate::browse_picks::short_to(&whole, 48);
    let place = SHOW.trim_start_matches("Show in ");
    let it = |title: String, text: String, open: Option<String>| Question { title, text, open };
    if usual.starts || starts_something(&whole) {
        return match Path::new(&whole).extension() {
            Some(_) => it(
                format!("{app} doesn’t open programs or scripts"),
                format!("“{name}” could start something on this computer. If you trust it, open it from {place}."),
                None,
            ),
            None => it(
                format!("{app} can’t tell what “{name}” is"),
                format!("Its name has no ending, so it could be a program. If you trust it, open it from {place}."),
                None,
            ),
        };
    }
    match usual.program {
        Some(program) => it(
            format!("Open “{name}” in {program}?"),
            format!("{app} can’t show this file. {program} may remember that you opened it."),
            Some(format!("Open in {program}")),
        ),
        None => it(
            format!("No other app is set to open “{name}”"),
            format!("{app} can’t show this file. You can choose an app for it in {place}."),
            None,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_and_scripts_are_known_by_their_ending() {
        for name in [
            "setup.exe",
            "SETUP.EXE",
            "a.pdf.exe",
            "invoice.pdf .scr",
            "x.exe.",
            "x.exe. .",
            "go.command",
            "Notes.app",
            "link.webloc",
            "a.url",
            "a.lnk",
            "install.sh",
            "tool",
            "Makefile",
            ".profile",
            "x.PS1",
            "disk.pkg",
        ] {
            assert!(starts_something(name), "{name}");
        }
        for name in [
            "notes.txt",
            "a.docx",
            "table.numbers",
            "x.zip",
            "exe.txt",
            "a.command.txt",
            "letter.pages",
            ".hidden.txt",
            "at 10:30.txt",
        ] {
            assert!(!starts_something(name), "{name}");
        }
        let small = STARTS
            .iter()
            .all(|e| *e == e.to_lowercase() && !e.starts_with('.'));
        assert!(small, "they're compared like that");
    }

    #[test]
    fn the_question_names_the_program_and_never_offers_to_start_one() {
        let of = |name: &str, program, starts| {
            question(&Path::new("/x").join(name), Usual { program, starts })
        };
        let notes = of("notes.txt", Some("TextEdit"), false);
        assert_eq!(notes.title, "Open “notes.txt” in TextEdit?");
        assert_eq!(
            notes.text,
            "Blaze Viewer can’t show this file. TextEdit may remember that you opened it."
        );
        assert_eq!(notes.open.as_deref(), Some("Open in TextEdit"));
        assert_eq!(
            of("a.xyz", None, false).title,
            "No other app is set to open “a.xyz”"
        );
        for (name, starts) in [("a.exe", false), ("tool", false), ("odd.txt", true)] {
            let q = of(name, Some("Terminal"), starts);
            assert_eq!(q.open, None, "{name}: {}", q.title);
        }
    }
}
