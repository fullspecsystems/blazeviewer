//! Several songs in one Ogg file, one after the other: a recording of a radio station, or files
//! joined end to end (audio plan §8.3). FFmpeg stops at the second one when its rate is different,
//! and keeps the first one's headers otherwise.
//!
//! Each song is a stream with a number of its own, so its pages say where it begins. A file whose
//! last page belongs to the first song has only that one, which costs two reads. In others the
//! beginnings are found by halving. Then every song is opened as if it were a file of its own.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::restricted::{self, FileBytes, Purpose};
use crate::audio_input::{AudioFacts, AudioInput};
use crate::chapters::Chapter;

/// One of the songs.
#[derive(Debug, Clone)]
pub(crate) struct Link {
    pub input: AudioInput,
    pub start: Duration,
}

/// The songs, and what the file is as a whole.
#[derive(Debug, Clone)]
pub(crate) struct Links {
    pub all: Vec<Link>,
    pub facts: AudioFacts,
    /// There are more than could be looked at.
    pub cut: bool,
}

/// How long looking for them may take. A radio recording has some hundreds.
const DEADLINE: Duration = Duration::from_secs(4);
const MOST: usize = 2000;
/// For each song's own open.
const OPEN: Purpose = Purpose::Probe {
    bytes: 32 << 20,
    deadline: Duration::from_secs(2),
};
/// The longest page: its header, 255 sizes, and 255 bytes for each.
const PAGE: u64 = 27 + 255 + 255 * 255;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Page {
    at: u64,
    next: u64,
    stream: u32,
    /// The first page of a stream.
    first: bool,
}

struct Pages<'c> {
    file: FileBytes,
    until: Instant,
    cancel: Option<&'c AtomicBool>,
}

impl Pages<'_> {
    fn read(&mut self, at: u64, len: u64) -> io::Result<Vec<u8>> {
        if self.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) || Instant::now() >= self.until {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let mut buf = vec![0; len.min(self.file.len.saturating_sub(at)) as usize];
        let mut got = 0;
        while got < buf.len() {
            match restricted::read_at(&mut self.file, at + got as u64, &mut buf[got..])? {
                0 => break,
                n => got += n,
            }
        }
        buf.truncate(got);
        Ok(buf)
    }

    fn page(&mut self, at: u64) -> io::Result<Option<Page>> {
        let head = self.read(at, 27 + 255)?;
        Ok(parse(&head, at))
    }

    /// The first page that begins in `from..to`. Its mark can be in the sound by chance, so its
    /// checksum has to be right.
    fn find(&mut self, mut from: u64, to: u64) -> io::Result<Option<Page>> {
        while from < to {
            let bytes = self.read(from, PAGE + 27 + 255)?;
            for i in marks(&bytes) {
                let at = from + i as u64;
                if at >= to {
                    return Ok(None);
                }
                let Some(page) = self.page(at)? else {
                    continue;
                };
                let len = page.next - at;
                let whole = match bytes.get(i..i + len as usize) {
                    Some(whole) => whole,
                    None => &self.read(at, len)?,
                };
                if whole.len() as u64 == len && checksum(whole) == whole[22..26] {
                    return Ok(Some(page));
                }
            }
            if bytes.len() < 4 {
                break;
            }
            from += bytes.len() as u64 - 3;
        }
        Ok(None)
    }

    /// The file's last page.
    fn last(&mut self) -> io::Result<Option<Page>> {
        let len = self.file.len;
        let mut page = self.find(len.saturating_sub(2 * PAGE), len)?;
        while let Some(this) = page {
            match self.page(this.next)? {
                Some(next) => page = Some(next),
                None => break,
            }
        }
        Ok(page)
    }

    /// Where each song begins, and whether there are more.
    fn beginnings(&mut self) -> io::Result<(Vec<u64>, bool)> {
        let Some(last) = self.last()? else {
            return Ok((vec![], false));
        };
        let mut all = vec![];
        let mut page = self.find(0, PAGE)?;
        while let Some(start) = page.filter(|p| p.first) {
            all.push(start.at);
            if all.len() == MOST {
                return Ok((all, true));
            }
            // Streams that are played together begin together.
            let (mut streams, mut at) = (vec![start.stream], start.next);
            while let Some(more) = self.page(at)?.filter(|p| p.first && streams.len() < 64) {
                streams.push(more.stream);
                at = more.next;
            }
            if streams.contains(&last.stream) {
                break;
            }
            // Before `at` there are only this song's pages. The first of another is `next` or earlier,
            // and none begins in `to..next.at`.
            let (mut next, mut to) = (last, last.at);
            while to > at + PAGE {
                let middle = at + (to - at) / 2;
                match self.find(middle, to)? {
                    Some(p) if streams.contains(&p.stream) => at = p.next,
                    Some(p) => (next, to) = (p, middle),
                    None => to = middle,
                }
            }
            while let Some(p) = self.page(at)?.filter(|p| p.at < next.at) {
                if !streams.contains(&p.stream) {
                    next = p;
                    break;
                }
                at = p.next;
            }
            page = Some(next);
        }
        Ok((all, false))
    }
}

