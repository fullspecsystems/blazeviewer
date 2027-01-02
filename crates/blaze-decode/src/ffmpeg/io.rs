//! Opening a [`VideoInput`] for FFmpeg — the custom-AVIO + cancellation seam
//! (plan §6, the phase-0 proof gate).
//!
//! Two jobs, both about *control* rather than decoding:
//!
//! 1. **In-RAM archive bytes.** `VideoInput::Bytes` (a ZIP/7z entry, RAM-only per
//!    the privacy guarantee) is served to FFmpeg through a custom `AVIOContext`
//!    whose read/seek callbacks walk an `Arc<Vec<u8>>` cursor — bounds-checked,
//!    panic-free (no Rust panic may cross a C callback), no temp files ever.
//!
//! 2. **Cancellation that reaches *inside* blocking work.** An FFmpeg
//!    `AVIOInterruptCB` is installed on every open (path and bytes alike): it
//!    aborts blocking probe/demux/decode when the caller's cancel flag flips
//!    (the decode pool's poster cancellation), and enforces a per-operation
//!    **watchdog deadline** so corrupt/hostile input can't pin a worker forever
//!    — "we only block on `recv()`" is true only *between* libav calls; this is
//!    the abort lever inside them.
//!
//! Teardown order is load-bearing (proved by the drop/reopen tests): the format
//! context closes first (`avformat_close_input` via the wrapped `Input`'s Drop),
//! then the AVIO buffer + context are freed (close does NOT free a custom `pb` —
//! `AVFMT_FLAG_CUSTOM_IO` is set automatically when we install one), then the
//! cursor and interrupt state boxes.

use std::ffi::{c_int, c_void, CString};
use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ffmpeg_next as ff;
use ffmpeg_next::ffi;

use super::readahead::{self, ReadOutcome, Ring};
use crate::video::VideoInput;

/// Size of the AVIO read buffer for in-RAM inputs. FFmpeg's conventional default;
/// the demuxer may grow/replace it (which is why Drop frees `(*avio).buffer`, not
/// our original allocation).
const AVIO_BUF_SIZE: usize = 32 * 1024;

/// The formats that a film is read as, whatever it's called. FFmpeg goes by what's in a file, and it knows lists, too (`concat`, `hls`, `vobsub` and others): a few lines of text
/// that name other files, which it would open then, from anywhere on the disk or from a share. None of these does that. The last two are for the subtitles inside an AVI.
pub(crate) const FILMS: &std::ffi::CStr = c"matroska,webm,mov,mp4,avi,asf,mpeg,mpegts,mpegvideo,m4v,flv,live_flv,rm,ogg,h264,hevc,dv,mxf,ivf,mp3,aac,ac3,eac3,flac,wav,aiff,srt,ass";

/// Watchdog ceiling for the open + stream-info probe. Local files and RAM bytes
/// resolve in milliseconds; only a hostile/corrupt container hits this.
const OPEN_DEADLINE: Duration = Duration::from_secs(20);

/// Shared state the `AVIOInterruptCB` reads. Heap-pinned for the life of the
/// [`FfInput`]; the callback runs on the calling thread *inside* libav calls.
struct InterruptState {
    /// Borrowed cancel flag (the decode pool's), null when the caller has none.
    /// Validity for the `FfInput`'s lifetime is guaranteed by the `'a` borrow
    /// on [`FfInput`] itself.
    cancel: *const AtomicBool,
    /// An OWNED cancel flag armed after open via [`FfInput::set_cancel`] (plan 1F):
    /// the producer/audio paths share this `Arc` with the session and flip it on
    /// teardown, so a blocking read aborts inside libav. Owned (not borrowed) so
    /// the [`FfInput`] stays `'static` — it can be boxed and moved to a worker
    /// thread. Written once at arm time (before any read) on the reader thread;
    /// the callback only reads it — no data race on the `Option` itself, and the
    /// inner `AtomicBool` is set cross-thread atomically.
    owned_cancel: Option<Arc<AtomicBool>>,
    /// Watchdog epoch.
    t0: Instant,
    /// Abort once `t0.elapsed()` reaches this many milliseconds. `u64::MAX` = no
    /// deadline armed.
    deadline_ms: AtomicU64,
}

/// The `AVIOInterruptCB` trampoline: return nonzero to make the current blocking
/// libav operation fail with `AVERROR_EXIT`. Must never panic (it's called from C):
/// atomic loads + a monotonic-clock read only.
extern "C" fn interrupt_cb(opaque: *mut c_void) -> c_int {
    let st = unsafe { &*(opaque as *const InterruptState) };
    if !st.cancel.is_null() && unsafe { &*st.cancel }.load(Ordering::Relaxed) {
        return 1;
    }
    if st
        .owned_cancel
        .as_ref()
        .is_some_and(|c| c.load(Ordering::Relaxed))
    {
        return 1;
    }
    let deadline = st.deadline_ms.load(Ordering::Relaxed);
    if deadline != u64::MAX && st.t0.elapsed().as_millis() as u64 >= deadline {
        return 1;
    }
    0
}

/// The in-RAM read cursor behind the custom AVIO callbacks. Owns (a refcount on)
/// the archive entry's bytes, so the archive can close while playback continues.
struct MemCursor {
    data: std::sync::Arc<Vec<u8>>,
    pos: usize,
}

