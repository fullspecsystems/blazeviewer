//! Opt-in, read-only checks. Use the two Chromium Glass Blowing Profile
//! 5 / 8.1 clips or a local dual-track UHD stream (BLAZE_DV_KIND=dual).
#![cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
use blaze_decode::*;
use std::{
    sync::{atomic::AtomicBool, mpsc::channel, Arc},
    time::{Duration, Instant},
};

#[test]
#[ignore = "PB_DOVI_TEST points to a clear Dolby Vision video"]
fn mapped_playback_and_seek() {
    let dual = std::env::var("BLAZE_DV_KIND").as_deref() == Ok("dual");
    let input = VideoInput::Path(std::env::var_os("PB_DOVI_TEST").unwrap().into());
    let (cmd, msgs) = channel();
    let (events, receiver) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let worker = std::thread::spawn({
        let input = input.clone();
        let cancel = stop.clone();
        move || {
            run_ff_video_producer(
                &input,
                None,
                VideoSessionId(1),
                SeekGeneration::FIRST,
                events,
                msgs,
                cancel,
                VideoProducerOptions {
                    planar: true,
                    supports_p010: true,
                    deinterlace: true,
                    decoder: blaze_decode::DecoderPreference::Auto,
                },
            )
        }
    });
    let next = || {
        cmd.send(VideoProducerMsg::Credit).unwrap();
        loop {
            match receiver.recv_timeout(Duration::from_secs(30)).unwrap() {
                VideoProducerEvent::Opened { .. } => continue,
                VideoProducerEvent::Frame(f) => return f,
                e => panic!("{e:?}"),
            }
        }
    };
    let f = next();
    let p = f.color.dovi.as_ref().expect("first frame metadata");
    assert_eq!(p.enhancement.is_some(), dual);
    assert!(f.is_well_formed());
    let (y, uv) = f.pixels.split_at((f.width * f.height * 2) as usize);
    let info = blaze_app_core::engine::render_planar_present(f.format, &f.color);
    let out = blaze_render::gpu::render_offscreen_planar_scene(
        y, uv, info, f.width, f.height, f.width, f.height,
    )
    .expect("P010 adapter");
    assert!(out.iter().flatten().all(|v| v.is_finite()));
    let luma = out
        .iter()
        .map(|v| v[0] * 0.2126 + v[1] * 0.7152 + v[2] * 0.0722)
        .sum::<f32>()
        / out.len() as f32;
    eprintln!("First image: {}×{} mean Y {luma:.4}", f.width, f.height);
    if std::env::var_os("BLAZE_DV_REFERENCE_STDIN").is_some() {
        compare_reference(&out)
    }
    if !dual {
        let poster = ff_decode_frame_at(&input, Duration::ZERO, true, &stop).unwrap();
        assert_eq!(poster.format, PixelFormat::Rgba16F);
        let mut errors = Vec::new();
        for (gpu, rgb) in out
            .iter()
            .step_by(113)
            .zip(poster.pixels.chunks_exact(8).step_by(113))
        {
            for c in 0..3 {
                let cpu = half::f16::from_le_bytes([rgb[c * 2], rgb[c * 2 + 1]]).to_f32();
                errors.push((gpu[c] - cpu).abs() / (1. + cpu.abs()));
            }
        }
        errors.sort_by(f32::total_cmp);
        let p99 = errors[errors.len() * 99 / 100];
        eprintln!("99th percentile RGB difference {p99}");
        assert!(p99 < 0.02);
    }
    for (i, secs) in (if dual {
        [425.467, 6352.847, 17.]
    } else {
        [0.33, 0.65, 0.05]
    })
    .into_iter()
    .enumerate()
    {
        let generation = SeekGeneration(i as u64 + 1);
        let target = Duration::from_secs_f64(secs);
        let started = Instant::now();
        cmd.send(VideoProducerMsg::SeekTo {
            target,
            generation,
            preview_window: Duration::ZERO,
        })
        .unwrap();
        let mut matches = 0;
        let mut previous = None;
        for j in 0..48 {
            let landed = next();
            assert_eq!(landed.seek_generation, generation);
            // Both decoders buffer pictures. A stale pair could still have
            // perfectly valid metadata and the new generation after a flush.
            if let Some(pts) = previous {
                assert!(landed.pts > pts, "out of order after {secs}s at frame {j}");
            } else {
                eprintln!(
                    "seek {secs}s landed at {:?} in {:?}",
                    landed.pts,
                    started.elapsed()
                );
                // These fixtures are 23.976 fps or faster. Allow one frame
                // forward and one millisecond of container timestamp rounding.
                assert!(landed.pts + Duration::from_millis(1) >= target);
                assert!(landed.pts <= target + Duration::from_millis(43));
            }
            previous = Some(landed.pts);
            assert!(landed.is_well_formed());
            if landed
                .color
                .dovi
                .as_ref()
                .is_some_and(|d| d.enhancement.is_some() == dual)
            {
                matches += 1;
                if dual && j == 0 {
                    compare_layers(&landed);
                }
            }
        }
        eprintln!("at {secs}: {matches}/48 mapped");
        assert_eq!(matches, 48);
    }
    cmd.send(VideoProducerMsg::Stop).unwrap();
    worker.join().unwrap();
}