/// Where "OggS" is.
fn marks(bytes: &[u8]) -> impl Iterator<Item = usize> + '_ {
    let marks = bytes.windows(4).enumerate();
    marks.filter(|(_, w)| *w == b"OggS").map(|(i, _)| i)
}

/// Ogg's own: CRC-32 from the top bit down, with its place in the page taken as zero.
fn checksum(page: &[u8]) -> [u8; 4] {
    const TABLE: [u32; 256] = {
        let (mut table, mut i) = ([0; 256], 0);
        while i < 256 {
            let (mut c, mut bit) = ((i as u32) << 24, 0);
            while bit < 8 {
                c = (c << 1) ^ if c >> 31 == 1 { 0x04C1_1DB7 } else { 0 };
                bit += 1;
            }
            table[i] = c;
            i += 1;
        }
        table
    };
    let sum = page.iter().enumerate().fold(0_u32, |c, (i, &b)| {
        let b = if (22..26).contains(&i) { 0 } else { b };
        (c << 8) ^ TABLE[usize::from((c >> 24) as u8 ^ b)]
    });
    sum.to_le_bytes()
}

fn parse(head: &[u8], at: u64) -> Option<Page> {
    let count = usize::from(*head.get(26)?);
    if !head.starts_with(b"OggS\0") || head[5] > 7 {
        return None;
    }
    let sizes = head.get(27..27 + count)?;
    let content: u64 = sizes.iter().map(|&n| u64::from(n)).sum();
    Some(Page {
        at,
        next: at + 27 + count as u64 + content,
        stream: u32::from_le_bytes(head[14..18].try_into().ok()?),
        first: head[5] & 2 != 0,
    })
}

/// The songs of an Ogg file that has more than one, on one timeline.
pub(crate) fn links(input: &AudioInput, cancel: Option<&AtomicBool>) -> Option<Links> {
    let until = Instant::now() + DEADLINE;
    let file = FileBytes::open(input.from(), u64::MAX, Default::default()).ok()?;
    let len = file.len;
    let mut pages = Pages {
        file,
        until,
        cancel,
    };
    let (starts, mut cut) = pages.beginnings().ok().filter(|(all, _)| all.len() > 1)?;
    let (mut all, mut chapters) = (Vec::<Link>::new(), vec![]);
    let (mut whole, mut at, mut bits) = (None, Duration::ZERO, 0.0);
    for (i, &from) in starts.iter().enumerate() {
        if Instant::now() >= until {
            cut = true;
            break;
        }
        let part = input.part(from, starts.get(i + 1).map_or(len, |&next| next));
        // One that can't be played isn't on the timeline.
        let Ok((facts, _)) = super::audio_facts::of_one(&part, OPEN, cancel) else {
            continue;
        };
        let Some(length) = facts.duration.filter(|d| !d.is_zero()) else {
            continue;
        };
        // Only a file that says nonsense is longer than time goes.
        let Some(next) = at.checked_add(length) else {
            cut = true;
            break;
        };
        chapters.push((at, names(&part, until, cancel)));
        bits += facts.bitrate.unwrap_or_default() as f64 * length.as_secs_f64();
        whole = whole.or(Some(facts));
        all.push(Link {
            input: part,
            start: at,
        });
        at = next;
    }
    let mut facts = whole?;
    facts.bitrate = Some((bits / at.as_secs_f64()) as u64).filter(|&b| b > 0);
    facts.duration = Some(at);
    facts.chapters = titled(chapters);
    Some(Links { all, facts, cut })
}

type Names = (Option<String>, Option<String>);

fn names(part: &AudioInput, until: Instant, cancel: Option<&AtomicBool>) -> Names {
    let Ok(tags) = restricted::tags(part, until, cancel) else {
        return Names::default();
    };
    let of = |field| tags.joined(field);
    (of(blaze_tags::Field::Artist), of(blaze_tags::Field::Title))
}