/// AVIO read callback: copy up to `len` bytes at the cursor. Bounds-checked;
/// `AVERROR_EOF` at the end (FFmpeg 7+ requires the error code, not 0).
unsafe extern "C" fn mem_read(opaque: *mut c_void, buf: *mut u8, len: c_int) -> c_int {
    let c = &mut *(opaque as *mut MemCursor);
    if buf.is_null() || len <= 0 {
        return ffi::AVERROR(ffi::EINVAL);
    }
    let remaining = c.data.len().saturating_sub(c.pos);
    if remaining == 0 {
        return ffi::AVERROR_EOF;
    }
    let n = remaining.min(len as usize);
    std::ptr::copy_nonoverlapping(c.data.as_ptr().add(c.pos), buf, n);
    c.pos += n;
    n as c_int
}

/// AVIO seek callback: SEEK_SET/CUR/END plus `AVSEEK_SIZE` (report length).
/// Rejects out-of-range/overflowing targets with an error code, never a panic.
unsafe extern "C" fn mem_seek(opaque: *mut c_void, offset: i64, whence: c_int) -> i64 {
    let c = &mut *(opaque as *mut MemCursor);
    let len = c.data.len() as i64;
    let mode = whence & !(ffi::AVSEEK_FORCE as c_int);
    if mode == ffi::AVSEEK_SIZE as c_int {
        return len;
    }
    let base = match mode {
        0 => 0,            // SEEK_SET
        1 => c.pos as i64, // SEEK_CUR
        2 => len,          // SEEK_END
        _ => return ffi::AVERROR(ffi::EINVAL) as i64,
    };
    let target = match base.checked_add(offset) {
        Some(t) if (0..=len).contains(&t) => t,
        _ => return ffi::AVERROR(ffi::EINVAL) as i64,
    };
    c.pos = target as usize;
    target
}

/// The read-ahead cursor behind the custom AVIO callbacks for **playback Path**
/// inputs (task #133): serves demux reads out of the [`Ring`]'s RAM window so an
/// SMB latency spike is absorbed by buffered depth instead of starving the
/// session. Holds the pinned [`InterruptState`] pointer so a blocking wait
/// honors cancel + the watchdog exactly like a blocking libav read would.
struct RaCursor {
    ring: Ring,
    intr: *const InterruptState,
}

/// AVIO read callback over the read-ahead ring. Blocks (in 25 ms slices) while
/// the filler catches up; the abort closure re-checks the interrupt state at
/// entry and every slice, so cancel/watchdog work *through* the ring. Never
/// panics across the C boundary (`catch_unwind` belt).
unsafe extern "C" fn ra_read(opaque: *mut c_void, buf: *mut u8, len: c_int) -> c_int {
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let c = &mut *(opaque as *mut RaCursor);
        if buf.is_null() || len <= 0 {
            return ffi::AVERROR(ffi::EINVAL);
        }
        let out = std::slice::from_raw_parts_mut(buf, len as usize);
        let intr = c.intr as *mut c_void;
        match c.ring.read(out, &mut || interrupt_cb(intr) != 0) {
            ReadOutcome::Data(n) => n as c_int,
            ReadOutcome::Eof => ffi::AVERROR_EOF,
            ReadOutcome::Cancelled => ffi::AVERROR_EXIT,
            ReadOutcome::Failed(_) => ffi::AVERROR(ffi::EIO),
        }
    }));
    r.unwrap_or(ffi::AVERROR(ffi::EINVAL))
}

/// AVIO seek callback over the ring — the [`mem_seek`] contract (SET/CUR/END +
/// `AVSEEK_SIZE`, checked arithmetic, error codes never panics).
unsafe extern "C" fn ra_seek(opaque: *mut c_void, offset: i64, whence: c_int) -> i64 {
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let c = &mut *(opaque as *mut RaCursor);
        let len = c.ring.len() as i64;
        let mode = whence & !(ffi::AVSEEK_FORCE as c_int);
        if mode == ffi::AVSEEK_SIZE as c_int {
            return len;
        }
        let base = match mode {
            0 => 0,                   // SEEK_SET
            1 => c.ring.pos() as i64, // SEEK_CUR
            2 => len,                 // SEEK_END
            _ => return ffi::AVERROR(ffi::EINVAL) as i64,
        };
        match base.checked_add(offset) {
            Some(t) if (0..=len).contains(&t) && c.ring.seek(t as u64) => t,
            _ => ffi::AVERROR(ffi::EINVAL) as i64,
        }
    }));
    r.unwrap_or(ffi::AVERROR(ffi::EINVAL) as i64)
}

/// A cursor straight over a [`readahead::ByteSource`], no read-ahead: the restricted
/// input's probes, identification and Details (audio plan §5.3: read-ahead off), where
/// an eager filler would read past the budget. Checks the interrupt state before every
/// read, like a blocking libav read would.
pub(super) struct DirectCursor {
    src: Box<dyn readahead::ByteSource>,
    pos: u64,
    intr: *const InterruptState,
}

unsafe extern "C" fn direct_read(opaque: *mut c_void, buf: *mut u8, len: c_int) -> c_int {
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let c = &mut *(opaque as *mut DirectCursor);
        if buf.is_null() || len <= 0 {
            return ffi::AVERROR(ffi::EINVAL);
        }
        if interrupt_cb(c.intr as *mut c_void) != 0 {
            return ffi::AVERROR_EXIT;
        }
        let out = std::slice::from_raw_parts_mut(buf, len as usize);
        match c.src.read_at(c.pos, out) {
            Ok(0) => ffi::AVERROR_EOF,
            Ok(n) => {
                c.pos += n as u64;
                n as c_int
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::Interrupted | std::io::ErrorKind::TimedOut
                ) =>
            {
                ffi::AVERROR_EXIT
            }
            Err(_) => ffi::AVERROR(ffi::EIO),
        }
    }));
    r.unwrap_or(ffi::AVERROR(ffi::EINVAL))
}

