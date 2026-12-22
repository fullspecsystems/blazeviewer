//! Live Photo audio (tasks #38/#39) — the "cheap path": play the companion `.mov`'s
//! audio track via the platform's media player (`AVAudioPlayer` on macOS, the WinRT
//! `MediaPlayer` on Windows), tied to the motion's play/pause state.
//!
//! Both players read the `.mov`'s audio track straight from the file URL and play it
//! on their own thread, so there's no PCM extraction and no new audio-output plumbing.
//! Sync is "start together, pause together": the video frame pump and the audio are both
//! wall-clock-driven, so over a ~3 s clip they stay together to the ear. It is *not*
//! sample-accurate — that would want the `AVPlayer` streaming rework (a v2 task).
//!
//! On **Linux** (feature `livephoto`) there's no such all-in-one player, so FFmpeg extracts the
//! sound (`blaze_decode::decode_motion_audio`) and [`crate::pulse`] plays it. Without the feature
//! (or on any other platform) it's a no-op stub, so the call sites stay cfg-free.
//!
//! Read-only, RAM-only — no trace written (privacy #2).

use std::path::Path;

pub use imp::LiveAudio;

#[cfg(not(any(
    target_os = "macos",
    windows,
    all(unix, not(target_os = "macos"), feature = "livephoto")
)))]
mod imp {
    use super::Path;

    /// No-op stub where there's no Live Photo audio backend — the call sites stay
    /// platform-free and this is never actually constructed.
    pub struct LiveAudio;

    impl LiveAudio {
        pub fn play(_path: &Path, _start_secs: f64) -> Option<LiveAudio> {
            None
        }
        pub fn pause(&self) {}
        pub fn resume(&self) {}
    }
}

#[cfg(all(unix, not(target_os = "macos"), feature = "livephoto"))]
mod imp {
    use super::Path;
    use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
    use std::thread::JoinHandle;

    /// Linux Live Photo audio: a thread plays the decoded sound and listens for pause (`false`),
    /// resume (`true`) and the end of the channel, which stops it.
    pub struct LiveAudio {
        play: Option<Sender<bool>>,
        player: Option<JoinHandle<()>>,
    }

    impl LiveAudio {
        /// Decode the `.mov`'s audio and start playing from `start_secs` in (0.0 = the top, to
        /// line up with the motion's first frame; a non-zero offset keeps a mid-playback unmute
        /// in sync). `None` if there's no audio track. Without a sound server it's silent.
        pub fn play(path: &Path, start_secs: f64) -> Option<LiveAudio> {
            let audio = blaze_decode::decode_motion_audio(path).ok()?;
            let (tx, rx) = channel();
            let player = std::thread::Builder::new()
                .name("live-audio".into())
                .spawn(move || {
                    let channels = usize::from(audio.channels.max(1));
                    // Whole frames, so the channels stay in step.
                    let skip = (start_secs.max(0.0) * f64::from(audio.sample_rate)) as usize;
                    let from = (skip * channels).min(audio.samples.len());
                    let sink = crate::pulse::Sink::open(audio.sample_rate, audio.channels, None);
                    if let Some(sink) = sink {
                        // About 50 ms at a time, so a pause is quick.
                        let chunk = (audio.sample_rate as usize / 20).max(1) * channels;
                        run(sink, audio.samples[from..].chunks(chunk), rx);
                    }
                })
                .ok()?;
            Some(LiveAudio {
                play: Some(tx),
                player: Some(player),
            })
        }

        /// Pause, keeping the position.
        pub fn pause(&self) {
            self.send(false);
        }

        /// Resume from where it paused.
        pub fn resume(&self) {
            self.send(true);
        }

        fn send(&self, play: bool) {
            if let Some(tx) = &self.play {
                let _ = tx.send(play);
            }
        }
    }

    fn run(mut sink: crate::pulse::Sink, chunks: std::slice::Chunks<f32>, rx: Receiver<bool>) {
        for chunk in chunks {
            match rx.try_recv() {
                Ok(false) => {
                    sink.pause();
                    loop {
                        match rx.recv() {
                            Ok(true) => break,
                            Ok(false) => {}
                            Err(_) => return, // left while paused: play no more of it
                        }
                    }
                    sink.resume(false);
                }
                Ok(true) | Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => return,
            }
            if !sink.write(chunk) {
                return;
            }
        }
        sink.finish();
    }

