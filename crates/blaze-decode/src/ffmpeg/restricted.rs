//! The **restricted input** for audio items (task #179, audio plan §5.4).
//!
//! Everything FFmpeg reads of a track comes through here, mandatory on every constructor and
//! every retry, failing closed:
//! - always our own AVIO context over a counted reader, never a filename (`io.rs`
//!   `open_restricted_raw`), including when read-ahead is off;
//! - `io_open` refuses every secondary open, and a demuxer flagged `AVFMT_NOFILE` is refused;
//! - the demuxer is decided before any header is parsed: FFmpeg's probe over a bounded prefix,
//!   accepted only if the result is on the audio allowlist and agrees with what
//!   `blaze_tags::view` says the content is (the masking was worked out for that structure);
//!   a misnamed file plays by its content. Anything else is a policy refusal, reported apart
//!   from "unsupported codec";
//! - **metadata masking**: `blaze_tags::view` walks the file's tags first, and FFmpeg sees a
//!   structure too large for it as something it skips, at the same length, so no offset moves.
//!   A file whose structure contradicts itself is refused, never handed on.

use std::ffi::CString;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ffmpeg_next::ffi;

use super::io::{CustomIo, FfInput};
use super::readahead::{self, ByteSource, Ring};
use crate::audio_input::{AudioInput, From};

/// What the open is for, which decides how it reads (plan §5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Playing: streamed through the read-ahead ring, no byte limit. Every blocking read runs
    /// under the session's per-operation deadline and cancel flag.
    Playback,
    /// Identification, Details: direct reads, no read-ahead, at most `bytes`, and everything
    /// (the tag walk, the open, the stream probe) within `deadline`.
    Probe { bytes: u64, deadline: Duration },
}

/// Why a restricted open has no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestrictedError {
    /// The file isn't something the restricted input opens: not on the audio allowlist, its
    /// structure contradicts itself so its tags can't be hidden, or over a limit. A policy
    /// refusal, not "unsupported codec".
    Refused(String),
    /// The reader stopped: cancelled, out of time or out of budget. Says nothing about the file.
    Stopped(String),
    /// FFmpeg couldn't open or probe what it was shown, or the file couldn't be read.
    Unreadable(String),
}

impl std::fmt::Display for RestrictedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RestrictedError::Refused(m)
            | RestrictedError::Stopped(m)
            | RestrictedError::Unreadable(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for RestrictedError {}

/// The demuxers the restricted input opens (first name of `AVInputFormat::name`), with what
/// `blaze_tags` must have found the content to be: it knows what to hide in each.
const ALLOWED: &[(&str, blaze_tags::Format)] = {
    use blaze_tags::Format::*;
    &[
        ("mp3", Raw),
        ("aac", Raw),
        ("ac3", Raw),
        ("eac3", Raw),
        ("dts", Raw),
        ("dtshd", Raw),
        ("truehd", Raw),
        ("mlp", Raw),
        ("ape", Raw),
        ("mpc", Raw),
        ("mpc8", Raw),
        ("wv", Raw),
        ("tta", Raw),
        ("tak", Raw),
        ("shn", Raw),
        ("amr", Raw),
        ("amrnb", Raw),
        ("amrwb", Raw),
        ("gsm", Raw),
        ("au", Raw),
        ("voc", Raw),
        // RealAudio, alone or in a RealMedia file (task #456). It has four short texts about itself and no pictures.
        ("rm", Raw),
        // Flash holding only sound. Its one text is a list of numbers about the film.
        ("flv", Raw),
        ("w64", Raw),
        ("flac", Flac),
        ("ogg", Ogg),
        ("wav", Wav),
        ("aiff", Aiff),
        ("mov", Mp4),
        ("matroska", Matroska),
        ("asf", Asf),
        ("dsf", Dsf),
        ("iff", Dff),
        ("caf", Caf),
        ("avi", Avi),
    ]
};

/// How much of the file FFmpeg's format probe sees.
const PROBE_PREFIX: usize = 64 * 1024;
/// The tag walk before a playback open: time it may take, and bytes it may read. It hops from
/// structure to structure, so this is far above what a real file costs.
const WALK_DEADLINE: Duration = Duration::from_secs(2);
const WALK_BYTES: u64 = 32 << 20;

/// What was opened, beside the input.
pub struct Opened<'a> {
    pub input: FfInput<'a>,
    /// The demuxer, as FFmpeg names it.
    pub format: &'static str,
    /// What the file is, by its content.
    pub content: blaze_tags::Format,
    /// Bytes read off the disk so far (the walk, the probe and the open; playback adds to it).
    pub read: Arc<Counter>,
    /// For Ogg content, what the page guard decided (`ogg_guard`): playback that stops early
    /// because a run went over the limit reports it here.
    pub ogg: Option<Arc<super::ogg_guard::OggStatus>>,
}

