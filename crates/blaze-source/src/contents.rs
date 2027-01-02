//! What's in an archive, by its own table of contents (task #419): names and sizes, and nothing is unpacked. For the card that stands in for an archive in its folder.
//!
//! A compressed tar has no such table. Its names are all through it, so it isn't asked.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use crate::packed_song::Listed;
use crate::{ArchiveKind, OpenError, OpenProgress};

/// A card has room for a few names. An archive with more files than this has other things to say than their number.
const MOST: u64 = 300_000;

/// Why there's no list of a ZIP. Only one whose table of contents makes no sense is damaged, and not one that can't be opened just now, or that has too many files.
fn why_no_list(path: &Path) -> OpenError {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) => return OpenError::Io(e),
    };
    match crate::zip_directory(&mut BufReader::new(file)) {
        Some(table) if table.entries > MOST => {
            OpenError::Io(std::io::Error::other("it has too many files for a card"))
        }
        _ => OpenError::Corrupt("its table of contents can't be read".into()),
    }
}

/// One small file at the top of a ZIP, found by its name without regard to case: its bytes, if
/// it's there, isn't encrypted and has no more than `most`. For a `FILE_ID.DIZ`, the few lines
/// that say what an archive is (task #173).
///
/// Reads the ZIP's table of contents and that one file, so only on a worker. Nothing else in
/// the ZIP is unpacked, and of a file that turns out larger than its entry says, no more than
/// `most` bytes are. A ZIP whose end says that it has more than `most_entries` entries,
/// folders and all, isn't gone through: that's asked before anything else is read.
pub fn zip_small_file(path: &Path, name: &str, most: u64, most_entries: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut file = BufReader::new(File::open(path).ok()?);
    if crate::zip_directory(&mut file)?.entries > MOST.min(most_entries) {
        return None;
    }
    let mut archive = zip::ZipArchive::new(file).ok()?;
    let is_it = |index: &usize| {
        let entry = archive.name_for_index(*index).and_then(Result::ok);
        entry.is_some_and(|entry| crate::normalize_entry_name(&entry).eq_ignore_ascii_case(name))
    };
    let index = (0..archive.len()).find(is_it)?;
    // An encrypted one isn't opened without its password, which nobody is asked for here.
    let entry = archive.by_index(index).ok()?;
    if entry.is_dir() || entry.size() > most {
        return None;
    }
    let mut bytes = Vec::new();
    entry.take(most + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= most).then_some(bytes)
}

impl ArchiveKind {
    /// Whether what's in one can be said without unpacking it.
    pub fn has_contents(self) -> bool {
        use ArchiveKind::*;
        match self {
            Zip | SevenZ | Tar | Rar | Disc | StuffIt => true,
            TarGz | TarBz2 | TarZst | TarXz => false,
        }
    }
}

