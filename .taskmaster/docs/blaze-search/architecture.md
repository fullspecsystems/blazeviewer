# Two Applications, Shared Media Support

[Product plan](../blaze-search-plan.md) · Proposed boundaries · 2026-12-26

A user can install either application first. A server can run without a desktop. Search owns indexing, persistence, query execution, model scheduling and access to its data. Viewer owns presentation, playback and interactive media actions. Existing one-off Viewer AI features remain available independently.

## Headless from Day One

Keep query evaluation and indexing callable with a location provider, a store and an explicit capability set. Exercise the same engine with a local desktop adapter and a headless test driver. The first desktop release needs no listening socket or separately installed daemon. Make the following data cross the boundary without a GUI object or an assumption that a server path is meaningful on a client.

| Operation | Minimum request | Minimum reply |
|---|---|---|
| Discover | Session and supported interface versions | Permitted locations, available evidence, capabilities and freshness |
| Search or continue | Authorized scope, typed query, stable sort, page limit and optional continuation | Bounded page, generation, coverage, match reasons, stable IDs and opaque continuation |
| Cancel | Session and request ID | Retired request. No late delivery to a replacement query |
| Resolve for open | Location, item ID, observed revision and optional page, track or interval | Authorized reference or explicit changed, unavailable or denied outcome |

Treat this as a behavioural contract. Choose a transport only once a second process can replay the same fixtures. Tie continuations to the caller, scope and sort. If a generation expires, preserve the user's focus by identity and request fresh results. Support a local-only build with no remote features enabled. A server packaging failure cannot block that build.

## Reuse Audit Before Extraction

The current [workspace](../../../Cargo.toml) is the starting point. Follow [Where code goes](../../../docs/where-code-goes.md). Keep changes to shared code small enough to prove with the same fixtures in both consumers.

| Existing boundary | What to try first | What to guard against |
|---|---|---|
| [Source access](../../../crates/blaze-source/src/lib.rs) and [revisions](../../../crates/blaze-source/src/revision.rs) | Keep the file path for streamed reads. For Search previews, leave `beside` unset and offer no neighbouring files. Bound actual bytes read. | A path, locality or cache residency grants no discovery rights. The default `bytes_prefix` can materialize the whole item. |
| [Folder walk](../../../crates/blaze-app-core/src/walk.rs) and [scan](../../../crates/blaze-app-core/src/scan.rs) | Share enumeration rules where applicable. Give Search its own admission rules, exclusions and batching. | Viewer admission, sorting and companion folding can hide searchable files. Crossing links or opening a managed library can expand scope. |
| [Audio tags](../../../crates/blaze-tags/src/lib.rs) | Start with bounded tag reads, album grouping and embedded text. | Unrequested cover artwork and whole-track reads. Preserve track and disc ordering. |
| [Decode](../../../crates/blaze-decode/Cargo.toml) and [media details](../../../crates/blaze-app-core/src/media_details.rs) | Reuse narrow metadata and thumbnail operations. Compare dependency graphs for a minimal server and a desktop build. | Decoder features include platform and codec dependencies. Pulling in the whole Viewer core would import irrelevant state and policy. |
| [Speech](../../../crates/blaze-speech/src/lib.rs), [transcription](../transcription-plan.md) and [components](../components-plan.md) | Share providers, model availability and timed-word formats when practical. Search owns bulk consent and resumable jobs. | A model installed for Viewer does not grant access to a folder. Native engines may be absent on the server. |
| [Reader scheduling](../../../crates/blaze-app-core/src/readers.rs) | Measure query work, foreground reads and bulk reads separately. Count a blocked call until it returns. | #315 compensates for stalled decode reads with bounded extra workers. The smaller reader pool has its own local allowance. A link to a share can look local. |

Reuse `blaze-tags` and `blaze-core` directly. The headless trial used the tag parser without a Viewer or codec dependency. Following #320, wait for a second real consumer before extracting the metered file adapter, reader scheduling or file-kind tables. Keep codec and UI policy in the host. Defer a general byte-range API until a pathless source needs long-form playback. Compare dependency graphs and shared fixtures before and after any extraction.

## Ownership of Data

Treat these as independently managed lifetimes. Physical storage is an experiment.

| Data | Owner | Rebuild policy |
|---|---|---|
| Original media | User's file system or media provider | Read-only for Search. No automatic sidecars or edits. |
| File and location identities, approved scope, settings | Search library | Retain across rebuilds. Reconcile moves and replacements before joining data. |
| Names, tags, text index, vector structures | Search index | Rebuild from permitted sources or compatible retained facts. |
| Generated transcripts, captions, embeddings, detected regions | Search analysis | Recomputable, potentially expensive. Retain compatible results across ordinary rebuilds and allow selective deletion. |
| Saved query definitions, user labels, ratings, corrections | User workspace | Back up, restore and migrate independently. Rebuilding or replacing a model cannot delete or overwrite them. |
| Typed queries, result ordering, previews, navigation and viewing activity | Current session | Discard by default. A saved search persists its approved definition only. |