impl std::fmt::Debug for Opened<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Opened")
            .field("format", &self.format)
            .field("content", &self.content)
            .field("read", &self.read.bytes())
            .finish()
    }
}

/// Bytes read off the disk and, for tests, the ranges.
#[derive(Debug, Default)]
pub struct Counter {
    bytes: std::sync::atomic::AtomicU64,
    ranges: Option<Mutex<Vec<Range<u64>>>>,
}

impl Counter {
    #[cfg(test)]
    fn logging() -> Counter {
        Counter {
            ranges: Some(Mutex::new(Vec::new())),
            ..Counter::default()
        }
    }

    pub fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }

    /// Every range read, when the counter was made to log them.
    pub fn ranges(&self) -> Vec<Range<u64>> {
        self.ranges
            .as_ref()
            .map(|r| r.lock().map(|r| r.clone()).unwrap_or_default())
            .unwrap_or_default()
    }

    fn add(&self, at: u64, n: usize) {
        self.bytes.fetch_add(n as u64, Ordering::Relaxed);
        if let Some(r) = &self.ranges {
            if let Ok(mut r) = r.lock() {
                r.push(at..at + n as u64);
            }
        }
    }
}

/// The file on disk, or a part of it, counted, with an optional byte limit.
pub(crate) struct FileBytes {
    file: Bytes,
    /// Where the part begins.
    base: u64,
    pub(crate) len: u64,
    limit: u64,
    count: Arc<Counter>,
}

enum Bytes {
    Disk(std::fs::File),
    Memory(Arc<Vec<u8>>),
}

impl FileBytes {
    pub(crate) fn open(
        (from, part): (&From, Option<(u64, u64)>),
        limit: u64,
        count: Arc<Counter>,
    ) -> std::io::Result<FileBytes> {
        let (file, len) = match from {
            From::Disk(path) => {
                let file = std::fs::File::open(path)?;
                let len = file.metadata()?.len();
                (Bytes::Disk(file), len)
            }
            From::Memory(bytes, _) => (Bytes::Memory(bytes.clone()), bytes.len() as u64),
        };
        let (base, end) = part.unwrap_or((0, len));
        Ok(FileBytes {
            file,
            base,
            len: end.min(len).saturating_sub(base),
            limit,
            count,
        })
    }
}

impl ByteSource for FileBytes {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let left = self.limit.saturating_sub(self.count.bytes());
        if left == 0 && !buf.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::QuotaExceeded,
                "read more than its budget",
            ));
        }
        let rest = self.len.saturating_sub(at);
        let want = (buf.len() as u64).min(left).min(rest) as usize;
        let at = at + self.base;
        let n = match &self.file {
            Bytes::Disk(file) => positioned_read(file, &mut buf[..want], at)?,
            Bytes::Memory(all) => {
                let from = usize::try_from(at).ok().and_then(|at| all.get(at..));
                let from = from.unwrap_or_default();
                let n = from.len().min(want);
                buf[..n].copy_from_slice(&from[..n]);
                n
            }
        };
        self.count.add(at, n);
        Ok(n)
    }
}

pub(crate) fn read_at(file: &mut FileBytes, at: u64, buf: &mut [u8]) -> std::io::Result<usize> {
    file.read_at(at, buf)
}

/// What a part of a file says about itself.
pub(crate) fn tags(
    input: &AudioInput,
    until: Instant,
    cancel: Option<&AtomicBool>,
) -> std::io::Result<blaze_tags::Tags> {
    let mut src = FileBytes::open(input.from(), WALK_BYTES, Default::default())?;
    Ok(blaze_tags::tags(&mut Walk {
        src: &mut src,
        until,
        cancel,
    }))
}

#[cfg(windows)]
fn positioned_read(file: &std::fs::File, buf: &mut [u8], at: u64) -> std::io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buf, at)
}

#[cfg(unix)]
fn positioned_read(file: &std::fs::File, buf: &mut [u8], at: u64) -> std::io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buf, at)
}

/// The file as FFmpeg may see it: cut at `view.len`, with the view's patches applied to every
/// byte read.
struct Viewed {
    src: FileBytes,
    view: blaze_tags::View,
}

