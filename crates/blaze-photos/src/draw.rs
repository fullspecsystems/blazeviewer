//! Drawing a picture turned, for `turn.rs`. Core Image and files, and nothing of the photo library.
//!
//! Photos wants an edit as a picture that's upright by itself: one that only says "turn me" in its
//! metadata is refused (measured on macOS 15.8, error 3302). So it's drawn anew, always from the original,
//! and turning it again and again costs no quality. What's kept: the color space and its depth, HDR,
//! and everything the camera wrote. What isn't: the depth of a portrait.

use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_core_foundation::CFString;
use objc2_core_graphics::{kCGColorSpaceSRGB, CGColorSpace, CGColorSpaceModel};
use objc2_core_image::{
    kCIFormatRGBA8, kCIImageAuxiliaryHDRGainMap, kCIImageRepresentationHDRGainMapImage, CIContext,
    CIImage,
};
use objc2_foundation::{NSDictionary, NSMutableDictionary, NSNumber, NSString, NSURL};
use objc2_image_io::{
    kCGImageDestinationLossyCompressionQuality, kCGImagePropertyDepth,
    kCGImagePropertyMakerAppleDictionary, kCGImagePropertyOrientation,
    kCGImagePropertyTIFFDictionary, kCGImagePropertyTIFFOrientation,
};

/// What a turned picture is saved as. Photos takes no other format for an edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    Jpeg,
    /// From the camera, or drawn for one.
    Heic,
    /// For a screenshot and the like, which are lossless: only at full quality does colored text stay
    /// crisp. What's transparent stays so.
    FineHeic,
}

impl Format {
    /// For an original of this type.
    pub fn of(uti: &str) -> Self {
        match uti {
            "public.jpeg" => Self::Jpeg,
            "public.heic" | "public.heif" => Self::Heic,
            _ => Self::FineHeic,
        }
    }

    pub fn uti(self) -> &'static str {
        match self {
            Self::Jpeg => "public.jpeg",
            Self::Heic | Self::FineHeic => "public.heic",
        }
    }

    /// 90% of a camera's photo differs from it by less than one step in 255 on average.
    fn quality(self) -> f64 {
        match self {
            Self::Jpeg | Self::Heic => 0.9,
            Self::FineHeic => 1.0,
        }
    }
}

type Properties = NSDictionary<NSString, AnyObject>;

/// Apple's own key in what an iPhone writes: the still and the film of a Live Photo have the same.
const PAIR: &str = "17";

