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

For Rach: the picture's shape (square pixels or 4:3), how well the first packet meets the first sample, odd pairs in real collections, ZIPs with several songs, the biggest real file, and a
cheap way to a good first picture.

For JD, with pictures: whether the bar with the controls behaves as for a film, whether a song from a ZIP with only that song in it begins by itself, and whether Delete takes both files,
as it does with a Live Photo.

## Order

1. **Core:** find the pair, read it with a limit, a picture for a moment. Tests with made-up graphics.
2. **On screen:** the first picture, then the moving one, in a folder and in an archive.
3. **Around it:** opening a `.cdg`, thumbnails, the list, Details with what was repaired, files that go along.
4. **Every system:** the Mac, Windows, Linux, and file types for `.cdg` where Blaze offers them.
5. **Real files:** Rach's hard cases, read only.

## Handoff

- **31 December 2026 · Rowan.** Plan written after reading the crate at `d5c4599`. Rach has been asked. Nothing is built yet.