/// The files in an archive, without folders and without what macOS leaves in one. [`OpenError::PasswordRequired`] when even the names are encrypted. It reads the disk, so
/// only on a worker. `progress` can call it off.
///
/// `shows` is the app's rule for which endings it shows. The names are the ones the viewer has for its items once the
/// archive is open, and for one kind that takes the rule: in a StuffIt archive a file that's known by its Mac type alone
/// is called by that type's ending, where the app shows it (`Sunset` is `Sunset.pict`).
pub fn contents(
    path: &Path,
    kind: ArchiveKind,
    shows: &dyn Fn(&str) -> bool,
    progress: &OpenProgress,
) -> Result<Vec<Listed>, OpenError> {
    let plain = |(name, size)| Listed {
        name,
        size,
        encrypted: false,
    };
    let nothing = |_: &str| false;
    let files: Vec<Listed> = match kind {
        ArchiveKind::Zip => crate::zip_list(path, MOST).ok_or_else(|| why_no_list(path))?,
        ArchiveKind::SevenZ => crate::seven_z_list(path)?.into_iter().map(plain).collect(),
        ArchiveKind::Tar => {
            let tar = crate::TarSource::open_tar(path, nothing, Some(progress))?;
            tar.listed().map(plain).collect()
        }
        ArchiveKind::Rar => {
            // Nothing is wanted, so nothing is decoded.
            let rar = crate::RarSource::open(path, nothing, Some(progress), 0, None)?;
            rar.listed().map(plain).collect()
        }
        ArchiveKind::StuffIt => {
            // No fork is read for it. What's inside BinHex has to be unwrapped to be listed at all. The rule for what
            // the app shows is passed on, as the names depend on it.
            let shows = |ending: &str| shows(ending);
            let sit = crate::SitSource::open(path, shows, Some(progress), crate::stuffit::TO_LIST)?;
            sit.listed().map(plain).collect()
        }
        ArchiveKind::Disc => {
            let file = BufReader::new(File::open(path)?);
            crate::disc_image::listed(file, Some(progress))?
                .into_iter()
                .map(plain)
                .collect()
        }
        _ => {
            return Err(OpenError::Unsupported(
                "It has no table of contents.".into(),
            ))
        }
    };
    let ours = |f: &Listed| crate::archive_item(&f.name, &|_| true);
    // As the viewer has them. Written by an old Windows program, with backslashes, every file was in the list twice: once in its folder, and once by its whole name (Fabio, 2026-12-31).
    let named = |f: Listed| Listed {
        name: crate::normalize_entry_name(&f.name),
        ..f
    };
    Ok(files.into_iter().filter(ours).map(named).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// A small file at the top of a ZIP is found whatever its case. One in a folder isn't
    /// it, nor one that's too large or encrypted, and no other file is unpacked for it.
    #[test]
    fn a_small_file_at_the_top_of_a_zip_is_read_by_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let zip_of = |name: &str, files: &[(&str, &[u8])], password: Option<&str>| {
            let path = dir.path().join(name);
            let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
            for (name, bytes) in files {
                let how = zip::write::SimpleFileOptions::default();
                let how = match password {
                    Some(password) => how.with_aes_encryption(zip::AesMode::Aes256, password),
                    None => how,
                };
                zip.start_file(*name, how).unwrap();
                zip.write_all(bytes).unwrap();
            }
            zip.finish().unwrap();
            path
        };
        let big = vec![b'x'; 5000];
        let pack = zip_of(
            "pack.zip",
            &[
                ("sub/FILE_ID.DIZ", b"another"),
                ("art.ans", &big),
                ("File_Id.Diz", b"a pack of art"),
            ],
            None,
        );
        assert_eq!(
            zip_small_file(&pack, "file_id.diz", 4096, u64::MAX).unwrap(),
            b"a pack of art"
        );
        assert_eq!(
            zip_small_file(&pack, "FILE_ID.DIZ", 13, u64::MAX).unwrap(),
            b"a pack of art"
        );
        assert_eq!(
            zip_small_file(&pack, "FILE_ID.DIZ", 12, u64::MAX),
            None,
            "one byte too many"
        );
        assert_eq!(zip_small_file(&pack, "art.ans", 4096, u64::MAX), None);
        assert_eq!(zip_small_file(&pack, "nothing.diz", 4096, u64::MAX), None);
        // Written by an old Windows program, with a backslash before it.
        let old = zip_of("old.zip", &[("\\FILE_ID.DIZ", b"from DOS")], None);
        assert_eq!(
            zip_small_file(&old, "file_id.diz", 4096, u64::MAX).unwrap(),
            b"from DOS"
        );
        let only_inside = zip_of("inside.zip", &[("sub/FILE_ID.DIZ", b"another")], None);
        assert_eq!(
            zip_small_file(&only_inside, "file_id.diz", 4096, u64::MAX),
            None
        );
        let locked = zip_of("locked.zip", &[("FILE_ID.DIZ", b"a secret")], Some("pw"));
        assert_eq!(zip_small_file(&locked, "file_id.diz", 4096, u64::MAX), None);
        assert_eq!(
            zip_small_file(&dir.path().join("gone.zip"), "file_id.diz", 4096, u64::MAX),
            None
        );
        let no_zip = dir.path().join("not.zip");
        std::fs::write(&no_zip, b"FILE_ID.DIZ is only mentioned here").unwrap();
        assert_eq!(zip_small_file(&no_zip, "file_id.diz", 4096, u64::MAX), None);
        // The pack has three entries: with room for two only, it isn't gone through.
        assert!(zip_small_file(&pack, "file_id.diz", 4096, 3).is_some());
        assert_eq!(zip_small_file(&pack, "file_id.diz", 4096, 2), None);
    }

    /// The same three files in each kind of archive that can say so.
    #[test]
    fn every_table_of_contents_says_the_same() {
        let dir = tempfile::tempdir().unwrap();
        let files = [
            ("Trip/a.jpg", 300),
            ("Trip/Rome/b.mp4", 70_000),
            ("read me.txt", 5),
        ];
        let zip_at = dir.path().join("a.zip");
        let mut zip = zip::ZipWriter::new(File::create(&zip_at).unwrap());
        let how = zip::write::SimpleFileOptions::default();
        zip.add_directory("Trip", how).unwrap();
        for (name, size) in files.iter().chain(&[("__MACOSX/Trip/._a.jpg", 9)]) {
            zip.start_file(*name, how).unwrap();
            zip.write_all(&vec![1; *size]).unwrap();
        }
        zip.finish().unwrap();
        let tar_at = dir.path().join("a.tar");
        let mut tar = tar::Builder::new(File::create(&tar_at).unwrap());
        for (name, size) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(size as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, name, &vec![1; size][..])
                .unwrap();
        }
        tar.finish().unwrap();
        let progress = OpenProgress::new();
        for path in [zip_at, tar_at] {
            let kind = crate::archive_kind(&path).unwrap();
            assert!(kind.has_contents());
            let mut all: Vec<_> = contents(&path, kind, &|_| false, &progress)
                .unwrap()
                .into_iter()
                .map(|f| (f.name, f.size as usize))
                .collect();
            all.sort();
            let mut files = files.map(|(n, s)| (n.to_string(), s));
            files.sort();
            assert_eq!(all, files, "{kind:?}");
        }
        let gz = dir.path().join("a.tar.gz");
        std::fs::write(&gz, b"").unwrap();
        assert!(contents(&gz, ArchiveKind::TarGz, &|_| false, &progress).is_err());
        assert!(!ArchiveKind::TarGz.has_contents());
        let bad = dir.path().join("bad.zip");
        std::fs::write(&bad, b"no zip").unwrap();
        for kind in [
            ArchiveKind::Zip,
            ArchiveKind::SevenZ,
            ArchiveKind::Rar,
            ArchiveKind::Disc,
        ] {
            assert!(
                contents(&bad, kind, &|_| false, &progress).is_err(),
                "{kind:?}"
            );
        }
    }

    /// Whatever the viewer shows of an archive is in this list by the same name, or Browse has it twice.
    #[test]
    fn names_are_the_viewers_names() {
        use crate::ItemSource;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.zip");
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for name in [
            r"win\dir\p.jpg",
            "/abs.jpg",
            "./here.jpg",
            r"C:\drive.jpg",
            "in/a.jpg",
        ] {
            zip.start_file(name, options).unwrap();
            std::io::Write::write_all(&mut zip, b"x").unwrap();
        }
        zip.finish().unwrap();
        let is_jpg = |ext: &str| ext == "jpg";
        let viewer = crate::ZipSource::open(&path, None, is_jpg).unwrap();
        let progress = OpenProgress::default();
        let list = contents(&path, ArchiveKind::Zip, &|_| false, &progress).unwrap();
        let mut list: Vec<&str> = list.iter().map(|f| &*f.name).collect();
        let mut shown: Vec<&str> = (0..viewer.len()).map(|i| viewer.name(i)).collect();
        list.sort_unstable();
        shown.sort_unstable();
        assert_eq!(list, shown);
        assert!(
            list.contains(&"win/dir/p.jpg") && list.contains(&"abs.jpg"),
            "{list:?}"
        );
    }
}
