# How macOS manages disk space for iCloud Photos originals

Researched 2026-12-23 on macOS 27.2, for the downloads in [photos-library-plan.md](photos-library-plan.md).

Every claim carries one of these marks:

- **[Apple]** documented by Apple, with a link.
- **[Others]** reported by someone else, with a link.
- **[System]** seen in macOS 27.2's own files: names, strings and short looks at compiled code, with nothing from
  Photos run. We may have misread some. They can change in any update, and Blaze must not call them.
- **[Inferred]** our conclusion from the above. **[Ours]** measured earlier for the plan.

Sizes: macOS counts in GiB inside. 10 GiB = 10.7 GB. Blaze's settings are in GB.

## What this means for Blaze

1. **Raise the floor from 9 GB to 16 GB.** (Done the same day.) macOS starts cleaning up at about 12.3 GB free and aims for about
   15 GB. With a floor of 9 GB, Blaze would keep downloading while macOS deletes caches, snapshots and other
   originals to make room. At 16 GB Blaze stops before any of that starts.
2. **Start again only above 20 GB**, so Blaze doesn't switch on and off around the floor.
3. **A photo someone asks for** (zoom, export, copy) can go lower, to about 6 GB. Below 5.4 GB iCloud Photos
   appears to refuse downloads itself, so show "not enough disk space" there.
4. **Keep reading `statfs` `f_bavail`** (the same number as `volumeAvailableCapacity`). iCloud Photos uses that
   number too. The other two include space that still has to be cleared.
5. **Don't count on macOS to tidy up early.** We found no timer and no age limit that removes originals while
   there's room. Someone with 200 GB free can fill it down to the floor by browsing, and the files stay.
   At 4 MB each, 10,000 photos are 40 GB.
6. **50 GB for loading ahead is a good number.** It's more careful than Photos itself, which after its
   first round goes on loading ahead until 11.8 GB is left. "Full quality" needs the 16 GB floor as well. Consider a limit per session.
7. **A fixed number beats a percentage.** The levels were the same on a very large disk and, judging by a
   published log, on one under 100 GB.
8. **What to tell people:** "Photos keeps the originals Blaze downloads. With Optimize Mac Storage on, macOS
   removes them when your Mac runs low on space. With Download Originals to this Mac on, they stay."
   Don't promise when, and don't promise that Blaze can remove them.

## 1. Optimize Mac Storage on: when do originals go?

**The trigger is a nearly full disk, not time.**

- "When you need more device storage, iCloud Photos optimizes your library, starting with photos and videos
  you access least." **[Apple]** ([Set up and use iCloud Photos](https://support.apple.com/en-us/108782))
  Apple gives no number.