/// With the artists' names when they aren't all the same.
fn titled(songs: Vec<(Duration, Names)>) -> Vec<Chapter> {
    let several = songs.windows(2).any(|w| w[0].1 .0 != w[1].1 .0);
    let title = |(i, (at, (artist, title))): (usize, (Duration, Names))| {
        let title = title.unwrap_or_else(|| format!("Track {}", i + 1));
        let title = match artist.filter(|_| several) {
            Some(artist) => format!("{artist} - {title}"),
            None => title,
        };
        Chapter::new(at, &title)
    };
    songs.into_iter().enumerate().map(title).collect()
}

/// Brings a song to the rate and channels of the first one, so nothing after the decoder has to
/// change on the way.
pub(crate) struct Converter {
    swr: *mut ffmpeg_next::ffi::SwrContext,
    from: (u32, u16),
    to: (u32, u16),
}

// SAFETY: used through `&mut self` only, and swresample has no ties to a thread.
unsafe impl Send for Converter {}

impl Converter {
    pub fn new(from: (u32, u16), to: (u32, u16)) -> Result<Converter, String> {
        use ffmpeg_next::ffi::*;
        let mut swr = std::ptr::null_mut();
        // SAFETY: the layouts are plain values that outlive the call, which copies them.
        let result = unsafe {
            let mut layouts: [AVChannelLayout; 2] = std::mem::zeroed();
            av_channel_layout_default(&mut layouts[0], to.1.into());
            av_channel_layout_default(&mut layouts[1], from.1.into());
            let float = AVSampleFormat::AV_SAMPLE_FMT_FLT;
            let result = swr_alloc_set_opts2(
                &mut swr,
                &layouts[0],
                float,
                to.0 as i32,
                &layouts[1],
                float,
                from.0 as i32,
                0,
                std::ptr::null_mut(),
            );
            if result < 0 || swr.is_null() {
                result.min(-1)
            } else {
                swr_init(swr)
            }
        };
        let me = Converter { swr, from, to };
        if result < 0 {
            return Err(format!("no way from {from:?} to {to:?}"));
        }
        Ok(me)
    }

    /// How much to put in for `frames` to come out, at most.
    pub fn input_frames(&self, frames: usize) -> usize {
        let n = frames as u64 * u64::from(self.from.0) / u64::from(self.to.0.max(1));
        (n as usize).saturating_sub(64).max(1)
    }

    /// `None`: the end, and what's still in here comes out.
    pub fn run(&mut self, input: Option<&[f32]>) -> Result<Vec<f32>, String> {
        let (from, to) = (usize::from(self.from.1), usize::from(self.to.1));
        let frames = input.map_or(0, |i| i.len() / from.max(1));
        let room = frames as u64 * u64::from(self.to.0) / u64::from(self.from.0.max(1)) + 256;
        let mut out = vec![0.0_f32; room as usize * to];
        let mut to_planes = [out.as_mut_ptr().cast::<u8>()];
        let from_planes = [input.map_or(std::ptr::null(), |i| i.as_ptr().cast::<u8>())];
        let planes = input.map_or(std::ptr::null(), |_| from_planes.as_ptr());
        // SAFETY: both buffers are interleaved, so one plane each, with room for the counts given.
        let n = unsafe {
            ffmpeg_next::ffi::swr_convert(
                self.swr,
                to_planes.as_mut_ptr().cast(),
                room as i32,
                planes.cast(),
                frames as i32,
            )
        };
        let n = usize::try_from(n).map_err(|_| "the sound couldn't be converted".to_string())?;
        out.truncate(n * to);
        Ok(out)
    }
}

impl Drop for Converter {
    fn drop(&mut self) {
        // SAFETY: made in `new`, freed once. A null pointer is fine.
        unsafe { ffmpeg_next::ffi::swr_free(&mut self.swr) }
    }
}

/// For the decoder: the songs, and how it plays them.
pub(crate) struct Chain {
    pub links: Vec<Link>,
    pub now: usize,
    pub rate: u32,
    pub channels: u16,
    pub mask: Option<u64>,
    pub to: Option<Converter>,
    pub max_channels: u16,
    pub done: bool,
    /// One of them stopped early, or there are more than the timeline has.
    pub early: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// A stream: its first page, then `pages` of `size` bytes.
    fn stream(of: u32, pages: usize, size: usize) -> Vec<u8> {
        let page = |flags: u8, size: usize| {
            let mut sizes = vec![255_u8; size / 255];
            sizes.push((size % 255) as u8);
            let mut v = [&b"OggS\0"[..], &[flags], &[0; 8]].concat();
            v.extend(of.to_le_bytes());
            v.extend([0; 8]);
            v.push(sizes.len() as u8);
            v.extend(&sizes);
            // What looks like a page in the sound isn't one.
            v.extend(b"OggS\0\0".iter().chain(&[0x55; 700]).cycle().take(size));
            let sum = checksum(&v);
            v[22..26].copy_from_slice(&sum);
            v
        };
        let mut all = page(2, 30);
        (0..pages).for_each(|_| all.extend(page(0, size)));
        all
    }