impl ByteSource for Viewed {
    fn len(&self) -> u64 {
        self.view.len
    }

    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        if at >= self.view.len {
            return Ok(0);
        }
        let want = (buf.len() as u64).min(self.view.len - at) as usize;
        let n = self.src.read_at(at, &mut buf[..want])?;
        self.view.apply(at, &mut buf[..n]);
        Ok(n)
    }
}

/// The tag walk's reader: the file, a deadline and the cancel flag.
struct Walk<'s, 'c> {
    src: &'s mut FileBytes,
    until: Instant,
    cancel: Option<&'c AtomicBool>,
}

impl blaze_tags::ReadAt for Walk<'_, '_> {
    fn len(&self) -> u64 {
        self.src.len
    }

    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "cancelled",
            ));
        }
        if Instant::now() >= self.until {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "took too long",
            ));
        }
        if at >= self.src.len {
            return Ok(0);
        }
        self.src.read_at(at, buf)
    }
}

fn stopped_or_unreadable(e: &std::io::Error) -> RestrictedError {
    match e.kind() {
        std::io::ErrorKind::Interrupted
        | std::io::ErrorKind::TimedOut
        | std::io::ErrorKind::QuotaExceeded => RestrictedError::Stopped(e.to_string()),
        _ => RestrictedError::Unreadable(e.to_string()),
    }
}

/// Where the content starts after any ID3v2 tags at the front (their own size fields; the view
/// may have changed their version byte, never their size).
fn after_leading_id3(src: &mut Viewed) -> std::io::Result<u64> {
    let mut at = 0u64;
    for _ in 0..16 {
        let mut head = [0u8; 10];
        if src.src.read_at(at, &mut head)? < 10 || &head[..3] != b"ID3" {
            break;
        }
        let size = head[6..10]
            .iter()
            .try_fold(0u64, |n, &b| (b < 0x80).then_some(n << 7 | u64::from(b)));
        let Some(size) = size else { break };
        let footer = if head[5] & 0x10 != 0 { 10 } else { 0 };
        at = at.saturating_add(10 + size + footer);
    }
    Ok(at)
}

/// FFmpeg's probe over a prefix from `start`, with `hint` (the file name) for its extension
/// scoring. `None` if nothing matched.
fn probe(
    src: &mut Viewed,
    start: u64,
    hint: &str,
) -> std::io::Result<Option<*const ffi::AVInputFormat>> {
    let mut buf = vec![0u8; PROBE_PREFIX + ffi::AVPROBE_PADDING_SIZE as usize];
    let mut got = 0;
    while got < PROBE_PREFIX {
        let n = src.read_at(start + got as u64, &mut buf[got..PROBE_PREFIX])?;
        if n == 0 {
            break;
        }
        got += n;
    }
    let name = CString::new(hint.replace('\0', "")).unwrap_or_default();
    let pd = ffi::AVProbeData {
        filename: name.as_ptr(),
        buf: buf.as_mut_ptr(),
        buf_size: got as std::ffi::c_int,
        mime_type: std::ptr::null(),
    };
    let mut score = 0;
    let fmt = unsafe { ffi::av_probe_input_format3(&pd, 1, &mut score) };
    Ok((!fmt.is_null()).then_some(fmt))
}

/// The demuxer's first name, if it is on the allowlist for this content.
fn allowed(fmt: *const ffi::AVInputFormat, content: blaze_tags::Format) -> Option<&'static str> {
    let names = unsafe { std::ffi::CStr::from_ptr((*fmt).name) }
        .to_str()
        .ok()?;
    let first = names.split(',').next()?;
    ALLOWED
        .iter()
        .find(|(name, needs)| *name == first && *needs == content)
        .map(|(name, _)| *name)
}

/// Open `input` on the restricted input. Nothing about the file reaches FFmpeg until the tag
/// walk has said what to hide and the demuxer has been chosen.
pub fn open_restricted<'a>(
    input: &AudioInput,
    purpose: Purpose,
    cancel: Option<&'a AtomicBool>,
) -> Result<Opened<'a>, RestrictedError> {
    open_counted(input, purpose, cancel, Arc::new(Counter::default()))
}

/// [`open_restricted`] with every range read logged in [`Opened::read`].
#[cfg(test)]
pub(crate) fn open_logged<'a>(
    input: &AudioInput,
    purpose: Purpose,
    cancel: Option<&'a AtomicBool>,
) -> Result<Opened<'a>, RestrictedError> {
    open_counted(input, purpose, cancel, Arc::new(Counter::logging()))
}

