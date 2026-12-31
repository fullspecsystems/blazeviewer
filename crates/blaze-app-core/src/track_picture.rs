//! What an audio file shows as its picture (task #179): the cover inside it, or the one beside it in
//! its folder, or a card with a note and its title.
//!
//! This runs on a decode worker and always comes back with something to show. How much may be read
//! from the file is up to the [`ReadAt`] it's given.
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use blaze_decode::audio_input::AudioFacts;
use blaze_decode::{decode_cover, DecodeError, DecodedImage, FitBox};
use blaze_hud::hud::Hud;
use blaze_tags::{Field, Picture, ReadAt, Refused, Tags};

use crate::metered::{Budget, Stop};
use crate::song_file::SongFile;
use crate::track_details;

/// Encoded. The largest covers sold are about 20 MB.
const MAX_COVER: u64 = 32 * 1024 * 1024;

pub struct Still {
    pub image: DecodedImage,
    /// Why the file couldn't be read to its end. After a cancelled job ([`Refused::Source`] with the
    /// reader's own error), the picture isn't the track's last word.
    pub stopped: Option<Refused>,
}

/// The picture of a song, for a decode worker. It only fails when it was cancelled.
pub fn of_file(
    song: SongFile<'_>,
    codec: &'static str,
    fit: Option<FitBox>,
    cancel: &AtomicBool,
) -> Result<DecodedImage, DecodeError> {
    if let Some(image) = crate::karaoke::still(song, codec, false) {
        return Ok(image);
    }
    // A file that can't be opened has a name all the same. Playing it says what's wrong.
    let Ok(mut file) = song.open(Budget::COVER_AND_TAGS, Some(cancel)) else {
        let image = card(stem(song.name()), fit);
        return Ok(DecodedImage { codec, ..image });
    };
    let one = still(file.as_mut(), song.folder(), song.name(), codec, fit);
    was_cancelled(&one.stopped)?;
    Ok(one.image)
}

/// The same for the window. Without a cover it's a clear pixel, with what the shell's card says.
pub fn on_screen(
    song: SongFile<'_>,
    codec: &'static str,
    fit: Option<FitBox>,
    cancel: &AtomicBool,
) -> Result<DecodedImage, DecodeError> {
    for_window(song, codec, fit, cancel, true)
}

/// [`on_screen`] for a thread that shouldn't wait. A song on another computer isn't opened for its facts,
/// except for a module: its layout goes by them, and it's small.
pub fn at_once(
    song: SongFile<'_>,
    codec: &'static str,
    fit: Option<FitBox>,
    cancel: &AtomicBool,
) -> Result<DecodedImage, DecodeError> {
    let facts = song.is_module() || song.is_local();
    for_window(song, codec, fit, cancel, facts)
}

fn for_window(
    song: SongFile<'_>,
    codec: &'static str,
    fit: Option<FitBox>,
    cancel: &AtomicBool,
    facts: bool,
) -> Result<DecodedImage, DecodeError> {
    if let Some(image) = crate::karaoke::still(song, codec, true) {
        return Ok(image);
    }
    let (mut tags, mut size, mut unread) = (Tags::default(), 0, true);
    if let Ok(mut file) = song.open(Budget::COVER_AND_TAGS, Some(cancel)) {
        (size, unread) = (file.len(), false);
        let (cover, found, stopped) = cover_of(file.as_mut(), song.folder(), fit);
        was_cancelled(&stopped)?;
        if let Some(cover) = cover {
            return Ok(DecodedImage { codec, ..cover });
        }
        tags = found;
    }
    // Neighbours are read in advance, and none of them is worth unpacking an archive's entry. But a module
    // is small, and its layout goes by what's in it.
    const SMALL: u64 = 16 << 20;
    let read = facts && (song.path().is_some() || song.is_module() && size <= SMALL);
    let facts = read.then(|| track_details::facts(song, codec, Some(cancel)));
    let facts = facts.flatten();
    if cancel.load(Ordering::Relaxed) {
        return Err(cancelled());
    }
    let facts = facts.unwrap_or_else(|| AudioFacts {
        format: codec.into(),
        ..Default::default()
    });
    let song = blaze_decode::SongCard {
        unread,
        ..track_details::card(&tags, song.name(), size, &facts)
    };
    Ok(DecodedImage {
        song: Some(song.into()),
        karaoke: false,
        ..crate::engine::clear_pixel(codec)
    })
}

