//! Draw Brother P-touch labels to PNGs through the real decode path and say what Details would, to look at many real ones
//! at once (task #330). Do that with every new version of `lbx-render`: a test only finds what somebody thought of.
//! Dev-only; writes only into the folder you name.
//!
//! ```sh
//! cargo run -p blaze-decode --release --example label_png -- out-folder labels/*.lbx
//! ```

use image::ImageEncoder;
use std::path::Path;

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().expect("usage: label_png <out-folder> <labels>");
    std::fs::create_dir_all(&out).expect("make the folder");
    for path in args {
        let name = Path::new(&path)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        let bytes = std::fs::read(&path).expect("read the label");
        let fit = blaze_decode::FitBox {
            max_width: 1600,
            max_height: 500,
        };
        let img = match blaze_decode::decode_named_bytes(&path, &bytes, Some(fit), false) {
            Ok(img) => img,
            Err(e) => {
                println!("{name}\tFAILED {e:?}");
                continue;
            }
        };
        let label = img.model.as_ref().and_then(|m| m.label.clone());
        let label = label.unwrap_or_default();
        println!(
            "{name}\t{:.1} x {:.1} mm\tnot drawn: {}\tnot exact: {}\tfonts: {}",
            label.width_mm,
            label.height_mm,
            label.not_drawn.join(", "),
            label.approximate.join(", "),
            label.fonts.join(", ")
        );
        let file = std::fs::File::create(Path::new(&out).join(format!("{name}.png")));
        image::codecs::png::PngEncoder::new(file.expect("make the picture"))
            .write_image(
                &img.pixels,
                img.width,
                img.height,
                image::ExtendedColorType::Rgba8,
            )
            .expect("write the picture");
    }
}
