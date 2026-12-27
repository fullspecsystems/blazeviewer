# Blaze Viewer Before 1.0

Rafael · Task #309 · 2026-12-26 · Baseline `a45ef275` · Independent recheck at `b079ca43`

**Keep opening a file fast and simple. Give the user a separate, optional Browse view for finding things.** Put results in the middle of the window, where there is room for names, folders, thumbnails and an excerpt with a timestamp. Leave the current picture or movie alone until the user opens a result.

The most useful decision before 1.0 is to let Blaze answer three questions independently. What files are in scope? Which ones match? What is the user watching? Today the playlist answers much of all three. Rebuilding it on every filter change could stop playback, discard prepared frames and write a remembered folder.

## What I Would Do First

1. **Close #310 and finish verifying #311.** The hidden tree now sleeps. With 50,000 child folders and the reply channel connected, an unchanged open tree fell from 3.53 ms to 1.71 µs per tick at p95. Keep the change. Strengthen the Windows/Linux layout test so it fails if all rows are visited. Track stale folder counts separately. They also failed on the baseline.
2. **Finish #312 before adding more readers.** The next key no longer waits for an uncached Details read. Copy can still use the previous file's facts after replacement at the same path, or wait behind three blocked reads from a previous deck. Fix those two cases first. Distinguish incomplete details from absent tags and bound the bytes held by reads and decoded facts.
3. **Test one round trip.** Find a video with the word “Rush” in a tree, open the right moment, then return to the same match. Use made-up metadata and timed text first. This one task tests scope, filtering, correct focus, seek accuracy, keyboard control, cancellation, partial coverage and privacy. It needs no AI model to prove the design.
4. **Use a huge text file to test the file access rules.** A 2 GB log should have a first screen, selectable text and a cheap tile without needing a whole-file read. The default prefix API can currently read an entire item. Explicit limits matter before admitting new kinds of files.

## The Five Workstreams

| Report | Evidence from this pass | Next decision |
|---|---|---|
| [Private search and AI](pre-1.0/search.md) | Traced metadata, timed words, subtitle tracks, description caches, provider selection and consent. Reproduced a whole-word versus substring mismatch. | Agree on what a match means and what closes a search session. |
| [Browser, panels and keyboard](pre-1.0/browser.md) | Compared three layouts and mapped focus, selection, commands, small windows and cross-host behaviour. | Try a reversible full-window List with a clear route back, then test Grid over the same results. |
| [Shared architecture and refactoring](pre-1.0/core.md) | Reviewed recent change patterns, two host constructors, wake scheduling, item identity and thumbnail ordering. | Finish the checks in sections 1–3. Keep identity before broader cleanup in sections 4–5. |
| [Text and syntax highlighting](pre-1.0/text.md) | Traced how a new format reaches scanning, decode, thumbnails, metadata, Copy, AI and Quick Look. | Prove bounded reading and clear command ownership before choosing a highlighter. |
| [Performance lab](pre-1.0/measurements.md) | Replayed synthetic trees, up to a million paths, large selections, two original navigation runs and 404 baseline tests. Added paired replays and 174 focused tests at `b079ca43`. Includes the [probe](pre-1.0/review_probe.rs). | Repeat on actual hosts with input, presentation and playback measured separately. |

## How Powerful Search Can Stay Private

Use the facts already present first. A file name, date, type or embedded keyword may cut a library down to a few hundred candidates. Existing subtitle text can take someone to the right moment without transcribing an entire movie. A request for spoken words should say when the evidence came from subtitles, transcription or both.

Offer expensive local work for the remaining candidates with a visible scope, progress, stop control and an honest count of unchecked files. **A missing transcript is an unknown.** A user who finds nothing needs to know whether Blaze checked every recording or only the ones that already had words.

A visual query such as “blue car” can later combine existing captions and on-device image similarity. A vector store would still require generating the vectors. Benchmark that cost, memory and quality before picking an index. Never infer family connections from names or speaker labels. An existing album or keyword can narrow a family search.

