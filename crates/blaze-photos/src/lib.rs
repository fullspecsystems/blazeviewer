//! The Mac's Photos library, through Apple's PhotoKit (task #88): its albums, the photos in them,
//! and their pictures for `blaze-app-core`'s library fetcher. The plan is
//! `.taskmaster/docs/photos-library-plan.md`.
//!
//! **View only**, but for `edit.rs`: the changes someone asks for by a command of their own (task
//! #258). They're off until they've been tried on a test library ([`changes_offered`]). PhotoKit has no
//! read-only permission, so that's a promise of this code, not of the system: no `perform…Changes` and
//! no change request anywhere else.
//!
//! PhotoKit opens the Mac's own (system) library and no other. Asking for it is what brings up the
//! system's question about access to photos, so only an explicit "open my library" may get here.
//!
//! ⚠ **Not yet run against a real library** (2026-12-23): it compiles, and its pure parts are
//! tested.

#[cfg(any(target_os = "macos", test))]
mod changes;
#[cfg(target_os = "macos")]
mod connection;
#[cfg(target_os = "macos")]
mod edit;
#[cfg(target_os = "macos")]
mod kit;
#[cfg(target_os = "macos")]
mod space;
#[cfg(target_os = "macos")]
mod watcher;
#[cfg(target_os = "macos")]
mod workers;

#[cfg(target_os = "macos")]
pub use kit::{access, ask_for_access, PhotosLibrary};

/// Whether changing the library is offered. Not yet: only a test library may be changed so far, and
/// whoever tries that says so with `BLAZE_PHOTOS_CHANGES=1`. When it becomes true for everyone, macOS's
/// question about access (`NSPhotoLibraryUsageDescription`) must say it in the same release.
pub fn changes_offered() -> bool {
    std::env::var_os("BLAZE_PHOTOS_CHANGES").is_some_and(|v| v == "1")
}

/// Whether Blaze may look at the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Nobody has been asked yet.
    NotAsked,
    Allowed,
    /// Someone said no. Only System Settings can change that now.
    Denied,
    /// Not up to the person at this Mac: a parental control or a company's rule.
    Restricted,
}

/// The box a middle picture is asked for in, on its longer edge.
///
/// A guess on the safe side until the plan's Q3 is measured. PhotoKit only takes a size, and picks
/// the file it downloads for it by itself: at 2560x1664 it fetched the whole original for 6 of 21
/// photos, at 1024 for none of 6.
pub const MIDDLE_EDGE: f64 = 1024.0;
/// The size that's on every Mac for nearly every photo, whatever the storage setting.
pub const QUICK_EDGE: f64 = 256.0;

/// The file extension our decoders know a type of photo by. Anything else goes by what the system
/// calls it.
pub fn extension_of(uti: &str) -> Option<&'static str> {
    Some(match uti {
        "public.heic" | "public.heif" | "public.heics" => "heic",
        "public.jpeg" => "jpg",
        "public.png" => "png",
        "public.tiff" => "tiff",
        "public.avif" => "avif",
        "public.jpeg-xl" => "jxl",
        "com.compuserve.gif" => "gif",
        "com.microsoft.bmp" => "bmp",
        "org.webmproject.webp" => "webp",
        "com.adobe.raw-image" => "dng",
        "com.sony.arw-raw-image" => "arw",
        "com.canon.cr2-raw-image" => "cr2",
        "com.canon.cr3-raw-image" => "cr3",
        "com.nikon.raw-image" => "nef",
        "com.fuji.raw-image" => "raf",
        "com.panasonic.rw2-raw-image" => "rw2",
        "com.olympus.or-raw-image" | "com.olympus.raw-image" => "orf",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_type_we_name_is_one_we_open() {
        for uti in [
            "public.heic",
            "public.jpeg",
            "public.png",
            "public.tiff",
            "public.avif",
            "public.jpeg-xl",
            "com.compuserve.gif",
            "com.microsoft.bmp",
            "org.webmproject.webp",
            "com.adobe.raw-image",
            "com.sony.arw-raw-image",
            "com.canon.cr2-raw-image",
            "com.canon.cr3-raw-image",
            "com.nikon.raw-image",
            "com.fuji.raw-image",
            "com.panasonic.rw2-raw-image",
            "com.olympus.or-raw-image",
        ] {
            let ext = extension_of(uti).unwrap();
            assert!(blaze_decode::is_supported_extension(ext), "{uti}: .{ext}");
        }
        assert_eq!(extension_of("com.example.unknown"), None);
    }
}
