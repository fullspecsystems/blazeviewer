//! **The PDF text reader in a helper process** (task #182): the same [`page_text`] as in-process,
//! run by a child process so that nothing it meets can take down the viewer. A crash, a stack
//! overflow, an aborted allocation or a hang ends the helper, which is started again for the next
//! read; the page has no text.
//!
//! One helper serves one reader at a time. The child is the app's own executable started with a
//! flag (`blazeviewer.exe --pdf-text-helper`, see [`serve_stdio`]), in a Job Object that caps its
//! memory and ends it with the app. Requests and responses are length-prefixed frames over its
//! pipes: in RAM, nothing on disk. A document's bytes are sent once; later pages of the same
//! document (the same `Arc`) send only the page number. Passwords proven this session travel with
//! each request and live only as long as the helper's read.
//!
//! Which reader the app uses, and what each costs, is measured (`PB_PERF`, `--metrics`, and the
//! `pdf_text_bench` example): this is an A/B seam, not a settled choice.

use super::text::{page_text, PageText, TextError};
use std::ffi::OsString;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

const MAGIC: u32 = 0x5458_4450; // "PDXT"

/// What a helper may hold at once: the largest document the app holds in RAM (1 GiB, pb-source's
/// `MAX_ENTRY_BYTES`) and a read's own budget (384 MiB), with room over. Past it, something
/// escaped the budget, and the system ends the helper rather than let it grow.
pub const HELPER_MEMORY: usize = 2 << 30;

/// The largest document a helper accepts, as the app: 1 GiB.
const MAX_DOCUMENT: u64 = 1 << 30;

/// How long a read may run before its helper is ended: well past the read's own five seconds.
pub const HELPER_TIMEOUT: Duration = Duration::from_secs(8);

/// How long a cancelled read is given to finish before its helper is ended.
pub const CANCEL_GRACE: Duration = Duration::from_millis(250);

/// What one read through a helper cost, for the A/B against reading in-process.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Timing {
    /// Starting the helper, when this read had to.
    pub spawn: Option<Duration>,
    /// Writing the request, the document's bytes included when it was new to the helper.
    pub send: Duration,
    /// The helper's own read, as it measured it.
    pub read: Duration,
    /// Request written to response read: the read plus the pipe both ways.
    pub wait: Duration,
    /// The document's bytes sent with this request (0 when the helper had them).
    pub sent: usize,
}

// ---- the frames ----

fn put_u16(w: &mut impl Write, v: u16) -> io::Result<()> {
    w.write_all(&v.to_le_bytes())
}
fn put_u32(w: &mut impl Write, v: u32) -> io::Result<()> {
    w.write_all(&v.to_le_bytes())
}
fn put_u64(w: &mut impl Write, v: u64) -> io::Result<()> {
    w.write_all(&v.to_le_bytes())
}
fn get<const N: usize>(r: &mut impl Read) -> io::Result<[u8; N]> {
    let mut b = [0; N];
    r.read_exact(&mut b)?;
    Ok(b)
}
fn get_u16(r: &mut impl Read) -> io::Result<u16> {
    get::<2>(r).map(u16::from_le_bytes)
}
fn get_u32(r: &mut impl Read) -> io::Result<u32> {
    get::<4>(r).map(u32::from_le_bytes)
}
fn get_u64(r: &mut impl Read) -> io::Result<u64> {
    get::<8>(r).map(u64::from_le_bytes)
}
fn get_f32(r: &mut impl Read) -> io::Result<f32> {
    get::<4>(r).map(f32::from_le_bytes)
}
fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_owned())
}

/// A frame's bytes, bounded by `limit` before anything is reserved for them.
fn get_bytes(r: &mut impl Read, len: u64, limit: u64) -> io::Result<Vec<u8>> {
    if len > limit {
        return Err(bad("frame too long"));
    }
    let mut v = vec![0; len as usize];
    r.read_exact(&mut v)?;
    Ok(v)
}

struct Request {
    page: u32,
    /// The document, when the helper doesn't already hold it.
    bytes: Option<Vec<u8>>,
    passwords: Vec<String>,
}

fn write_request(
    w: &mut impl Write,
    page: u32,
    bytes: Option<&[u8]>,
    passwords: &[&str],
) -> io::Result<()> {
    put_u32(w, MAGIC)?;
    put_u32(w, page)?;
    match bytes {
        Some(b) => {
            w.write_all(&[1])?;
            put_u64(w, b.len() as u64)?;
            w.write_all(b)?;
        }
        None => w.write_all(&[0])?,
    }
    put_u16(w, passwords.len().min(u16::MAX as usize) as u16)?;
    for pw in passwords.iter().take(u16::MAX as usize) {
        let b = &pw.as_bytes()[..pw.len().min(u16::MAX as usize)];
        put_u16(w, b.len() as u16)?;
        w.write_all(b)?;
    }
    w.flush()
}

