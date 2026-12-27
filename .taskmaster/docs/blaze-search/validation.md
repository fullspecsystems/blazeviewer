# Experiments Before a Release Plan

[Product plan](../blaze-search-plan.md) · Proposed order · 2026-12-26

The aim is to learn whether people can find the right file faster, including over a slow share, without compromising ordinary viewing. Use synthetic or explicitly licensed fixtures, isolated profiles, muted playback and disposable storage. Keep private paths, queries and images out of logs and reports.

## First Experiments

These are experiment IDs, not sequential release gates. Run 2 as an early parallel trial as soon as 1 yields a small fixture. Keep 3 and 4 independent of any server deliverable. For 5, separate local rebuild and durable-data recovery from the optional replica work.

| ID | Experiment | Evidence needed to proceed |
|---|---|---|
| 1 | Build a headless reader for names and music tags. Use the [reuse audit](architecture.md). | Find an unsupported file by name, rank an exact artist and album correctly, and make partial results searchable during the first scan. No desktop, model or network dependency. |
| 2 | Serve indexed results from a Linux storage host to one authorized client on an isolated network. | Find and browse an album with the share unmounted. Require zero original-share calls for cached results and no neighbour discovery in Search previews. Reconnect and hand a file to Viewer normally. Run the [failure matrix](server.md#failures-to-simulate). |
| 3 | Compare local visual retrieval strategies on the same labelled images. | Compare structured filters alone, visual embeddings, captions, and embeddings followed by selective verification. Show where an inexpensive shortlist loses the desired item before a stronger model can see it. |
| 4 | Prove precise spoken-word results and return to Search. | Distinguish “rain” from “train”, identify subtitle-only evidence, handle partial transcription, open the right track and time, and return to the same selection. Repeat with one product absent. |
| 5 | Rebuild, upgrade a model and disconnect a replica. | Restore saved searches and human corrections after deleting the regenerable index. Preserve unresolved edits. Recover from an interrupted upgrade. Find a known item offline with no file access. |
| 6 | Test the single search box with novices and experienced users. | Compare literal input, local interpretation and manual refinement on the same tasks. Capture time to correct open, unexpected constraints, recovery steps and failure explanations. |

The local and server experiments share fixtures. A permanent database, full server installer and natural-language model are unnecessary for the first demonstration. Keep early experiments isolated from personal media and the shipping Viewer.

**Desktop exit check.** Build and run with remote features absent, networking denied, Viewer absent and no server installation. Exercise the shipped search paths, privacy and recovery checks locally. Run the same typed queries through a headless driver to catch accidental dependence on desktop state. A failure in common code still matters to desktop correctness. Server-only installation, remote access and replica behaviour do not gate desktop shipment.

## Evidence So Far · 2026-12-27

| Trial | Established | Still to prove |
|---|---|---|
| Names and tags | A [reusable tag reader](reuse-audit.md#two-small-executable-checks) fed synthetic records to a local store. A first page was queryable after 32 of 1,211 items. Interrupted scans retained unseen items. An unsupported type remained searchable by name. | Test real formats, encrypted ingest, richer date evidence, a visible page and foreground contention. |
| Headless access | Local and child queries returned the same ordered editions. A Mac client paged through results from Linux containers with the source absent. Two stalled resolution workers left queries usable. | Trace a real LAN client with an unmounted share, test authorization, reconnect and an offline replica. Confirm normal Viewer navigation after a deliberate open. |
| Visual retrieval | On 42 public photos and five prompts, CLIP placed 14 labelled hits in 25 top-five slots. SigLIP 2 reranking the first 12 candidates per prompt raised that to 19. The first cut missed 13 of 42 labelled positives. | Use a larger independent set, absent targets, captions, visual question answering and exact versus approximate scoring. Reranking cannot recover a discarded match. |
| Recovery and privacy | In a separate [storage trial](storage-research.md#measured-follow-up), encrypted WAL recovery and text-index rebuild retained committed user work. Encrypted photo ranking and an in-memory control agreed. | Restore from backup after losing the entire derived store, interrupt a migration, recover keys, test locked operation and verify replicas. The music prototype used disposable plaintext storage. |
| Viewer boundary | [Mac headless replay](reuse-audit.md#viewer-recheck) distinguishes ordinary launch from an item with discovery disabled. | Full shell and real share traces, especially opening after a disconnection. No strict Viewer-open requirement for the first integration. |

## Measurement Contract

- **Corpora.** Start with 10,000, 100,000 and one million synthetic paths, both flat and nested. Include non-media files, repeated basenames, accents, mixed case and misleading extensions. Create distinct labelled media sets with embedded dates, album tags, near-duplicates, speech and visual distractors. Record the file and byte counts separately.
- **Latency.** Measure from input to the first correct visible match and to the first stable page. Time query planning, index access, network transfer and presentation independently. Record cold, warm, partial and updating states. A provisional goal is under 100 ms at p95 for a prepared local name search and under one second at p95 for the first page of a prepared LAN album query. Revisit both targets after the first measurements.
- **Cost.** Track first searchable batch, time to useful coverage, full indexing rate, bytes retained per item, disk growth during rebuild, CPU, RAM, GPU memory, power and cancelled work. Report model setup separately. Include client directory listings, stats and original bytes read for the server trial.
- **Relevance.** Label expected items and hard constraints before running comparisons. Report exact top result, recall at 10 and 50, wrong date or person matches, missed spoken words and timestamp error. A reranker cannot recover an item missing from its candidates. Report unchecked files separately from incorrect answers.
- **Viewer isolation.** Compare Viewer alone, Search installed but idle, indexing under load and both applications showing results. Track startup, held navigation, time to full quality, missed frames, audio underruns and idle wakes. Use the same hardware, build and files. Apply the [Viewer performance rules](../../../AGENTS.md#performance).
- **Reporting.** Record hardware, operating system, storage and connection, build, model revisions, sample sizes and p50/p95/p99. Alternate comparison order and show variance across runs. Use enough independent interactions before interpreting tail percentiles. Separate processor time, presented frames and physical input latency.

## Privacy and Recovery Checks

1. With Search absent, disabled, installed and running, repeat passive Viewer tests. Observe filesystem effects and interprocess traffic. No viewed-file signal, new index entry caused by viewing, query log or Viewer startup dependency. Keep existing picker tests.
2. In fully offline mode, deny networking and verify local search, saved searches, existing model inference, unlock, restart and normal operation after a long disconnected period. Include an unavailable model and a configured remote provider. There must be no fallback request.
3. Scan only approved roots. Introduce excluded subtrees, links, inaccessible paths, archives and managed libraries. Revoke access mid-job. No out-of-scope facts, counts, suggestions or late delivery.
4. Use synthetic markers in filenames, transcripts and annotations. Inspect databases, auxiliary files, exports, temporary files and diagnostics under lock and after a forced stop. Check recovery with a lost key and a restored backup. Absence of cleartext markers alone cannot establish encryption correctness.
5. Upgrade one analysis provider, invalidate an item at the same path, rename a folder and deliberately make identity ambiguous. Keep durable human work and never attach a correction to the wrong subject.
6. Test combinations of old and new clients, missing applications, closed services and incompatible capabilities. Each product must retain its standalone functionality.

## Release and Repository Questions

Prefer a single workspace until dependency and build measurements give a reason to split it. Compare feature graphs and packaging for Viewer alone, Search desktop and the headless engine. Do not ship background services, databases or AI runtimes in Viewer solely because Search uses them. Keep the protocol versioned independently of the application versions.

The existing [licence](../../../LICENSE.md) and [contributor agreement](../../../CLA.md) are written for Viewer. The [PolyForm Perimeter terms](https://polyformproject.org/licenses/perimeter/1.0.1) permit distribution subject to conditions and restrict competing products. Before publishing Search code, review the definition of covered software, shared libraries, contribution scope, notices, third-party dependencies and model redistribution rights. Check the [contribution policy](../../../CONTRIBUTING.md) and existing agreements with counsel. No licence change is proposed here.

Keep payment and update policy outside the query engine. A possible perpetual version with optional updates should remain usable offline. Protect access to personal annotations and their export across changes in subscription or edition. Defer pricing, packaging and evaluation prompts. No customer-facing promises follow from this draft.
