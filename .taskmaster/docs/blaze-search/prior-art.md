# What Existing Search Products Teach Us

[Product plan](../blaze-search-plan.md) · Research A · Rafael · 2026-12-27

**Build a result page that stays fast when the original files are unreachable.** A fast index can still produce a slow browser if a row asks the operating system for an icon, date or thumbnail. Use the same result contract for a desktop index and the early headless prototype. Ship the desktop when it meets its own tests. Server deployment, pairing and offline replication can follow separately.

This is a review of product documentation and selected source code. I did not install, benchmark or audit these products. The tests and recommendations below are proposals for Blaze.

## Decisions in Priority Order

| Priority | Decision for Blaze | Most useful precedent |
|---|---|---|
| First | Serve a complete page of names, kinds, dates, match reasons and available previews without touching originals. Resolve a path only on explicit open. | Everything Server, Recoll and digiKam |
| First | Index names immediately and publish tag batches. Rank exact album and artist matches before fuzzy results. Return the album itself, even if hundreds of tracks match. | Everything and Navidrome |
| First | Show the interpretation of the question, active filters and coverage. Preserve an explicit literal mode. | Recoll, PhotoPrism and digiKam |
| Next | Measure exact similarity over eligible images before buying the complexity and memory cost of an approximate index. | Ente and Immich |
| From the first persistent schema | Keep user corrections independent of rebuilds. Define separate protections for stored indexes, network transfers and offline copies. | Immich, Ente and PhotoPrism |

## The Server and the Missing Drive