/// All of it at once, for a look outside the app: the cover, if there is one, the card and the facts. `None`
/// for a file that can't be read.
#[cfg(feature = "ffprobe")]
pub fn for_a_look(
    song: SongFile<'_>,
    codec: &'static str,
    fit: FitBox,
    cancel: &AtomicBool,
) -> Option<(Option<DecodedImage>, blaze_decode::SongCard, AudioFacts)> {
    let mut file = song.open(Budget::COVER_AND_TAGS, Some(cancel)).ok()?;
    let size = file.len();
    let (cover, tags, _) = cover_of(file.as_mut(), song.folder(), Some(fit));
    let facts = track_details::facts(song, codec, Some(cancel))?;
    let card = track_details::card(&tags, song.name(), size, &facts);
    (!cancel.load(Ordering::Relaxed)).then_some((cover, card, facts))
}

/// The picture of the chapter that begins at `start`.
pub fn of_chapter(
    song: SongFile<'_>,
    start: Duration,
    fit: Option<FitBox>,
) -> Option<DecodedImage> {
    let mut file = song.open(Budget::COVER_AND_TAGS, None).ok()?;
    let tags = blaze_tags::tags(file.as_mut());
    let mut here = tags.chapters.iter();
    let picture = here.find_map(|c| {
        let picture = c.picture.as_ref();
        picture.filter(|_| Duration::from_millis(c.start_ms) == start)
    })?;
    decode_cover(&picture.load(file.as_mut(), MAX_COVER).ok()?, fit).ok()
}

fn cancelled() -> DecodeError {
    DecodeError::Corrupt("cover read cancelled".into())
}

fn was_cancelled(stopped: &Option<Refused>) -> Result<(), DecodeError> {
    match stopped {
        Some(Refused::Source(e)) if Stop::of(e) == Some(Stop::Cancelled) => Err(cancelled()),
        _ => Ok(()),
    }
}

/// The picture of the file `name`. `folder` is where a cover may be besides the file itself, and `codec` is
/// what the info line says about it.
pub fn still(
    src: &mut dyn ReadAt,
    folder: Option<&Path>,
    name: &str,
    codec: &'static str,
    fit: Option<FitBox>,
) -> Still {
    let (cover, tags, stopped) = cover_of(src, folder, fit);
    let title = || tags.get(Field::Title).next().unwrap_or(stem(name));
    let image = cover.unwrap_or_else(|| card(title(), fit));
    Still {
        image: DecodedImage { codec, ..image },
        stopped,
    }
}

/// Its cover, its folder's, or a podcast's first picture, and its tags.
fn cover_of(
    src: &mut dyn ReadAt,
    folder: Option<&Path>,
    fit: Option<FitBox>,
) -> (Option<DecodedImage>, Tags, Option<Refused>) {
    let mut tags = blaze_tags::tags(src);
    let mut stopped = tags.stopped.take();
    let mut load = |picture: Option<&Picture>| match picture?.load(src, MAX_COVER) {
        Ok(bytes) => decode_cover(&bytes, fit).ok(),
        Err(why @ Refused::Source(_)) => {
            stopped = Some(why);
            None
        }
        Err(_) => None,
    };
    let image = load(tags.cover());
    let image = image.or_else(|| in_folder(folder?, fit));
    let image = image.or_else(|| load(tags.chapters.iter().find_map(|c| c.picture.as_ref())));
    (image, tags, stopped)
}

fn stem(name: &str) -> &str {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    file.rsplit_once('.').map_or(file, |(stem, _)| stem)
}

/// A picture of nothing but the title, for a thumbnail.
pub fn card(title: &str, fit: Option<FitBox>) -> DecodedImage {
    static HUD: Mutex<Option<Option<Hud>>> = Mutex::new(None);
    let side = fit
        .map_or(1024, |f| f.max_width.min(f.max_height))
        .clamp(64, 1024);
    let mut hud = HUD.lock().unwrap_or_else(PoisonError::into_inner);
    let hud = hud.get_or_insert_with(Hud::load).as_ref();
    let drawn = hud.and_then(|hud| hud.render_card(title, side));
    // Without any font, at least it isn't a broken file.
    let blank = || {
        (
            [0x2B, 0x2B, 0x2B, 0xFF].repeat((side * side) as usize),
            side,
            side,
        )
    };
    let (pixels, width, height) = drawn.unwrap_or_else(blank);
    DecodedImage {
        width,
        height,
        orig_width: width,
        orig_height: height,
        codec: "Audio",
        format: blaze_decode::PixelFormat::Rgba8,
        pixels,
        is_preview: false,
        color: blaze_decode::ColorTransform::srgb(),
        peak: 1.0,
        animated: None,
        pages: None,
        model: None,
        recovered: None,
        taken: None,
        facts: None,
        song: None,
        karaoke: false,
    }
}

