# From a Question to the Right File

[Product plan](../blaze-search-plan.md) · Proposed interaction and indexing rules · 2026-12-26

## The First Minute

1. Choose a folder. Explain that names and selected contents will be indexed locally and persist after quitting. Show which types of analysis are enabled and let the user choose exclusions.
2. Make the search box available immediately. Publish searchable batches while enumerating. Keep location and file type visible, including an option for all file types. Never mix in web results.
3. Show what can already be searched. If enumeration is incomplete, report items discovered so far. An unknown total cannot support a completion percentage.
4. Let the user find by name, refine by type, preview, open or reveal an item, and return. A folder with no AI capabilities should already be useful.
5. Explain what a next step could add. Offer to process a narrowed set, with a cost estimate when available, a stop action and a clear data destination.

Avoid an administrative catalogue setup screen. Expose locations and their capabilities. People who only want music can start there.

## One Query, Three Ways In

Use one typed representation for plain language, explicit operators and field controls. A parser can handle literal text, dates and familiar fields initially. A later local model can propose structured interpretations. Show inferred constraints as editable controls and preserve the literal wording for fallback.

| Query | Interpretation to show | Behaviour to prove |
|---|---|---|
| `albums by Example Band from 1997` | Music, artist Example Band, tagged year 1997, group by album | Prefer exact tags. Distinguish recording date, release date and modification date. If the [reader](../../../crates/blaze-tags/src/id3.rs#L219) reports a generic date, label it as such. Let the user choose a specific date source. |
| `photos of a blue truck in 2007` | Photos, capture year 2007, visual description “blue truck” | Rank visual matches within the chosen scope. Surface missing dates and unchecked images separately. |
| `find videos where someone says rain` | Video, spoken words, whole word “rain” | Return timed transcript evidence. Offer subtitle matches separately. Neither a filename nor “train” proves anyone said the word. |
| `files ending in .xlsx` | Filename or literal text in the selected scope | Find the file without opening it. Hand off to the appropriate application if Viewer cannot display it. |
| `photos of a labelled person` | Photos and a possible personal label | Ask which user-defined identity is meant if ambiguous. Never infer a family relationship from speech, filenames or similar faces. |

### Interpretation and ranking

- Resolve permission and selected locations before interpreting the text. The model has no authority to add a folder, install a component, execute a file operation or contact another service.
- Explicit constraints win. A new interpretation must not silently remove a filter set by the user. Make quoted text and a literal-search mode predictable, including filenames containing operator punctuation.
- Keep required filters distinct from ranking preferences. Prefer exact artist and title for a precise music query. Allow visual or semantic similarity to lead when explicitly requested. Show a short reason for each match.
- Failed or uncertain interpretation leaves an editable literal query. Removing an inferred filter must be as easy as adding one. Round-trip the same constraints between the builder, operators and saved searches without losing fields.
- Keep results stable under the keyboard. New evidence can append matches. Offer refreshed ordering when it would move the focused row. A highlighted result never starts playback or changes the active Viewer deck.
- For short input such as `AB`, show exact artist and prefix matches immediately. Broader substring matching can continue separately. Never require three letters before searching or silently claim completion when only prefixes were checked. Include the [short-query case](search-probe.md#prepared-queries) in interactive tests.

### Preview and open

A highlighted result must be useful without a file share. Avoid lookups for folder art, companion movies, subtitles and icons. For an explicit preview use authorized item data only. If more context is needed, offer Open. Under the current working decision Viewer then opens the file normally and navigates its folder. Keep the search and selection available on return. There is no implied transfer of an ordered playlist.

### Dates, text and moments

Apply explicit file-type and original-date filters **before** limiting visual candidates. In a small trial, filtering by year range first retained six relevant photos in a shortlist of twelve. Cutting globally first left three. Keep undated files countable and offer a way to include them. For now read EXIF `DateTimeOriginal` and its offset directly. Viewer’s `date_taken` can fall back to digitization or writing. Use an origin-aware reader when #319 lands. Preserve repeated audio tag values in file order and check `Tags::stopped` before reporting a missing tag.

Keep original text and offsets through case folding, punctuation handling and language-aware tokenization. Search embedded lyrics or authorized companion text when present. External lyrics acquisition remains outside this plan.

Keep timestamps, track, language and evidence origin for every hit. Merge overlapping occurrences for display while retaining the distinction between transcript and subtitle. Start with normal file opening. A later timed handoff must validate the track and source evidence again, including changes during playback setup (#318). See the [original word-matching experiment](../pre-1.0/measurements.md#3-enumerating-and-filtering).

## Progressive Indexing

| Work | Useful result | Initial policy proposal |
|---|---|---|
| Enumerate | Name, location, extension, available dates and size | Stream immediately. No content reads just to match a name. |
| Read structured facts | Capture date, dimensions, duration, artist, title, album, track | Prioritize chosen media types. Bound I/O per file and publish partial facts. |
| Extract existing text | Embedded text, subtitle cues, document pages, existing transcripts and lyrics | Use existing evidence before running a model. Report unavailable readers. |
| Generate compact representations | Image-to-text and image-to-image retrieval with a CLIP-style model | Compare local candidates on the same labelled corpus. Keep compatible query and image encoders together. |
| Enrich selected media | OCR, speech recognition, sampled video frames, richer descriptions | Separate permissions and job queues. Start with scoped requests. Show which time ranges were analysed. |
| Verify candidates | Check a specific visual question on a limited shortlist | Bound candidate count and work. Keep query-specific answers ephemeral by default. |
| Optional people features | Cluster similar faces, then allow user labels | Separate opt-in, merge and split controls, correction and deletion. Defer implementation. |

Each stage can run independently. A music folder needs no image model. A transcript search can complete before image analysis begins. A persistent worker should resume after restart from committed batches. Model availability and batch processing consent are separate decisions.

For each derived result record source identity and revision, evidence type, covered range, provider, model build, preprocessing, language or track, settings and outcome. Never compare vectors across incompatible model spaces. During an upgrade keep old results usable where policy permits, mark their coverage and retire them after validating replacements. Do not recompute unrelated facts.

### Scheduling

Offer three ways to keep a location fresh. **Background** lets an authorized service monitor and reconcile changes when the search window is closed. **While Search is open** catches up when launched. **Manual** waits for an explicit refresh. Make starting at login a separate setting. Show last successful refresh and pending work for each location. Locking or removing the location takes precedence over every schedule.

Prioritize active opens and playback, then explicit scoped analysis, freshness of cheap facts and idle enrichment. Do not infer priority from passive Viewer browsing. Limit simultaneous reads per source, bytes in flight, queued results, model memory and accelerator use. Yield on input, dropped frames, low battery or memory pressure. A cancelled worker still counts until it exits. Pausing indexing must leave existing results searchable.

### Coverage is part of the answer

For a spoken-word query, an example status is **12 matching videos · 84 of 120 checked · 31 awaiting transcription · 5 unavailable**. The 12 belong to the 84. Show matching moments separately from matching files. If only part of a recording is transcribed, expose that interval. A sampled frame can establish a positive visual hit but cannot prove absence throughout a movie.

After a query is cancelled, its late results cannot populate the next query. Work already authorized for the library may commit independently if its scope and revision still match. A transient query must not become a saved search or widen the indexing policy.
