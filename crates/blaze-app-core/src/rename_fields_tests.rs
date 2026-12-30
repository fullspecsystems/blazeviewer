use super::*;

/// A folder of its own for each test, gone afterwards.
struct Folder(PathBuf);

impl Folder {
    fn new(what: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("blaze-rename-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const ALL: Wanted = Wanted {
    changed: false,
    inside: true,
    sound: false,
};

fn look(path: &Path, wanted: Wanted) -> File {
    read(path, wanted, &|_| 0, &AtomicBool::new(false))
}

/// What it has, but for what every file has.
fn found(file: &File) -> Vec<String> {
    let mut all: Vec<String> = file
        .has
        .iter()
        .filter(|(id, _)| !KNOWN.contains(id) && **id != "date modified")
        .map(|(id, text)| format!("{id}={text}"))
        .collect();
    all.sort();
    all
}

/// An ID3v2.3 tag with these frames, and a little of an MP3 behind it.
#[cfg(feature = "ffprobe")]
fn mp3(frames: &[(&str, &str)]) -> Vec<u8> {
    let mut body = Vec::new();
    for (id, text) in frames {
        body.extend_from_slice(id.as_bytes());
        body.extend_from_slice(&(text.len() as u32 + 1).to_be_bytes());
        body.extend_from_slice(&[0, 0, 0]);
        body.extend_from_slice(text.as_bytes());
    }
    let n = body.len() as u32;
    let mut all = b"ID3\x03\0\0".to_vec();
    all.extend([n >> 21, n >> 14, n >> 7, n].map(|b| (b & 0x7f) as u8));
    all.extend(body);
    all.extend([0xff, 0xfb, 0x90, 0]);
    all.resize(all.len() + 2000, 0);
    all
}

fn exif_of(fields: &[(exif::Tag, exif::Value)]) -> Vec<u8> {
    let fields: Vec<exif::Field> = fields
        .iter()
        .map(|(tag, value)| exif::Field {
            tag: *tag,
            ifd_num: exif::In::PRIMARY,
            value: value.clone(),
        })
        .collect();
    let mut writer = exif::experimental::Writer::new();
    fields.iter().for_each(|f| writer.push_field(f));
    let mut tiff = io::Cursor::new(Vec::new());
    writer.write(&mut tiff, false).unwrap();
    tiff.into_inner()
}

/// The beginning of a JPEG of 40 by 30 pixels with this EXIF, and `before` it, as other programs may put something there.
fn jpeg(tiff: &[u8], before: usize) -> Vec<u8> {
    let mut plain = Vec::new();
    let segment = |marker: u8, body: &[u8]| {
        let mut all = vec![0xff, marker];
        all.extend_from_slice(&(body.len() as u16 + 2).to_be_bytes());
        all.extend_from_slice(body);
        all
    };
    plain.extend([0xff, 0xd8]);
    for at in (0..before).step_by(60_000) {
        plain.extend(segment(0xef, &vec![7; 60_000.min(before - at)]));
    }
    if !tiff.is_empty() {
        plain.extend(segment(0xe1, &[b"Exif\0\0", tiff].concat()));
    }
    plain.extend(segment(0xc0, &[8, 0, 30, 0, 40, 1, 1, 0x11, 0]));
    plain.extend([0xff, 0xd9]);
    plain
}

fn text(s: &str) -> exif::Value {
    exif::Value::Ascii(vec![s.as_bytes().to_vec()])
}

fn number(num: u32, denom: u32) -> exif::Value {
    exif::Value::Rational(vec![exif::Rational { num, denom }])
}

fn degrees(d: u32, m: u32, s: u32) -> exif::Value {
    exif::Value::Rational(
        [d, m, s]
            .map(|num| exif::Rational { num, denom: 1 })
            .to_vec(),
    )
}

fn vancouver() -> Vec<u8> {
    use exif::Tag;
    exif_of(&[
        (Tag::Make, text("Apple")),
        (Tag::Model, text("iPhone 17 Pro")),
        (Tag::DateTimeOriginal, text("2026:06:14 09:12:05")),
        (Tag::LensModel, text("back camera 6.86mm f/1.78")),
        (Tag::PhotographicSensitivity, exif::Value::Short(vec![125])),
        (Tag::FNumber, number(18, 10)),
        (Tag::ExposureTime, number(1, 700)),
        (Tag::FocalLength, number(24, 1)),
        (Tag::GPSLatitudeRef, text("N")),
        (Tag::GPSLatitude, degrees(49, 18, 6)),
        (Tag::GPSLongitudeRef, text("W")),
        (Tag::GPSLongitude, degrees(123, 8, 30)),
    ])
}

// A build without codecs has no songs.
#[cfg(feature = "ffprobe")]
#[test]
fn a_song_has_its_tags() {
    let folder = Folder::new("song");
    let song = mp3(&[
        ("TIT2", "Low Tide"),
        ("TPE1", "The Paper Lanterns"),
        ("TPE2", "Various"),
        ("TALB", "Harbour Lights"),
        ("TRCK", "03/12"),
        ("TPOS", "0"),
        ("TYER", "2009"),
        ("TCOM", "  "),
    ]);
    let file = look(&folder.file("a.b.MP3", &song), ALL);
    assert_eq!(
        found(&file),
        [
            "album artist=Various",
            "album=Harbour Lights",
            "artist=The Paper Lanterns",
            "title=Low Tide",
            "track=3",
            "tracks=12",
            "year=2009"
        ]
    );
    assert_eq!((file.name.as_str(), file.unread), ("a.b.MP3", None));
    assert_eq!(file.has["ending"], "MP3");
    assert_eq!(
        file.has["folder"],
        folder.0.file_name().unwrap().to_str().unwrap()
    );
    assert!(found(&look(&folder.file("none.mp3", &mp3(&[])), ALL)).is_empty());
}

#[test]
fn a_photo_has_its_date_and_place() {
    let folder = Folder::new("photo");
    let all = [
        "aperture=f1.8",
        "camera=iPhone 17 Pro",
        "city=Vancouver",
        "country=Canada",
        "date=2026-06-14",
        "day=14",
        "exposure=1-700 s",
        "focal length=24 mm",
        "height=30",
        "iso=125",
        "lens=back camera 6.86mm f/1.78",
        "month name=June",
        "month=06",
        "time=09.12.05",
        "width=40",
        "year=2026",
    ];
    // At its beginning, and behind more than is read at first.
    for before in [0, 300_000, 3_000_000] {
        let path = folder.file("a.jpg", &jpeg(&vancouver(), before));
        assert_eq!(found(&look(&path, ALL)), all, "{before}");
    }
    let size = ["height=30", "width=40"];
    assert_eq!(
        found(&look(&folder.file("b.jpg", &jpeg(&[], 0)), ALL)),
        size
    );
    // A clock that nobody has set, and a date without a time.
    let on = |date: &str| {
        let tiff = exif_of(&[(exif::Tag::DateTimeOriginal, text(date))]);
        look(&folder.file("c.jpg", &jpeg(&tiff, 0)), ALL)
    };
    assert_eq!(found(&on("1980:01:01 00:00:00")), size);
    assert_eq!(found(&on("0000:00:00 00:00:00")), size);
    assert_eq!(on("2001:02:03").has.get("time"), None);
    assert_eq!(on("2001:02:03").has["date"], "2001-02-03");
}

/// A broken file has nothing, and one that's gone can't be read.
#[test]
fn what_nobody_can_read_is_not_missing_something() {
    let folder = Folder::new("broken");
    for name in [
        "a.jpg", "a.heic", "a.arw", "a.png", "a.mp3", "a.m4a", "a.flac", "a.txt",
    ] {
        let file = look(
            &folder.file(name, b"\xff\xd8\xff\xe1\xff\xffExif\0\0II*\0"),
            ALL,
        );
        assert_eq!((found(&file).len(), file.unread), (0, None), "{name}");
    }
    let gone = folder.0.join("gone.jpg");
    assert_eq!(look(&gone, ALL).unread, Some(Unread::Failed));
    assert_eq!(
        look(&gone, Wanted::default()).unread,
        None,
        "nobody has asked"
    );
}

#[test]
fn only_what_is_asked_for_is_read() {
    let of = |ids: &[&str]| Wanted::of(&ids.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert_eq!(of(&["name", "counter", "ending"]), Wanted::default());
    assert_eq!(of(&["title", "name"]), ALL);
    assert_eq!(
        (of(&["length"]).inside, of(&["length"]).sound),
        (false, true)
    );
    assert!(ALL.covers(Wanted::default()) && !ALL.covers(of(&["length"])));
    let folder = Folder::new("asked");
    let path = folder.file("a.jpg", &jpeg(&vancouver(), 0));
    assert!(found(&look(&path, of(&["name"]))).is_empty());
}

/// By the clock here, not by the one in Greenwich.
#[test]
fn the_day_it_was_changed_is_the_local_one() {
    let folder = Folder::new("changed");
    let path = folder.file("a.txt", b"");
    let at = std::time::UNIX_EPOCH + Duration::from_secs(1_781_402_400); // 2026-06-14 02:00 UTC
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(at)
        .unwrap();
    let day = |hours: i64| {
        let file = read(
            &path,
            Wanted::default(),
            &|_| hours * 3600,
            &AtomicBool::new(false),
        );
        file.has["date modified"].clone()
    };
    assert_eq!(
        (day(0).as_str(), day(-7).as_str()),
        ("2026-06-14", "2026-06-13")
    );
}

/// All of them come, each with its number, and after it's called off nobody goes on.
#[cfg(feature = "ffprobe")]
#[test]
fn many_are_read_at_once() {
    let folder = Folder::new("many");
    let paths: Vec<PathBuf> = (0..200)
        .map(|n| folder.file(&format!("{n}.mp3"), &mp3(&[("TIT2", &format!("Song {n}"))])))
        .collect();
    let (woken, wakes) = std::sync::mpsc::channel();
    let woken = std::sync::Mutex::new(woken);
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        let _ = woken.lock().unwrap().send(());
    });
    let mut reading = Reading::start(paths.clone(), ALL, Arc::new(|_| 0), wake.clone()).unwrap();
    let mut titles = vec![String::new(); paths.len()];
    while reading.left() > 0 {
        wakes
            .recv_timeout(Duration::from_secs(10))
            .expect("somebody is still reading");
        for (n, file) in reading.take() {
            titles[n] = file.has["title"].clone();
        }
    }
    let expected: Vec<String> = (0..200).map(|n| format!("Song {n}")).collect();
    assert_eq!(titles, expected);
    drop(Reading::start(paths, ALL, Arc::new(|_| 0), wake).unwrap());
    let mut none = Reading::start(Vec::new(), ALL, Arc::new(|_| 0), Arc::new(|| {})).unwrap();
    assert!(none.left() == 0 && none.take().is_empty());
}

/// One song in every kind of file that people have, as FFmpeg writes it, and all of them get the same name.
/// `cargo test -p blaze-app-core --features ffprobe --lib -- --ignored every_format`
#[cfg(feature = "ffprobe")]
#[test]
#[ignore = "needs the ffmpeg program"]
fn every_format_gives_the_same_name() {
    let folder = Folder::new("formats");
    let title = "Ωδή/שלום 山 é";
    let tags = [
        ("title", title),
        ("artist", "Nora Vale"),
        ("album", "Two: Rooms"),
        ("track", "3/12"),
        ("date", "2009"),
        ("genre", "Folk"),
    ];
    let kinds: [(&str, &[&str]); 14] = [
        ("v23.mp3", &["-id3v2_version", "3"]),
        ("v24.mp3", &["-id3v2_version", "4"]),
        ("a.m4a", &[]),
        ("b.flac", &[]),
        ("c.ogg", &["-c:a", "flac"]),
        ("d.opus", &["-c:a", "libopus"]),
        ("e.wma", &[]),
        ("f.mka", &["-c:a", "flac"]),
        ("g.aiff", &["-write_id3v2", "1"]),
        ("h.wv", &[]),
        ("i.tta", &[]),
        ("j.mp4", &["-c:a", "aac"]),
        ("k.webm", &["-c:a", "libopus"]),
        ("l.wav", &[]),
    ];
    let make = |(name, more): (&str, &[&str])| {
        let mut ffmpeg = std::process::Command::new("ffmpeg");
        ffmpeg.args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=r=48000:d=1",
            "-ac",
            "2",
        ]);
        for (id, text) in tags {
            ffmpeg.args(["-metadata", &format!("{id}={text}")]);
        }
        let path = folder.0.join(name);
        let made = ffmpeg
            .args(more)
            .arg(&path)
            .status()
            .expect("ffmpeg")
            .success();
        assert!(made, "{name}");
        path
    };
    let everything = Wanted {
        changed: true,
        inside: true,
        sound: true,
    };
    let files: Vec<File> = kinds.map(|kind| look(&make(kind), everything)).into();
    for file in &files {
        println!("{}: {}", file.name, found(file).join(" | "));
    }
    let pattern = "%artist%/%year% %album%/$num(%track%,2)[ of %tracks%] %title%".to_string();
    let rows = crate::rename_many::new_names(
        &files,
        &crate::rename_many::Way::Pattern(pattern),
        crate::rename_many::Extras::default(),
        blaze_pattern::Rules::MAC,
        &Default::default(),
    )
    .unwrap();
    for (n, (row, file)) in rows.iter().zip(&files).enumerate() {
        let number = if n == 0 {
            String::new()
        } else {
            format!(" {}", n + 1)
        };
        let ending = file.name.rsplit('.').next().unwrap();
        assert_eq!(
            row.folders,
            ["Nora Vale", "2009 Two- Rooms"],
            "{}",
            file.name
        );
        let name = row.name.replace(" of 12", "");
        assert_eq!(
            name,
            format!("03 Ωδή-שלום 山 é{number}.{ending}"),
            "{}",
            file.name
        );
    }
}

