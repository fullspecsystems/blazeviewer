//! Save the current photo's in-RAM rotation to the file, **losslessly** (tasks.json
//! #29): we only rewrite the EXIF **Orientation** tag — the compressed pixel data is
//! left byte-for-byte untouched (no re-encode).
//!
//! The pure parts — composing the new orientation from the file's existing
//! orientation plus the applied quarter-turns ([`compose_orientation`]) and the
//! format-eligibility gate ([`is_orientation_writable`]) — are unit-tested here. The
//! actual EXIF write (atomic temp-write → rename) is the I/O shell ([`write_orientation`]), and
//! [`crate::jpeg_orientation`] changes the bytes.
//!
//! Policy: this **modifies the user's file**, so it only ever runs on an explicit
//! command (File ▸ Save Rotation / `Ctrl+S`), never as a byproduct of viewing — the
//! "modify only on explicit command" boundary documented in CLAUDE.md.

use std::io::Write;
use std::path::Path;

use blaze_render::Rotation;

use crate::export_worker::temp_path;
use crate::file_stamp::FileStamp;
use crate::jpeg_orientation::with_orientation;
use crate::quick_sort::flush_unsupported;

/// Apply one 90° **clockwise** turn to an EXIF orientation (1..=8). The eight
/// orientations split into two 4-cycles under a quarter turn: the rotation-only set
/// `1→6→3→8→1` and the mirrored set `2→7→4→5→2`. Unknown values pass through (treated
/// as `1` = normal by the caller).
fn orientation_cw(o: u8) -> u8 {
    match o {
        1 => 6,
        6 => 3,
        3 => 8,
        8 => 1,
        2 => 7,
        7 => 4,
        4 => 5,
        5 => 2,
        other => other,
    }
}

/// Compose the file's existing EXIF orientation (`base`, 1..=8) with the in-RAM
/// rotation override (clockwise quarter-turns) into the orientation to write back —
/// so the stored pixels stay identical and only the tag changes. A non-1..=8 `base`
/// is treated as `1` (normal). Pure + unit-tested.
pub fn compose_orientation(base: u8, rot: Rotation) -> u8 {
    let mut o = if (1..=8).contains(&base) { base } else { 1 };
    let turns = match rot {
        Rotation::R0 => 0,
        Rotation::R90 => 1,
        Rotation::R180 => 2,
        Rotation::R270 => 3,
    };
    for _ in 0..turns {
        o = orientation_cw(o);
    }
    o
}

/// Whether `path`'s format supports a lossless EXIF Orientation rewrite. v1 is **JPEG
/// only** (the file carries an EXIF/APP1 segment and the pixel data is independent of
/// it). PNG/BMP/GIF have no standard EXIF orientation, and RAW must never be
/// rewritten — those are greyed out + toast "can't save" in the UI. Extendable to
/// TIFF/WebP/HEIC/AVIF later.
pub fn is_orientation_writable(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    matches!(ext.as_deref(), Some("jpg" | "jpeg" | "jpe" | "jfif"))
}

/// Persist the in-RAM rotation `rot` to `path`'s EXIF Orientation tag, losslessly.
/// Composes the orientation the viewer applied with the quarter-turns, and writes the result.
/// Returns the orientation from before and the photo as saved, for Edit ▸ Undo. Caller must gate on
/// [`is_orientation_writable`] (JPEG only).
pub fn write_orientation(path: &Path, rot: Rotation) -> std::io::Result<(u8, Option<FileStamp>)> {
    let stamp = FileStamp::of(path);
    let jpeg = std::fs::read(path)?;
    // The viewer's own reading, so the turns are added to the picture the user saw.
    let before = u8::try_from(blaze_decode::exif_orientation(&jpeg))
        .ok()
        .filter(|o| (1..=8).contains(o))
        .unwrap_or(1);
    let saved = replace(path, &jpeg, stamp, compose_orientation(before, rot))?;
    Ok((before, saved))
}

/// Write an absolute EXIF **Orientation** value to `path` — the Edit ▸ Undo half of
/// [`write_orientation`].
pub fn set_orientation(path: &Path, orientation: u8) -> std::io::Result<Option<FileStamp>> {
    let stamp = FileStamp::of(path);
    replace(path, &std::fs::read(path)?, stamp, orientation)
}

