//! The one archive classifier (task #102). Every "is this an archive, and which
//! kind?" question routes through [`archive_kind`] — the shells' `is_archive`
//! predicates and `scan::open_archive`'s dispatch previously each hand-rolled a
//! `zip|7z` extension check and only agreed by luck.

use std::path::Path;

/// An archive format the app opens as a playlist, and which access model its
/// open uses (see [`ArchiveKind::eager`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveKind {
    /// ZIP — lazy per-entry random access ([`crate::ZipSource`]).
    Zip,
    /// 7-Zip — eager decode-to-RAM ([`crate::SevenZSource`]).
    SevenZ,
    /// Plain (uncompressed) tar — lazy: headers sit at known offsets, so the
    /// index pass seeks over file data and `bytes(i)` is an open + seek + read.
    Tar,
    /// `.tar.gz` / `.tgz` — one solid DEFLATE stream: eager, like solid 7z.
    TarGz,
    /// `.tar.bz2` / `.tbz2` / `.tbz` — solid bzip2 stream: eager.
    TarBz2,
    /// `.tar.zst` / `.tzst` — solid zstd stream: eager.
    TarZst,
    /// `.tar.xz` / `.txz` — solid xz stream: eager.
    TarXz,
    /// RAR5 (`.rar`, and `.cbr` comic books = RAR renamed) — mixed: non-solid
    /// entries decode lazily per entry, solid groups are eagerly decoded at
    /// open ([`crate::RarSource`]). Solidness is a property of the archive,
    /// not the suffix, so the open handles both.
    Rar,
    /// A disc image, `.iso` (task #421): lazy, as the files lie in it whole ([`crate::DiscImage`]).
    Disc,
    /// StuffIt, the classic Mac's archives (`.sit`, `.sea`, and `.hqx` around them, task #423): lazy, as every fork is
    /// packed by itself ([`crate::SitSource`]). Only what's inside BinHex is held in memory.
    StuffIt,
}

impl ArchiveKind {
    /// Whether opening this kind decompresses the whole archive into RAM up
    /// front (the RAM-budget model), rather than serving entries lazily (ZIP's
    /// central directory, plain tar's header index).
    pub fn eager(&self) -> bool {
        // Rar counts as eager: whether a given .rar is solid is only knowable
        // after the container scan, so budget/progress plumbing must be there.
        // StuffIt does for the same reason: what's inside BinHex is held in memory,
        // and only the open knows whether a file is that.
        !matches!(
            self,
            ArchiveKind::Zip | ArchiveKind::Tar | ArchiveKind::Disc
        )
    }

    /// Whether the open must run off the event loop (the worker thread with the
    /// progress + Cancel dialog). Distinct from [`eager`](ArchiveKind::eager) —
    /// access model and open *scheduling* are different concepts: a plain tar is
    /// lazy, but its index pass is still O(entries) of file I/O and can stall
    /// for seconds on a huge or network-mounted archive.
    pub fn background_open(&self) -> bool {
        !matches!(self, ArchiveKind::Zip)
    }

    /// The format's display name — what the viewer shows on an archive "door"
    /// tile and in the details panel (task #104). Names the **container**, not
    /// the suffix it arrived under, so a `.cbz` reads "ZIP" (it is one) exactly
    /// as a video's `.m4v` reads "MP4".
    pub fn name(self) -> &'static str {
        match self {
            ArchiveKind::Zip => "ZIP",
            ArchiveKind::SevenZ => "7z",
            ArchiveKind::Tar => "TAR",
            ArchiveKind::TarGz => "TAR.GZ",
            ArchiveKind::TarBz2 => "TAR.BZ2",
            ArchiveKind::TarZst => "TAR.ZST",
            ArchiveKind::TarXz => "TAR.XZ",
            ArchiveKind::Rar => "RAR",
            ArchiveKind::Disc => "ISO",
            ArchiveKind::StuffIt => "StuffIt",
        }
    }

    /// What its card and Details call it.
    pub fn title(self) -> String {
        match self {
            ArchiveKind::Disc => "Disc Image".into(),
            kind => format!("{} Archive", kind.name()),
        }
    }

    /// [`title`](Self::title) for the file at `path`. A `.hqx` is a BinHex file, whatever is in it: a StuffIt archive, or
    /// one picture that somebody mailed, which a card called "StuffIt Archive" (seen in the test Mac, 2027-01-02).
    pub fn title_at(self, path: &Path) -> String {
        match self.is_binhex(path) {
            true => "BinHex File".into(),
            false => self.title(),
        }
    }

    /// Whether the file at `path`, which is of this kind, is BinHex by its name.
    pub fn is_binhex(self, path: &Path) -> bool {
        let ending = path.extension().and_then(|e| e.to_str());
        self == ArchiveKind::StuffIt && ending.is_some_and(|e| e.eq_ignore_ascii_case("hqx"))
    }
}

