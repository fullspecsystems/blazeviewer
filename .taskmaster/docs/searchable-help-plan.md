# Searchable Help for Blaze Viewer

Task [#181](../tasks/tasks.json) · [Release checklist](release-checklist.md) · Companion project `../blazeviewer-site`, especially `docs/documentation/{maintenance,coverage,search}.md`.

## What the reader gets

In **0.8**, press `?` to see the shortcuts set on this computer. Choose **Help → Blaze Viewer Documentation ↗** to browse the full manual. A small link beside a setting or panel takes you directly to the paragraph that explains it.

**After the guide is ready**, try “remove GPS” in the search field macOS already puts in Help. Alongside native menu matches, see **Export an Image › Choose What to Keep**. Select it to open that exact section. Searching stays local. The browser sees only the chosen guide URL. A later in-app search can show the relevant steps offline, including the reader’s own shortcuts.

## 1. Links and the 0.8 release

The shared list lives in [documentation.rs](../../crates/blaze-app-core/src/documentation.rs). Both shells use these URLs. The `documentation` action starts unbound so it can be assigned in Shortcuts. The `help` action keeps its local behavior. Help opens the default browser only on request. It sends no file, OCR text, settings, query or tracking parameters and makes no availability checks.

| Entry point | Destination under `https://blazeviewer.app/docs/` |
| --- | --- |
| Help menu and Full Documentation in Keyboard Shortcuts | Docs index |
| Read a PDF in Keyboard Shortcuts, Details and Text while viewing a PDF on Mac or Windows | `pdf/` |
| Export → Strip metadata | `export/#choose-what-to-keep` |
| Settings → File picker | `privacy/#where-will-open-take-me` |
| Inspector → Text for other files, or Describe for all files | `panels/#text-and-describe` |
| Settings → Subtitles | `subtitles/#automatic-subtitles` (expandable note) |

**Windows check, 2026-12-17** (`main` at 3137e4fd, not a release candidate). The Help menu
item exists with no default key and opened the default browser on the docs index. The links in
Keyboard Shortcuts, the Text and Describe tabs, Export and both Settings tabs render with their
arrow. `check-doc-links.py --live` passed for all five. Picker history: a 0.7.0-style config
with an offline pin lost only its `last_folder` line at launch, comments and unknown keys kept,
and an unpinned launch on a folder recorded it again.

### Before shipping 0.8.0

- [ ] Compare the candidate against `v0.7.0`. Read the changelog and the site’s generated review list. Include differences between platforms, changes without bindings and screenshots of affected controls.
- [ ] Walk a locked PDF from a folder into page view and back on Mac and Windows. Cover session password reuse, unlock before Copy or Export, full path, Previous Folder, thumbnails, Details and page rendering. On Mac, distinguish drag to select and ⌥-drag to pan, Copy Text and copying a page image, and document text and OCR. Verify that Read a PDF works before unlocking and disappears when you switch to a photo.
- [ ] Recheck the picker guide with a pre-upgrade pin and stored folder, a missing volume, and an unpin followed by an explicit open. Check the Windows unsupported-file message. Keep platform/version notices until the corresponding downloads are live.
- [ ] Publish the linked pages before distributing builds that point to them. Run the live check below. Keep existing fragments working when headings change. A page redirect alone cannot fix an old fragment.
- [ ] Try Help with an empty viewer and with a file open. Check `?` offline, a custom binding, and each link in the default browser. Confirm the subtitle note opens, and that following a link neither toggles a control nor applies unsaved settings. Test Mac, Windows and Linux, including keyboard access and dark mode.

Run from this repository with the two checkouts side by side. Use the app candidate’s committed revision for the comparison.

```sh
(cd ../blazeviewer-site && python3 scripts/docs-review.py v0.7.0 HEAD)
(cd ../blazeviewer-site && python3 scripts/docs-preview.py --check)
python3 scripts/check-doc-links.py --public-dir ../blazeviewer-site/public
# After the site deploy
python3 scripts/check-doc-links.py --live
```

These are release checks. An ordinary build and test run has no dependency on the website checkout or a running server.

## 2. Agree on one portable search index

**Start when** the site has reviewed the coverage audit, including PDF help, and settled the canonical URLs. The site can launch its own search independently. The app needs its data, without a dependency on the site’s choice of search library.

1. **App → site.** Export a deterministic reference for each release and platform from `Action::id()`, labels, supported actions and the default keymap. Include unbound actions. Add tested entries for gestures and context rules (such as Space over video) that the keymap cannot express. Never read a developer’s preferences. Diff the reference in CI and flag unmapped changes for editorial review.
2. **Site → index.** Have `scripts/docs-preview.py --write` emit UTF-8 JSON from the same published articles used for HTML. Give each introduction, anchored section and independently linked disclosure a stable ID. Preserve ordered steps, shortcut table headers and answer text. Omit drafts, navigation, private notes and repeated parent content. Store reviewed aliases alongside the sources. An author can use AI to suggest questions during editing. The guide supplies every answer.
3. **Site → app.** Export a plain, versioned file alongside the HTML. Import a reviewed snapshot with the release and site revision into this repo. Bundle it as a read-only resource with the main app, outside Quick Look. Make the import deterministic and review the diff. The site can build MiniSearch data separately. No JavaScript engine, runtime model, live download or sibling checkout is needed in Blaze.

Proposed interchange example, subject to agreement with the site maintainer. The example text stands in for the rendered article excerpt.

```json
{
  "schema": 1,
  "appVersion": "0.8.0",
  "locale": "en",
  "topics": [{
    "id": "navigate.video",
    "path": "/docs/navigate/#when-you-get-to-a-video",
    "guide": "Navigate Through Files",
    "heading": "When You Get to a Video",
    "answer": "Skip the current video, even while paused.",
    "aliases": ["How do I skip a movie?", "wrong clip"],
    "platforms": ["macos", "windows", "linux"],
    "actionIds": ["skip_next"]
  }]
}
```

Validate the schema, target app version, locale, unique IDs, supported platforms, known actions and real HTML destinations during import. Resolve only canonical paths under `/docs/` against the fixed HTTPS origin. Reject schemes, traversal, query strings and foreign hosts. Use stable topic IDs for ranking tests even if a guide moves. Preserve earlier URLs for installed versions. Check the input size and measure the final bundled size. Ship no index when the snapshot is absent or incompatible. The 0.8 links still work.

## 3. Add topics to native Mac Help

Build a small vertical slice with a fixture first. Use [AppKit’s NSUserInterfaceItemSearching](https://developer.apple.com/documentation/appkit/nsuserinterfaceitemsearching) and the existing `NSApp.helpMenu` in [MenuBar.swift](../../mac/Sources/BlazeViewerMac/MenuBar.swift).

1. Retain one search handler for the application lifetime. Register it on the main thread with `NSApp.registerUserInterfaceItemSearchHandler(_:)`. SwiftUI can replace the menu in place. Keep setting the Help submenu on rebuild, keep the same handler and unregister on teardown. Avoid duplicate rows and keep AppKit’s own menu-command results.
2. Have `searchForItems(withSearch:resultLimit:matchedItemHandler:)` call a pure local matcher. AppKit can call from a background thread. Load the resource once on demand off the main thread, coalesce concurrent loads, and search an immutable snapshot. Return empty results for blank queries, nonpositive limits or an unreadable index. Cancel superseded work, drop stale callbacks and return at most the requested number in rank order. Do not read mutable viewer state on this thread.
3. Pass immutable topic objects through AppKit. Return `[guide, heading]` from `localizedTitles(forItem:)`, or the guide title alone for an introduction. Let AppKit draw the hierarchy. Do not invent an extra menu or duplicate existing menu commands.
4. In `performAction(forItem:)`, validate the topic and open its fixed destination through `NSWorkspace` on the main thread. Choosing a topic must never execute the command it describes. Leave `showAllHelpTopics(forSearch:)` unimplemented until a local results view exists. Sending a query to a web search URL would leak it.
5. Start with the shared matcher below. Expose only a narrow search interface through `blaze-mac-ffi` if implemented in Rust. Keep the matcher independent of the event pump, renderer and per-file state. A small Swift package can exercise AppKit integration with a fake matcher and URL opener.

### Ranking and acceptance tests

Compare simple token matching with reviewed aliases before adding complexity. Filter by platform and locale first. Rank exact shortcuts, titles and alternate questions ahead of prefix matches and body text. Allow modest typo tolerance for longer terms. Preserve `?`, `.7z`, `.3mf` and single keys. Treat `Shift + Space` and `Shift+Space` alike, and distinguish a standalone `A` from the article “a”. Deduplicate by topic ID, break ties consistently, and return no results for a poor match.

| Try typing | Expected top result |
| --- | --- |
| Can I get words out of a screenshot? | Text and Describe |
| remove EXIF / share without GPS | Choose What to Keep |
| How do I hide my last directory? | Where Will Open Take Me? |
| skip a movie | When You Get to a Video |
| drag over selectable PDF text | Mac PDF instructions including ⌥-drag, once published |

- Share a query fixture with the site. Keep a separate set of unfamiliar paraphrases, typos, unrelated questions and platform-specific queries. Report top-one and top-three accuracy and false positives separately. Require the agreed examples to pass before shipping.
- Unit-test limit handling, cancellation, concurrent searches, malformed or missing data and URL rejection. Test search with networking disabled. Verify no query, file data, recent-search list, log, telemetry or cache is written or sent by Blaze. Only an explicit link opens the browser, which may keep its own history.
- On macOS exercise native menu results alongside topics, keyboard selection, VoiceOver, rapid edits, clearing the field and a menu rebuild after toggling fullscreen. Confirm selecting the same topic from different queries opens exactly the same URL.
- Measure the index size and cold and warm query p50/p95/p99 against the release snapshot. Compare launch and keypress-to-display measurements on the benchmark corpus with Help unused and while searching. No index work belongs on the photo path. If the native integration fails these checks, keep the links and defer search.

## 4. Optional offline answers on every platform

Once ranking is useful, let readers open a local **Search Documentation** view on Mac, Windows and Linux. Evaluate ⌘K and Ctrl+K against defaults, user bindings and text entry before assigning them. Keep `?` as a one-keystroke cheat sheet. On Mac, route **Show All Help Topics** into this view with the question in memory.

Show the guide, heading, a short excerpt or relevant table row, and a link to the full section. Resolve shortcut tokens by action ID using the live keymap, including unbound and context-dependent actions. Keep the platform’s gesture hints. Support arrows, Return, click, Escape with focus restoration and an accessible result count. Offer contents for no match. Clear the query on dismissal. Retain only the bundled guide and preserve the links if local search is unavailable.
