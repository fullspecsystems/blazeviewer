# What Blaze Needs for Private Search

[Review overview](../pre-1.0-review.md) · Rafael · #309 · 2026-12-26 · Baseline `a45ef275` · Related work in #205, #243, #259, #260, #293, #305 and #308

**Decide before 1.0 what a result means, who may read a file, and when to forget it.** Leave the choice of model and index open. The first useful search can combine a path, date and file type with existing timed words. That will still work on a machine with no model installed.

The owner wants fast, private viewing and powerful search. The costliest misstep would be quietly analysing a whole library to make a search box look instant. Even on-device inference takes time and the resulting index could reveal as much as a viewing history. The owner ruled out harvesting family names. This document proposes boundaries and tests. There is no search feature or new consent in this revision.

## Start With the Question

| Request | What counts as evidence | What the result should do |
|---|---|---|
| Find videos with the word “Rush” | A timed occurrence in a specified subtitle track or a transcript. A filename containing “Rush” is a different kind of match. | Show one row per recording with the source, time, excerpt and number of matches. Open the chosen occurrence with a short lead-in. Keep the result set available. |
| Find photos of a blue car | Existing image captions and keywords can match words. A local visual model could rank likely pictures or describe an explicitly narrowed set. A colour tag alone cannot establish which object is blue. | Separate text evidence from likely visual matches. Let the user inspect the photo. A missing word in a caption does not rule the car out. |
| Find a family video | Use a folder, album, date, user-supplied keyword or words in the recording. Being mentioned or speaking does not establish who appears in the picture. | Ask for an existing album or narrower clue when needed. No inferred family relationships, harvested names, face gallery or cross-recording voice identity. |
| Show July videos recorded on a given camera, with “Rush” spoken | Type and known recording date narrow the candidates. Read missing camera facts where supported. Then inspect the requested kind of words. | Show which date field and which track were used. A subtitle match may be a translation. It is evidence of a subtitle, not proof of the exact words spoken. |

### A Proposed Interaction

1. Open **Browse** and choose a folder. The scope reads **Trips · Include subfolders**. Starting in an album or archive uses that place's own scope. Merely expanding Folders cannot widen it.
2. Pick **Videos** and **Recorded in July**. File names and known facts appear first. Missing dates stay **Unknown** until resolved. A file's modified date must never silently stand in for the recording date.
3. Enter **Rush** and select **Subtitles and transcripts**. Show existing hits immediately. An illustrative status might read **12 matches · 84 of 120 videos checked · 31 need transcription · 5 unavailable**. The four categories have different meanings. The 12 matches are among the 84, and 31 + 5 + 84 accounts for the 120. Show partial recordings separately, with hours covered when known.
4. Offer **Transcribe 31 videos on this device** only if time, permissions and a local engine permit it. Explain the duration to analyse, likely cost when known and how to stop. Request a missing model separately. There is no automatic captioning, network endpoint fallback or iCloud fetch.
5. Open a hit at its timestamp, step to the next matching recording, return to the same row. **Stop Analysis** cancels pending work and keeps partial results labelled. **Close Search** releases search-owned data and ends its permission to read. Neither action stops playback.

If a field is required but unavailable, report **No matches in the files checked** with counts. Only use **No matches** for complete coverage of the requested scope and evidence type. With ranked visual suggestions, report what was analysed and how the list was limited. Never imply exhaustive detection.

## What the Code Already Knows

Paths below are relative to [blaze-app-core/src](../../../crates/blaze-app-core/src/) unless qualified. These are observations at the baseline.