/// Compare a sparse grid against the scalar reference, including the
/// half-size residual. No screenshots or movie pixels leave memory.
fn compare_layers(f: &VideoFrame) {
    let p = f.color.dovi.as_ref().unwrap();
    let el = p.enhancement.as_ref().unwrap();
    let (w, h) = (f.width as usize, f.height as usize);
    let (y, uv) = f.pixels.split_at(w * h * 2);
    let info = blaze_app_core::engine::render_planar_present(f.format, &f.color);
    let gpu = blaze_render::gpu::render_offscreen_planar_scene(
        y, uv, info, f.width, f.height, f.width, f.height,
    )
    .unwrap();
    let mut errors = Vec::new();
    let mut change = 0.;
    let mut peak = 0_f32;
    for y in (4..h - 4).step_by(19) {
        for x in (4..w - 4).step_by(17) {
            let codes = |pixels: &[u8], scale: usize| {
                std::array::from_fn(|ch| {
                    let is_y = ch == 0;
                    let step = if is_y { scale } else { 2 * scale };
                    let pos = |i: usize| (i as f32 + 0.5) / step as f32 - 0.5;
                    let sample = |i: usize, j: usize| {
                        let n = j * (w / step) + i;
                        let k = 2 * if is_y {
                            n
                        } else {
                            (w / scale) * (h / scale) + 2 * n + ch - 1
                        };
                        u16::from_le_bytes([pixels[k], pixels[k + 1]]) as f32 / 64.
                    };
                    let mix = |a: f32, b: f32, t: f32| a + t * (b - a);
                    let (u, v) = (pos(x), pos(y));
                    let i = u as usize;
                    let j = v as usize;
                    let row = |r| mix(sample(i, r), sample(i + 1, r), u.fract());
                    mix(row(j), row(j + 1), v.fract())
                })
            };
            let base = codes(&f.pixels, 1).map(|v| v / 1024.);
            let composed = p.mapping.to_scene(base, Some(codes(&el.pixels, 2)), pq);
            let plain = p.mapping.to_scene(base, None, pq);
            for c in 0..3 {
                peak = peak.max(composed[c]);
                change += (plain[c] - composed[c]).abs();
                errors.push((gpu[y * w + x][c] - composed[c]).abs() / (1. + composed[c].abs()));
            }
        }
    }
    errors.sort_by(f32::total_cmp);
    let p99 = errors[errors.len() * 99 / 100];
    eprintln!(
        "Dual-layer peak {peak:.4} total absolute EL contribution {change:.5} p99 error {p99:.6}"
    );
    assert!(peak.is_finite() && p99 < 0.02);
}

