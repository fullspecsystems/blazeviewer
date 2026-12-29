//! What a file has for the fields of a pattern (task #369): a song's tags, and when, where and with what a photo was taken. On workers, from as
//! little of the file as it takes, and never from one that's only in the cloud. Nothing of it is kept on disk.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Duration;

use blaze_tags::{Field, ReadAt, Tags};

use crate::metered::{Budget, MeteredFile};
use crate::rename_many::{File, Unread, KNOWN};
use crate::video::{classify_library_file, LibraryItemKind};

type Has = HashMap<&'static str, String>;

/// How far somebody has to look into the files. All that's found on the way is told, so that another field needs no other look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    /// When it was changed last, which the folder knows.
    pub changed: bool,
    pub inside: bool,
    /// How long a song is and the like, which only the decoder knows.
    pub sound: bool,
}

const OF_THE_SOUND: [&str; 3] = ["format", "bitrate", "length"];

impl Wanted {
    pub fn of(fields: &[String]) -> Wanted {
        let sound = |id: &String| OF_THE_SOUND.contains(&id.as_str());
        let changed = |id: &String| id == "date modified";
        Wanted {
            changed: fields.iter().any(changed),
            inside: fields
                .iter()
                .any(|id| !sound(id) && !changed(id) && !KNOWN.contains(&id.as_str())),
            sound: fields.iter().any(sound),
        }
    }

    /// Whether what was read for `self` is enough for `other`.
    pub fn covers(&self, other: Wanted) -> bool {
        self.and(other) == *self
    }

    pub fn and(self, other: Wanted) -> Wanted {
        Wanted {
            changed: self.changed || other.changed,
            inside: self.inside || other.inside,
            sound: self.sound || other.sound,
        }
    }
}

/// A share may be slow, and somebody waits for a whole folder. Still, one file never holds up the others for long.
const BUDGET: Budget = Budget {
    bytes: 32 << 20,
    seeks: 32,
    deadline: Duration::from_secs(20),
};

/// Look into one file. `offset`: what the clock here is ahead of UTC at some time, in seconds.
pub fn read(path: &Path, wanted: Wanted, offset: &dyn Fn(i64) -> i64, stop: &AtomicBool) -> File {
    let text =
        |part: Option<&std::ffi::OsStr>| part.unwrap_or_default().to_string_lossy().into_owned();
    let folder = path.parent().unwrap_or(Path::new(""));
    let mut file = File {
        folder: folder.to_string_lossy().into_owned(),
        name: blaze_pattern::composed(&text(path.file_name())),
        ..File::default()
    };
    let has = &mut file.has;
    put(has, "folder", text(folder.file_name()));
    put(has, "ending", text(path.extension()));
    let about = std::fs::metadata(path);
    let changed = about.as_ref().ok().and_then(|a| a.modified().ok());
    if let Some(at) = changed.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()) {
        let at = at.as_secs() as i64;
        let stamp = crate::dates::stamp(at + offset(at));
        put(
            has,
            "date modified",
            stamp.split(' ').next().unwrap_or_default().into(),
        );
    }
    file.is_folder = about.as_ref().is_ok_and(|a| a.is_dir());
    if !wanted.inside && !wanted.sound {
        return file;
    }
    let looked = match about {
        Ok(_) if file.is_folder => Ok(()),
        Ok(about) if crate::browse_counts::in_the_cloud(&about) => {
            file.unread = Some(Unread::Cloud);
            return file;
        }
        Ok(_) => look_into(path, wanted, offset, has, stop),
        Err(e) => Err(e),
    };
    if looked.is_err() {
        file.unread = Some(Unread::Failed);
    }
    file
}

/// Only what's really there. An empty tag is none.
fn put(has: &mut Has, id: &'static str, text: String) {
    // More than any name has room for. Somebody could put a whole book into a title.
    const MOST: usize = 2000;
    let text = match text.char_indices().nth(MOST) {
        Some((end, _)) => &text[..end],
        None => &text,
    };
    let text = blaze_pattern::composed(crate::mojibake::repair(text).trim());
    if !text.is_empty() {
        has.insert(id, text);
    }
}