fn read_request(r: &mut impl Read) -> io::Result<Request> {
    if get_u32(r)? != MAGIC {
        return Err(bad("not a request"));
    }
    let page = get_u32(r)?;
    let bytes = match get::<1>(r)?[0] {
        0 => None,
        _ => {
            let len = get_u64(r)?;
            Some(get_bytes(r, len, MAX_DOCUMENT)?)
        }
    };
    let n = get_u16(r)?;
    let mut passwords = Vec::with_capacity(usize::from(n));
    for _ in 0..n {
        let len = get_u16(r)?;
        let b = get_bytes(r, u64::from(len), u64::from(u16::MAX))?;
        passwords.push(String::from_utf8_lossy(&b).into_owned());
    }
    Ok(Request {
        page,
        bytes,
        passwords,
    })
}

fn status_of(e: TextError) -> u8 {
    match e {
        TextError::NoText => 1,
        TextError::NotAllowed => 2,
        TextError::Locked => 3,
        TextError::TooComplex => 4,
        TextError::Cancelled => 5,
        TextError::Unreadable => 6,
    }
}

fn error_of(status: u8) -> TextError {
    match status {
        1 => TextError::NoText,
        2 => TextError::NotAllowed,
        3 => TextError::Locked,
        4 => TextError::TooComplex,
        5 => TextError::Cancelled,
        _ => TextError::Unreadable,
    }
}

fn write_response(
    w: &mut impl Write,
    result: &Result<PageText, TextError>,
    read: Duration,
) -> io::Result<()> {
    put_u32(w, MAGIC)?;
    put_u64(w, read.as_micros() as u64)?;
    match result {
        Err(e) => w.write_all(&[status_of(*e)])?,
        Ok(t) => {
            w.write_all(&[0])?;
            w.write_all(&t.aspect.to_le_bytes())?;
            put_u32(w, t.text.len() as u32)?;
            w.write_all(t.text.as_bytes())?;
            put_u32(w, t.boxes.len() as u32)?;
            for (i, b) in t.boxes.iter().enumerate() {
                let join = t.joins.get(i).copied().unwrap_or(false);
                w.write_all(&[u8::from(b.is_some()) | (u8::from(join) << 1)])?;
                if let Some(b) = b {
                    for v in b {
                        w.write_all(&v.to_le_bytes())?;
                    }
                }
            }
        }
    }
    w.flush()
}

/// A response's text is at most a layer's: [`super::text::MAX_UTF16`] units, four bytes each.
const MAX_RESPONSE_TEXT: u64 = (super::text::MAX_UTF16 as u64) * 4;

fn read_response(r: &mut impl Read) -> io::Result<(Result<PageText, TextError>, Duration)> {
    if get_u32(r)? != MAGIC {
        return Err(bad("not a response"));
    }
    let read = Duration::from_micros(get_u64(r)?);
    let status = get::<1>(r)?[0];
    if status != 0 {
        return Ok((Err(error_of(status)), read));
    }
    let aspect = get_f32(r)?;
    let len = get_u32(r)?;
    let text = String::from_utf8(get_bytes(r, u64::from(len), MAX_RESPONSE_TEXT)?)
        .map_err(|_| bad("text not UTF-8"))?;
    let n = get_u32(r)?;
    if u64::from(n) > MAX_RESPONSE_TEXT || n as usize != text.chars().count() {
        return Err(bad("boxes don't match the text"));
    }
    let (mut boxes, mut joins) = (
        Vec::with_capacity(n as usize),
        Vec::with_capacity(n as usize),
    );
    for _ in 0..n {
        let flag = get::<1>(r)?[0];
        boxes.push(if flag & 1 != 0 {
            Some([get_f32(r)?, get_f32(r)?, get_f32(r)?, get_f32(r)?])
        } else {
            None
        });
        joins.push(flag & 2 != 0);
    }
    Ok((
        Ok(PageText {
            text,
            boxes,
            joins,
            aspect,
        }),
        read,
    ))
}

// ---- the helper's side ----

/// The helper's loop: read each request from `input`, read its page, answer on `output`, until
/// `input` closes. Holds the last document sent, for its later pages.
pub fn serve(input: impl Read, output: impl Write) -> io::Result<()> {
    let (mut input, mut output) = (BufReader::new(input), BufWriter::new(output));
    let mut document: Option<Arc<Vec<u8>>> = None;
    loop {
        let request = match read_request(&mut input) {
            Ok(r) => r,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(e),
        };
        if let Some(bytes) = request.bytes {
            document = Some(Arc::new(bytes));
        }
        let started = Instant::now();
        let result = match &document {
            Some(bytes) => {
                let passwords = |try_one: &mut dyn FnMut(&str) -> bool| {
                    for pw in &request.passwords {
                        if try_one(pw) {
                            return;
                        }
                    }
                };
                page_text(
                    bytes.clone(),
                    request.page,
                    Arc::new(AtomicBool::new(false)),
                    &passwords,
                )
            }
            None => Err(TextError::Unreadable),
        };
        // Passwords live no longer than the read: their bytes are overwritten before they go.
        for pw in request.passwords {
            pw.into_bytes().fill(0);
        }
        write_response(&mut output, &result, started.elapsed())?;
    }
}

