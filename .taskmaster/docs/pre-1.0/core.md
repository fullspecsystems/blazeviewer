# Refactors With a User-Visible Payoff

[Review overview](../pre-1.0-review.md) · Rafael · #309 · 2026-12-26 · Baseline `a45ef275` · Review at `b079ca43`

**Keep the three performance changes.** The hidden tree sleeps, quiet ticks reuse rows and a Details miss releases the caller. Close #310, strengthen one test for #311 and keep #312 open for correctness and resource limits. The [lab notes](measurements.md) separate my measurements and negative controls from Rowan's host results. Source lines below refer to `b079ca43`.

## Where Change Accumulates

The [July audit](../../plans/technical-debt-audit.md) led to real improvements. #125 split orchestration into concerns, #126 moved scan and archive policy into shared code and #128 addressed test structure. The old monolithic file is not the current design. Keep following [Where code goes](../../../docs/where-code-goes.md). The next problem is how many places have to agree about an item's identity, lifetime and applicable commands.

In `cd1358d8..a45ef275`, from the December 11 snapshot to December 26, 482 non-merge commits touched at least one of the source paths sampled below after excluding the crate rename. Counts overlap. Lines include comments and tests.

| File | Lines before | At `a45ef275` | Commits touching it |
|---|---:|---:|---:|
| `blaze-app-core/src/app_core_impl.rs` | 8,996 | 9,926 | 131 |
| `blaze-app/src/main.rs` | 6,877 | 8,394 | 124 |
| `blaze-mac-ffi/src/lib.rs` | 6,988 | 9,408 | 117 |
| `BlazeViewerMac/CoreModel.swift` | 4,187 | 5,554 | 112 |
| `blaze-app/src/panels_ui.rs` | 4,679 | 7,019 | 58 |
| `blaze-app-core/src/app_core.rs` | 1,036 | 1,190 | 56 |

Fields declared on `AppCore` rose from 189 to 229. Of 56 commits touching its declaration file, 43 also touched the winit entry file. Of 112 touching `CoreModel.swift`, 93 touched the Mac bridge. Some changes necessarily cross those boundaries. Co-edits identify review pressure, not defects. The body of `tick` grew from 604 to 695 lines. `request_prefetch` grew from 577 to 612 and `drain_results` from 488 to 494. Measure these paths before extracting anything.