Keep queries, matches and derived data in bounded session memory. Closing search ends its jobs and discards its data. No new file history, automatic server fallback or persistent catalogue. A pre-existing Describe setting is insufficient permission for a bulk scan. If someone later wants an index that survives quitting, make that a separate, explicit product decision.

## Decision Sequence

| When | Work and exit condition | Stop or reconsider if… |
|---|---|---|
| Finish the independent fixes | Sleep, quiet ticks and caller latency passed. Require a layout test that counts work, fresh facts after replacement and a way for local reads to progress. | A completion needs input, rows go stale or a blocked source consumes every reader. |
| Before setting new command defaults | Test a read-only Browse layout with synthetic rows. Keyboard users can reach one matching moment and get back without losing scope. A field, modal or filtered selection never sends an action to hidden items. | The current viewer loses a shortcut, panel dismissal becomes ambiguous or the task needs extra focus changes. |
| Before broadening media support | Prove bounded bytes and stable source identity under rescan, reorder, cancellation, replacement and virtual items. Compare panel-closed performance with the same build and corpus. | Work scales with total file size on first view or affects ordinary navigation and playback. |
| When the owner starts #205 | Compare metadata and timed text first. Require local-only tests, permission checks, explicit partial results, byte budgets and no traces after close. | Background work displaces the current item, reads beyond scope or cannot explain why something matched. |
| Later, only with evidence | Consider visual ranking, an approximate vector index, richer management commands or flexible panel placement independently. | Up-front work exceeds the savings during the session, or the privacy agreement would have to change silently. |

This is a recommended order. It does not make shipping search, a file manager or a text reader a condition of 1.0. The inexpensive commitments now are the viewer default, the boundaries between these jobs, clear command targets and privacy on teardown.

## Handoff