unsafe extern "C" fn direct_seek(opaque: *mut c_void, offset: i64, whence: c_int) -> i64 {
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let c = &mut *(opaque as *mut DirectCursor);
        let len = c.src.len() as i64;
        let mode = whence & !(ffi::AVSEEK_FORCE as c_int);
        if mode == ffi::AVSEEK_SIZE as c_int {
            return len;
        }
        let base = match mode {
            0 => 0,
            1 => c.pos as i64,
            2 => len,
            _ => return ffi::AVERROR(ffi::EINVAL) as i64,
        };
        match base.checked_add(offset) {
            Some(t) if (0..=len).contains(&t) => {
                c.pos = t as u64;
                t
            }
            _ => ffi::AVERROR(ffi::EINVAL) as i64,
        }
    }));
    r.unwrap_or(ffi::AVERROR(ffi::EINVAL) as i64)
}

/// `io_open` for the restricted input: FFmpeg may open nothing beyond the bytes it was given
/// (no HLS segment, no reference movie, no second file of any kind).
unsafe extern "C" fn refuse_io_open(
    _s: *mut ffi::AVFormatContext,
    _pb: *mut *mut ffi::AVIOContext,
    _url: *const std::ffi::c_char,
    _flags: c_int,
    _options: *mut *mut ffi::AVDictionary,
) -> c_int {
    ffi::AVERROR(ffi::EPERM)
}

/// Where a custom input's bytes come from.
pub(super) enum CustomIo {
    /// Playback: the read-ahead ring.
    Ring(Ring),
    /// Probes and analysis: direct reads, no read-ahead.
    Direct(Box<dyn readahead::ByteSource>),
}

/// An opened FFmpeg input over a [`VideoInput`], owning every C-side resource in
/// the right teardown order. `'a` is the borrowed cancel flag's lifetime.
pub struct FfInput<'a> {
    /// `Some` for the whole life of the value; `Option` only so Drop can close
    /// the format context *before* freeing the AVIO pieces below.
    ctx: Option<ff::format::context::Input>,
    avio: *mut ffi::AVIOContext,
    cursor: *mut MemCursor,
    /// The read-ahead cursor (playback Path inputs only; null otherwise). Its
    /// Drop signals the filler thread to exit — never joins it.
    ra: *mut RaCursor,
    /// The direct cursor (restricted probes only; null otherwise).
    direct: *mut DirectCursor,
    intr: *mut InterruptState,
    _cancel: PhantomData<&'a AtomicBool>,
}

impl<'a> FfInput<'a> {
    /// Open `input` for demuxing, with the interrupt callback armed: `cancel`
    /// (when given) aborts any blocking libav work, and the open itself runs
    /// under a watchdog deadline. Bytes inputs are served entirely from RAM.
    pub fn open(input: &VideoInput, cancel: Option<&'a AtomicBool>) -> Result<Self, String> {
        Self::open_with(input, cancel, false, None)
    }

    /// The container header alone, without `avformat_find_stream_info`. Matroska
    /// and MP4 name their streams and Dolby Vision configuration here, which is
    /// all a routing check needs; the stream probe costs 0.1–0.4 s over SMB.
    #[cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
    pub fn open_header(input: &VideoInput, cancel: Option<&'a AtomicBool>) -> Result<Self, String> {
        super::init::ff_init();
        let intr = Box::into_raw(Box::new(InterruptState {
            cancel: cancel.map_or(std::ptr::null(), |c| c as *const AtomicBool),
            owned_cancel: None,
            t0: Instant::now(),
            deadline_ms: AtomicU64::new(u64::MAX),
        }));
        match unsafe { Self::open_raw(input, intr, false) } {
            Ok(me) => Ok(me),
            Err(e) => {
                // Nothing else was allocated (open_raw cleaned up); free the state.
                unsafe { drop(Box::from_raw(intr)) };
                Err(e)
            }
        }
    }

    /// [`open`](Self::open) for a caller with a time limit of its own (a Quick Look preview,
    /// task #172): the open and the stream probe both count against `budget`, from now, in
    /// place of the 20 s watchdog. The deadline stays armed on return; re-arm it (with what is
    /// left) before reading.
    pub fn open_within(
        input: &VideoInput,
        cancel: Option<&'a AtomicBool>,
        budget: Duration,
    ) -> Result<Self, String> {
        Self::open_with(input, cancel, false, Some(budget))
    }

    /// [`open`](Self::open) for the **playback** inputs (the video producer, the
    /// sample-buffer demuxer, the session audio decoder — task #133): a `Path`
    /// input gets the RAM read-ahead ring so network latency spikes are absorbed
    /// instead of starving the session. `PB_READAHEAD_MB=0` disables (the A/B +
    /// revert lever); any ring setup failure falls back to the direct open —
    /// read-ahead is a nicety, never a reason playback fails. Probes, posters,
    /// details, and cues stay on [`open`](Self::open): short-lived access that a
    /// 64 MiB eager filler would only waste.
    pub fn open_playback(
        input: &VideoInput,
        cancel: Option<&'a AtomicBool>,
    ) -> Result<Self, String> {
        Self::open_with(input, cancel, true, None)
    }

