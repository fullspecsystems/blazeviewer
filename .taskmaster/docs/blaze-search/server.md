# Search a Server Without Walking Its Shares

[Product plan](../blaze-search-plan.md) · Proposed headless and offline design · 2026-12-26

**The defining test is a laptop that can find an album on a reachable server with no file share mounted.** Repeat with the server disconnected and a previously authorized local copy of the index. In both cases the client should be able to show results without asking the original filesystem a single question.

**Release boundary agreed on 2026-12-27.** Prototype this early against the same engine contract as the desktop. Start with a private pipe and synthetic inputs. A separately reviewed LAN trial follows. Server provisioning, remote authentication, replica storage and disconnection tests are release requirements for their respective capabilities. None requires delaying a desktop build that ships without those capabilities.

## Three Deployments

| Deployment | Who reads originals to build the index? | What the client searches | When the originals are needed |
|---|---|---|---|
| Desktop only | Local Search engine | Local encrypted index | Explicit opens, permitted analysis and missing previews requested by the user |
| Headless server | Service on the storage machine | Authorized result pages from the service | The service reads files locally. A client needs access for an explicit open. |
| Paired offline client | Server publishes approved search data | A read-only, encrypted local copy | Full viewing or work that requires information excluded from the copy |

A desktop may index an ordinary mounted share if no server is available. Keep its scans in the background and expose the last successful refresh. A service close to the originals avoids asking each desktop to repeat that work. Test a portable Linux process on a storage server. No server-specific desktop UI or GPU requirement for basic search.

**What has run.** Replayed at `975b5eca`. A Mac client used private pipes to separate Linux arm64 and translated x86-64 containers on the same host. Each built the index inside the container without a client mount. After the source path went away, two pages of one album each reproduced the original full page in the same order. Reconnecting restored open resolution. No LAN transport, authentication, offline replica or Viewer playback was involved.

## First Remote Round Trip

1. Give a single-owner service read-only access to a synthetic music directory and a separate writable data location. Index names and audio tags with internet access denied. Wait for the first searchable batch, then query during the remaining scan.
2. Pair a desktop explicitly. Grant access to one exported location. Do not share the raw database over a filesystem mount. The server filters results and counts to authorized locations before returning them.
3. Search for an artist and tagged year. Require separate evidence for a release-year filter (#319). Return a page of album and track metadata, match reasons, stable IDs, source revisions and optional already-generated artwork. Test paging, sorting, changing the filter and cancelling a slow query.
4. The result list must avoid mount discovery, per-row file checks, native shell thumbnails, path canonicalization against the share and directory listing. Use generic icons when artwork is unavailable. Search must explain its last known state without probing the original for every row.
5. On explicit open, resolve the stable ID against the permitted root, check access and revision and map to the client's current mount. An unmapped location can offer to connect or set a mapping. Never open an arbitrary path supplied by an untrusted peer. Keep streaming from a dedicated media endpoint out of the first experiment.
6. For a Search preview, prohibit folder discovery. Use a cached preview, request only an authorized item from the service, or show a placeholder. Test a track with no embedded art, a disconnected mount and denied listing with the item still readable. Count even failed attempts to list or probe parents. For **Open in Viewer**, send the resolved file through the [normal single-file route](../../../crates/blaze-core/src/open.rs#L114). Folder listing, arrow navigation, panels and companion discovery are expected after that handoff. Time them separately. Strict open remains deferred (#321).
7. With Viewer absent or the file unsupported, offer the system application. If a preflight check detects change or loss, keep the query and selected row and allow refresh. A different file must never inherit old evidence in Search. A player may reopen by path after the check (#318), and the Viewer window may still wait on a slow open (#322). Do not promise playback of the indexed bytes or immediate opening.

**Measure separately** time to first result, time to first artwork, time to first playable frame and sustained playback. A design that waits for original thumbnails before publishing a result page fails the first test.

## Keeping the Index Current

- Assign a stable library and location identity independent of drive letters, mount points and display names. Keep relative identifiers separate from raw platform paths. Handle case, Unicode, aliases, moves and multiple folders with identical basenames.
- Let the source own changes to derived facts. Combine available change notifications with periodic reconciliation. A missed event, watcher overflow or interrupted scan marks coverage uncertain. Never treat an inaccessible root or an incomplete scan as mass deletion.
- Publish consistent batches with an ordered change sequence. Include removals and permission changes. A newly paired client takes a scoped snapshot at a recorded sequence, then applies changes after that point.
- Make changes safe to replay. Stage a batch, validate its source and scope, and advance the local checkpoint only with the committed changes. A gap, expired change history or replaced library requires a fresh snapshot. Keep the last authorized complete view while refreshing if access still permits it.
- Give stale, unavailable, deleted and permission-denied different internal states. Do not leak a restricted file's existence through counts, suggestions or artwork. A successful online permission denial takes precedence over a stale local positive.

## Offline Copies Are a Separate Permission

Start with no replica. Offer **Make searchable offline** per authorized location and device. Estimate size and show what the device will retain. Begin with names and tags. Text, transcripts, embeddings, faces and thumbnails each require a separate inclusion decision. Original media stays on the source. Missing capabilities should be obvious when disconnected.

A disconnected device cannot learn about a new server-side revocation until it communicates again. Decide whether a grant expires locally, requires periodic renewal or remains available until explicitly removed. If immediate revocation is required, disable offline copies for that location. Never promise remote erasure of a disconnected copy. A permanent local-only desktop installation must work without any server or online check.

Propose one owner, paired devices and read-only replicas first. Keep user-owned annotations and saved searches separate from replicated machine output. Avoid multi-writer annotation sync until conflict handling, recovery and the authoritative copy are defined. A rebuild or a resync must never silently discard local user work.

## Failures to Simulate

| Break the system | Required observation |
|---|---|
| Block directory enumeration on the client | Zero original-share operations for indexed queries, paging, highlighting and cached previews. A requested item preview never enumerates neighbours. Start a separate measurement at normal Viewer open. |
| Disconnect halfway through indexing | Local queries remain responsive. Offline files retain last-known information and no mass deletion occurs. |
| Interrupt, repeat or skip a replication batch | No mixed generation, duplicate or silently missed removal. Resume or explicitly request a fresh snapshot. |
| Move the server root or change the client mount | The same item still resolves after an explicit remap. A different library using the old path cannot impersonate it. |
| Remove access while the client is connected | Stop delivery, clear affected results, invalidate affected local data and refuse new opens. Test previously issued handles. |
| Search without a replica, with a partial replica and with a locked replica | Explain exactly which locations and evidence are available. Do not imply that an unsearched library has zero matches. |
| Disconnect after finding a recording | Keep permitted data available and Search responsive. Decline an unavailable original at resolution. After handoff, measure Viewer’s error or wait separately. |

A remotely exposed service needs a separate review of pairing, client identity, protected transport, permission enforcement, recovery and upgrades. Keep network access disabled for the local prototype. Do not expose an unauthenticated service while experimenting.
