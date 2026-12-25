# Playback speed (task #201)

Films, podcasts and songs at 0.5 to 4 times their speed, with their pitch kept.

## Decision

**Sonic, set to look for notes down to 40 Hz (it normally stops at 65 Hz), for everything.**
The owner chose it by ear on 2026-12-25, as the default.

- Voices matter most. The owner: "prioritize quality on voice content, since that's where you're
  going to most need a speedup - listening to a podcast or tutorial."
- It's "really good at voice" and okay with music: "good enough to not be annoying for a quick seek
  through a boring part of a 10 minute 12" mix".
- With one engine nothing has to guess whether a file holds voices or music. Tags can't tell for sure
  (an audiobook ripped from CD looks like an album), and mixed recordings such as films have both.
- It runs on all three systems, adds about 5 KB, and needs no new FFmpeg build.

**The exception:** films that the Mac plays with AVPlayer can only use Apple's own methods. They get
the time domain one (`.timeDomain`), which the owner found as good as Sonic for voices.

**If this is revisited:** people who mostly slow down or speed up music may want **Signalsmith Stretch**
as an option. It was best on the song the owner knows well. It must never be the choice for voices,
which it damages. Bungee is the runner-up for music.

## What the owner heard

Seven versions of each clip, at the same loudness and lined up, switched while playing.
The names were hidden at first. The letters were shuffled once, so a letter stood for the
same method in every clip and at every speed: a favourite could be recognized from one to the next.
G was made after the first round and its name was known. 0.5, 3 and 4 times haven't been listened to.

| | Method | Voices and film scene | Music |
|---|---|---|---|
| A | Apple `AVAudioUnitTimePitch` | bad | good, "definitely better than B" |
| B | Sonic, as it comes (65 Hz) | good | bad, worst when slowed down |
| C | Apple time domain | good | bad, worst when slowed down |
| D | Bungee | "bad enough for voice that I wouldn't use it" | best on the funk clip at 0.75, 1.25 and 2 times, pretty good on the rock song |
| E | Signalsmith Stretch | "quite bad" | best on the rock song, and on the funk clip at 1.5 times |
| F | FFmpeg `atempo` | the best by a little, at every speed | not great, but better than B and C |
| **G** | **Sonic down to 40 Hz** | **"really good", close behind F** | **okay: worse than A, D and E, better than B, C and F** |

- "B, C and F sound pretty similar, and good" for voices. The film scene matched the voice.
- With a voice over music, like a music-heavy podcast, G won against E and F.
- Music at 2 times sounds "kinda weird" with every method.

**The clips:** a LibriVox reading, a scene from Tears of Steel, a funk track by Kevin MacLeod, a well
mastered rock song from the owner's collection, and a mix of the reading and the funk.

## What was measured