/// A phone says it by the clock of the place. What a camera leaves in the index is by Greenwich, and a sold film has its own year.
#[test]
fn a_film_has_its_date_and_place() {
    let shot = |taken: Option<&str>, made: Option<i64>, year: &str| {
        let shot = blaze_tags::Shot {
            taken: taken.map(String::from),
            made,
            place: Some((49.3017, -123.1417)),
            make: Some("Apple".into()),
            model: None,
        };
        let mut has = Has::new();
        put(&mut has, "year", year.into());
        film(&shot, &|_| -7 * 3600, &mut has);
        let of = |id: &str| has.get(id).cloned().unwrap_or_default();
        assert_eq!(
            (of("city"), of("camera")),
            ("Vancouver".into(), "Apple".into())
        );
        [of("date"), of("time"), of("year")].join(" ")
    };
    let night = Some(1_781_402_405); // 2026-06-14 02:00:05 UTC
    assert_eq!(
        shot(Some("2026-06-14T18:40:11+0200"), night, ""),
        "2026-06-14 18.40.11 2026"
    );
    assert_eq!(shot(Some("2026-06-14"), night, ""), "2026-06-14  2026");
    assert_eq!(shot(None, night, ""), "2026-06-13 19.00.05 2026");
    assert_eq!(shot(None, night, "1999"), "2026-06-13 19.00.05 1999");
    assert_eq!(shot(Some("yesterday ünd só wéiter"), None, ""), "  ");
    assert_eq!(shot(None, None, ""), "  ");
}