/// Classify `path` as an archive we open as a playlist, or `None`.
///
/// Case-insensitive, and aware of the double extensions `Path::extension()`
/// misses: `.tar.gz` reports `gz`, so the compression suffix is checked first
/// and the remaining stem must end in `.tar`. A bare `photo.jpg.gz` is `None` —
/// single compressed images are a separate (phase 5) feature, and offering a
/// file we then refuse would be worse than not matching it.
///
/// A name that says nothing isn't the end of it: an old Mac's archive has no ending, as the Mac knew a file by its type.
/// What the app has found by a look into such a file counts here too ([`archives_known_by_a_look`]), so that whoever
/// opens an archive by its path opens that one as what it is.
pub fn archive_kind(path: &Path) -> Option<ArchiveKind> {
    by_its_name(path).or_else(|| KNOWN_BY_A_LOOK.get().and_then(|known| known(path)))
}

/// What the app has found by looking into files: see [`archives_known_by_a_look`].
static KNOWN_BY_A_LOOK: std::sync::OnceLock<fn(&Path) -> Option<ArchiveKind>> =
    std::sync::OnceLock::new();

/// The app says which files it has found to be archives by a look into them, though their names don't say so. It's a
/// question to what the app keeps in memory: `known` asks no disk, as [`archive_kind`] is asked where nobody may.
///
/// Said once. Saying it again changes nothing.
pub fn archives_known_by_a_look(known: fn(&Path) -> Option<ArchiveKind>) {
    let _ = KNOWN_BY_A_LOOK.set(known);
}

fn by_its_name(path: &Path) -> Option<ArchiveKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "zip" => ArchiveKind::Zip,
        // Comic-book archives are plain archives renamed: .cbz = ZIP, .cbr = RAR.
        "cbz" => ArchiveKind::Zip,
        "7z" => ArchiveKind::SevenZ,
        "rar" | "cbr" => ArchiveKind::Rar,
        "tar" => ArchiveKind::Tar,
        "iso" => ArchiveKind::Disc,
        // A `.sea` unpacked itself on a Mac, and a `.hqx` is a Mac's file as text for mail. What's inside says the rest.
        "sit" | "sea" | "hqx" => ArchiveKind::StuffIt,
        // Once somebody has looked into it.
        "bin" => match crate::RawBin::known(path)? {
            crate::RawBin::Disc => ArchiveKind::Disc,
            crate::RawBin::Song(_) => return None,
            crate::RawBin::StuffIt => ArchiveKind::StuffIt,
        },
        "tgz" => ArchiveKind::TarGz,
        "tbz2" | "tbz" => ArchiveKind::TarBz2,
        "tzst" => ArchiveKind::TarZst,
        "txz" => ArchiveKind::TarXz,
        "gz" if stem_is_tar(path) => ArchiveKind::TarGz,
        "bz2" if stem_is_tar(path) => ArchiveKind::TarBz2,
        "zst" if stem_is_tar(path) => ArchiveKind::TarZst,
        "xz" if stem_is_tar(path) => ArchiveKind::TarXz,
        _ => return None,
    })
}

/// Whether `path` is named like a photo library: Photos', iPhoto's or Aperture's. It's a folder on
/// disk, but it belongs to its app. Its files have made-up names, sit beside smaller copies of
/// themselves and are listed in a database that goes wrong when one is moved.
pub fn is_photo_library(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        [
            "photoslibrary",
            "photolibrary",
            "migratedphotolibrary",
            "aplibrary",
            "migratedaplibrary",
        ]
        .iter()
        .any(|library| e.eq_ignore_ascii_case(library))
    })
}

/// The photo library that `path` is, or is in. Blaze never changes anything there.
pub fn photo_library_of(path: &Path) -> Option<&Path> {
    path.ancestors().find(|p| is_photo_library(p))
}