There are two families. **Overlapping short pieces** (Sonic, Apple's time domain, atempo) keeps
consonants and drum hits crisp but can double them or make held notes waver. **Rebuilding the sound
from its frequencies** (Signalsmith, Bungee, Apple's spectral method) keeps held notes steady but
softens attacks, which is what ruins voices.

How far the notes are from the original, in dB (55 Hz to 5 kHz, twelfths of an octave, smaller is better):

| | Funk 0.75 | Funk 1.25 | Funk 1.5 | Rock 0.75 | Rock 1.25 | Rock 1.5 | Voice 1.5 |
|---|---|---|---|---|---|---|---|
| Sonic 65 Hz | 3.23 | 2.86 | 3.62 | 3.30 | 3.09 | 3.59 | 1.93 |
| **Sonic 40 Hz** | 2.36 | 2.05 | 2.89 | 1.74 | 1.55 | 2.24 | 1.99 |
| Apple time domain | 3.11 | 2.41 | 2.85 | 2.97 | 2.63 | 3.11 | 1.86 |
| atempo | 2.30 | 1.47 | 2.23 | 1.99 | 1.39 | 2.05 | 1.76 |
| Bungee | 2.04 | 1.19 | 1.99 | 1.46 | 1.08 | 1.58 | 1.94 |
| Signalsmith | 2.04 | 1.02 | 1.78 | 1.77 | 1.01 | 1.45 | 1.58 |

- How sharp attacks stay, against the original: 0.9 to 1.2 for the first family, 0.6 to 1.0 for
  Signalsmith and Bungee.
- **No measurement agreed with everything the owner heard.** By this table Signalsmith should be best
  for voices and atempo good for music. Trust ears first.
- Sonic at 65 Hz is bad with music because a bass note's cycle is longer than it looks for, so it cuts
  in the wrong places. Below 40 Hz music measures a little better still, but the voice gets worse.
- SoundTouch at its own setting and with longer pieces was measured, not listened to. It was no
  better than Sonic at 40 Hz, and it's LGPL, so it would be one more library to ship.

| | Adds | Processor at 1.5 times, stereo | Licence | Systems |
|---|---|---|---|---|
| Sonic 40 Hz | about 5 KB | 0.2% of a core | Apache 2.0 | all |
| Apple time domain | nothing | 0.1% | part of macOS | Mac |
| Signalsmith | about 30 KB | 0.5% | MIT | all |
| Bungee | about 48 KB | 0.4% | MPL 2.0, with Eigen and PFFFT | all |
| atempo | a few KB (a guess) | 0.1% | LGPL, in FFmpeg | all, after adding it to every FFmpeg build |

Measured on an M-series Mac Studio. Rubber Band is GPL, so it was never an option.

**To repeat it:** render each method at 48 kHz stereo, line the results up by their loudness curve, give
them the same overall loudness, and compare them without names. The small programs and the notes on
which song was used are in `.taskmaster/local/speed-trial/` on the owner's Mac.

## How it looks and behaves

- **The bar:** arrows on both sides of the number, right of the transport, like a video editor's shuttle
  control. The number is in the accent colour when it isn't 1×. Without room, only the number stays.
- **The number** opens a list at once: 0.5, 0.75, 1, 1.25, 1.5, 1.75, 2, 3 and 4 times, with the heading
  "Speed (double-click for 1×)". A double-click sets 1× and closes the list.
- **Playback > Speed:** Slower, Faster and the same list.
- **Keys:** Shift+, and Shift+. (`<` and `>`), as on YouTube. J, K and L are free, but they mean one thing
  in video editors and another on YouTube, so they're left alone.
- **The next file:** the speed stays until it's changed or Blaze quits, and is never saved. Songs start
  at 1×. Podcasts and audiobooks count as spoken, by their genre or an `.m4b` name.
- **Live Photos** always play at 1×.
- Above 1× the picture skips frames that would never be seen, and more when decoding can't keep up. The
  sound stays on time.

**Maybe later:** Signalsmith as a choice for music. Not planned: shortening the silences in podcasts, as
Overcast's Smart Speed does (the owner likes it there, but it's too niche for Blaze).

## Handoff

**2026-12-25 (Rowan):** built on all three systems.

- **Sound:** `blaze-decode/src/speed.rs` is the port of Sonic, checked against the C program on five clips at seven
  speeds. `paced.rs` sits between a decoder and the speakers and remembers five seconds, so that a new speed starts
  from what is heard, not after what waits in the queue. `SessionAudioPlayer` (through the bridge), `wasapi_audio.rs` and
  `video_audio.rs` use it. AVPlayer gets its own rate with `.timeDomain`.
- **Picture:** `SessionClock` runs at the speed. When it changes, the picture waits for the sound to start again, 250 ms
  at most. `video_producer_loop.rs` leaves frames out: 60 a second from 2x up, late ones, then frames no other needs
  (FFmpeg), then it jumps to a later keyframe. Measured on an M-series Mac Studio with a 4K HEVC 10-bit film at 60 frames
  a second (`opt_in_fast_playback`): 60 pictures a second at 1x to 4x, 6 ms late at most. Without leaving any out, 4x in
  software was 640 ms late at the median.
- **Checked:** the Mac's bar, keys, MP4 and MKV on macOS 15 (4.0 s of film in 2 s at 2x, 8.1 at 4x), the clicks and the
  double-click on macOS 15 and 27, and on Linux with a mouse and recorded sound (a 440 Hz tone stays 440.0 Hz at 1.5x and
  4x, without gaps).
- **Owed:** Windows on a real PC (films with FFmpeg's and Media Foundation's sound, a song, the bar, Playback > Speed), 0.5,
  3 and 4 times by ear, a 4K film at 4x on a slower computer, headphones that go to sleep.
- **Not done:** the opt-in sample buffer route on the Mac (`PB_SAMPLE_BUFFER=1`) ignores the speed. Tracker modules go
  through Sonic like any song, though libopenmpt could play them faster without it.
