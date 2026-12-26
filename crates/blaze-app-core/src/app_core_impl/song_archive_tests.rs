//! Songs in an archive (task #179), from the picture to the player.
use super::test_support::test_core;
use crate::contract::CoreEffect;
use crate::metered::Budget;
use crate::song_file::SongFile;
use blaze_source::ItemSource;
use blaze_source::ZipSource;
use std::io;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

/// An album as a shop sells it: two songs and a cover, stored and compressed.
pub(crate) fn album(dir: &Path) -> Arc<dyn ItemSource> {
    let wav = dir.join("song.wav");
    crate::waveform::tests::wav(&wav, 80_000, |i| (i / 100 % 2) as f32 * 0.5);
    let wav = std::fs::read(wav).unwrap();
    let mut png = io::Cursor::new(Vec::new());
    let picture = image::RgbaImage::from_pixel(64, 64, image::Rgba([200, 30, 30, 255]));
    picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let frame = |id: &str, body: &[u8]| {
        let len = (body.len() as u32).to_be_bytes();
        [id.as_bytes(), &len, &[0, 0], body].concat()
    };
    let art = [&b"\0image/png\0\x03\0"[..], png.get_ref()].concat();
    let body = [frame("TIT2", b"\0City Lights"), frame("APIC", &art)].concat();
    let size = [(body.len() >> 7) as u8 & 127, body.len() as u8 & 127];
    let mp3 = [&b"ID3\x03\0\0\0\0"[..], &size, &body, &[0; 900_000]].concat();
    let path = dir.join("album.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    let stored = options.compression_method(zip::CompressionMethod::Stored);
    for (name, bytes, options) in [
        ("Album/1 With cover.mp3", &mp3, options),
        ("Album/2 Stored.wav", &wav, stored),
        ("Album/3 Compressed.wav", &wav, options),
    ] {
        zip.start_file(name, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
    let known = crate::scan::is_supported_archive_entry;
    Arc::new(ZipSource::open(path, None, known).unwrap())
}

#[test]
fn songs_in_an_archive() {
    let _on = crate::audio::force(true);
    let dir = tempfile::tempdir().unwrap();
    let source = album(dir.path());
    assert_eq!(source.len(), 3);
    let cancel = AtomicBool::new(false);
    let song = |i| SongFile::new(source.as_ref(), i);
    assert!(song(0).path().is_none() && song(0).is_local());

    // The first one's cover, and a card for the others.
    let show = |i| crate::track_picture::on_screen(song(i), "X", None, &cancel).unwrap();
    assert_eq!((show(0).width, show(0).song.is_none()), (64, true));
    let card = show(1).song.unwrap();
    assert_eq!(card.title, "2 Stored");
    // The info line says how long it is. The size is for a closed archive.
    let image = crate::track_picture::on_screen(song(0), "X", None, &cancel).unwrap();
    let meta = crate::engine::meta_for(source.as_ref(), 0, Path::new(""), &image);
    assert_eq!((meta.size, meta.w), (None, 64));
    // Looking for that has unpacked no more than the start.
    let mut file = song(0).open(Budget::COVER_AND_TAGS, None).unwrap();
    assert!(file.len() > 900_000);
    let tags = blaze_tags::tags(file.as_mut());
    assert_eq!(
        tags.joined(blaze_tags::Field::Title).unwrap(),
        "City Lights"
    );
    let many = Budget {
        bytes: 1000,
        ..Budget::COVER_AND_TAGS
    };
    let mut file = song(0).open(many, None).unwrap();
    assert!(file.read_at(5000, &mut [0; 10]).is_err(), "over its budget");

    for item in [1, 2] {
        let track = crate::media_details::probe_job(source.as_ref(), item, 1).track;
        let length = track.unwrap().facts.unwrap().duration.unwrap();
        assert_eq!(length, Duration::from_secs(10));
        // One copy for the player and the waveform.
        let (a, b) = (
            source.shared_bytes(item).unwrap(),
            source.shared_bytes(item),
        );
        assert!(Arc::ptr_eq(&a, &b.unwrap()));

        let mut core = test_core();
        core.source = source.clone();
        core.target_item = Some(item);
        core.mark_resolved(item);
        core.last_present = Some(core.now);
        core.audio_play_pause(item);
        assert!(core.audio_bar().unwrap().shows_pause);
        let started = |core: &mut crate::AppCore| {
            let effects = std::mem::take(&mut core.effects);
            effects.into_iter().find_map(|e| match e {
                CoreEffect::StartAudio { input, .. } => Some(input),
                _ => None,
            })
        };
        let mut input = started(&mut core);
        for _ in 0..500 {
            if input.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
            core.poll_audio();
            input = started(&mut core);
        }
        let input = input.expect("it was unpacked");
        let mut decoder = blaze_decode::FfAudioDecoder::open_audio(&input, 2).unwrap();
        let mut heard = 0;
        loop {
            let samples = decoder.read(8192).unwrap();
            if samples.is_empty() {
                break;
            }
            heard += samples.len() / usize::from(decoder.channels());
        }
        assert_eq!(heard, 80_000);

        let now = core.now + Duration::from_secs(1);
        for _ in 0..500 {
            core.tick_waveform(now, false);
            if core.waveform.is_done((core.content_gen, item), false) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let wave = core.waveform.wave((core.content_gen, item)).unwrap();
        assert_eq!(wave.form.frames(), 80_000);
    }
}

/// Many albums have a "2 Stored.wav" in them.
#[test]
fn each_album_has_its_own_places() {
    let _on = crate::audio::force(true);
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (first, second) = (album(a.path()), album(b.path()));
    assert_eq!(first.name(1), second.name(1));
    let mut core = test_core();
    let place = Duration::from_secs(700);
    core.source = first.clone();
    core.keep_place(1, place);
    assert_eq!((core.place_of(1), core.place_of(2)), (Some(place), None));
    core.source = second;
    assert_eq!(core.place_of(1), None);
    core.source = first;
    assert_eq!(core.place_of(1), Some(place));
}
