# Karaoke with graphics (CD+G), task #418

JD, 31 December 2026: play `.cdg` files with their audio, in any format though mostly MP3, and the same pair inside an archive, mostly ZIP. For 0.12. The format is read by
[`blaze-cdg`](https://github.com/fullspecsystems/blaze-cdg) (MIT, no dependencies, no unsafe code), which also repairs scratched rips with the disc's own parity. Rach owns that crate.

## The idea

**The song is the item, and the `.cdg` is its picture.** Blaze has a place for a song's cover already, with zoom, full screen, thumbnails and an entry in the list. With a `.cdg` beside
it, the cover is the karaoke picture, and while the song plays it moves with the music.

| What | How | Where it exists already |
|---|---|---|
| Which files belong together | The same name with another ending, in the same folder or in the same folder of the archive, whatever the capitals | `sidecar.rs` for subtitles: pure rules over a list of names |
| Before it plays, in thumbnails and in the list | A picture from the song, not the empty screen at 0:00 | a song's cover, `blaze-decode` |
| While it plays | The song's own clock, asked with every frame, draws the picture for that moment. A jump or a pause needs nothing extra | `ActiveAudio::place_now`, as tracker modules use it, and `present_anim_frame` for the way to the screen |
| Room | The whole photo area, as for a film. No waveform and no card | `song_room` |
| Opening the `.cdg` itself | Goes to its song. Without a song it's a silent picture that can be played | `open.rs` |
| Moving, copying, renaming | The `.cdg` goes along, as an `.srt` does. With All Files on, exactly what's selected (#414) | `quick_sort.rs` |

## Rules

- **Nothing on disk.** The graphics stay in memory, and a repaired file is never written.
- **A limit before reading.** A `.cdg` can be anything. Its size is checked first, and an entry of an archive is unpacked up to that limit only. The file is read on a worker, for the song on
  screen, never for one that somebody only goes past.
- **The picture is drawn when it changes,** and not more often than the display shows it. A paused song costs nothing.
- **Public repo:** no real song, no name of one and no picture of one. Tests use graphics made with the crate, or its own demo song if its words may be used.

## Open questions

**Answered by Rach on 31 December, who counted about 27,800 real files:**
- *Shape:* square pixels, drawn without smoothing. 300x216 and 4:3 differ by 4 %.
- *Timing:* packet 0 at 0:00, 300 packets a second, all of it by the song's clock and its length. The graphics of half the songs end within 0.05 s of the audio. About 5 % end 7 s or
  more before it, up to 30 s, so the last picture stays. Whether the starts line up hasn't been measured.
- *The pair:* the same folder and the same name in 27,758 of 27,803. 12 differ only in spaces or punctuation. 33 have no audio that fits: those play without sound, and Blaze doesn't guess.
- *ZIPs:* one pair each is the custom, with endings in any capitals. Several in one work by the same rule.
- *Size:* 107 KB to 4.2 MB. A CD of 80 minutes would have 35 MB, so 40 MB is the limit.
- *First picture:* the fullest one before most of it is wiped for the words, within the first minute. The crate will have it, and a slower repair for worse damage, to be swapped in while
  the song plays. Until then `d5c4599` stays pinned.

**Decided by JD on 31 December:**
- *A ZIP with a karaoke song in it is a song.* In its folder it's treated like an MP3, as working KJs keep them that way and nearly all karaoke software plays them so. Blaze reads the
  table of contents for that. The card of any other archive lists what's inside, from the same look (#419).
- *Delete takes both files,* as with a Live Photo. Deleting only a `.cdg` leaves the song.
- *The demo song "Copilot"* may be used for tests. It's JD's own.

**The rule for a karaoke ZIP (Rach's and mine):** what a Mac leaves behind doesn't count (`__MACOSX/`, names beginning with `._`). Exactly one `.cdg` and one song are a pair, whatever
they're called. Two or more pairs are an ordinary archive, in which each pair goes by its name. One `.cdg` with several songs goes by the name, or it's no karaoke.

**The controls** come and go as for a film: they'd cover the words.

## Order

1. **Core:** find the pair, read it with a limit, a picture for a moment. Tests with made-up graphics.
2. **On screen:** the first picture, then the moving one, in a folder and in an archive.
3. **Around it:** opening a `.cdg`, thumbnails, the list, Details with what was repaired, files that go along.
4. **Every system:** the Mac, Windows, Linux, and file types for `.cdg` where Blaze offers them.
5. **Real files:** Rach's hard cases, read only.

## Handoff

- **31 December 2026 · Rowan.** Plan written after reading the crate at `d5c4599`. Rach has been asked. 
- **31 December · Rowan.** `karaoke.rs`: the pair in a folder and in an archive, read with a limit, and the first picture by Rach's rule. In 100 real songs all pairs were found, and 34
  had damage that the parity put right. Reading one from the file server took 130 ms, and the rest a few.
- **31 December · Rowan.** It plays: title, whole window, the song's own clock, controls as for a film. Seen on Linux with the demo song and a silent soundtrack. `blaze-cdg` 0.2.0 is in:
  the title is the crate's now, and a damaged song plays at once while the better one is worked out, stopped when somebody goes on. Next: ZIPs as songs.
- **31 December · Rowan.** A ZIP with one karaoke song is a song in its folder: title, playing, details, small picture in the browser. `ItemSource::song_inside` says so without touching a disk once a worker has
  looked (`PackedSong::look`, the table of contents only, 64 entries at most, never a file that's only in the cloud). `SongFile` goes through it, so everything about the music follows. For everything done with
  files the item stays the ZIP. Seen on Windows by Ember (playing from a folder), and the words still to be compared with real sound. **Next:** a `.cdg` opened by itself, Delete for both files, raw `.bin` rips
  (#420), then disc images (#421).
- **31 December · Rowan.** Raw `.bin` rips play (#420), and `.iso` images and `.bin` with raw sectors open like archives (#421). Whoever lists a folder looks into a `.bin` once (`scan::lets_in`), and `RawBin::known`
  answers everybody else without a disk. A rip is served as a WAV and a `.cdg`, so nothing else had to learn about it. **Next:** a `.cdg` opened by itself, Delete for both files, the lists in the Open dialogs
  (`.iso`, `.bin`, `.cdg`), changelog and website, then the card with the contents (#419).
- **31 December · Rowan.** A `.cdg` opens by itself and plays silently (`AudioContainer::Cdg`, `karaoke::silence`). Beside its song it isn't listed, in folders and archives, and whoever opens it gets the song.
  Delete takes both (`live_pair::other_half`), moving and renaming take it along like lyrics. Details have a Karaoke section with the condition of the graphics.
  **The words are in time:** picture and sound recorded together in the Linux container, with the sound of JD's karaoke video, whose pictures match the `.cdg` to 10 ms. Karaoke came 40 ms after the sound (90 ms in
  another run), and the same video as an ordinary film 70 ms, so that's the container. A loud and clear check on a real computer by ear is still to be done.
  **Left:** the Open dialogs' lists for `.iso` and `.bin`, `.cdg` as a file type on Mac and Windows, changelog, website.