    /// `within`: a deadline counted from before the open (see [`open_within`](Self::open_within));
    /// `None` opens and probes under the [`OPEN_DEADLINE`] watchdog.
    fn open_with(
        input: &VideoInput,
        cancel: Option<&'a AtomicBool>,
        playback: bool,
        within: Option<Duration>,
    ) -> Result<Self, String> {
        super::init::ff_init();
        let intr = Box::into_raw(Box::new(InterruptState {
            cancel: cancel.map_or(std::ptr::null(), |c| c as *const AtomicBool),
            owned_cancel: None,
            t0: Instant::now(),
            deadline_ms: AtomicU64::new(within.map_or(u64::MAX, |d| {
                u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
            })),
        }));
        let result = unsafe { Self::open_raw(input, intr, playback) };
        match result {
            Ok(mut me) => {
                if within.is_none() {
                    me.set_op_deadline(Some(OPEN_DEADLINE));
                }
                let ok = unsafe {
                    ffi::avformat_find_stream_info(me.ctx_ptr(), std::ptr::null_mut()) >= 0
                };
                if within.is_none() {
                    me.set_op_deadline(None);
                }
                if ok {
                    #[cfg(windows)]
                    super::windows_h264::add_facts(me.ctx());
                    Ok(me)
                } else {
                    Err(format!(
                        "unreadable video container: {}",
                        input.display_name()
                    ))
                    // `me` drops here, tearing down in order.
                }
            }
            Err(e) => {
                // Nothing else was allocated (open_raw cleaned up); free the state.
                unsafe { drop(Box::from_raw(intr)) };
                Err(e)
            }
        }
    }

    /// Allocate + open the format context (no stream-info probe yet), in one of the [`FILMS`]. On error,
    /// every C allocation made here is already freed.
    unsafe fn open_raw(
        input: &VideoInput,
        intr: *mut InterruptState,
        playback: bool,
    ) -> Result<Self, String> {
        let ps = ffi::avformat_alloc_context();
        if ps.is_null() {
            return Err("out of memory (AVFormatContext)".into());
        }
        (*ps).interrupt_callback = ffi::AVIOInterruptCB {
            callback: Some(interrupt_cb),
            opaque: intr as *mut c_void,
        };
        // Arm the open watchdog by hand (the FfInput doesn't exist yet), unless the caller's
        // own deadline (`open_within`) comes sooner.
        (*intr).deadline_ms.fetch_min(
            (*intr).t0.elapsed().as_millis() as u64 + OPEN_DEADLINE.as_millis() as u64,
            Ordering::Relaxed,
        );

        let (mut avio, mut cursor): (*mut ffi::AVIOContext, *mut MemCursor) =
            (std::ptr::null_mut(), std::ptr::null_mut());
        let mut ra: *mut RaCursor = std::ptr::null_mut();
        let url = match input {
            VideoInput::Path(_) | VideoInput::BluRay { .. } | VideoInput::Dvd(_) => {
                let (url, ring) = match input {
                    VideoInput::Dvd(title) => {
                        (name_cstring("title.vob"), dvd_input(title, playback))
                    }
                    VideoInput::Path(p) | VideoInput::BluRay { path: p, .. } => (
                        path_cstring(p),
                        if playback { start_readahead(p) } else { None },
                    ),
                    _ => unreachable!(),
                };
                if let Some(ring) = ring {
                    let buf = ffi::av_malloc(AVIO_BUF_SIZE) as *mut u8;
                    if !buf.is_null() {
                        ra = Box::into_raw(Box::new(RaCursor { ring, intr }));
                        avio = ffi::avio_alloc_context(
                            buf,
                            AVIO_BUF_SIZE as c_int,
                            0,
                            ra as *mut c_void,
                            Some(ra_read),
                            None,
                            Some(ra_seek),
                        );
                        if avio.is_null() {
                            ffi::av_free(buf as *mut c_void);
                            drop(Box::from_raw(ra));
                            ra = std::ptr::null_mut();
                        } else {
                            (*ps).pb = avio;
                        }
                    }
                }
                // A regular path can fall back to direct I/O. A virtual title
                // must never fall through to a file with the same name.
                if matches!(input, VideoInput::Dvd(_)) && avio.is_null() {
                    ffi::avformat_free_context(ps);
                    return Err("Could not open the DVD title.".into());
                }
                url
            }
            VideoInput::Bytes { data, name } => {
                cursor = Box::into_raw(Box::new(MemCursor {
                    data: data.clone(),
                    pos: 0,
                }));
                let buf = ffi::av_malloc(AVIO_BUF_SIZE) as *mut u8;
                if buf.is_null() {
                    drop(Box::from_raw(cursor));
                    ffi::avformat_free_context(ps);
                    return Err("out of memory (AVIO buffer)".into());
                }
                avio = ffi::avio_alloc_context(
                    buf,
                    AVIO_BUF_SIZE as c_int,
                    0,
                    cursor as *mut c_void,
                    Some(mem_read),
                    None,
                    Some(mem_seek),
                );
                if avio.is_null() {
                    ffi::av_free(buf as *mut c_void);
                    drop(Box::from_raw(cursor));
                    ffi::avformat_free_context(ps);
                    return Err("out of memory (AVIOContext)".into());
                }
                // Installing a custom pb makes avformat_open_input set
                // AVFMT_FLAG_CUSTOM_IO, so close_input won't touch it — Drop does.
                (*ps).pb = avio;
                // The entry NAME rides as the URL: FFmpeg uses its extension as a
                // format-probe hint (byte streams have nothing else to sniff).
                name_cstring(name)
            }
        };

        let mut ps_mut = ps;
        let mut opts: *mut ffi::AVDictionary = std::ptr::null_mut();
        let formats = FILMS.as_ptr();
        ffi::av_dict_set(&mut opts, c"format_whitelist".as_ptr(), formats, 0);
        let rc = ffi::avformat_open_input(&mut ps_mut, url.as_ptr(), std::ptr::null(), &mut opts);
        ffi::av_dict_free(&mut opts);
        if rc < 0 {
            // On failure avformat_open_input has already freed the context;
            // the custom AVIO pieces are ours to free.
            if !avio.is_null() {
                ffi::av_freep(&mut (*avio).buffer as *mut _ as *mut c_void);
                ffi::avio_context_free(&mut avio);
            }
            if !cursor.is_null() {
                drop(Box::from_raw(cursor));
            }
            if !ra.is_null() {
                drop(Box::from_raw(ra)); // Ring::drop signals the filler out
            }
            return Err(format!("Can't play this video: {}", ff::Error::from(rc)));
        }
        Ok(FfInput {
            ctx: Some(ff::format::context::Input::wrap(ps_mut)),
            avio,
            cursor,
            ra,
            direct: std::ptr::null_mut(),
            intr,
            _cancel: PhantomData,
        })
    }

