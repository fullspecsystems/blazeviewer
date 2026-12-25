# Tracker modules (task #294)

MOD, XM, IT, S3M and their relatives play like any other audio file, with what their authors left in
them: the message, the instrument names full of greetings, and the notes themselves.

JD, 2026-12-24: "Ohhh, I have a softspot in my heart for tracker modules ... I'm totally down to add
support for these". 2026-12-25: "I'm also pretty interested in getting the tracker music support working
as well ... there are other considerations there, like all the metadata for the instruments and scene
greetings and whatever else."

## Do they have to become audio first?

Yes, but not as files, and nothing is stored. A module holds short samples and the notes that play them.
libopenmpt performs it, and what comes out are the same 48 kHz samples a decoder gives. From there on
it's a song like any other: the player, the bar, the waveform, the spectrogram, archives.

## The engine

- **libopenmpt 0.8.11**, BSD-3-Clause. It replays each tracker's quirks, which is what matters here.
- **Compiled from source by Cargo** (`crates/blaze-modules/build.rs`), the same on all three platforms:
  no DLL, no vcpkg port, no other library. The source is in `crates/blaze-modules/vendor`, 1.3 MB
  compressed. `refresh.sh` there fetches the pinned release and checks its hash. 9 s on Rowan's Mac.
- With the small decoders it brings for compressed samples (minimp3, stb_vorbis, miniz): MO3 files, and
  Ogg samples in IT and XM.
- It would write to the log by itself, names from inside the files included. It's told not to.

**Size on the Mac:** 1,444,728 bytes, 697,039 gzipped, built for size. Built for speed 1,937,984 and
917,592. Speed isn't a concern: the four test modules play at 400 to 10,000 times real time.

## JD's decisions, 2026-12-25

1. **Built in**, for about 0.7 MB more to download. `blaze-decode`'s `ffprobe` turns it on, so every build
   with FFmpeg has it.
2. **The notes while it plays:** below a small card, where the waveform would be, and if possible with the
   waveform as well: "I'd probably put it under the info card, above the waveform." Built like that. The file's
   name has a line of its own on the small card, and is the first row on the full one.

## Steps

1. `blaze-modules`: open, play, seek, facts, patterns. **Done.**
2. A song decoder that's either FFmpeg's or this one (`blaze_decode::SoundDecoder`), for the players, the
   waveform and Details. **Done** for the Mac and Linux. Windows still opens songs with `FfAudioDecoder`.
3. Details: message, instruments, samples, tracker, channels, patterns. The card, too. **Done**
   (`track_details.rs`).
4. Names: `.mod` and the others, and the Amiga's `mod.name` (`is_module_name`). **Done.** `go.mod` isn't
   one, and neither is `MOV001.MOD`, as JVC's, Panasonic's and Canon's camcorders call their MPEG-2 films.
5. The pattern view. **Done** (`module_notes.rs` in the core and in both shells). It has a player of its own
   that silently comes along to the position that's heard, so no sound engine needs to know of it.
6. Fuzzing our side of it. libopenmpt is fuzzed by its authors. **Done** in small: 312,000 damaged files
   (`-- --ignored damaged`, release profile). No crash, but a seek inside a row that lasts for days took two
   minutes, since the player goes on from the row's beginning. It now gives up after a minute of sound.
7. Windows and Linux builds, `THIRD-PARTY-NOTICES.md` and `licenses/`: **done**. The changelog, the website
   handoff and the file types come with audio's switch-on.

## Handoff

### Rowan · 2026-12-25 · built in, on all three systems

- `cargo test -p blaze-modules --features openmpt`. The tests write a small ProTracker module of their own.
  `-- --ignored theirs --nocapture` prints what's in libopenmpt's test modules, or in those of a folder
  (`BLAZE_MODULE_FOLDER`).
- **Windows** needed `/EHs`, found by Armin on ARM64: without it libopenmpt leaked 1.4 MB for each file it
  refused (`tests/refused_files_leave_nothing.rs`).
- Seen on the macOS 15 test Mac with audio on: a ProTracker tune of our own plays, with the waveform,
  seeking, the card and its greetings in Details. libopenmpt's MOD and MPTM test files show theirs. Nobody
  has listened to it yet.