fn open_counted<'a>(
    input: &AudioInput,
    purpose: Purpose,
    cancel: Option<&'a AtomicBool>,
    count: Arc<Counter>,
) -> Result<Opened<'a>, RestrictedError> {
    super::init::ff_init();
    let started = Instant::now();
    let (limit, deadline) = match purpose {
        Purpose::Playback => (u64::MAX, WALK_DEADLINE),
        Purpose::Probe { bytes, deadline } => (bytes, deadline),
    };
    let mut file = FileBytes::open(input.from(), limit, count.clone())
        .map_err(|e| RestrictedError::Unreadable(format!("{}: {e}", input.display_name())))?;
    // A playback walk has its own small byte budget; a probe's walk counts against the probe's.
    let walk_limit = limit.min(WALK_BYTES.saturating_add(count.bytes()));
    let (whole, walk_until) = (file.limit, started + deadline.min(WALK_DEADLINE));
    file.limit = walk_limit;
    let view = blaze_tags::view(&mut Walk {
        src: &mut file,
        until: walk_until,
        cancel,
    });
    file.limit = whole;
    let view = match view {
        Ok(v) => v,
        Err(blaze_tags::Refused::Source(e)) => return Err(stopped_or_unreadable(&e)),
        Err(why) => {
            return Err(RestrictedError::Refused(format!(
                "{}: {why}",
                input.display_name()
            )))
        }
    };
    let content = view.format;
    let mut viewed = Viewed { src: file, view };
    let hint = input.display_name();
    let start = after_leading_id3(&mut viewed).map_err(|e| stopped_or_unreadable(&e))?;
    let fmt = probe(&mut viewed, start, &hint).map_err(|e| stopped_or_unreadable(&e))?;
    let (fmt, format) = match fmt.and_then(|f| allowed(f, content).map(|name| (f, name))) {
        Some(found) => found,
        None => {
            return Err(RestrictedError::Refused(format!(
                "{hint}: not an audio format Blaze Viewer opens"
            )))
        }
    };
    let left = deadline.saturating_sub(started.elapsed());
    let len = viewed.len();
    let (bytes, ogg): (Box<dyn ByteSource>, _) = if content == blaze_tags::Format::Ogg {
        let (guard, status) = super::ogg_guard::OggGuard::new(viewed);
        (Box::new(guard), Some(status))
    } else {
        (Box::new(viewed), None)
    };
    let io = match purpose {
        Purpose::Playback => match readahead::cap_from_env(len) {
            Some(cap) => CustomIo::Ring(
                Ring::start(bytes, cap, false)
                    .map_err(|e| RestrictedError::Unreadable(format!("{hint}: {e}")))?,
            ),
            None => CustomIo::Direct(bytes),
        },
        Purpose::Probe { .. } => CustomIo::Direct(bytes),
    };
    let refused_ogg =
        |ogg: &Option<Arc<super::ogg_guard::OggStatus>>| ogg.as_ref().is_some_and(|s| s.refused());
    let open_deadline = match purpose {
        Purpose::Playback => Duration::from_secs(20),
        Purpose::Probe { .. } => left,
    };
    let input_ff =
        FfInput::open_restricted_raw(io, &hint, fmt, cancel, open_deadline).map_err(|e| {
            if refused_ogg(&ogg) {
                RestrictedError::Refused(format!("{hint}: its Ogg headers are too large to show"))
            } else if cancel.is_some_and(|c| c.load(Ordering::Relaxed))
                || started.elapsed() >= deadline
            {
                RestrictedError::Stopped(e)
            } else {
                RestrictedError::Unreadable(e)
            }
        })?;
    Ok(Opened {
        input: input_ff,
        format,
        content,
        read: count,
        ogg,
    })
}