- An Apple engineer wrote that there's no supported way to purge on demand, and that the system manages these
  files "as disk space becomes limited and needs to be freed". **[Apple]**
  ([developer forum](https://developer.apple.com/forums/thread/833078). The page refused our reader, so this is
  quoted from a search result. Check it by hand before relying on the wording.)
- Photos marks each file as purgeable in the file system, and the cleanup service `deleted` then has the file
  system remove marked files. Photos is told afterwards. **[System]** (`PhotoLibraryServices`: "Marked %@ as
  purgeable with fileID %lld flags 0x%llx", "Registered for CacheDelete purge notifications";
  `/System/Library/CacheDelete/com.apple.photolibraryd.CacheDelete.plist` lists only `CACHE_DELETE_PURGE_NOTIFICATION`)
- The mark is set as soon as a download finishes. **[System]** (`PLCloudPhotoLibraryManager`, the code that
  records a finished download, calls `markResourceAsPurgeable:withUrgency:`)
- **Our short measurements can't tell.** After 4 originals (35 MB), and after 27 requests (about 102 MB received),
  the "important" number fell exactly as far as `f_bavail`. That says nothing: the clearable part (important minus
  free) stayed the same for 23 to 57 minutes at a time and then jumped, so in between the two always fall together.
  One jump, of 1.09 GB, came after some 1.3 GB of browsing and slideshow, which fits the mark. Another, of 5 GB, came
  without any such download. **[Ours]** Only a comparison over hours with tens of GB can settle it.

**The levels**, read from the startup disk with the same requests macOS uses:

| Level | Free space | What it does |
|---|---|---|
| Desired | 11.5 GiB (12.3 GB) | `deleted` cleans up until 13.8 GiB (14.8 GB) is free |
| Near low | 11 GiB (11.8 GB) | Photos stops loading ahead by itself |
| Low | 10 GiB (10.7 GB) | `deleted` cleans up until 14 GiB (15.0 GB) is free |
| Very low | 3 GiB (3.2 GB) | `deleted` also asks the owners of snapshots to give up space |

- The four levels: **[System]** (names in `CacheDelete`: `DESIRED_DISK_THRESHOLD`, `NEAR_LOW_DISK_THRESHOLD`,
  `LOW_DISK_THRESHOLD`, `VERY_LOW_DISK_THRESHOLD`). The numbers are what the file system answered on one Mac.
- The goals of 1.2 and 1.4 times the level: **[System]** (`deleted`, `extractThresholdsAndGoals:`). A published
  log shows the same goal of 14.8 GB on a volume under 100 GB. **[Others]**
  ([Eclectic Light](https://eclecticlight.co/2026/09/07/what-happens-when-a-macs-boot-volumes-run-out-of-space/))
- `deleted` is started by the "near low" and "desired" events, and once a day. **[System]**
  (`com.apple.cache_delete.plist`) The Photos entry doesn't sign up for periodic cleaning, as others do with
  `PERIODIC`, so the daily run probably leaves originals alone. **[Inferred]**
- A big request, such as copying a large file or preparing a macOS update, also triggers a cleanup with far more
  space free. **[Others]** ([Eclectic Light](https://eclecticlight.co/2026/09/02/caches-and-purging-in-macos-tahoe/))

**How fast:** a round took 1.5 to 9 seconds in those two articles. **[Others]** For thousands of originals: unknown.

**Which first:**
- Least used first, says Apple (quoted above).
- Every marked file has an urgency. Files Photos fetched in the background get the lowest and go first. Files
  fetched because someone is looking get the next one. **[System]** (the urgency is the download's `isForeground`)
- The file system picks files within one urgency. How it does that isn't visible. **Unknown.**

**Other apps against Photos.app:** no difference found.
- A PhotoKit request carries the purpose "unknown", one photo in Photos.app carries "one-up". Both count as
  foreground and high priority. **[System]** (`CloudPhotoLibrary`, `CPLResourceTransferTaskOptions`)
- So originals fetched through Blaze should live as long as those opened in Photos. **[Inferred]** We didn't trace
  a request all the way.

**Grace period:** probably a soft one.
- When Photos adds up what can be cleared at the lowest urgency, it leaves out files made less than 1 day ago and
  files downloaded on demand less than 3 days ago. **[System]** (`dateCreated <= %@ AND
  cloudLastOnDemandDownloadDate <= %@`, with 86,400 and 259,200 seconds)
- That is a sum for reporting. We found no sign that the actual removal checks those dates. Treat 3 days as a
  hint. **[Inferred]**

**Older reports of "10 percent":** a [2015 article](https://sixcolors.com/post/2015/12/understanding-optimize-mac-storage-in-photos-for-mac/)
says Photos aims for 10 percent free. **[Others]** That rule still exists, but only for libraries on a disk that
isn't APFS: below 10 percent free, Photos removes originals until 25 percent is free. **[System]**
(`PLCloudResourcePruneManager diskSpaceToPrune`, not created when the volume is `apfs`)

## 2. Download Originals to this Mac: are they ever removed?

- "To keep your original, full-size photos and videos in iCloud and on your Mac, select Download Originals to
  this Mac." **[Apple]** ([same page](https://support.apple.com/en-us/108782)) Nothing is said about a full disk.
- Originals aren't marked as purgeable in this mode, and switching to it clears existing marks. **[System]**
  ("Download & Keep Originals mode, skip marking original resource %@ as purgeable", "Switching mode to download
  and keep originals, updating purgeable flags") So macOS shouldn't remove them. **[Inferred]**
- Switching back to Optimize marks everything that is safely in iCloud. **[System]** ("Switching mode to
  optimize, updating purgeable flags", "%lu resources safe to purge")
- As the disk fills, Photos stops fetching the rest with about 11 GiB (11.8 GB) free. **[System]** (the disk budget
  in `PLCloudResourcePrefetchManager`)

## 3. Are they purgeable, and which number should Blaze read?

Yes with Optimize on, no with Download Originals (see above). Time Machine's local snapshots count too.

| Number | What it is | On our test Mac |
|---|---|---|
| `statfs` `f_bavail`, `df` | Really free now | 1.0 |
| `volumeAvailableCapacity` | The same number | 1.0 |
| `...ForOpportunisticUsage` | Free, plus some of what can be cleared | 1.2 times |
| `...ForImportantUsage` | Free, plus nearly everything that can be cleared | 2.6 times |
| Finder | Follows the "important" number | not checked |

- Apple says to use "important" for what the person asked for, and "opportunistic" for "downloading data in a
  more predictive manner". **[Apple]**
  ([Checking volume storage capacity](https://developer.apple.com/documentation/foundation/checking-volume-storage-capacity))
- The larger numbers come from CacheDelete, and `df` shows only what is really free. **[Others]**
  ([Eclectic Light](https://eclecticlight.co/2023/04/27/where-does-macos-get-its-volume-free-space-figures-from/))
  Finder shows the "important" number. **[Others]** ([2018 article](https://eclecticlight.co/2018/02/03/do-sierra-or-high-sierra-report-incorrect-free-disk-space/))
- They can be far off: "important" showed 100 GB while 5.2 GB was free and a large copy was refused. **[Others]**
  ([Eclectic Light](https://eclecticlight.co/2026/08/27/why-can-purging-snapshots-fail/))
- iCloud Photos itself decides by `volumeAvailableCapacity`: under 11 GiB is "low", under 5 GiB is "very low".
  **[System]** (`CPLEngineSystemMonitor diskPressureState`, `NSURLVolumeAvailableCapacityKey`)
- **For Blaze: `f_bavail`.** Apple's advice points to "opportunistic", but using it would let Blaze fill space
  that macOS then has to clear. **[Inferred]**

## 4. What happens as a disk gets nearly full?

- `deleted` cleans up in rounds of rising urgency, 1 to 3. Caches come before snapshots. **[Others]**
  ([Eclectic Light, 2023](https://eclecticlight.co/2023/04/19/ventura-space-management-what-gets-purged-and-how/))
- Time Machine keeps hourly snapshots of the startup disk for 24 hours and removes them "as they age or as space
  is needed for other things". **[Apple]** ([About local snapshots](https://support.apple.com/en-us/102154))
- A removed original may still be held by a snapshot, so its space can come back up to a day later. **[Others]**
  for caches ([Eclectic Light](https://eclecticlight.co/2026/11/25/what-space-is-purgeable-and-how-to-purge-it/)),
  **[Inferred]** for originals.
- In one test the warning came at about 1 GB free, and then most writing failed. **[Others]**
  ([Eclectic Light](https://eclecticlight.co/2026/09/07/what-happens-when-a-macs-boot-volumes-run-out-of-space/))
  Swap files share the same space, so memory runs out too.
- iCloud Photos refuses a download when space is "very low", under 5 GiB. **[System]** ("Disk space is very low")

**Is 9 GB sensible?** Safe for the Mac, but it lies below all but the last of macOS's levels, so Blaze would work against the cleanup. 16 GB lies above both cleanup goals (14.8 and 15.0 GB). **[Inferred]**

**A percentage?** Photos uses one only for its first round of loading ahead with Optimize on: it keeps 25 percent
of the disk free. After that it uses the fixed 11 GiB. **[System]** (`PLPrefetchConfiguration`; Apple can change
these from its servers) For the health of the SSD one author advises 10 percent. **[Others]**
([Eclectic Light](https://eclecticlight.co/2026/11/29/last-week-on-my-mac-can-purgeable-space-help/))

## 5. What do PhotoKit's options do, and what do other apps do?

- `isNetworkAccessAllowed` only decides whether Photos may download. The pages for it, for `PHImageRequestOptions`,
  `PHAssetResourceRequestOptions` and both cancel methods say nothing about where the file goes, how long it stays
  or how to remove it. **[Apple]** ([image](https://developer.apple.com/documentation/photos/phimagerequestoptions/isnetworkaccessallowed),
  [resource](https://developer.apple.com/documentation/photos/phassetresourcerequestoptions/isnetworkaccessallowed))
- Cancelling at the first sign of progress left nothing behind. **[Ours]**, one photo and one video. Later than
  that: not tried yet.
- Low Data Mode, a metered network and low disk space turn low-priority downloads into background ones.
  High-priority ones, which PhotoKit requests appear to be, skip that check. **[System]** ("On constrained
  network. Will download resource in background") So Blaze should look at Low Data Mode itself
  (`NWPath.isConstrained`) and not load ahead then. **[Inferred]**
- osxphotos can fetch missing originals (`--download-missing`), but doesn't say what happens to them afterwards.
  **[Others]** ([discussion 1082](https://github.com/RhetTbull/osxphotos/discussions/1082)) We found no app that limits or removes them.
- Common complaint on Apple's forums: Optimize is on and the originals still fill the disk. The usual answer is
  that they go only when space is needed. **[Others]** ([thread 252992921](https://discussions.apple.com/thread/252992921),
  [thread 7693297](https://discussions.apple.com/thread/7693297), both read as search excerpts only)

## 6. Are the medium pictures kept too?

- iCloud has full, large, medium and thumbnail JPEG versions. **[System]** (`CPLResourceTypeJPEGMediumSize` and
  others) The medium one is about 3.1 megapixels. **[Ours]**, medium confidence.
- With Optimize on, Photos itself loads these ahead: "medium" by default, "fullsize" on a Mac whose screen has
  more than about 3.8 megapixels. **[System]** (`_defaultPrefetchOptimizeMode`) So many may already be there.
- A finished download is recorded and marked the same way whatever its size. **[System]** So medium pictures should
  be kept, and be purgeable. **[Inferred]** In Download Originals mode they still are, since only originals are
  exempt there.
- Size: no source. A 3.1 megapixel JPEG is usually 0.5 to 1.5 MB, a third to an eighth of an original. **[Inferred]**

## What we still don't know

1. The order in which the file system removes files of the same urgency.
2. Whether the 3 days protect anything in practice.
3. Whether PhotoKit downloads really get the same urgency as Photos.app's.
4. Whether the levels differ on other disk sizes and macOS versions. We have one Mac and one published log.
5. How big the medium pictures are on disk, and whether they stay.

## Experiments that could settle it

**A. Without changing anything but the downloads** (any test Mac with Optimize on; answers 5, and part of 2)

1. Log `f_bavail` and the "important" and "opportunistic" numbers.
2. Fetch 20 originals and 20 medium pictures through the prototype. Log again after 1 and 3 hours: the
   clearable part is only counted now and then. If they are purgeable, `f_bavail` drops by their size and
   "important" hardly moves.
3. With network access off, ask on days 1, 2, 4, 7 and 14 which are still there. With plenty of space, all should be.

**B. Order and speed** (a virtual test Mac with a small disk and a test iCloud account, never someone's own Mac;
answers 1 to 4). It fills a disk, so take a snapshot of the virtual Mac first.

1. Fetch 50 originals through Blaze and 50 others by opening them in Photos. Four days later fetch 50 more each way.
2. Write filler files of 500 MB until 13 GB is free, then one every 5 minutes.
3. After each, log `f_bavail` and which of the 200 are still there, with network access off.
4. Expected: nothing goes above 12.3 GB free, then a batch goes and free space returns to about 14.8 GB. Whether
   the older 100 go first answers 2. Whether Blaze's go before Photos' answers 3.
