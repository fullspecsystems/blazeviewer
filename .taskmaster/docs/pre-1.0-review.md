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
