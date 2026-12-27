# Search Engine and Storage Research

[Blaze Search plan](../blaze-search-plan.md) · Workstream C · Rafael · 2026-12-27

**Prototype one headless engine with a local encrypted SQLite database per independent trust boundary.** Start with exact fields, optional filename trigrams, timed full text and a reference implementation of exact vector ranking. Let the desktop call the engine locally. Run the same engine near the originals on a storage server for an early second experiment. Keep server provisioning, pairing and replicas outside the desktop release criteria.

The [prepared filename fixture](search-probe.md#prepared-queries) found the first 50 prefix matches in under 0.05 ms at p95 on ten million rows, while an absent two-character substring took nearly a second. Publish exact and prefix results first. Keep wider scans cancellable and indicate when they are incomplete. The [separate exact vector test](search-probe.md#exact-retrieval) took 27–28 ms at p95 for one million prepared vectors on one CPU thread. That is reason to test the simpler approach with real data. Neither fixture measures an encrypted build, network round trip or AI inference.

## 1. Choose Storage by Workload

| Candidate | What it could do well | What would justify the extra cost |
|---|---|---|
| SQLite + SQLCipher Community + FTS5 | Embed one searchable database in the desktop or a headless process. Use transactions for authoritative rows, postings and change records. [SQLite is public domain](https://www.sqlite.org/copyright.html). [SQLCipher Community](https://www.zetetic.net/sqlcipher/license/) has BSD-style attribution requirements. | **Start here.** Verify the actual cipher build, FTS features, cold searches, write contention and migration cost before deciding. |
| SQLite Encryption Extension (SEE) | Keep the query design if the SQLCipher build or distribution proves difficult. [SEE terms](https://sqlite.org/purchase/see) cover a paid source licence and conditions on binary distribution. | Only if the public build, private source handling and supported platforms work under those terms. Test its file coverage separately. |
| Tantivy alongside SQLite | Rust text search with [segmented indexes and BM25](https://github.com/quickwit-oss/tantivy/blob/main/ARCHITECTURE.md), [MIT licence](https://github.com/quickwit-oss/tantivy/blob/main/LICENSE). | Compare on large transcript/OCR collections if FTS5 misses the relevance or ingest target. [Mapped directory files](https://docs.rs/tantivy/latest/tantivy/directory/struct.MmapDirectory.html) would need independent encryption, crash recovery, deletion and generation management. |
| PostgreSQL with pg_trgm and pgvector | Server alternative for many concurrent writers, [similarity and pattern searches](https://www.postgresql.org/docs/current/pgtrgm.html), [exact and approximate vectors](https://github.com/pgvector/pgvector) under [permissive extension terms](https://github.com/pgvector/pgvector/blob/master/LICENSE). | Revisit if the single-writer prototype saturates after batching, or a genuinely multi-user server is required. Adds a daemon, access control, upgrades, backup and at-rest protection to operate. Keep it behind the same query interface. |

**Deployment rule.** Place the database, write-ahead log (WAL) and checkpoints on storage local to the engine with verified locking and durability. A NAS can index its media locally and expose authorized search results. Never open the same live SQLite files from desktops over SMB. SQLite WAL depends on same-host coordination, permits one writer at a time and gives atomicity per attached database only. Long-lived readers can obstruct checkpoint progress. [SQLite WAL documentation](https://www.sqlite.org/wal.html)

Use bounded extraction workers and one batched writer. Keep inference, file reads and client waits outside write transactions. Use short read transactions for result pages. Return a generation and stable cursor, restart or visibly refresh a stale page and avoid pinning a database snapshot while someone scrolls. Track queue bytes, WAL size, oldest reader, commit latency and checkpoint duration. Preserve committed user edits through interruption. Disposable analysis can be repeated.

## 2. Persist Identities and Evidence

Proposed logical records, independent of the eventual schema. Here, a revision means Search’s own provider-specific change evidence. Never persist Viewer’s session-only `Revision` as a database key or reuse it across devices. Start with one library in the interface. A separately locked library or offline device copy should have its own key and storage boundary.

| Record | Durable relationship and invalidation |
|---|---|
| Location, item, occurrence | Library and location IDs, stable item ID, path components, optional native ID and current revision. A path resolves an occurrence. A copy gets its own identity. Keep hard links and aliases explicit. Reconcile renames conservatively. |
| Source evidence | Item, revision, field, value, origin, optional track, page, region or interval. Preserve raw dates and known offsets. Distinguish recorded, released and modified dates. |
| Analysis run | Source revision, extractor or model build, input preparation, coverage, language, options, status and retry state. A missing tag, failed read, unavailable original and unprocessed range have different meanings. |
| Derived indexes | Relational indexes, full-text postings, vector candidates and artwork caches are replaceable. Keep their generation separate from source identity. |
| Human work | Saved query definitions, corrections and user identities have stable keys and independent backup/export. Preserve the corrected text and original context even when a new model changes word boundaries. |
| Change stream | Monotone sequence within a library generation, operation, affected identity and permitted projection. Capture changes transactionally. Never include queries or viewing history. |

Keep human work and source identity in the protected authoritative store. Rebuild disposable structures into a new generation. Validate counts, missing references, representative queries and space headroom before selecting the generation. Replay committed changes since the build began. An interrupted switch must leave the old generation valid. If files must eventually be split, give one durable manifest authority over which generations are usable.

### Match the index to the question

1. **Exact and prefix.** Store original names alongside a versioned search key. Use B-tree indexes for scoped exact and prefix ranges, type and date. For music, normalize artist and album identities, preserve multiple credited artists and sort by disc, track and stable ID. Keep release year explicit. Test query plans with highly selective and common artists.
2. **Anywhere in a name.** Test an FTS5 trigram candidate index over basenames first. Keep paths separate so that a parent rename need not rewrite every descendant's name postings. Compare a compact RAM scan for short searches. SQLite trigram `MATCH` misses substrings below three Unicode characters. `LIKE` with `ESCAPE` cannot use that optimization, wildcard-only patterns can scan, and reduced-detail modes limit long `MATCH` tokens. Test literal percent, underscore, quote, a two-character name and scripts beyond Latin. Verify candidates against the intended literal semantics. [FTS5 trigram limits](https://sqlite.org/fts5.html#the_trigram_tokenizer)
3. **Words and moments.** Index bounded passages with FTS5 word positions, preserving original offsets and timing separately. Verify phrases across passage boundaries. Match “rain” as a word without also reporting “train”. Distinguish transcript, subtitle, lyrics, document and filename hits. Group multiple moments under one file. Validate the tokenizer on the intended languages. The [FTS5 manual](https://sqlite.org/fts5.html) explains tokenization, external-content consistency and ranking. External-content triggers must cover updates and deletes. Backfill existing rows explicitly and compare against the source with the FTS integrity check.
4. **Ranking.** Compile the [editable query](discovery.md) into allowed fields and bound parameters. Quote literal full-text input separately from SQL binding. Apply authorization and hard constraints before limiting results. Give a precise artist/title match priority for that intent. For mixed queries, compare rank fusion against simple ordered groups. FTS5 BM25 favours smaller values. A visual score from another model has its own scale. Keep reasons, a stable tie-breaker and user focus across updates.

## 3. Make Vector Quality Testable

Use representative local image and text encoders with a documented shared embedding space. Store model build, preprocessing, dimensions, numeric representation, normalization and distance function with each generation. Keep exact vectors as database BLOBs for the first experiment. Score authorized candidates in bounded batches and retain only the best requested hits. Time decryption, decoding of the vectors, scoring and selection separately.

| Approach | When to test it | Main risk |
|---|---|---|
| Filtered exact search in the engine | Always. It supplies the reference results for a given model and metric. | Reading every vector for an unconstrained query may dominate latency. Compare contiguous blocks against single-row storage. |
| [SQLite Vec1](https://www.sqlite.org/vec1.html) | First approximate nearest-neighbour (ANN) trial if broad visual queries are slow. Uses compressed partitions and supports L2 and cosine. | Representative training and rebuilds cost time. Measure candidate loss as the [number of partitions probed](https://www.sqlite.org/vec1doc.html) changes. Rescore with exact vectors. |
| [sqlite-vec](https://github.com/asg017/sqlite-vec) | Compare its C kernels and flat search against the exact baseline. MIT/Apache-2.0 licences. | Pre-1.0 interfaces and [alpha ANN releases](https://github.com/asg017/sqlite-vec/releases) need pinning and migration tests. Keep indexes reproducible. |
| [pgvector HNSW](https://github.com/pgvector/pgvector#filtering) | Compare for a server already testing PostgreSQL. | Filtering after approximate retrieval can yield too few eligible hits. Test iterative scans and exact search on restricted subsets. |

For every candidate, test unrestricted, 10%, 1% and 0.1% eligible pools, deletions, same-path replacement and newly added files. Never expose unauthorized counts or snippets. Measure ANN recall against exact results and semantic relevance against human labels separately. Rescoring cannot recover an absent candidate. For video, compare timestamps and distinct clips, since adjacent frames can consume the entire shortlist.

A model upgrade gets an independent vector space. During backfill, query each compatible space with its own encoder, deduplicate items and combine ranks only after evaluation. If running both models exceeds the device budget, keep the old space active while populating the replacement in bounded idle jobs. Checkpoint coverage. Retire old data only after quality, storage and rollback checks. Never overwrite a person's correction with a fresh model suggestion.

## 4. Encryption and Recovery Are Build Requirements

**What the encrypted database protects.** [SQLCipher's design](https://www.zetetic.net/sqlcipher/design/) describes database and rollback/WAL page encryption, an unencrypted rollback header and separate treatment of temporary files. SQL tables, FTS postings and vector BLOBs kept in encrypted database pages share that protection. Nothing there establishes protection for an external graph, mapped text segments, previews, exported snapshots, diagnostic dumps or all temporary files.

- Prefer a build that forces memory-backed temporary tables and indexes. Check actual [SQLite temp-store options](https://sqlite.org/pragma.html#pragma_temp_store) and the [SQLCipher build settings](https://github.com/sqlcipher/sqlcipher). Bound sorts and ingestion batches so memory pressure causes a controlled failure. Inspect actual file activity during index construction, temporary sorts, vacuum, rollback, crash recovery and migration, including WAL, shared memory and files transiently opened then removed.
- Require working cipher and FTS probes on each host. [rusqlite](https://github.com/rusqlite/rusqlite) offers bundled and system SQLCipher options with different crypto dependencies. Record the actual linked SQLite source ID, SQLCipher and provider versions, architecture and compile flags. Require a SQLite base carrying the [WAL-reset fix](https://www.sqlite.org/wal.html) and current maintenance updates. Verify FTS5 trigram, extensions and a successful keyed schema read. A plaintext-only build must refuse protected storage. Test wrong key and interrupted migration through the [documented cipher API](https://www.zetetic.net/sqlcipher/sqlcipher-api/).
- Pin and audit the database, crypto provider, vector extension and transitive notices for macOS, Windows x64 and ARM64, Linux desktop and headless Linux. Build trusted extensions into the binary where practical. No arbitrary runtime extension loading. Verify third-party and model redistribution separately against [project policy](../../../AGENTS.md#licensing-and-releases).
- Removing a location must immediately revoke access and cancel publication. The [FTS5 secure-delete option](https://sqlite.org/fts5.html) and SQLite core deletion settings address different remnants. Define retention for WAL, snapshots, replicas and backups separately. Do not promise physical erasure on every filesystem.

### Keys and unlock policy

Generate a random data key for each independent store through an established cryptographic library. Protect it separately from the database using platform credentials or explicit user unlock. Treat offline replicas as independent devices with their own keys. Never hand the key to Viewer. A copied database, an unattended unlocked session and a compromised Search process present different risks. [OWASP storage guidance](https://cheatsheetseries.owasp.org/cheatsheets/Cryptographic_Storage_Cheat_Sheet.html)

| Environment | First integration to evaluate |
|---|---|
| macOS | Use a Search-only access group in the [data protection keychain](https://developer.apple.com/documentation/technotes/tn3137-on-mac-keychains). Verify the signed desktop and service entitlements. |
| Windows | Evaluate user-scoped [DPAPI](https://learn.microsoft.com/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata). Same-user access remains a concern. Machine scope would widen it. |
| Linux desktop | [Secret Service](https://specifications.freedesktop.org/secret-service/latest/ch01.html) assumes a login session and may require unlocking. Handle missing or locked providers explicitly. |
| Headless service | Offer manual unlock or a separately provisioned service credential. [systemd credentials](https://www.freedesktop.org/software/systemd/man/262/systemd.exec.html) are one host option. Verify the container deployment independently. Keep secrets out of images, command lines and logs. |

Locking ends protected queries and jobs, closes connections, invalidates handles and clears accessible result and vector caches. A service that unlocks automatically after boot has a different threat model from a manually unlocked library. Give user-created data a tested, separately protected export and recovery path before relying on device-bound keys. Restore to a clean device without the original keychain in a recovery drill.

## 5. Keep the Catalogue Current Without Trusting Every Event

Register watchers before the baseline walk. Stage an event backlog while scanning, then reconcile affected scopes. Record a checkpoint only after the matching changes are durable. Duplicate events must be harmless. Queue overflow, lost continuity, root remapping or permission changes invalidate the affected coverage. Recheck periodically even when notifications appear healthy.

| Source | Signal and recovery |
|---|---|
| macOS | [FSEvents](https://developer.apple.com/library/archive/documentation/Darwin/Conceptual/FSEvents_ProgGuide/UsingtheFSEventsFramework/UsingtheFSEventsFramework.html) coalesces events. Rescan the required subtree on `MustScanSubDirs` and reconcile dropped streams or root changes. |
| Windows | [ReadDirectoryChangesW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-readdirectorychangesw) can complete with no useful detail after overflow. Re-enumerate. On authorized NTFS volumes consider the [change journal](https://learn.microsoft.com/en-us/windows/win32/fileio/change-journal-records) with [journal identity](https://learn.microsoft.com/en-us/windows/win32/fileio/using-the-change-journal-identifier) and continuity checks. Keep ordinary folder access usable without elevated privileges. |
| Linux and storage servers | [inotify](https://man7.org/linux/man-pages/man7/inotify.7.html) watches directories individually, can overflow and misses changes made remotely on a network filesystem. Test watcher limits, new subtrees and the actual server mount layout. |
| Mounted share with no agent | Use scheduled, bounded reconciliation and last-known freshness. A timeout or partial walk cannot establish deletion. Isolate slow locations and test whether local jobs still progress. Compare bounded replacement workers with a reserved slot before choosing a Search scheduling policy. |

Check the opened object before reading and again before publishing. [Viewer’s revision helper](../../../crates/blaze-source/src/revision.rs) now considers Windows change time when available. Tags and renames can invalidate this session observation. If a file moved or changed ambiguously, preserve user work as unresolved until it can be safely linked.

### Replicate evidence, then rebuild local search structures

Use the [server plan](server.md) with a scoped snapshot and monotone sequence. Authenticate the device, library generation and approved data classes. Transmit a consistent snapshot as of a checkpoint, then ordered upserts and removals. Apply each batch and advance its sequence together. Resnapshot after a gap or changed authorization. A fresh replica builds its own local indexes. SQLite's [session extension](https://www.sqlite.org/sessionintro.html) skips virtual tables and depends on declared primary keys. A raw changeset alone cannot define a permission-filtered replica.

Offer names and structured facts first. Transcripts, vectors, faces and preview images require separate approval and size estimates. Never transfer opened-file history. If a grant needs immediate revocation, keep that scope online-only. A disconnected client cannot observe a new server decision. Keep multi-writer personal edits outside this first sync experiment.

## 6. Capacity and Processing Scenarios

These are explicit planning assumptions for sensitivity analysis. Replace the inputs with measured file distributions and rates. The [compact filename fixture](search-probe.md#build-and-storage) used about 107 bytes per item including trigrams at one million rows. It omitted full paths, revisions and most media facts. The much larger catalogue allowance below is a hypothetical budget for richer records. A file count alone says little about speech, video processing or thumbnail storage.

For `N` files, suppose 60% photos, 10% music, 5% video and 25% other files. Each video averages 12 minutes. Use binary GiB, divide bytes by 1,073,741,824 and round after summation.

| Component | Assumed bytes | 100,000 | 1 million | 10 million |
|---|---|---:|---:|---:|
| Catalogue and basic lookup structures | `N × (512 + 256 + 512)` for identity/path, average tags and an illustrative index allowance | 0.119 GiB | 1.192 GiB | 11.921 GiB |
| Visual vectors and references | `N × (0.60 + 0.05 × 6) × (512 × 4 + 64)` for one vector per photo and six per video | 0.177 GiB | 1.770 GiB | 17.703 GiB |
| Timed words for all videos | `N × 0.05 × 12 × 150 × 24` for words per minute and bytes per word including text, timing and estimated postings | 0.201 GiB | 2.012 GiB | 20.117 GiB |
| **Logical subtotal** | **`N × 5,340.8`** | **0.497 GiB** | **4.974 GiB** | **49.740 GiB** |
| Optional preview per photo or video | `N × 0.65 × 16,384` | +0.992 GiB | +9.918 GiB | +99.182 GiB |

**What moves the estimate**

- Sampling every 30 seconds instead of every two minutes increases video vectors per 12-minute item from 6 to 24. Total visual vectors across this mix double from `0.9 N` to `1.8 N`. A second full model generation also doubles the vector budget during migration at the original sampling rate.
- At one million files, exact scoring over 900,000 float32 vectors touches about 1.72 GiB of vector values per unrestricted pass. Filtering to 1% reduces the needed values to about 17.6 MiB if the storage layout permits skipping the rest. Measure pages actually touched.
- With a 4 KiB page and one 2,048-byte vector per ordinary table row, two such vectors already occupy 4,096 bytes before cell headers and pointers. The [separate packing test](search-probe.md#vector-storage) measured roughly 4,106 bytes per row at 4 KiB and 2,117 at 64 KiB for 50,000 synthetic vectors in unencrypted SQLite. Test with real references and the actual cipher. Larger pages can cost more for scattered lookup and small updates. Compare packed blocks and lower precision with the same queries and recall checks. [SQLite B-tree format](https://sqlite.org/fileformat2.html)
- Excluded from the subtotal are page slack, crypto overhead, WAL and temporary space, full document text, per-frame previews, face data, rich descriptions, ANN structures, models, backups, replicas and migration copies. Posting allowances vary with language and repetition. Measure the peak during a rebuild before advertising disk requirements.

### Service time with illustrative sustained rates

Each row models one independent stage, running continuously at the indicated aggregate rate. Enumeration, tag lookup and visual sampling use different file counts. No hardware speed, p95 latency or actual concurrent throughput is implied.

| Stage and formula | 100,000 | 1 million | 10 million |
|---|---:|---:|---:|
| Names at 10,000 files/s, `N / 10,000` seconds | 10 s | 100 s | 16.7 min |
| Media tags at 500 files/s, `0.75 N / 500` seconds | 2.5 min | 25 min | 4.17 h |
| Visual decode and inference at 20 samples/s, `0.9 N / 20` seconds | 1.25 h | 12.5 h | 5.21 days |
| Video transcription at 10× real time, `0.05 N × 12 / 10` minutes | 4.17 days | 41.67 days | 416.67 days |

At one million files this mix contains 10,000 hours of video. Transcribing only 1% of those hours takes 10 hours at the assumed speed. Running eight hours a day triples the calendar duration of a long job. Music transcription, model setup, network delays, errors, correction passes, maintenance and contention are excluded. Publish names and tags as batches commit. Reuse existing subtitles as explicitly labelled evidence and offer transcription within a narrowed scope.

## 7. Decisions the First Experiments Must Resolve

| Question | Decisive comparison |
|---|---|
| Can the same engine serve both installations? | Run a local client and a headless Linux process over the same synthetic music library. The server trial has no mounted share on the client. Trace zero original-share touches for query, paging and preview. Measure open separately. A server deployment problem should not block the desktop. |
| Which indexes earn their disk cost? | Compare B-trees alone, a compact name scan, trigram basenames and optional path terms at all three sizes. Record first correct page, missed literals, query plan, bytes per row and growth under rename storms. Include concurrent writes and compare the [validation targets](validation.md#measurement-contract). |
| Can encrypted builds ship? | Test each architecture with wrong-key, missing-cipher, temporary-sort, live-WAL, crash, low-space, backup, restoration and lock cases. Measure CPU, peak disk, resident memory, write amplification and p50/p95/p99 relative to the same unencrypted synthetic fixture. Reject leaks, data loss or silent fallback. |
| Do we need ANN? | Compare exact and approximate search with the same embeddings, source scope and memory budget. Record time to useful matches, recall at 10 and 50, index build and incremental update cost. Adopt ANN only where exact fails the interaction target and the measured relevance trade-off is acceptable. |
| Can an index be safely rebuilt? | Drop all derived structures, interrupt reconstruction, replace a file under the same name and replay a replica batch twice. Recover user work once, retain unresolved links, and verify affected coverage before publishing. |

## Measured Follow-Up

On macOS arm64, two synthetic one-million-row comparisons used matching SQLite 3.55.0 and SQLCipher 4.22.0 builds with FTS5. The indexed files used 101,396,480 and 105,357,312 bytes respectively. Reopening the encrypted store through its first schema read took 77–78 ms. Keep unlocking in Search, off the typing path. These figures exclude media, vectors, replicas and backup space.

Wrong-key and stock SQLite reads of the encrypted database failed. After forced process exit, committed changes survived and uncommitted work did not. A saved search and correction survived a trigram rebuild. A separate encrypted exact query over 42 real photo vectors reproduced the in-memory top five, rejected an incompatible recipe and skipped a replaced item. This leaves whole-index replacement, backup restoration, device key management, power loss and non-Mac builds to verify. The headless music trial used a separate disposable store.

## Handoff

**2026-12-27 · Follow-up.** The Mac storage experiments above and isolated Linux music queries update the baseline below. The server still needs a real protected connection and recovery testing.

2026-12-27 · Historical source and design review against `82590ff2` on macOS. Read the Viewer task scopes and Search drafts, checked supplier and platform documentation and recalculated the capacity tables. Planning only. At this stage the proposed SQLite, SQLCipher and vector combinations awaited pinned builds. The storage server and offline replica have no deployment evidence yet. Keep the headless boundary from the first desktop experiment and evaluate the server in parallel.