/// The names Image I/O uses, as Foundation wants them.
fn key(name: &'static CFString) -> &'static NSString {
    // SAFETY: Apple documents the two as the same object ("toll-free bridged").
    unsafe { &*std::ptr::from_ref(name).cast() }
}

fn dictionary(of: &Properties, name: &NSString) -> Option<Retained<Properties>> {
    let inner = of.objectForKey(name)?.downcast::<NSDictionary>().ok()?;
    // SAFETY: Image I/O's dictionaries all have strings for keys.
    Some(unsafe { Retained::cast_unchecked(inner) })
}

fn with(of: &Properties, name: &NSString, value: &AnyObject) -> Retained<Properties> {
    let new = NSMutableDictionary::dictionaryWithDictionary(of);
    new.insert(name, value);
    Retained::into_super(new)
}

/// Which way someone sees it who turns it clockwise by so many quarters, in Exif's numbers.
pub(crate) fn exif(turns: u8) -> i32 {
    [1, 6, 3, 8][usize::from(turns % 4)]
}

/// The mark that ties the still in `file` to its film.
pub(crate) fn pair(file: &NSURL) -> Option<String> {
    autoreleasepool(|_| {
        // SAFETY: a class method with a file's address, and a plain property read.
        let all = unsafe { CIImage::imageWithContentsOfURL(file)?.properties() };
        // SAFETY: a constant of Image I/O.
        let apple = dictionary(&all, key(unsafe { kCGImagePropertyMakerAppleDictionary }))?;
        let mark = apple.objectForKey(&NSString::from_str(PAIR))?;
        Some(mark.downcast::<NSString>().ok()?.to_string())
    })
}

/// Draw the picture in `from` turned clockwise by so many quarters, into `to`. With `pair` it belongs to
/// that film.
pub(crate) fn turned(
    from: &NSURL,
    to: &NSURL,
    turns: u8,
    format: Format,
    pair: Option<&str>,
) -> Result<(), String> {
    autoreleasepool(|_| {
        // SAFETY: a class method with a file's address.
        let image = unsafe { CIImage::imageWithContentsOfURL(from) }.ok_or("unreadable")?;
        // SAFETY: plain property reads, constants of Image I/O and Core Image, and documented methods
        // with objects made here. The options have the types their documentation asks for.
        unsafe {
            let was = image.properties();
            let number = |name| was.objectForKey(key(name))?.downcast::<NSNumber>().ok();
            let tag = number(kCGImagePropertyOrientation).map_or(1, |n| n.intValue());
            let deep = number(kCGImagePropertyDepth).is_some_and(|n| n.intValue() > 8);
            let turn = |image: &CIImage| {
                let upright = image.imageByApplyingOrientation(tag);
                upright.imageByApplyingOrientation(exif(turns))
            };

            let one = NSNumber::new_i32(1);
            let mut now = with(&was, key(kCGImagePropertyOrientation), &one);
            let tiff = key(kCGImagePropertyTIFFDictionary);
            if let Some(inner) = dictionary(&now, tiff) {
                now = with(
                    &now,
                    tiff,
                    &with(&inner, key(kCGImagePropertyTIFFOrientation), &one),
                );
            }
            let apple = key(kCGImagePropertyMakerAppleDictionary);
            if let Some((mark, inner)) = pair.zip(dictionary(&now, apple)) {
                let mark = NSString::from_str(mark);
                now = with(&now, apple, &with(&inner, &NSString::from_str(PAIR), &mark));
            }
            let picture = turn(&image)
                .imageBySettingProperties(&Retained::cast_unchecked::<NSDictionary>(now));

            let quality = NSNumber::new_f64(format.quality());
            let mut options = NSDictionary::<NSString, AnyObject>::from_slices(
                &[key(kCGImageDestinationLossyCompressionQuality)],
                &[&*quality],
            );
            // The bright parts of an HDR photo are a picture of their own beside it.
            let yes = NSNumber::new_bool(true);
            let ask = NSDictionary::<NSString, AnyObject>::from_slices(
                &[kCIImageAuxiliaryHDRGainMap],
                &[&*yes],
            );
            if let Some(bright) = CIImage::imageWithContentsOfURL_options(from, Some(&ask)) {
                options = with(
                    &options,
                    kCIImageRepresentationHDRGainMapImage,
                    &turn(&bright),
                );
            }

            // Gray or for print: Core Image writes neither with every format, and sRGB holds both.
            let colors = image.colorSpace();
            let colors = colors
                .filter(|c| CGColorSpace::model(Some(c)) == CGColorSpaceModel::RGB)
                .or_else(|| CGColorSpace::with_name(Some(kCGColorSpaceSRGB)).map(Into::into))
                .ok_or("no color space")?;
            let context = CIContext::init(CIContext::alloc());
            let done = match format {
                Format::Jpeg => context
                    .writeJPEGRepresentationOfImage_toURL_colorSpace_options_error(
                        &picture, to, &colors, &options,
                    ),
                _ if deep => context
                    .writeHEIF10RepresentationOfImage_toURL_colorSpace_options_error(
                        &picture, to, &colors, &options,
                    ),
                _ => context.writeHEIFRepresentationOfImage_toURL_format_colorSpace_options_error(
                    &picture,
                    to,
                    kCIFormatRGBA8,
                    &colors,
                    &options,
                ),
            };
            done.map_err(|e| format!("{} {}", e.domain(), e.code()))
        }
    })
}

#[cfg(test)]
#[path = "draw_tests.rs"]
mod tests;