/// What Blaze finds in a folder of somebody's own photos and songs, and how long that takes. Only numbers, never what's in them:
/// `BLAZE_RENAME_FOLDER=… cargo test --release -p blaze-app-core --features ffprobe --lib -- --ignored --nocapture real_photos`
#[test]
#[ignore = "needs a folder"]
fn real_photos() {
    let folder =
        PathBuf::from(std::env::var_os("BLAZE_RENAME_FOLDER").expect("BLAZE_RENAME_FOLDER"));
    type Kind<'a> = (usize, HashMap<&'a str, usize>, Vec<Duration>);
    let mut kinds: std::collections::BTreeMap<String, Kind> = Default::default();
    let mut folders = vec![folder];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                folders.push(path);
                continue;
            }
            if classify_library_file(&path).is_none() {
                continue;
            }
            let clock = std::time::Instant::now();
            let file = look(&path, ALL);
            let kind = path
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase();
            let (all, has, times) = kinds.entry(kind).or_default();
            *all += 1;
            times.push(clock.elapsed());
            file.has
                .keys()
                .for_each(|&id| *has.entry(id).or_default() += 1);
            *has.entry("unread").or_default() += usize::from(file.unread.is_some());
        }
    }
    for (kind, (all, has, mut times)) in kinds {
        times.sort();
        let n = |id: &str| has.get(id).copied().unwrap_or(0);
        println!(
            "{kind:>5} {all:5} files: date {}, camera {}, city {}, size {}, title {}, unread {}, median {:?}, slowest {:?}",
            n("date"), n("camera"), n("city"), n("width"), n("title"), n("unread"), times[times.len() / 2], times[times.len() - 1]
        );
    }
}
