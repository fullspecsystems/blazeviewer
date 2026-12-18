//! **The PDF text reader in a helper process** (task #182): the same [`page_text`] as in-process,
//! run by a child process so that nothing it meets can take down the viewer. A crash, a stack
//! overflow, an aborted allocation or a hang ends the helper, which is started again for the next
//! read; the page has no text.
//!
//! One helper serves one reader at a time. The child is the app's own executable started with a
//! flag (`--pdf-text-helper`, see [`serve_stdio`]). A Job Object on Windows or a Linux
//! address-space limit caps its memory. Closing the input pipe ends the reader. Requests and
//! responses are length-prefixed frames over its pipes: in RAM, nothing on disk. Each carries an
//! id, and a response for any other request is dropped. A document's bytes are sent once; later
//! pages of the same document (the same `Arc`) send only the page number. The whole exchange,
//! sending included, runs under one deadline and the caller's cancel flag: past either, the helper
//! is ended, which also ends a write blocked on its pipe.
//!
//! Passwords proven this session go only to a read that needs one (the caller asks without first),
//! and are wiped from both processes' memory when done.
//!
//! Which reader the app uses, and what each costs, is measured (`PB_PERF`, `--metrics`, and the
//! `pdf_text_bench` example): an A/B seam.

use super::text::{page_text, PageText, TextError};
use std::ffi::OsString;
use std::io::{self, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use zeroize::{Zeroize, Zeroizing};

const MAGIC: u32 = 0x5458_4450; // "PDXT"

/// What a helper may hold at once: the largest document the app holds in RAM (1 GiB, blaze-source's
/// `MAX_ENTRY_BYTES`) and a read's own budget (384 MiB), with room over. Past it, something
/// escaped the budget, and the system ends the helper rather than let it grow.
pub const HELPER_MEMORY: usize = 2 << 30;

/// The largest document a helper accepts, as the app: 1 GiB.
const MAX_DOCUMENT: u64 = 1 << 30;

/// How long a logical read may take in the helper (its password retry included, starting the
/// helper and sending the document too) before the helper is ended: well past the read's own five
/// seconds.
pub const HELPER_TIMEOUT: Duration = Duration::from_secs(8);

/// The deadline for a logical read starting now: [`HELPER_TIMEOUT`] away. A read that retries with
/// passwords passes the same one to both exchanges.
pub fn deadline() -> Instant {
    Instant::now() + HELPER_TIMEOUT
}

/// How long a cancelled exchange is given to finish before its helper is ended.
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
    /// The helper failed (it couldn't start, crashed, hung or answered wrongly), as opposed to
    /// reading the page and finding it unreadable.
    pub failed: bool,
}

// ---- the frames ----

