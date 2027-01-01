//! The text beside a picture that belongs to it: `0001.txt` beside `0001.png`, as in folders for training a model (task #173). Next passes over
//! it, so the Text tab shows it, above the words that are in the picture itself.
//!
//! It's read on a worker, a small part of it, and only for a picture that somebody has stopped at with that tab open.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;

use crate::text_file::encoding::{sniff, Sniffed};

/// A caption is a few lines. Whoever wants to read a book opens it.
const MOST: u64 = 64 << 10;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Caption {
    /// What the file is called.
    pub name: String,
    pub text: String,
    /// The file goes on after this.
    pub more: bool,
}

/// Most drives don't care how it's written. On one that does, a `photo.TxT` is the photo's as well, and is left out of the viewer as that.
const ENDINGS: [&str; 8] = ["txt", "TXT", "Txt", "tXT", "TXt", "TxT", "tXt", "txT"];

impl Caption {
    /// Where it can be, the surest first. Only a file that could own it is asked about (`quick_sort::shares_its_stem`): `report.pdf` and
    /// `report.txt` are two documents.
    fn places(of: &Path) -> Vec<PathBuf> {
        let Some(name) = of.file_name().and_then(|n| n.to_str()) else {
            return Vec::new();
        };
        let stem = crate::quick_sort::shares_its_stem(of)
            .then(|| of.file_stem().and_then(|s| s.to_str()))
            .flatten();
        let names = [Some(name), stem].into_iter().flatten();
        names
            .flat_map(|n| ENDINGS.map(|ending| of.with_file_name(format!("{n}.{ending}"))))
            .collect()
    }

    /// Asks the disk, so only on a worker. Nothing is downloaded for it. `off`: nobody waits for it any more.
    pub fn of(picture: &Path, off: &AtomicBool) -> Option<Caption> {
        let places = Self::places(picture);
        let waited_for = |_: &&PathBuf| !off.load(Ordering::Relaxed);
        places
            .iter()
            .take_while(waited_for)
            .find_map(|p| Self::read(p))
    }

    fn read(at: &Path) -> Option<Caption> {
        // A link leads somewhere that nobody has opened, and doesn't go along with its picture either.
        let about = std::fs::symlink_metadata(at).ok()?;
        if !about.is_file() || crate::browse_counts::in_the_cloud(&about) {
            return None;
        }
        let mut bytes = Vec::new();
        let file = std::fs::File::open(at).ok()?;
        file.take(MOST).read_to_end(&mut bytes).ok()?;
        let more = about.len() > bytes.len() as u64;
        let Sniffed::Text(encoding, mark) = sniff(&bytes, !more) else {
            return None;
        };
        let mut text = encoding.decode(&bytes[mark as usize..]);
        if more {
            // The last sign may be cut in two, and the last line is.
            text.truncate(text.rfind('\n').unwrap_or(text.len()));
        }
        let text = text.replace("\r\n", "\n").trim().to_string();
        let name = at.file_name()?.to_string_lossy().into_owned();
        (!text.is_empty()).then_some(Caption { name, text, more })
    }
}

/// The caption of the picture on the screen, or that it has none.
#[derive(Default)]
pub struct Captions {
    /// The deck's generation and the item that it's about.
    of: Option<(u64, usize)>,
    found: Option<Caption>,
    coming: Option<Coming>,
    /// It may have changed since.
    stale: bool,
    version: u64,
}

/// One that's being looked for. Without it nobody waits any more, and a look that hasn't begun never does: on a slow drive they'd go on long
/// after somebody has left the folder.
struct Coming {
    answer: Receiver<Option<Caption>>,
    off: Arc<AtomicBool>,
}

impl Drop for Coming {
    fn drop(&mut self) {
        self.off.store(true, Ordering::Relaxed);
    }
}

impl Captions {
    pub fn get(&self, of: (u64, usize)) -> Option<&Caption> {
        self.found.as_ref().filter(|_| self.of == Some(of))
    }

    /// Goes up whenever there's another one to show, or none any more.
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn is_reading(&self) -> bool {
        self.coming.is_some()
    }