| Existing code | Keep | Change before using across files |
|---|---|---|
| `walk.rs` and `scan.rs` | Sorted traversal, closed Photos packages, media admission, companion handling | A walk drops failed reads. A playlist excludes unsupported files and may group several files as one title. A search needs explicit skipped/unknown counts and its own scope. |
| `app_core_impl/compare.rs::item_id` and `selection.rs` | Reassociating marks when indices move, stable library IDs | Pair identity with its source and a content revision. A path can be reused, an archive entry name can recur and a current deck index can change. Verify again on open. |
| `app_core_impl/meta.rs::ensure_exif_cached` and `media_details.rs` | Typed facts and the existing asynchronous media probe | Still-image cache misses can synchronously request the whole file. The single active Details probe belongs to the visible item. A search must neither invoke it repeatedly nor replace it. |
| `transcription/store.rs` and `app_core_impl/transcription.rs` | Timed words, completed spans, model and language. The store keeps up to 32 transcript keys and `tick_transcription` clears on deck generation changes. | The current key uses `details_gen` and an item index. `transcript_key` sets `track: None`. Prove which audio stream was decoded. An unresolved stream cannot be advertised as a particular track. A count cap alone does not bound bytes. |
| `app_core_impl/transcript_tab.rs` and `transcription/text.rs` | Existing text subtitle tracks, timed words, paragraphs, links to playback. `transcript_find` lists up to 1,000 excerpts. | `Page::find` folds text and collects all substring matches before the list cap. Reusing that over a library would allocate unnecessarily. Preserve today's in-transcript Find. Give a whole-word request an explicit token boundary rule. |
| `app_core_impl/describe.rs` and `frame_capture.rs` | A description is tied to the displayed frame. The worker rejects stale generations. | Ask can replace the general description. The cache contains answers and errors too. Do not treat arbitrary cached strings as factual captions. Record result type, origin, frame, language and model at production, or leave the value out. |
| `settings.rs`, `app_core_impl/describe.rs::describer_from_settings` and `app_core_impl/library_describe.rs` | Explicit provider selection and a separate opt-in for automatic descriptions. Library auto-describe is gated. | `Auto` can choose a server. `LocalEndpoint` is a configurable URL. Reusing either for unattended library work could send media elsewhere. Search needs a local-only capability with no implicit server path. |
| `app_core_impl/nav.rs::install_playlist` | The right place to replace a deck when the user opens something | It stops playback, clears caches and can update the picker folder. Search, sorting and preview highlights must not take that path. |

**A test that changed the recommendation.** Four synthetic timed words, “Rush, brush rushing RUSH.”, give four hits with today's Find. Two are the requested word. That is sensible for searching inside a transcript as you type. For a library query, let the user choose words or substrings, preserve original byte offsets through Unicode folding and link to the original timed words. Check punctuation, apostrophes, non-space-delimited scripts, overlapping subtitle and transcription hits and a word across two processing chunks. [Measurements and replay](measurements.md)

## Boundaries Worth Establishing Now

These are responsibilities for future work. They can be demonstrated with synthetic events before adding a service, an index or a dependency.

1. **Scope.** The user chooses a root, inclusion of subfolders, source kind and allowed evidence. An in-memory session owns the scope and its cancellation token. A new root creates a new generation even when revisiting the same path. An edited query changes the request number independently.
2. **Enumeration.** Emit bounded batches of names, relative paths, source-specific references, kinds and known facts. Retain original path bytes separately from display strings. Publish read failures without logging private paths. Do not touch contents to answer a name query. Reuse a complete in-memory listing when its inclusion rules agree. Leave the active playlist alone.
3. **Facts.** A provider can supply a typed value with a source, revision and optional page, frame or time interval. Examples include recorded date with known or unknown offset, an embedded caption, a word at 02:14 on track 2, OCR on page 7 and a model suggestion. Record availability separately from the value. Unknown, partial, complete, excluded, cancelled and failed require different answers.
4. **Matching.** Apply inexpensive exact constraints first. For AND, discard known failures and carry unknowns forward. For OR, an unavailable branch cannot turn a possible match into a negative. Negation requires complete evidence. Exact matches and ranked suggestions get distinct labels. A language model may eventually translate everyday wording into visible, editable constraints. It gets no authority to widen the scope or access files.
5. **Results.** Publish an ordered list of references and a reason for each hit. Keep a reverse lookup, a stable cursor, exact timestamps where available and separate coverage totals. Changing rank or sort cannot move the item being viewed or retarget a command. Coalesce updates. Offer new ordering at a stable point when it would displace the focused row.
6. **Open and return.** Revalidate the item, track and revision. Resolve through the existing open and seek routes. Seek only once the matching recording is ready and the request still belongs to it. Preserve the result position independently of the deck. If the file changed, show that and offer to check again. Never seek a different item at the same index.

A useful acceptance rule for an asynchronous completion is that scope, subject, revision, provider settings and requested range must still match. Only the live query may publish results. A late fact may be reused within the same authorized scope if independent of the query and still valid. Closing the scope takes precedence over reuse. Retire cancelled buffers and account for in-flight work even when the underlying API cannot interrupt immediately.

**Where to put it.** Keep path access and read limits in `blaze-source` or the existing source adapter. Keep deterministic order and navigation in `blaze-core`. Give session decisions and fact matching a testable subsystem in `blaze-app-core` with its `app_core_impl/` counterpart. Keep host-specific permission, text input, rendering and model mechanisms in the hosts. A provider must work with an explicit item and budget without making it the displayed item. Use the existing component work for optional engines. At `776187f1` the shared layer has landed since the baseline. A component's presence means it can run, never that it may inspect a library.

## Privacy Contract

