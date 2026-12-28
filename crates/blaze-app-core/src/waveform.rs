//! How loud a song is over its length (task #179, audio plan §7): collected from the samples while
//! they're decoded, and read back as bars for any width.
//!
//! How long the song is needn't be known: every bin covers the same time, and when there are too
//! many, each two become one.
//!
//! [`Maker`] reads one song at a time on a thread of its own, and [`crate::app_core_impl`]'s half
//! says which. All in RAM.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use blaze_source::ItemSource;

use crate::song_file::SongFile;
use crate::spectrogram::Spectrogram;

pub mod closer;
pub mod paint;
pub mod zoom;
use closer::Closer;

/// Enough for a bar per pixel in a wide window.
const BINS: usize = 4096;
/// Frames in a bin to begin with.
const FINEST: u64 = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Bin {
    peak: f32,
    /// Of the squares of all its samples.
    sum: f64,
}

impl Bin {
    fn and(self, other: Bin) -> Bin {
        Bin {
            peak: self.peak.max(other.peak),
            sum: self.sum + other.sum,
        }
    }
}

/// Part of a song: 0 is silence, and 1 as loud as it gets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub peak: f32,
    /// How loud it sounds: the root mean square.
    pub level: f32,
}

#[derive(Clone, Debug)]
pub struct Waveform {
    channels: usize,
    bins: Vec<Bin>,
    per_bin: u64,
    frames: u64,
    /// For whoever zooms in.
    closer: Option<Closer>,
}

impl Waveform {
    pub fn new(channels: u16) -> Waveform {
        Waveform {
            channels: usize::from(channels.max(1)),
            bins: Vec::with_capacity(BINS),
            per_bin: FINEST,
            frames: 0,
            closer: None,
        }
    }

    /// Fine enough to zoom in, at `rate` frames in a second.
    pub fn in_detail(mut self, rate: u32) -> Waveform {
        self.closer = Some(Closer::new(self.channels, rate));
        self
    }

    pub fn closer(&self) -> Option<&Closer> {
        self.closer.as_ref()
    }

    /// The loudest moment of what there is.
    pub fn highest(&self) -> f32 {
        self.bins.iter().map(|b| b.peak).fold(0.0, f32::max)
    }

    /// How much of the song is in it.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// The samples that come next, all channels of a frame together.
    pub fn add(&mut self, mut samples: &[f32]) {
        while samples.len() >= self.channels {
            let used = self.frames % self.per_bin;
            if used == 0 {
                if self.bins.len() == BINS {
                    self.halve();
                    continue;
                }
                self.bins.push(Bin::default());
            }
            let room = self.per_bin - used;
            let room = self.closer.as_ref().map_or(room, |c| room.min(c.room()));
            let room = usize::try_from(room).unwrap_or(usize::MAX);
            let frames = room.min(samples.len() / self.channels);
            let (now, later) = samples.split_at(frames * self.channels);
            let new = measure(now);
            if let Some(bin) = self.bins.last_mut() {
                *bin = bin.and(new);
            }
            if let Some(closer) = &mut self.closer {
                closer.add(new, frames as u64);
            }
            self.frames += frames as u64;
            samples = later;
        }
    }

    fn halve(&mut self) {
        let two = |b: &[Bin]| b.iter().fold(Bin::default(), |a, &b| a.and(b));
        self.bins = self.bins.chunks(2).map(two).collect();
        self.bins.reserve(BINS - self.bins.len());
        self.per_bin *= 2;
    }

    /// `count` bars for a song of `total` frames. `None` is what hasn't been read yet.
    pub fn bars(&self, count: usize, total: u64) -> Vec<Option<Bar>> {
        let total = u128::from(total.max(self.frames));
        let edge = |i: usize| (i as u128 * total / count.max(1) as u128) as u64;
        let bar = |i: usize| {
            let (from, to) = (edge(i), edge(i + 1).max(edge(i) + 1));
            if from >= self.frames {
                return None;
            }
            let to = to.min(self.frames);
            let (first, last) = (from / self.per_bin, (to - 1) / self.per_bin);
            let bins = &self.bins[first as usize..=last as usize];
            let all = bins.iter().fold(Bin::default(), |a, &b| a.and(b));
            let frames = ((last + 1) * self.per_bin).min(self.frames) - first * self.per_bin;
            let mean = all.sum / (frames * self.channels as u64) as f64;
            Some(Bar {
                peak: all.peak,
                level: mean.sqrt() as f32,
            })
        };
        (0..count).map(bar).collect()
    }
}