/// [`serve`] on this process's standard input and output: the helper's `main`. Its panics are
/// silent (they can quote the file) and its errors go nowhere.
pub fn serve_stdio() {
    std::panic::set_hook(Box::new(|_| {}));
    let _ = serve(io::stdin().lock(), io::stdout().lock());
}

// ---- the viewer's side ----

/// Ends the helper with the app, and caps its memory.
struct Job(windows::Win32::Foundation::HANDLE);

impl Job {
    fn new(limit: usize) -> Option<Self> {
        use windows::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOB_OBJECT_LIMIT_PROCESS_MEMORY,
        };
        // SAFETY: plain Win32 calls with a zero-initialised, correctly sized info struct.
        unsafe {
            let job = CreateJobObjectW(None, None).ok()?;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags =
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
            info.ProcessMemoryLimit = limit;
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const std::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
            .ok()?;
            Some(Self(job))
        }
    }

    fn add(&self, child: &Child) -> bool {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::System::JobObjects::AssignProcessToJobObject;
        let process = windows::Win32::Foundation::HANDLE(child.as_raw_handle());
        // SAFETY: both handles are live for the call.
        unsafe { AssignProcessToJobObject(self.0, process).is_ok() }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle is ours; closing it ends the helper (KILL_ON_JOB_CLOSE).
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

// SAFETY: a job handle may be used and closed from any thread.
unsafe impl Send for Job {}

struct Running {
    child: Child,
    stdin: BufWriter<ChildStdin>,
    responses: Receiver<io::Result<(Result<PageText, TextError>, Duration)>>,
    /// The document the helper holds.
    document: Weak<Vec<u8>>,
    _job: Option<Job>,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A helper process, started on first use and again after it ends.
pub struct Helper {
    exe: PathBuf,
    args: Vec<OsString>,
    running: Option<Running>,
    /// Helpers started, for the measurements: the first, and every restart after a crash.
    pub started: usize,
}

impl std::fmt::Debug for Helper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Helper")
            .field("running", &self.running.is_some())
            .field("started", &self.started)
            .finish()
    }
}

impl Helper {
    /// A helper that runs `exe` with `args` (the app passes itself and `--pdf-text-helper`).
    pub fn new(exe: PathBuf, args: Vec<OsString>) -> Self {
        Self {
            exe,
            args,
            running: None,
            started: 0,
        }
    }

