//! The cover of an audio file (task #179): a picture that came with something else, so only the
//! formats that covers have, and nothing larger than a large photo.
use std::io::Cursor;
use std::sync::{Mutex, PoisonError};

use image::ImageFormat::{Bmp, Gif, Jpeg, Png, WebP};

use crate::{DecodeError, DecodedImage, FitBox};

/// 6,300 × 6,300. The largest covers sold are 5,000 × 5,000.
const MAX_PIXELS: u64 = 40_000_000;

/// Decode a cover to fit. What the file calls it doesn't matter, only the bytes do.
pub fn decode_cover(bytes: &[u8], fit: Option<FitBox>) -> Result<DecodedImage, DecodeError> {
    let format = image::guess_format(bytes).map_err(|_| DecodeError::Unsupported)?;
    if !matches!(format, Jpeg | Png | WebP | Gif | Bmp) {
        return Err(DecodeError::Unsupported);
    }
    let size = image::ImageReader::with_format(Cursor::new(bytes), format).into_dimensions();
    let (w, h) = size.map_err(|e| DecodeError::Corrupt(e.to_string()))?;
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(DecodeError::Corrupt("the cover is too large".into()));
    }
    // One at a time: a folder of songs mustn't take the memory of a folder of photos.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    crate::decode_bytes(bytes, fit, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let img = image::GrayImage::from_pixel(w, h, image::Luma([200]));
        img.write_to(&mut Cursor::new(&mut out), Png).unwrap();
        out
    }

    #[test]
    fn covers_are_checked_before_theyre_decoded() {
        let fit = Some(FitBox {
            max_width: 100,
            max_height: 80,
        });
        let img = decode_cover(&png(400, 400), fit).unwrap();
        assert_eq!((img.width, img.height), (80, 80));
        assert_eq!((img.orig_width, img.orig_height), (400, 400));
        // 80 megapixels in a few kilobytes.
        let Err(DecodeError::Corrupt(why)) = decode_cover(&png(20_000, 4_000), fit) else {
            panic!("it should be refused");
        };
        assert_eq!(why, "the cover is too large");
        for other in [
            &b"<svg xmlns='http://www.w3.org/2000/svg'/>"[..],
            b"",
            b"%PDF-1.7",
            &[7; 900],
        ] {
            assert!(matches!(
                decode_cover(other, fit),
                Err(DecodeError::Unsupported)
            ));
        }
    }
}