    /// The **restricted** open (audio plan §5.4): `io` is the only thing FFmpeg reads, through
    /// our own AVIO context, never a filename; `fmt` is decided by the caller before any header
    /// is parsed; `io_open` refuses every secondary open; `protocol_whitelist=file` is set too,
    /// though nothing relies on it. No stream probe: call
    /// [`find_stream_info`](Self::find_stream_info) when the streams are wanted. Fails closed:
    /// if the AVIO context can't be made, there is no fallback to opening by name.
    #[cfg(feature = "ffprobe")]
    pub(super) fn open_restricted_raw(
        io: CustomIo,
        hint: &str,
        fmt: *const ffi::AVInputFormat,
        cancel: Option<&'a AtomicBool>,
        deadline: Duration,
    ) -> Result<Self, String> {
        super::init::ff_init();
        let intr = Box::into_raw(Box::new(InterruptState {
            cancel: cancel.map_or(std::ptr::null(), |c| c as *const AtomicBool),
            owned_cancel: None,
            t0: Instant::now(),
            deadline_ms: AtomicU64::new(u64::try_from(deadline.as_millis()).unwrap_or(u64::MAX)),
        }));
        unsafe {
            let fail = |msg: &str, intr: *mut InterruptState| {
                drop(Box::from_raw(intr));
                Err(msg.to_string())
            };
            if fmt.is_null() || (*fmt).flags & ffi::AVFMT_NOFILE != 0 {
                return fail("not a format the restricted input opens", intr);
            }
            let ps = ffi::avformat_alloc_context();
            if ps.is_null() {
                return fail("out of memory (AVFormatContext)", intr);
            }
            (*ps).interrupt_callback = ffi::AVIOInterruptCB {
                callback: Some(interrupt_cb),
                opaque: intr as *mut c_void,
            };
            (*ps).io_open = Some(refuse_io_open);
            let buf = ffi::av_malloc(AVIO_BUF_SIZE) as *mut u8;
            if buf.is_null() {
                ffi::avformat_free_context(ps);
                return fail("out of memory (AVIO buffer)", intr);
            }
            let (mut ra, mut direct): (*mut RaCursor, *mut DirectCursor) =
                (std::ptr::null_mut(), std::ptr::null_mut());
            let mut avio = match io {
                CustomIo::Ring(ring) => {
                    ra = Box::into_raw(Box::new(RaCursor { ring, intr }));
                    ffi::avio_alloc_context(
                        buf,
                        AVIO_BUF_SIZE as c_int,
                        0,
                        ra as *mut c_void,
                        Some(ra_read),
                        None,
                        Some(ra_seek),
                    )
                }
                CustomIo::Direct(src) => {
                    direct = Box::into_raw(Box::new(DirectCursor { src, pos: 0, intr }));
                    ffi::avio_alloc_context(
                        buf,
                        AVIO_BUF_SIZE as c_int,
                        0,
                        direct as *mut c_void,
                        Some(direct_read),
                        None,
                        Some(direct_seek),
                    )
                }
            };
            let free_cursors = |ra: *mut RaCursor, direct: *mut DirectCursor| {
                if !ra.is_null() {
                    drop(Box::from_raw(ra));
                }
                if !direct.is_null() {
                    drop(Box::from_raw(direct));
                }
            };
            if avio.is_null() {
                ffi::av_free(buf as *mut c_void);
                free_cursors(ra, direct);
                ffi::avformat_free_context(ps);
                return fail("out of memory (AVIOContext)", intr);
            }
            (*ps).pb = avio;
            let mut opts: *mut ffi::AVDictionary = std::ptr::null_mut();
            ffi::av_dict_set(
                &mut opts,
                c"protocol_whitelist".as_ptr(),
                c"file".as_ptr(),
                0,
            );
            let url = name_cstring(hint);
            let mut ps_mut = ps;
            let rc = ffi::avformat_open_input(&mut ps_mut, url.as_ptr(), fmt, &mut opts);
            ffi::av_dict_free(&mut opts);
            if rc < 0 {
                ffi::av_freep(&mut (*avio).buffer as *mut _ as *mut c_void);
                ffi::avio_context_free(&mut avio);
                free_cursors(ra, direct);
                drop(Box::from_raw(intr));
                return Err(format!("couldn't open {hint}: {}", ff::Error::from(rc)));
            }
            Ok(FfInput {
                ctx: Some(ff::format::context::Input::wrap(ps_mut)),
                avio,
                cursor: std::ptr::null_mut(),
                ra,
                direct,
                intr,
                _cancel: PhantomData,
            })
        }
    }