/// Reading goes on for this long by itself, and then waits until the song is played.
const LONGEST: Duration = Duration::from_secs(10);
/// From a network, so many times as fast as it plays. The player reads the same file.
#[cfg(feature = "ffprobe")]
const FROM_AFAR: f64 = 20.0;
/// How often a waveform that's being made shows more of itself.
pub const STEP: Duration = Duration::from_millis(50);
/// The waveforms of so many songs are kept.
const KEPT: usize = 32;

/// As much of a song's waveform as there is.
#[derive(Clone, Debug)]
pub struct Wave {
    pub form: Waveform,
    /// Frames in the whole song, as far as is known.
    pub total: u64,
    /// Of them in a second.
    pub rate: u32,
    /// The song's length, once all of it has been read. What a file says about itself can be a guess.
    pub length: Option<Duration>,
    /// Only when it's wanted: it's half as much work again.
    pub spectrogram: Option<Spectrogram>,
}

/// Which song: the deck it's in, and its place there.
pub type Song = (u64, usize);

#[derive(Default)]
struct Shared {
    stop: Arc<AtomicBool>,
    /// The song is being played, so all of it may be read.
    played: AtomicBool,
    waiting: AtomicBool,
    /// The latest, until it's collected.
    news: Mutex<Option<Wave>>,
}

#[cfg(feature = "ffprobe")]
impl Shared {
    /// Wait until the song is played. False when it's gone instead.
    fn wait(&self) -> bool {
        self.waiting.store(true, Ordering::SeqCst);
        let over = |flag: &AtomicBool| flag.load(Ordering::SeqCst);
        while !over(&self.played) && !over(&self.stop) {
            std::thread::park();
        }
        self.waiting.store(false, Ordering::SeqCst);
        !over(&self.stop)
    }
}

struct Job {
    song: Song,
    spectrogram: bool,
    shared: Arc<Shared>,
    thread: JoinHandle<()>,
}

/// Makes one waveform at a time, and keeps the last ones.
pub struct Maker {
    longest: Duration,
    job: Option<Job>,
    /// Told to stop. The next one starts once it has.
    leaving: Option<JoinHandle<()>>,
    /// Newest last. `None` for a song that has none.
    made: VecDeque<(Song, Option<Wave>)>,
    /// One more with everything new.
    news: u64,
}

impl Default for Maker {
    fn default() -> Self {
        Maker {
            longest: LONGEST,
            job: None,
            leaving: None,
            made: VecDeque::new(),
            news: 0,
        }
    }
}

impl Maker {
    pub fn wave(&self, song: Song) -> Option<&Wave> {
        let (_, wave) = self.made.iter().rev().find(|(s, _)| *s == song)?;
        wave.as_ref()
    }

    /// Whether there's nothing more to do for `song`.
    pub fn is_done(&self, song: Song, spectrogram: bool) -> bool {
        let has = |(s, wave): &(Song, Option<Wave>)| {
            let enough = |w: &Wave| !spectrogram || w.spectrogram.is_some();
            *s == song && wave.as_ref().is_none_or(enough)
        };
        self.job.as_ref().is_none_or(|j| j.song != song) && self.made.iter().any(has)
    }

    /// Another number whenever there's something new to draw.
    pub fn news(&self) -> u64 {
        self.news
    }

    /// Whether there's more to come by itself.
    pub fn is_working(&self) -> bool {
        let waits = |j: &Job| j.shared.waiting.load(Ordering::SeqCst);
        self.job.as_ref().is_some_and(|j| !waits(j)) || self.leaving.is_some()
    }

    /// The song is being played: read all of it, however long it is and wherever.
    pub fn played(&self, song: Song) {
        let Some(job) = self.job.as_ref().filter(|j| j.song == song) else {
            return;
        };
        if !job.shared.played.swap(true, Ordering::SeqCst) {
            job.shared.waiting.store(false, Ordering::SeqCst);
            job.thread.thread().unpark();
        }
    }

