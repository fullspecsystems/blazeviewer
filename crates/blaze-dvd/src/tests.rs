use super::*;
use std::io::{Seek, SeekFrom, Write};

fn disc() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["VIDEO_TS.IFO", "VTS_01_0.IFO"] {
        fs::copy(
            Path::new("tests/fixtures").join(name),
            tmp.path().join(name),
        )
        .unwrap();
    }
    tmp
}

fn vob(tmp: &tempfile::TempDir, name: &str, len: u64) -> fs::File {
    let f = fs::File::create(tmp.path().join(name)).unwrap();
    f.set_len(len).unwrap();
    f
}
const LEN: u64 = 12_304_384;

#[test]
fn dvd_muxed_titles_do_not_play_the_menu_or_each_other() {
    let tmp = disc();
    vob(&tmp, "VTS_01_0.VOB", LEN * 2);
    vob(&tmp, "VTS_01_1.VOB", LEN);
    let list = scan(tmp.path(), || false).unwrap().titles;
    assert_eq!(list.len(), 2);
    let main = &list[0];
    assert_eq!(
        (main.number, main.main, main.duration.as_secs()),
        (2, true, 12)
    );
    assert_eq!(main.chapters, [0, 4004, 8008].map(Duration::from_millis));
    assert_eq!(main.languages[&0x80], "en");
    assert_eq!(main.languages[&0x81], "fr");
    assert_eq!(main.subtitles[0].language.as_deref(), Some("es"));
    assert_eq!(main.subtitles[0].id, 0x20);
    assert_eq!(list[1].number, 1);
    assert!(list[1].subtitles.is_empty());
    assert_eq!(main.len + list[1].len, LEN);
}

#[test]
fn dvd_cross_file_read_and_seek_are_relative_to_the_title() {
    let tmp = disc();
    let split = 4 * 1024 * 1024;
    let mut a = vob(&tmp, "VTS_01_1.VOB", split);
    let mut b = vob(&tmp, "VTS_01_2.VOB", LEN - split);
    a.seek(SeekFrom::End(-3)).unwrap();
    a.write_all(b"abc").unwrap();
    b.write_all(b"def").unwrap();
    let mut list = scan(tmp.path(), || false).unwrap().titles;
    let boundary = split - list[1].len;
    let title = Arc::new(list.remove(0));
    let mut stream = Reader::open(title.clone()).unwrap();
    let mut data = [0; 6];
    assert_eq!(stream.read_at(boundary - 3, &mut data).unwrap(), 6);
    assert_eq!(&data, b"abcdef");
    assert_eq!(stream.read_at(title.len - 1, &mut data).unwrap(), 1);
    assert_eq!(stream.read_at(title.len, &mut data).unwrap(), 0);
    assert_eq!(stream.read_at(boundary - 3, &mut data).unwrap(), 6);
    assert_eq!(&data, b"abcdef");
}

#[test]
fn dvd_rejects_incomplete_titles_and_cancellation() {
    let tmp = disc();
    vob(&tmp, "VTS_01_1.VOB", LEN - 2048);
    vob(&tmp, "VTS_01_3.VOB", 2048);
    assert!(scan(tmp.path(), || false).unwrap().incomplete);
    assert!(scan(tmp.path(), || true).is_err());
}

#[test]
fn dvd_episodes_have_no_confident_main_feature() {
    assert!(!dominant(2700, 2695));
    assert!(!dominant(5400, 2700)); // a play-all plus episodes
    assert!(dominant(7000, 905));
    assert!(dominant(12, 3));
}

#[test]
fn dvd_incomplete_disc_keeps_complete_titles_without_promoting_extras() {
    let tmp = disc();
    vob(&tmp, "VTS_01_1.VOB", LEN - 2048);
    let list = scan(tmp.path(), || false).unwrap();
    assert!(list.incomplete);
    assert_eq!(list.titles.len(), 1);
    assert_eq!(list.titles[0].number, 1);
    assert!(!list.titles[0].main);
    fs::write(tmp.path().join("VIDEO_TS.IFO"), b"partial").unwrap();
    assert!(matches!(
        scan(tmp.path(), || false),
        Err(Unavailable::Incomplete)
    ));
}

#[test]
fn dvd_captions_have_correct_color_alpha_and_forced_display() {
    let tmp = disc();
    vob(&tmp, "VTS_01_1.VOB", LEN);
    let list = scan(tmp.path(), || false).unwrap().titles;
    let data = include_bytes!("../tests/fixtures/captions.spu");
    let (forced, ordinary) = data.split_at(u16::from_be_bytes([data[0], data[1]]) as usize);
    let cue = list[0].caption(forced, true).unwrap();
    assert!(cue.stop_ms.abs_diff(2000) < 12);
    assert_eq!(cue.start_ms, 0);
    let i = 4 * ((402 - cue.y) * cue.width + 304 - cue.x);
    assert!(
        cue.rgba[i] > 250 && cue.rgba[i + 1] < 4 && cue.rgba[i + 2] < 4 && cue.rgba[i + 3] == 255
    );
    assert!(list[0].caption(ordinary, true).is_none());
    assert!(list[0].caption(ordinary, false).is_some());
    assert!(list[0].caption(&ordinary[..4], false).is_none());
}

