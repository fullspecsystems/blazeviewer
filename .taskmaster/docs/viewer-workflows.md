# View, Browse and Inspect

Rafael · 2026-12-28 · Design notes from the first Mac layout trial · [Engineering plan](panel-architecture-plan.md) · [Overview #260](selection-and-overview-plan.md) · [Blaze Search](blaze-search-plan.md)

**Opening a photo still opens a photo.** A person who occasionally checks the exposure should never need to arrange panels. A person reading a transcript beside the video should be able to keep both in view for an hour. Start from what they are doing, and offer more space when they ask for it.

## What We Learned

The disposable Mac lab used Viewer's panel styling, breadcrumb model and inspector row types with four demo photographs and simulated annotations. The owner tried it before reading instructions. Moving a panel by its top bar made sense after a little exploration. Double-clicking the grip to restore it went undiscovered. Seeing separate tabs at once was valuable. Six equally prominent floating cards in a second window made it hard to tell where to look. This is one person's qualitative feedback. The lab did not exercise Viewer's playback, analysis, loading or performance.

**Direction agreed with the owner.** Keep the simple default. Explore Mac interactions first, then adapt them for Windows and Linux. Allow tabs to separate and rejoin, movable groups, magnetic inset edges, resizing on all sides and a discoverable reset. Prioritize the [single-inspector problem](panel-architecture-plan.md) for the next 0.x feature release.

**Still to test.** Independent external panels, how to expose dragging, whether Browse and Inspect share one secondary window initially, and how much browser UI both products should share. “Companion Window” is a working description. No new app-wide mode, permanent toolbar, storage setting or shortcut has been approved.

## What People Come to Do

Read these as example flows. Each row is a reason to show or hide something, not a proposed mode button. Existing key examples come from the [default keymap](../../crates/blaze-app-core/src/keymap.rs). Respect remapping and host conventions.

| Job | Start with | Bring forward on request | What must survive |
|---|---|---|---|
| Enjoy photos or present a slideshow | View, centred fit, `S` for slideshow | Pause, interval, a momentary glance at metadata | Return to the same frame and previous tools. No controls covering the presentation once settled. |
| Watch a film or follow a lecture | View, playback and subtitles | Chapters, tracks, timed transcript, seek to a line | Playback clock, audio choice and subtitles when focus moves. |
| Listen to an album | View, artwork and track information | Track order, queue, next track, repeat and shuffle | Opening a folder or inspecting a different track must not cut off the song. Trial continuous play separately. |
| Read a PDF or inspect an archive | View the page or member | Contents, page thumbnails, selectable text and local find | Page, zoom, scroll, archive context and session-only access. |
| Get one's bearings in a folder or Photos album | Browse, hierarchy beside thumbnails or a list | Scope, list columns, parent path, type and date filters | Current item, tree expansion, sort, scroll anchor and checked items. Respect source capabilities. |
| Find something whose location is uncertain | Browse, explicit scope and filter field | Whole-tree matching with progress and cancellation, or a separate indexed search | Distinguish partial, unavailable and empty results. Leaving a layout never starts a crawl. |
| Reclaim disk space or select keepers | Browse, size and duration columns with a large preview | Quick play, compare, mark, sort by size, check affected items | A highlighted row, a compare pin and checked files have different meanings. Filtering cannot silently expand a destructive action. |
| Compare nearly identical photos | View, fast alternation with a reference | `Y` to compare, `Shift-Y` to pin, exposure and dimensions | Preserve the reference and current item when changing layout. |
| Check one fact, then get out of the way | View, `I` or `Shift-I` | Details, then `Tab` to clear the photo | No new window or mandatory tutorial. |
| Investigate a recording or verify its contents | Inspect, transcript beside Details | Codec, available audio tracks, chapters, description, speaker or text search | Scroll and search position per tool, clear Copy/Find targets, and a seek that affects the right recording. |
| Generate or verify new information | Inspect, show existing evidence and its source | Explicit recognition, transcription or description with progress and cancellation under existing preferences | Showing a pane cannot imply consent, change the model or send data. |
| Export a derivative | Invoke Export (`E`) for the intended item or selection | Preview, format, size, destination, progress and cancel | Keep the target and settings unambiguous. On return restore inspection and playback context. Audio and video export remain separate proposals, #349 and #350. |

**Analyze** is a useful verb when asking Blaze to do work. Inspect should be useful with the facts already available. Export has a target and an end, so it can borrow space temporarily. Neither needs a permanent fourth or fifth workspace. Slideshow and continuous music playback both advance a sequence, but elapsed time and end of track are different triggers. Test interruption, manual skip and resume before unifying the controls.

## Two Tools Beside One Viewer

Use native split views with draggable dividers in a secondary window. Try a toolbar with two real tabs, **Browse** and **Inspect**. A single command should open either directly. Allow a tab to become its own nonmodal window and offer a visible way to bring the two back together. There is no need to name the container first. Test “Show Browser” and “Show Inspector” in the Window menu.

```text
One display, Browse in place           Extra display, Viewer remains the preview
┌────────┬──────────┬───────────┐       ┌──────────────────┐   ┌────────┬─────────────┐
│Folders │Grid/list │Preview    │       │                  │   │Folders │Grid or list │
│Albums  │          │           │       │  Current media   │   │Albums  │             │
└────────┴──────────┴───────────┘       └──────────────────┘   └────────┴─────────────┘

Inspect a recording                     Inspect a photograph
┌────────────────┬──────────────┐       ┌────────────────┬─────────────────┐
│File and codec  │Transcript    │       │File and camera │Description      │
│Tracks          ├──────────────┤       │Exposure        ├─────────────────┤
│Chapters        │Description   │       │Location        │Recognized text  │
└────────────────┴──────────────┘       └────────────────┴─────────────────┘
```

- **Browse** is the [Overview proposal](pre-1.0/browser.md) shown in place or beside the viewer. Prefer the result area when space is scarce. On a second screen the main viewer already provides the large preview. Avoid another decoder and player.
- **Inspect** gives the long text room. Group short facts in collapsible sections. Show the relevant tracks or camera fields in context. Keep headings that orient a reader, remove repeated window controls from each section. Keep a requested but unavailable detached tool identifiable, with an explanation. Switching to a photo should not turn a second Transcript into a duplicate Details pane.
- **Both** can be useful when auditioning recordings or comparing photos. Allow one Browser and one Inspector per viewing session in the trial. Separating or rejoining them is window placement. It must not duplicate panels, change selection, restart playback or discard text selection. Start with one instance of each tool. Defer arbitrary nested splits, named workspaces and synchronized copies.
- **Focus and selection.** While browsing a playing album, a highlighted row can preview a candidate without replacing the playing track. Explicit Open changes the viewer. Inside a still-photo deck, test following the highlighted thumbnail immediately. Clearly label the inspected item if it differs from the highlighted row. Keep checked items separate. Test two Viewer windows before letting a companion follow whichever window is frontmost.
- **Recovery.** Try `Tab` for overlays on the image. Preserve a deliberately separate Browser or Inspector. Restore panels to the originating Viewer if a screen disappears. Closing an auxiliary window must never close media. Compare returning its tools immediately with hiding them until requested. Keep layout experiments in memory.

## Make Separation Discoverable

A Mac user can already [drag a window tab out or use a menu command](https://support.apple.com/guide/mac-help/mchla4695cce/mac). The lab's tabs looked like a segmented control, which invites clicking. They need to look and behave like movable tabs before we expect the gesture to transfer.

1. Leave usable blank space in the header for dragging the group. Compare a narrow grip with a plainly draggable header. Keep a distinct area for the title of a one-tab group. Resize at every edge and corner with appropriate pointers and forgiving hit areas. Remove the permanent corner arrow. Snap near the normal inset, show the proposed position, and let Option bypass snapping.
2. Test **Show Alongside** on the tab the user wants to see, with the current tool left in place. For example, a menu on Transcript could offer **Show Alongside Details**. Compare that wording with **Move Tab to Separate Panel**. Expose the same actions through the panel menu, contextual menu and keyboard. Include **Move Tab to New Window**, **Move Tab to…**, **Reset Panel Position** and **Reset Panel Layout** where applicable. Show valid destinations by title. A person should be able to see Details and Transcript together without discovering drag or consulting Help.
3. On hover, try a subtle tab outline and a short hint such as “Drag to separate or move to another panel.” After a movement threshold, show the lifted tab and a preview of the result. Highlight a receiving header and insertion position. Over clear media show a panel outline. Outside the window preview a separate window before release. Compare external drop with requiring the menu command. Never initiate a file drag from a tab.
4. Click still selects. Escape or cancelled capture restores the starting arrangement. Rejoin by dropping on a header or choosing a menu destination. Undo Layout and Reset must not undo, repeat or obscure file operations. Double-click can be an optional shortcut only if it does not conflict with the system's title-bar behaviour.
5. Compare floating, pinning one side and the lab's **Avoid Panels**. Pinning gives stable photo geometry. Automatic fit can shrink or jump as tools move. Refit only after a drop. Keep the default fit unchanged until someone asks.

## Apple Precedents

- **Aperture** was the closest match for the visual task. Apple's [Aperture 3.4 User Guide](https://manualzz.com/doc/53737177/apple-aperture-3.4-user-guide) describes a full-screen filmstrip that could sit along three edges and an Inspector HUD that could be pinned beside the image. Try a pinned inspector before general docking.
- **Keynote** lets users [switch between a navigator and a light table](https://support.apple.com/guide/keynote/change-the-working-view-tanae4979928/mac). This is a good model for entering Overview on one screen.
- **Final Cut Pro** can [move a browser or viewer to a second display](https://support.apple.com/guide/final-cut-pro/verfa85dcd9e/mac). Borrow the easy round trip. Apple also describes [inspectors that follow the selection](https://developer.apple.com/design/human-interface-guidelines/panels) and [standard window resizing](https://support.apple.com/guide/mac-help/mchlp2469/mac). In-window overlays remain custom behaviour to test.

## Next Lab Trials

Keep the original lab available for comparison. Run each trial with fresh session state, demo media and no instructions on gestures. Record first action, time to success, mistaken actions, recovery without help and whether the next task was easier. Separate observations from opinions.

| Trial | Give the participant a goal | A reason to change the design |
|---|---|---|
| A. Overlay controls | “Keep Details visible while you read the transcript. Move both away from a face. Put everything back.” Compare the old grip, header and menu approaches. | Needs a manual, confuses moving the group with detaching, loses a tab, cannot resize from the nearer edge or triggers a media action. |
| B. A second screen | “Keep the film playing. Find the codec and a spoken line. Browse another folder, then go back.” Try combined, split and rejoined windows. Unplug a screen and repeat in native and Quick Full Screen. | Playback changes on highlight, focus gets lost, panels go missing or a new window covers the presentation. |
| C. Browser reuse | “Find a large video in these folders, then find an offline search result.” Run the same grid and list with fake live and indexed providers, once with Viewer absent. | Search needs the original share to scroll, Viewer starts indexing, or a layout change opens another file. |

Add a short mock recording with chapters, an album with a queue and a multipage document alongside the photographs. The first trial can be built in the disposable lab independently of production work.

## Handoff

- **2026-12-28 · Rafael · Viewer `1cc5c6d2`, local Mac lab `72dbdf6`.** Recorded the owner's first-use feedback, examples to test and the difference between agreed interactions and proposed layouts. The earlier lab passed nine model tests and offscreen checks. Neither those checks nor the owner's trial validate multi-display handling, performance in Viewer or egui. The next experiment is A. No implementation or shortcut changes in this planning pass.
