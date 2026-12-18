//! Speak descriptions on Windows (task #159): the OS's own on-device voice, through SAPI.
//!
//! The core decides *what* to say and *when* (`CoreEffect::Speak` / `StopSpeech`, level-triggered
//! from `AppCore::update_speech`); this only says it. One `ISpVoice` lives on a small worker
//! thread of its own, so creating it (loading SAPI and the default voice, tens of milliseconds the
//! first time) never lands on the event loop, and a speak is just a channel send. Each speak is
//! asynchronous and purges whatever is still being said (`SPF_ASYNC | SPF_PURGEBEFORESPEAK`), so a
//! long description is cut off by the next one rather than talked over; `SPF_IS_NOT_XML` keeps a
//! description that contains `<` from being read as SAPI markup. A stop is a purge with no text.
//!
//! Privacy (Second Directive): SAPI voices are installed locally and synthesize on the machine;
//! nothing is sent anywhere. Nothing is logged but counts and errors, never the text.
//!
//! If SAPI can't start (no voice installed, COM refused), it says so once on stderr and every
//! later speak is a no-op: a missing voice must never break viewing. `PB_SPEECH_VOLUME=0..100`
//! sets the voice's volume (a test lever: speech can be exercised in silence) and
//! `PB_SPEECH_DIAG=1` logs each command.

use std::sync::mpsc::{self, Receiver, Sender};

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Media::Speech::{
    ISpVoice, SpVoice, SPF_ASYNC, SPF_IS_NOT_XML, SPF_PURGEBEFORESPEAK,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};

/// What the worker is asked to do.
#[derive(Debug, Clone, PartialEq)]
enum Cmd {
    Speak(String),
    Stop,
}

/// The shell's handle on speech. Starts no thread and loads no SAPI until the first `speak`.
#[derive(Default)]
pub struct Speech {
    tx: Option<Sender<Cmd>>,
    /// SAPI couldn't start (or the worker is gone): stay a no-op rather than retry every visit.
    dead: bool,
}

impl Speech {
    /// Say `text`, replacing anything still being said.
    pub fn speak(&mut self, text: String) {
        if text.trim().is_empty() {
            self.stop();
            return;
        }
        self.send(Cmd::Speak(text));
    }

    /// Stop speaking now. Never starts SAPI just to stop it.
    pub fn stop(&mut self) {
        if self.tx.is_some() {
            self.send(Cmd::Stop);
        }
    }

    fn send(&mut self, cmd: Cmd) {
        if self.dead {
            return;
        }
        let tx = self.tx.get_or_insert_with(spawn);
        if tx.send(cmd).is_err() {
            // The worker exited: SAPI failed to start, and it has already said why.
            self.dead = true;
            self.tx = None;
        }
    }
}

fn diag_on() -> bool {
    std::env::var("PB_SPEECH_DIAG").is_ok_and(|v| v != "0")
}

fn spawn() -> Sender<Cmd> {
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("blaze-speech".into())
        .spawn(move || run(rx));
    if let Err(e) = spawned {
        eprintln!("speech unavailable: couldn't start its thread: {e}");
    }
    tx
}

/// Keep only the newest command: a burst (speak, stop, speak…) queued while SAPI was starting
/// collapses to what the user should hear now.
fn newest(first: Cmd, rx: &Receiver<Cmd>) -> Cmd {
    let mut cmd = first;
    while let Ok(next) = rx.try_recv() {
        cmd = next;
    }
    cmd
}