    /// Another program can have changed it: the tab was closed, or the window was behind others.
    pub fn look_again(&mut self) {
        self.stale = true;
    }

    /// Whether this picture has still to be asked about. From now on, it's the one that the answer is for.
    pub fn is_new(&mut self, of: (u64, usize)) -> bool {
        if self.of == Some(of) {
            // One that's on its way may have read the file before it changed. It's asked once more when that's there.
            return self.coming.is_none() && std::mem::take(&mut self.stale);
        }
        self.version += u64::from(self.found.take().is_some());
        (self.of, self.coming, self.stale) = (Some(of), None, false);
        true
    }

    /// Nobody looks at it any more.
    pub fn leave(&mut self) {
        self.coming = None;
        self.stale = true;
    }

    pub fn wait_for(&mut self, answer: Receiver<Option<Caption>>, off: Arc<AtomicBool>) {
        self.coming = Some(Coming { answer, off });
    }

    /// Takes the answer if it's there.
    pub fn take(&mut self) {
        use std::sync::mpsc::TryRecvError;
        let Some(coming) = &self.coming else {
            return;
        };
        let found = match coming.answer.try_recv() {
            Ok(found) => found,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => None,
        };
        self.coming = None;
        self.version += u64::from(found != self.found);
        self.found = found;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_finds_its_own_text() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        let put = |name: &str, bytes: &[u8]| std::fs::write(at(name), bytes).unwrap();
        put("1.txt", b"  a red boat,\r\nevening \n");
        put("2.png.txt", b"by its whole name");
        put("2.txt", b"by its stem");
        put("plan.txt", b"another document");
        put("3.txt", b"\x00\x01\x02\x03 no text");
        put("4.txt", b" \n ");
        put("5.txt", "caf\u{e9}, \u{65e5}\u{672c}".as_bytes());
        let of =
            |name: &str| Caption::of(&at(name), &AtomicBool::new(false)).map(|c| (c.name, c.text));
        let is = |name: &str, text: &str| Some((name.to_string(), text.to_string()));
        assert_eq!(of("1.png"), is("1.txt", "a red boat,\nevening"));
        assert_eq!(of("2.png"), is("2.png.txt", "by its whole name"));
        assert_eq!(
            of("2.mp4"),
            is("2.txt", "by its stem"),
            "a film has captions, too"
        );
        assert_eq!(of("plan.pdf"), None, "two documents");
        for none in ["3.png", "4.png", "6.png"] {
            assert_eq!(of(none), None, "{none}");
        }
        assert_eq!(of("5.jpg"), is("5.txt", "caf\u{e9}, \u{65e5}\u{672c}"));
    }

    /// It would be read from wherever it leads, and that's a place nobody has opened.
    #[cfg(unix)]
    #[test]
    fn a_link_is_no_caption() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, secret) = (dir.path().join("photos"), dir.path().join("secret.txt"));
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&secret, "nobody has opened this").unwrap();
        std::os::unix::fs::symlink(&secret, folder.join("a.txt")).unwrap();
        let off = AtomicBool::new(false);
        assert_eq!(Caption::of(&folder.join("a.jpg"), &off), None);
        // Nor is one looked for that nobody waits for.
        std::fs::write(folder.join("b.txt"), "b").unwrap();
        assert!(Caption::of(&folder.join("b.jpg"), &off).is_some());
        off.store(true, Ordering::Relaxed);
        assert_eq!(Caption::of(&folder.join("b.jpg"), &off), None);
    }

    #[test]
    fn a_long_one_ends_with_a_whole_line() {
        let dir = tempfile::tempdir().unwrap();
        let line = "words and more words, \u{e9}\u{e9}\u{e9}\n";
        std::fs::write(dir.path().join("a.txt"), line.repeat(9000)).unwrap();
        let caption = Caption::of(&dir.path().join("a.jpg"), &AtomicBool::new(false)).unwrap();
        assert!(caption.more && caption.text.len() <= MOST as usize);
        assert!(caption.text.lines().all(|l| l == line.trim_end()));
    }
}