/// Put `jpeg`, with its orientation changed, in place of `path`. A copy is changed, flushed and
/// then renamed over the original (atomic on the same volume), so a crash can't leave part of a
/// photo. Starting from a copy keeps the file's permissions and tags. Metadata that can't be
/// followed is `InvalidData`, and the photo is left alone. So is one that another program has
/// saved since `jpeg` was read, stamped `read`. Returns the new photo's stamp, taken at once:
/// the caller goes on to decode it, and another program can save its own meanwhile.
fn replace(
    path: &Path,
    jpeg: &[u8],
    read: Option<FileStamp>,
    orientation: u8,
) -> std::io::Result<Option<FileStamp>> {
    // By way of a link it's the photo that's rotated. The link would become a photo of its own, and the real one would stay as it was.
    let real = match std::fs::symlink_metadata(path)?.is_symlink() {
        true => Some(path.canonicalize()?),
        false => None,
    };
    let path = real.as_deref().unwrap_or(path);
    crate::delete::not_in_a_photo_library(path).map_err(std::io::Error::other)?;
    let changed = with_orientation(jpeg, orientation)
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidData))?;
    let temp = temp_path(path, "rotate");
    let written = std::fs::copy(path, &temp)
        .and_then(|_| {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&temp)?;
            file.write_all(&changed)?;
            match file.sync_all() {
                Err(e) if !flush_unsupported(&e) => Err(e),
                _ => Ok(()),
            }
        })
        .and_then(|()| match FileStamp::changed(path, read) {
            true => Err(std::io::Error::other(
                "the photo was saved by another program",
            )),
            false => std::fs::rename(&temp, path).map(|()| FileStamp::of(path)),
        });
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// The JPEG's compressed entropy data: everything from the first Start-Of-Scan
    /// (`FF DA`) marker to EOF. Orientation lives in the EXIF/APP1 segment *before*
    /// SOS, so a lossless rewrite must leave this byte-identical.
    fn jpeg_scan(b: &[u8]) -> &[u8] {
        for i in 0..b.len().saturating_sub(1) {
            if b[i] == 0xFF && b[i + 1] == 0xDA {
                return &b[i..];
            }
        }
        &[]
    }

    /// Integration test: writing the orientation reads the file's current value,
    /// composes the new one, round-trips it, and leaves the compressed scan
    /// byte-identical (lossless). Chaining two saves exercises reading a non-default
    /// base on the second write. (ICC-profile preservation was verified separately
    /// against a real Display-P3 JPEG; the crate has no codec so pixels can't change.)
    #[test]
    fn write_orientation_round_trips_losslessly() {
        const FIXTURE: &[u8] = include_bytes!("../tests/fixtures/orient6.jpg");
        let tmp = std::env::temp_dir().join(format!("blaze_save_test_{}.jpg", std::process::id()));
        std::fs::write(&tmp, FIXTURE).unwrap();

        let orig = std::fs::read(&tmp).unwrap();
        // The fixture has no EXIF, so base is 1 — the first save *creates* the APP1
        // segment; the second save then *reads* the orientation it wrote.
        let read = || blaze_decode::exif_orientation(&std::fs::read(&tmp).unwrap()) as u8;
        let base = read();

        // First save: base → compose(base, R90).
        assert_eq!(write_orientation(&tmp, Rotation::R90).unwrap().0, base);
        let w1 = read();
        assert_eq!(w1, compose_orientation(base, Rotation::R90));
        assert_eq!(
            jpeg_scan(&orig),
            jpeg_scan(&std::fs::read(&tmp).unwrap()),
            "scan must stay byte-identical (lossless)"
        );

        // Second save reads the just-written (non-default) orientation as its base.
        assert_eq!(write_orientation(&tmp, Rotation::R90).unwrap().0, w1);
        assert_eq!(read(), compose_orientation(w1, Rotation::R90));
        assert_eq!(
            jpeg_scan(&orig),
            jpeg_scan(&std::fs::read(&tmp).unwrap()),
            "scan still identical after a second save"
        );

        let _ = std::fs::remove_file(&tmp);
    }

    /// The Edit ▸ Undo round-trip: capture the orientation before a save, save a
    /// rotation, then restore the captured value with `set_orientation` — the file lands
    /// back on its prior orientation, losslessly (the compressed scan stays identical).
    #[test]
    fn set_orientation_restores_the_pre_save_value() {
        const FIXTURE: &[u8] = include_bytes!("../tests/fixtures/orient6.jpg");
        let tmp = std::env::temp_dir().join(format!("blaze_undo_test_{}.jpg", std::process::id()));
        std::fs::write(&tmp, FIXTURE).unwrap();
        let orig_scan = jpeg_scan(&std::fs::read(&tmp).unwrap()).to_vec();

        // Capture what undo will restore, then save a rotation (changes the tag).
        let read = || blaze_decode::exif_orientation(&std::fs::read(&tmp).unwrap()) as u8;
        let (prev, saved) = write_orientation(&tmp, Rotation::R90).unwrap();
        assert!(saved.is_some() && saved == FileStamp::of(&tmp));
        assert_ne!(read(), prev, "the save must change the orientation");

        // Undo: write the captured value straight back.
        set_orientation(&tmp, prev).unwrap();
        assert_eq!(read(), prev, "undo restores the pre-save orientation");
        assert_eq!(
            jpeg_scan(&std::fs::read(&tmp).unwrap()),
            orig_scan.as_slice(),
            "undo stays lossless (scan byte-identical)"
        );

        let _ = std::fs::remove_file(&tmp);
    }

    /// An editor saved the photo after we read it: its version stays.
    #[test]
    fn a_photo_saved_by_another_program_meanwhile_is_left_alone() {
        const FIXTURE: &[u8] = include_bytes!("../tests/fixtures/orient6.jpg");
        let dir = std::env::temp_dir().join(format!("blaze_meanwhile_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let photo = dir.join("a.jpg");
        std::fs::write(&photo, FIXTURE).unwrap();
        let read = FileStamp::of(&photo);
        std::fs::write(&photo, b"edited").unwrap();
        assert!(replace(&photo, FIXTURE, read, 6).is_err());
        assert_eq!(std::fs::read(&photo).unwrap(), b"edited");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_photo_whose_metadata_cannot_be_followed_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("blaze_rotate_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let photo = dir.join("a.jpg");
        let odd = b"\xFF\xD8\xFF\xE1\0\x10Exif\0\0nonsense\xFF\xDA\0\x02scan";
        std::fs::write(&photo, odd).unwrap();
        let e = write_orientation(&photo, Rotation::R90).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(std::fs::read(&photo).unwrap(), odd);
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            1,
            "nothing left over"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn compose_from_normal_base() {
        assert_eq!(compose_orientation(1, Rotation::R0), 1);
        assert_eq!(compose_orientation(1, Rotation::R90), 6); // 90° CW
        assert_eq!(compose_orientation(1, Rotation::R180), 3);
        assert_eq!(compose_orientation(1, Rotation::R270), 8); // 270° CW = 90° CCW
    }

    #[test]
    fn compose_from_rotated_base() {
        // A portrait phone JPEG stored as 90°-CW (orientation 6): one more CW turn
        // lands on 180 (orientation 3); reaching back to 1 takes the full cycle.
        assert_eq!(compose_orientation(6, Rotation::R90), 3);
        assert_eq!(compose_orientation(6, Rotation::R180), 8);
        assert_eq!(compose_orientation(6, Rotation::R270), 1);
    }

    #[test]
    fn quarter_turn_is_a_4_cycle_for_every_orientation() {
        // Four clockwise quarter-turns return every orientation to itself.
        for base in 1u8..=8 {
            let mut o = base;
            for _ in 0..4 {
                o = orientation_cw(o);
            }
            assert_eq!(
                o, base,
                "orientation {base} should cycle back after 4 turns"
            );
        }
    }

    #[test]
    fn mirrored_orientations_stay_mirrored() {
        // The mirrored set {2,7,4,5} maps within itself under a quarter turn (a save
        // never silently un-mirrors a flipped source).
        for base in [2u8, 7, 4, 5] {
            assert!(matches!(
                compose_orientation(base, Rotation::R90),
                2 | 7 | 4 | 5
            ));
        }
    }

    #[test]
    fn invalid_base_treated_as_normal() {
        assert_eq!(compose_orientation(0, Rotation::R90), 6);
        assert_eq!(compose_orientation(99, Rotation::R0), 1);
    }

    #[test]
    fn eligibility_is_jpeg_only() {
        for ok in ["a.jpg", "a.JPEG", "photo.jpe", "x.JFIF", "/d/p/IMG_1.jpg"] {
            assert!(
                is_orientation_writable(Path::new(ok)),
                "{ok} should be writable"
            );
        }
        for no in [
            "a.png", "a.tif", "a.tiff", "a.webp", "a.heic", "a.cr2", "a.arw", "a",
        ] {
            assert!(
                !is_orientation_writable(Path::new(no)),
                "{no} should be blocked"
            );
        }
    }

    /// A photo that's in the folder by way of a link. The link became a rotated photo of its own, and the real one stayed as it was.
    #[cfg(unix)]
    #[test]
    fn a_link_stays_a_link() {
        const FIXTURE: &[u8] = include_bytes!("../tests/fixtures/orient6.jpg");
        let t = tempfile::tempdir().unwrap();
        let (real, link) = (t.path().join("real.jpg"), t.path().join("link.jpg"));
        std::fs::write(&real, FIXTURE).unwrap();
        std::os::unix::fs::symlink("real.jpg", &link).unwrap();
        write_orientation(&link, blaze_render::Rotation::R90).unwrap();
        assert!(link.symlink_metadata().unwrap().is_symlink());
        let now = std::fs::read(&real).unwrap();
        assert_ne!(now, FIXTURE);
        assert_ne!(
            blaze_decode::exif_orientation(&now),
            blaze_decode::exif_orientation(FIXTURE)
        );
    }
}