    impl Drop for LiveAudio {
        fn drop(&mut self) {
            self.play = None;
            if let Some(player) = self.player.take() {
                crate::pulse::finish_soon(player); // a chunk's time, normally
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::Path;
    use windows::core::HSTRING;
    use windows::Foundation::{TimeSpan, Uri};
    use windows::Media::Core::MediaSource;
    use windows::Media::Playback::MediaPlayer;

    /// A WinRT `MediaPlayer` for a Live Photo's motion `.mov`, playing its audio track —
    /// the Windows analog of the macOS `AVAudioPlayer` path. Closed (`IClosable`) on
    /// drop, which also stops playback and releases the media pipeline.
    pub struct LiveAudio {
        player: MediaPlayer,
    }

    impl LiveAudio {
        /// Open the `.mov`'s audio and start playing from `start_secs` into the clip
        /// (`0.0` = the top, to line up with the motion's first frame; a non-zero offset
        /// keeps a mid-playback unmute in sync). `None` if the player can't be made.
        ///
        /// Never blocks this thread: the source opens async on Media Foundation's own
        /// threads, but the seek and `Play()` issued *before* `MediaOpened` stick — the
        /// session queues them and playback starts at the requested offset once the
        /// source is ready (verified empirically; no `MediaOpened` handler needed).
        pub fn play(path: &Path, start_secs: f64) -> Option<LiveAudio> {
            let uri = Uri::CreateUri(&HSTRING::from(file_uri(path)?)).ok()?;
            let source = MediaSource::CreateFromUri(&uri).ok()?;
            let player = MediaPlayer::new().ok()?;
            player.SetAutoPlay(false).ok()?;
            player.SetSource(&source).ok()?;
            let start = TimeSpan {
                Duration: (start_secs.max(0.0) * 1e7) as i64, // seconds → 100 ns ticks
            };
            player.PlaybackSession().ok()?.SetPosition(start).ok()?;
            player.Play().ok()?;
            Some(LiveAudio { player })
        }

        /// Pause (keeps the position) — mirrors pausing the motion.
        pub fn pause(&self) {
            let _ = self.player.Pause();
        }

        /// Resume from where it paused — mirrors resuming the motion.
        pub fn resume(&self) {
            let _ = self.player.Play();
        }
    }

    impl Drop for LiveAudio {
        fn drop(&mut self) {
            let _ = self.player.Pause();
            let _ = self.player.Close(); // IClosable — tears down the media pipeline
        }
    }

    /// `file:///` URI for a local path, percent-encoded byte-wise. `Uri::CreateUri`
    /// tolerates raw spaces (it encodes them itself) but *misparses* a literal `#`,
    /// `%`, or `?` in a filename as fragment/escape/query — and it leaves existing
    /// `%XX` escapes alone, so pre-encoding everything outside the unreserved set
    /// (plus the separators we mean: `/` and the drive `:`) is both safe and exact.
    /// Shared with the video audio player (`video_audio.rs`, task #79 phase 5).
    pub(crate) fn file_uri(path: &Path) -> Option<String> {
        let s = path.to_str()?;
        let s = s.strip_prefix(r"\\?\").unwrap_or(s);
        // UNC `\\server\share\…` → `file://server/share/…`; drive paths get the
        // empty-authority `file:///C:/…` form.
        let (prefix, rest) = match s.strip_prefix(r"\\") {
            Some(unc) => ("file://", unc),
            None => ("file:///", s),
        };
        let mut uri = String::with_capacity(prefix.len() + rest.len() * 3);
        uri.push_str(prefix);
        for b in rest.bytes() {
            match b {
                b'\\' => uri.push('/'),
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' => uri.push(b as char),
                b'-' | b'.' | b'_' | b'~' | b'/' | b':' => uri.push(b as char),
                _ => {
                    const HEX: &[u8; 16] = b"0123456789ABCDEF";
                    uri.push('%');
                    uri.push(HEX[(b >> 4) as usize] as char);
                    uri.push(HEX[(b & 0xF) as usize] as char);
                }
            }
        }
        Some(uri)
    }

    #[cfg(test)]
    mod tests {
        use super::file_uri;
        use std::path::Path;

        #[test]
        fn drive_path_forward_slashed() {
            assert_eq!(
                file_uri(Path::new(r"D:\Photos\IMG_0001.mov")).unwrap(),
                "file:///D:/Photos/IMG_0001.mov"
            );
        }

        #[test]
        fn reserved_and_space_bytes_are_escaped() {
            assert_eq!(
                file_uri(Path::new(r"C:\a b\100% #1?.mov")).unwrap(),
                "file:///C:/a%20b/100%25%20%231%3F.mov"
            );
        }

        #[test]
        fn verbatim_prefix_stripped_and_unc_kept_as_authority() {
            assert_eq!(
                file_uri(Path::new(r"\\?\C:\x.mov")).unwrap(),
                "file:///C:/x.mov"
            );
            assert_eq!(
                file_uri(Path::new(r"\\nas\share\x.mov")).unwrap(),
                "file://nas/share/x.mov"
            );
        }

        #[test]
        fn non_ascii_is_utf8_percent_encoded() {
            assert_eq!(
                file_uri(Path::new(r"C:\Fotoğraf\été.mov")).unwrap(),
                "file:///C:/Foto%C4%9Fraf/%C3%A9t%C3%A9.mov"
            );
        }
    }
}
