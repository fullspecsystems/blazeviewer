# Apple Photos library: plan (task #88)

> Status: **stages 1 to 3 are the first release, Mac only (owner, 2026-12-23).** Stage 1 is built, see
> the Handoff. Approved after four Codex reviews and a prototype.
> A photo library in a folder stays a closed item (#256): only the menu command opens the Mac's own.

## What the owner asked for

- Open the Photos library and move through it the way Blaze moves through folders, with albums as
  the folders.
- See the metadata. Later, search it (#205).
- While moving, whatever is on the Mac. **On stopping, iCloud's middle-sized picture. The full
  picture only when the photo is used**: zooming, playing a Live Photo, changing how it fits.
- A stuck iCloud download must never hold Blaze up. Better than Apple's own apps, if we can.
- Don't fill the disk.
- Windows and Linux too, as far as that's possible.

## The short version

1. **PhotoKit first, on the Mac.** It's documented, handles iCloud, follows format changes by itself
   and is the same on iPad and iPhone. Since macOS 27 it also gives captions, keywords, original
   file names and ratings.
2. **Our own reader second**, behind the same albums and screens: read-only, for libraries on other
   drives, old or second libraries, and Windows and Linux. It can't download from iCloud, and its
   database knowledge needs upkeep (26.1, 27.0 and 27.3 each renumbered a table).
3. **Nothing in Blaze ever waits for Photos.** Pictures come through a separate fetcher that can
   lose, delay or repeat an answer without holding anything up. A prototype shows it on the real core.
4. **View only at first.**

## What we know

From Giz's measurements on macOS 27.2.1 with Optimize Mac Storage on (one Mac, one evening) and the
research of 2026-12-22. Details are in task #88.

| Fact | How sure |
|---|---|
| 256 px pictures: about 6,000 a second from 8 background threads (p50 1.3 ms, max 5 ms), 925 from one | Good |
| A 256 px picture is almost always there. One photo among many thousands had none, a few were smaller, and 2 videos in 1,000 had none | Good |
| Asking for a size that isn't there gives 64 px and error 3164, not the next best. 512 px is missing for about half | Good |
| iCloud keeps a middle picture of about 3.1 MP (2048×1536) and a small one of about 0.17 MP | Medium, 2023 recordings |
| PhotoKit only takes a wanted size. Which file it downloads for that is its own choice | Certain (headers) |
| For a 2560×1664 box, 6 of 21 iCloud photos brought the full file. For 1024×1024, 0 of 6 | Good, small sample |
| Screen-size picture from iCloud: 0.31 to 1.03 s, median 0.46 s | One connection |
| Photos keeps full files it downloads for us, for at least 2 hours. No public way to let one go | Eviction unknown |
| iCloud videos stream through an `AVPlayerItem`. A 4K one arrived as 1080p | 4 clips |
| Answers sometimes never come for iCloud photos | Reported by several apps |
| Listing a large library takes about 0.1 s, plus 0.35 s for date, size and kind. Albums: milliseconds | Good |
| Caption, keywords and file name: 0.25 ms a photo with prefetch, on one thread | Good |
| PhotoKit can't filter by caption, keyword, file name or edits: it throws an exception that ends the app | Good |
| Searching those texts ourselves in memory: about 30 ms | Good |
| Without a sort the whole library comes in no useful order. An album's own order is right as it is | Good |
| Whether an original is on the Mac: 4.4 ms a photo, without a download | Good |
| Reading the live database with `immutable=1` misses recent changes | Certain |

## How it behaves

### Three sizes

- **Quick:** about 256 px, already on the Mac except for a rare few. Read synchronously on a few
  background threads of the fetcher's own.
- **Middle:** the largest size that reliably comes without the full file. Q3 sets the box, and it
  starts at 1024 px until we know better. It's a best effort, not a promise: Photos may still fetch
  a full file, and the guide says so.
- **Full:** the photo at full size **with its edits**. Never the version from before the edits:
  that could bring back someone who was cropped out. `PHImageRequestOptions.version = .current`
  everywhere.

### Which size, when

| Moment | Shown | iCloud used |
|---|---|---|
| A navigation key is held, or tapped quickly | Quick | Never |
| Stopped for 250 ms | Full, if the photo's file is on this Mac | Never |
| Stopped for 500 ms (250 ms for someone looking carefully, or with 50 GB free) | Full | Yes |
| Full is here, and the next photo's file is on this Mac | The next photo's Full, ahead of time | Never |
| Full is here, and the next one is likely to be looked at (below) | The next photo's Full, ahead of time | Yes |
| Full isn't here after 2 s, or failed | Middle, until Full comes | Yes |
| Conserve disk space | Middle, and Full only on use | Yes |
| Less than 16 GB free | The largest that's on this Mac | Never |
| Zoom in, change Fit/Fill/100%, Copy, Export, Text | Full | Yes, with progress |
| Stopped in the 100% view | Full | Yes |
| Play a Live Photo | Its video, then Full | Yes, with progress |
| Play a video | The stream | Yes |
| Slides of 3 s or more | Full, and the next one ahead | Yes |
| Slides of 1 to 3 s | Full if it's on this Mac, or Middle, and the next one ahead | Middle only |
| Faster slides | Middle for the next ten or so, from what's on this Mac | Never |
| Moving on | Unfinished requests are dropped | |

- The step in between goes when the whole photo comes quickly (the owner, 2026-12-23, after trying it).
  Measured by Giz: 2 to 3 MB take 0.6 to 1.2 s, 28 MB take 2.7 s, Middle about 0.5 s.
- **Loading ahead** (the owner, 2026-12-23). The setting **Photos from iCloud** has three choices (`Downloads`):
  - *Conserve disk space*: Middle for everything, Full only for a photo someone uses.
  - *Automatic*: the next photo's Full comes ahead with 50 GB or more free, or when someone is looking carefully:
    2 s or more on two of the last three photos, so one skipped photo doesn't stop it (`LibraryFetch::careful`). In
    a slideshow of 3 s or more a slide too, but below 50 GB only for an hour after the last key, click or movement.
  - *Full quality*: always the next three.
  - Below 16 GB free none of them downloads anything by itself.
  - A file that's on this Mac already comes ahead in every mode: it costs a read of some 4 ms.
  - Only once the photo on screen has its place in memory, and never at the cost of the nearest photos' pictures
    (`library_room_ahead`). Never a video. A download that's under way when someone arrives goes on.
- Going back shows what's still in memory at once.
- A small sign shows that a photo isn't at full quality yet, and turns into the loading pie while
  something is really arriving.
- **A slide never waits for a better picture** (the owner, 2026-12-23, after slides of 0.1 s stuttered). Its time
  starts when any picture is up. When it's over, the slide goes, and what was loading for it is dropped.
- **Nothing better is downloaded while someone moves fast:** not while a key is held, not within 250 ms of a key
  press, and not for slides under 1 s. What's on this Mac may be prepared all the same (`Want::Local`).

### When iCloud is slow, stuck or gone

- There's always a picture. If even Quick doesn't come within 100 ms, a plain card with the photo's
  date takes its place, so the next key works. Any picture replaces the card when it arrives, Middle
  included: it doesn't depend on Quick.
- After 5 s without a sign of life: the pie stops, and a message says "Waiting for iCloud…". Once, until something
  arrives again (`Trouble`).
- After 20 s without one: that request is dropped and asked again after 1 s, then once more after
  a minute. After that only on the next visit, or with Refresh, which starts every photo over. Any progress restarts the 20 s, so
  a slow connection isn't cut off. Q3b checks these times against a throttled connection.
- When nothing better than the small picture came, or someone zoomed in and Full failed: "Couldn't load the full
  photo from iCloud". Once, as above.
- Offline or in Low Data Mode: nothing is fetched by itself, whatever the setting, and that's said once. On a
  metered connection, such as a phone's hotspot, Automatic does what Conserve does, and Full quality goes on
  (`Connection`, from `NWPathMonitor` in `blaze-photos/src/connection.rs`, because PhotoKit's own check seems to
  skip requests like ours). When the connection gets better, the photo on screen gets what it missed. Using a photo
  still tries.

### Opening

- The File menu gets **Open Photos Library**, and the library's card gets **Open** (Enter).
- macOS asks for permission only then. Refused or restricted: the card says so and offers the right
  page of System Settings.
- PhotoKit opens the Mac's own (system) library and doesn't say which file that is. Until Q1 is
  solved, only the menu command opens it, and the card points there. We never open the system library
  when someone clicked a different one.
- After a big macOS update, Photos may have to upgrade the library first. Then: "Open Photos once to
  finish updating your library" (Q8: how macOS reports that).

### Moving around

First release: **All Photos, Favorites, Albums** (folders and albums, as arranged in Photos).
As in Photos, someone's own come under
an **Albums** heading, which starts open, and the library's own under **Media Types**, which starts closed (the owner
chose this from four drawings, 2026-12-23). A click anywhere on a heading folds it up, and it stays that way. Each media
type shows how many there are. Media Types comes last, so that Next Album goes through someone's own albums first. Then: Years ▸ Months, shared albums.

- Each album opens as its own deck. A photo can be in several. Next and Previous Folder go to the
  neighbouring album, Open Parent goes up, and from the top back to the library's card.
- All Photos goes by date taken, sorted by us (PhotoKit's own order is by date added), with a
  tie-breaker, since some photos share a time. Albums keep
  their own order and aren't sorted.
- An empty album shows an empty album, not the previous one.
- Kinds of album we don't know are left out rather than guessed: macOS already returns some that
  aren't documented.
- Coming back to an album returns to the photo you left, until the library is closed (memory only).
- **P or Enter goes into a burst**, as into an archive (the owner, 2026-12-24), and P leads out again. See the Handoff (#289).
- Bursts show their chosen photo, as in Photos. Measured on macOS 15.8 (2026-12-24, five made-up pictures with a camera's
  burst mark): **deleting the one that's shown deletes the whole burst.** macOS says so: "delete 5 photos? Delete 5 photos from this
  burst?" Favorite, adding to an album and a saved rotation are about the one shown only. Not tried: a burst in which someone
  has picked favorites. The thumbnail and Details give the number (#280).
- Hidden photos are never shown. A photo that's hidden or deleted elsewhere while the library is
  open leaves the deck, and its picture leaves memory. Added photos join with the next step, and the list of albums keeps up by itself (`library_news`, 2026-12-23).
- Random, slideshow, compare and thumbnails work as in a folder. Thumbnails use Quick.

### One Blaze, two kinds of places

The owner asked (2026-12-23) whether Blaze needs a mode of its own for a photo library, since Blaze is about
files and a library isn't. Proposal: **no mode to switch.** Blaze opens a place, a folder or a library, and what
differs follows from the place. The keys and the way of moving stay the same.

| | In a folder | In a photo library |
|---|---|---|
| Next, Previous, Random, zoom, fit, rotate on screen, compare, slideshow, fullscreen, panels | | The same |
| Left panel | Folders | Albums. Thumbnails are the same |
| Next Folder, Previous Folder, Open Parent | Folders | Albums, All Photos (built) |
| First photo and order | By name | Oldest first and opening at the newest, albums in their own order (built) |
| Title | File name | File name if there is one. Otherwise the date, with the album under it |
| Quick Sort keys | Move or copy to a folder | Add to an album |
| Trash | To the Trash, with Undo | "Delete from Library": every device, macOS asks, no Undo in Blaze. In an album, taking it out of the album is the other choice |
| Delete Immediately | Without the Trash | Not offered: an app can't skip Recently Deleted |
| Save Rotation | Into the file | As an edit in Photos (#258). Until then, not offered |
| Copy, Copy Text | The file | Fetches the original first (built) |
| Export | The file | Fetches the original first (stage 3) |
| Describe, Ask | The setting | The same setting, whenever someone asks (#295). Not by itself |
| Details | Path, file facts | Kind, date, favorite. No path (built) |
| Show in Finder, Copy Path | | **Show in Apple Photos** (the owner's wording, 2026-12-23) in place of Show in Finder: Photos' `spotlight` command shows a given `media item`. It goes through Apple events, so macOS asks once, and the app needs `NSAppleEventsUsageDescription`. Copy Path isn't offered |
| Include Subfolders, Show Archives | | Not offered |

Menus leave out what makes no sense, or show it greyed out where its place in the menu matters. They don't
answer with a message. One function in the shared core says what kind of place is open and what works there, so
both apps agree.

**Opening it.** File ▸ Open Photos Library, and a third button on the open screen, under Open File and Open Folder
(the owner's idea, 2026-12-23), only on a Mac. A Mac can have several libraries, but one of them is the System
Photo Library, and that's the only one PhotoKit opens. So there's nothing to choose. The first time, macOS
asks for access.

### Disk space

- Full for each photo someone rests on: about 4 GB for 1,000 photos that are only in iCloud. Photos keeps
  every one that arrives, also when it's streamed through `PHAssetResourceManager` (4 of 4, Giz). Cancelling
  one saves nothing: it still takes its full size, and sometimes comes anyway.
- Nothing by itself with less than 16 GB free on the disk with the home folder (`blaze-photos/src/space.rs`).
  A library on another disk isn't covered until Q1 is solved. Counting the fullest disk would stop everyone
  with a Time Machine disk, which is nearly full by design.
- At 4 s a slide and 4 MB a photo, a slideshow downloads some 4 GB an hour. Hence the hour.
- **What macOS does with these files:** [icloud-photos-storage.md](icloud-photos-storage.md) (researched 2026-12-23, not
  tried on a full disk). In short: with Optimize Mac Storage on they can be cleared, but only once the disk is
  nearly full. macOS starts at about 12.3 GB free and stops at about 15 GB, so our brake is at **16 GB**, not
  the 9 GB of before (the owner, 2026-12-23). If the disk does fill up: [photos-disk-recovery.md](photos-disk-recovery.md). No limit of our own ("use at most 20 GB") can be kept, because the files are Photos' and not ours.

### Details

| Row | Needs |
|---|---|
| Date taken, size in pixels, kind, duration, favorite, coordinates, albums | macOS 14 |
| Date added | macOS 26 |
| File name, caption, keywords, rating | macOS 27. Before that the name only, photo by photo |
| Camera, lens, exposure | The full file, once it's in memory. Details never downloads it by itself |

No place names: PhotoKit doesn't give them, and looking them up would send coordinates to Apple.

## Architecture

### One fork, near the top

`request_prefetch` works out which photos matter, as today. Then, for a library source only, it hands
that list to the fetcher and gives the decode pool nothing. Folders and archives stay on their path,
line for line. A library photo reaches a decode worker only when its full file is already in memory.

### Portable parts

- **`ItemSource`**: new methods with defaults: `remote()`, `stable_id(i)`, `declared_kind(i)`,
  `logical_size(i)`, `decode_hint(i)`. For a library `bytes(i)` returns a full file held in memory,
  otherwise an error at once.
- **`PhotoProvider`**: `access`, `collections(parent)`, `items(collection)`,
  `start(token, id, size, network, sink)`, `cancel(token)`, `details(id)`. Two implementations:
  PhotoKit, and later our reader. `start` and `cancel` don't wait, and `start` may answer before it
  returns, so **Blaze makes the token first**.
- **`library_fetch.rs` + its `app_core_impl` half**: what runs, what arrived, the stall clock, the
  retries. Rules the prototype settled:
  - A request belongs to one deck. A new deck, or a photo that has to go, ends every request and
    forgets everything, before any answer is read.
  - An answer whose token isn't running is ignored: late, double or cancelled.
  - A rough first answer ("degraded") fills an empty screen and nothing else, and ranks below Quick, so
    a real Quick still replaces it. The request goes on. A final answer no larger than Quick is a failure.
  - Closing the library ends its fetcher in the same step, or it asks for a folder's photos by number.
  - What someone did to a photo (used it, saw the card, ran out of tries) lasts for that visit only.
    Out of tries means none until then, however many hours pass. Under a card, the zoom is still the
    last photo's and doesn't count. A resize needs the card again.
  - Dropping a request frees its place at once, whatever Photos does with the cancel.
  - What a photo has is what was really uploaded and is still in the ring. Evicted means ask again.
    Refused is a failure with a wait, for Full as well, not a reason to ask at once. Full isn't
    downloaded when the ring couldn't keep it.
  - Sizes only go up. Middle travels as "a real picture, still smaller than wanted", which the
    upload path already improves in place. Only Full uses the Original slot, and it goes on screen when
    it arrives, not at the next zoom step.
  - Separate limits for Quick and network requests, and one memory limit over full files, waiting
    pictures and conversions.
  - Every deadline sets its own wake-up. An answer wakes the host. Nothing polls.
- **`library_tree.rs` + its half**: a lazy tree keyed by collection id. `TreeTarget::Collection(id)`.
  A collection context (parent, neighbours, path, empty) handled before the archive branches.
- **Commands that need Full** (Copy, Export, Text): the command keeps the photo's id, shows progress,
  finishes for that photo even if you moved on, and can be cancelled.
- **`FakeLibrary`** for tests: fast, slow, stuck, stuck after progress, failing, answering twice,
  late or before `start` returns, changed, revoked, 200,000 items.

### Mac parts

- **`blaze-photos`** (new crate, macOS only for now) over `objc2-photos` 0.3.2. A small test program
  with listing, requests, cancelling, albums and keywords builds, and grows by about 35 KB. PhotoKit is
  the same on iPhone and iPad, so the crate hands over `CGImage` or bytes and keeps AppKit to the one
  place that unwraps an `NSImage`. Two gaps in the bindings: `addedDate` is wrongly non-null, and
  macOS 27 properties need a runtime check and `msg_send!`.
- Full comes as data (`requestImageDataAndOrientation`, `.current`) through our own decoders, so HDR
  and colour are as for a file. Middle asks for `preferHDR` when the screen shows HDR (Q7).
- `requestImage` answers on the main thread, sometimes at once and more than once. The handler only
  passes the image on. Conversion to our pixels, colour space and peak included, happens on a worker.
- Only filters from a fixed, tested list: date, favorite, kind, subtype. Anything else can end the app.
- Load the framework when a library is opened, not at launch.
- Change and availability observers from the first release: hidden or deleted photos, permission,
  ejected drive, switched library.
- Swift keeps the permission question and `requestPlayerItem`. `NativeVideoPlayer` already takes any
  `AVPlayerItem`. It must let go of the item on moving on: a paused one kept downloading.
- `NSPhotoLibraryUsageDescription`, and the `com.apple.security.personal-information.photos-library`
  entitlement. The app has no entitlements today, so signing, notarizing and updating all need a trial.

### What has to change in today's code

| # | Today | Change |
|---|---|---|
| R1 | `bytes()` blocks a decode worker and can't be cancelled | The fork above |
| R2 | Stopping requests the full file of the photo and both neighbours | The fork above |
| R3 | Anything smaller than the screen counts as unfinished: endless pie, 120 wake-ups a second | For a library the fetcher says what's still coming |
| R4 | Details reads the whole file on the main thread | Provider rows, on a worker |
| R5 | `name()` is file type, identity and folder at once | `declared_kind`, `stable_id`, `decode_hint`. The name is only shown |
| R6 | Thumbnails, Text, Copy and Export read the file through `bytes()` | Thumbnails use Quick. The rest wait for Full |
| R7 | No path means "read the whole video into memory", and posters are retried every tick | Library videos go only to the player item. No FFmpeg fallback, probe or poster read. A frame for Describe comes from the player (#295) |
| R8 | A changed deck is rebuilt, which stops playback | A photo that has left is skipped at once and leaves the deck with the next step, so what's on screen isn't touched. New photos join with the next step, read ahead of time. Edited ones still need Refresh |
| R9 | 100%, pan limits, compare and Details take their size from the loaded picture | One logical size per photo, from the asset, separate from the texture |
| R10 | Fill and 100% show only the Original slot | They show the best there is, then Full |
| R11 | Keys wait until the target has been shown | The plain card after 100 ms |
| R12 | The first picture is decoded on the main thread, in the core and again in both hosts | A library opens through the fetcher |
| R13 | An empty deck can't be installed | An empty-album state |
| R14 | The compare pin is second in the list of wanted photos | It isn't the "next photo" |
| R15 | The Thumbnails panel asks for photos far from the one on screen | Its own place in the fetcher, after the display |
| R16 | `present_failed` says "decode error" | The card has its own words |
| R17 | Live Photos need a file beside the photo, and are prepared on dwell | A library route, only on Play |

### Privacy

- Blaze stores nothing: no ids, position, list or change token. `last_folder` isn't touched.
- What Photos downloads stays in the Photos library. The guide says so.
- Describe (#295): where a picture goes is what the person has set, for the library as for folders. The owner,
  2026-12-24: "The whole point of that feature is that you have control over how it works and only send it
  where you want." The first version left it out, from a caution of mine that nobody had asked for. It uses
  Middle, so no original is downloaded for it. The prompt has the same facts as for a file: name, date, camera and
  place, the last as a name in place of coordinates.
- Automatic descriptions stay off for the library, whatever the folder setting says, until there's a switch
  for it. That needs a mockup first.
- Closing the library or quitting frees everything held in memory.

## The prototype (2026-12-22)

A throwaway copy of the core with a fetcher (about 470 lines, plus about 55 in existing files), a
made-up library and a renderer that remembers what's really on screen. It's kept outside the repo
(`.taskmaster/local/photos-prototype.patch` on the owner's Mac). The core's existing tests still pass,
and so do 32 new ones:

- With every download stuck, 1,000 taps show 1,000 photos, and no download starts while tapping.
- Holding a key uses only Quick. Resting fetches Middle for that photo and the next, once each.
- With no answers at all, or one stuck photo between good ones, the next key works every time, also
  after a resize.
- Another album's late answers never show up. Late, double, rough and tiny answers do no harm.
- Zoom, Fill and 100% fetch that photo's Full and it really gets on screen, also when the GPU can't
  make a smaller one from it. A slideshow never fetches one.
- A full ring, a refused upload, eviction, going back and resizing neither lose a picture nor ask
  over and over.
- A host that sleeps between events still gets its picture and notices a stuck request.
- 4,000 random sequences of 60 keys, holds, zooms, resizes, album changes, refusals and odd answers:
  the photo on screen is always the right one, a key always works, and once the library is well the
  next visit gets the picture it should.
- A whole frame takes 15 to 18 µs (p50) with a new photo each time, no more for 200,000 photos than
  for 1,000. Pictures there are empty, so this says nothing about uploading.

Five faults put in on purpose were each caught by at least one test. Codex found faults in the first
two versions, and the third answers them. It doesn't cover PhotoKit itself, real pixels and colour,
thumbnails, removing one photo, commands that wait for Full, or either app's window. While a new
album or folder loads, the last picture stays up, as it does for folders today. Stage 1 starts again
from these tests, not from the code.

## Stages

1. **Foundations, nothing visible.** First the path from a request to the screen, with the made-up
   library and the recording renderer. Then logical size, ids and kinds, thumbnails, both hosts.
   *Done when:* the list above holds, and ordinary folders measure the same as a baseline recorded
   before the first change (held keys, taps, resize, compare, memory; p50/p95/p99, same Mac and
   build), on Mac and Windows.
2. **Look around (Mac).** Open, permission, All Photos, Favorites, Albums, photos, thumbnails, the
   sizes table, failures, observers, basic Details.
   *Done when:* it holds up with and without all originals on the Mac, offline, throttled, and with
   permission taken away. Gate: Q2 and Q3 answered.
3. **Videos, Live Photos, Years and media types, Text, Export.** Stages 1 to 3 are the first release, on
   the Mac.
   Loop, Bounce and Long Exposure play as Photos plays them, or show the still. Edited, slow-motion and
   cinematic videos play as edited.
4. **Search**, as part of the larger search project (#205), not of the first Photos release. In memory:
   captions, keywords, names, dates, kinds, albums.
   Captions and keywords need macOS 27. The texts are read in the background after the first search
   (a few seconds for a large library), then each search takes about 30 ms.
5. **Our own reader**, for other libraries on the Mac and for Windows and Linux. Files and edits that
   are in the library, albums, names and dates, for schema versions we've checked. For an unknown
   version: the photos by date, without albums. iCloud-only photos show the largest copy that's there.
   It writes nothing to the library, not even SQLite's `-shm` file (Q6).
6. **Extras from the database:** people, places, recognized text, camera details without a download.
   They switch off by themselves on an unknown version.
7. **Changing things** (#258). The owner asked for the first three on 2026-12-23, and hasn't said yet in
   which release. Until then the view-only promise in `blaze-photos` stands. In this order:
   - **Add to an album**, with Quick Sort's keys. In a library the slots stand for albums, chosen apart
     from the folders: in Settings ▸ Quick Sort, or by pressing a key that has no album yet. Same keys, menu, message and Undo (which takes the photo out again). It works
     like Quick Sort's Copy: the photo stays in the deck and on screen, so it can go into two albums in
     a row. Nothing is downloaded. Only albums someone made themselves can take photos.
     **New Album…** in that list creates one by name (in the mockup). It comes with this step, after the
     owner's go, and macOS's question must then no longer say that Blaze doesn't change the library.
   - **Delete.** Photos go to Recently Deleted, on every device with iCloud Photos. macOS asks each time,
     once per batch, so marking photos and deleting them together fits better than one at a time. An app
     can't bring one back, so our Undo can't either, and it has to say so. Deleting in an album must say
     whether it means the album or the library.
   - **Save a rotation**, as an edit that Photos can revert. **Built 2026-12-24** (`blaze-photos/src/turn.rs` and
     `draw.rs`, `Change::Turn` in the core). What decided its shape, measured on macOS 15.8:
     - Photos refuses an edit that only changes the orientation tag (error 3302), so the picture is drawn
       anew. It takes JPEG and HEIC only. A camera's photo keeps its format at 90% quality (50 dB, half as
       large again), everything else becomes a HEIC at full quality, which keeps colored text and transparency.
     - Always drawn from the original, with a note of ours saying how far it's turned. Four quarters, or an Undo,
       take the edit out again.
     - Apple's code for Live Photos turns the film (as H.264) but drops the still's HDR. So the still is
       drawn by us over Apple's, with the mark that ties it to the new film.
     - Photos keeps one edit per photo. One that somebody else edited is left alone, and so are RAW, animated
       and spatial photos. Videos can't be saved, as in folders.
     - Our edit loses the depth of a portrait. The original keeps it.
     - The photo on screen stays up, sharp, until the new picture is as good. Tests watch every frame.
   - Favorites.
   To find out: which of these macOS asks about. Apple's documentation says every change, we expect
   deleting and editing only.

## Open questions

| | Question | How |
|---|---|---|
| Q1 | Which `.photoslibrary` is the system library, without another permission question | Giz, headers |
| Q2 | Does Photos ever let downloads go? Does it keep the middle pictures too? | Giz, 2026-12-23 and later |
| Q3 | Sizes delivered for boxes of 1024, 1536, 2048, 3000 and 4000 px, and which bring the full file: landscape and portrait, edited, RAW+JPEG. Are they really sharp at that size, or enlarged? | Giz, after Q2 |
| Q3b | How often progress is reported, and whether asking again beats waiting, on a throttled connection | Giz, after Q2 |
| Q6 | Reading a live WAL database without writing anything | Stage 5 |
| Q7 | Does the brightness jump when an HDR photo's Full replaces Middle | Stage 2 |
| Q8 | What macOS reports when the library needs upgrading, or access is taken away | Stage 2 |

## Owner's decisions (2026-12-22 and 23)

- **All Photos goes from the oldest photo to the newest and opens at the newest** (2026-12-24, #291; until then it was newest first,
  and Space went back in time, which someone who tried it didn't expect). The same for Favorites and the media types. Home and the
  arrow go by date, so they still lead to the newest photo. There's no option to turn it around: `LibraryOrder::NewestFirst` is only
  used by tests.
- **The ends** (the same day): Next and Previous go round at once, everywhere, also when held, and a message says so afterwards
  (`ends.rs`). In a list by date it names the key for the way back. For an hour a list by date stopped first and went round with a
  second press. The owner tried it: "I probably wouldn't prevent a user from navigating", "don't prevent the key from doing its job".
  Order by date added belongs with Sort By (#243): we found no way to read which order someone chose
  in Photos.
- **Resting on a photo brings the full one** (2026-12-23, after a first look around): no step in between
  when it comes quickly, and half a second of rest first, so that passing by costs nothing. This replaces
  the rule of the day before, that only using a photo brings it.
- **The info line says when a photo was taken and what kind of file it is.** Not "Photo".
- **The first release is Mac only** (2026-12-23): stages 1 to 3. Windows and Linux come later, with our
  own reader (stage 5).
- **Search is a project of its own** (2026-12-23), for folders as well as Photos: #205.

## Handoff

- 2026-12-22 (Rowan): draft 1 from the code map, the research and Giz's measurements. Two Codex
  reviews (against the code, against PhotoKit) led to draft 2: edits, best-effort Middle, tokens,
  wake-ups, hidden photos, Describe, the single fork. Draft 3 has Giz's no-download timings and a
  prototype that went through two more reviews. The owner approved stage 1 the same evening.
- 2026-12-22, night (Rowan): **stage 1, first piece, on main.** `blaze-source/src/library.rs` (the deck and
  the held files), `library_fetch.rs` with its `app_core_impl` half and tests, `ViewTransform::logical`
  for the photo's own size, `ItemSource::{remote, stable_id, decode_name, logical_size}`. Nothing in
  the app can open a library yet. Written fresh, with three changes from the prototype: a full file
  is held in memory and goes through the ordinary decoders, a slide waits up to 3 s for its middle
  picture, and thumbnails have their own requests. Middle pictures aren't fetched ahead until Q2 is
  answered. `examples/nav_bench.rs` compares two builds in an ordinary folder: no difference on this
  Mac in 5 runs each. More random days: `BLAZE_LIBRARY_RUNS=2000 cargo test -p blaze-app-core --lib
  nothing_random`.
- 2026-12-22, later that night (Rowan): **most of stage 1 is on main**, all of it invisible.
  - Albums: `library_view.rs`, `library_tree.rs` and their `app_core_impl` half. Next Folder and
    Previous Folder go through the albums, Open Parent goes to All Photos at the photo on screen,
    each album keeps its place in memory. Order and downloads are `LibraryOptions`, not settings yet.
  - `crates/blaze-photos`: PhotoKit through objc2, with separate threads for pictures on the Mac,
    downloads, conversions and cancelling. **It compiles and its pure parts are tested. It has never
    met a real library.** `scripts/photos-check.sh` tries it and prints numbers only. For Giz, after
    the recheck.
  - `app_core_impl/library_file.rs`: Copy and Copy Text fetch the original and finish for their own
    photo. Text, Describe and Export say what they can't do yet.
  - Five Codex reviews of the code, 33 findings, all answered but one (a copy command that finds
    nothing to copy calls off a description's pending copy). About 60 deliberate faults were each
    caught by a test, some only after a new test.
  - Found on the way and fixed, in every deck: photos were decoded twice when a plan was made between
    a decode finishing and its result being received (#257), the strip stopped after 24 tiles until
    someone scrolled, a screenful of broken photos kept the other tiles away, and a slow copy could
    replace a newer one.
  - **Speed in ordinary folders is the same**, on the Mac (3 runs each, the last code of the night) and on
    Windows x64 (Ember, 5 runs each, 89e75271 against 575262ab, before the change to the pool).
  - Items have a kind (photo, Live Photo, video). A video shows its still, only from what's on the
    Mac, and never has its file fetched. Details shows kind, date, length and favorite without the
    file.
  - Still owed for stage 1: both apps' windows, which nobody has seen with a library.
  - Two rules that aren't obvious. Albums share one provider, so request tokens come from one count
    for the whole app. And what a library decides, a test can't see from `displayed_item`: it names
    the photo before its picture is up, so ask the recording renderer.
- 2026-12-23 (Rowan): **photos that leave the library while it's open** (deleted or hidden in Photos, or on
  another device). `PhotoLibrary::{watch, changes, gone}`, `poll_library_changes`, `close_gaps`. The photo
  on screen makes way for the next. Any other only loses its tile, and leaves the deck with the next step.
  In `blaze-photos`, `changes.rs` keeps the books and `watcher.rs` is PhotoKit's observer, which has never
  met a real library either. `scripts/photos-check.sh` now prints how many changes Photos reported and how
  long the slowest took: if every download counts as one, going through them has to stay cheap.
  A sixth Codex review found seven things. Six are fixed. Left alone: the removed photo stays up until the
  next one is there, at most the 100 ms until the card.
- 2026-12-23, later (Rowan): **the Mac app can open the library.** The third button on the blank window, File ▸ Open
  Photos Library (Option+Cmd+O), macOS's question, All Photos, Favorites, albums and folders of albums in the left
  panel ("Albums"), thumbnails, the date as the title with the album under it, an empty album, and what to do
  after Don't Allow. `blaze-mac-ffi/src/photos.rs` asks and opens, `Waker` wakes the frame pump from other threads.
  The panel opens by itself with the library, in a window only.
  - Tried on the test Mac with a pretend library: `src/pretend_library.rs`, in debug builds and with the
    `pretend-library` feature, `BLAZE_PRETEND_LIBRARY=<folder>`. macOS's question comes up there too, unanswered.
    **Not yet with a real library.**
  - Loading Photos.framework costs 0.3 ms at launch (110 runs each), so it isn't put off.
  - **Before a release can have this:** the `com.apple.security.personal-information.photos-library` entitlement in
    `scripts/release-macos.sh`, with a trial of signing and notarizing. Without it a notarized app is refused
    without a question. Then stage 3, and Show in Apple Photos.
  - Still to do in stage 2: the card of
    a library in a folder pointing to the menu, menus that make no sense in a library.
- 2026-12-23, after the owner's first look at a real library (Rowan): it opens, and nothing crashed. Changed since:
  the new rules for Full above, `Want::Here` (is the file on this Mac? 36 of 60 were, at 4 ms each) and
  `Want::Format` (from `PHAssetResource`, without the file), the date in the info line.
  - A review (Codex) found six things, all fixed with tests: an empty album dropped the selection, kept the
    window awake and inherited the last folder. Reopening the library lost sight of hidden photos. Allowing access
    late replaced what had been opened since. No check for a full disk. **Left:** the panel's rows go by number, so
    a click could hit another album if the list changes under the pointer.
  - `scripts/photos-check.sh` ran through on a real library: 36 of 36 pictures had the right shape, 34 the right
    colours, 2 were slightly off (Giz is looking at their colour profiles).
  - For Giz, with the owner's go for each download: `--download 3`, cancelling at 0.2, 0.5 and 1 s, videos.
- 2026-12-23, late morning (Rowan): **videos and Live Photos play in the library.** `CoreEffect::PlayLibraryVideo` names
  the photo, and `LibraryFilm.swift` asks Photos: an `AVPlayerItem` for a video (streamed, as edited), the paired
  film's bytes in memory for a Live Photo. Then the ordinary Mac player takes over. A Live Photo has no movie
  controls and is a photo again at its end. No FFmpeg, no poster read, no probe: there's no file. Photos gets 20
  seconds without a word before it's given up.
  - Not in yet: a video's real codec in the info line, copying a frame, Loop, Bounce and Long Exposure as Photos
    plays them (they show their still or play once).
  - **Show in Apple Photos** is in the File menu, the right-click menu and the toolbar in place of Show in Finder,
    while a library is open (`ApplePhotos.swift`). It runs Photos' own command through `osascript`, so macOS asks once
    whether Blaze may control Photos. **Untried with a real library.** A release also needs the
    `com.apple.security.automation.apple-events` entitlement.
  - Tried on the test Mac with a pretend library: a video plays and pauses, a Live Photo plays once and is a photo
    again. The request to Photos itself (`LibraryFilm.swift`) has only been compiled.
  - The Mac's menus say Previous Album, Next Album, All Photos and Show Albums in a library, and grey out what makes no
    sense or doesn't work there yet (`MenuBar.syncPlace`).
  - **Export and Text work on library photos.** Both read the file that resting on a photo brings. The Export panel
    fetches it at once if it isn't here, whatever the setting: opening the panel is asking for that photo. The
    Text tab only looks on this Mac, because it can stay open for a whole evening of browsing. An export is named
    after the photo's original file (`Known`, from `PHAssetResource`), and previews tell photos apart by their id,
    not by name. **Not yet:** frames of a library's videos, Describe.
  - `packaging/macos/BlazeViewer.entitlements` declares both rights, and `release-macos.sh` signs with it and checks
    that they're there. **Tried 2026-12-23** with `release-macos.sh`, signed with the Developer ID, not notarized, on a
    clean test Mac (15.8.3): macOS asks its question about photos. The same app signed without the declarations is refused
    without one. Apple notarized a trial build with both declarations the same day. **Owed:** a look at macOS's
    question about controlling Photos.
  - **Loading ahead and the setting are built** (rules above). Checked with 2,400 random days and thirteen deliberate
    breakages. With a real library: owed, on a Mac with less room than photos.
  - **Low Data Mode and metered connections are built.** Checked with made-up connections and against the real system
    call on one Mac with a free connection. Owed: a look on a hotspot, and with Low Data Mode on.
  - **Back to the newest photo** (2026-12-23, the owner's wish): an arrow in the row of the open album while
    another photo is up, and Home (`Action::GoToFirst`, which goes to the first photo in a folder). In a panel
    under 160 points the arrow takes the icon's place.
  - Originals that Photos downloaded were still there after 25 hours, with about 100 GB free, and so were the
    pictures in between (Giz, macOS 27). From the Mac those take 1 to 2 ms at 1024 px and under 0.1 s at screen size.
    A video that was only watched hadn't left its original on the Mac a day later. Whether a cancelled
    video download gives its space back couldn't be told.
    What happens on a nearly full disk is still open (Q2).
  - **A video that never comes** (2026-12-23, evening; Giz, macOS 27): three of 14 iCloud videos got their `AVPlayerItem` in
    under 0.2 s and then loaded nothing in 10 s, without an error (status unknown, no loaded ranges). The other 11 had
    a picture within 2 s. A second item played for two of the three, after 1.2 and 9.9 s. The third failed after 17 s with
    "timed out". The cause isn't known. So Blaze asks for a new item after 10 s without a picture or anything
    more loaded, and gives up with a message 20 s after that (`FirstPictureWait`). Until the first picture, the arrows
    and Space lead on to other photos. Tried on the test Mac with a pretend video that never sends anything.
    A second program then played 48 of 48 on Buzz and 40 of 40 on Gizmo, the slowest after 4 s. So stalls look rare,
    and may have come from the first program. The retry stays: it costs nothing.
  - **A test that cost 5 GB:** those 40 plays took 5.2 GB of free space on Gizmo, about 130 MB each. Unlike Blaze, that program
    asked `requestAVAsset` for the highest quality with the network off, to see whether a video was here, and cancelled each request
    after its answer. The first program did neither, and its 10 videos cost 0.16 GB. It isn't in the repo any more. **Open:** whether
    the space comes back, and a look at the free space around watching videos in Blaze itself.
  - **Cancelling an original saves no disk space** (Giz, macOS 27, five RAWs of 21 to 50 MB): two were on the Mac in full 12 s
    after they were cancelled at 0.3 s. The other three had fetched 12 MB at most and still took their full size, and nothing had come
    back 28 minutes later. Cancelling only stops the delivery to Blaze. So every original that's started counts as its
    full size, also when someone moves on. That's what "Full for each photo someone rests on" above already
    assumes, and the brake at 16 GB looks at the free space itself.
  - **Three outside reviews** (2026-12-23, Codex with gpt-6.3-astra; task #278): 37 findings about changing the library,
    showing it, and what a release lacks. All but two needed something, and those two are explained there: macOS keeps the access until Blaze
    quits, and one photo less among 100,000 costs under 3 ms. Tried on the test Mac, with Apple's own library there.
  - A 2048 px box: 0.4 s in the middle and 0.7 s at most for 12 iCloud photos of 2 to 7 MB. No softer than the original at
    that size, by the numbers. The original came along for one of them.
  - **Refresh is built**, for folders too (`refresh_cmd`): it reads the album and the list of albums again and stays at
    the photo. A library on Windows or Linux would get it for free.
  - Owed before a release: the changelog and the website handoff for the library itself, and the Fixed entry that
    says libraries aren't supported.
  - **Media types are built** (`MediaKind`): the library's own albums, in Photos' order and with its names, and only the
    ones that hold something. By date, like All Photos. Spatial needs macOS 15. Tried with a pretend library.
    On the owner's library the numbers seem to match Photos. Reading the whole
    tree with them takes 45 to 55 ms there (Giz, three runs), so the photos can go on waiting for it.
  - **Opening:** listing all of the owner's library took 330 to 650 ms, and the first photo waited for it. Nearly all
    of that is taking the photos out of PhotoKit's result one at a time (Giz, 2026-12-23). A sorted request for the
    newest 100 takes 3 ms, and how many there are takes 5 (Giz, 2026-12-24, on the owner's library). So a list opens at its full
    length with only the 400 photos people see first in their places, the others take theirs when they come (`Opening`), and
    the album list comes last. Nothing on screen moves, unless something changed in between: then the deck starts over
    at the photo on screen.
  - **Black until the whole photo was there** (the owner, 2026-12-23, most of all with X): in a library a whole photo
    comes beside the small one, and pushed out whatever ranked last in the ring. After paging that was the photo X leads
    to, and the refusal to take it back was remembered. While someone rests, whatever is one key press away now ranks
    first, and the photo on screen is never held to an old refusal.
  - **Slides keep their pace** (Giz found a stutter at 0.1 s a slide: every slide waited for 250 ms before anything was
    prepared, and up to 3 s for a better picture). Measured by Giz: a 1024 px picture that's on the Mac takes 1.0 ms
    at the median and 4.9 ms at most. 24 of 100 photos that are only in iCloud have one too.
  - **Changing the library is on for every build** since 2026-12-24 (the owner). `BLAZE_PHOTOS_CHANGES=0` switches it off.
  - **Animated or not, the file decides** (#281, 2026-12-24). Photos calls every GIF animated, also with one frame. Its
    file is looked at when it's here (`LibraryFetch.moves`), for the hint, Details, P and Save Rotation. Measured on the test
    Mac: a GIF with one frame can be turned (it becomes a HEIC, as every edit but a JPEG's does) and turned back with nothing left.
  - **Loop and Bounce** (#284): `playbackStyle` 5 with the Live Photo bit. `fullSizePairedVideo` is a finished film without
    sound, and a Bounce has its way back in it (Giz compared frames). An export to a folder has nothing that says so.
    **Built:** `RepeatedFilm` puts the film end to end for an hour, one long film to the player. After that, the photo is back.
    Long Exposure isn't checked yet: it should stay a still.
  - **The + beside Albums and the right-click menu** (#285 and #286, 2026-12-24). One name dialog for a new album and for
    another name (`name_album`, `AlbumNamed`). `Change::Rename` asks PhotoKit's own permission for that. Tried on the test Mac:
    new, renamed, and both taken back. macOS asks before a new album goes again, as for any album.
    SwiftUI makes a context menu ahead of time, so it only shows new keys because `keysToGive` reads `placeKeys`.
    **Windows** (Ember, 2026-12-24): the folder part, as a native menu from the whole row (`PanelAction::FolderMenu`,
    `menu::build_folder_menu`), opened in `about_to_wait` so its modal loop never holds a frame. The rows come from
    `quick_sort::folder_keys`, the Rust twin of `keysToGive`; `AppCore::set_folder_key` saves like Settings. Tried on Gremlin
    by posted messages: every row, none on an archive or the up row, Copy Path, Show in File Explorer, give, move and take
    away a key, and the key then sorting. Linux has no menu yet: its shell shows no native popup.
  - **What a saved rotation spends its time on** (#288): `PB_PERF=1` prints the wait for the original, drawing, and Photos. On the
    test Mac, with everything there, the first save of a photo takes no longer than the next.
  - **Bursts say how many they are** (#280, the owner chose the mark with the number, 2026-12-24; Apple hardly shows bursts
    any more, so it stays this small). `PhotoLibrary::bursts` goes through Photos' own Bursts album: 2 to 6 ms for the album and
    about 1 ms for each burst on the test Mac. It runs on a worker after the tree, and again only when the number of
    bursts changes, or with View > Refresh. `includeAllBurstAssets` does nothing for that album, only with a burst's own name.
  - **Into a burst** (#289): `CollectionId::Burst`, known by the photo that's shown for it, and in no list. The rules are in
    `bursts.rs`. The album's photos are kept (`Before`), so going back is at once. When anything has changed meanwhile, the album is
    read again. **Tried on macOS 15.8** with eight made-up photos: PhotoKit gives them in no order, and by `creationDate` in the
    right one, also three to a second. The ones that aren't shown are only found with `includeAllBurstAssets`, so every lookup by
    id has that now (`also_in_bursts`). Favorite, an album, a saved rotation and Delete each take only that one, and macOS then asks
    about "this photo". A favorite inside a burst doesn't show in All Photos.
  - **Photos somebody has picked in a burst** ("Make a Selection…" in Photos, `burstSelectionTypes` 2; measured on 15.8, 2026-12-24
    after a hint from Giz). They come up in an ordinary fetch, beside the one that stands for the burst.
    - Deleting a picked one: macOS asks, PhotoKit answers yes, and **the photo is still there**, without the mark. Deleting it
      again deletes it.
    - Deleting the one that stands for the burst deletes the others and **keeps the picked ones**, as ordinary photos.
    - "Keep Only Selection" turns the kept ones into ordinary photos right away.
    So Blaze looks what's gone when a deletion is done (`look_what_went`), and the message goes by that (`bursts::deleted`).
    Not tried: real bursts, and any of this on macOS 27.
  - **Space that a cancelled download took doesn't come back soon** (Giz, 2026-12-24): nothing of the 124 MB or of the video
    test's 5.2 GB in five quiet hours overnight. Later rises can't be told from Time Machine's snapshots.
  - **Undo only takes back what's still the way Blaze left it** (2026-12-24, from the reviews before 0.10): an album by its
    name (`Rename.was`, `DropAlbum.title`), a rotation by how far the photo is turned (`Turn.from`, from
    `Changed.turned`). `Cant::Changed` says so. Tried on macOS 15.8 with `photos_change --undo` and `photos_turn`. A hidden photo
    in a new album can't be seen: PhotoKit doesn't list it, not with `includeHiddenAssets` either. macOS asks before an
    album goes, so nothing is lost without a yes.
  - **A photo that has left counts as gone everywhere at once** (`left_the_library`): for the decoder's late results, for the
    selection (`ids_to_select`), and for what comes next in the Selected view.
  - **No internet at all is `Connection::Offline`**. It changes nothing by itself; coming back from it gives what failed new tries.
  - **What counts as moving fast** will need tuning (the owner). All the numbers are at the top of `library_fetch.rs`.
    Giz's idea for later: let the 1 s line follow how long recent downloads really took.
- 2026-12-24, night (Rowan): **Describe and Ask work in the library** (#295), on photos and videos.
  - `app_core_impl/library_describe.rs`. The worker starts at once and waits on a channel for the picture:
    `LibraryFetch::picture_wanted` asks for Middle with a place of its own, `hand_over` sends it (or the original,
    when that comes first), and dropping the sender means there won't be one.
  - A video that's playing or paused: `CoreEffect::GrabVideoFrame`, answered by `library_frame_ready`. The Mac takes the
    frame from the player's own asset with `AVAssetImageGenerator`. A Live Photo's film goes the same way. A video
    nobody has played is described by its picture, only from what's on the Mac: Photos could download the film for a
    better one. **The same way would do for copying a library video's frame**, which still says that it can't.
  - Descriptions are kept by photo when an album is put up again by itself. Refresh clears them, as in folders.
  - A Codex review, 7 findings, 6 fixed: a question whose photo leaves while it's being written, D while an album is
    coming up, a frame that never comes (15 s), a frame lost to a new list, the exact frame of a playing video, and Low Data
    Mode. Not changed: a photo edited in Photos and not refreshed here is described as edited, as Copy copies it.
  - Tried with PhotoKit on macOS 15.8 and a stand-in model server: a photo, a turned one, a Live Photo, a video before
    playing, paused, playing and at its end. Apple's own model described the pictures from there, on macOS 27.2. **Not
    tried: a photo that's only in iCloud.**
- 2026-12-24, night (Rowan): **the library shipped in 0.10.0** (tag `v0.10.0`, bb914ff0), with Describe
  and Ask. The notarized build was tried on macOS 15.8 with the real Photos: opening, a video described,
  selecting. On macOS 27.3.1 a fresh download opens, and the public 0.9.1 updates itself. Not tried by
  anyone: saving a rotation of a Live Photo that's only in iCloud, and recovering a deleted photo (#168).
  Next: search, shared albums, copying and exporting videos, a setting for automatic descriptions
  (mockup first), and the clock where a photo was taken (#270).
