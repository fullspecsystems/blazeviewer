use super::*;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{kCGColorSpaceDisplayP3, kCGColorSpaceITUR_2100_PQ};
use objc2_core_image::{kCIFormatRGBAf, kCIImageApplyOrientationProperty};
use objc2_foundation::NSData;
use objc2_image_io::{kCGImagePropertyExifDictionary, kCGImagePropertyHasAlpha};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;

const RED: [u8; 4] = [230, 20, 20, 255];
const GREEN: [u8; 4] = [20, 200, 20, 255];
const BLUE: [u8; 4] = [20, 20, 230, 255];
/// As long as the real ones: the camera leaves no more room for it.
const MARK: &str = "01234567-89AB-CDEF-0123-456789ABCDEF";
const CLEAR: [u8; 4] = [0, 0, 0, 0];

fn name(colors: &CGColorSpace) -> String {
    let name = CGColorSpace::name(Some(colors)).unwrap();
    // SAFETY: the two are the same object.
    unsafe { &*std::ptr::from_ref(&*name).cast::<NSString>() }.to_string()
}

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let at = std::env::temp_dir().join(format!("blaze-draw-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&at).unwrap();
        Self(at)
    }

    fn url(&self, name: &str) -> Retained<NSURL> {
        url(&self.0.join(name))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn url(path: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(path.to_str().unwrap()))
}

fn space(name: &'static CFString) -> Retained<CGColorSpace> {
    CGColorSpace::with_name(Some(name)).unwrap().into()
}

/// 96 by 64, with a color in each corner: top left, top right, bottom left, bottom right.
fn four(corners: [[u8; 4]; 4], colors: &CGColorSpace) -> Retained<CIImage> {
    let (w, h) = (96, 64);
    let at = |i: usize| corners[2 * usize::from(i / w >= h / 2) + usize::from(i % w >= w / 2)];
    let pixels: Vec<u8> = (0..w * h).flat_map(at).collect();
    let size = CGSize::new(w as f64, h as f64);
    let data = NSData::with_bytes(&pixels);
    // SAFETY: as many bytes as the sizes say.
    unsafe {
        CIImage::imageWithBitmapData_bytesPerRow_size_format_colorSpace(
            &data,
            4 * w,
            size,
            kCIFormatRGBA8,
            Some(colors),
        )
    }
}

fn none() -> Retained<NSDictionary<NSString, AnyObject>> {
    NSDictionary::new()
}

fn save_jpeg(image: &CIImage, to: &NSURL, colors: &CGColorSpace) {
    // SAFETY: objects made here.
    unsafe {
        let options = NSDictionary::<NSString, AnyObject>::from_slices(
            &[key(kCGImageDestinationLossyCompressionQuality)],
            &[&*NSNumber::new_f64(1.0)],
        );
        CIContext::new()
            .writeJPEGRepresentationOfImage_toURL_colorSpace_options_error(
                image, to, colors, &options,
            )
            .unwrap();
    }
}

struct Seen {
    size: (usize, usize),
    corners: [[u8; 4]; 4],
}

/// How people see it, whatever its metadata says about which way is up.
fn seen(file: &NSURL) -> Seen {
    // SAFETY: a buffer as large as the sizes say.
    unsafe {
        let yes = NSNumber::new_bool(true);
        let upright = NSDictionary::<NSString, AnyObject>::from_slices(
            &[kCIImageApplyOrientationProperty],
            &[&*yes],
        );
        let image = CIImage::imageWithContentsOfURL_options(file, Some(&upright)).unwrap();
        let size = image.extent().size;
        let (w, h) = (size.width as usize, size.height as usize);
        let mut pixels = vec![0u8; w * h * 4];
        CIContext::new().render_toBitmap_rowBytes_bounds_format_colorSpace(
            &image,
            NonNull::new(pixels.as_mut_ptr().cast()).unwrap(),
            (4 * w) as isize,
            CGRect::new(CGPoint::new(0.0, 0.0), size),
            kCIFormatRGBA8,
            Some(&space(kCGColorSpaceSRGB)),
        );
        let at = |x: usize, y: usize| {
            let i = 4 * (y * w + x);
            pixels[i..i + 4].try_into().unwrap()
        };
        let (l, r, t, b) = (w / 8, w - w / 8, h / 8, h - h / 8);
        Seen {
            size: (w, h),
            corners: [at(l, t), at(r, t), at(l, b), at(r, b)],
        }
    }
}

fn close(a: [[u8; 4]; 4], b: [[u8; 4]; 4]) -> bool {
    let near = |(a, b): (&u8, &u8)| a.abs_diff(*b) <= 6;
    a.iter().flatten().zip(b.iter().flatten()).all(near)
}

fn property(file: &NSURL, name: &'static CFString) -> Option<i32> {
    // SAFETY: a class method with a file's address, and a plain property read.
    let all = unsafe { CIImage::imageWithContentsOfURL(file).unwrap().properties() };
    let number = all.objectForKey(key(name))?.downcast::<NSNumber>().ok()?;
    Some(number.intValue())
}

/// Clockwise by a quarter, in the order of [`four`].
fn quarter([tl, tr, bl, br]: [[u8; 4]; 4]) -> [[u8; 4]; 4] {
    [bl, tl, br, tr]
}

/// However the camera was held, and into every format.
#[test]
fn a_picture_is_turned_from_the_way_people_see_it() {
    let dir = Folder::new("ways");
    let from = dir.0.join("from.jpg");
    let colors = space(unsafe { kCGColorSpaceSRGB });
    let corners = [RED, GREEN, BLUE, [240, 240, 240, 255]];
    save_jpeg(&four(corners, &colors), &url(&from), &colors);
    for tag in 1..=8 {
        blaze_app_core::save_rotation::set_orientation(&from, tag).unwrap();
        let before = seen(&url(&from));
        assert_eq!(
            before.size,
            if tag < 5 { (96, 64) } else { (64, 96) },
            "{tag}"
        );
        for turns in 1..4 {
            for format in [Format::Jpeg, Format::Heic, Format::FineHeic] {
                let to = dir.url("to");
                turned(&url(&from), &to, turns, format, None).unwrap();
                let (what, after) = (format!("{tag} {turns} {format:?}"), seen(&to));
                let expected = (0..turns).fold(before.corners, |c, _| quarter(c));
                assert!(
                    close(after.corners, expected),
                    "{what}: {:?}",
                    after.corners
                );
                let (w, h) = before.size;
                assert_eq!(
                    after.size,
                    if turns == 2 { (w, h) } else { (h, w) },
                    "{what}"
                );
                // SAFETY: a constant of Image I/O.
                let tag = property(&to, unsafe { kCGImagePropertyOrientation });
                assert_eq!(tag.unwrap_or(1), 1, "{what}: Photos takes nothing else");
            }
        }
    }
}

#[test]
fn what_is_transparent_stays_so() {
    let dir = Folder::new("clear");
    let (from, to) = (dir.url("from.png"), dir.url("to.heic"));
    let colors = space(unsafe { kCGColorSpaceDisplayP3 });
    let image = four([RED, CLEAR, BLUE, GREEN], &colors);
    // SAFETY: objects made here.
    unsafe {
        CIContext::new()
            .writePNGRepresentationOfImage_toURL_format_colorSpace_options_error(
                &image,
                &from,
                kCIFormatRGBA8,
                &colors,
                &none(),
            )
            .unwrap();
        assert_eq!(Format::of("public.png"), Format::FineHeic);
        turned(&from, &to, 1, Format::FineHeic, None).unwrap();
        assert_eq!(property(&to, kCGImagePropertyHasAlpha), Some(1));
        let names = CIImage::imageWithContentsOfURL(&to)
            .unwrap()
            .colorSpace()
            .unwrap();
        assert_eq!(name(&names), name(&colors));
    }
    assert!(close(seen(&to).corners, quarter(seen(&from).corners)));
    assert_eq!(seen(&to).corners[3], CLEAR);
}

/// Ten bits and the curve of an HDR photo without a second picture, as some cameras write it.
#[test]
fn a_deep_hdr_picture_keeps_its_curve() {
    let dir = Folder::new("deep");
    let (from, to) = (dir.url("from.heic"), dir.url("to.heic"));
    // SAFETY: objects made here, and a buffer as large as the sizes say.
    unsafe {
        let colors = space(kCGColorSpaceITUR_2100_PQ);
        // 1000 nits is at three quarters of this curve, and white paper a little above half.
        let bright = [192, 192, 192, 255];
        let image = four(
            [bright, [64, 64, 64, 255], [148, 148, 148, 255], CLEAR],
            &colors,
        );
        CIContext::new()
            .writeHEIF10RepresentationOfImage_toURL_colorSpace_options_error(
                &image,
                &from,
                &colors,
                &none(),
            )
            .unwrap();
        turned(&from, &to, 1, Format::Heic, None).unwrap();
        assert_eq!(property(&to, kCGImagePropertyDepth), Some(10));
        let peak = |file: &NSURL, at: CGPoint| {
            let image = CIImage::imageWithContentsOfURL(file).unwrap();
            assert_eq!(name(&image.colorSpace().unwrap()), name(&colors));
            let mut pixel = [0f32; 4];
            CIContext::new().render_toBitmap_rowBytes_bounds_format_colorSpace(
                &image,
                NonNull::from(&mut pixel).cast(),
                16,
                CGRect::new(at, CGSize::new(1.0, 1.0)),
                kCIFormatRGBAf,
                Some(&colors),
            );
            pixel[0]
        };
        // Core Image counts from the bottom: the top left, and where a quarter takes it.
        let (was, now) = (
            peak(&from, CGPoint::new(12.0, 56.0)),
            peak(&to, CGPoint::new(56.0, 84.0)),
        );
        assert!((was - now).abs() < 0.02 && now > 0.7, "{was} {now}");
    }
}

/// Real photos of an iPhone, one or more paths with `:` between them. They stay as they are.
#[test]
#[ignore = "needs BLAZE_TURN_PHOTOS"]
fn a_real_photo_keeps_its_hdr_and_what_the_camera_wrote() {
    let dir = Folder::new("real");
    for (n, path) in std::env::var("BLAZE_TURN_PHOTOS")
        .unwrap()
        .split(':')
        .enumerate()
    {
        let (from, to) = (url(Path::new(path)), dir.url("to.heic"));
        turned(&from, &to, 1, Format::Heic, Some(MARK)).unwrap();
        // SAFETY: plain property reads.
        let look = |file: &NSURL| unsafe {
            let image = CIImage::imageWithContentsOfURL(file).unwrap();
            let all = image.properties();
            let many = |name| dictionary(&all, key(name)).map_or(0, |d| d.count());
            let yes = NSNumber::new_bool(true);
            let ask = NSDictionary::<NSString, AnyObject>::from_slices(
                &[kCIImageAuxiliaryHDRGainMap],
                &[&*yes],
            );
            let bright = CIImage::imageWithContentsOfURL_options(file, Some(&ask)).is_some();
            let camera = many(kCGImagePropertyExifDictionary);
            (camera, many(kCGImagePropertyMakerAppleDictionary), bright)
        };
        assert_eq!(look(&from), look(&to), "{n}");
        println!("{n}: camera, Apple, HDR {:?}", look(&to));
        if pair(&from).is_some() {
            assert_eq!(pair(&to).as_deref(), Some(MARK));
        }
    }
}