/// How good a file is as the cover of the songs beside it, the best being 0.
fn rank(name: &str) -> Option<usize> {
    let name = name.to_lowercase();
    let (stem, ext) = name.rsplit_once('.')?;
    let ext = ["jpg", "jpeg", "png", "webp"]
        .iter()
        .position(|e| *e == ext)?;
    let known = ["cover", "folder", "front", "album"];
    let stem = match known.iter().position(|k| *k == stem) {
        Some(n) => n,
        // Windows Media Player's: AlbumArt_{…}_Large.jpg, then AlbumArtSmall.jpg.
        None if stem.starts_with("albumart") => 4 + usize::from(!stem.ends_with("_large")),
        None => return None,
    };
    Some(stem * 8 + ext)
}

/// CD1, "Disc 2", "disk_03": part of an album whose cover may be one folder up.
fn is_disc(folder: &str) -> bool {
    let folder = folder.to_lowercase();
    let rest = ["cd", "disc", "disk", "dvd"]
        .iter()
        .find_map(|d| folder.strip_prefix(d));
    let rest = rest.map(|r| r.trim_start_matches([' ', '-', '_', '.', '#']));
    rest.is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
}

/// How long ago a folder must have changed for its time to tell of the next change. Some systems let it
/// stand still for a moment, and FAT counts in steps of two seconds.
const SETTLED: Duration = Duration::from_secs(3);

/// Whether a folder's time, and that of the one around it, would show that something is added now.
fn settled([folder, around]: [Option<SystemTime>; 2], now: SystemTime) -> bool {
    let old = |t: SystemTime| now.duration_since(t).is_ok_and(|age| age >= SETTLED);
    folder.is_some_and(old) && around.is_none_or(old)
}

/// What was asked about: a folder, and when it and the one around it had last changed.
type Asked = (PathBuf, [Option<SystemTime>; 2]);
/// Whoever asks first looks, and the others wait for that.
type Art = Arc<OnceLock<Option<PathBuf>>>;

/// The cover in a folder. All the songs of an album ask for the same one, so the last answer is kept
/// until something is added to the folder or the one around it, or taken out.
///
/// Nobody looks at a disk while holding the lock that everyone needs: on a share that has stopped answering
/// that took every decode thread, whatever drive its song was on (task #315).
fn folder_art(folder: &Path) -> Option<PathBuf> {
    folder_art_by(folder, look)
}

fn folder_art_by(folder: &Path, look: impl Fn(&Path) -> Option<PathBuf>) -> Option<PathBuf> {
    static LAST: Mutex<Option<(Asked, Art)>> = Mutex::new(None);
    let changed = |f: &Path| std::fs::metadata(f).and_then(|m| m.modified()).ok();
    let around = album_around(folder).and_then(changed);
    let asked = (folder.to_path_buf(), [changed(folder), around]);
    let art = {
        let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
        match last.as_ref().filter(|(before, _)| *before == asked) {
            Some((_, art)) => Arc::clone(art),
            None => {
                let art = Art::default();
                if settled(asked.1, SystemTime::now()) {
                    *last = Some((asked, Arc::clone(&art)));
                }
                art
            }
        }
    };
    art.get_or_init(|| look(folder)).clone()
}

/// The folder of the whole album, when this one is only a disc of it.
fn album_around(folder: &Path) -> Option<&Path> {
    folder.parent().filter(|_| {
        let name = folder.file_name().and_then(|n| n.to_str());
        name.is_some_and(is_disc)
    })
}

fn look(folder: &Path) -> Option<PathBuf> {
    let best = |folder: &Path| {
        let files = std::fs::read_dir(folder).ok()?.flatten();
        let ranked = files.filter_map(|f| Some((rank(f.file_name().to_str()?)?, f)));
        let ranked = ranked.filter(|(_, f)| f.file_type().is_ok_and(|t| t.is_file()));
        ranked
            .min_by_key(|(rank, f)| (*rank, f.file_name()))
            .map(|(_, f)| f.path())
    };
    best(folder).or_else(|| best(album_around(folder)?))
}

