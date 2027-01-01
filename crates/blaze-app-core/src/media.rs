//! The types of media, as a person tells them apart: photos, videos, audio, documents. For filtering and sorting in Browse
//! (task #260), and later in search.
//!
//! **A new kind of file is a line in [`Media::of`]**, and a new type one more in [`Media::ALL`]. Whatever lists the types asks
//! here, and shows those that occur. So no menu has to be changed for it.
//!
//! It goes by the name and by what's known already. No file is read for it.

use blaze_source::ItemSource;
use serde::{Deserialize, Serialize};

use crate::text_file::names::TextKind;
use crate::video::{item_kind, LibraryItemKind};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Media {
    Photo,
    Video,
    Audio,
    /// PDFs, labels and texts written for a person.
    Document,
    /// What was written for a program.
    Code,
    /// SVG, DXF and DWG.
    Drawing,
    Model,
    /// Archives and discs, which open like folders.
    Archive,
    /// What Blaze can't show. Only Browse lists those, when somebody wants all files (the owner, 2026-12-30).
    Other,
}

impl Media {
    /// In the order a menu lists them.
    pub const ALL: [Media; 9] = [
        Media::Photo,
        Media::Video,
        Media::Audio,
        Media::Document,
        Media::Code,
        Media::Drawing,
        Media::Model,
        Media::Archive,
        Media::Other,
    ];

    pub fn of(source: &dyn ItemSource, item: usize) -> Self {
        Self::of_name(source.name(item), item_kind(source, item))
    }

    /// For a file that's called `name`, once it's known what `kind` it is.
    pub fn of_name(name: &str, kind: LibraryItemKind) -> Self {
        match kind {
            LibraryItemKind::Video(_) => return Media::Video,
            LibraryItemKind::Audio(_) => return Media::Audio,
            LibraryItemKind::Archive(_) | LibraryItemKind::PhotoLibrary => return Media::Archive,
            LibraryItemKind::Text(TextKind::Document) => return Media::Document,
            LibraryItemKind::Text(_) => return Media::Code,
            LibraryItemKind::Image => {}
        }
        let ending = ending(name);
        if blaze_decode::pdf::is_pdf(name) || blaze_decode::is_label(name) {
            Media::Document
        } else if blaze_decode::is_model_extension(ending) {
            Media::Model
        } else if blaze_decode::is_vector_extension(ending) {
            Media::Drawing
        } else {
            Media::Photo
        }
    }

    /// What a menu calls all of them.
    pub fn words(self) -> &'static str {
        match self {
            Media::Photo => "Photos",
            Media::Video => "Videos",
            Media::Audio => "Audio",
            Media::Document => "Documents",
            Media::Code => "Code & Data",
            Media::Drawing => "Drawings",
            Media::Model => "3D Models",
            Media::Archive => "Archives",
            Media::Other => "Other Files",
        }
    }
}

/// A file's ending without the dot, or nothing.
pub(crate) fn ending(name: &str) -> &str {
    let name = name.rsplit('/').next().unwrap_or(name);
    name.rsplit_once('.').map_or("", |(_, ending)| ending)
}

/// Some of the types. None of them stands for no filter at all.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Types(u32);

impl Types {
    pub const ALL: Types = Types((1 << Media::ALL.len()) - 1);

    pub fn has(self, media: Media) -> bool {
        self.0 >> media as u32 & 1 == 1
    }

    #[must_use]
    pub const fn with(self, media: Media, on: bool) -> Self {
        let bit = 1 << media as u32;
        Types(if on { self.0 | bit } else { self.0 & !bit })
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// As a number, for a bridge. What isn't a type is dropped.
    pub fn bits(self) -> u32 {
        self.0
    }

    pub fn from_bits(bits: u32) -> Self {
        Types(bits & ((1 << Media::ALL.len()) - 1))
    }
}

/// How many files there are of each type, in the order of [`Media::ALL`].
pub type Counts = [usize; Media::ALL.len()];

#[cfg(test)]
mod tests {
    use super::*;
    use blaze_source::FsSource;

    #[test]
    fn every_file_has_the_type_a_person_would_say() {
        let files = [
            ("a.jpg", Media::Photo),
            ("a.HEIC", Media::Photo),
            ("a.gif", Media::Photo),
            ("a.dng", Media::Photo),
            ("a.mp4", Media::Video),
            ("a.MKV", Media::Video),
            ("a.mp3", Media::Audio),
            ("a.m4b", Media::Audio),
            ("a.pdf", Media::Document),
            ("a.lbx", Media::Document),
            ("a.svg", Media::Drawing),
            ("a.dxf", Media::Drawing),
            ("a.stl", Media::Model),
            ("a.STEP", Media::Model),
            ("a.zip", Media::Archive),
            ("a.7z", Media::Archive),
            // Scene art is a picture, not a drawing: it has a size of its own.
            ("a.ans", Media::Photo),
            ("a.ICE", Media::Photo),
            ("a.xb", Media::Photo),
        ];
        let source = FsSource::new(files.iter().map(|(n, _)| n.into()).collect());
        for (i, (name, media)) in files.iter().enumerate() {
            if *media == Media::Audio && !crate::audio::enabled() {
                continue; // a build without audio doesn't list them at all
            }
            assert_eq!(Media::of(&source, i), *media, "{name}");
        }
    }

    #[test]
    fn the_numbers_fit_the_list() {
        for (i, media) in Media::ALL.into_iter().enumerate() {
            assert_eq!(media as usize, i);
            let one = Types::default().with(media, true);
            assert!(one.has(media) && !one.is_empty());
            assert_eq!(Types::from_bits(one.bits()), one);
            assert!(one.with(media, false).is_empty());
        }
        assert!(Types::from_bits(1 << 31).is_empty(), "not a type");
    }
}