fn look_into(
    path: &Path,
    wanted: Wanted,
    offset: &dyn Fn(i64) -> i64,
    has: &mut Has,
    stop: &AtomicBool,
) -> io::Result<()> {
    let kind = classify_library_file(path);
    let open = || MeteredFile::open(path, BUDGET, Some(stop));
    match kind {
        Some(LibraryItemKind::Image) if wanted.inside => {
            let ext = path.extension().unwrap_or_default().to_string_lossy();
            photo(&mut open()?, &ext, has)?;
        }
        Some(LibraryItemKind::Audio(_) | LibraryItemKind::Video(_)) => {
            if wanted.inside {
                let tags = blaze_tags::tags(&mut open()?);
                // What stopped it may have left out just what somebody asks for.
                if tags.stopped.is_some() && stop.load(Ordering::Relaxed) {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                song(&tags, has);
                if let Some(LibraryItemKind::Video(_)) = kind {
                    film(&blaze_tags::shot(&mut open()?), offset, has);
                }
            }
            if let (true, Some(LibraryItemKind::Audio(container))) = (wanted.sound, kind) {
                sound(path, container.name(), has, stop);
            }
        }
        _ => {}
    }
    Ok(())
}

/// "3/12" is the third of twelve.
fn of_all(text: &str) -> (String, String) {
    let (one, all) = text.split_once('/').unwrap_or((text, ""));
    let number = |t: &str| {
        let t = t.trim();
        match t.parse::<u32>() {
            Ok(0) => String::new(),
            Ok(n) => n.to_string(),
            // "A1" on a record.
            Err(_) => t.into(),
        }
    };
    (number(one), number(all))
}

fn song(tags: &Tags, has: &mut Has) {
    for (id, field) in [
        ("title", Field::Title),
        ("artist", Field::Artist),
        ("album artist", Field::AlbumArtist),
        ("album", Field::Album),
        ("genre", Field::Genre),
        ("composer", Field::Composer),
    ] {
        put(has, id, tags.joined(field).unwrap_or_default());
    }
    for (one, all, field) in [
        ("track", "tracks", Field::Track),
        ("disc", "discs", Field::Disc),
    ] {
        let (n, of) = of_all(tags.get(field).next().unwrap_or_default());
        put(has, one, n);
        put(has, all, of);
    }
    // "2009", "2009-04-01" or "2009-04-01T00:00:00Z".
    let date = tags.get(Field::Date).next().unwrap_or_default();
    let year: String = date.chars().take_while(char::is_ascii_digit).collect();
    if year.len() == 4 && year != "0000" {
        put(has, "year", year);
    }
}

#[cfg(feature = "ffprobe")]
fn sound(path: &Path, container: &str, has: &mut Has, stop: &AtomicBool) {
    let input = blaze_decode::AudioInput::file(path);
    let Ok(facts) = blaze_decode::audio_facts(&input, Some(stop)) else {
        return;
    };
    // "WAV" or "AIFF" says more.
    let format = if facts.format == "PCM" {
        container
    } else {
        &facts.format
    };
    put(has, "format", format.into());
    let kilobits = facts.bitrate.map(|b| ((b + 500) / 1000).to_string());
    put(has, "bitrate", kilobits.unwrap_or_default());
    let length = facts.duration.map(crate::video::format_video_duration);
    put(has, "length", length.unwrap_or_default().replace(':', "."));
}

#[cfg(not(feature = "ffprobe"))]
fn sound(_: &Path, container: &str, has: &mut Has, _: &AtomicBool) {
    put(has, "format", container.into());
}

/// How much of a photo to read, one after the other, until it has said it.
const STEPS: [usize; 3] = [256 << 10, 2 << 20, BUDGET.bytes as usize];

fn photo(file: &mut dyn ReadAt, ext: &str, has: &mut Has) -> io::Result<()> {
    let size = file.len();
    let mut bytes = Vec::new();
    for step in STEPS {
        read_up_to(file, step, &mut bytes)?;
        // The readers of others may trip over a broken file, as with every decoder.
        let blobs = &crate::engine::EXIF_BLOBS;
        let read = || blaze_decode::read_exif_facts(&bytes, blobs, crate::engine::EXIF_BLOB_LEN).0;
        let exif = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)).unwrap_or_default();
        let said = match bytes.starts_with(b"\xff\xd8") {
            // A JPEG has all of it before the picture begins.
            true => !exif.is_empty() || blaze_decode::jpeg_sof_dims(&bytes).is_some(),
            // Where the date is, there's the rest as well.
            false => taken(&exif).is_some(),
        };
        if said || bytes.len() as u64 >= size || step == STEPS[2] {
            let dims = || blaze_decode::preview::shown_size(ext, &bytes);
            let dims = std::panic::catch_unwind(std::panic::AssertUnwindSafe(dims))
                .ok()
                .flatten();
            shot(&exif, dims, has);
            break;
        }
    }
    Ok(())
}

