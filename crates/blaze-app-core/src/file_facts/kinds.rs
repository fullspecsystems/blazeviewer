//! What a file is called by its ending, for the ones that Blaze doesn't show: "Numbers Spreadsheet" for `.numbers`.
//! The list is for what turns up on a drive from the last forty years, and the names are the ones people know the
//! files by. Where an ending alone misleads, the first bytes correct it ([`by_content`]).

/// Endings, separated by spaces, and what such a file is called. No ending is there twice (a test).
pub(super) const KINDS: &[(&str, &str)] = &[
    ("doc", "Word Document"),
    ("docx", "Word Document"),
    ("docm", "Word Document with Macros"),
    ("dot dotx dotm", "Word Template"),
    ("wpd wp wp5 wp6", "WordPerfect Document"),
    ("wps", "Works Document"),
    ("wri", "Windows Write Document"),
    ("odt", "OpenDocument Text"),
    ("sxw", "OpenOffice Document"),
    ("pages", "Pages Document"),
    ("cwk", "AppleWorks Document"),
    ("sam", "Ami Pro Document"),
    ("lwp", "Word Pro Document"),
    ("hwp", "Hangul Document"),
    ("abw", "AbiWord Document"),
    ("rtf", "Rich Text Document"),
    ("xps oxps", "XPS Document"),
    ("djvu djv", "DjVu Document"),
    ("ps", "PostScript File"),
    ("indd", "InDesign Document"),
    ("qxd qxp", "QuarkXPress Document"),
    ("pmd pm6 p65", "PageMaker Document"),
    ("one", "OneNote Notebook Section"),
    ("vsd vsdx", "Visio Drawing"),
    ("mpp", "Microsoft Project Plan"),
    ("xls", "Excel Spreadsheet"),
    ("xlsx", "Excel Spreadsheet"),
    ("xlsm", "Excel Spreadsheet with Macros"),
    ("xlsb", "Excel Spreadsheet"),
    ("xlt xltx xltm", "Excel Template"),
    ("xla xlam", "Excel Add-In"),
    ("ods", "OpenDocument Spreadsheet"),
    ("numbers", "Numbers Spreadsheet"),
    ("wk1 wk3 wk4 123", "Lotus 1-2-3 Spreadsheet"),
    ("wq1 wb1 wb2 qpw", "Quattro Pro Spreadsheet"),
    ("ppt pps", "PowerPoint Presentation"),
    ("pptx ppsx", "PowerPoint Presentation"),
    ("pptm ppsm", "PowerPoint Presentation with Macros"),
    ("pot potx potm", "PowerPoint Template"),
    ("thmx", "Office Theme"),
    ("odp", "OpenDocument Presentation"),
    ("key", "Keynote Presentation"),
    ("mdb", "Access Database"),
    ("accdb", "Access Database"),
    ("dbf", "dBASE Table"),
    ("fp3 fp5 fp7 fmp12", "FileMaker Database"),
    ("sqlite sqlite3", "SQLite Database"),
    ("pst ost", "Outlook Mailbox"),
    ("msg", "Outlook Message"),
    ("dbx", "Outlook Express Mailbox"),
    ("ai", "Illustrator Drawing"),
    ("eps", "EPS Drawing"),
    ("psb", "Large Photoshop Document"),
    ("cdr", "CorelDRAW Drawing"),
    ("xcf", "GIMP Image"),
    ("psp pspimage", "PaintShop Pro Image"),
    ("sketch", "Sketch Design"),
    ("afphoto", "Affinity Photo Document"),
    ("afdesign", "Affinity Designer Document"),
    ("skp", "SketchUp Model"),
    ("blend", "Blender Scene"),
    ("max", "3ds Max Scene"),
    ("c4d", "Cinema 4D Scene"),
    ("f3d", "Fusion Design"),
    ("swf", "Flash Movie"),
    ("fla", "Flash Project"),
    ("dir dcr dxr", "Director Movie"),
    ("aup aup3", "Audacity Project"),
    ("prproj", "Premiere Pro Project"),
    ("aep", "After Effects Project"),
    ("veg", "Vegas Project"),
    ("imovieproj", "iMovie Project"),
    ("als", "Ableton Live Set"),
    ("band", "GarageBand Project"),
    ("logicx", "Logic Pro Project"),
    ("cpr", "Cubase Project"),
    ("ptx ptf", "Pro Tools Session"),
    ("flp", "FL Studio Project"),
    ("mid midi", "MIDI Song"),
    ("sib", "Sibelius Score"),
    ("mus musx", "Finale Score"),
    ("ttf otf ttc", "Font"),
    ("woff woff2", "Web Font"),
    ("pfb pfm", "PostScript Font"),
    ("fon", "Windows Bitmap Font"),
    ("dmg", "Mac Disk Image"),
    ("vhdx", "Virtual Hard Disk"),
    ("vmdk", "VMware Disk"),
    ("vdi", "VirtualBox Disk"),
    ("bkf", "Windows Backup"),
    ("gho", "Norton Ghost Backup"),
    ("tib tibx", "Acronis Backup"),
    ("cab", "Windows Cabinet"),
    ("sit sitx", "StuffIt Archive"),
    ("arj", "ARJ Archive"),
    ("lzh lha", "LHA Archive"),
    ("ace", "ACE Archive"),
    ("zoo", "ZOO Archive"),
    ("arc", "ARC Archive"),
    ("torrent", "BitTorrent File"),
    ("wad", "Doom Levels"),
    ("nes", "NES Game"),
    ("gb gbc", "Game Boy Game"),
    ("sfc smc", "Super Nintendo Game"),
    ("d64", "Commodore 64 Disk"),
    ("exe", "Windows Program"),
    ("com", "DOS Program"),
    ("scr", "Windows Screen Saver"),
    ("dll", "Windows Library"),
    ("msi", "Windows Installer"),
    ("msix appx", "Windows App"),
    ("lnk", "Windows Shortcut"),
    ("hlp chm", "Windows Help File"),
    ("app", "Mac App"),
    ("pkg mpkg", "Mac Installer"),
    ("deb rpm", "Linux Package"),
    ("appimage", "Linux App"),
    ("jar", "Java Program"),
    ("apk", "Android App"),
    ("ipa", "iPhone App"),
];