| User action | Allowed work | What survives |
|---|---|---|
| Ordinary viewing or typing a path filter | Existing viewing behaviour. Filter names within the chosen scope. No new AI jobs, model downloads or content uploads. | Existing settings only, including the one explicit-open picker exception in [ADR-022](../decisions.md). No search history. |
| Search available facts | Read facts already available in the chosen scope. On demand, run bounded local metadata or text-track reads that the selected filters require. | Search-owned data in RAM for the scope only. Borrowing a viewer result does not extend its original lifetime. |
| Analyse missing content | Show the scope, evidence type, item count or duration, local engine and any required download. Run only the approved work. Keep cloud-only originals, encrypted members and external model servers out by default. | Requested model components may remain installed. No media identifiers, words, prompts or derived features in their installation records. |
| Stop, close or quit | Stop scheduling immediately. On scope close revoke access, discard results, pending seek, snippets, query text, models' per-item state, temporary indexes, view snapshots and queued completions. | Stop alone keeps current partial results. Close and quit leave no app-maintained search trace. Ordinary playback keeps only its own existing state. |
| Save a reusable index | **Outside this proposal.** A later, separate opt-in would have to cover location, scope, what can be inferred, update/removal, backup exposure and deletion. | No persistence by default. Even hashes, embeddings, thumbnails and “recent query” completions count as derived history. |

Avoid native search recents, saved-window query restoration, pasteboard writes without Copy, path-bearing diagnostics, temporary extraction, database journals, spill files and helper caches. Use synthetic canaries in file names, metadata, captions and queries. Check application directories, temp files, child processes, logs and network requests while running, after cancellation, after a forced exit and on relaunch. An empty directory at exit cannot detect create-then-delete writes. Separate approved model maintenance traffic and the explicit picker exception in the test. The guarantee concerns Blaze-maintained traces. It cannot control OS, network share or backup records.

## When a Vector Store Pays for Itself

A vector index speeds up looking through features that already exist. It cannot avoid creating them. The expensive question is how many files or recording hours must be processed for a useful answer.

| Illustrative workload | Entire scope | After reducing candidates to 1% |
|---|---:|---:|
| 100,000 photos at an assumed 1 second per generated caption, serial | 27 h 47 min | 16 min 40 s |
| 100 hours of audio at an assumed 10× real time | 10 h | 6 min |
| One 512-value, 16-bit vector per photo for 100,000 photos | 97.7 MiB | 0.98 MiB |

These are arithmetic examples. They exclude I/O, metadata filtering, model loading, index structures and contention. One million such vectors alone take about 977 MiB. Sampling a two-hour video every five seconds adds 1,440 vectors and still misses short events. Use actual delivery rates for any estimate in the app. The [speech plan](../transcription-plan.md) has prior machine-specific trials.

**Decision order**

- Establish file, metadata and timed-text precision and coverage first. For repeated word queries compare streaming scans with a bounded in-memory word-to-time lookup. Exact words do not require embeddings.
- Test local visual ranking only on a labelled set with hard negatives such as a red car against a blue wall. Compare caption-only, direct image/text similarity and a combination using the same candidate list and budget. Measure time to first useful hit, recall in the first 20, false positives, cold feature construction, peak bytes and impact on playback.
- Start with an exact scan of available vectors as a reference. Compare an approximate index only if lookup dominates within realistic sessions. Include construction time, missed hits, update cost and deletion on close. Reject an index if a session usually ends before the extra work pays back.
- Be candid about repeat searches. With no persistent catalogue, newly derived evidence must be rebuilt next session. Offer narrower scopes, cancellation and reuse within the session first. Any persistent catalogue would change the privacy agreement and needs its own product decision.

## Proofs Before Implementation

| Experiment | Required outcome |
|---|---|
| Three roots A → B → A, repeated names, a replaced file and out-of-order replies | Nothing from the first A can populate the second. Current item, marks and seek target remain correct. |
| Partial timeline, corrected words, two audio tracks, translated subtitles and a missing model | The source and checked intervals remain visible. Revising a span replaces its old hits. A known word opens the right recording and interval once. |
| No local model, configured remote endpoint, automatic Describe already enabled | With the viewer idle, starting search causes zero endpoint requests. No implicit fallback or prompts from previewing a row. Compare against viewing alone to distinguish pre-existing opted-in work. |
| Packed video, encrypted archive, Photos package, online-only item and a slow share | No new extraction, password reuse outside its session, package traversal or download. Unsupported or inaccessible items count as such. |
| Active playback or sustained navigation while results arrive | Cancel or yield background work before contention, bound queue depth and bytes, and wake a paused viewer when results land. Compare with the same run without search. |
| Memory pressure and close with outstanding jobs | Evict derived features before viewer pixels. Eviction cannot look like a negative match. No further reads scheduled after close. No new disk artefact or persistent search state. |

The first engineering exercise should use a fake inventory, timed words and deliberately late completions. A passing test proves the contract independently of model choice. Keep #205 in design until the owner decides to build it.