    /// Stop what's being made, unless it's what's wanted for `song`.
    pub fn leave(&mut self, song: Option<Song>, spectrogram: bool) {
        let other = |j: &mut Job| Some(j.song) != song || spectrogram && !j.spectrogram;
        if let Some(job) = self.job.take_if(other) {
            job.shared.stop.store(true, Ordering::SeqCst);
            job.thread.thread().unpark();
            // Half a waveform isn't worth keeping: coming back starts over.
            self.made.retain(|m| m.0 != job.song);
            self.leaving = Some(job.thread);
        }
    }

    /// Begin, if nothing else is still running.
    pub fn begin(
        &mut self,
        song: Song,
        source: Arc<dyn ItemSource>,
        item: usize,
        spectrogram: bool,
    ) {
        if self.leaving.as_ref().is_some_and(|t| !t.is_finished()) || self.job.is_some() {
            return;
        }
        self.leaving = None;
        let shared = Arc::new(Shared::default());
        let (theirs, longest) = (shared.clone(), self.longest);
        let thread = std::thread::spawn(move || {
            crate::export_worker::lower_thread_priority();
            let file = SongFile::new(source.as_ref(), item);
            read(file, file.is_local(), &theirs, longest, spectrogram);
        });
        self.job = Some(Job {
            song,
            spectrogram,
            shared,
            thread,
        });
    }

    /// Collect what's new. True when there is something to draw.
    pub fn collect(&mut self) -> bool {
        self.leaving.take_if(|t| t.is_finished());
        let Some(job) = &self.job else {
            return false;
        };
        let (song, ended) = (job.song, job.thread.is_finished());
        let news = job
            .shared
            .news
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if news.is_none() && !ended {
            return false;
        }
        if ended {
            self.job = None;
        }
        let changed = news.is_some();
        self.news += u64::from(changed);
        let old = self.made.iter().position(|m| m.0 == song);
        let old = old.and_then(|i| self.made.remove(i)).and_then(|m| m.1);
        self.made.push_back((song, news.or(old)));
        while self.made.len() > KEPT {
            self.made.pop_front();
        }
        changed
    }
}

impl Drop for Maker {
    fn drop(&mut self) {
        self.leave(None, false);
    }
}

/// How a song is read, by what that costs.
#[cfg(feature = "ffprobe")]
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pace {
    AtOnce,
    /// Reading a whole song over the network takes long, and it's somebody's battery. Not for a look.
    OncePlayed,
    /// And no faster than [`FROM_AFAR`], next to the player that reads the same file.
    OncePlayedSlowly,
}

#[cfg(feature = "ffprobe")]
impl Pace {
    fn of(file: &SongFile<'_>, local: bool) -> Pace {
        // A module is small, and its notes have read all of it already.
        if local || file.is_module() {
            Pace::AtOnce
        } else if file.path().is_none() {
            // Out of an archive it comes whole, into memory.
            Pace::OncePlayed
        } else {
            Pace::OncePlayedSlowly
        }
    }
}