    /// The stream probe, under `budget`. Returns whether it succeeded.
    #[cfg(feature = "ffprobe")]
    pub(super) fn find_stream_info(&mut self, budget: Duration) -> bool {
        self.set_op_deadline(Some(budget));
        let ok =
            unsafe { ffi::avformat_find_stream_info(self.ctx_ptr(), std::ptr::null_mut()) >= 0 };
        self.set_op_deadline(None);
        ok
    }

    /// The wrapped demuxer context.
    pub fn ctx(&mut self) -> &mut ff::format::context::Input {
        self.ctx.as_mut().expect("live until Drop")
    }

    fn ctx_ptr(&mut self) -> *mut ffi::AVFormatContext {
        unsafe { self.ctx().as_mut_ptr() }
    }

    /// Seek at or before the target, relaxing the upper bound at a stream
    /// boundary. MPEG-TS searches by reading timestamps at multiple offsets.
    /// Avoid doing a full playback fill at every discarded search position.
    #[cfg(any(feature = "ffvideo", feature = "ffprobe"))]
    pub fn seek_playback(&mut self, stream: i32, target: i64, budget: Duration) -> i32 {
        let rc = match self.seek_back(stream, target, budget) {
            0.. => return 0,
            _ => self.seek_within(stream, target, i64::MAX, budget),
        };
        if rc >= 0 || ff::Error::from(rc) == ff::Error::Exit {
            return rc;
        }
        // FFmpeg doesn't find some places in a RealMedia file with several qualities. From its beginning every place can be reached: what comes before is decoded and
        // dropped, as after a landing that's far too early.
        let start = match usize::try_from(stream) {
            Ok(stream) => self.ctx().stream(stream).map(|s| s.start_time()),
            Err(_) => Some(unsafe { (*self.ctx_ptr()).start_time }),
        };
        let start = start.filter(|t| *t != ffi::AV_NOPTS_VALUE).unwrap_or(0);
        match self.seek_within(stream, start, i64::MAX, budget) {
            0.. => 0,
            _ => rc,
        }
    }

    /// To the last place before `target` that can be decoded from, or not at all.
    pub fn seek_back(&mut self, stream: i32, target: i64, budget: Duration) -> i32 {
        self.seek_within(stream, target, target, budget)
    }

    fn seek_within(&mut self, stream: i32, target: i64, max: i64, budget: Duration) -> i32 {
        let probe = !self.ra.is_null() && self.ctx().format().name() == "mpegts";
        if probe {
            // The cursor belongs to this input until Drop. Never retain a
            // reference across libav's mutable AVIO callbacks.
            unsafe { &*self.ra }.ring.set_probing(true);
        }
        self.set_op_deadline(Some(budget));
        let ctx = self.ctx_ptr();
        let rc = unsafe { ffi::avformat_seek_file(ctx, stream, i64::MIN, target, max, 0) };
        self.set_op_deadline(None);
        if probe {
            unsafe { &*self.ra }.ring.set_probing(false);
        }
        rc
    }

    /// Arm (or clear, with `None`) the watchdog for the next blocking libav
    /// operation: the interrupt callback aborts once the budget elapses. Callers
    /// wrap each read/decode/seek burst so hostile input can't pin the thread.
    pub fn set_op_deadline(&self, budget: Option<Duration>) {
        let st = unsafe { &*self.intr };
        let v = match budget {
            Some(d) => st.t0.elapsed().as_millis() as u64 + d.as_millis() as u64,
            None => u64::MAX,
        };
        st.deadline_ms.store(v, Ordering::Relaxed);
    }

    /// Arm an OWNED cancel flag after open (plan 1F): the producer/audio paths
    /// share this `Arc<AtomicBool>` with the session and flip it on teardown, so a
    /// blocking read aborts inside libav. Additive to any borrowed `cancel`. Call
    /// once, right after open, before any read — the interrupt callback reads it on
    /// the same (reader) thread, so there's no race on the `Option` itself.
    pub fn set_cancel(&mut self, cancel: Arc<AtomicBool>) {
        // SAFETY: `intr` is heap-pinned for our lifetime (freed only in Drop); this
        // is the sole writer of `owned_cancel`, sequenced before any callback read.
        unsafe { (*self.intr).owned_cancel = Some(cancel) };
    }

    /// Whether either cancel flag (the borrowed decode-pool one or the owned 1F
    /// one) is set — the poster walk early-outs on it between frames, without
    /// waiting for the next blocking call to abort.
    pub fn cancelled(&self) -> bool {
        let st = unsafe { &*self.intr };
        (!st.cancel.is_null() && unsafe { &*st.cancel }.load(Ordering::Relaxed))
            || st
                .owned_cancel
                .as_ref()
                .is_some_and(|c| c.load(Ordering::Relaxed))
    }
}

