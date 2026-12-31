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

impl ArchiveKind {
    /// Whether what's in one can be said without unpacking it.
    pub fn has_contents(self) -> bool {
        use ArchiveKind::*;
        match self {
            Zip | SevenZ | Tar | Rar | Disc => true,
            TarGz | TarBz2 | TarZst | TarXz => false,
        }
    }
}

/// The files in an archive, without folders and without what macOS leaves in one. [`OpenError::PasswordRequired`] when even the names are encrypted. It reads the disk, so
/// only on a worker. `progress` can call it off.
pub fn contents(
    path: &Path,
    kind: ArchiveKind,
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
            let mut all: Vec<_> = contents(&path, kind, &progress)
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
        assert!(contents(&gz, ArchiveKind::TarGz, &progress).is_err());
        assert!(!ArchiveKind::TarGz.has_contents());
        let bad = dir.path().join("bad.zip");
        std::fs::write(&bad, b"no zip").unwrap();
        for kind in [
            ArchiveKind::Zip,
            ArchiveKind::SevenZ,
            ArchiveKind::Rar,
            ArchiveKind::Disc,
        ] {
            assert!(contents(&bad, kind, &progress).is_err(), "{kind:?}");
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
        let list = contents(&path, ArchiveKind::Zip, &progress).unwrap();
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