/// [`open_restricted`], then FFmpeg's stream probe within what's left of the purpose's
/// deadline (20 s for playback).
pub fn open_restricted_streams<'a>(
    input: &AudioInput,
    purpose: Purpose,
    cancel: Option<&'a AtomicBool>,
) -> Result<Opened<'a>, RestrictedError> {
    let started = Instant::now();
    let mut opened = open_restricted(input, purpose, cancel)?;
    let budget = match purpose {
        Purpose::Playback => Duration::from_secs(20),
        Purpose::Probe { deadline, .. } => deadline.saturating_sub(started.elapsed()),
    };
    if opened.input.find_stream_info(budget) && !opened.ogg.as_ref().is_some_and(|s| s.refused()) {
        Ok(opened)
    } else if opened.ogg.as_ref().is_some_and(|s| s.refused()) {
        Err(RestrictedError::Refused(format!(
            "{}: its Ogg headers are too large to show",
            input.display_name()
        )))
    } else if opened.input.cancelled() || started.elapsed() >= budget {
        Err(RestrictedError::Stopped(format!(
            "{}: took too long",
            input.display_name()
        )))
    } else {
        Err(RestrictedError::Unreadable(format!(
            "{}: FFmpeg couldn't read its streams",
            input.display_name()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("blaze-restricted-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    /// A WAV of `frames` 16-bit stereo frames of silence.
    fn wav(frames: u32) -> Vec<u8> {
        let data = frames * 4;
        let mut v = Vec::new();
        v.extend_from_slice(b"RIFF");
        v.extend_from_slice(&(36 + data).to_le_bytes());
        v.extend_from_slice(b"WAVEfmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes()); // PCM
        v.extend_from_slice(&2u16.to_le_bytes());
        v.extend_from_slice(&44_100u32.to_le_bytes());
        v.extend_from_slice(&(44_100u32 * 4).to_le_bytes());
        v.extend_from_slice(&4u16.to_le_bytes());
        v.extend_from_slice(&16u16.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&data.to_le_bytes());
        v.resize(v.len() + data as usize, 0);
        v
    }

    fn probe_purpose() -> Purpose {
        Purpose::Probe {
            bytes: 2 << 20,
            deadline: Duration::from_secs(5),
        }
    }

    #[test]
    fn a_wav_opens_with_its_own_demuxer() {
        let p = temp("tone.wav", &wav(4410));
        let opened = open_restricted_streams(&AudioInput::file(&p), probe_purpose(), None).unwrap();
        assert_eq!(opened.format, "wav");
        assert_eq!(opened.content, blaze_tags::Format::Wav);
        let mut input = opened.input;
        assert!(input
            .ctx()
            .streams()
            .any(|s| s.parameters().medium() == ffmpeg_next::media::Type::Audio));
    }

    /// A misnamed file plays by its content (plan §1.1.9).
    #[test]
    fn a_misnamed_file_opens_by_its_content() {
        let p = temp("really-a-wav.mp3", &wav(4410));
        let opened = open_restricted(&AudioInput::file(&p), probe_purpose(), None).unwrap();
        assert_eq!(opened.format, "wav");
    }

    /// Anything not on the allowlist is a policy refusal, not an attempt.
    #[test]
    fn a_picture_is_refused_whatever_its_name() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.resize(4096, 0);
        let p = temp("cover.flac", &png);
        match open_restricted(&AudioInput::file(&p), probe_purpose(), None) {
            Err(RestrictedError::Refused(_)) => {}
            other => panic!("expected a policy refusal, got {other:?}"),
        }
    }

    /// The probe's budget is enforced at the source: nothing past it comes off the disk.
    #[test]
    fn a_probe_reads_no_more_than_its_budget() {
        let p = temp("long.wav", &wav(4_000_000));
        let purpose = Purpose::Probe {
            bytes: 256 * 1024,
            deadline: Duration::from_secs(5),
        };
        // The open needs only the header; whatever it does, the source stops at the budget.
        let opened = open_logged(&AudioInput::file(&p), purpose, None);
        if let Ok(o) = &opened {
            assert!(o.read.bytes() <= 256 * 1024, "read {}", o.read.bytes());
        }
    }

    /// A cancelled job stops before FFmpeg sees anything.
    #[test]
    fn a_cancelled_open_is_stopped_not_refused() {
        let p = temp("cancel.wav", &wav(4410));
        let cancel = AtomicBool::new(true);
        let got = open_restricted(&AudioInput::file(&p), probe_purpose(), Some(&cancel));
        match got {
            Err(RestrictedError::Stopped(_)) => {}
            other => panic!("expected Stopped, got {other:?}"),
        }
    }

    /// An ID3v2 picture far over any cap: FFmpeg is shown a tag it skips in one seek, so the
    /// picture's bytes are never delivered, and the open still finds the audio after it.
    #[test]
    fn a_huge_id3_picture_is_never_read() {
        // ID3v2.3 with one APIC frame of 8 MB, then a WAV-free MP3 stand-in: a WAV is simplest
        // to open, but a leading ID3 belongs to MP3, so use FFmpeg's mp3 demuxer on silence
        // frames: MPEG-1 Layer III, 128 kbit/s, 44.1 kHz, padding off (417-byte frames).
        let pic = 8u32 << 20;
        let frame_len = 10 + 1 + 10 + 1 + 1 + pic; // header + encoding + "image/png\0" + type + desc NUL + data
        let body = frame_len;
        let mut v = b"ID3\x03\x00\x00".to_vec();
        v.extend((0..4).rev().map(|i| ((body >> (7 * i)) & 0x7f) as u8));
        v.extend_from_slice(b"APIC");
        v.extend_from_slice(&(frame_len - 10).to_be_bytes());
        v.extend_from_slice(&[0, 0]);
        v.push(0);
        v.extend_from_slice(b"image/png\0");
        v.push(3);
        v.push(0);
        let pic_at = v.len() as u64;
        v.resize(v.len() + pic as usize, 0xAB);
        let audio_at = v.len() as u64;
        for _ in 0..200 {
            let mut f = vec![0xFF, 0xFB, 0x90, 0x00];
            f.resize(417, 0);
            v.extend_from_slice(&f);
        }
        let p = temp("big-cover.mp3", &v);
        // Direct reads, so what came off the disk is what FFmpeg asked for. (Playback's
        // read-ahead ring fills forward from the start of the file; the bytes it hands FFmpeg
        // are masked the same way.)
        let purpose = Purpose::Probe {
            bytes: 4 << 20,
            deadline: Duration::from_secs(5),
        };
        let opened =
            open_logged(&AudioInput::file(&p), purpose, None).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(opened.format, "mp3");
        let mut input = opened.input;
        assert!(
            input.find_stream_info(Duration::from_secs(5)),
            "the audio after the tag"
        );
        assert!(input
            .ctx()
            .streams()
            .any(|s| s.parameters().medium() == ffmpeg_next::media::Type::Audio));
        let ranges = opened.read.ranges();
        // The tag walk and FFmpeg's first buffer read the head of the file; nothing reads on
        // into the picture past that.
        let head = pic_at + 64 * 1024;
        let inside = |r: &Range<u64>| r.start < audio_at && r.end > head;
        assert!(
            !ranges.iter().any(inside),
            "the picture was delivered: {:?}",
            ranges.iter().filter(|r| inside(r)).collect::<Vec<_>>()
        );
        assert!(
            opened.read.bytes() < 4 << 20,
            "read {}",
            opened.read.bytes()
        );
    }

    /// Every file of the audio corpus through the restricted open, with what came off the disk:
    /// `BLAZE_AUDIO_CORPUS=<folder> cargo test -p blaze-decode --features ffprobe -- --ignored
    /// restricted_corpus --nocapture`. Reads only; prints, asserts nothing but "no panic".
    #[test]
    #[ignore = "needs the audio corpus"]
    fn restricted_corpus() {
        let root = std::env::var("BLAZE_AUDIO_CORPUS").expect("BLAZE_AUDIO_CORPUS");
        let mut files = Vec::new();
        for section in ["lossy", "lossless", "pcm", "tags", "broken", "obscure"] {
            let Ok(dir) = std::fs::read_dir(std::path::Path::new(&root).join(section)) else {
                continue;
            };
            files.extend(dir.flatten().map(|e| e.path()).filter(|p| p.is_file()));
        }
        files.sort();
        for p in files {
            let purpose = Purpose::Probe {
                bytes: 32 << 20,
                deadline: Duration::from_secs(5),
            };
            let t = Instant::now();
            let name = p.strip_prefix(&root).unwrap_or(&p).display().to_string();
            match open_restricted_streams(&AudioInput::file(&p), purpose, None) {
                Ok(mut o) => {
                    let audio = o
                        .input
                        .ctx()
                        .streams()
                        .filter(|s| s.parameters().medium() == ffmpeg_next::media::Type::Audio)
                        .count();
                    println!(
                        "ok      {name:48} {:9} audio={audio} read={:>9} {:>4} ms",
                        o.format,
                        o.read.bytes(),
                        t.elapsed().as_millis()
                    );
                }
                Err(e) => println!(
                    "{:7} {name:48} {e}",
                    match e {
                        RestrictedError::Refused(_) => "refused",
                        RestrictedError::Stopped(_) => "stopped",
                        RestrictedError::Unreadable(_) => "unread",
                    }
                ),
            }
        }
    }
}