    fn beginnings(bytes: &[u8]) -> (Vec<u64>, usize) {
        let input = AudioInput::memory(Arc::new(bytes.to_vec()), "a.ogg");
        let count = Arc::new(restricted::Counter::default());
        let mut pages = Pages {
            file: FileBytes::open(input.from(), u64::MAX, count.clone()).unwrap(),
            until: Instant::now() + Duration::from_secs(20),
            cancel: None,
        };
        let (all, cut) = pages.beginnings().unwrap();
        assert!(!cut);
        (all, count.bytes() as usize)
    }

    #[test]
    fn where_songs_begin() {
        let one = stream(7, 500, 4000);
        let (starts, read) = beginnings(&one);
        assert_eq!(starts, [0]);
        assert!(read < 400_000, "{read} of {} bytes", one.len());
        // Of very different lengths, and one that's only a few pages.
        let songs = [(7, 500), (8, 3), (9, 90), (10, 1), (11, 700), (12, 2)];
        let (mut file, mut starts) = (vec![], vec![]);
        for (of, pages) in songs {
            starts.push(file.len() as u64);
            file.extend(stream(of, pages, 4000));
        }
        let (found, read) = beginnings(&file);
        assert_eq!(found, starts);
        assert!(read < file.len(), "{read} of {} bytes", file.len());
        // Cut off anywhere, it doesn't hang or panic.
        for end in (0..file.len()).step_by(99_991) {
            beginnings(&file[..end]);
        }
    }

    #[test]
    fn streams_played_together_are_one_song() {
        let (a, b) = (stream(1, 40, 3000), stream(2, 40, 3000));
        let first = 27 + 1 + 30;
        let mut file = [&a[..first], &b[..first]].concat();
        let page = 27 + 3000 / 255 + 1 + 3000;
        for (a, b) in a[first..].chunks(page).zip(b[first..].chunks(page)) {
            file.extend([a, b].concat());
        }
        assert_eq!(beginnings(&file).0, [0]);
        // Another stream without a beginning isn't a song.
        let mut file = stream(1, 40, 3000);
        file.extend(&stream(2, 40, 3000)[first..]);
        assert_eq!(beginnings(&file).0, [0]);
    }

    #[test]
    fn titles_say_who_when_its_several() {
        let song = |at, artist: &str, title: Option<&str>| {
            let names = (Some(artist.to_string()), title.map(str::to_string));
            (Duration::from_secs(at), names)
        };
        let titles = |songs| {
            titled(songs)
                .into_iter()
                .map(|c| c.title)
                .collect::<Vec<_>>()
        };
        let same = vec![song(0, "Band", Some("One")), song(9, "Band", None)];
        assert_eq!(titles(same), ["One", "Track 2"]);
        let radio = vec![song(0, "Band", Some("One")), song(9, "Other", Some("Two"))];
        assert_eq!(titles(radio), ["Band - One", "Other - Two"]);
    }

    /// A tone stays a tone, and as long as it was.
    #[test]
    fn another_rate_and_one_channel() {
        let mut to = Converter::new((48_000, 1), (44_100, 2)).unwrap();
        let wave = |i: usize, rate: f32| (i as f32 * 440.0 * std::f32::consts::TAU / rate).sin();
        let input: Vec<f32> = (0..48_000).map(|i| wave(i, 48_000.0)).collect();
        let mut out = vec![];
        for piece in input.chunks(to.input_frames(4800)) {
            let got = to.run(Some(piece)).unwrap();
            assert!(got.len() / 2 <= 4800);
            out.extend(got);
        }
        out.extend(to.run(None).unwrap());
        assert!((out.len() / 2).abs_diff(44_100) < 20, "{}", out.len() / 2);
        let level = out[100 * 2 + 1];
        assert!(out[200..80_000].chunks(2).all(|f| f[0] == f[1]));
        // One channel in both at the level it had, as every player does it.
        let peak = out.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
        assert!(level.abs() <= peak && peak > 0.69 && peak < 1.02, "{peak}");
    }
}
