//! Optional, read-only checks on a locally supplied UHD folder. No disc
//! assets are needed by the ordinary test suite or copied into the repo.
#![cfg(feature = "ffvideo")]
use blaze_decode::{
    ff_decode_frame_at, ff_probe_video_details, FfAudioDecoder, PixelFormat, VideoInput,
};
use std::{path::PathBuf, sync::atomic::AtomicBool, time::Duration};

#[test]
#[ignore = "set BLAZE_UHD_FOLDER to the dual-layer UHD sample in the Blu-ray test corpus"]
fn uhd_base_movie_and_chapter_seek() {
    let root = PathBuf::from(std::env::var_os("BLAZE_UHD_FOLDER").unwrap());
    let titles = blaze_source::bluray::disc_titles(&root, || false).unwrap();
    let movie = &titles[0];
    assert!(movie.is_main());
    assert!(movie.path.ends_with("00005.m2ts"));
    assert_eq!(movie.chapters.len(), 24);
    assert_eq!(movie.duration.as_secs(), 10528);
    let input = VideoInput::BluRay {
        path: movie.path.clone(),
        stream_languages: movie.stream_languages.clone(),
    };
    let details = ff_probe_video_details(&input, 1).unwrap();
    assert_eq!((details.video.width, details.video.height), (3840, 2160));
    assert!(!details.tracks.audio.tracks.is_empty());
    assert!(!details.tracks.subtitles.tracks.is_empty());
    let mut audio = FfAudioDecoder::open(&input).unwrap();
    let cancel = AtomicBool::new(false);
    for at in [movie.chapters[1], movie.chapters[12]] {
        let landed = audio.seek(at).unwrap();
        assert!(!audio.read(4096).unwrap().is_empty());
        let frame = ff_decode_frame_at(&input, at, true, &cancel).unwrap();
        eprintln!(
            "At {at:?}, audio {landed:?}, {}×{} {:?}",
            frame.width, frame.height, frame.format
        );
        assert_eq!((frame.width, frame.height), (3840, 2160));
        assert_eq!(frame.format, PixelFormat::Rgba16F);
        assert!(landed.abs_diff(at) < Duration::from_millis(150));
    }
}
