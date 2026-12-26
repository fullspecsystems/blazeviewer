# Refactors With a User-Visible Payoff

[Review overview](../pre-1.0-review.md) · Rafael · #309 · 2026-12-26 · Source analysis at `a45ef275`

**Start with work that should stop.** A hidden tree can keep requesting ticks, an unchanged tree rebuilds rows and a single metadata miss can stall input. These are specific reasons to change ownership. The size of `AppCore` alone would be a poor reason to move the presentation engine.

## Where Change Accumulates

The [July audit](../../plans/technical-debt-audit.md) led to real improvements. #125 split orchestration into concerns, #126 moved scan and archive policy into shared code and #128 addressed test structure. The old monolithic file is not the current design. Keep following [Where code goes](../../../docs/where-code-goes.md). The next problem is how many places have to agree about an item's identity, lifetime and applicable commands.

In `cd1358d8..a45ef275`, from the December 11 snapshot to December 26, 482 non-merge commits touched at least one of the source paths sampled below after excluding the crate rename. Counts overlap. Lines include comments and tests.

| File | Lines before | Lines now | Commits touching it |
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

### 1. Let the Viewer Sleep After a Folder Read

**Reproduced.** A worker finishes while Folders is hidden, closed or replaced by Thumbnails. Each of those states kept asking for a wake within one frame for 120 out of 120 synthetic ticks. Showing Folders again cleared the condition. Repeated 20 times. [Reproduction](measurements.md)

- [`work_pending` and `tick`](../../../crates/blaze-app-core/src/app_core_impl.rs) count a nonempty `fs_tree_io.pending` as work. The latter calls `drive_fs_tree` only for the visible filesystem tree. [`drive_fs_tree`](../../../crates/blaze-app-core/src/app_core_impl/tree.rs) removes paths from the pending set when draining replies. Hiding clears visuals, leaving the request alive. A finished worker by itself cannot clear the set.
- **First failing test.** Deliver one response after Tab, close or switching tabs. After unrelated work settles, require no frame-rate deadline from the tree. Reveal it and require the right children exactly once. Repeat with a superseded root and a read that never answers. Check a real paused window with no input.
- **Smallest intervention.** Separate collecting existing replies from discovering new reads and presenting rows. Quiesce hidden polling. A hidden pane may defer collection until reveal if the queue is bounded and it requests no wake. Ensure re-rooting retires the old receiver. Do not launch reads on a hidden pane or synchronously join a blocked filesystem call.
- **Roll back** if a visible completion needs a mouse move, an old root leaks into a new one or expansions vanish. Test shell wake schedules as well as core effects before closing the issue.

### 2. Make a Quiet Panel Cheap

**Measured.** With a single expanded root and 50,000 directory children, an unchanged open tree cost about 3.5 ms per core tick at p95, against about 0.001 ms closed. At 100 children it was under 0.010 ms open. The count is expanded rows, not the number of media files. UI drawing was excluded.

[`FsTree::rows`](../../../crates/blaze-app-core/src/fs_tree.rs) creates owned rows, names and paths. The core builds them to find loading nodes. The Mac also repulls the tree across FFI on `PanelsChanged` while visible. `CoreModel.refreshTree` constructs Swift rows for the entire list and `FolderTreePanel` uses a `VStack`. On winit, `PanelFrame::snapshot` collects rows when the overlay draws. The renderer already throttles redraws. Do not attribute the measured core cost to either UI.

- Record a need for children on expand, reveal or re-root. Limit concurrent reads. Keep a version for the visible row model and deliver immutable rows only after a change. Use a bounded window in the host if profiling warrants it. Reuse the strip's visible range approach.
- For the inspector, `tick` compares `inspector_snapshot` while visible. Cached OCR paragraphs are cloned by `text_panel`. The transcript already uses a page version. Copy that pattern when justified, especially for results and source text. A compact change key must include asynchronous status, content and the actual displayed item. Never key it solely to pointer activity or navigation.
- Test unchanged, open, close, loading, partial, cancellation, error, resize and motion. Instrument rows built, host pulls and bytes copied. Require zero full-tree builds on unchanged ticks and equivalent visible rows after every transition. Keep a debug comparison against the old projection until both hosts agree.

### 3. Give Metadata Reads a Budget

**Confirmed synchronously.** [`ensure_exif_cached`](../../../crates/blaze-app-core/src/app_core_impl/meta.rs) can call `shared_bytes` for an image on its caller and can stat an archive path. A simulated 20 ms read stalled that same thread. The native inspector calls this after settling. Waiting until the user stops protects blazing, but the user's next key can arrive during the read.

- Create a slow or failing source first. Assert that the UI-facing request returns before the read is released, a missing tag differs from a failed read, failed reads do not retry on every tick, and a stale result never updates a new item. Include a changed file with the same name. Verify copy, exports and prompt generation while facts are partial.
- Reuse available decoded facts first. Move remaining reads to a cancellable worker with explicit limits and purpose. Inspect `media_details.rs` for the loading/error and generation pattern. Current Details gets priority over a background filter. A single-flight probe scoped to the displayed item must never be commandeered by a tree search.
- `trim_caches` reduces metadata, EXIF, OCR and description maps from over 5,120 entries to 4,096 near the current item. This is useful locality for a viewer. Give search its own byte limit so it cannot evict the active neighbourhood or retain a large amount of text under a count limit. Budget in-flight buffers, returned data and host copies. See #112 for hardware budgets.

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