/// A name's ending in small letters, without the dot. None for a name without one, or with nothing before it.
pub(super) fn ending_of(name: &str) -> Option<String> {
    let (before, ending) = name.rsplit_once('.')?;
    let fine = !before.is_empty() && !ending.is_empty() && ending.len() <= 12;
    fine.then(|| ending.to_lowercase())
}

/// What the name alone says, at once and without the disk: for the card before anybody has looked into the file.
pub fn kind_by_name(name: &str) -> Option<&'static str> {
    let ending = ending_of(name)?;
    let found = KINDS
        .iter()
        .find(|(endings, _)| endings.split(' ').any(|e| e == ending));
    found.map(|&(_, kind)| kind)
}

/// What the first bytes say, where the ending alone misleads. None: the ending's own name stands.
pub(super) fn by_content(ending: &str, head: &[u8]) -> Option<&'static str> {
    let zip = head.starts_with(b"PK\x03\x04");
    Some(match ending {
        // Keys and certificates have this ending too. Keynote's is a ZIP.
        "key" if !zip => "KEY File",
        // The Wii used it as well.
        "wad" if !head.starts_with(b"IWAD") && !head.starts_with(b"PWAD") => "WAD File",
        // Many a `.doc` was saved as something else by the program that made it.
        "doc" | "dot" if head.starts_with(b"{\\rtf") => "Rich Text Document",
        "doc" | "dot" if head.starts_with(b"\xFFWPC") => "WordPerfect Document",
        _ => return None,
    })
}