#[test]
fn dvd_uses_backup_tables_and_case_insensitive_names() {
    let tmp = disc();
    vob(&tmp, "vts_01_1.vob", LEN);
    for stem in ["VTS_01_0", "VIDEO_TS"] {
        fs::rename(
            tmp.path().join(format!("{stem}.IFO")),
            tmp.path().join(format!("{}.bup", stem.to_lowercase())),
        )
        .unwrap();
    }
    fs::write(tmp.path().join("video_ts.ifo"), vec![0; 2048]).unwrap();
    let result = scan(tmp.path(), || false).unwrap();
    assert_eq!(result.titles.len(), 2);
    assert!(result.titles[0].main);
}

#[test]
fn dvd_never_uses_a_partial_read_after_a_removed_volume() {
    let tmp = disc();
    vob(&tmp, "VTS_01_1.VOB", LEN);
    let title = Arc::new(scan(tmp.path(), || false).unwrap().titles.remove(0));
    let mut reader = Reader::open(title.clone()).unwrap();
    vob(&tmp, "VTS_01_1.VOB", 0);
    let mut buf = [0; 1024];
    assert!(reader.read_at(0, &mut buf).is_err());
}

#[test]
#[ignore = "set BLAZE_DVD_FOLDER to a local DVD's VIDEO_TS folder with linear chapters"]
fn dvd_chapters_follow_stream_clock() {
    let path = PathBuf::from(std::env::var_os("BLAZE_DVD_FOLDER").unwrap());
    let t = Arc::new(scan(&path, || false).unwrap().titles.remove(0));
    let mut reader = Reader::open(t.clone()).unwrap();
    let mut sector = [0; DVD_SECTOR];
    let mut pts = Vec::new();
    for e in &t.extents {
        reader.read_at(e.start, &mut sector).unwrap();
        if let Ok(nav) = oxideav_dvd::NavPack::parse(&sector) {
            pts.push(nav.pci.vobu_s_ptm);
        }
    }
    // A chapter starts a cell, but some cells don't start chapters.
    assert!(!pts.is_empty());
    // Give Movie Lab the first nearby navigation timestamp in each
    // following file. A split can fall inside a VOBU.
    let mut joins = Vec::new();
    for pair in t.extents.windows(2) {
        if pair[0].file == pair[1].file {
            continue;
        }
        for i in 0..512 {
            let at = pair[1].start + i * SECTOR;
            if reader.read_at(at, &mut sector).unwrap() != DVD_SECTOR {
                break;
            }
            if let Ok(nav) = oxideav_dvd::NavPack::parse(&sector) {
                let seconds = f64::from(nav.pci.vobu_s_ptm.wrapping_sub(pts[0])) / 90_000.;
                joins.push(format!("{seconds:.3}"));
                break;
            }
        }
    }
    eprintln!("BLAZE_DVD_JOINS={}", joins.join(","));
    let worst = t
        .chapters
        .iter()
        .map(|mark| {
            pts.iter()
                .map(|p| {
                    let stamp =
                        Duration::from_secs_f64(f64::from(p.wrapping_sub(pts[0])) / 90_000.);
                    mark.abs_diff(stamp)
                })
                .min()
                .unwrap()
        })
        .max()
        .unwrap();
    eprintln!(
        "{} chapters, {} navigation timestamps, worst distance {:?}",
        t.chapters.len(),
        pts.len(),
        worst
    );
    assert!(worst < Duration::from_millis(500));
}

#[test]
fn dvd_captions_crop_transparent_margins_and_keep_screen_position() {
    let mut caption = Caption {
        x: 71,
        y: 33,
        width: 8,
        height: 5,
        rgba: vec![0; 8 * 5 * 4],
        start_ms: 0,
        stop_ms: 1500,
    };
    for i in [10, 27, 28] {
        caption.rgba[i * 4 + 3] = 128;
    }
    let c = caption.trim().unwrap();
    assert_eq!((c.x, c.y, c.width, c.height), (73, 34, 3, 3));
    assert_eq!(c.rgba.len(), 36);
    assert_eq!((c.rgba[3], c.rgba[31], c.rgba[35]), (128, 128, 128));
    assert!(Caption {
        rgba: vec![0; 36],
        ..c
    }
    .trim()
    .is_none());
}

#[test]
fn dvd_trailing_partial_sector_does_not_hide_a_complete_earlier_title() {
    let tmp = disc();
    vob(&tmp, "VTS_01_1.VOB", LEN - 1);
    // A copy must not move the second file down to cover the missing sector.
    vob(&tmp, "VTS_01_2.VOB", 4096);
    let result = scan(tmp.path(), || false).unwrap();
    assert!(result.incomplete);
    assert_eq!(result.titles.len(), 1);
    assert_eq!(result.titles[0].number, 1);
    assert!(!result.titles[0].main);
}
