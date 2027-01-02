//! The pictures of RAW files, side by side as a contact sheet: the camera's, the one this system develops, and the one that our own code does. With the average
//! distance of each from the camera's (Delta E 1976): `cargo run --release -p blaze-decode --example raw_looks -- OUT.png FILE...`

use blaze_decode::{
    decode_named_bytes, develop_ourselves, set_raw_look, DecodeRequest, DecodedImage, FitBox,
    RawLook,
};

const SIDE: u32 = 360;

fn lab(img: &DecodedImage) -> Vec<[f32; 3]> {
    // What the system draws is in Display P3.
    let system = img.color != blaze_decode::ColorTransform::srgb();
    let to_xyz = match system {
        true => [
            [0.4866, 0.2657, 0.1982],
            [0.2290, 0.6917, 0.0793],
            [0.0, 0.0451, 1.0439],
        ],
        false => [
            [0.4125, 0.3576, 0.1804],
            [0.2127, 0.7152, 0.0722],
            [0.0193, 0.1192, 0.9503],
        ],
    };
    let linear = |v: u8| {
        let v = f32::from(v) / 255.0;
        match v <= 0.04045 {
            true => v / 12.92,
            false => ((v + 0.055) / 1.055).powf(2.4),
        }
    };
    let bent = |t: f32| match t > 0.008856 {
        true => t.cbrt(),
        false => 7.787 * t + 16.0 / 116.0,
    };
    let each = |p: &[u8]| {
        let rgb = [linear(p[0]), linear(p[1]), linear(p[2])];
        let xyz = to_xyz.map(|row: [f32; 3]| row.iter().zip(rgb).map(|(m, v)| m * v).sum::<f32>());
        let [x, y, z] = [xyz[0] / 0.95047, xyz[1], xyz[2] / 1.08883].map(bent);
        [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
    };
    img.pixels.chunks_exact(4).map(each).collect()
}

fn small(img: &DecodedImage, side: u32) -> DecodedImage {
    let (w, h) = (img.width, img.height);
    let all = image::RgbaImage::from_raw(w, h, img.pixels.clone()).unwrap();
    let tall = (side * h / w).max(1);
    let filter = image::imageops::FilterType::Triangle;
    let less = image::imageops::resize(&all, side, tall, filter);
    DecodedImage {
        width: side,
        height: tall,
        pixels: less.into_raw(),
        ..img.clone()
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().expect("OUT.png FILE...");
    let files: Vec<String> = args.collect();
    let mut sheet = image::RgbaImage::new(3 * SIDE, SIDE * files.len() as u32);
    let fit = Some(FitBox {
        max_width: SIDE,
        max_height: SIDE,
    });
    for (row, file) in files.iter().enumerate() {
        let bytes = std::fs::read(file).expect("a file");
        let name = file.rsplit('/').next().unwrap();
        let mut camera = None;
        for (column, what) in ["camera", "this system", "ourselves"]
            .into_iter()
            .enumerate()
        {
            set_raw_look([RawLook::Preview, RawLook::Developed][usize::from(column > 0)]);
            let begun = std::time::Instant::now();
            let request = DecodeRequest {
                bytes: &bytes,
                fit,
                allow_preview: false,
            };
            let img = match column {
                2 => develop_ourselves(&request),
                _ => decode_named_bytes(name, &bytes, fit, false).ok(),
            };
            let ms = begun.elapsed().as_millis();
            let Some(img) = img else {
                println!("{name}, {what}: nothing, {ms} ms");
                continue;
            };
            let about = lab(&small(&img, 120));
            let camera = camera.get_or_insert_with(|| about.clone());
            let far = |(a, b): (&[f32; 3], &[f32; 3])| {
                a.iter()
                    .zip(b)
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f32>()
                    .sqrt()
            };
            let all = camera.iter().zip(&about).map(far).sum::<f32>() / about.len() as f32;
            let (w, h) = (img.orig_width, img.orig_height);
            println!(
                "{name}, {what}: {w} x {h}, {}, coarse {}, {ms} ms, distance {all:.1}",
                img.codec, img.is_preview
            );
            let pixels = image::RgbaImage::from_raw(img.width, img.height, img.pixels).unwrap();
            let at = (
                column as i64 * i64::from(SIDE),
                row as i64 * i64::from(SIDE),
            );
            image::imageops::overlay(&mut sheet, &pixels, at.0, at.1);
        }
    }
    sheet.save(out).expect("it's written");
}
