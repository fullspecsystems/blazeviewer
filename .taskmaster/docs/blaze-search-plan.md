# Blaze Search

Product direction and experiments · Rafael · updated 2026-12-27

**Find a file in the places you chose, understand why it matched and open it at the right place.** The first useful result should arrive while the rest of the library is still being indexed. A search across a server should work even when listing the original folders would take minutes.

The owner supplied the product direction below. The sequence, technical designs and acceptance criteria in this draft are proposals. The current work is research with disposable experiments. No release date is committed.

**Owner decision · 2026-12-27.** Design the engine for headless operation from day one and prototype the server early. The desktop application can ship independently. Server deployment, pairing, remote queries and offline copies have separate release checks.

**Single-result working decision · 2026-12-27.** Keep Search responsive without the original share while browsing results. When someone chooses Open in Viewer, pass the selected file through Viewer’s ordinary open path. Viewer may list its folder. The arrows navigate that folder and the panels behave as usual. Search keeps its own order and selection. Revisit this choice if experience warrants a restricted mode (#321). No new Viewer command is required for the first handoff.

## Product Decisions

| Subject | Direction |
|---|---|
| Breadth | Find any permitted file by name, path, extension and available file attributes. Specialize in photos, music and spoken or visual moments in recordings. Make type and location prominent. A spreadsheet or system file can be found without adding a renderer. |
| Role | Search is useful on its own and owns the richer browser. Preview, open in an appropriate app and reveal in the system file manager. Viewer remains a fast standalone viewer with its own unindexed browsing. Defer broad file management and arbitrary collections. |
| Scope | One search across selected locations. Let users control analysis for each location. Prefer explicit selection. Whole-computer onboarding is undecided. Keep database organization out of the setup experience. |
| Privacy | Viewer keeps its existing privacy contract. Search intentionally persists an encrypted index. Keep a fully offline path permanently available. Any future online processing requires a separate choice. |
| Valuable data | Preserve saved searches and human contributions across index rebuilds. Allow for named faces, corrected transcripts, edited descriptions and ratings later. Their storage rules matter before those features ship. |
| Background work | Keep results fresh while respecting resource use and user control. Design for a headless service near the originals and an optional offline copy of searchable data. |
| Analysis | Publish progressively. Reuse compatible work when authorized. Support both scheduled enrichment and focused analysis of promising candidates. |
| Interaction | Put one search box first. Natural language is the intended primary experience. Simple text search can ship earlier. Typed operators and advanced controls must express the same intent. |
| Engineering | Prefer one repository, independent applications and reusable media libraries. Keep the indexer and query engine usable without a window, a logged-in desktop or an installed Viewer. |
| Distribution | Public source under the current family of terms is the working preference. Independent installation should coexist with a possible bundle. Pricing, editions, update rights and evaluation terms remain open. |

## Three Experiences to Design Around

1. **Find an album on a server.** Search for a particular artist and a tagged year of 1997, filter to music and see tracks in album order with the share unmounted. Browsing results must not cause a mount or directory walk. Opening the original may require connecting. Distinguish recording and release years where the metadata supports that distinction.
2. **Find a particular photograph.** Ask for a blue truck in 2007. Restrict by capture date and photos, rank by visual evidence and offer to check the best candidates more closely. A person filter is available only where the user has enabled it and supplied a label. Missing evidence stays visible.
3. **Later, find a moment in a recording.** Find a spoken word, distinguish actual transcript hits from subtitles and titles, start playback at the matching word and return to the same result. Keep the active photo or video undisturbed while editing the query.

These examples exercise the main product bets independently. The first should work without an AI model. The second tests retrieval quality and the third tests precise navigation across products.

## Planning Documents

- [Shared code, ownership and privacy](blaze-search/architecture.md) covers the monorepo, durable user data, identity, consent and Viewer integration.
- [Indexing, questions and results](blaze-search/discovery.md) covers useful first results, language interpretation, ranking, analysis and coverage.
- [Server and offline operation](blaze-search/server.md) covers a headless indexer, remote search without directory walks, replicas and disconnection.
- [First experiments and release decisions](blaze-search/validation.md) gives the proposed order, comparison rules, failure tests and decisions to defer.

## Research Findings · 2026-12-27

| Read | What it changes |
|---|---|
| [A · Seven comparable products](blaze-search/prior-art.md) | Send everything needed to render a result page. A missing icon or date must not send the client to the original share. Check local encryption independently of synchronization. |
| [B · Shared library and dependency audit](blaze-search/reuse-audit.md) | Start the headless trial with the existing music tag reader. Keep directory enumeration, item identity and access to companion files explicit. Avoid loading the Viewer application core into Search. |
| [C · Storage engines, encryption and capacity](blaze-search/storage-research.md) | Try SQLite with SQLCipher and FTS5 first. Separate name, word and vector queries. Keep the live database on the machine running the engine. Measure total storage including previews and space needed to rebuild. |
| [Lab · Reproducible synthetic measurements](blaze-search/search-probe.md) | At ten million rows a two-character substring miss took close to a second. Return exact and prefix results first. For visual retrieval, benchmark filtered exact scoring before committing to an approximate vector index. |

### What the First Prototypes Established

The same music reader served local and headless queries from a synthetic library. A client could still page through the same ordered editions when the originals were unavailable. A separate encrypted storage test recovered committed edits after an interrupted write. On a small labelled photo set, filtering by original capture year before limiting candidates preserved matches that a global shortlist lost. These are independent experiments. The [validation record](blaze-search/validation.md#evidence-so-far--2026-12-27) separates their results from the remaining product tests.

### Where Search Stops and Viewer Starts

| Interaction | Expected behaviour |
|---|---|
| Type, sort, page or highlight | Use indexed fields and ready artwork. No original-share operations, Viewer launch or changes to playback. |
| Preview in Search | Use cached or explicitly requested, authorized item data. Never list neighbours, probe parent folders or search for sidecars. Use a placeholder if the preview cannot meet that rule. |
| Open in Viewer | Resolve and recheck the selected item on a worker. Pass its path as a normal file open. Keep the query in Search. Folder discovery, panels, picker rules and Live Photo deletion belong to Viewer. |
| Mapping missing, access denied or file changed | Keep the results usable. Offer the appropriate reconnect, refresh or fallback action. Never silently substitute a different search hit. A successful check cannot pin a player that reopens a path later. |

Next, test the [server round trip](blaze-search/server.md#first-remote-round-trip) over an isolated network, including direct observation of client file operations. Combine encrypted storage and the local reader, then prove recovery of human work after replacing the whole derived index. Keep these experiments independent of Viewer 1.0.

## Relationship to Viewer Work

The [review of session-only search](pre-1.0/search.md) and [overview work](selection-and-overview-plan.md) concern Viewer. Keep #205 session-only and #260 usable with Search absent. #309's [review](pre-1.0-review.md) informs the shared boundaries. None of these tasks authorizes a persistent Viewer index. Search needs its own backlog once the plan is accepted. A Search milestone does not gate Viewer 1.0.

## Decisions Worth Taking Next

| Decision | Proposed default | What would change the plan |
|---|---|---|
| First desktop demonstration | Prove fast local name and music search, then visual retrieval. Run the headless regression tests alongside it. | Real retrieval quality will determine which AI capabilities are offered first. |
| Reusing Viewer work | Explicit transfer first. Keep passive sharing off. | Automatic reuse could reveal viewing activity even without a history table. It needs a separate, informed agreement. |
| Server audience | Start with one owner and their paired devices. | Shared or multi-user libraries need permission-aware results, counts, thumbnails and offline grants before exposure. |
| Offline content | Offer searchable names and structured metadata first, scoped per device and location. | Faces, transcripts, embeddings and previews materially change storage and sensitivity. |
| Release platforms | Keep the engine headless and portable. Pick the first desktop and server targets after feasibility tests. | Requiring simultaneous platform parity expands packaging and validation work. |

## Handoff

- **2026-12-27 · Rafael · Viewer `975b5eca` and decision update `0ef73566`.** Rechecked [reader boundaries](blaze-search/reuse-audit.md#viewer-recheck) in a disposable Mac arm64 export. The follow-up commit changes task wording only. Adopt normal file opening as the working direction, keep strict opening deferred and enforce the no-listing rule in Search. See [ADR-025](decisions.md#adr-025--reading-an-item-looking-beside-it-and-knowing-which-version-it-is-are-three-questions) and #316–323. Remaining checks include real share failure, Windows ARM64, Windows and Linux filesystem traces, and both hosts during a user-initiated open. No Viewer code or task changes in this planning pass.

- **2026-12-27 · Rafael · research A–C at `82590ff2`.** Three parallel reviews, two disposable search probes and a headless-first release boundary. Ran the SQLite sweeps and one-thread vector controls on macOS arm64. Checked the workspace dependencies and source behaviour separately. No shipping product changes, vendor integration, task edits or deployment. The server can ship later. This initial pass preceded the later encrypted storage, photo and Linux experiments.
- **2026-12-26 · Rafael · original planning pass.** Reviewed the workspace at `e7360e29` on macOS, including the latest #312–315 notes, existing task scopes, manifests and contributor terms. Added this draft and its four companion documents. No product code, task updates, licence changes, builds or deployment. No performance or security outcome was claimed in that pass.
