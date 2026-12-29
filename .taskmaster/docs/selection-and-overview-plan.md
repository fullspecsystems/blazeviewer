# Selecting photos, and the overview: plan (tasks #259, #260)

> Status: **selecting is built, 2026-12-23** (task #259). The overview (#260) comes next, and export of many
> (#161) is open.

## What the owner chose (2026-12-23)

- **A, in the Thumbnails panel**: a round check in the top right corner of each thumbnail, All | Selected above
  the strip, and the actions at its foot. Icon and text side by side, stacked only where that doesn't fit.
- **V** selects the photo on screen or takes it out. The small count in the window's top
  right corner shows it (since 2026-12-24 one sign for both, task #283).
- **No tray (B).** The review sheet (C) becomes the overview, not a sheet of its own.
- On a click on the large check: it could deselect, but clicking the same spot must not select again, which is
  oddly one-sided. Answer: **the check on the photo is a sign, not a button.** V, the circles and the Edit menu
  do the selecting.

## What the owner asked for (2026-12-23)

- Mark things, then act on all of them: delete, export, perhaps Quick Sort.
- A large checkmark in a circle in the corner of a selected photo.
- A variant of the Thumbnails strip that shows only what's selected.
- Later, thumbnails across the whole window, somewhat like Finder or Explorer: an overview of all files, and
  a place to search, without leaving Blaze.

## One idea of "selected"

The interface says **selected**, the word people know. Two things look different and never mix:

- **Where you are**: the blue outline. One photo.
- **What's selected**: the checkmark. Any number, on screen or not.

In the overview, a click moves the outline. Cmd-click adds or removes, Shift-click takes a range, Cmd+A takes
all, as in Finder. So there's no second kind of selection to learn there.

**Commands act on what you can see.** With one photo on screen they act on that photo, however many are
selected elsewhere. In the overview and wherever the selected ones are laid out, they act on the selection.
Nobody trashes photos they can't see.

## Keys

| Key | What |
|---|---|
| V | Select or deselect the photo on screen |
| Shift+V | The Thumbnails panel with only the selected ones, and back to all |
| Shift+Cmd+A, Ctrl+Shift+A | Deselect all |
| Shift-click on a circle | Everything from the last click to this one |
| G | Overview and back (with #260). Free today |

**Every other key acts on the photo on screen**, as before, however many are selected. That includes Cmd+Delete
and the Quick Sort keys. What acts on the selection says so: the foot of the panel, File ▸ Move Selected To and
File ▸ Move Selected to Trash (Delete Selected on a PC). They have no default key.

## Rules

- A selection lives in memory. Each folder, archive or library keeps its own until Blaze quits, so it's there
  on coming back. Nothing about it is ever saved.
- It holds photos by identity, not position. Sorting, rescanning, deleting and albums don't change what's selected.
  A file that disappears no longer counts.
- One question for a whole batch, where a question is needed. One Undo for a whole batch, where Undo is possible.
- Some may fail. Those stay selected, and the message says how many.
- In a photo library, deleting can't be undone from Blaze.

## Variants in the mockups

**Selecting.** The checkmark is the same in all three. What differs is where the selected ones live.

| | A: in the Thumbnails panel | B: a tray along the bottom | C: a review sheet |
|---|---|---|---|
| Idea | All and Selected at the top of the panel, actions at its foot | Selected photos collect in a row, with the actions beside them | Only a small count. Shift+V lays them all out, with the actions |
| For | Uses what's there. Next and Previous go through the selected ones | You always see what you have | The photo stays clear. You look at all of them before acting |
| Against | Needs the panel open, and shows three at a time | Every photo gets smaller while something is selected | One more step |

**Overview.**

| | Grid | Mosaic | List |
|---|---|---|---|
| Idea | Today's thumbnail cells, across the window | Photos in their own shape, by day | Rows with a large preview |
| For | Works at once in any folder. Names are visible | The nicest to look at | Best for names, sizes and dates. Sorting by column |
| Against | Portraits come out small | Needs each photo's size and date before it can lay them out. A photo library has them ready, a folder on a slow drive doesn't | Pictures are small |

Rowan's suggestion: Grid and List first, as two views of one overview, and Mosaic later, first for the photo
library. The owner hasn't chosen yet.

## What every variant needs

1. **The selection in the shared core.** `blaze-core` or a small module in `blaze-app-core`: toggle, range, all,
   none, count, order of selecting, following identities when the deck changes. No interface.
2. **Doing one thing to many files.** Trash and Quick Sort work on one photo today. Off the main thread, in order,
   with progress, one Undo entry for the batch, and a list of what failed. Export joins later (#161).
3. **What kind of place is open**, asked in one spot: folder, archive, PDF, disc, photo library. Menus, keys and
   words follow from it. See "One Blaze, two kinds of places" in `photos-library-plan.md`.
4. **More tiles than the strip needs.** The overview shows 20 to 100 at a time and scrolls fast. The tile store,
   its budget and its planning were made for a strip, so measure first.

## How it's built

- `selection.rs`: which photos, by identity (`item_id`), and where they are in the deck now. `arrive` and `grow`
  follow the deck. Only a selection that isn't empty costs anything there.
- The strip counts **cells**. In the Selected view a cell isn't the photo with that number: `AppCore::strip_len`,
  `strip_item`, `strip_current`, `strip_scroll` and `strip_in_view` translate, and `ThumbDemand::list` does it for
  the tiles. Everything else about a cell is asked for by photo.
- Next, Previous, Random and the slideshow go through the selected ones **only while the panel shows that view**.
  Otherwise photos would be skipped for no visible reason.
- `batch.rs`: one command for many files. They go through the Quick Sort worker one by one, leave the deck at once,
  and the ones that stay come back selected. One message, one Undo. No Undo while a command is still at work.
- A file that can't go to the Trash (a network drive) leads to one question about all of them, about the files as
  they were then. An edited one is left out. It never comes up over another dialog or after leaving the folder.
- A batch trashes a Live Photo's movie along, like a single Delete.
- `UndoStack` (`undo.rs`): a command reserves its place when it's given and fills it when it's done, so Undo goes
  by when commands were given, however long a slow drive takes.
- What a command took away is out of the selection, and only its undo selects it again. A new file with the same
  name isn't selected.

## What the owner decided for 0.12 (2026-12-28)

1. **Browsing never changes what's in the viewer.** Going from folder to folder must not reload it, also when nothing is playing:
   "it'd be insane to reload the viewer multiple times while we work towards digging deeply into a tree and know we aren't at our
   destination yet." Only opening a file does. So Browse has a folder of its own.
2. **Arrow keys do the most useful thing in their context.** In Browse they move the active file or folder, "somewhat like what
   Finder does".
3. **The first round is groundwork.** No significant visual changes yet. It's for "an actually competent, powerful file browser
   and search UI", and later for panels that can be moved, rearranged and shown all at once.

The groundwork, in this order. The first four are Browse's, the last two are #351's and can go on at the same time.

| | Today | Needed |
|---|---|---|
| Browse's own folder | One deck. Opening another folder replaces it and stops what plays | Its own listing, folders included, read off the app's thread |
| Thumbnails and facts for many rows | One strip, in the deck's order. No sizes or dates | Rows in any order, beside the strip, within one budget. Size and date for the rows in view |
| Who gets the keys | One monitor, nearly everything goes to the photo | Browse, a text field and the viewer each say what a key means there |
| The picture in part of the window | It has the whole window. The renderer knows an inset at the top only | A divider that can be dragged without a new decode for every step |
| Several tools at once | One open tab decides what's shown, computed and copied | Each tool knows whether it's visible, what it's about and what it may compute |
| Updates for what changed | The inspector's snapshot is built on every tick, to be compared | A version for each tool |

## Browse: the open folder, filtered (first slice, 2026-12-28)

The owner's order after the first Mac trial: filter the open folder by name, as a grid or a list, with the viewer as the
preview. Before separate panels (#351) and movable tabs (#352). In the lab a filter changed the photo on screen. Here it
never does.

**Four things, kept apart.**

| What | Whose | Changed by |
|---|---|---|
| What's on screen or playing | the viewer's (`playlist`, `displayed_item`, `video`) | `browse_open` only |
| The focus, where the arrow keys are | `Browse::focus`, by identity | the arrow keys, a click, and the filter when the file isn't listed any more |
| The rows: which files, in which order | `Browse::rows`, numbers of the deck they were made from | the filter, the order, the folder itself |
| What's checked | `Selection`, by identity, unchanged | `browse_check`, `browse_check_all`, and what there was before |

**The interface** (`app_core_impl/browse.rs`). Grid and list are a word in the view (`Layout`). Both draw the same rows.

| Call | What it does |
|---|---|
| `show_browse(on)` | Opens it or puts it away. Filter, order, focus and scroll position are there on coming back, until another folder, archive or album is opened. |
| `browse_set_filter(text)` | Every word has to be in the file's own name. Capitals and accents don't count, however a drive stores them. |
| `browse_set_sort`, `browse_set_layout` | As in the folder or by name, either way round. Size and date would ask the disk about each file (#243). |
| `browse_view()` | A version, the counts, the focus and the top row, whether an answer is due, and how many checked files the filter hides. |
| `browse_row(row)` | Name, folder (two files can share a name), checked, on screen. |
| `browse_focus`, `browse_move_focus`, `browse_scrolled` | Where someone is. Nothing opens. |
| `browse_open(at)`, `browse_open_focus()` | A click on a row, and Return. The viewer goes there, and Next goes on in the order of the folder. |
| `browse_check(at, shift)`, `browse_check_all(version)` | Shift takes the rows between as they're shown. All means those listed now. Nothing joins later. |

- **A row is named by `At`**: a version and a row number, as it was drawn. The core finds out which file that was and where
  it is now. A late click means the file that was drawn, or nothing.
- **A thread of its own** makes the rows, for as long as Browse is open. An answer to an earlier question is thrown away. While
  one is due, the old rows stay, and Return and Select All wait for the rows that belong to the filter.
- **Select All with a filter** means the files listed, from the menu as well. Before, it would have taken the hidden ones along.
- **Closed, it does nothing**: no thread, no wake, and no deck held on to (an archive can be gigabytes).
- **To go back to before**: no host calls it yet. Without `show_browse(true)` a tick costs one comparison.

**Measured** on an M5 Ultra, release build, made-up names, no window (`examples/browse_bench.rs`). Rows after a letter
(p50, p99) and what that costs the app's own thread (p99):

| Files | Rows after | Own thread | First opened | Opened again |
|---|---|---|---|---|
| 1,000 | 0.03 ms, 0.04 ms | 0.004 ms | 0.3 ms | 0.002 ms |
| 10,000 | 0.16 ms, 0.23 ms | 0.008 ms | 0.5 ms | 0.004 ms |
| 100,000 | 1.6 ms, 2.2 ms | 0.02 ms | 4.3 ms | 0.03 ms |

While another build keeps the Mac busy, the own thread takes up to 2 ms at 100,000 files (p99). A host sees the rows at its next tick, so within a frame. With Browse closed, a tick (1.5 µs), a step, a held key and a
resize cost the same as at `3d9fea88`, and nothing asks to be woken. `nav_bench` with 120 synthetic photos of 12 megapixels
and a renderer that only counts: 66 photos a second, held, before and after.

**Not measured**: a real window, the time to the photo on the display, and memory in the app. That needs a host that shows it.

**What the interface will need next.**

1. Thumbnails for the rows. `ThumbDemand` takes one list in rising order, for the strip. Browse has any order, and both can be
   open. One budget for both, visible rows first, and the strip keeps its place.
2. A decision: what a command for the checked files says while a filter hides some of them. Suggested: the button names the
   whole number ("Move 5 to Trash"), with "3 not listed" beside it and one click to see all five.

## Handoff

- 2026-12-28 (Rowan), Browse's first slice on branch `browse-filter`, parent `3d9fea88`. Shared core only. 22 tests, one of
  them random against a simple model (`BLAZE_BROWSE_RUNS=3000` passes). The scenario with the playing film failed first, with
  the lab's behaviour: the film was closed at the first letter. All Rust sets pass on the Mac, and `blaze-app` with its
  tests on Linux arm64. Not run on Windows. No interface, no bridge, nothing seen on a screen yet. The
  Mac's and winit's `AppCore` both have the new field.

- 2026-12-23 (Rowan), selecting on all three systems. Checked on the test Mac with real clicks: circles,
  Shift+V, Move to, Trash and Undo of both, the check beside Details, a low window, a narrow panel, light mode.
  Shared code and the winit shell pass on Linux arm64, the strip there with real pointer events.
  Codex reviewed it twice: all fixed but one. Left as it is: Quick Sort takes a movie of the same
  name along even if it isn't the photo's own, as it always has for one photo.
  Random commands on real files never lost one (`nothing_random_loses_a_file`, `BLAZE_BATCH_RUNS=600`).
- 2026-12-23 (Ember), Windows x64 on Gremlin: release build of 70d52f73 with codecs, a disposable profile,
  throwaway copies on C: (has a Recycle Bin) and D: (deletes at once). The PC had no display connected, so clicks
  were posted to the test window (move, press and release queued together), Shift and Ctrl were held in its
  thread's key state only, and results were read from the title, menu states, files and Recycle Bin.
  - Strip: a circle selects without moving to its photo. Shift-click takes everything from the last click. A click
    beside a circle moves to the photo and leaves the selection alone. All | Selected switches the view. The strip
    stays still while selecting: each circle is drawn in the same place before and after a circle click and V,
    with the strip at its top and scrolled.
  - Move Selected To a move slot and a copy slot, then Undo: all back, in their old order, still selected. Undoing
    the copy sends the copies to the Recycle Bin. Delete Selected asks nothing and goes to the Recycle Bin. Undo
    restores all, in order, still selected. The foot's Deselect, Delete and Move to… list work too.
  - A Live Photo pair (JPG and its MOV): the movie goes along, and comes back with Undo.
  - D: (no Recycle Bin): one question for all of them. Esc keeps them and their selection. Enter (Delete has
    focus) deletes only those, the pair's movie included. Undo stays disabled.
  - A playing video (display held awake), selected with three photos and the Live pair: all go, playback stops,
    and Undo brings them all back, selected.
  - Menus: Edit ▸ Select/Deselect (the label follows the photo), Show Selected (checked), Deselect All. File ▸
    Move Selected To, Delete Selected. Right-click ▸ Select/Deselect. Keys V, Shift+V, Ctrl+Shift+A.
  - Look, headless (`--settings-shot --tab=selection`, `PB_SHOT_PPP`/`PANE`/`H`) on the RTX 5090: 100%, 125%
    and 150%, light and dark, a 220 pt pane, a 600 px high window (the foot is one line), the empty Selected view.
    All fine.
  - Not checked: a real mouse, and the live window's look at 125% and 150% (no display; for the owner at the
    desk, with the Copy question). A HEIC Live Photo (JPG only). One of about ten runs lost its first circle
    click; eight more runs of the same steps didn't repeat it.
- Not built: exporting many (#161). The mockup had a button for it. The overview (#260).
- The mockups are private to the owner. Their link is in the owner's chat, not here.
- 2026-12-23, after the owner tried it (Rowan): the check has the accent colour instead of Blaze's orange. The empty
  circle is thinner and only there under the pointer, like Photos' heart. Once something is selected, the others show
  faintly. The foot says "4 photos selected", "4 videos selected" or "4 items selected", shorter where it's narrow.
  Windows and Linux have the same, not looked at on a real screen yet.
  All | Selected is as tall as the controls in Settings now (24 points). It filled its whole row before.