#[cfg(not(feature = "ffprobe"))]
fn read(_: SongFile<'_>, _: bool, _: &Shared, _: Duration, _: bool) {}

#[cfg(feature = "ffprobe")]
fn read(file: SongFile<'_>, local: bool, shared: &Shared, longest: Duration, spectrogram: bool) {
    use std::time::Instant;
    let pace = Pace::of(&file, local);
    if pace != Pace::AtOnce && !shared.wait() {
        return;
    }
    let began = Instant::now();
    let song = file.input().ok();
    let song = song.and_then(|i| blaze_decode::SoundDecoder::open_audio(&i, 2).ok());
    let Some(mut song) = song else {
        return;
    };
    song.arm_cancel(shared.stop.clone());
    let length = song.facts().and_then(|f| f.duration).unwrap_or_default();
    let mut wave = Wave {
        form: Waveform::new(song.channels()).in_detail(song.rate()),
        total: (length.as_secs_f64() * f64::from(song.rate())) as u64,
        rate: song.rate(),
        length: None,
        spectrogram: None,
    };
    let maker = || crate::spectrogram::Maker::new(song.rate(), song.channels());
    let mut maker = spectrogram.then(maker).flatten();
    let mut shown = began;
    let show = |wave: &Wave| {
        *shared.news.lock().unwrap_or_else(|e| e.into_inner()) = Some(wave.clone());
    };
    while !shared.stop.load(Ordering::Relaxed) {
        match song.read(8192) {
            Ok(samples) if samples.is_empty() => {
                // Now the length is known for sure.
                wave.total = wave.form.frames();
                let length = wave.total as f64 / f64::from(song.rate().max(1));
                wave.length = (!song.ended_early()).then(|| Duration::from_secs_f64(length));
                if let Some(maker) = &mut maker {
                    maker.finish();
                }
                break;
            }
            Ok(samples) => {
                wave.form.add(&samples);
                if let Some(maker) = &mut maker {
                    maker.add(&samples);
                }
            }
            Err(_) => break,
        }
        let now = Instant::now();
        if now - shown >= STEP {
            shown = now;
            wave.spectrogram = maker.as_ref().map(|m| m.so_far());
            show(&wave);
        }
        if now - began >= longest && !shared.played.load(Ordering::SeqCst) {
            wave.spectrogram = maker.as_ref().map(|m| m.so_far());
            show(&wave);
            if !shared.wait() {
                break;
            }
        }
        if pace == Pace::OncePlayedSlowly {
            let read = wave.form.frames() as f64 / f64::from(song.rate().max(1));
            let due = began + Duration::from_secs_f64(read / FROM_AFAR);
            std::thread::sleep(due.saturating_duration_since(now));
        }
    }
    if wave.form.frames() > 0 {
        wave.spectrogram = maker.as_ref().map(|m| m.so_far());
        show(&wave);
    }
}

/// Whether a file is on a disk of this computer. Asks the system, so only on a worker.
pub(crate) fn is_local(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        let mut info = std::mem::MaybeUninit::<libc::statfs>::uninit();
        // SAFETY: `path` ends in a zero, and `info` is read only when the call has filled it.
        let info = unsafe {
            if libc::statfs(path.as_ptr(), info.as_mut_ptr()) != 0 {
                return false;
            }
            info.assume_init()
        };
        #[cfg(target_os = "macos")]
        return info.f_flags & libc::MNT_LOCAL as u32 != 0;
        // NFS, SMB, CIFS, SMB 2 and FUSE, which sshfs and the desktops' own mounts use.
        #[cfg(not(target_os = "macos"))]
        return ![0x6969, 0x517B, 0xFF53_4D42, 0xFE53_4D42, 0x6573_5546]
            .contains(&(info.f_type as u32));
    }
    // A mapped drive turns into the share it stands for.
    #[cfg(windows)]
    return std::fs::canonicalize(path)
        .is_ok_and(|p| !p.to_string_lossy().starts_with(r"\\?\UNC\"));
}

/// How high each bar's peak and its loudness are drawn, from 0 to 1, or -1 where the song hasn't been
/// read yet. A short click in a quiet recording has to be seen as well as a drum in loud music.
pub fn heights(bars: &[Option<Bar>]) -> Vec<[f32; 2]> {
    let highest = bars.iter().flatten().map(|b| b.peak).fold(0.0, f32::max);
    heights_in(bars, highest)
}

/// The same for a part of a song whose loudest moment is as loud as `highest`.
pub fn heights_in(bars: &[Option<Bar>], highest: f32) -> Vec<[f32; 2]> {
    /// A quiet song uses the height, too, but near silence still looks like it.
    const MOST: f32 = 8.0;
    /// Halfway between straight, which leaves all but the loudest flat, and decibels, which make a
    /// solid block of it.
    const BEND: f32 = 0.55;
    let gain = (1.0 / highest).min(MOST);
    let height = |of: f32| (of * gain).min(1.0).powf(BEND);
    let one = |b: &Option<Bar>| b.map_or([-1.0; 2], |b| [height(b.peak), height(b.level)]);
    bars.iter().map(one).collect()
}

/// Where the waveform goes in the window's content, in points: x, y, width and height. Its place
/// depends on the window only, not on the cover's shape or zoom. `None` in a window that's too small.
/// `tall` is for a spectrogram, which has something to show in every row.
pub fn place(width: f32, height: f32, tall: bool) -> Option<[f32; 4]> {
    /// The info line and the play hint, with their gaps.
    const BELOW: f32 = 126.0;
    const GAP: f32 = 22.0;
    let room = blaze_render::Room::SONG;
    let top = height * (0.5 - room.lift + room.height / 2.0);
    let space = height - BELOW - top;
    let mut h = (space - 12.0).min(64.0);
    if tall {
        h = h.max((space - GAP - 12.0).min(128.0));
    }
    let w = (width - 48.0).min(640.0);
    let gap = GAP.min((space - h) / 2.0);
    (h >= 16.0 && w >= 120.0).then(|| [(width - w) / 2.0, top + gap, w, h])
}

/// A file can hold samples over full scale, and ones that aren't numbers.
fn measure(samples: &[f32]) -> Bin {
    const LANES: usize = 8;
    let (mut peak, mut sum) = ([0f32; LANES], [0f32; LANES]);
    let mut total = 0f64;
    // Short enough that adding up in single precision stays exact enough.
    for part in samples.chunks(LANES * 512) {
        for eight in part.chunks(LANES) {
            for (i, x) in eight.iter().enumerate() {
                let x = if x.is_nan() { 0.0 } else { x.abs().min(1.0) };
                peak[i] = peak[i].max(x);
                sum[i] += x * x;
            }
        }
        total += f64::from(sum.iter().sum::<f32>());
        sum = [0.0; LANES];
    }
    Bin {
        peak: peak.into_iter().fold(0.0, f32::max),
        sum: total,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[cfg(feature = "ffprobe")]
    fn disk(path: &Path) -> Arc<dyn ItemSource> {
        Arc::new(blaze_source::FsSource::new(vec![path.to_path_buf()]))
    }

    /// `frames` of a square wave as loud as `level` says for each frame.
    fn stereo(frames: u64, level: impl Fn(u64) -> f32) -> Vec<f32> {
        (0..frames).flat_map(|f| [level(f), -level(f)]).collect()
    }

    #[test]
    fn bars_show_what_was_loud() {
        // A quarter each: silence, half, full, and a click in silence.
        let n = 1_000_000;
        let song = stereo(n, |f| match f * 4 / n {
            0 => 0.0,
            1 => 0.5,
            2 => 1.0,
            _ => f32::from(f == n - 1),
        });
        // However it arrives, the result is the same.
        for piece in [7, 1024, 100_000, song.len() / 2] {
            let mut w = Waveform::new(2);
            for part in song.chunks(piece * 2) {
                w.add(part);
            }
            assert_eq!(w.frames(), n);
            assert!(w.bins.len() > BINS / 2 && w.bins.len() <= BINS);
            let bars: Vec<Bar> = w.bars(4, n).into_iter().flatten().collect();
            let near = |i: usize, peak: f32, level: f32| {
                let b = bars[i];
                assert!((b.peak - peak).abs() < 1e-6, "{piece} {i} {b:?}");
                assert!((b.level - level).abs() < 0.03, "{piece} {i} {b:?}");
            };
            // A bin at an edge belongs to both sides, so only the middles are exact.
            assert!(bars[0].level < 0.03);
            near(2, 1.0, 1.0);
            near(3, 1.0, 0.0);
            let fine = w.bars(400, n);
            assert_eq!(fine[50].unwrap().peak, 0.0);
            assert_eq!(fine[150].unwrap().peak, 0.5);
            assert_eq!(fine[350].unwrap().peak, 0.0);
            assert_eq!(fine[399].unwrap().peak, 1.0);
        }
    }

    #[test]
    fn what_isnt_read_yet_has_no_bar() {
        let mut w = Waveform::new(2);
        assert_eq!(w.bars(3, 900), [None, None, None]);
        w.add(&stereo(300, |_| 0.25));
        let bar = Some(Bar {
            peak: 0.25,
            level: 0.25,
        });
        assert_eq!(w.bars(3, 900), [bar, None, None]);
        // Longer than it said, or without saying.
        assert_eq!(w.bars(2, 10), [bar, bar]);
        assert_eq!(w.bars(2, 0), [bar, bar]);
        assert!(w.bars(0, 900).is_empty());
        // Fewer frames than bars.
        let mut short = Waveform::new(1);
        short.add(&[1.0, 1.0]);
        assert_eq!(short.bars(8, 2).iter().flatten().count(), 8);
    }

    /// As in the approved mockup, and never over the cover's room or the info line.
    #[test]
    fn its_place() {
        let taller = place(1280.0, 770.0, true).unwrap()[3];
        assert!((65.0..=128.0).contains(&taller), "{taller}");
        let [x, y, w, h] = place(1280.0, 770.0, false).unwrap();
        assert_eq!((x, w, h), (320.0, 640.0, 64.0));
        assert!((y - 504.0).abs() < 1.0, "{y}");
        for height in (200..2000).step_by(10) {
            let height = height as f32;
            let Some([x, y, w, h]) = place(500.0, height, false) else {
                assert!(height < 420.0, "{height}");
                continue;
            };
            assert_eq!((x, w), (24.0, 452.0));
            assert!(y >= height * 0.626 && y + h <= height - 126.0, "{height}");
        }
        assert_eq!(place(100.0, 770.0, false), None);
    }

    #[test]
    fn louder_is_higher() {
        let bar = |peak, level| Some(Bar { peak, level });
        let all: Vec<_> = (0..50).map(|i| bar(1.0, i as f32 / 50.0)).collect();
        let all = heights(&all);
        assert!(all.windows(2).all(|w| w[0][1] < w[1][1]));
        assert_eq!(all[0], [1.0, 0.0]);
        // Quiet music uses the height as well.
        let quiet = heights(&[bar(0.2, 0.05), bar(0.1, 0.02), None]);
        assert!(quiet[0][0] == 1.0 && quiet[0][1] > 0.4, "{quiet:?}");
        assert_eq!(quiet[2], [-1.0, -1.0]);
        // A click in near silence stands out, and the hiss around it stays low.
        let click = heights(&[bar(0.002, 0.0006), bar(0.05, 0.004)]);
        assert!(click[1][0] > 0.55 && click[0][0] < 0.15, "{click:?}");
        assert_eq!(heights(&[bar(0.0, 0.0)]), [[0.0, 0.0]]);
    }

    /// One that's shorter than a pixel, in an hour.
    #[test]
    fn a_click_is_a_column_of_its_own() {
        let mut w = Waveform::new(1);
        let quiet = vec![0.0005; 8000];
        for second in 0..3600 {
            let mut part = quiet.clone();
            if second == 1800 {
                part[4000] = 0.3;
            }
            w.add(&part);
        }
        let columns = heights(&w.bars(1280, w.frames()));
        let high: Vec<_> = (0..1280).filter(|&i| columns[i][0] > 0.5).collect();
        assert_eq!(high, [640]);
    }

    /// 16-bit mono at 8 kHz, as loud as `level` says for each sample.
    #[cfg(feature = "ffprobe")]
    pub(crate) fn wav(path: &Path, samples: u32, level: impl Fn(u32) -> f32) {
        let data = samples * 2;
        let mut all = b"RIFF".to_vec();
        all.extend((data + 36).to_le_bytes());
        all.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1F\0\0\x80\x3E\0\0\x02\0\x10\0data");
        all.extend(data.to_le_bytes());
        all.extend((0..samples).flat_map(|i| ((level(i) * 32_000.0) as i16).to_le_bytes()));
        std::fs::write(path, all).unwrap();
    }

    /// A long one waits once it has had its time, and playing it is the word to go on.
    #[test]
    #[cfg(feature = "ffprobe")]
    fn the_rest_is_read_when_its_played() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        wav(&path, 200_000, |_| 0.5);
        let mut maker = Maker::default();
        maker.longest = Duration::ZERO;
        let until = |maker: &mut Maker, over: &dyn Fn(&Maker) -> bool| {
            for _ in 0..1000 {
                maker.collect();
                if over(maker) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("it never came");
        };
        let song = (1, 0);
        let frames = |m: &Maker| m.wave(song).map_or(0, |w| w.form.frames());
        maker.begin(song, disk(&path), 0, false);
        until(&mut maker, &|m| !m.is_working() && frames(m) > 0);
        let some = frames(&maker);
        assert!(some < 200_000 && !maker.is_done(song, false), "{some}");
        maker.played((1, 7)); // another one
        assert!(!maker.is_working());
        maker.played(song);
        assert!(maker.is_working());
        until(&mut maker, &|m| m.is_done(song, false));
        assert_eq!(frames(&maker), 200_000);

        // And one that waits can be left.
        maker.begin((1, 1), disk(&path), 0, false);
        until(&mut maker, &|m| !m.is_working());
        maker.leave(None, false);
        until(&mut maker, &|m| !m.is_working());
        assert!(maker.wave((1, 1)).is_none());
    }

    /// Only what still comes over the network while it's read is held back (Giz and the owner,
    /// 2026-12-25: a module's waveform took a twentieth of its length on a share).
    #[test]
    #[cfg(feature = "ffprobe")]
    fn a_song_from_afar() {
        let _on = crate::audio::force(true);
        let dir = tempfile::tempdir().unwrap();
        let (song, module) = (dir.path().join("a.wav"), dir.path().join("a.mod"));
        wav(&song, 8_000, |_| 0.5);
        std::fs::write(&module, blaze_modules::greetings()).unwrap();
        let album = crate::app_core_impl::song_archive_tests::album(dir.path());
        let pace = |source: &Arc<dyn ItemSource>, item, local| {
            Pace::of(&SongFile::new(source.as_ref(), item), local)
        };
        let (song, module) = (disk(&song), disk(&module));
        for source in [&song, &module, &album] {
            assert_eq!(pace(source, 0, true), Pace::AtOnce);
        }
        assert_eq!(pace(&song, 0, false), Pace::OncePlayedSlowly);
        // Unpacked, it's in memory, but nobody unpacks it for a look.
        assert_eq!(pace(&album, 1, false), Pace::OncePlayed);
        // Its notes have read all of a module already.
        assert_eq!(pace(&module, 0, false), Pace::AtOnce);

        let shared = Arc::new(Shared::default());
        let theirs = shared.clone();
        let thread = std::thread::spawn(move || {
            let file = SongFile::new(module.as_ref(), 0);
            read(file, false, &theirs, LONGEST, false);
        });
        let waits = || shared.waiting.load(Ordering::SeqCst);
        while !thread.is_finished() && !waits() {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(!waits(), "it needn't be played for that");
        thread.join().unwrap();
        let wave = shared.news.lock().unwrap().take().unwrap();
        assert!(wave.length.is_some() && wave.form.frames() > 0);
    }

    #[test]
    #[cfg(feature = "ffprobe")]
    fn one_song_after_the_other() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.wav"), dir.path().join("b.wav"));
        wav(&a, 80_000, |i| if i < 40_000 { 0.0 } else { 0.8 });
        std::fs::write(&b, b"no song").unwrap();
        let mut maker = Maker::default();
        let finish = |maker: &mut Maker, song| {
            for _ in 0..500 {
                maker.collect();
                if maker.is_done(song, false) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("it never ended");
        };
        maker.begin((1, 0), disk(&a), 0, false);
        assert!(maker.is_working() && !maker.is_done((1, 0), false));
        finish(&mut maker, (1, 0));
        let wave = maker.wave((1, 0)).unwrap();
        assert_eq!((wave.total, wave.form.frames()), (80_000, 80_000));
        let bars: Vec<f32> = wave
            .form
            .bars(4, wave.total)
            .iter()
            .map(|b| b.unwrap().level)
            .collect();
        assert!(bars[0] < 0.01 && bars[3] > 0.7, "{bars:?}");
        assert!(maker.wave((2, 0)).is_none(), "another deck");
        // One that can't be read is done as well, and never tried again.
        maker.begin((1, 1), disk(&b), 0, false);
        finish(&mut maker, (1, 1));
        assert!(maker.wave((1, 1)).is_none());
        // Left before it was finished, it starts over.
        maker.begin((1, 2), disk(&a), 0, false);
        maker.leave(Some((1, 0)), false);
        assert!(!maker.is_done((1, 2), false));
        for _ in 0..500 {
            maker.begin((1, 2), disk(&a), 0, false);
            maker.collect();
            if maker.is_done((1, 2), false) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(maker.wave((1, 2)).is_some() && maker.wave((1, 0)).is_some());
    }

    /// `BLAZE_AUDIO_CORPUS=<folder> cargo test -p blaze-app-core --features ffprobe -- --ignored
    /// how_long_a_file_takes --nocapture`
    #[test]
    #[ignore = "needs the audio corpus"]
    #[cfg(feature = "ffprobe")]
    fn how_long_a_file_takes() {
        let root = std::env::var("BLAZE_AUDIO_CORPUS").expect("BLAZE_AUDIO_CORPUS");
        for name in ["long", "lossless", "lossy"] {
            for file in std::fs::read_dir(Path::new(&root).join(name)).unwrap() {
                let path = file.unwrap().path();
                let mut maker = Maker::default();
                let start = std::time::Instant::now();
                maker.begin((0, 0), disk(&path), 0, false);
                let mut first = None;
                while !maker.is_done((0, 0), false) {
                    if maker.collect() {
                        first.get_or_insert(start.elapsed());
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                let made = maker.wave((0, 0));
                let part = made.map(|w| w.form.frames() as f64 / w.total.max(1) as f64);
                let name = path.file_name().unwrap().to_string_lossy();
                println!(
                    "{name}: first {first:.0?}, all {:.0?}, {part:.2?}",
                    start.elapsed()
                );
            }
        }
    }

    /// For comparing how it could look: `BLAZE_SONGS=<files, with commas> BLAZE_LOOKS=<folder>`, a line of
    /// peaks and one of levels for each number of bars.
    #[test]
    #[ignore = "writes files for a comparison"]
    #[cfg(feature = "ffprobe")]
    fn how_it_could_look() {
        let to = std::env::var("BLAZE_LOOKS").expect("BLAZE_LOOKS");
        for file in std::env::var("BLAZE_SONGS")
            .expect("BLAZE_SONGS")
            .split(',')
        {
            let mut maker = Maker::default();
            maker.begin((0, 0), disk(Path::new(file)), 0, false);
            maker.played((0, 0));
            while !maker.is_done((0, 0), false) {
                maker.collect();
                std::thread::sleep(Duration::from_millis(1));
            }
            let wave = maker.wave((0, 0)).unwrap();
            let mut text = String::new();
            for count in [160, 320, 1280] {
                let bars = wave.form.bars(count, wave.total);
                let bars: Vec<Bar> = bars.into_iter().flatten().collect();
                let row = |of: &dyn Fn(&Bar) -> f32| {
                    let all: Vec<String> = bars.iter().map(|b| of(b).to_string()).collect();
                    all.join(" ") + "\n"
                };
                text += &row(&|b| b.peak);
                text += &row(&|b| b.level);
            }
            let name = Path::new(file).file_stem().unwrap().to_string_lossy();
            std::fs::write(Path::new(&to).join(format!("{name}.txt")), text).unwrap();
        }
    }

    #[test]
    #[ignore = "a measurement"]
    fn an_hour_takes() {
        let second = stereo(44_100, |f| (f % 100) as f32 / 100.0);
        let start = std::time::Instant::now();
        let mut w = Waveform::new(2).in_detail(44_100);
        for _ in 0..3600 {
            for part in second.chunks(2 * 1152) {
                w.add(part);
            }
        }
        println!("an hour: {:?}", start.elapsed());
        let start = std::time::Instant::now();
        std::hint::black_box(w.bars(640, w.frames()));
        println!("bars: {:?}", start.elapsed());
        for across in [3600.0, 60.0] {
            let start = std::time::Instant::now();
            let per_bar = across * 44_100.0 / 1280.0;
            std::hint::black_box(w.closer().unwrap().bars(0, 1280, per_bar));
            println!("{across} s close: {:?}", start.elapsed());
        }
        let start = std::time::Instant::now();
        std::hint::black_box(w.clone());
        println!("a copy: {:?}", start.elapsed());
        for _ in 0..9 * 3600 {
            w.add(&second);
        }
        for across in [36_000.0, 18_000.0, 60.0] {
            let start = std::time::Instant::now();
            let per_bar = across * 44_100.0 / 1280.0;
            std::hint::black_box(w.closer().unwrap().bars(0, 3840, per_bar));
            println!("ten hours, {across} s close: {:?}", start.elapsed());
        }
    }

    #[test]
    fn broken_samples_are_harmless() {
        let mut w = Waveform::new(1);
        w.add(&[f32::NAN, f32::INFINITY, -7.0, 0.5]);
        let bar = w.bars(1, 4)[0].unwrap();
        assert_eq!(bar.peak, 1.0);
        assert!((bar.level - 0.75).abs() < 1e-6);
        // Half a frame at the end is left out.
        let mut w = Waveform::new(2);
        w.add(&[0.5, 0.5, 0.5]);
        assert_eq!(w.frames(), 1);
    }
}