fn read_up_to(file: &mut dyn ReadAt, most: usize, bytes: &mut Vec<u8>) -> io::Result<()> {
    let most = most.min(usize::try_from(file.len()).unwrap_or(usize::MAX));
    while bytes.len() < most {
        let at = bytes.len();
        bytes.resize(most.min(at + (1 << 20)), 0);
        let n = match file.read_at(at as u64, &mut bytes[at..]) {
            Err(e)
                if e.kind() == io::ErrorKind::Interrupted
                    && crate::metered::Stop::of(&e).is_none() =>
            {
                0
            }
            n => n?,
        };
        bytes.truncate(at + n);
        if n == 0 {
            break;
        }
    }
    Ok(())
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// Year, month, day, hour, minute and second.
type When = (i32, u32, u32, u32, u32, u32);

/// When it was taken, by the clock of the camera, and what the camera wrote for it.
fn taken(exif: &[(String, String)]) -> Option<(When, &str)> {
    let field = |tag| crate::prompt::field(exif, tag);
    let raw = field("DateTimeOriginal").or_else(|| field("DateTimeDigitized"))?;
    let when = crate::prompt::parse_exif_datetime(raw)?;
    // The clock was never set.
    (!crate::prompt::is_junk_datetime(when, None)).then_some((when, raw))
}

fn shot(exif: &[(String, String)], dims: Option<(u32, u32)>, has: &mut Has) {
    fn text<'a>(exif: &'a [(String, String)], tag: &str) -> &'a str {
        crate::prompt::field(exif, tag).unwrap_or_default()
    }
    let field = |tag| text(exif, tag);
    if let Some((when, raw)) = taken(exif) {
        taken_at(when, raw.contains([' ', 'T']), has);
    }
    taken_in(crate::prompt::coordinates(exif), has);
    taken_with(field("Make"), field("Model"), has);
    put(has, "lens", field("LensModel").into());
    put(has, "iso", field("PhotographicSensitivity").into());
    // A name can't have a slash.
    put(has, "aperture", field("FNumber").replace("f/", "f"));
    put(has, "exposure", field("ExposureTime").replace('/', "-"));
    put(has, "focal length", field("FocalLength").into());
    let said = |tag| {
        text(exif, tag)
            .split(' ')
            .next()
            .and_then(|n| n.parse::<u32>().ok())
    };
    let exif_size = || said("PixelXDimension").zip(said("PixelYDimension"));
    if let Some((w, h)) = dims.or_else(exif_size) {
        put(has, "width", w.to_string());
        put(has, "height", h.to_string());
    }
}