**Counting rule.** Use `git log --no-merges --format=###%h --name-only cd1358d8..a45ef275`, omit `c91d32e5` (#187), normalize `crates/pb-` to `crates/blaze-` and count each path once per commit. Include Rust under `crates/*/src/` and Swift under `mac/Sources/BlazeViewerMac/`. Count struct declarations matching `^    (?:pub(?:\(.+?\))? )?\w+:` within `pub struct AppCore {` to its unindented closing brace. Count method lines from the four-space `pub fn` through its four-space closing brace. These are text counts, including conditional declarations.

## Work in Order

The order still holds. Finish the targeted fixes below, then address identity (section 4) before broader lifecycle and command cleanup (section 5). The stale Copy and missed count update both make identity and invalidation more urgent. Neither justifies moving the presentation engine or rewriting `AppCore`. Sections 4 and 5 retain the original analysis and baseline timings. They were outside this recheck.

### 1. Let the Viewer Sleep After a Folder Read

**#310 ready to close.** `ed2ba8b1` changed scheduling, `cbc9b2aa` settled unrelated strip work in the test, and `9c0c6b5d` then `b079ca43` changed the Windows/Linux spinner.

**Baseline at `a45ef275`.** A worker finishes while Folders is hidden, closed or replaced by Thumbnails. Each of those states kept asking for a wake within one frame for 120 out of 120 synthetic ticks. Showing Folders again cleared the condition. Repeated 20 times. [Reproduction](measurements.md)

At baseline, [`work_pending`](../../../crates/blaze-app-core/src/app_core_impl.rs#L558) treated every pending path as work but only visible Folders drained the replies. At the reviewed revision, `tick` drives a visible disk tree only (1952), with a [separate deadline](../../../crates/blaze-app-core/src/app_core_impl/tree.rs#L608) while waiting. Hidden panes launch no new reads and request no polling. Existing workers can finish. The tree takes their replies on reveal without joining a thread.

| Original check | Independent result |
|---|---|
| Hide with Tab, close or switch to Thumbnails, with or without a reply | **Met.** Controlled completions fell from 120/120 frame wakes to 0/120 in each of 20 runs per state. No later deadline either. `tree.rs:914` also covers no reply and checks children after reveal. |
| Visible result appears without input, including after a long wait | **Met in core.** `tree.rs:947` checks an early frame, backoff, partial results, `PanelsChanged` and final sleep. Code polls per frame for 250 ms after the latest launch, then every 100 ms. The test bounds the wait but does not pin the exact transition. A never-returning call continues slow visible polling. |
| Old root cannot leak, user expansions survive | **Met.** Replacement discards the receiver before draining (`tree.rs:486–551`). `tree.rs:987` sends to the old channel before and after replacement. `tree.rs:1034` preserves a chevron expansion across all three ways of hiding. Moving up intentionally retains the subtree. The probe delivered child and parent replies in both orders. |
| Shell schedules, real paused window and processor cost | **Partial.** Traced `CoreModel.swift:3435,3801` and `main.rs:4685,6400`. The [spinner test](../../../crates/blaze-app/src/panels_ui.rs#L6112) passes in isolated egui. It measures a requested delay. Rowan and Ember supplied the live idle figures in the [handoff](../pre-1.0-review.md#handoff). I did not repeat them. |

**Follow-up.** [One thread per requested folder](../../../crates/blaze-app-core/src/app_core_impl/tree.rs#L598) still allows an unbounded number of outstanding reads and queued replies. Start trials with four active reads per viewer, at most two on one slow volume. Prioritize the current reveal. Keep retired reads charged until exit, drop obsolete queued work and ensure a blocked volume leaves local work a slot. This is a proposed starting point. Measure cold local and shared storage before settling on it.

**Roll back a scheduling change** if completion needs a mouse move, an old root appears or an expansion disappears. None occurred headlessly. Repeat on live hosts, particularly Windows Tab reveal and spinner cost. No automated test here covers OS scheduling or power.

### 2. Make a Quiet Panel Cheap

**#311 keep the implementation, hold for the layout test.** `e76fbc4d` removed the repeated projection. Quiet ticks with 50,000 children and a connected receiver fell from 3,533 to 1.71 µs at p95.

**Baseline at `a45ef275`.** With a single expanded root and 50,000 directory children, an unchanged open tree cost about 3.5 ms per core tick at p95, against about 0.001 ms closed. At 100 children it was under 0.010 ms open. The count refers to expanded folder rows. UI drawing was excluded.

Previously the core built owned names and paths just to find loading nodes. The Mac rebuilt all Swift rows on `PanelsChanged` and used a `VStack`. The winit snapshot collected rows on redraw. The baseline above measured core work alone.

- **Met in core.** [`FsTree`](../../../crates/blaze-app-core/src/fs_tree.rs#L323) assigns distinct versions across trees, invalidates its shared rows on children, count changes, expand/collapse/toggle, current-folder changes and moving up (385–479). Show Archives changes cause replacement in `tree.rs:496–526`. No direct row mutator missed a version. `tree.rs:1006` checks lazy construction, version, pointer reuse and no panel signal over 50 quiet ticks. `fs_tree.rs:576` checks 7,200 seeded transitions against a fresh projection and compares unread paths with loading rows. It exercises tree mutations directly and misses some events that should cause one.
- **Mac bridge checked in isolation.** [`TreeRows`](../../../crates/blaze-mac-ffi/src/lib.rs#L198) keeps an immutable snapshot. Tested a parent row shifting depth and current index, a late current child, a changed count with the same length and the old snapshot staying intact. Disk snapshots use the tree version. Other sources report zero to force refresh (1220–1252). [`refreshTree`](../../../mac/Sources/BlazeViewerMac/CoreModel.swift#L1697) retains rows through the fade, compares versions on reveal and bumps the observed `treeStamp` read by `treeRow` even if length is unchanged. Current-row lookup still scans on refresh and getters clone strings. No measured pull or byte counts.
- **Missing host coverage.** [`FolderTreePanel.swift:73–96`](../../../mac/Sources/BlazeViewerMac/FolderTreePanel.swift#L73) uses `LazyVStack`. Try opening a deep folder whose path arrives before its current row. The path-only scroll callback can see `nil` first and the later row alone does not change the path. I verified that ordering at the bridge. A missed scroll remains a hypothesis. No full host comparison of partial reads, errors, cancellation, resize or fast scrolling. `folder_tree.rs:371` represents a failed directory read as empty.
- **Test gap to close.** [`rows_in_sight`](../../../crates/blaze-app/src/panels_ui.rs#L3438) visited 13 rows on the 300,000-row fixture. The [test](../../../crates/blaze-app/src/panels_ui.rs#L6150) passed even with a control visiting every row. It counts intersections after clipping. Count callback invocations before any clipping, bound them per layout pass and retain the geometry comparison. Require the all-row control to fail.
- **Pre-existing count bug, separate follow-up.** With an already loaded recursive tree, append a second item in the displayed folder, then tick five times. Both builds still say 1. The new version stays unchanged. [`drive_fs_tree`](../../../crates/blaze-app-core/src/app_core_impl/tree.rs#L571) updates badges only on movement or directory completion. [`extend_playlist`](../../../crates/blaze-app-core/src/app_core_impl/nav.rs#L470) supplies neither. Invalidate counts on deck content changes, including same-length replacements, clear vanished counts and publish changed rows. The count cache at `tree.rs:89` knows only root and length. Add a regression for growth before changing it.

**Reconsider the cache** if rows diverge from fresh projection, unchanged ticks rebuild or a host retains the wrong snapshot. The reproducible count failure is upstream of both projections. Keep the separate Text finding open. `inspector_snapshot` still clones cached OCR paragraphs while visible. A future change key needs status, content and displayed identity, as in the versioned transcript.

### 3. Give Metadata Reads a Budget

**#312 hold.** `87a701af` fixed the caller stall. Stale Copy and starvation across decks still violate the requested behaviour. Keep the asynchronous path. Restoring the synchronous read would restore the input stall.

**Baseline at `a45ef275`.** [`ensure_exif_cached`](../../../crates/blaze-app-core/src/app_core_impl/meta.rs) can call `shared_bytes` for an image on its caller and can stat an archive path. A simulated 20 ms read stalled that same thread. The native inspector calls this after settling. Waiting until the user stops protects blazing, but the user's next key can arrive during the read.

**What passed.** [`ensure_exif_cached`](../../../crates/blaze-app-core/src/app_core_impl/meta.rs#L389) delegates ordinary disk photos and archive size requests. The Photos branch assumes bytes already in memory. A 20 ms injected miss fell from 30.04 ms to 45.38 µs at caller p95 in the first pair. Completion still took 31.12 ms at p95. A failed read was attempted once per visit, with retry on return. Hiding cancels interest in an ordinary photo unless Copy still needs it. The [new tests](../../../crates/blaze-app-core/src/app_core_impl/details_read_tests.rs#L145) cover late items, cancellation, retries, first decode, prefetch, deferred Copy and app-initiated invalidation. The preview flag does not guarantee that the JPEG prefix-only branch ran.

**Findings in priority order**

1. **High · Stale facts at the same path.** [`poll_details_probe`](../../../crates/blaze-app-core/src/app_core_impl/meta.rs#L598) checks deck generation and name. The cache hit at line 391 needs only an index. Start Copy Image Details on a synthetic JPEG, wait for the worker to release its source, overwrite with an equal-length JPEG of a different make before polling, then copy again. Both copies reported the old make. Rebuilding the deck returned the new one. A save or undo explicitly forgets facts. External replacement does not. Carry a source revision through reads, decoded facts and cache reuse. Validate off the UI thread, invalidate and retry or cancel the copy if the displayed item has changed. [`FileStamp`](../../../crates/blaze-app-core/src/file_stamp.rs#L9) is a starting point with size and modification-time limits. Add same-path tests before poll and on a warm hit.
2. **High · Blocked reads can starve a new deck.** [`Readers::run`](../../../crates/blaze-app-core/src/media_details.rs#L126) allows three active jobs per core and keeps the latest waiting job. [Cancellation](../../../crates/blaze-app-core/src/media_details.rs#L274) cannot interrupt a blocked open, read or `shared_bytes`. Even interruption between chunks falls into a size lookup that can block again (279–282). Hold all three inside the source, replace the deck and request Copy on a local photo without decoded facts. After 500 ms it was still `Loading` with zero copies. Releasing the gates delivered just the new make. Without a return there is no deadline that frees a worker. Decode can satisfy ordinary Details and Copy independently, but raw generation data still needs the reader. Reserve local capacity or isolate slow sources within the cap. Bound the user-visible wait with a clear failure and retry. Do not replace stuck threads without charging them.
3. **Medium · Failed and untagged look alike.** Compare a valid untagged JPEG with a read error and the same size hint. Internal states differ, and Copy Generation Prompt says “No generation metadata” versus “Can't read this file”. The [Details rows](../../../crates/blaze-app-core/src/app_core_impl/meta.rs#L274) and [Copy Image Details](../../../crates/blaze-app-core/src/app_core_impl/clipboard.rs#L175) were identical. Mark partial results and give an explicit failure when no facts can be copied. The retry test only checks that loading and unknown size disappear.
4. **Medium · Count limits leave bytes unaccounted for.** [`trim_caches`](../../../crates/blaze-app-core/src/app_core_impl.rs#L2302) previously trimmed all four maps above 5,120 to 4,096. Now EXIF alone trims above 1,280 to 1,024 with a displayed item. [The decode queue](../../../crates/blaze-app-core/src/decode_pool.rs#L936) charges pixels only. Retained EXIF values have individual limits and [prompts](../../../crates/blaze-app-core/src/genmeta.rs#L161) have a 16 KiB limit each. Two long prompts per entry can consume 40 MiB at 1,280 entries before other allocations. The 1 MiB read loop accumulates the whole file. Budget encoded buffers, returned facts, retained strings and copies together. Test large inputs and multiple in-flight jobs under the hardware budgets in #112. No total byte ceiling or peak-memory test was found for this path.

**Other failure and rollback checks**

- **Different item or deck.** The ordinary rebuild clears probes and cached facts (`nav.rs:204–215`). The gated test produced no stale copy across decks. Decode results pass validity checks before [facts are accepted](../../../crates/blaze-app-core/src/app_core_impl.rs#L4894). The isolated generation and changed-name tests at `meta.rs:1112,1131` leave a `Loading` placeholder after rejection. Require a retryable state when adding the revision guard. No such orphan was observed in the full rebuild.
- **Late decoded facts.** [`take_facts`](../../../crates/blaze-app-core/src/app_core_impl/meta.rs#L507) satisfies pending Copy except raw generation data. It checks only whether generation metadata exists. Add an equal-size, changed-prompt refresh check. Whether a host misses that update is unverified.
- **Copy, export and AI.** With the first read held, the probe verified no premature copy, a completed default PNG export, a local mock Describe prompt containing the make and one correct copy after release. Four source reads occurred. [Describe](../../../crates/blaze-app-core/src/app_core_impl/describe.rs#L209) can read facts and pixels separately and [export](../../../crates/blaze-app-core/src/export_worker.rs#L219) reads its own source metadata. Neither shares the three-reader cap. No system clipboard, real model, metadata-preserving export or live host involved.
- **Stop conditions.** Wrong or stuck results block closure even when the caller is fast. Retest on a real slow share and both hosts. Keep first-image synchronous decode separate from the Details result. The original priority rule still holds. A background filter must not take the displayed item's reader or evict its neighbours.

### 4. Separate a Result's Position From Its Identity

[`install_playlist` and `extend_playlist`](../../../crates/blaze-app-core/src/app_core_impl/nav.rs) already distinguish replacement from growth. Replacement stops playback, clears index-based caches, advances generations and may save a folder. Growth depends on append-only indices, checking the displayed and previous last items for movement. A ranking change can reorder only the middle, or leave the length unchanged. Neither path is a safe way to publish new matches.

The [selected strip](../../../crates/blaze-app-core/src/app_core_impl/selection.rs) is the best demonstration of a view over a deck. It already maps cells to items, changes navigation and asks for the right neighbours. Its assumptions matter.

| Invariant today | Counterexample from search | Required proof |
|---|---|---|
| `ThumbDemand::rank` uses binary search and `Thumbs::cell_of` uses a partition point over increasing indices. | The first three hits in relevance order are 80, 2, 9. | Every visible row maps back to itself, independent of sort order. Use an inverse lookup or an ordered subset fast path. |
| `Selection::random` scans selected indices for each step. The selected prefetch window repeats steps. | Sixteen choices from one million selected items took over 9 ms at p95 in isolation. | Precompute or incrementally maintain traversal when the view changes if the user needs random results. Never sort one million items on keydown. |
| `among_selected` only constrains Next while Selected is visible. | A result opens full-window with no strip. | Make result navigation explicit with a persistent scope cue and return command. Ordinary viewer behaviour resumes on exit. |
| The current item index, a folder-relative ID and a physical path answer different questions. | Two archives contain the same basename. A directory is rescanned. A PDF page has no independent file. | Resolve source plus identity and revision before a seek or mutation. Reject stale commands. Keep a physical file operation separate from a virtual result. |

First test a pure ordered view with randomized insertions, deletions, stale responses, ties, anchor disappearance and selection ranges. Let the current strip use the simplest existing path until a second ordering actually needs the new one. Keep ring ownership and decode validity domains intact. Address cache continuity after a real sort or delete under #245 separately.

### 5. Reduce the Number of Places a Feature Has to Touch

- **Constructor.** `new_host` starts from `headless`, creates a live pool and loads preferences. `App::new` on winit constructs a second large literal with a resolved source. Share subsystem defaults first. Test parity on a fresh launch, launch with files, a non-default keymap, pinned picker and disabled capabilities. Leave window creation and feature-specific engines to the hosts. Avoid constructing a throwaway pool on every real startup.
- **Commands.** Resolve intent from focus, modal state, target and available capabilities. Let the shell own native field editing, IME and responder details. Require the same enablement and target from a key, menu, toolbar or context menu. Preserve key-up delivery and cancellation on focus loss. Start with Find because both hosts already special-case it. Check #246 before broadening batch actions.
- **Feature lifecycle.** Specify what changes on navigation, reorder, new deck, new search scope, close and shutdown. `empty_deck` and `install_playlist` contain similar invalidation lists. Put a subsystem's cancellation and cleanup with that subsystem. Test each path before hoisting common calls. A query change must never look like a new deck.
- **Scheduling.** Keep the viewer's decode/present loop in control. Prefer event-driven or coalesced wakeups for background work. Preserve priority for visible playback, the requested frame, nearby navigation and parked refinement. Back off search reads on navigation, playback starvation or memory pressure. Separate queued bytes from active job count. A cancelled worker still consumes resources until it exits.

**Leave alone for now.** No wholesale `AppCore` rewrite, common UI toolkit, generic plug-in API or change to ring residency. No new global event bus for state that already has an owner. Split only where a test demonstrates an independent lifetime, repeated work or a conflicting policy. [Text viewing](text.md) is a concrete way to test whether these boundaries hold.