fn put_u16(w: &mut Vec<u8>, v: u16) {
    w.extend_from_slice(&v.to_le_bytes());
}
fn put_u32(w: &mut Vec<u8>, v: u32) {
    w.extend_from_slice(&v.to_le_bytes());
}
fn put_u64(w: &mut Vec<u8>, v: u64) {
    w.extend_from_slice(&v.to_le_bytes());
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

/// Writes a request, unbuffered: the document straight from its buffer, the passwords from a
/// buffer wiped once written, so no copy of either lingers in a pipe buffer of ours.
fn write_request(
    w: &mut impl Write,
    id: u32,
    page: u32,
    bytes: Option<&[u8]>,
    passwords: &[Zeroizing<String>],
) -> io::Result<()> {
    let mut head = Vec::with_capacity(32);
    put_u32(&mut head, MAGIC);
    put_u32(&mut head, id);
    put_u32(&mut head, page);
    match bytes {
        Some(b) => {
            head.push(1);
            put_u64(&mut head, b.len() as u64);
        }
        None => head.push(0),
    }
    w.write_all(&head)?;
    if let Some(b) = bytes {
        w.write_all(b)?;
    }
    let count = passwords.len().min(u16::MAX as usize);
    // Sized exactly: a buffer that grew would leave its earlier, unwiped copies behind.
    let size = 2 + passwords[..count]
        .iter()
        .map(|pw| 2 + pw.len().min(u16::MAX as usize))
        .sum::<usize>();
    let mut tail = Zeroizing::new(Vec::with_capacity(size));
    put_u16(&mut tail, count as u16);
    for pw in &passwords[..count] {
        let b = &pw.as_bytes()[..pw.len().min(u16::MAX as usize)];
        put_u16(&mut tail, b.len() as u16);
        tail.extend_from_slice(b);
    }
    w.write_all(&tail)?;
    w.flush()
}

struct Request {
    id: u32,
    page: u32,
    passwords: Vec<Zeroizing<String>>,
}

/// Reads one request. A new document replaces `document`, which is let go before the new one is
/// read in: two of the largest documents wouldn't fit the helper's memory cap together.
fn read_request(r: &mut impl Read, document: &mut Option<Arc<Vec<u8>>>) -> io::Result<Request> {
    if get_u32(r)? != MAGIC {
        return Err(bad("not a request"));
    }
    let id = get_u32(r)?;
    let page = get_u32(r)?;
    if get::<1>(r)?[0] != 0 {
        let len = get_u64(r)?;
        *document = None;
        *document = Some(Arc::new(get_bytes(r, len, MAX_DOCUMENT)?));
    }
    let n = get_u16(r)?;
    let mut passwords = Vec::with_capacity(usize::from(n));
    for _ in 0..n {
        let len = get_u16(r)?;
        // Read straight into a buffer of its own size, wiped if the read fails part-way.
        let mut secret = Zeroizing::new(vec![0u8; usize::from(len)]);
        r.read_exact(&mut secret)?;
        let pw = match String::from_utf8(std::mem::take(&mut *secret)) {
            Ok(s) => s,
            Err(e) => {
                let mut raw = e.into_bytes();
                let s = String::from_utf8_lossy(&raw).into_owned();
                raw.zeroize();
                s
            }
        };
        passwords.push(Zeroizing::new(pw));
    }
    Ok(Request {
        id,
        page,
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

fn error_of(status: u8) -> Option<TextError> {
    Some(match status {
        1 => TextError::NoText,
        2 => TextError::NotAllowed,
        3 => TextError::Locked,
        4 => TextError::TooComplex,
        5 => TextError::Cancelled,
        6 => TextError::Unreadable,
        _ => return None,
    })
}

fn write_response(
    w: &mut impl Write,
    id: u32,
    result: &Result<PageText, TextError>,
    read: Duration,
) -> io::Result<()> {
    let mut out = Vec::new();
    put_u32(&mut out, MAGIC);
    put_u32(&mut out, id);
    put_u64(&mut out, read.as_micros() as u64);
    match result {
        Err(e) => out.push(status_of(*e)),
        Ok(t) => {
            out.push(0);
            out.extend_from_slice(&t.aspect.to_le_bytes());
            put_u32(&mut out, t.text.len() as u32);
            out.extend_from_slice(t.text.as_bytes());
            put_u32(&mut out, t.boxes.len() as u32);
            for (i, b) in t.boxes.iter().enumerate() {
                let join = t.joins.get(i).copied().unwrap_or(false);
                out.push(u8::from(b.is_some()) | (u8::from(join) << 1));
                if let Some(b) = b {
                    for v in b {
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                }
            }
        }
    }
    w.write_all(&out)?;
    w.flush()
}

/// A response's text is at most a layer's: [`super::text::MAX_UTF16`] units, four bytes each.
const MAX_RESPONSE_TEXT: u64 = (super::text::MAX_UTF16 as u64) * 4;

/// A box a layer could hold: finite, ordered, on the page.
fn sane(b: &[f32; 4]) -> bool {
    b.iter()
        .all(|v| v.is_finite() && (-0.01..=1.01).contains(v))
        && b[0] <= b[2]
        && b[1] <= b[3]
}

/// One response: its request's id, the result and the helper's read time.
type Response = (u32, Result<PageText, TextError>, Duration);

/// Reads one response. Anything malformed is an error, and the helper sending it is ended.
fn read_response(r: &mut impl Read) -> io::Result<Response> {
    if get_u32(r)? != MAGIC {
        return Err(bad("not a response"));
    }
    let id = get_u32(r)?;
    let read = Duration::from_micros(get_u64(r)?);
    let status = get::<1>(r)?[0];
    if status != 0 {
        let e = error_of(status).ok_or_else(|| bad("unknown status"))?;
        return Ok((id, Err(e), read));
    }
    let aspect = get_f32(r)?;
    if !aspect.is_finite() {
        return Err(bad("aspect"));
    }
    let len = get_u32(r)?;
    let text = String::from_utf8(get_bytes(r, u64::from(len), MAX_RESPONSE_TEXT)?)
        .map_err(|_| bad("text not UTF-8"))?;
    if text.encode_utf16().count() > super::text::MAX_UTF16 {
        return Err(bad("more text than a layer holds"));
    }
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
            let b = [get_f32(r)?, get_f32(r)?, get_f32(r)?, get_f32(r)?];
            if !sane(&b) {
                return Err(bad("a box off the page"));
            }
            Some(b)
        } else {
            None
        });
        joins.push(flag & 2 != 0);
    }
    Ok((
        id,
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
///
/// `input` is read unbuffered, a few bytes at a time for a request's fields: a buffer of ours, or
/// std's, would keep the passwords after they were wiped.
pub fn serve(mut input: impl Read, mut output: impl Write) -> io::Result<()> {
    let mut document: Option<Arc<Vec<u8>>> = None;
    loop {
        let request = match read_request(&mut input, &mut document) {
            Ok(r) => r,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(e),
        };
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
        // The passwords are wiped as they go (`Zeroizing`).
        drop(request.passwords);
        write_response(&mut output, request.id, &result, started.elapsed())?;
    }
}

/// [`serve`] on this process's standard input and output: the helper's `main`. Its panics are
/// silent (they can quote the file) and its errors go nowhere.
pub fn serve_stdio() {
    std::panic::set_hook(Box::new(|_| {}));
    // Should the helper crash anyway, Windows Error Reporting shows nothing and leaves out the
    // heap, which holds the document and its text. For this process only: nothing is written to
    // the registry.
    #[cfg(windows)]
    {
        use windows::Win32::System::ErrorReporting::{
            WerSetFlags, WER_FAULT_REPORTING, WER_FAULT_REPORTING_FLAG_NOHEAP,
            WER_FAULT_REPORTING_NO_UI,
        };
        // SAFETY: a plain flag setter for this process; it reads and writes no memory of ours.
        let _ = unsafe {
            WerSetFlags(WER_FAULT_REPORTING(
                WER_FAULT_REPORTING_FLAG_NOHEAP.0 | WER_FAULT_REPORTING_NO_UI,
            ))
        };
    }
    // A handle of our own on stdin, read directly: std's `Stdin` keeps what it reads in a buffer
    // no one wipes.
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsFd;
        if !limit_linux_helper() {
            return;
        }
        if let Ok(stdin) = io::stdin().as_fd().try_clone_to_owned() {
            let _ = serve(std::fs::File::from(stdin), io::stdout().lock());
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsHandle;
        let Ok(stdin) = io::stdin().as_handle().try_clone_to_owned() else {
            return;
        };
        let _ = serve(std::fs::File::from(stdin), io::stdout().lock());
    }
}

// Before reading the first document, disable core dumps and cap this process
// without relaxing a tighter limit inherited from the desktop.
#[cfg(target_os = "linux")]
fn limit_linux_helper() -> bool {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: process-local operations, with a valid rlimit for both calls.
    unsafe {
        if libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) != 0
            || libc::getrlimit(libc::RLIMIT_AS, &mut limit) != 0
        {
            return false;
        }
        limit.rlim_cur = limit.rlim_cur.min(HELPER_MEMORY as libc::rlim_t);
        limit.rlim_max = limit.rlim_cur;
        libc::setrlimit(libc::RLIMIT_AS, &limit) == 0
    }
}

// ---- the viewer's side ----

/// Ends the helper with the app, and caps its memory.
#[cfg(windows)]
struct Job(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Job {
    fn new(limit: usize) -> Option<Self> {
        use windows::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
        };
        // SAFETY: plain Win32 calls with a zero-initialised, correctly sized info struct; the
        // handle is owned by `Job` from the moment it exists, so a failure below closes it.
        unsafe {
            let job = Self(CreateJobObjectW(None, None).ok()?);
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            // An unhandled exception (a stack overflow, say) ends the helper there and then: no
            // "stopped working" dialog for a process the user never started, and no debugger.
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                | JOB_OBJECT_LIMIT_PROCESS_MEMORY
                | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
            info.ProcessMemoryLimit = limit;
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const std::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
            .ok()?;
            Some(job)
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

#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle is ours; closing it ends the helper (KILL_ON_JOB_CLOSE).
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

// SAFETY: a job handle may be used and closed from any thread.
#[cfg(windows)]
unsafe impl Send for Job {}

struct Running {
    child: Option<Child>,
    #[cfg(target_os = "linux")]
    reap: SyncSender<Child>,
    /// Absent while a request is being written on the writer thread.
    stdin: Option<ChildStdin>,
    responses: Receiver<io::Result<Response>>,
    /// The document the helper holds.
    document: Weak<Vec<u8>>,
    next_id: u32,
    #[cfg(windows)]
    _job: Job,
}

/// The stdout reader already has a worker. Give it the killed child to wait on
/// instead of trying to start one more thread during shutdown. The single slot
/// is empty until this one send. A failed reader spawn drops the receiver,
/// so the worker setting up the helper must reap the child itself.
#[cfg(target_os = "linux")]
fn kill_and_reap(mut child: Child, reap: &SyncSender<Child>) {
    let _ = child.kill();
    if let Err(mpsc::SendError(mut child)) = reap.send(child) {
        let _ = child.wait();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // Ended, not waited for: a wait could block whoever drops it (the event loop at teardown).
        // Closing the job's handle ends it too.
        let Some(child) = self.child.take() else {
            return;
        };
        #[cfg(target_os = "linux")]
        kill_and_reap(child, &self.reap);
        #[cfg(windows)]
        {
            let mut child = child;
            let _ = child.kill();
        }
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
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn()?;
        // Contained, or not used: a helper outside its job has no memory cap and could outlive
        // the app.
        #[cfg(windows)]
        let Some(job) = Job::new(HELPER_MEMORY).filter(|j| j.add(&child)) else {
            let _ = child.kill();
            return Err(bad("the helper couldn't be contained"));
        };
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(bad("no helper pipes"));
        };
        // Bounded: a helper that answers more than it is asked blocks on its own pipe, and is
        // ended by the deadline, rather than filling this side's memory.
        let (tx, responses): (SyncSender<_>, _) = mpsc::sync_channel(2);
        #[cfg(target_os = "linux")]
        let (reap, stopped) = mpsc::sync_channel::<Child>(1);
        // Own the child before the fallible thread spawn.
        let running = Running {
            child: Some(child),
            #[cfg(target_os = "linux")]
            reap,
            stdin: Some(stdin),
            responses,
            document: Weak::new(),
            next_id: 0,
            #[cfg(windows)]
            _job: job,
        };
        std::thread::Builder::new()
            .name("pdf-text-helper".into())
            .spawn(move || {
                let mut stdout = BufReader::new(stdout);
                loop {
                    let r = read_response(&mut stdout);
                    let end = r.is_err();
                    if tx.send(r).is_err() || end {
                        break;
                    }
                }
                drop(tx);
                #[cfg(target_os = "linux")]
                if let Ok(mut child) = stopped.recv() {
                    let _ = child.wait();
                }
            })?;
        self.running = Some(running);
        self.started += 1;
        Ok(t.elapsed())
    }

    /// Ends the helper now, and with it the document it holds; the next read starts another.
    pub fn stop(&mut self) {
        self.running = None;
    }

    /// Whether a helper is running.
    pub fn running(&self) -> bool {
        self.running.is_some()
    }

    fn fail(
        &mut self,
        timing: &mut Timing,
        began: Instant,
        e: TextError,
    ) -> (Result<PageText, TextError>, Timing) {
        timing.wait = began.elapsed();
        timing.failed = e != TextError::Cancelled;
        self.stop();
        (Err(e), *timing)
    }

    /// Read page `page` of `bytes` in the helper, offering `passwords` (pass none until a read
    /// says one is needed). The exchange, starting the helper and sending included, ends at
    /// `deadline` (one for a whole logical read, its password retry included: see
    /// [`HELPER_TIMEOUT`]) and on `cancel` (after [`CANCEL_GRACE`]); past either, or on a crash or
    /// a malformed answer, the helper is ended and the result is `Unreadable`, or `Cancelled` when
    /// the read was being stopped anyway.
    pub fn read(
        &mut self,
        bytes: &Arc<Vec<u8>>,
        page: u32,
        passwords: &[Zeroizing<String>],
        cancel: &AtomicBool,
        deadline: Instant,
    ) -> (Result<PageText, TextError>, Timing) {
        let (result, mut timing) = self.exchange(bytes, page, passwords, cancel, deadline);
        if result.is_err() && cancel.load(Ordering::Relaxed) {
            // A helper started for a read that was stopped meanwhile isn't left running, idle
            // and holding nothing anyone is waiting for.
            if timing.spawn.is_some() {
                self.stop();
            }
            timing.failed = false;
            return (Err(TextError::Cancelled), timing);
        }
        (result, timing)
    }

    fn exchange(
        &mut self,
        bytes: &Arc<Vec<u8>>,
        page: u32,
        passwords: &[Zeroizing<String>],
        cancel: &AtomicBool,
        deadline: Instant,
    ) -> (Result<PageText, TextError>, Timing) {
        let mut timing = Timing::default();
        let began = Instant::now();
        if cancel.load(Ordering::Relaxed) {
            return (Err(TextError::Cancelled), timing);
        }
        if began > deadline {
            return self.fail(&mut timing, began, TextError::Unreadable);
        }
        // A helper that died while idle is replaced now, not found dead by this read.
        let dead = self.running.as_mut().is_some_and(|run| {
            run.child
                .as_mut()
                .is_none_or(|child| !matches!(child.try_wait(), Ok(None)))
        });
        if dead {
            self.stop();
        }
        if self.running.is_none() {
            match self.start() {
                Ok(d) => timing.spawn = Some(d),
                Err(_) => return self.fail(&mut timing, began, TextError::Unreadable),
            }
        }
        if cancel.load(Ordering::Relaxed) {
            return (Err(TextError::Cancelled), timing);
        }
        // A start that took the time left is not followed by a send.
        if Instant::now() > deadline {
            return self.fail(&mut timing, began, TextError::Unreadable);
        }
        let Some(run) = self.running.as_mut() else {
            return self.fail(&mut timing, began, TextError::Unreadable);
        };
        // Answers already waiting were to requests this side stopped waiting for, or were never
        // asked: none may be taken for this one. At most the channel's two and one more; a helper
        // that keeps answering, or one whose answers stopped making sense, is done.
        let mut drained = 0;
        loop {
            match run.responses.try_recv() {
                Ok(Ok(_)) if drained < 3 => drained += 1,
                Err(mpsc::TryRecvError::Empty) => break,
                _ => return self.fail(&mut timing, began, TextError::Unreadable),
            }
        }
        let new_document = !run
            .document
            .upgrade()
            .is_some_and(|d| Arc::ptr_eq(&d, bytes));
        let id = run.next_id;
        run.next_id = run.next_id.wrapping_add(1);
        let Some(mut stdin) = run.stdin.take() else {
            return self.fail(&mut timing, began, TextError::Unreadable);
        };

        // The request is written on a thread of its own, so a pipe that stops taking data can't
        // hold this one past the deadline: ending the helper ends the write.
        let document = new_document.then(|| bytes.clone());
        let secrets: Vec<Zeroizing<String>> = passwords.to_vec();
        let (written_tx, written) = mpsc::channel();
        let writer = std::thread::Builder::new()
            .name("pdf-text-helper-send".into())
            .spawn(move || {
                let r = write_request(
                    &mut stdin,
                    id,
                    page,
                    document.as_deref().map(Vec::as_slice),
                    &secrets,
                );
                drop(secrets);
                let _ = written_tx.send((stdin, r.is_ok()));
            });
        if writer.is_err() {
            return self.fail(&mut timing, began, TextError::Unreadable);
        }

        let mut sent = false;
        let mut cancelled_at: Option<Instant> = None;
        loop {
            let Some(run) = self.running.as_mut() else {
                return self.fail(&mut timing, began, TextError::Unreadable);
            };
            if !sent {
                match written.recv_timeout(Duration::from_millis(20)) {
                    Ok((stdin, true)) => {
                        sent = true;
                        timing.send = began.elapsed();
                        run.stdin = Some(stdin);
                        if new_document {
                            run.document = Arc::downgrade(bytes);
                            timing.sent = bytes.len();
                        }
                    }
                    Ok((_, false)) | Err(RecvTimeoutError::Disconnected) => {
                        return self.fail(&mut timing, began, TextError::Unreadable);
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                }
            } else {
                match run.responses.recv_timeout(Duration::from_millis(20)) {
                    Ok(Ok((answer, result, read))) if answer == id => {
                        // Past the deadline, too late even if it came: the read is over.
                        if Instant::now() > deadline {
                            return self.fail(&mut timing, began, TextError::Unreadable);
                        }
                        timing.read = read;
                        timing.wait = began.elapsed();
                        if cancel.load(Ordering::Relaxed) {
                            return (Err(TextError::Cancelled), timing);
                        }
                        return (result, timing);
                    }
                    // An answer to another request: one this side stopped waiting for.
                    Ok(Ok(_)) => {}
                    // A crash, or a malformed answer: the helper is done.
                    Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => {
                        return self.fail(&mut timing, began, TextError::Unreadable);
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                }
            }
            let now = Instant::now();
            if cancel.load(Ordering::Relaxed)
                && now.duration_since(*cancelled_at.get_or_insert(now)) > CANCEL_GRACE
            {
                return self.fail(&mut timing, began, TextError::Cancelled);
            }
            if now > deadline {
                return self.fail(&mut timing, began, TextError::Unreadable);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn helper_is_reaped_even_when_the_reader_cannot_start() {
        // A failed thread spawn drops the closure and its receiver.
        let (tx, rx) = mpsc::sync_channel(1);
        drop(rx);
        let child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let pid = child.id() as libc::pid_t;
        kill_and_reap(child, &tx);
        // SAFETY: only query this test's child and ignore its exit status.
        assert_eq!(
            unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) },
            -1
        );
        assert_eq!(
            io::Error::last_os_error().raw_os_error(),
            Some(libc::ECHILD)
        );
    }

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
        write_response(&mut wire, 9, &Ok(layer()), Duration::from_micros(1234)).unwrap();
        let (id, back, read) = read_response(&mut wire.as_slice()).unwrap();
        assert_eq!((id, back), (9, Ok(layer())));
        assert_eq!(read, Duration::from_micros(1234));
        for e in [
            TextError::NoText,
            TextError::NotAllowed,
            TextError::TooComplex,
        ] {
            let mut wire = Vec::new();
            write_response(&mut wire, 1, &Err(e), Duration::ZERO).unwrap();
            assert_eq!(read_response(&mut wire.as_slice()).unwrap().1, Err(e));
        }
        let mut wire = Vec::new();
        write_request(
            &mut wire,
            7,
            3,
            Some(b"%PDF"),
            &[Zeroizing::new("pw".into())],
        )
        .unwrap();
        let mut held = None;
        let r = read_request(&mut wire.as_slice(), &mut held).unwrap();
        assert_eq!(
            (r.id, r.page, held.as_deref().map(Vec::as_slice)),
            (7, 3, Some(&b"%PDF"[..]))
        );
        assert_eq!(r.passwords[0].as_str(), "pw");
    }

    /// A response that lies about its sizes is refused before anything is reserved for it, and
    /// one with a box off the page or an unknown status is refused too.
    #[test]
    fn a_lying_frame_is_refused() {
        let mut wire = Vec::new();
        put_u32(&mut wire, MAGIC);
        put_u32(&mut wire, 0);
        put_u64(&mut wire, 0);
        wire.push(0);
        wire.extend(1.0f32.to_le_bytes());
        put_u32(&mut wire, u32::MAX);
        assert!(read_response(&mut wire.as_slice()).is_err());

        let mut bad_box = layer();
        bad_box.boxes[0] = Some([0.5, 0.9, 0.6, 0.1]);
        let mut wire = Vec::new();
        write_response(&mut wire, 0, &Ok(bad_box), Duration::ZERO).unwrap();
        assert!(read_response(&mut wire.as_slice()).is_err());

        let mut wire = Vec::new();
        put_u32(&mut wire, MAGIC);
        put_u32(&mut wire, 0);
        put_u64(&mut wire, 0);
        wire.push(42);
        assert!(read_response(&mut wire.as_slice()).is_err());
    }

    /// The serving loop, end to end over in-memory pipes: a document held for later pages, and
    /// replaced by the next one sent.
    #[test]
    fn serve_reads_pages_of_the_document_it_was_sent() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/text");
        let pdf = std::fs::read(dir.join("two-columns.pdf")).unwrap();
        let other = std::fs::read(dir.join("one-space.pdf")).unwrap();
        let mut input = Vec::new();
        write_request(&mut input, 1, 0, Some(&pdf), &[]).unwrap();
        write_request(&mut input, 2, 0, None, &[]).unwrap();
        write_request(&mut input, 3, 5, None, &[]).unwrap();
        write_request(&mut input, 4, 0, Some(&other), &[]).unwrap();
        let mut output = Vec::new();
        serve(input.as_slice(), &mut output).unwrap();
        let mut r = output.as_slice();
        let (id, first, _) = read_response(&mut r).unwrap();
        let first = first.unwrap();
        assert!(id == 1 && first.text.starts_with("Left one"));
        assert_eq!(
            read_response(&mut r).unwrap().1.unwrap(),
            first,
            "the held document"
        );
        assert_eq!(
            read_response(&mut r).unwrap().1,
            Err(TextError::NoText),
            "no such page"
        );
        assert_eq!(
            read_response(&mut r).unwrap().1.unwrap().text,
            "Test document",
            "replaced"
        );
    }
}