- **Rowan · 2026-12-27 · Opening something never holds the window (#322).** Built and tested, not tried on Windows yet.
  - **One way in.** `AppCore::open_paths` takes what a launch, a drop, the Open dialog or another program hands over, for both shells. On the
    computer's own disk it's told apart and opened at once, as before. For another drive a thread looks (`opening.rs`), what was open stays
    up, and the scan pill says "Opening photo.jpg" after 250 ms, with Cancel. Whatever is opened later wins.
  - **Archives and first photos.** A ZIP on another drive goes to the worker that opens the others. Its first photo, and the first one of a new
    window, come from the decode pool. The old reason to read it at once was a photo that stayed away when the window got its size
    meanwhile. Every change of size asks again since then, and a test holds the photo back over one.
  - **The rest of the list.** The tree of an empty deck, a design that's drawn anew, the sound of a Live Photo on the Mac and on Linux, and
    OpenSCAD's queue, where a design waits ten seconds for another one at most.
  - **Two more on the Mac**, found with the trace: `URL(fileURLWithPath:)` and `standardizedFileURL` both ask the disk, and the launch used
    them to recognize a path that macOS delivers twice. It compares the text now.
  - **Before and after**, the real app on a test Mac with a folder that plays a share that has stopped: it stood still for as long as the
    share did, five times out of five, and at launch it had no window at all. Now no wait of 30 ms on that thread, → works meanwhile, and
    everything opens once the share is back. On its own disk an archive is there in the same tick in both, and a photo 26 ms after it was
    opened (medians, 46 and 48 samples each).
  - **Codex** found ten things in it. Eight are fixed, among them that Windows and Linux could go to sleep between the answer and the scan, that
    an older search for the next folder took the place of what was opened, and that a deleted photo made the window ask for the size of every
    archive in the folder again. Two stay: a launch waits up to 300 ms to report a typo, and `--start-at` counts for whatever comes up first.
  - **Tests.** 13 of the fixes were taken out one at a time, and a test noticed each.
  - **Not covered.** Finder asks macOS about a file before it hands it over, and macOS does so on the app's thread. A path through a link to a
    share counts as local. **On Windows still to do:** open a photo, a ZIP and several files from a drive that's asleep or gone, at launch and with
    Blaze open, and see that the window stays alive and an idle app shows the photo without a nudge.
- **Rowan · 2026-12-27 · Rafael's findings on neighbours, versions and slow drives, `6e96e015..4c0936ed`.** #311 to #315 are closed,
  on the owner's word. #316 and #317 are in review. #318, #319 and #322 are open, #320 and #321 put off. The rules are ADR-025.
  - **#316, an item on its own.** `ItemSource::beside` is the folder that may be looked at for an item, and `None` unless the source
    says otherwise. Covers, cue sheets, subtitles, Live Photos and OpenSCAD designs go by it. Files and folders open as before. A trace of
    what the system was asked shows no attempt at anything else for a song, a film, a photo and a design on their own.
  - **#315, one way that was left.** A song without a cover of its own looked for its folder's while it held the lock that all songs
    need. One folder on a dead share, and no such song came up on any drive, with all decode threads waiting. The songs of an album still
    share one look at their folder.
  - **#317, the window.** Found with the trace: each step asked the disk up to four times for a Live Photo's movie, and on the Mac for the
    title and the title bar's icon, all on the app's own thread. With a drive that had stopped answering the window froze at the first
    key, with the next photo loaded already. The test of the night before only held up `open`, so it had passed. Now, with every call held
    up: steps, Details, Folders, Thumbnails, songs, a film and the Open dialog without a wait of 30 ms on that thread.
  - **#318, begun.** Windows tells when anything about a file was changed, so one with its old size and date is noticed there, too.
  - **Checked by Codex**, twice. It found that P counted its second from the wrong moment and could outlive a visit, that a single-frame
    step was lost, that a late answer started a slide over, that exporting a design went around `beside`, and that an archive's entry
    could name a folder of the computer on Windows. All of that is fixed, and so are the ends that its second look found.
  - **Tests.** Core, decode, source and bridge on the Mac with FFmpeg playback, with probing only and without codecs, clippy, Swift, and the Linux
    container. 28 of the fixes were taken out one at a time. For 27 of them a test failed or never ended, and the last one has a second guard behind it. The
    real app on a test Mac before and after, with a folder that plays a dead share.
  - **A test that hung now and then** wasn't Blaze. The folder with the test programs held 400,000 files, and macOS reads all of it before a bare
    program gets its first picture (`docs/testing-pitfalls.md`). Looking for it left a stress test of the decode pool, which lost nothing in
    7,200 rounds, and a word from the details tests about what they waited for.
  - **Not covered.** Opening something still waited for its drive in several places (#322, done since). Players open files by name, so a picture and its film can be of
    two versions (#318). A link to a share counts as local. Windows and Linux were read, not traced.

  | A is `8f0e5728`, B is `6e96e015`, in the order A, B, B, A | A | B | B | A |
  |---|---:|---:|---:|---:|
  | Tap, sharp, p95, ms | 0.130 | 0.130 | 0.128 | 0.122 |
  | Tap, core tick, p99, ms | 0.934 | 0.873 | 0.707 | 0.971 |
  | Held, core tick, p95, ms | 0.298 | 0.312 | 0.296 | 0.300 |
  | Held, photos a second | 65.2 | 65.3 | 65.5 | 65.3 |
  | Resize, sharp, p95, ms | 37.53 | 37.43 | 37.53 | 37.52 |
  | Slow share, 40 ms a read, finished a second | 90 | 92 | 91 | 91 |
  | A step there, cost to the caller, p95, µs | 34 | 38 | 34 | 35 |
  | Songs with their folder's cover, 8 at once, a second | 9,962 | 9,876 | 9,862 | 9,720 |
  | Most memory, MB | 791 | 775 | 756 | 772 |

- **Rowan · 2026-12-27 · #315 built, and a review by Codex worked in, `a3d2cbdb..84a433d8`.** Rafael was busy, so JD had the Codex CLI review everything since `76cd8a2f`: two reviews of the finished work, then three rounds on the answers. All its findings were checked against the code first. #311 to #315 are in review.
  - **#315, a dead drive** (`b67e39a1`, `15704d3d`, `fe967edb`). A read can't be called off. One that nobody wants any more and that's still reading after 250 ms doesn't count for jobs on another drive. On its own drive it does, so a slow share never gets more reads at once than before. `DecodePool::look_after` starts the threads that are missing, from the host's tick, and they end when the stuck ones are back. A job that has read its file and is decoding is waited for. What's called off while it's read isn't decoded. Quitting waits for 5 s at most.
  - **In the Mac app, on a test Mac.** An add-on made one folder stop answering while the arrow was held, then a folder on another "drive" was opened. Before (`e7360e29`) it never came up, and the window stayed on the dead folder's photo. Now it comes up, and browsing goes on.
  - **#312, two versions of a file.** The picture on screen and what's known of it could still be from two versions: when an answer came after somebody had gone on, when the full size was read long after the rest, when only `ctime` had changed, and when the picture had been dropped but not its size. Each now has both taken in anew. A file that was being written is looked at once more when that's over. A film that has begun to play keeps its tracks, and a copy isn't given up while the new picture is on its way. Encrypted RAR entries are decrypted piece by piece. A photo without EXIF no longer costs a second trip to the share for its date.
  - **#311, #313, #314, folders.** A read that trips always answers. Files from unrelated folders opened together made the tree start over on every tick. The Mac's list could scroll to the folder before. A number that goes up is put into the rows that are there. Shares are known wherever they're mounted, on the Mac and Linux, from a list that asks none of them.
  - **A mistake of mine that the numbers showed.** Looking after the pool took its lock at the start of each tick, when all threads had just been woken and wanted it. One frame in a hundred took 4 to 10 ms, with the median and p95 unchanged. It uses `try_lock` now.

  | A is `82590ff2`, B is `84a433d8`, on the Mac of the recheck, release builds | A | B |
  |---|---|---|
  | All 8 threads stuck, first photo of the next folder | none after 2.5 s | 0.26 s |
  | Quitting with all of them stuck (`DecodePool` dropped) | not over after 7 s | 5.0 s |
  | Slow share, 40 ms a read, held arrow: finished a second, most at once | 91 and 91, 8 | 92 and 91, 8 |
  | The same, a step's cost to the caller, p50 and p95, µs | 19 and 32, 18 and 31 | 23 and 38, 22 and 33 |
  | First photo here right after a slow share, mean of 200, ms (`fe967edb`'s parent) | 12.4, 13.4 | 13.0, 14.3 |
  | A folder's number goes up, 50,000 rows, p50, ms | 3.75, 3.97 | 0.24, 0.23 |

  | `nav_bench`, 180 photos, ms, in the order A, B, B, A | A | B | B | A |
  |---|---:|---:|---:|---:|
  | Tap, sharp, p95 | 0.128 | 0.132 | 0.131 | 0.111 |
  | Tap, core tick, p99 | 0.775 | 1.066 | 0.774 | 0.735 |
  | Held, core tick, p95 | 0.297 | 0.297 | 0.310 | 0.301 |
  | Held, photos a second | 66.3 | 65.6 | 65.4 | 65.6 |
  | Resize, sharp, p95 | 37.55 | 37.52 | 37.52 | 37.52 |

  One step in 720 took 0.9 ms with B, and none more than 0.1 ms with A.

  - **Checked.** Core tests on the Mac with FFmpeg playback (2,331), with probing only (2,302) and without codecs (2,258), decode, source and bridge tests, clippy, 86 Swift tests, and the Linux container. 44 of the fixes were taken out one at a time, and a test failed for each, for two of them only after the test had been extended. The Windows x64 tests passed for `84a433d8` in CI. In the Mac app also a photo that's replaced under Details, the folder list, and an idle app (no processor time in 8 s).
  - **Not covered.** One deck with photos on a dead and on a living drive waits until somebody moves on. The first photo of a folder is still read on the UI's thread, so opening one that's on a dead drive holds the window. A share that's mounted while everybody sleeps can count as the computer's own disk for the first jobs there. A link to a share does so always.
  - **Still open.** The Windows checks below, plus #315 on a real share there. The Linux and Windows tests of the pool only use a source that plays dead.
- **Rowan · 2026-12-26 · Rafael's recheck answered, `76cd8a2f..e7360e29`, ready for a second look.** #310 is closed. #311, #312, #313 and #314 are in review. Rafael's findings, probe and tables above and below stay as they were written. All numbers in this entry are Rowan's, on the machine of Rafael's recheck. A is `b079ca43` with Rafael's probe from `76cd8a2f`, B is `e7360e29`.
  - **#311** (`f244a93b`). The layout test counts every row it's asked for, before clipping, at most 13 for 300 points. With a layout that goes through all rows it fails at 2,000. **The Mac's scroll was a real defect**, older than #311 and not only with slow folders: whenever Folders was opened, a photo in the 390th of 400 folders left the list at the top. The path changes first, and the row comes with the contents of the folder above. The list now scrolls when the row is there, once for each folder. Seen in the real app before and after, with reads of 3 s and at normal speed.
  - **#314, the stale numbers** (`4c807259`). Counts belong to a deck, by its generation and length. Growth is counted from where it stopped. Folders in the deck without photos lose their number. The others keep theirs, except above the deck when its own number has changed.
  - **#312, freshness** (`69e1763b`). Details carry the version of their file, taken from the open file before the first byte: size, modified time and `ctime`. A worker compares it before each copy, after the details have arrived, and once for each visit with Details open. When the file is another one, facts and picture are both taken in anew, so a copy never mixes two photos. A file from the last 2 s can't be told apart on every disk, so it's read again instead, and the same answer counts. What plays keeps the file it has open. *Limits:* Windows has no `ctime`, so a file written in place with the same size and its old date isn't noticed there. Nobody watches a photo that just stays on screen. An item in an archive has no version, since the open archive stays as it is.
  - **#312, blocked reads** (`69e1763b`, `60a71f4c`). `readers.rs`: four threads, two for one place, one always left for the computer's own disk. The newest job goes first, one that's off never begins, and one that's stuck counts until it's back. A place is the drive in the path, since asking the system about a dead share takes as long as the share does. So a folder that's a link to a share counts as local. A copy gives up after 10 s without news, or copies what's known after 2 s when only the look at the file is missing, and says so either way. Nothing more is asked of a disk after a read has been called off.
  - **#312, failed reads.** Details and Copy keep what's known and end with "Couldn't read the rest of this file". Copying again reads again. A photo without data says nothing of the kind.
  - **#312, bytes.** 32 MB of a file at most and four of those at once, 64 KB of fields, 512 characters for each name in a recipe, 8 MB for everything that's kept. Facts are charged to the decode queue with their pixels. The limits are fixed until #112 is decided. Describe takes the facts from its own decode. *Not touched:* the encoded files that decode threads hold (#112, #18.3), and an explicit Describe on a dead share, which still has a thread to itself.
  - **#313, folders** (`28f28664`). The same rule for the tree. A tree asks again for what's waiting, and only while it's on screen. Listing 300 folders of 100 files was fastest one at a time on the Mac's own disk. On a share the differences between 1, 2, 4 and 8 were smaller than those between runs.

  | Probe, `--checks-only` | A | B |
  |---|---|---|
  | Copies with the old camera after a replacement | 2 of 2 | 0 of 2 |
  | New deck after 500 ms, the old one stuck | Loading, 0 copied | Ready, 1 copied |
  | Unreadable and untagged: same panel, same copy | Yes, yes | No, no |
  | Badge after the deck grew from 1 to 2 | 1 | 2 |
  | File reads for Details, Describe and an export together | 4 | 3 |
  | Kept after 1,281 entries with two long prompts each | 1,024 entries, over 32 MB | 188 entries, 6.3 MB |

  | p95, in the order A, B, B, A | A | B | B | A |
  |---|---:|---:|---:|---:|
  | Quiet tick, 50,000 folders, connected, µs | 1.04 | 1.13 | 1.08 | 1.08 |
  | Details miss, caller, µs | 45 | 48 | 47 | 50 |
  | Tap, sharp, ms | 0.128 | 0.162 | 0.127 | 0.115 |
  | Held, core tick, ms | 0.284 | 0.299 | 0.294 | 0.293 |
  | Resize, sharp, ms | 37.57 | 37.53 | 37.52 | 37.53 |

  - **How to repeat it.** The replay below with `e7360e29` for `b079ca43`. Changes to the probe are marked "Since the recheck": two reads inside one source instead of three, a wait after a copy, and the field `waiting` in `FsTreeIo`. Each fix was also taken out on its own, and a test failed every time (13 of 13).
  - **Found on the way.** The core's clock stands still while the app sleeps, so a wait measured from a key press was over at once after a rest. Fixed for copies. And **#315, not started**: a dead share can hold all the decode threads, so the next folder's pictures don't start. 8 of 8 stuck, and none of the next deck's reads had begun after 2 s. Older than all of this, and the same kind of problem as Rafael's second finding.
  - **Checked.** Core, decode, source, bridge and winit tests on the Mac and in the Linux container, with and without codecs, clippy on both, and 86 Swift tests. In the Mac app, on a test Mac: a photo replaced by another program under Details comes up with its own picture, size and camera on the next visit. With Details and Folders open the idle app used 0.02 s of processor time in 8 s, as before. An unreadable photo gives its reason, and a film plays on beside its details. Copy was only tried through the bridge, not with a real clipboard. The Windows x64 tests passed for `e7360e29` in CI.
  - **Still open.** On Windows x64 with a screen: Tab bringing the folders back, scrolling through 50,000 folders, the spinner's cost at 15 a second, and a photo that's replaced while Details is open. Windows ARM64, and a share that really stops answering, on any system. Windows and Linux never scroll the list to the current folder, which they never did.
- **Rafael · 2026-12-26 · Independent review at `b079ca43`.** Compared with `a45ef275` on the same Mac using separate release builds, synthetic inputs and a disposable profile. Checked Rowan's handoff and task criteria from `85c0410b`. [Findings and rollback checks](pre-1.0/core.md) · [Measurements and negative controls](pre-1.0/measurements.md).
  - **#310 ready to close** (`ed2ba8b1`, test timing `cbc9b2aa`, spinner `9c0c6b5d` then `b079ca43`). Each hidden state went from 120/120 frame requests to 0/120 in all 20 runs per revision. Old-root, never-answer and expansion checks passed. Keep the simultaneous-read limit as separate work.
  - **#311 keep the fix, hold for a test** (`e76fbc4d`). No missed version change in the tree mutators or bridge checks. The egui test passes even with a full traversal. Count row callbacks before clipping. A pre-existing badge missed playlist growth on both revisions.
  - **#312 hold** (`87a701af`). Reproduced stale Copy, starvation across decks, indistinguishable failed and untagged Details and missing byte accounting. The worker fixes caller latency. Keep that change while correcting these cases.
  - **Scope and handoff.** 174 selected core tests passed. Checked the Rust bridge and egui helpers in isolation and read the Swift and winit paths. No live window, real share, Windows build, Linux container run or independent host CPU measurement. Repeat reveal, scroll, resize, idle and Details on real hosts, including Windows ARM64. Check Windows x64 spinner cost after the final patch. The numbers in Rowan's entry below remain Rowan's and Ember's observations. Sections 4 and 5 still follow the targeted fixes. No change to product code or task status.
- **Rowan · 2026-12-26 · the first three independent fixes are built (#310, #311, #312).** Nothing else of this plan has been started. The host is an M-series Mac on macOS 27.2, the test Mac a macOS 27 VM, and Windows is native x64 (Ember).
  - **#310, sleep.** A pending folder read no longer counts as work. Only a tree on screen looks for its answers, each frame for 250 ms and then every 100 ms. Probe: 120 of 120 wakes while hidden before, 0 of 120 after. The Mac app with a folder that takes 60 s to read, processor time over 8 s while hidden: 0.11 s before, 0.02 s after, the same as with the panel closed. Windows x64 with 30 s reads: 31 ms hidden, 62 ms closed.
  - **#311, a quiet tree.** The tree has a version, its rows are made once per version and shared, and folders to read are only looked for after a change. Tick at p95, before and after: 100 folders 8 to 1 µs, 1,000 59 to 1, 10,000 607 to 1, 50,000 3,220 to 1. Both hosts lay out only the rows in sight. The Mac made a view for every row, and 60,000 folders froze it and then brought it down (an assertion in AttributeGraph). With 300,000 it now opens, scrolls and comes to rest.
  - **#312, details.** Whoever decodes a photo has all its bytes, so its facts come along with the pixels (5 µs at the median, 0.1 ms at p95, about 1 KB kept). What's missing is read by at most three threads, and a photo's read is dropped when nobody looks at it any more. A source that took 1.5 s held the caller for 1.5 s before, and not at all after. A file that couldn't be read was read again on every tick (131 times in 0.2 s), and now once per visit. Copy waits for the facts, and so does the prompt for a description, on its own worker. In the Mac app six 24-megapixel photos, an AI image and a damaged file all had their facts 0.15 s after the key.
  - **Still open.** On Windows, with a screen: Tab bringing the folders back, scrolling through 50,000 folders, and what a folder that's being read costs (24% of a core in a session without a screen, Ember; egui's spinner draws as often as it can. The row now has our own, 15 times a second, to be measured again). Windows ARM64 hasn't been tried. Reading a folder still asks the disk about each entry, which is slow on a share. The first picture of a folder is still decoded on the UI's thread, as before.
- **Rafael · 2026-12-26 · Original #309 baseline at `a45ef275`.** Reports, diagnostic probe and a benchmark interpretation note only. No application changes, feature implementation, new dependency, commit or push by this review. Existing feature tasks retain their status and owners.
- Measured in a disposable export of `a45ef275` on macOS 27.2 arm64, pinned Rust, locked release profile, default features and synthetic inputs. Reviewed the follow-on `776187f1` component change in source. It adds component state and a wake deadline. Provider installation and permission to process a folder remain separate. Measurements refer to the earlier revision.
- **Checked** 350 shared application tests, 52 pure core tests, one picker privacy integration test and one bounded prefix test. The wake diagnostic reproduced the bug on that baseline. See the #310 recheck above. See the [lab notes](pre-1.0/measurements.md) for the filters, caveats and replay instructions.
- **Original host checklist.** Mac and Windows ARM64 need live keyboard, focus, resize, idle-wake, accessibility and playback checks. Windows x64 needs the same with the codec build plus a slow share and scaling checks. Linux needs the winit gate, IME and packaged playback. Test both appearance modes. The Mac and winit reviews here were source-based. No hardware presentation or user study is claimed.
- Coordinate proposed changes to `AppCore`, `CoreModel.swift`, the Mac bridge and `main.rs` with the speech and components owners. The first patch was the isolated tree regression and fix in #310. Keep the current viewer and strip reachable throughout any later Browse trial. Compare both paths with the same corpus and retire the fallback only after both hosts pass.