/// Whether the path minus its final extension ends in `.tar` (so `a.tar.gz`
/// matches but `photo.jpg.gz` does not), case-insensitively.
fn stem_is_tar(path: &Path) -> bool {
    path.file_stem()
        .map(Path::new)
        .and_then(|s| s.extension())
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("tar"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(p: &str) -> Option<ArchiveKind> {
        archive_kind(Path::new(p))
    }

    #[test]
    fn classifies_the_double_extension_matrix() {
        use ArchiveKind::*;
        for (path, want) in [
            ("a.zip", Zip),
            ("a.cbz", Zip),
            ("a.7z", SevenZ),
            ("a.rar", Rar),
            ("a.cbr", Rar),
            ("a.tar", Tar),
            ("a.tar.gz", TarGz),
            ("a.tgz", TarGz),
            ("a.tar.bz2", TarBz2),
            ("a.tbz2", TarBz2),
            ("a.tbz", TarBz2),
            ("a.tar.zst", TarZst),
            ("a.tzst", TarZst),
            ("a.tar.xz", TarXz),
            ("a.txz", TarXz),
        ] {
            assert_eq!(kind(path), Some(want), "{path}");
        }
    }

    #[test]
    fn a_photo_library_is_known_by_name_and_so_is_everything_in_it() {
        for name in [
            "Photos Library.photoslibrary",
            "OLD.PhotosLibrary",
            "iPhoto Library.photolibrary",
            "iPhoto Library.migratedphotolibrary",
            "Aperture Library.aplibrary",
        ] {
            let library = Path::new("Pictures").join(name);
            assert!(is_photo_library(&library), "{name}");
            assert_eq!(photo_library_of(&library), Some(library.as_path()));
            let inside = library.join("originals/3/3F2A.jpeg");
            assert!(!is_photo_library(&inside));
            assert_eq!(photo_library_of(&inside), Some(library.as_path()));
        }
        for path in [
            "Pictures",
            "Pictures/a.jpg",
            "photoslibrary",
            "x.photoslibrary.zip",
        ] {
            assert_eq!(photo_library_of(Path::new(path)), None, "{path}");
        }
    }

    #[test]
    fn classification_is_case_insensitive() {
        use ArchiveKind::*;
        for (path, want) in [
            ("A.ZIP", Zip),
            ("photos.TAR", Tar),
            ("photos.tar.GZ", TarGz),
            ("photos.TAR.gz", TarGz),
            ("photos.Tar.Bz2", TarBz2),
            ("photos.TGZ", TarGz),
        ] {
            assert_eq!(kind(path), Some(want), "{path}");
        }
    }

    #[test]
    fn non_archives_and_bare_compressed_files_are_none() {
        for path in [
            "photo.jpg",
            "notes.txt",
            "noext",
            // Bare compressed single files: phase 5, not archives today.
            "photo.jpg.gz",
            "drawing.svgz",
            "data.bz2",
            "big.zst",
            "log.xz",
            "a.gz",
            // Only the FINAL extension pair counts.
            "a.tar.gz.txt",
            // A file literally named "tar.gz" has stem "tar" with no inner
            // extension — nothing says it is a tarball.
            "tar.gz",
        ] {
            assert_eq!(kind(path), None, "{path}");
        }
    }

    #[test]
    fn dotted_names_still_resolve_the_inner_tar() {
        // Extra dots in the stem must not confuse the `.tar` check.
        assert_eq!(kind("trip.2024.tar.gz"), Some(ArchiveKind::TarGz));
        assert_eq!(kind("trip.2024.jpg.gz"), None);
    }

    #[test]
    fn eagerness_matches_the_access_model() {
        use ArchiveKind::*;
        for k in [Zip, Tar] {
            assert!(!k.eager(), "{k:?} is lazy");
        }
        for k in [SevenZ, TarGz, TarBz2, TarZst, TarXz, Rar] {
            assert!(k.eager(), "{k:?} is eager");
        }
    }

    #[test]
    fn every_kind_but_zip_opens_in_the_background() {
        use ArchiveKind::*;
        assert!(!Zip.background_open(), "zip stays the cheap sync open");
        for k in [SevenZ, Tar, TarGz, TarBz2, TarZst, TarXz, Rar] {
            assert!(k.background_open(), "{k:?} opens off-thread");
        }
    }
}