impl Drop for FfInput<'_> {
    fn drop(&mut self) {
        // 1. Close the demuxer (flushes/frees everything EXCEPT a custom pb).
        self.ctx.take();
        unsafe {
            // 2. Free the custom AVIO buffer (possibly reallocated by FFmpeg —
            //    free what the context points at now) and the context itself.
            if !self.avio.is_null() {
                ffi::av_freep(&mut (*self.avio).buffer as *mut _ as *mut c_void);
                ffi::avio_context_free(&mut self.avio);
            }
            // 3. The cursors — Mem drops its Arc refcount; Ra signals the
            //    filler thread to exit (never joins: a read blocked on a dead
            //    server must not hang teardown; the ring's Arc keeps its state
            //    alive until the thread notices). Then the interrupt state,
            //    LAST — the ra callbacks hold a pointer into it.
            if !self.cursor.is_null() {
                drop(Box::from_raw(self.cursor));
            }
            if !self.ra.is_null() {
                drop(Box::from_raw(self.ra));
            }
            if !self.direct.is_null() {
                drop(Box::from_raw(self.direct));
            }
            drop(Box::from_raw(self.intr));
        }
    }
}

impl readahead::ByteSource for blaze_dvd::Reader {
    fn len(&self) -> u64 {
        self.len_bytes()
    }
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        self.read_at(offset, buf)
    }
}

// A small, mandatory seekable window serves probes, posters and subtitles.
// Only active playback gets the larger network buffer.
fn dvd_input(title: &Arc<blaze_dvd::Title>, playback: bool) -> Option<Ring> {
    // A poster or catalog probe can receive the logical title. Never
    // feed two independent timestamp domains to a single demuxer.
    // Playback already supplies the selected part.
    let title = title.clock_parts().first().map_or(title, |(_, part)| part);
    let reader = blaze_dvd::Reader::open(title.clone()).ok()?;
    let cap = if playback {
        readahead::cap_from_env(title.byte_len())
    } else {
        None
    }
    .unwrap_or_else(|| title.byte_len().min(512 * 1024) as usize);
    Ring::start(Box::new(reader), cap, false).ok()
}

/// Build the read-ahead ring for a playback `Path` open — `None` (→ the direct
/// open path) when disabled (`PB_READAHEAD_MB=0`), the file is empty/unopenable
/// (FFmpeg will surface its own error), or the filler thread can't spawn.
fn start_readahead(path: &std::path::Path) -> Option<Ring> {
    let src = readahead::FileSource::open(path).ok()?;
    let cap = readahead::cap_from_env(readahead::ByteSource::len(&src))?;
    let diag = std::env::var_os("PB_VIDEO_DIAG").is_some_and(|v| v != "0");
    Ring::start(Box::new(src), cap, diag).ok()
}

/// A filesystem path as the C string FFmpeg opens. Non-UTF-8 paths pass through
/// byte-preserving on Unix (FFmpeg opens raw bytes); interior NULs (impossible in
/// real paths) fall back to an empty URL, which opens nothing and errors cleanly.
fn path_cstring(p: &std::path::Path) -> CString {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        CString::new(p.as_os_str().as_bytes()).unwrap_or_default()
    }
    #[cfg(not(unix))]
    {
        CString::new(p.to_string_lossy().as_bytes().to_vec()).unwrap_or_default()
    }
}

