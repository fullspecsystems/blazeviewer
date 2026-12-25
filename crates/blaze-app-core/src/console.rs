//! What goes to the console about someone's files.
//!
//! A message there is for whoever started Blaze in a terminal and reads along. Started any other way, the
//! messages may be kept: a Linux desktop puts them in the system's journal, which lasts for months. So
//! outside a terminal none of them says which file it was.

use std::io::IsTerminal;
use std::path::Path;
use std::sync::OnceLock;

fn someone_reads_along() -> bool {
    static TERMINAL: OnceLock<bool> = OnceLock::new();
    *TERMINAL.get_or_init(|| std::io::stderr().is_terminal())
}

/// A file, for a message on the console.
pub fn file<P: AsRef<Path> + ?Sized>(path: &P) -> String {
    said(path.as_ref(), someone_reads_along())
}

/// An error whose text can have a file's name in it.
pub fn reason(why: &str) -> &str {
    match someone_reads_along() {
        true => why,
        false => "(start Blaze in a terminal to see why)",
    }
}

fn said(path: &Path, in_full: bool) -> String {
    if in_full {
        return path.display().to_string();
    }
    // The kind of file is what helps, and says nothing about the person.
    let ext = path.extension().and_then(|e| e.to_str());
    let ext = ext.filter(|e| e.len() <= 5 && e.bytes().all(|b| b.is_ascii_alphanumeric()));
    ext.map_or("a file".into(), |e| {
        format!("a .{} file", e.to_ascii_lowercase())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outside_a_terminal_only_the_kind_is_said() {
        let photo = Path::new("/home/jo/Private/Our wedding.JPG");
        assert_eq!(said(photo, true), "/home/jo/Private/Our wedding.JPG");
        assert_eq!(said(photo, false), "a .jpg file");
        for other in [
            "/p/Letter to Sam",
            "/p/diary.of a year",
            "/p/x.confidential",
        ] {
            assert_eq!(said(Path::new(other), false), "a file");
        }
    }
}