fn pq(code: f32) -> f32 {
    let a = (code as f64).powf(32. / 2523.);
    (10000. / 203.
        * ((a - 3424. / 4096.).max(0.) / (2413. / 128. - 2392. / 128. * a)).powf(16384. / 2610.))
        as f32
}

/// Optional independent oracle. Pipe a matching full-range gbrp16le
/// BT.2020 PQ picture from the libplacebo filter on stdin. Compare in
/// linear sRGB after accounting for its RGB gamut clipping.
fn compare_reference(image: &[[f32; 4]]) {
    use std::io::Read;
    let n = image.len();
    let mut data = vec![0u8; n * 6];
    std::io::stdin().read_exact(&mut data).unwrap();
    let mut error = Vec::new();
    for (i, pixel) in image.iter().enumerate().step_by(113) {
        let sample = |channel: usize| {
            let j = (i + channel * n) * 2;
            pq(u16::from_le_bytes([data[j], data[j + 1]]) as f32 / 65535.)
        };
        let (g, b, r) = (sample(0), sample(1), sample(2));
        let rgb = [
            1.66049 * r - 0.58764 * g - 0.07285 * b,
            -0.12455 * r + 1.13290 * g - 0.00835 * b,
            -0.01815 * r - 0.10058 * g + 1.11873 * b,
        ];
        for c in 0..3 {
            error.push((rgb[c] - pixel[c]).abs() / (1. + rgb[c].abs()));
        }
    }
    error.sort_by(f32::total_cmp);
    let at = |p| error[error.len() * p / 100usize];
    eprintln!(
        "libplacebo normalized RGB error p50={:.6} p95={:.6} p99={:.6}",
        at(50usize),
        at(95usize),
        at(99usize)
    );
    assert!(at(99usize) < 0.05);
}

/// Exercise the real poster paths separately from playback. A 320×180
/// placeholder can otherwise pass as a successfully decoded movie.
#[test]
#[ignore = "PB_DOVI_TEST points to a Dolby Vision sample"]
fn mapped_poster() {
    let path = std::path::PathBuf::from(std::env::var_os("PB_DOVI_TEST").unwrap());
    let input = VideoInput::Path(path.clone());
    let fit = Some(FitBox {
        max_width: 1857,
        max_height: 1116,
    });
    let cancel = AtomicBool::new(false);
    let start = Instant::now();
    let expected = ff_decode_video_poster(&input, fit, &cancel).unwrap();
    eprintln!(
        "FFmpeg poster {:?} {}×{} {:?}",
        start.elapsed(),
        expected.width,
        expected.height,
        expected.format
    );
    assert_eq!(expected.format, PixelFormat::Rgba16F);
    let source = blaze_source::FsSource::new(vec![path]);
    let check = |img: &DecodedImage| {
        assert_eq!(img.format, expected.format);
        assert_eq!(
            (img.orig_width, img.orig_height),
            (expected.orig_width, expected.orig_height)
        );
        // FFmpeg rounds planar dimensions down to even, RGB recuts
        // round to nearest.
        assert!(
            img.width.abs_diff(expected.width) <= 1 && img.height.abs_diff(expected.height) <= 1
        );
        assert!(img.pixels.chunks_exact(8).any(|p| p[..6] != [0; 6]));
        assert!(!img.is_preview);
    };
    #[cfg(windows)]
    for replay in [None, Some((0, 0))] {
        let start = Instant::now();
        let result =
            blaze_app_core::engine::select_item(&source, 0, fit, true, replay, &cancel).unwrap();
        eprintln!("select {replay:?}: {:?}", start.elapsed());
        assert!(result.choice.content_hdr);
        if replay.is_some() {
            assert!(result.native.is_some());
        }
        assert_eq!(result.thumb_img.unwrap().format, PixelFormat::Rgba16F);
        check(&result.fit_img.unwrap());
    }
    let start = Instant::now();
    let actual = blaze_app_core::engine::decode_item(&source, 0, fit, false).unwrap();
    eprintln!("full poster {:?}", start.elapsed());
    check(&actual);
}