/// The worker: one voice for the life of the app.
fn run(rx: Receiver<Cmd>) {
    // SAPI's SpVoice is registered "Both", so the multithreaded apartment is fine, and with no
    // window this thread has no message loop to pump for an STA. Async speech plays on SAPI's
    // own audio thread; this one just hands it text.
    // SAFETY: COM initialization for this thread, balanced below.
    let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    // SAFETY: standard COM creation; the interface is released when `voice` drops.
    match unsafe { CoCreateInstance::<_, ISpVoice>(&SpVoice, None, CLSCTX_ALL) } {
        Ok(voice) => {
            if let Some(v) = std::env::var("PB_SPEECH_VOLUME")
                .ok()
                .and_then(|v| v.parse::<u16>().ok())
            {
                // SAFETY: a live voice; volume is 0..=100.
                let _ = unsafe { voice.SetVolume(v.min(100)) };
            }
            while let Ok(first) = rx.recv() {
                let cmd = newest(first, &rx);
                let result = say(&voice, &cmd);
                if diag_on() {
                    let what = match &cmd {
                        Cmd::Speak(t) => format!("speak ({} chars)", t.chars().count()),
                        Cmd::Stop => "stop".into(),
                    };
                    eprintln!("PB speech {what}: {result:?}");
                } else if let Err(e) = result {
                    eprintln!("speech: {e}");
                }
            }
            // The app is quitting (the sender dropped): don't leave a sentence playing.
            let _ = say(&voice, &Cmd::Stop);
            drop(voice);
        }
        Err(e) => eprintln!("speech unavailable (SAPI didn't start): {e}"),
    }
    if init.is_ok() {
        // SAFETY: balances the successful CoInitializeEx above, after the voice is released.
        unsafe { CoUninitialize() };
    }
}

fn say(voice: &ISpVoice, cmd: &Cmd) -> windows::core::Result<()> {
    let purge = SPF_ASYNC.0 as u32 | SPF_PURGEBEFORESPEAK.0 as u32;
    // SAFETY: a live voice; the text outlives the call (SAPI copies it for async speech).
    unsafe {
        match cmd {
            Cmd::Speak(text) => voice.Speak(
                &HSTRING::from(text.as_str()),
                purge | SPF_IS_NOT_XML.0 as u32,
                None,
            ),
            // No text + purge: SAPI drops everything queued or playing and says nothing.
            Cmd::Stop => voice.Speak(PCWSTR::null(), purge, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows::Win32::Media::Speech::{SPRS_DONE, SPVOICESTATUS};

    #[test]
    fn a_burst_of_commands_collapses_to_the_newest() {
        let (tx, rx) = mpsc::channel();
        tx.send(Cmd::Stop).unwrap();
        tx.send(Cmd::Speak("second".into())).unwrap();
        let got = newest(Cmd::Speak("first".into()), &rx);
        assert_eq!(got, Cmd::Speak("second".into()));
        assert_eq!(
            newest(Cmd::Stop, &rx),
            Cmd::Stop,
            "an empty queue keeps the first"
        );
    }

    #[test]
    fn stopping_before_anything_was_said_starts_nothing() {
        let mut s = Speech::default();
        s.stop();
        assert!(s.tx.is_none(), "no thread, no SAPI, just to stop");
    }

    fn done(voice: &ISpVoice) -> bool {
        let mut st = SPVOICESTATUS::default();
        unsafe { voice.GetStatus(&mut st, std::ptr::null_mut()) }.is_ok()
            && st.dwRunningState == SPRS_DONE.0 as u32
    }

    /// Real SAPI, at volume 0 so it's silent: a speak plays to the end, and a stop cuts a long one
    /// off at once. Ignored by default: it needs an installed voice and an audio endpoint, which a
    /// CI runner's service session may not have. `cargo test -p blaze-app speech -- --ignored`.
    #[test]
    #[ignore]
    fn sapi_speaks_and_a_stop_cuts_it_off() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let voice: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL).expect("SAPI voice");
            voice.SetVolume(0).unwrap();

            say(&voice, &Cmd::Speak("Blaze Viewer. <not markup>".into())).unwrap();
            let t = Instant::now();
            while !done(&voice) {
                assert!(
                    t.elapsed() < Duration::from_secs(10),
                    "short speech never finished"
                );
                std::thread::sleep(Duration::from_millis(20));
            }

            let long =
                "This sentence goes on for a good while so that it is still playing. ".repeat(20);
            say(&voice, &Cmd::Speak(long)).unwrap();
            std::thread::sleep(Duration::from_millis(300));
            assert!(!done(&voice), "the long one should still be playing");
            let t = Instant::now();
            say(&voice, &Cmd::Stop).unwrap();
            while !done(&voice) {
                assert!(
                    t.elapsed() < Duration::from_secs(2),
                    "a stop didn't cut it off"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            drop(voice);
            CoUninitialize();
        }
    }
}