**Everything.** The [1.5 server documentation](https://www.voidtools.com/support/everything/everything_server/) describes distributing a central index and journalled changes to clients, with remapped paths and separate access to files through Windows shares. This is a close precedent for an offline-capable replica. Blaze can start smaller by serving scoped result pages and keeping no persistent client copy until the owner explicitly enables one.

The most relevant warning is in [folder indexing](https://www.voidtools.com/support/everything/folder_indexing/). Everything retains offline entries, yet collecting icons or file details for them can stall for seconds. Its folder monitor also uses scheduled rescans to catch missed changes. For Blaze, every sort key, group label and placeholder needed to draw a page should come from the result itself. Test scrolling, hover, selection, switching layouts and accessibility queries with a non-responsive share.

The [Everything FAQ](https://www.voidtools.com/faq/) estimates about a minute to index one million files, around 100 MB of memory and 45 MB on disk for its name-oriented workload. It also describes NTFS journal tracking. The [1.5 settings](https://www.voidtools.com/support/everything/ini/) separately document optional content indexing in memory. These vendor estimates give no comparable hardware, media processing or percentile measurements. Treat them as motivation to isolate a names-only baseline. Never extrapolate them to AI analysis or a portable filesystem walk.

**Recoll.** Its [removable-volume rules](https://recoll.org/usermanual/webhelp/docs/RCL.INDEXING.REMOVABLE.html) preserve an indexed tree under documented conditions when a mounted root appears empty. Its [path translations](https://recoll.org/usermanual/webhelp/docs/RCL.SEARCH.PTRANS.html) let a client open a document through a different mount point. Blaze should distinguish a confirmed empty directory, a missing mount, a failed scan and a denied permission. Only a completed, authorized reconciliation can establish deletion. A denial must suppress affected results.

**digiKam.** Its [collection settings](https://docs.digikam.org/en/setup_application/collections_settings.html) allow a shared collection to have different mount paths for different computers. That demonstrates why the canonical identity should be independent of a drive letter or local absolute path. Store a client-specific mount mapping and verify the intended library and file revision when opening.

## Search Precision for People and Power Users

**Navidrome** provides a useful music-specific control. Its [OpenSubsonic search interface](https://navidrome.org/docs/developers/subsonic-api/) lets clients request artist, album and song results independently. Artists can include composers and other contributors, so album-artist matching must consider roles. For Blaze, resolve an exact album artist and release year before ranking appearances, covers or subtitle mentions. Group tracks within the album by disc and track number. Keep a way to switch to individual files. An album is a search result inferred from tags, with no need for a user-managed collection.

**Recoll** lets users [inspect the query sent to Xapian](https://www.recoll.org/usermanual/webhelp/docs/RCL.SEARCH.LANG.html). **PhotoPrism** exposes [field filters through both toolbar controls and the search box](https://docs.photoprism.app/user-guide/search/filters/). **digiKam** combines [live saved searches and Boolean groups](https://docs.digikam.org/en/left_sidebar/search_view.html), with an important warning that unseen advanced criteria can remain active in quick search.

Give Blaze one editable interpretation shared by the search box, advanced controls and saved searches. Display every active restriction, including exclusions and date source. Keep inferred terms individually removable. For “Rush”, distinguish an artist, a spoken word, a substring and a literal filename. The existing [Viewer word experiment](../pre-1.0/search.md#what-the-code-already-knows) shows why these need separate tests. A saved query should keep the user's constraints when reloaded after a language-model upgrade.

## Visual Retrieval and Encryption

### Ente Magic Search

[Magic Search](https://help-content.ente.io/help/photos/features/search-and-discovery/magic-search) uses CLIP to match language against image content. [Ente's ML guide](https://help-content.ente.io/help/photos/features/search-and-discovery/machine-learning) recommends initial processing on a desktop and describes encrypted synchronization to other devices. It distinguishes consuming synced results from doing the expensive indexing locally. That distinction also makes sense for a laptop paired with a storage host.

I traced the desktop client code in Ente revision `27e1a2ef`. Three different questions have different answers.

| Question | Evidence and limits |
|---|---|
| What is encrypted for synchronization? | The guide describes end-to-end encrypted sync. The [remote ML reader](https://github.com/ente/ente/blob/27e1a2eff180d745687eaab64a9db1a109ede172/web/packages/new/photos/services/ml/ml-data.ts#L72-L97) decrypts a returned payload using the associated file key. |
| What is written locally? | The [worker](https://github.com/ente/ente/blob/27e1a2eff180d745687eaab64a9db1a109ede172/web/packages/new/photos/services/ml/worker.ts#L359-L387) reuses compatible remote data. The [local ML store](https://github.com/ente/ente/blob/27e1a2eff180d745687eaab64a9db1a109ede172/web/packages/new/photos/services/ml/db.ts#L81-L102) writes typed face and CLIP records directly into IndexedDB alongside status in one transaction. No application-level encryption step is visible in that write path. A source trace alone cannot establish the protection of the whole device or other clients. |
| How is similarity calculated? | The [CLIP implementation](https://github.com/ente/ente/blob/27e1a2eff180d745687eaab64a9db1a109ede172/web/packages/new/photos/services/ml/clip.ts#L6-L52) caches float vectors, compares the query with each by dot product and applies a threshold. This gives us a simple reference for retrieval quality. The threshold needs calibration against our models and media. |

**Implication for Blaze.** Treat encrypted sync and local protection as separate acceptance tests. A device may retain names, vectors, face data, transcripts, thumbnails and journal entries even when it stores no original media. Exercise unlock, lock, restart, backup, lost-key recovery and explicit removal for each retained class. Keep a separate completion state for every enabled analysis. Someone who declines face processing should still receive visual matches.

### Immich, PhotoPrism and digiKam

[Immich search](https://docs.immich.app/features/searching/) combines structured filters and CLIP search using Postgres and VectorChord. A model change requires reprocessing, and the guide cautions about incompatible old data. Compare full-scan similarity with indexed retrieval after filtering by date and location. Store model and preprocessing identity per vector and never mix incompatible spaces. Keep old coverage available during an upgrade where allowed.

[Immich remote ML](https://docs.immich.app/guides/remote-machine-learning/) can offload work by sending preview images to another machine. A server indexing its own disk and a server forwarding previews for inference are two different permissions. The headless prototype should prove name and tag retrieval with no model, no internet and no transfer of original data to a second analysis host.

[PhotoPrism's label models](https://docs.photoprism.app/developer-guide/vision/label-models/) illustrate a classification approach. [digiKam similarity search](https://docs.digikam.org/en/left_sidebar/similarity_view.html) uses image fingerprints for duplicates, similar images and sketches. Test classification, visual resemblance and open-ended language retrieval separately. A near-duplicate of a red truck can resemble a reference image more closely than the blue truck the user asked for.

## Protect the Work a Rebuild Cannot Replace

[Immich's external-library guide](https://docs.immich.app/features/libraries/) documents a case where a moved file can be treated as a new asset on rescan, losing associated in-app metadata. [PhotoPrism](https://docs.photoprism.app/user-guide/library/metadata/) prioritizes populated XMP sidecar fields and produces human-readable YAML to make metadata available independently of the database. [digiKam](https://docs.digikam.org/en/getting_started/database_intro.html) separates core data, thumbnails, similarity fingerprints and face information across four databases.

For Blaze, separate ownership and recovery even if one database stores several classes. Preserve user-entered corrections, original fields, sidecar fields and generated suggestions with their sources. A regenerated caption cannot overwrite a correction. Offer an explicit protected export for human work. Avoid automatic writes beside originals. When identity is uncertain, keep the edit available for reassociation.

## First Comparative Tests

Use the [measurement contract](validation.md#measurement-contract) and [server failure cases](server.md#failures-to-simulate). These tests are proposed and have no measured outcome yet.

| Test | Fixture and comparison | Failure condition |
|---|---|---|
| One album, three connections | Same synthetic tags on local disk, a reachable server with client share blocked, and an authorized replica with the server disconnected. Include a contributor sharing the artist name and a reissue with a different year. | Wrong first album, inconsistent ordering under the same snapshot, or any client operation against original files before explicit open. Record artwork and first playback separately. |
| Useful before complete | Stop after names, after tags and halfway through analysis. Repeat an exact filename query and a spoken-word query, then restart. | Names wait for AI, partial coverage reads as zero matches, completed work disappears or a failed item retries indefinitely. |
| Find the blue truck | Label photos across dates, colours and vehicles. Compare tags, exact similarity, approximate retrieval and verification of a shortlist. Include a very selective date filter. | Any hard filter violation. Report recall at 10 and 50 before reranking, plus the number of relevant items lost by filtering only after a global shortlist. |
| Explain and preserve | Enter a query, edit a field, save it, change model, reopen it and inspect the actual constraints. Move one corrected recording and replace another at the same path. | Hidden criteria survive reset, a saved query silently changes meaning, or a correction disappears or follows the wrong recording. |

## Licensing

These are design references. This review recommends no imported code, models or bundled binaries. Check exact components, notices and model terms separately under the [project distribution rules](../../../AGENTS.md#licensing-and-releases).

- [Everything's published notice](https://www.voidtools.com/License.txt) contains a permissive copyright grant and third-party notices. [Everything Server 1.5](https://www.voidtools.com/support/everything/everything_server/) separately specifies a site licence for business or enterprise hosting.
- [Ente](https://github.com/ente/ente/blob/27e1a2eff180d745687eaab64a9db1a109ede172/LICENSE), [Immich](https://github.com/immich-app/immich/blob/main/LICENSE) and [PhotoPrism](https://docs.photoprism.app/license/agpl/) publish AGPLv3 terms. Check the specific [PhotoPrism edition](https://github.com/photoprism/photoprism/issues/4609) before making any distribution assumption.
- [Recoll](https://www.recoll.org/index.html) identifies the application as GPL, [KDE lists digiKam](https://apps.kde.org/digikam/) as GPL-2.0+ and [Navidrome](https://github.com/navidrome/navidrome/) lists GPL-3.0. These licences describe the applications. Independently licensed dependencies need their own review.

## Handoff

**2026-12-27 · Follow-up.** [The experiments](validation.md#evidence-so-far--2026-12-27) now cover progressive album results, local visual ranking and encrypted storage separately. A deliberate open hands a file to Viewer normally. Keep the no-listing check on Search browsing and previews.

**2026-12-27 · Rafael · `82590ff2` · macOS.** Research and source reading only. Checked the relative links and headings, external references and Markdown tables. The desktop release remains independent of the server release. The first experiments proposed here were album search and progressive coverage. This review did not test desktop host traces, server deployment, relevance or local storage protection. Review licences separately before distribution.
