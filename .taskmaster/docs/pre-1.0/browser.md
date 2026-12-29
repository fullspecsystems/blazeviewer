# A Browser You Can Leave in One Keystroke

[Review overview](../pre-1.0-review.md) · Rafael · #309 · 2026-12-26 · Source review of `a45ef275`, no live UI observations

> **Follow-up, 2026-12-28.** The [first Mac layout trial](../viewer-workflows.md) moves separating and rejoining tabs up the list. Test Browse in place and in its own window with the same selection rules. The [engineering proposal](../panel-architecture-plan.md) covers simultaneous inspectors (#351) before production tear-off tabs (#352). The observations and priorities below record the original review.

**Give Browse the centre of the window when asked.** Let Folders choose the scope, let the centre show the matches and let the inspector explain the focused match. Opening one result puts the media back in the centre. The ordinary viewer stays the default, including when someone double-clicks a file in Finder or Explorer.

## What Feels Crowded

Blaze already has two resizable sides. The pressure comes from which jobs have to share them.

| Current surface | What works | Where the next feature would strain it |
|---|---|---|
| Folders or Albums and Thumbnails, top left | Expand without opening, climb to a parent, use a breadcrumb, switch between All and Selected. | Looking at the folder hierarchy costs the thumbnail list. Putting a third results tab here would hide either the scope or the matches. |
| Details, Text, Describe and sometimes Transcript, top right | One inspector can follow the displayed item. The preferred tab can survive a file where it is unavailable. | Text already means OCR, QR codes and PDF text. Source code needs room to read. A search over many files has a different scope from a transcript search. |
| Export and Help | Export borrows the right side and keeps the inspector underneath. Help can cover Export. | Opening Help directly over the inspector clears its tab. The same question about a control can cost a user their reading position. Test restoring the prior tab and scroll on dismiss. |
| Selection sign, Info, toast, playback controls, subtitles and progress | Glanceable information can leave the picture quickly. | A disappearing toast cannot be the only explanation of missing or unchecked results. Keep coverage and Stop beside the results. |
| Settings and modal questions | Existing confirmation, password and Undo flows protect user work. | #246 records winit clicks reaching the viewer during a question. Check every entry point before adding commands that target a result set. |

The two nominal widths are 280 and 360 points. With two 24-point outer margins, the gap at an 800-point window is **112 points**. At 1,280 it is 592. This is the gap between the two rectangles where both are present, not the size of the centred picture. The Mac adjusts its corner inset and both sides can be resized. The calculation identifies a narrow-window test, not a measured overlap.

Evidence comes from [panel state](../../../crates/blaze-app-core/src/overlay.rs), [tab eligibility](../../../crates/blaze-app-core/src/app_core_impl/transcript_tab.rs), [Mac overlay placement](../../../mac/Sources/BlazeViewerMac/BlazeViewerMacApp.swift), [Mac panel controls](../../../mac/Sources/BlazeViewerMac/PanelChrome.swift) and [winit layout](../../../crates/blaze-app/src/panels_ui.rs). The three `panel_pos_*` options in `settings.rs` are poor evidence of current free placement. The reviewed hosts anchor panels to edges.

## The Same Job in Three Layouts

| Candidate | See scope and matches together | Read paths and timed excerpts | Cost to a viewer who never searches | Decision |
|---|---|---|---|---|
| Add Results to the existing left tabs | No | Narrow, likely to wrap | Small if completely dormant | Keep as a fallback for a small filter of the current deck. |
| Optional full-window Browse, building on #260 | Yes when space permits | Room for names, parent folders and times | Can be zero background work until invoked | **Prototype first.** Reuse the same results in List and Grid. |
| Persistent multi-pane file manager with arbitrary docking | Yes on wide screens | Good with enough width | More focus, resizing, restoration and accessibility rules on every launch | Defer. Reconsider only if users need several persistent tools at once. |

### A Proposed Round Trip

The following is a sketch. Counts are illustrative.

```text
VIEWER                       BROWSE                              VIEWER IN RESULTS
                             Trips / Include subfolders          3 of 12   Back to Results
                             [ Rush          ] [Videos] [Words]
                             ┌────────┬────────────────────────┐
  Photo or film      →       │ Trips  │ Lake.mov        02:14 │    →   Lake.mov at 02:14
  centred to fit             │  2025  │ “… Rush played …”     │        W opens Transcript
                             │  2026  │ Concert.mp4     14:06 │        Next follows results
                             └────────┴────────────────────────┘
                             12 matches · 84 of 120 checked
                             Stop Analysis    Close Search        ←   Return to row 3
```

- **Enter Browse.** Use the existing window. Keep the current photo, playback position, selection and compare pin. Do not trigger a new file open or a recursive walk simply by changing layouts. Focus the current row. Offer a separate **Search in Folder** command from the folder's context menu. Label the root and include-subfolders choice throughout.
- **Filter.** Text and kind filters work together. Show relative parent paths when basenames repeat. Let the user change from List to Grid on the same row. Start with List for filenames, dates and timed hits. Grid is the next presentation for visual work. Leave Mosaic until it can avoid probing each file for size and date.
- **Review.** Arrow movement changes focus. It does not play, open an archive, download an original, launch an external renderer, generate a description, or select files. A cached thumbnail is sufficient until a deliberate open. Keep an existing playback session running, with explicit controls, unless the user asks to switch media.
- **Open.** Return or double-click opens the focused viewable result, with a time when applicable. Show **Back to Results** and the current result count. For an unsupported file offer **Reveal in Finder** or the host equivalent. Never execute a search hit. Keep unsupported names available behind an explicit **All files** scope if the owner wants them. Start with viewable media for the normal results view.
- **Return.** Restore the query, scope, sort, scroll anchor, selection and focused identity. If the item went away, focus the nearest surviving result and say what changed. Use an explicit **Close Search** to discard the search and resume ordinary navigation on the viewed item where possible. Toggling the layout alone must not silently clear the search.
- **Adapt.** The list gets priority at small sizes. Collapse secondary columns, then the inspector, then put the scope behind a labelled button. Restore the user's widths on widening. A focused control must remain reachable. Keep current fit geometry in Viewer. Reflow Browse independently of the media surface to avoid repeated decode invalidations during a drag.

## Command and Selection Contract

The baseline Mac keymap contains 109 action entries, 82 with a default binding. That does not count every native shortcut or contextual control. Preserve user remaps and the single-key viewer commands. [Keymap](../../../crates/blaze-app-core/src/keymap.rs) · [Mac event monitor](../../../mac/Sources/BlazeViewerMac/CoreModel.swift) · [winit search routing](../../../crates/blaze-app/src/main.rs)

| Focus | Proposed behaviour | Must stay protected |
|---|---|---|
| Viewer | **View › Browse** from menu and toolbar. Try bare **G** as proposed in #260, subject to remaps. **G** again goes back. | Cmd/Ctrl+G remains Go to Page or Go to Date where applicable. Shift+F, Shift+T, I, Shift+I, T, D, Shift+D, W, E, V and Shift+V retain their jobs. Tab declutters the viewer. Its Esc and fullscreen settings stay intact. |
| Browse results | Arrows move focus. Return opens. V toggles the check. Shift extends by visible order. Context actions state their target and count. | A focused row and a checked item are distinct. Reordering cannot change which files are checked. No global shortcuts while composing text. |
| Folder outline | Arrow keys navigate and expand. Return uses the named command. The scope control changes the search root deliberately. | Opening a chevron alone never changes the deck. An archive is a closed item until entered. |
| Query, editable name or reader | Cmd/Ctrl+F acts within the focused surface. Arrow down from the query can move through results while editing. Esc first cancels composition or dismisses suggestions, then leaves the field. | Transcript already owns contextual Find. Text selection, Copy, Select All and Undo belong to the field or reader. Never intercept IME composition or send a typed V to selection. |
| Browse with no field active | Esc returns to the viewer. A visible command closes the search. Tab and Shift+Tab traverse controls. | One Esc is consumed once. No fallthrough to Quit. On focus loss cancel held navigation and deliver releases. |
| Confirmation, password or modal progress | Only the question receives commands and pointer input. Preserve existing confirmations. | Block underlying menu, toolbar, context, scroll, keyboard and queued pointer actions. Return focus on dismissal. |

**A high-risk mismatch.** Today `select_all` can continue selecting as the folder grows, and `click_selected` uses a deck interval or suppresses range selection in Selected. For a filtered list of source items 2, 80 and 9, Shift-selecting the first through last must choose exactly those three. **Select All Results** should snapshot currently matched identities and show the count. Late arrivals do not silently join. A filtered-out mark remains marked with a visible count. Hide batch mutation commands until the user can review the actual set and unsupported targets. A single-item viewer command still affects only the displayed item. Use [#259's existing distinction](../selection-and-overview-plan.md) and retain the existing batch worker and Undo rules.

## Native Behaviour and Acceptance

Blaze is a viewer/browser with one active media context. Browse is a reversible layout of that window. No additional document, new saved library or floating utility is needed for this trial. Use SwiftUI where it supports the behaviour. Reach for AppKit for a particular table, outline or reader when keyboard focus, virtualisation or text selection requires it. On Windows and Linux use the same actions with `blaze-ui` tokens and virtualised egui rows.

| Element | Native control and accessibility | Focus, context and interchange | State |
|---|---|---|---|
| Scope | Labelled outline with expanded and selected state, standard disclosure. | Arrow navigation and folder context menu. Accept an explicit Finder folder drop as a proposed new scope. | Root, expanded nodes and path only in this session. |
| Results | Table or collection with labelled rows, check state and distinct keyboard focus. Announce counts at a limited rate. | Range and toggle selection. Right-click inside a checked set names that set. Copy a path or drag a URL only for a real local file by explicit action. No synthetic paths, extracted files or implicit cloud fetch. | Cursor, query, rows, marks and sort for the session only. |
| Search | Standard search field with a distinct scope label, native editing and no recent searches. | Paste and Undo edit text. Return opens the highlighted result. Screen readers announce partial coverage. | No autocomplete history, saved queries or field restoration. |
| Inspector and reader | Labelled tabs with current value. Selectable native text in a bounded reading view. | Explicit Copy for selected text. Use W for the timed transcript, T for recognized text and a separate View Source action for rendered formats. | Preserve scroll and previous tab in memory. Save only deliberate layout preferences. |
| Toolbar and status | Validated menu actions and labelled equivalents, Help links accessible through Help even if shortened per #262. | Stop cancels analysis. Keep the reason for a blocked operation visible beside the control. | No media details in notifications or persisted status. |

**Trial and rollback.** Compare today's layout with a reversible Browse prototype over the same synthetic, deeply nested folder with duplicate basenames and a timed video. Start with results only, no edits. Keep the current Folders and Thumbnails commands working with the prototype disabled. Test first-use discovery, then repeat keyboard-only. Count focus changes, keystrokes, wrong opens, time to the correct moment and whether the exact row returns. Keep it only if the repeated workflow gets faster with zero wrong targets and no measurable cost when closed.

Verify small and large windows, both themes, high contrast, reduced motion, VoiceOver and Windows keyboard navigation, 100–200% scaling, fullscreen, drag resize, empty/loading/partial/error states, external keyboard layouts and IME. Try Cmd/Ctrl+A/C/V/Z in every field, switching tabs during a held key, a late result after close and a click outside a modal. Compare media playback and zoom while results arrive. No live Mac, Windows or Linux UI validation is claimed here.
