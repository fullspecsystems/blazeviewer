#![cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
use blaze_decode::*;
use std::{
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc},
};

#[test]
#[ignore = "set DVD_TEST_ROOT to the authored NTSC disc's VIDEO_TS folder"]
fn dvd_feature_streams_the_selected_cells() {
    let input = VideoInput::Dvd(Arc::new(
        blaze_dvd::scan(
            &PathBuf::from(std::env::var_os("DVD_TEST_ROOT").unwrap()),
            || false,
        )
        .unwrap()
        .titles
        .remove(0),
    ));
    let cancel = AtomicBool::new(false);
    let details = ff_probe_video_details(&input, 1).unwrap();
    assert_eq!(
        details
            .tracks
            .audio
            .tracks
            .iter()
            .map(|t| t.language.as_deref())
            .collect::<Vec<_>>(),
        [Some("en"), Some("fr")]
    );
    assert_eq!(details.tracks.subtitles.tracks.len(), 1);
    let sub = &details.tracks.subtitles.tracks[0];
    assert_eq!(sub.language.as_deref(), Some("es"));
    assert!(sub.capability.is_renderable_subtitle());
    assert!((details.video.duration.unwrap().as_secs_f64() - 12.).abs() < 0.1);
    ff_decode_video_poster(&input, None, &cancel).unwrap();
    let mut audio = FfAudioDecoder::open(&input).unwrap();
    let mut frames = 0;
    while !audio.at_eof() {
        let data = audio.read(4096).unwrap();
        frames += data.len() / audio.channels() as usize;
        if data.is_empty() {
            break;
        }
    }
    assert_eq!(frames, 12 * 48000);
    for seconds in [9, 1, 7, 4, 10] {
        let at = std::time::Duration::from_secs(seconds);
        let got = audio.seek(at).unwrap();
        assert!(
            got.abs_diff(at).as_millis() < 80,
            "audio {got:?} expected {at:?}"
        );
        assert!(!audio.read(4096).unwrap().is_empty());
        ff_decode_frame_at(&input, at, &cancel).unwrap();
    }
    for forced in [true, false] {
        let mut events = vec![];
        ff_stream_pictures(&input, 0x20, 0, forced, &cancel, |event| {
            if let PictureEvent::Display(d) = event {
                events.push((d.at_ms, d.picture.is_some()));
            }
            true
        })
        .unwrap();
        let times: &[u64] = if forced {
            &[2000, 4000]
        } else {
            &[2000, 4000, 7000, 9000]
        };
        assert_eq!(events.len(), times.len(), "{events:?}");
        for (i, (&(ms, picture), &expected)) in events.iter().zip(times).enumerate() {
            assert_eq!(picture, i % 2 == 0);
            assert!(ms.abs_diff(expected) < 50, "{events:?}");
        }
    }
}

/// Opt-in, no writes. Check representative seeks on locally supplied media.
#[test]
#[ignore = "set BLAZE_DVD_FOLDER to an unencrypted VIDEO_TS folder"]
fn dvd_local_seeks() {
    use std::time::Duration;
    let root = PathBuf::from(std::env::var_os("BLAZE_DVD_FOLDER").unwrap());
    let disc = blaze_dvd::scan(&root, || false).unwrap();
    let t = disc.titles.into_iter().max_by_key(|t| t.duration).unwrap();
    let duration = t.duration;
    let sub = t.subtitles.first().map(|s| usize::from(s.id));
    let cancel = AtomicBool::new(false);
    let input = VideoInput::Dvd(Arc::new(t));
    let details = ff_probe_video_details(&input, 1).unwrap();
    eprintln!(
        "DVD duration {:?}, stream {:?}, {}x{}, {:.3} fps, {} audio {} subtitles",
        duration,
        details.video.duration,
        details.video.width,
        details.video.height,
        details.video.fps,
        details.tracks.audio.tracks.len(),
        details.tracks.subtitles.tracks.len()
    );
    let poster = ff_decode_video_poster(&input, None, &cancel).unwrap();
    eprintln!("Poster {}x{}", poster.orig_width, poster.orig_height);
    let mut audio = FfAudioDecoder::open(&input).unwrap();
    for fraction in [0.1, 0.8, 0.3, 0.95, 0.6] {
        let at = duration.mul_f64(fraction);
        let got = audio.seek(at).unwrap();
        assert!(!audio.read(4096).unwrap().is_empty());
        let frame = ff_decode_frame_at(&input, at, &cancel).unwrap();
        eprintln!(
            "Seek {}%, audio delta {} ms, frame {}x{}",
            fraction * 100.,
            got.abs_diff(at).as_millis(),
            frame.width,
            frame.height
        );
        assert!(got.abs_diff(at) < Duration::from_millis(150));
    }
    if let Some(id) = sub {
        let start = (duration.as_millis() / 10) as u64;
        let mut count = 0;
        ff_stream_pictures(&input, id, start, false, &cancel, |e| match e {
            PictureEvent::Through(ms) => ms < start + 60_000,
            PictureEvent::Display(d) => {
                if let Some(pic) = d.picture {
                    count += 1;
                    eprintln!("Subtitle {}ms, {}x{}", d.at_ms, pic.w, pic.h);
                }
                count < 3
            }
        })
        .unwrap();
        eprintln!("Cues observed {count}");
    }
}