fn in_folder(folder: &Path, fit: Option<FitBox>) -> Option<DecodedImage> {
    let art = folder_art(folder)?;
    let len = std::fs::metadata(&art).ok()?.len();
    let bytes = (len <= MAX_COVER).then(|| std::fs::read(&art).ok())??;
    decode_cover(&bytes, fit).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIT: Option<FitBox> = Some(FitBox {
        max_width: 300,
        max_height: 200,
    });

    fn png(gray: u8) -> Vec<u8> {
        let mut out = Vec::new();
        let img = image::GrayImage::from_pixel(64, 64, image::Luma([gray]));
        let mut to = std::io::Cursor::new(&mut out);
        img.write_to(&mut to, image::ImageFormat::Png).unwrap();
        out
    }

    fn song(title: &str, cover: Option<&[u8]>) -> Vec<u8> {
        let frame = |id: &str, body: &[u8]| {
            [
                id.as_bytes(),
                &(body.len() as u32).to_be_bytes(),
                &[0, 0],
                body,
            ]
            .concat()
        };
        let mut body = frame("TIT2", &[b"\0", title.as_bytes()].concat());
        if let Some(cover) = cover {
            body.extend(frame("APIC", &[b"\0image/png\0\x03\0", cover].concat()));
        }
        let n = body.len();
        let size = [
            (n >> 21) as u8,
            (n >> 14) as u8 & 127,
            (n >> 7) as u8 & 127,
            n as u8 & 127,
        ];
        [
            &b"ID3\x03\0\0"[..],
            &size,
            &body,
            &[0xFF, 0xFB, 0x90, 0],
            &[0; 400],
        ]
        .concat()
    }

    fn shown(bytes: &[u8], path: Option<&Path>) -> DecodedImage {
        let folder = path.and_then(Path::parent);
        still(&mut &bytes[..], folder, "Album/My Song.mp3", "MP3", FIT).image
    }

    #[test]
    fn a_track_shows_its_own_cover_then_the_folders_then_a_card() {
        let folder = tempfile::tempdir().unwrap();
        let disc = folder.path().join("CD 2");
        std::fs::create_dir(&disc).unwrap();
        let path = disc.join("song.mp3");
        let gray = |img: &DecodedImage| img.pixels[0];
        let plain = song("Title", None);

        let card = shown(&plain, Some(&path));
        assert_eq!((card.width, card.height, card.codec), (200, 200, "MP3"));
        std::fs::write(folder.path().join("cover.png"), png(50)).unwrap();
        assert_eq!(
            gray(&shown(&plain, Some(&path))),
            50,
            "the album's, one folder up"
        );
        std::fs::write(disc.join("AlbumArt_{1}_Large.jpg"), png(60)).unwrap();
        assert_eq!(
            gray(&shown(&plain, Some(&path))),
            60,
            "its own folder's comes first"
        );
        std::fs::write(disc.join("Front.PNG"), png(70)).unwrap();
        std::fs::write(disc.join("back.png"), png(80)).unwrap();
        assert_eq!(gray(&shown(&plain, Some(&path))), 70);
        assert_eq!(
            gray(&shown(&song("Title", Some(&png(90))), Some(&path))),
            90
        );
        assert_eq!(
            gray(&shown(&song("Title", Some(b"not a picture")), Some(&path))),
            70
        );
        assert_eq!(
            shown(&plain, None).width,
            200,
            "in an archive, there's no folder"
        );
    }

    /// On some systems a folder's time stands still for a moment, and a cover that's added then doesn't
    /// change it (seen on Windows on ARM).
    #[cfg(unix)]
    #[test]
    fn a_cover_added_within_the_same_tick_is_found() {
        let folder = tempfile::tempdir().unwrap();
        let dir = std::fs::File::open(folder.path()).unwrap();
        let time = dir.metadata().unwrap().modified().unwrap();
        assert_eq!(folder_art(folder.path()), None);
        let cover = folder.path().join("cover.png");
        std::fs::write(&cover, png(50)).unwrap();
        dir.set_modified(time).unwrap();
        assert_eq!(folder_art(folder.path()), Some(cover));
    }

    /// Every song without a cover of its own asks for its folder's. One folder on a share that had stopped answering
    /// kept all of them waiting, on whatever drive they were.
    #[test]
    fn a_folder_that_never_answers_keeps_no_other_waiting() {
        use std::sync::mpsc::channel;
        let [dead, here] = [(); 2].map(|()| tempfile::tempdir().unwrap());
        for folder in [&dead, &here] {
            long_ago(folder.path());
        }
        let ((began, begun), (go, gate)) = (channel(), channel::<()>());
        let gate = Mutex::new(gate);
        std::thread::scope(|s| {
            let stuck = s.spawn(|| {
                folder_art_by(dead.path(), |_| {
                    began.send(()).unwrap();
                    let _ = gate.lock().unwrap().recv();
                    None
                })
            });
            begun.recv().unwrap();
            let (told, answer) = channel();
            let folder = here.path();
            let next = s.spawn(move || {
                let cover = folder.join("cover.jpg");
                told.send(folder_art_by(folder, |_| Some(cover.clone())))
            });
            let answer = answer.recv_timeout(Duration::from_secs(5));
            drop(go); // the share is back, or the test would never end
            assert!(matches!(answer, Ok(Some(_))), "{answer:?}");
            assert_eq!(stuck.join().unwrap(), None);
            next.join().unwrap().unwrap();
        });
    }

    /// Eight songs of an album come up at once, and one look at their folder is enough for them.
    #[cfg(unix)]
    #[test]
    fn songs_of_an_album_share_one_look() {
        let folder = tempfile::tempdir().unwrap();
        long_ago(folder.path());
        let looks = std::sync::atomic::AtomicUsize::new(0);
        let ready = std::sync::Barrier::new(8);
        // Another test can take the one place there is for the last answer.
        for _ in 0..20 {
            looks.store(0, Ordering::SeqCst);
            std::fs::File::open(folder.path())
                .and_then(|f| f.set_modified(SystemTime::now() - Duration::from_secs(999)))
                .unwrap();
            std::thread::scope(|s| {
                for _ in 0..8 {
                    s.spawn(|| {
                        ready.wait();
                        folder_art_by(folder.path(), |_| {
                            looks.fetch_add(1, Ordering::SeqCst);
                            std::thread::sleep(Duration::from_millis(20));
                            None
                        })
                    });
                }
            });
            if looks.load(Ordering::SeqCst) == 1 {
                return;
            }
        }
        panic!("{looks:?} looks for 8 songs");
    }

    /// Its time says when something was added, and only an old one is certain.
    fn long_ago(_folder: &Path) {
        #[cfg(unix)]
        std::fs::File::open(_folder)
            .and_then(|f| f.set_modified(SystemTime::now() - Duration::from_secs(60)))
            .unwrap();
    }

    #[test]
    fn a_folders_time_has_to_settle() {
        let now = SystemTime::now();
        let ago = |s| Some(now - Duration::from_secs(s));
        assert!(settled([ago(60), ago(3)], now) && settled([ago(60), None], now));
        assert!(!settled([ago(1), ago(60)], now) && !settled([ago(60), ago(0)], now));
        assert!(!settled([None, ago(60)], now), "it doesn't say");
        let ahead = Some(now + Duration::from_secs(60));
        assert!(!settled([ahead, ago(60)], now), "a share's clock is ahead");
    }

    #[test]
    fn a_cancelled_look_isnt_the_last_word() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("song.mp3");
        std::fs::write(&path, song("Title", Some(&png(90)))).unwrap();
        let cancel = AtomicBool::new(false);
        let look = |path: &Path| {
            let source = blaze_source::FsSource::new(vec![path.to_path_buf()]);
            of_file(SongFile::new(&source, 0), "MP3", FIT, &cancel)
        };
        assert_eq!(look(&path).unwrap().pixels[0], 90);
        assert_eq!(look(&folder.path().join("gone.mp3")).unwrap().width, 200);
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(look(&path).unwrap_err().is_cancelled());
    }

    #[test]
    fn the_best_cover_and_what_isnt_one() {
        let order = [
            "cover.jpg",
            "Cover.png",
            "FOLDER.JPG",
            "front.webp",
            "album.jpeg",
            "AlbumArt_{9}_Large.jpg",
            "AlbumArtSmall.jpg",
        ];
        let ranks: Vec<_> = order.iter().map(|n| rank(n).unwrap()).collect();
        assert!(ranks.windows(2).all(|w| w[0] < w[1]), "{ranks:?}");
        for not in [
            "back.jpg",
            "cover.txt",
            "cover",
            "discover.jpg",
            "IMG_1000.jpg",
        ] {
            assert_eq!(rank(not), None, "{not}");
        }
        assert!(["CD1", "Disc 2", "disk_03", "DVD-1", "cd 1 (live)"]
            .iter()
            .all(|n| is_disc(n)));
        assert!(!["CDs", "Discography", "Album", "1", "Disco 1"]
            .iter()
            .any(|n| is_disc(n)));
    }

    #[test]
    fn any_title_fits_on_the_card() {
        let long = "word ".repeat(200);
        for title in [
            "Voice memo",
            "",
            "日本語のタイトル",
            "فرقة الاختبار",
            long.as_str(),
        ] {
            let card = card(title, FIT);
            assert_eq!(card.pixels.len(), 200 * 200 * 4);
        }
        assert_eq!(stem("Folder/01. A Song.flac"), "01. A Song");
        assert_eq!(stem("no extension"), "no extension");
    }

    /// The Format row of every song in a folder, to compare with other programs (task #304).
    /// `BLAZE_AUDIO_CORPUS=<folder> cargo test -p blaze-app-core --features ffvideo --lib -- --ignored
    /// --nocapture formats_to_look_at`
    #[test]
    #[cfg(feature = "ffprobe")]
    #[ignore = "prints what to look at"]
    fn formats_to_look_at() {
        let root = std::env::var("BLAZE_AUDIO_CORPUS").expect("BLAZE_AUDIO_CORPUS");
        let mut folders = vec![PathBuf::from(root)];
        while let Some(folder) = folders.pop() {
            for f in std::fs::read_dir(&folder).unwrap().flatten() {
                let path = f.path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                let source = blaze_source::FsSource::new(vec![path.clone()]);
                let song = SongFile::new(&source, 0);
                let Some(container) = crate::audio::container_of(song.name()) else {
                    continue;
                };
                let fit = FitBox {
                    max_width: 8,
                    max_height: 8,
                };
                let cancel = AtomicBool::new(false);
                let found = for_a_look(song, container.name(), fit, &cancel);
                let rows = found.map(|(_, card, _)| card.rows).unwrap_or_default();
                let format = rows.iter().find(|r| r.0 == "Format");
                let format = format.map_or("can't be read", |r| &r.1);
                println!("ROW\t{}\t{format}", path.display());
            }
        }
    }

    /// `BLAZE_AUDIO_CORPUS=<corpus> BLAZE_CARDS=<folder> cargo test -p blaze-app-core --lib
    /// track_picture -- --ignored`
    #[test]
    #[ignore = "writes pictures to look at"]
    fn pictures_to_look_at() {
        let to = std::env::var("BLAZE_CARDS").expect("BLAZE_CARDS");
        let fit = Some(FitBox {
            max_width: 460,
            max_height: 460,
        });
        let save = |name: &str, c: DecodedImage| {
            let img = image::RgbaImage::from_raw(c.width, c.height, c.pixels).unwrap();
            img.save(format!("{to}/{name}.png")).unwrap();
        };
        let titles = [
            "Voice memo",
            "Street Lamps Blur Into a Line (Live at the Test Hall, 2026)",
            "日本語のタイトル — 🎵 ünïcödé",
            "فرقة الاختبار",
        ];
        for (i, title) in titles.iter().enumerate() {
            save(&format!("0 card {i}"), card(title, fit));
        }
        let Ok(corpus) = std::env::var("BLAZE_AUDIO_CORPUS") else {
            return;
        };
        let mut folders: Vec<PathBuf> = ["tags", "folder-art", "broken", "lossy"]
            .map(|f| Path::new(&corpus).join(f))
            .into();
        while let Some(folder) = folders.pop() {
            for f in std::fs::read_dir(&folder).unwrap().flatten() {
                if f.path().is_dir() {
                    folders.push(f.path());
                }
                let name = f.file_name().to_string_lossy().into_owned();
                let audio = ["mp3", "m4a", "flac", "ogg", "opus"];
                if !audio.iter().any(|e| name.ends_with(e)) {
                    continue;
                }
                let start = std::time::Instant::now();
                let cancel = AtomicBool::new(false);
                let source = blaze_source::FsSource::new(vec![f.path()]);
                let one = of_file(SongFile::new(&source, 0), "x", fit, &cancel).unwrap();
                println!("{name}: {:?}", start.elapsed());
                let folder = folder.file_name().unwrap().to_string_lossy();
                save(&format!("{folder} {name}"), one);
            }
        }
    }
    /// How long a song takes to come up, one at a time and with as many workers as the app has:
    /// `BLAZE_AUDIO_CORPUS=<folder> cargo test --release -p blaze-app-core --features ffvideo --lib
    /// -- --ignored corpus_how_soon --nocapture`. A network share is where this matters.
    #[test]
    #[ignore = "needs the audio corpus"]
    fn corpus_how_soon() {
        let root = std::env::var("BLAZE_AUDIO_CORPUS").expect("BLAZE_AUDIO_CORPUS");
        let (mut folders, mut songs) = (vec![PathBuf::from(root)], vec![]);
        while let Some(folder) = folders.pop() {
            for f in std::fs::read_dir(&folder).unwrap().flatten() {
                let (path, name) = (f.path(), f.file_name().to_string_lossy().into_owned());
                let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
                if path.is_dir() {
                    folders.push(path);
                } else if crate::audio::AudioContainer::from_extension(ext).is_some() {
                    songs.push(path);
                }
            }
        }
        songs.sort();
        let source = blaze_source::FsSource::new(songs.clone());
        let fit = Some(FitBox {
            max_width: 2560,
            max_height: 1440,
        });
        for workers in [1, 8] {
            let next = std::sync::atomic::AtomicUsize::new(0);
            let times = std::sync::Mutex::new(vec![]);
            let began = std::time::Instant::now();
            std::thread::scope(|s| {
                for _ in 0..workers {
                    s.spawn(|| loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= songs.len() {
                            return;
                        }
                        let began = std::time::Instant::now();
                        let cancel = AtomicBool::new(false);
                        let _ = on_screen(SongFile::new(&source, i), "x", fit, &cancel);
                        times.lock().unwrap().push((began.elapsed(), i));
                    });
                }
            });
            let all = began.elapsed().as_secs_f64();
            let mut times = times.into_inner().unwrap();
            times.sort();
            let at = |p: usize| times[(times.len() - 1) * p / 100].0;
            println!(
                "{workers} at a time: {:.0} songs/s, p50 {:.1?}, p95 {:.1?}, p99 {:.1?}",
                songs.len() as f64 / all,
                at(50),
                at(95),
                at(99)
            );
            for (t, i) in times.iter().rev().take(4) {
                println!(
                    "    {t:.1?} {}",
                    songs[*i].file_name().unwrap().to_string_lossy()
                );
            }
        }
    }

    /// Its drive goes while it's on screen, and its picture is made again for another size of the window. What was known of it stays (Fabio, 2026-12-30), and what
    /// was made without the file goes as soon as it can be read.
    #[test]
    fn a_song_that_isnt_there_keeps_its_card() {
        use blaze_source::FsSource;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp3");
        let source = FsSource::new(vec![path.clone()]);
        let look = || {
            let never = AtomicBool::new(false);
            on_screen(SongFile::new(&source, 0), "MP3", FIT, &never)
                .unwrap()
                .song
        };
        let renewed = |known: &Option<Arc<_>>, new: &Option<Arc<_>>| {
            let mut card = known.clone();
            blaze_decode::SongCard::renew(&mut card, new);
            card
        };
        std::fs::write(&path, song("Night Drive", None)).unwrap();
        let known = look();
        let card = known.as_ref().unwrap();
        assert_eq!((&*card.title, card.unread), ("Night Drive", false));
        std::fs::remove_file(&path).unwrap();
        let gone = look();
        let card = gone.as_ref().unwrap();
        assert_eq!((&*card.title, card.unread), ("a", true));
        assert!(!card.rows.iter().any(|(what, _)| *what == "Size"));
        assert_eq!(renewed(&known, &gone), known);
        assert_eq!(renewed(&gone, &known), known);
        assert_eq!(renewed(&None, &gone), gone, "better than nothing");
        // A cover comes without a card. It takes the place of one that says nothing, and any other stays as before.
        std::fs::write(&path, song("Night Drive", Some(&png(200)))).unwrap();
        let cover = look();
        assert!(cover.is_none());
        assert_eq!(renewed(&gone, &cover), None);
        assert_eq!(renewed(&known, &cover), known);
    }
}
