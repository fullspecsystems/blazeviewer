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
  no DLL, no vcpkg port, no other library. `scripts/fetch-libopenmpt.sh` puts the pinned source, checked
  against its hash, into the ignored `third_party/`. 9 s on Rowan's Mac.
- With the small decoders it brings for compressed samples (minimp3, stb_vorbis, miniz): MO3 files, and
  Ogg samples in IT and XM.
- It would write to the log by itself, names from inside the files included. It's told not to.

**Size on the Mac:** 1,444,728 bytes, 697,039 gzipped, built for size. Built for speed 1,937,984 and
917,592. Speed isn't a concern: the four test modules play at 400 to 10,000 times real time.

## For JD

1. **Built in, or not at all?** About 0.7 MB more to download. Rowan's recommendation: built in. An
   add-on would cost more work than it saves bytes.
2. **The pattern view** in the waveform's place: a mockup first.

## Steps

1. `blaze-modules`: open, play, seek, facts, patterns. **Done**, behind the feature `openmpt`, which no
   build of Blaze turns on.
2. A song decoder that's either FFmpeg's or this one (`blaze_decode::SoundDecoder`), for the players, the
   waveform and Details. **Done** for the Mac and Linux. Windows still opens songs with `FfAudioDecoder`.
3. Details: message, instruments, samples, tracker, channels, patterns. The card, too. **Done**
   (`track_details.rs`).
4. Names: `.mod` and the others, and the Amiga's `mod.name` (`is_module_name`). **Done.** `go.mod` isn't
   one. Still open: a camcorder's `.mod` is MPEG-2 video, so the content has to decide (`is_module`).
5. The pattern view.
6. Fuzzing our side of it. libopenmpt is fuzzed by its authors. **Done** in small: 312,000 damaged files
   (`-- --ignored damaged`, release profile). No crash, but a seek inside a row that lasts for days took two
   minutes, since the player goes on from the row's beginning. It now gives up after a minute of sound.
7. Windows and Linux builds, `THIRD-PARTY-NOTICES.md`, the website, the changelog.

## Handoff

### Rowan · 2026-12-25 · step 1 (Mac)

`cargo test -p blaze-modules --features openmpt`, after `scripts/fetch-libopenmpt.sh`. The tests write a
small ProTracker module of their own. `-- --ignored theirs --nocapture` prints what's in libopenmpt's
test modules, or in those of a folder (`BLAZE_MODULES`). Not compiled on Windows or Linux yet: MSVC gets
`/std:c++20` from `cc` and links `rpcrt4`, untested.

### Rowan · 2026-12-25 · steps 2 to 4 (Mac)

`BLAZE_MODULES=1 scripts/build-swift-host.sh --release --bundle-ffmpeg` builds an app that plays them;
`--features blaze-app/openmpt` does for winit. With audio on (`BLAZE_AUDIO=1`), seen on the macOS 15 test
Mac: a ProTracker tune of our own plays, with the waveform, seeking, the card and its greetings in
Details, and libopenmpt's test files in MOD and MPTM show theirs. Nobody has listened to it yet.

A camcorder's `.mod` still counts as a module, and then can't be opened. Blaze doesn't list those films
without this feature either.

**The pattern view** waits for JD's choice between two mockups (sent 2026-12-25, boards 8 and 9 of the audio
mockups).
