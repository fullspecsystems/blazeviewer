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
    if t.clock_parts().is_empty() {
        check_chapter_clock(t, Duration::ZERO);
    } else {
        for (start, part) in t.clock_parts() {
            check_chapter_clock(part.clone(), *start);
        }
    }
}

fn check_chapter_clock(t: Arc<Title>, start: Duration) {
    let mut reader = Reader::open(t.clone()).unwrap();
    let mut sector = [0; DVD_SECTOR];
    let mut pts = Vec::new();
    for e in &t.extents {
        reader.read_at(e.start, &mut sector).unwrap();
        if let Ok(nav) = oxideav_dvd::NavPack::parse(&sector) {
            pts.push(nav.pci.vobu_s_ptm.wrapping_add(e.pts_offset));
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
                let seconds = start.as_secs_f64()
                    + f64::from(
                        nav.pci
                            .vobu_s_ptm
                            .wrapping_add(pair[1].pts_offset)
                            .wrapping_sub(pts[0]),
                    ) / 90_000.;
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
        .unwrap_or_default(); // A final clock may contain only the tail of a chapter.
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

#[test]
fn dvd_episode_omits_only_a_terminal_navigation_cell_and_its_mark() {
    let tmp = disc();
    vob(&tmp, "VTS_01_1.VOB", LEN);
    let dir = Directory::open(tmp.path(), &|| false).unwrap();
    let mut set = Set::load(&dir, 1, &|| false).unwrap();
    let bytes = fs::read(tmp.path().join("VIDEO_TS.IFO")).unwrap();
    let offset = VmgIfo::parse(&bytes).unwrap().tt_srpt_sector as usize * DVD_SECTOR;
    let entry = &TtSrpt::parse(&bytes[offset..]).unwrap().entries[1];
    let i = usize::from(set.ifo.entry_pgcn_for_title(2).unwrap() - 1);
    let cells = &mut set.ifo.pgcs[i].cells;
    cells[0].playback_time.minutes = 20;
    let end = &mut cells[2];
    end.category_byte0 = 0x02; // STC discontinuity, plain non-interleaved cell
    end.playback_time.seconds = 0;
    end.playback_time.frames = 15;
    end.first_vobu_start_sector = 0;
    end.last_vobu_start_sector = 0;
    end.last_vobu_end_sector = 3;
    let title = set.title(entry, 2).unwrap();
    assert_eq!(title.chapters, [0, 1_205_204].map(Duration::from_millis));
    assert_eq!(title.duration, Duration::from_millis(1_209_208));
    assert_eq!(title.extents.len(), 2);
    assert!(title.extents.iter().all(|e| e.offset >= 4 * SECTOR));

    // Neither a real reset in a Play All title nor a programme segment
    // that happens to be at the start of the set is safe to discard.
    set.ifo.pgcs[i].cells[2].playback_time.seconds = 10;
    assert_eq!(set.title(entry, 2).unwrap_err(), Unavailable::Unsupported);
    set.ifo.pgcs[i].cells[2].playback_time.seconds = 0;
    set.ifo.pgcs[i].cells[2].last_vobu_end_sector = 900;
    assert_eq!(set.title(entry, 2).unwrap_err(), Unavailable::Unsupported);
    set.ifo.pgcs[i].cells[2].last_vobu_end_sector = 3;
    set.ifo.pgcs[i].cells[0].playback_time.minutes = 0;
    set.ifo.pgcs[i].cells[2].playback_time.frames = 0;
    set.ifo.pgcs[i].cells[2].playback_time.seconds = 1;
    set.ifo.pgcs[i].cells[2].last_vobu_end_sector = 4;
    assert_eq!(set.title(entry, 2).unwrap().chapters.len(), 2);
    set.ifo.pgcs[i].cells.swap(1, 2);
    assert_eq!(set.title(entry, 2).unwrap_err(), Unavailable::Unsupported);

    // Bonus clips can share a short closing card before the same end
    // marker. A real clock reset without that shared tail is unsupported.
    set.ifo.pgcs[i].cells.swap(1, 2);
    let card = &mut set.ifo.pgcs[i].cells[1];
    card.category_byte0 = 2;
    card.playback_time.seconds = 3;
    card.first_vobu_start_sector = 7000;
    card.last_vobu_start_sector = 7040;
    card.last_vobu_end_sector = 7049;
    let end = &mut set.ifo.pgcs[i].cells[2];
    end.first_vobu_start_sector = 7050;
    end.last_vobu_start_sector = 7050;
    end.last_vobu_end_sector = 7053;
    assert_eq!(set.title(entry, 2).unwrap_err(), Unavailable::Unsupported);
    let other = set.ifo.pgcs[i].clone();
    set.ifo.pgcs.push(other);
    assert_eq!(set.title(entry, 2).unwrap().chapters, [Duration::ZERO]);
}

#[test]
fn dvd_one_second_navigation_does_not_round_up_to_a_playable_title() {
    let tmp = disc();
    vob(&tmp, "VTS_01_1.VOB", LEN);
    let dir = Directory::open(tmp.path(), &|| false).unwrap();
    let mut set = Set::load(&dir, 1, &|| false).unwrap();
    let bytes = fs::read(tmp.path().join("VIDEO_TS.IFO")).unwrap();
    let offset = VmgIfo::parse(&bytes).unwrap().tt_srpt_sector as usize * DVD_SECTOR;
    let entry = &TtSrpt::parse(&bytes[offset..]).unwrap().entries[0];
    let i = usize::from(set.ifo.entry_pgcn_for_title(1).unwrap() - 1);
    let cell = &mut set.ifo.pgcs[i].cells[0];
    cell.playback_time.seconds = 1;
    cell.last_vobu_start_sector = 4;
    cell.last_vobu_end_sector = 4;
    assert_eq!(set.title(entry, 1).unwrap_err(), Unavailable::Unsupported);
    set.ifo.pgcs[i].cells[0].last_vobu_end_sector = 1204;
    assert!(set.title(entry, 1).is_ok(), "keep a short real clip");
}

fn nav_sector(start: u32, end: u32) -> [u8; DVD_SECTOR] {
    let mut sector = [0; DVD_SECTOR];
    sector[..45].copy_from_slice(&[
        0, 0, 1, 0xba, 0x44, 0, 4, 0, 4, 1, 1, 0x89, 0xc3, 0xf8, 0, 0, 1, 0xbb, 0, 18, 0x80, 0xc4,
        0xe1, 8, 0xe1, 0x7f, 0xb9, 0xe0, 0xe6, 0xb8, 0xc0, 0x20, 0xbd, 0xc0, 0, 0xbf, 0xe0, 2, 0,
        0, 1, 0xbf, 3, 0xd4, 0,
    ]);
    sector[0x39..0x3d].copy_from_slice(&start.to_be_bytes());
    sector[0x3d..0x41].copy_from_slice(&end.to_be_bytes());
    sector[0x400..0x407].copy_from_slice(&[0, 0, 1, 0xbf, 3, 0xfa, 1]);
    sector
}

#[test]
fn terminal_navigation_pack_has_time_but_no_playable_frames() {
    let tmp = disc();
    let mut v = vob(&tmp, "VTS_01_1.VOB", LEN);
    let dir = Directory::open(tmp.path(), &|| false).unwrap();
    let mut set = Set::load(&dir, 1, &|| false).unwrap();
    let bytes = fs::read(tmp.path().join("VIDEO_TS.IFO")).unwrap();
    let offset = VmgIfo::parse(&bytes).unwrap().tt_srpt_sector as usize * DVD_SECTOR;
    let entry = &TtSrpt::parse(&bytes[offset..]).unwrap().entries[1];
    let i = usize::from(set.ifo.entry_pgcn_for_title(2).unwrap() - 1);
    let cell = &mut set.ifo.pgcs[i].cells[2];
    let last = cell.last_vobu_end_sector;
    cell.last_vobu_start_sector = last;
    let original = set.title(entry, 2).unwrap(); // no valid NAV yet

    // Minimal MPEG-PS pack with PCI and DSI. The final 12 NTSC frames
    // exist only in the navigation clock. No audio or video follows.
    let mut sector = nav_sector(90_000, 126_036);
    for payload in [0u32, 1] {
        sector[0x40f..0x413].copy_from_slice(&payload.to_be_bytes());
        v.seek(SeekFrom::Start(u64::from(last) * SECTOR)).unwrap();
        v.write_all(&sector).unwrap();
        let title = set.title(entry, 2).unwrap();
        assert_eq!(title.len, original.len);
        assert_eq!(title.chapters, original.chapters);
        let trim = if payload == 0 { 400_400 } else { 0 };
        assert_eq!(
            original.duration - title.duration,
            Duration::from_micros(trim)
        );
    }
}

#[test]
fn concert_layer_change_falls_back_to_split_readers_without_clocks() {
    let tmp = disc();
    let mut v = vob(&tmp, "VTS_01_1.VOB", LEN);
    let dir = Directory::open(tmp.path(), &|| false).unwrap();
    let mut set = Set::load(&dir, 1, &|| false).unwrap();
    let bytes = fs::read(tmp.path().join("VIDEO_TS.IFO")).unwrap();
    let offset = VmgIfo::parse(&bytes).unwrap().tt_srpt_sector as usize * DVD_SECTOR;
    let entry = &TtSrpt::parse(&bytes[offset..]).unwrap().entries[1];
    let i = usize::from(set.ifo.entry_pgcn_for_title(2).unwrap() - 1);
    let p = &mut set.ifo.pgcs[i];
    // Two sequential cells for programme 2, with a new clock halfway through.
    p.cells[1].playback_time.seconds = 2;
    let mut second = p.cells[1];
    let at = second.first_vobu_start_sector + 300;
    p.cells[1].last_vobu_start_sector = at - 50;
    p.cells[1].last_vobu_end_sector = at - 1;
    second.first_vobu_start_sector = at;
    second.category_byte0 = 2;
    p.cells.insert(2, second);
    p.number_of_cells += 1;
    p.program_map[2] = 4;
    v.seek(SeekFrom::Start(u64::from(at) * SECTOR - 1)).unwrap();
    v.write_all(b"ab").unwrap();
    let t = set.title(entry, 2).unwrap();
    assert_eq!(t.chapters, [0, 4004, 8008].map(Duration::from_millis));
    assert_eq!(t.duration, Duration::from_millis(12012));
    let parts = t.clock_parts();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[1].0, Duration::from_millis(6006));
    let (a, b) = (&parts[0].1, &parts[1].1);
    assert_eq!(a.byte_len() + b.byte_len(), t.byte_len());
    assert_eq!(b.duration, Duration::from_millis(6006));
    assert_eq!(b.chapters, [Duration::from_millis(2002)]);
    let mut buf = [0; 2];
    assert_eq!(
        Reader::open(a.clone())
            .unwrap()
            .read_at(a.byte_len() - 1, &mut buf)
            .unwrap(),
        1
    );
    assert_eq!(buf[0], b'a');
    Reader::open(b.clone())
        .unwrap()
        .read_at(0, &mut buf)
        .unwrap();
    assert_eq!(buf[0], b'b');
    // With usable NAV timing the same programme can stay in one decoder.
    let put = |v: &mut fs::File, sector: u32, bytes: &[u8]| {
        v.seek(SeekFrom::Start(u64::from(sector) * SECTOR)).unwrap();
        v.write_all(bytes).unwrap();
    };
    put(
        &mut v,
        set.ifo.pgcs[i].cells[0].first_vobu_start_sector,
        &nav_sector(5400, 54000),
    );
    put(&mut v, at - 50, &nav_sector(510_000, 545_940));
    put(&mut v, at, &nav_sector(7748, 85_826));
    // Video with both PTS and DTS, private audio with just PTS.
    let mut picture = nav_sector(0, 0);
    picture[14..33].copy_from_slice(&[
        0, 0, 1, 0xe0, 7, 236, 128, 192, 10, 49, 0, 1, 60, 137, 17, 0, 1, 37, 19,
    ]);
    let mut sound = picture;
    sound[17..29].copy_from_slice(&[0xbd, 7, 236, 128, 128, 5, 33, 0, 1, 79, 199, 0x81]);
    put(&mut v, at - 1, &picture);
    put(&mut v, at + 1, &picture);
    put(&mut v, at + 2, &sound);
    let joined = set.title(entry, 2).unwrap();
    assert_eq!(joined.chapters, t.chapters);
    assert_eq!(joined.duration, t.duration);
    assert!(
        joined.clock_parts().is_empty(),
        "restart at a known clock reset"
    );
    let mut reader = Reader::open(Arc::new(joined)).unwrap();
    let offset = a.byte_len() - SECTOR;
    let mut all = [0u8; 4 * DVD_SECTOR];
    assert_eq!(reader.read_at(offset, &mut all).unwrap(), all.len());
    assert_eq!(&all[..DVD_SECTOR], &picture);
    assert_eq!(
        &all[2 * DVD_SECTOR + 23..2 * DVD_SECTOR + 33],
        &[49, 0, 33, 169, 41, 17, 0, 33, 145, 179]
    );
    assert_eq!(
        &all[3 * DVD_SECTOR + 23..3 * DVD_SECTOR + 29],
        &[33, 0, 33, 188, 103, 0x81]
    );
    // A demuxer may seek inside a timestamp. Unaligned reads and whole
    // sectors must give the exact same view and leave the VOB intact.
    for first in [2 * DVD_SECTOR + 25, 3 * DVD_SECTOR + 26, 23, DVD_SECTOR - 1] {
        let mut slice = vec![0; all.len() - first - 1];
        reader.read_at(offset + first as u64, &mut slice).unwrap();
        assert_eq!(slice, all[first..all.len() - 1]);
        let mut single = [0];
        reader.read_at(offset + first as u64, &mut single).unwrap();
        assert_eq!(single[0], all[first]);
    }
    let mut v = fs::File::open(tmp.path().join("VTS_01_1.VOB")).unwrap();
    v.seek(SeekFrom::Start(u64::from(at + 1) * SECTOR)).unwrap();
    let mut raw = [0; DVD_SECTOR];
    v.read_exact(&mut raw).unwrap();
    assert_eq!(raw, picture);

    set.ifo.pgcs[i].cells[2].first_vobu_start_sector += 1;
    assert_eq!(set.title(entry, 2).unwrap_err(), Unavailable::Unsupported);
}

#[test]
fn a_layer_flag_alone_does_not_require_a_decoder_restart() {
    let before = Some((543498, 588543));
    assert!(clocks_touch(before, Some((588543, 633588))));
    assert!(!clocks_touch(before, Some((48003, 93048))));
    assert!(!clocks_touch(before, None));
    assert!(!clocks_touch(None, None));
    assert!(!clocks_touch(Some((0, 0)), Some((0, 0))));
}