    fn start(&mut self) -> io::Result<Duration> {
        let t = Instant::now();
        let mut command = Command::new(&self.exe);
        command
            .args(&self.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn()?;
        let job = Job::new(HELPER_MEMORY).filter(|j| j.add(&child));
        let stdin = BufWriter::new(child.stdin.take().ok_or_else(|| bad("no stdin"))?);
        let stdout = child.stdout.take().ok_or_else(|| bad("no stdout"))?;
        let (tx, responses) = mpsc::channel();
        std::thread::Builder::new()
            .name("pdf-text-helper".into())
            .spawn(move || {
                let mut stdout = BufReader::new(stdout);
                loop {
                    let r = read_response(&mut stdout);
                    let end = r.is_err();
                    if tx.send(r).is_err() || end {
                        return;
                    }
                }
            })?;
        self.running = Some(Running {
            child,
            stdin,
            responses,
            document: Weak::new(),
            _job: job,
        });
        self.started += 1;
        Ok(t.elapsed())
    }

    /// Ends the helper now; the next read starts another.
    pub fn stop(&mut self) {
        self.running = None;
    }

    /// Read page `page` of `bytes` in the helper. A crash, a hang past [`HELPER_TIMEOUT`], or a
    /// cancelled read still running after [`CANCEL_GRACE`] ends the helper; the result is then
    /// `Unreadable` (or `Cancelled`).
    pub fn read(
        &mut self,
        bytes: &Arc<Vec<u8>>,
        page: u32,
        passwords: &[&str],
        cancel: &AtomicBool,
    ) -> (Result<PageText, TextError>, Timing) {
        let mut timing = Timing::default();
        if self.running.is_none() {
            match self.start() {
                Ok(d) => timing.spawn = Some(d),
                Err(_) => return (Err(TextError::Unreadable), timing),
            }
        }
        let Some(run) = self.running.as_mut() else {
            return (Err(TextError::Unreadable), timing);
        };
        let new_document = !run
            .document
            .upgrade()
            .is_some_and(|d| Arc::ptr_eq(&d, bytes));
        let t = Instant::now();
        let sent = write_request(
            &mut run.stdin,
            page,
            new_document.then_some(bytes.as_slice()),
            passwords,
        );
        timing.send = t.elapsed();
        if sent.is_err() {
            self.stop();
            return (Err(TextError::Unreadable), timing);
        }
        if new_document {
            run.document = Arc::downgrade(bytes);
            timing.sent = bytes.len();
        }
        let asked = Instant::now();
        let mut cancelled_at: Option<Instant> = None;
        loop {
            match run.responses.recv_timeout(Duration::from_millis(20)) {
                Ok(Ok((result, read))) => {
                    timing.read = read;
                    timing.wait = asked.elapsed();
                    return (result, timing);
                }
                // The helper ended mid-read: its crash, contained.
                Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => {
                    timing.wait = asked.elapsed();
                    self.stop();
                    return (Err(TextError::Unreadable), timing);
                }
                Err(RecvTimeoutError::Timeout) => {
                    let now = Instant::now();
                    if cancel.load(Ordering::Relaxed) {
                        let at = *cancelled_at.get_or_insert(now);
                        if now.duration_since(at) > CANCEL_GRACE {
                            timing.wait = asked.elapsed();
                            self.stop();
                            return (Err(TextError::Cancelled), timing);
                        }
                    }
                    if now.duration_since(asked) > HELPER_TIMEOUT {
                        timing.wait = asked.elapsed();
                        self.stop();
                        return (Err(TextError::Unreadable), timing);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer() -> PageText {
        PageText {
            text: "Ab\nשָ".into(),
            boxes: vec![
                Some([0.1, 0.2, 0.3, 0.4]),
                Some([0.3, 0.2, 0.5, 0.4]),
                None,
                Some([0.6, 0.6, 0.7, 0.7]),
                Some([0.6, 0.6, 0.7, 0.7]),
            ],
            joins: vec![false, false, false, false, true],
            aspect: 0.75,
        }
    }

    #[test]
    fn frames_round_trip() {
        let mut wire = Vec::new();
        write_response(&mut wire, &Ok(layer()), Duration::from_micros(1234)).unwrap();
        let (back, read) = read_response(&mut wire.as_slice()).unwrap();
        assert_eq!(back, Ok(layer()));
        assert_eq!(read, Duration::from_micros(1234));
        for e in [
            TextError::NoText,
            TextError::NotAllowed,
            TextError::TooComplex,
        ] {
            let mut wire = Vec::new();
            write_response(&mut wire, &Err(e), Duration::ZERO).unwrap();
            assert_eq!(read_response(&mut wire.as_slice()).unwrap().0, Err(e));
        }
        let mut wire = Vec::new();
        write_request(&mut wire, 7, Some(b"%PDF"), &["pw"]).unwrap();
        let r = read_request(&mut wire.as_slice()).unwrap();
        assert_eq!(
            (r.page, r.bytes.as_deref(), r.passwords.as_slice()),
            (7, Some(&b"%PDF"[..]), &["pw".to_owned()][..])
        );
    }

    /// A response that lies about its sizes is refused before anything is reserved for it.
    #[test]
    fn a_lying_frame_is_refused() {
        let mut wire = Vec::new();
        put_u32(&mut wire, MAGIC).unwrap();
        put_u64(&mut wire, 0).unwrap();
        wire.push(0);
        wire.extend(1.0f32.to_le_bytes());
        put_u32(&mut wire, u32::MAX).unwrap();
        assert!(read_response(&mut wire.as_slice()).is_err());
    }

    /// The serving loop, end to end over in-memory pipes.
    #[test]
    fn serve_reads_pages_of_the_document_it_was_sent() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/text");
        let pdf = std::fs::read(dir.join("two-columns.pdf")).unwrap();
        let mut input = Vec::new();
        write_request(&mut input, 0, Some(&pdf), &[]).unwrap();
        write_request(&mut input, 0, None, &[]).unwrap();
        write_request(&mut input, 5, None, &[]).unwrap();
        let mut output = Vec::new();
        serve(input.as_slice(), &mut output).unwrap();
        let mut r = output.as_slice();
        let first = read_response(&mut r).unwrap().0.unwrap();
        assert!(first.text.starts_with("Left one"));
        assert_eq!(
            read_response(&mut r).unwrap().0.unwrap(),
            first,
            "the held document"
        );
        assert_eq!(
            read_response(&mut r).unwrap().0,
            Err(TextError::NoText),
            "no such page"
        );
    }
}