fn taken_at((y, mo, d, h, mi, s): When, with_time: bool, has: &mut Has) {
    put(has, "date", format!("{y:04}-{mo:02}-{d:02}"));
    put(has, "month", format!("{mo:02}"));
    put(has, "month name", MONTHS[mo as usize - 1].into());
    put(has, "day", format!("{d:02}"));
    // A film that somebody sells says itself which year it's from.
    if !has.contains_key("year") {
        put(has, "year", format!("{y:04}"));
    }
    if with_time {
        put(has, "time", format!("{h:02}.{mi:02}.{s:02}"));
    }
}

fn taken_in(place: Option<(f64, f64)>, has: &mut Has) {
    let place = place.and_then(|(lat, lon)| crate::places::load().town(lat, lon));
    if let Some((town, country)) = place {
        put(has, "city", town.unwrap_or_default().into());
        put(has, "country", country.into());
    }
}

fn taken_with(make: &str, model: &str, has: &mut Has) {
    let camera = if model.trim().is_empty() { make } else { model };
    put(has, "camera", camera.into());
}

fn film(shot: &blaze_tags::Shot, offset: &dyn Fn(i64) -> i64, has: &mut Has) {
    // "2026-06-14T18:40:11+0200" is by the clock of that place, and the index goes by Greenwich.
    let said = shot.taken.as_deref();
    let said = said.map(|t| (t.get(..19).unwrap_or(t), t.len() >= 19));
    let said = said.and_then(|(t, time)| Some((crate::prompt::parse_exif_datetime(t)?, time)));
    let made = || {
        let at = shot.made?;
        let stamp = crate::dates::stamp(at + offset(at));
        let (y, mo, d, h, mi, _) = crate::prompt::parse_exif_datetime(&stamp)?;
        Some(((y, mo, d, h, mi, at.rem_euclid(60) as u32), true))
    };
    if let Some((when, time)) = said.or_else(made) {
        if !crate::prompt::is_junk_datetime(when, None) {
            taken_at(when, time, has);
        }
    }
    taken_in(shot.place, has);
    let text = |t: &Option<String>| t.clone().unwrap_or_default();
    taken_with(&text(&shot.make), &text(&shot.model), has);
}

/// How many files are read at the same time. A share answers several questions at once faster, and a disk doesn't mind.
const THREADS: usize = 4;

/// Many files being read, the first ones first. Dropping it calls it off.
pub struct Reading {
    stop: Arc<AtomicBool>,
    found: Receiver<(usize, File)>,
    pub wanted: Wanted,
    left: usize,
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Reading {
    /// `wake` is called when there's something to [`Reading::take`].
    pub fn start(
        files: Vec<PathBuf>,
        wanted: Wanted,
        offset: Arc<dyn Fn(i64) -> i64 + Send + Sync>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> io::Result<Reading> {
        let (tell, found) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let reading = Reading {
            stop: stop.clone(),
            found,
            wanted,
            left: files.len(),
        };
        let (files, next) = (Arc::new(files), Arc::new(AtomicUsize::new(0)));
        for n in 0..THREADS.min(files.len()) {
            let (files, next, stop) = (files.clone(), next.clone(), stop.clone());
            let (offset, wake, tell) = (offset.clone(), wake.clone(), tell.clone());
            let work = move || {
                while let Some((n, path)) = Some(next.fetch_add(1, Ordering::Relaxed))
                    .and_then(|n| Some((n, files.get(n)?)))
                {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    let file = read(path, wanted, &*offset, &stop);
                    if stop.load(Ordering::Relaxed) || tell.send((n, file)).is_err() {
                        return;
                    }
                    wake();
                }
            };
            let started = std::thread::Builder::new()
                .name(format!("rename-{n}"))
                .spawn(work);
            // With one of them it only takes longer.
            if n == 0 {
                started?;
            }
        }
        Ok(reading)
    }

    /// What has been read since the last time: which file, and what it has.
    pub fn take(&mut self) -> Vec<(usize, File)> {
        let new: Vec<_> = self.found.try_iter().collect();
        self.left -= new.len();
        new
    }

    /// How many are still to come.
    pub fn left(&self) -> usize {
        self.left
    }
}

#[cfg(test)]
#[path = "rename_fields_tests.rs"]
mod tests;