/// An archive entry name as the probe-hint URL (extension is what matters).
/// Interior NULs are stripped rather than erroring — the name is only a hint.
fn name_cstring(name: &str) -> CString {
    CString::new(name.replace('\0', "")).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn fixture_bytes() -> Arc<Vec<u8>> {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/video/black_then_color.mp4");
        Arc::new(std::fs::read(p).expect("fixture"))
    }

    /// The custom AVIO path end-to-end: open in-RAM bytes, see real streams,
    /// drop cleanly. Repeated open/drop exercises the teardown-order contract
    /// (buffer/context/cursor frees) — a double-free or leak crashes under the
    /// allocator long before miri would.
    #[test]
    fn open_within_counts_the_open_and_the_probe() {
        // A Quick Look preview's budget starts before the file is opened (task #172): with
        // none left, the open itself gives up, instead of running under the 20 s watchdog.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/video/black_then_color.mp4");
        let input = VideoInput::Path(path);
        assert!(FfInput::open_within(&input, None, Duration::ZERO).is_err());
        assert!(FfInput::open_within(&input, None, Duration::from_secs(5)).is_ok());
    }

    #[test]
    fn bytes_open_probes_streams_and_drops_cleanly_repeatedly() {
        let data = fixture_bytes();
        for _ in 0..8 {
            let mut input = FfInput::open(
                &VideoInput::Bytes {
                    data: data.clone(),
                    name: "clip.mp4".into(),
                },
                None,
            )
            .expect("bytes open");
            let n = input.ctx().streams().count();
            assert!(n >= 1, "expected at least the video stream, got {n}");
        }
        // The bytes are still alive and untouched (Arc refcount back to ours).
        assert_eq!(Arc::strong_count(&data), 1);
    }

    #[test]
    fn path_open_works_and_matches_bytes_open() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/video/black_then_color.mp4");
        let mut by_path = FfInput::open(&VideoInput::Path(p), None).expect("path open");
        let data = fixture_bytes();
        let mut by_bytes = FfInput::open(
            &VideoInput::Bytes {
                data,
                name: "clip.mp4".into(),
            },
            None,
        )
        .expect("bytes open");
        assert_eq!(
            by_path.ctx().streams().count(),
            by_bytes.ctx().streams().count()
        );
    }

    /// A text with a film's ending names another file, and nobody opens that one: not beside it, and not from an archive.
    #[test]
    fn a_film_that_names_another_file_opens_nothing() {
        let dir = std::env::temp_dir().join(format!("blaze-film-lists-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let other = dir.join("other.mp4");
        std::fs::write(&other, &*fixture_bytes()).unwrap();
        let list = "ffconcat version 1.0\nfile other.mp4\n";
        let playlist = format!("#EXTM3U\n#EXTINF:1,\n{}\n", other.display());
        for (text, kind) in [(list, "concat"), (&*playlist, "hls")] {
            for name in ["film.flv", "film.rm", "film.mkv", "film.mp4", "film.avi"] {
                let path = dir.join(name);
                std::fs::write(&path, text).unwrap();
                let (data, name) = (Arc::new(text.as_bytes().to_vec()), name.to_string());
                for input in [VideoInput::Path(path), VideoInput::Bytes { data, name }] {
                    for opened in [
                        FfInput::open(&input, None),
                        FfInput::open_playback(&input, None),
                    ] {
                        // The small FFmpeg for Windows knows no lists, and can take the text for a broken film of the kind that its name says.
                        let other = opened.is_ok_and(|mut film| {
                            let mut streams = film.ctx().streams();
                            streams.any(|s| s.parameters().id() == ff::codec::Id::H264)
                        });
                        assert!(!other, "{kind}");
                    }
                }
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Garbage bytes must fail with an error — not hang (the watchdog covers the
    /// probe), not crash, and not leak the AVIO pieces (the error path frees them).
    #[test]
    fn garbage_bytes_fail_cleanly() {
        let data = Arc::new(vec![0x55u8; 4096]);
        let r = FfInput::open(
            &VideoInput::Bytes {
                data: data.clone(),
                name: "junk.mp4".into(),
            },
            None,
        );
        assert!(r.is_err(), "garbage must not open");
        assert_eq!(Arc::strong_count(&data), 1, "error path released the bytes");
    }

    /// The cancellation contract is layered: the interrupt callback aborts
    /// *blocking* libav work (FFmpeg only consults it where it can actually
    /// wait — a tiny in-RAM open completes without ever asking), and the
    /// [`FfInput::cancelled`] accessor is what the fast paths (the poster's
    /// per-frame walk) check explicitly. This locks the accessor half; the
    /// poster's `cancel_aborts_the_poster` test proves the end-to-end abort.
    #[test]
    fn cancel_flag_is_visible_through_the_opened_input() {
        let cancel = AtomicBool::new(false);
        let input = FfInput::open(
            &VideoInput::Bytes {
                data: fixture_bytes(),
                name: "clip.mp4".into(),
            },
            Some(&cancel),
        )
        .expect("open");
        assert!(!input.cancelled());
        cancel.store(true, Ordering::Relaxed);
        assert!(input.cancelled(), "the live flag reads through");
        // And the interrupt callback agrees (this is what libav polls inside
        // blocking work).
        assert_eq!(interrupt_cb(input.intr as *mut c_void), 1);
    }

    /// `open_playback` on a Path engages the read-ahead ring (the `ra` cursor —
    /// asserted so this can never silently test the direct path, Codex
    /// disposition 6) and behaves like the direct open. Repeated open/drop
    /// exercises the ring's teardown beside the AVIO/cursor frees.
    #[test]
    fn playback_path_open_engages_the_ring_and_drops_cleanly_repeatedly() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/video/black_then_color.mp4");
        for _ in 0..8 {
            let mut input =
                FfInput::open_playback(&VideoInput::Path(p.clone()), None).expect("playback open");
            assert!(!input.ra.is_null(), "the ring must engage for a Path open");
            assert!(input.cursor.is_null(), "no mem cursor on the ring path");
            let n = input.ctx().streams().count();
            assert!(n >= 1, "expected at least the video stream, got {n}");
        }
    }

    /// `open_playback` over in-RAM bytes stays on the MemCursor path — the
    /// bytes are already RAM; a ring would only add a copy.
    #[test]
    fn playback_bytes_open_stays_on_the_mem_cursor() {
        let mut input = FfInput::open_playback(
            &VideoInput::Bytes {
                data: fixture_bytes(),
                name: "clip.mp4".into(),
            },
            None,
        )
        .expect("bytes open");
        assert!(input.ra.is_null());
        assert!(!input.cursor.is_null());
        assert!(input.ctx().streams().count() >= 1);
    }

    /// A truncated container opens-or-fails but never hangs: the stream-info
    /// probe runs under the watchdog deadline.
    #[test]
    fn truncated_bytes_never_hang() {
        let full = fixture_bytes();
        let cut = Arc::new(full[..full.len() / 3].to_vec());
        let t0 = Instant::now();
        let _ = FfInput::open(
            &VideoInput::Bytes {
                data: cut,
                name: "cut.mp4".into(),
            },
            None,
        );
        assert!(t0.elapsed() < OPEN_DEADLINE + Duration::from_secs(5));
    }
}
