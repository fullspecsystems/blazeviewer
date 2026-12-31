//! Where the window stands still (task #403), with `PB_STALL_DIAG=1` only.
//!
//! A thread of its own posts a small message to the window's thread every 50 ms. Whatever pumps messages answers it: the
//! app's own loop, a dialog, a menu or a drag. One that isn't answered within 100 ms means the window stands still, and
//! from then on the thread's stack is looked at every 250 ms until the answer comes. Then the stall is written down: how
//! long it took, and each stack seen with how often, as function names and the module each is in. No paths, no
//! arguments, nothing of what's viewed: these go into reports.
//!
//! While the thread is held, its registers and the top of its stack are copied, with system calls only: nothing is
//! allocated, so the two threads can't wait for each other over the heap. The copy is walked after the thread has been
//! let go, so a busy thread's stack is as it was too.
//!
//! Written to the console of a debug build, and appended to `PB_STALL_LOG`, or `blaze-stalls.log` in the temp folder.

/// Start watching, from the window's thread, if `PB_STALL_DIAG=1`.
pub fn start() {
    if std::env::var_os("PB_STALL_DIAG").is_some_and(|v| v == "1") {
        platform::start();
    }
}

#[cfg(not(windows))]
mod platform {
    pub fn start() {
        eprintln!("PB_STALL_DIAG: only on Windows so far");
    }
}

#[cfg(windows)]
mod platform {
    use std::fmt::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Diagnostics::Debug::{
        AddrModeFlat, StackWalk64, SymFromAddrW, SymFunctionTableAccess64, SymGetModuleBase64,
        SymGetModuleInfoW64, SymInitializeW, SymRefreshModuleList, SymSetOptions, CONTEXT,
        IMAGEHLP_MODULEW64, STACKFRAME64, SYMBOL_INFOW, SYMOPT_DEFERRED_LOADS,
        SYMOPT_FAIL_CRITICAL_ERRORS, SYMOPT_NO_PROMPTS, SYMOPT_UNDNAME,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentThreadId, OpenThread, ResumeThread, SuspendThread,
        THREAD_GET_CONTEXT, THREAD_QUERY_INFORMATION, THREAD_SUSPEND_RESUME,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, PostMessageW, RegisterClassW, HWND_MESSAGE,
        WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WNDCLASSW,
    };

    const PROBE: u32 = WM_APP + 0x51;
    const EVERY: Duration = Duration::from_millis(50);
    const STILL: Duration = Duration::from_millis(100);
    const LOOK_AGAIN: Duration = Duration::from_millis(250);
    const DEEPEST: usize = 48;

    /// The last probe the window's thread answered.
    static ANSWERED: AtomicU64 = AtomicU64::new(0);

    unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if msg == PROBE {
            ANSWERED.fetch_max(wp.0 as u64, Ordering::Relaxed);
            return LRESULT(0);
        }
        // SAFETY: the window's own message, passed on.
        unsafe { DefWindowProcW(h, msg, wp, lp) }
    }

    pub fn start() {
        // SAFETY: a message-only window of this thread, which answers the probes, and a handle on this thread for the
        // watch to look at its stack with.
        let (window, thread) = unsafe {
            let instance = GetModuleHandleW(None).unwrap_or_default();
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance.into(),
                lpszClassName: w!("BlazeStallProbe"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("BlazeStallProbe"),
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance.into()),
                None,
            );
            let thread = OpenThread(
                THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION,
                false,
                GetCurrentThreadId(),
            );
            match (window, thread) {
                (Ok(window), Ok(thread)) => (window.0 as isize, thread.0 as isize),
                _ => {
                    eprintln!("PB_STALL_DIAG: couldn't start");
                    return;
                }
            }
        };
        let started = std::thread::Builder::new()
            .name("stall-watch".into())
            .spawn(move || watch(HWND(window as *mut _), HANDLE(thread as *mut _)));
        if started.is_ok() {
            eprintln!("PB_STALL_DIAG: watching the window's thread");
        }
    }

    fn watch(window: HWND, thread: HANDLE) {
        // SAFETY: this thread is the only one that uses dbghelp. Symbols are read when first needed.
        unsafe {
            SymSetOptions(
                SYMOPT_UNDNAME
                    | SYMOPT_DEFERRED_LOADS
                    | SYMOPT_NO_PROMPTS
                    | SYMOPT_FAIL_CRITICAL_ERRORS,
            );
            // The program's own names are beside it (`blazeviewer.pdb`); the system's from their own exports.
            let beside = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|d| d.as_os_str().to_owned()))
                .map(|d| windows::core::HSTRING::from(d.as_os_str()));
            let found = match &beside {
                Some(dir) => SymInitializeW(GetCurrentProcess(), dir, true),
                None => SymInitializeW(GetCurrentProcess(), PCWSTR::null(), true),
            };
            if found.is_err() {
                eprintln!("PB_STALL_DIAG: no names, only modules");
            }
        }
        let began = Instant::now();
        let mut probe = 0u64;
        loop {
            probe += 1;
            // SAFETY: a message to our own message-only window. It fails once the window is gone, at the end.
            if unsafe { PostMessageW(Some(window), PROBE, WPARAM(probe as usize), LPARAM(0)) }
                .is_err()
            {
                return;
            }
            let sent = Instant::now();
            if answered_within(probe, STILL) {
                std::thread::sleep(EVERY);
                continue;
            }
            let mut seen: Vec<(Vec<String>, u32)> = Vec::new();
            loop {
                if let Some(stack) = stack_of(thread) {
                    match seen.iter_mut().find(|(s, _)| *s == stack) {
                        Some((_, n)) => *n += 1,
                        None => seen.push((stack, 1)),
                    }
                }
                if answered_within(probe, LOOK_AGAIN) {
                    break;
                }
            }
            write_down(began.elapsed(), sent.elapsed(), &seen);
        }
    }

    fn answered_within(probe: u64, most: Duration) -> bool {
        let until = Instant::now() + most;
        loop {
            if ANSWERED.load(Ordering::Relaxed) >= probe {
                return true;
            }
            if Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// How much of the stack is copied, from where the thread is in it.
    const COPIED: usize = 512 * 1024;
    const PAGE: u64 = 4096;

    // kernel32's own, called while the thread is held: the windows crate's wrappers make an error value on failure,
    // which may allocate.
    #[link(name = "kernel32")]
    extern "system" {
        #[link_name = "GetThreadContext"]
        fn get_thread_context(thread: HANDLE, context: *mut CONTEXT) -> i32;
        #[link_name = "ReadProcessMemory"]
        fn read_process_memory(
            process: HANDLE,
            from: *const core::ffi::c_void,
            to: *mut core::ffi::c_void,
            size: usize,
            read: *mut usize,
        ) -> i32;
    }

    /// The top of the stack as it was while the thread was held: where it begins, and the bytes.
    struct Copy {
        from: u64,
        bytes: Vec<u8>,
        len: usize,
    }

    thread_local! {
        static COPY: std::cell::RefCell<Copy> = std::cell::RefCell::new(Copy { from: 0, bytes: vec![0; COPIED], len: 0 });
    }

    /// dbghelp's reads: from the copy where it has them, otherwise from memory as it is (code and unwind tables).
    unsafe extern "system" fn read_memory(
        process: HANDLE,
        at: u64,
        to: *mut core::ffi::c_void,
        size: u32,
        read: *mut u32,
    ) -> windows::core::BOOL {
        let copied = COPY.with(|copy| {
            let copy = copy.borrow();
            let inside = at >= copy.from && at + u64::from(size) <= copy.from + copy.len as u64;
            if inside {
                let start = (at - copy.from) as usize;
                // SAFETY: a range inside the copy, into dbghelp's buffer of `size` bytes.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        copy.bytes[start..].as_ptr(),
                        to.cast(),
                        size as usize,
                    )
                };
            }
            inside
        });
        let mut got = size as usize;
        // SAFETY: a read of this process's memory, which fails rather than faults.
        let ok = copied
            || unsafe { read_process_memory(process, at as *const _, to, size as usize, &mut got) }
                != 0;
        if !read.is_null() {
            // SAFETY: dbghelp's own out parameter.
            unsafe { *read = if ok { got as u32 } else { 0 } };
        }
        ok.into()
    }

    /// CONTEXT must be aligned to 16 bytes.
    #[repr(C, align(16))]
    struct Aligned(CONTEXT);

    /// The thread's stack, innermost first, as `module!function`.
    fn stack_of(thread: HANDLE) -> Option<Vec<String>> {
        // SAFETY: the thread is held only to read its registers, with nothing allocated meanwhile, and let go at once.
        let mut context = unsafe {
            let mut context: Aligned = std::mem::zeroed();
            #[cfg(target_arch = "x86_64")]
            {
                context.0.ContextFlags =
                    windows::Win32::System::Diagnostics::Debug::CONTEXT_FULL_AMD64;
            }
            #[cfg(target_arch = "aarch64")]
            {
                context.0.ContextFlags =
                    windows::Win32::System::Diagnostics::Debug::CONTEXT_FULL_ARM64;
            }
            let process = GetCurrentProcess();
            let read = COPY.with(|copy| {
                let mut copy = copy.borrow_mut();
                let copy = &mut *copy;
                copy.len = 0;
                if SuspendThread(thread) == u32::MAX {
                    return false;
                }
                let read = get_thread_context(thread, &mut context.0) != 0;
                if read {
                    // Page by page from where the thread is, until the stack ends or the copy is full.
                    #[cfg(target_arch = "x86_64")]
                    let sp = context.0.Rsp;
                    #[cfg(target_arch = "aarch64")]
                    let sp = context.0.Sp;
                    copy.from = sp;
                    let mut at = sp;
                    while copy.len < COPIED {
                        let size = ((PAGE - at % PAGE) as usize).min(COPIED - copy.len);
                        let mut got = 0usize;
                        let to = copy.bytes.as_mut_ptr().add(copy.len).cast();
                        if read_process_memory(process, at as *const _, to, size, &mut got) == 0 {
                            break;
                        }
                        copy.len += got;
                        at += got as u64;
                    }
                }
                ResumeThread(thread);
                read
            });
            read.then_some(context)?
        };
        let mut frame = STACKFRAME64::default();
        #[cfg(target_arch = "x86_64")]
        let machine = {
            frame.AddrPC.Offset = context.0.Rip;
            frame.AddrFrame.Offset = context.0.Rbp;
            frame.AddrStack.Offset = context.0.Rsp;
            0x8664u32 // IMAGE_FILE_MACHINE_AMD64
        };
        #[cfg(target_arch = "aarch64")]
        let machine = {
            frame.AddrPC.Offset = context.0.Pc;
            // SAFETY: the frame pointer, as the registers were read.
            frame.AddrFrame.Offset = unsafe { context.0.Anonymous.Anonymous.Fp };
            frame.AddrStack.Offset = context.0.Sp;
            0xAA64u32 // IMAGE_FILE_MACHINE_ARM64
        };
        frame.AddrPC.Mode = AddrModeFlat;
        frame.AddrFrame.Mode = AddrModeFlat;
        frame.AddrStack.Mode = AddrModeFlat;
        let mut stack = Vec::new();
        // SAFETY: dbghelp walks the stack, reading it as it reads any memory of this process (failing, not faulting).
        unsafe {
            let process = GetCurrentProcess();
            // Modules loaded since the last look (a graphics driver, a part of the shell), or their frames are unknown.
            let _ = SymRefreshModuleList(process);
            while stack.len() < DEEPEST
                && StackWalk64(
                    machine,
                    process,
                    thread,
                    &mut frame,
                    (&mut context.0 as *mut CONTEXT).cast(),
                    Some(read_memory),
                    Some(table_access),
                    Some(module_base),
                    None,
                )
                .as_bool()
                && frame.AddrPC.Offset != 0
            {
                stack.push(name_of(process, frame.AddrPC.Offset));
            }
        }
        (!stack.is_empty()).then_some(stack)
    }

    unsafe extern "system" fn table_access(process: HANDLE, base: u64) -> *mut core::ffi::c_void {
        // SAFETY: dbghelp's own answer, for dbghelp's walk.
        unsafe { SymFunctionTableAccess64(process, base) }
    }

    unsafe extern "system" fn module_base(process: HANDLE, at: u64) -> u64 {
        // SAFETY: as above.
        unsafe { SymGetModuleBase64(process, at) }
    }

    /// `module!function` for an address; only names.
    unsafe fn name_of(process: HANDLE, at: u64) -> String {
        const MOST: usize = 256;
        let mut buf = [0u64; (std::mem::size_of::<SYMBOL_INFOW>() + MOST * 2) / 8 + 1];
        let symbol = buf.as_mut_ptr() as *mut SYMBOL_INFOW;
        // SAFETY: a buffer big enough for the struct and a name of MOST characters.
        let function = unsafe {
            (*symbol).SizeOfStruct = std::mem::size_of::<SYMBOL_INFOW>() as u32;
            (*symbol).MaxNameLen = MOST as u32;
            SymFromAddrW(process, at, None, symbol).ok().map(|()| {
                let len = ((*symbol).NameLen as usize).min(MOST);
                let name = std::slice::from_raw_parts((*symbol).Name.as_ptr(), len);
                String::from_utf16_lossy(name)
            })
        };
        let mut module = IMAGEHLP_MODULEW64 {
            SizeOfStruct: std::mem::size_of::<IMAGEHLP_MODULEW64>() as u32,
            ..unsafe { std::mem::zeroed() }
        };
        // SAFETY: a struct of the size it says.
        let module = unsafe { SymGetModuleInfoW64(process, at, &mut module) }
            .ok()
            .map(|()| {
                let n = module.ModuleName.iter().position(|&c| c == 0).unwrap_or(32);
                String::from_utf16_lossy(&module.ModuleName[..n])
            });
        format!(
            "{}!{}",
            module.as_deref().unwrap_or("?"),
            function.as_deref().unwrap_or("?")
        )
    }

    fn write_down(at: Duration, took: Duration, seen: &[(Vec<String>, u32)]) {
        let looks: u32 = seen.iter().map(|(_, n)| n).sum();
        let mut out = String::new();
        let _ = writeln!(
            out,
            "stall at {:.1} s: the window stood still for {} ms ({looks} looks)",
            at.as_secs_f64(),
            took.as_millis()
        );
        let mut seen: Vec<&(Vec<String>, u32)> = seen.iter().collect();
        seen.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        for (stack, n) in seen {
            let _ = writeln!(out, "  {n}x");
            for name in stack {
                let _ = writeln!(out, "    {name}");
            }
        }
        eprint!("{out}");
        let log = std::env::var_os("PB_STALL_LOG")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("blaze-stalls.log"));
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
        {
            use std::io::Write as _;
            let _ = file.write_all(out.as_bytes());
        }
    }
}