A fresh installation with no user annotations still needs a safe rebuild contract. Make **rebuild index**, **remove indexed location**, **delete analysis** and **erase personal data** distinct operations. Explain what a removal will retain before proceeding. Detaching a location immediately removes its results. Offer export or explicit removal of associated user work. Never leave forgotten sensitive labels in an apparently erased library.

### Identity and revision

- Address an item by an issuing library, location and stable item ID. Keep paths and Search’s provider-specific change evidence separate. A source revision in this plan means that evidence. Viewer’s `Revision` is a session-only freshness check. Never serialize it as a persistent identity or transfer it as a cross-device token. Recheck the opened object before accepting results. Keep authorization and request generation independent of both.
- Record the relevant target within an item, such as an archive chain, PDF page, audio track and time range, or image region. Never persist a playlist position as an identity.
- Use the strongest available evidence from the source when reconciling moves. A same-path replacement invalidates old facts. A copy is a distinct item even when the bytes are identical. Keep uncertain associations unresolved for review.
- Attach human edits to their source evidence. A transcript correction retains the corrected text and enough context to identify the old passage after resegmentation. A person label belongs to the user's identity record, independent of a model's cluster number. Preserve manual corrections when a model disagrees.
- Separate a rebuild from identity loss. Test recovery from an empty index using only originals and a restored user workspace. Interrupt migration and restart it. Account explicitly for every correction, including unresolved ones.

## The Viewer Boundary

**Default.** Launching or browsing Viewer does not start Search, invoke a search provider, update index priority or transmit viewed paths. The existing explicit picker behaviour in [ADR-022](../decisions.md#adr-022--remembered-last_folder-seeds-the-open-dialog-bare-launch-stays-empty) remains specific to Viewer. Never derive indexing suggestions from a retained visit count.

**Explicit reuse.** If a person already transcribed a recording in Viewer, offer to save that transcript to an authorized Search location. Show the destination and what will persist. A user outside the approved scope can add a location separately. No automatic scope expansion. The receiver checks location, item, revision, model, language, completeness and authorization. A transcript of one excerpt cannot mark the entire recording complete.

**Avoid duplicate work in either direction.** Once the person explicitly connects to Search, Viewer can request compatible existing facts for that session. If both products need the same analysis, let Search coordinate one job under its own authorization. An interactive request may join or leave that job. Closing Viewer ends its subscription. A batch task independently requested in Search may continue. A lock, cancellation or source change must prevent a late answer crossing that boundary.

**Possible later opt-in.** Reusing analysis automatically can reveal what was viewed through sparse coverage, job order and creation times. A library already being indexed does not eliminate that inference. Before offering automatic reuse, agree on the privacy wording and compare the saved compute with that risk. Never send navigation events or an arbitrary question posed to a model. Provide an off switch and a way to remove imported material. An isolated Viewer session must suppress the integration.

**Search results and previews.** Use the index for the result list. Never inspect the original share for missing artwork, icons or counts. Even when someone explicitly requests an uncached preview, limit reads to the authorized item. Suppress directory discovery and use a generic card if needed. [ADR-025](../decisions.md#adr-025--reading-an-item-looking-beside-it-and-knowing-which-version-it-is-are-three-questions) separates this from access to the item. Third-party readers can follow references of their own, so skip unsafe-to-preview material, including externally referencing designs and films, unless access can be constrained.

**Open in Viewer.** For the first integration, hand off one resolved path like any ordinary file. Viewer lists the folder, navigates it with the arrow keys and uses the normal panels and picker rules. Viewer owns paired Live Photo deletion and any confirmation (#323). Search retains focus, scroll position, result order and query. An explicit open is independent of the Search session once handed off. Locking Search cancels outstanding Search work. It does not close an independently opened file.

**Limits.** Opening a slow original can still stall Viewer (#322). Playback and related readers can reopen by name (#318), so a preflight check cannot guarantee playback of the indexed version. A strict mode (#321), ordered queues, seeking to a hit and an authenticated integration protocol are later decisions. No Viewer key, catalogue or database handle is needed.

## Privacy and Unlocking

Propose encryption by default for sensitive persistent data, including index side files, journals, backups and replicas. Keep unlock material separate from copied databases. Compare automatic OS-managed unlock with explicit user authentication and an optional separate passphrase. A protected library stays unavailable to background jobs while locked. Opening Viewer alone must never prompt for an index key.

Document what each platform protects against, including a copied database, another account, an unlocked session and a compromised process. Test temporary files, error reporting, crash recovery, backups and key loss. A user who cannot recover annotations faces a different loss from someone rebuilding thumbnails. Follow the [OWASP storage guidance](https://cheatsheetseries.owasp.org/cheatsheets/Cryptographic_Storage_Cheat_Sheet) when evaluating implementations. No encryption backend has been selected.

Keep the local-only mode usable after setup with network access denied, including offline installation of needed model assets. Separate permission for a paired server from permission for an internet provider. Explain any destination, purpose and payload before enabling it. Never silently switch providers when a local one fails.
