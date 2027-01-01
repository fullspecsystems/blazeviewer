# Browse: a file browser beside the viewer

Task #260, for 0.12.0. This is where Blaze gets from "a folder is what the viewer has open" to a file browser that people can
look around in. Search (#352's neighbour, and later Blaze Search) can use the same rows.

## What the owner decided

1. **Browsing never changes what's in the viewer** (2026-12-28). Going from folder to folder must not reload it, also when nothing
   is playing: "it'd be insane to reload the viewer multiple times while we work towards digging deeply into a tree and know we
   aren't at our destination yet."
2. **Arrow keys do the most useful thing in their context.** In Browse they move the active file or folder, "somewhat like what
   Finder does".
3. **The first round is groundwork**, without significant visual changes, for "an actually competent, powerful file browser and
   search UI", and later for panels that can be moved, rearranged and shown all at once.
4. **Today's Folders panel stays as it is for now.** A click there loads the folder into the viewer, because that's the only way to
   change what's viewed. Only the file browser separates looking from viewing.
5. **The interface is worked out with the owner before it's built.** They don't want something that doesn't follow the
   conventions of each system.

## What there is (2026-12-28, shared core, no host shows it yet)

| Part | Where | What it does |
|---|---|---|
| Rows | `browse.rs`, `app_core_impl/browse.rs` | Folders first, then files, filtered by name, in an order, made by a thread of its own |
| A folder of its own | `browse_folder.rs` | Reads a folder for Browse alone, on one of the tree's threads. Into, up, back, forward, refresh |
| Tiles | `browse_tiles.rs` | For the rows in view and as many again on either side. Shares the strip's memory |
| Sizes and dates | `folder_list.rs` | Listed together with the names. Sorting by size and by date, folders on top |
| Keys | `browse_keys.rs` | What a key or a command means while Browse has the keys |
| The picture's area | `blaze_render::Insets` | A pane at any edge, for Windows and Linux, where the window is one surface |

**Five things are kept apart**, because mixing them up is how a click hits the wrong file: what the viewer shows, the place Browse
is in, the rows, the focus, and what's checked. Each file is found by its identity, never by its number.

**The calls for a host**

| Call | What it does |
|---|---|
| `show_browse(on)` | Opens it or puts it away. Folder, filter, order, focus and scroll position are there on coming back |
| `browse_view()` | Everything but the rows: version, counts, folder, focus, whether it's reading, trouble in words, whether Up, Back and Forward go anywhere, whether it has the keys |
| `browse_row(row)`, `browse_facts(row)`, `browse_tile(row)` | Name, folder or file, checked, on screen; size and date; a small picture |
| `browse_in_view(first, last, pixels)` | Which rows are drawn, and how large a tile is. Only those get pictures and facts. `browse_tiles_version()` says when to draw again |
| `browse_open(at)` | **A file: into the viewer. A folder: look into it**, which the viewer doesn't notice |
| `browse_view_folder(at)` | **View a folder in Blaze**: the row's, or the one Browse is in. Ends what's playing, like Open Folder |
| `browse_to`, `browse_up`, `browse_back`, `browse_forward`, `browse_refresh` | Around the disk |
| `browse_all_open()` | Lists everything the viewer has open as a whole, subfolders included, so that a filter goes through all of it |
| `browse_focus`, `browse_move_focus`, `browse_scrolled` | Where somebody is |
| `browse_check(at, shift)`, `browse_check_all(version)` | A file is checked wherever it's seen. It's still checked when the viewer comes to its folder |
| `browse_take_keys(on)`, `browse_set_columns(n)` | A click in Browse gives it the keys, a click anywhere else takes them |

**Rules that hold for every host**

- As long as nobody has gone anywhere in Browse, it's where the viewer is and goes along with it. After that it stays where somebody
  put it, until the two meet again.
- While Browse has the keys, only commands on a list get through to the viewer, by key and from the menu bar: those that change
  neither the photo nor which one it is. Whoever is at a row and presses Delete doesn't mean the photo beside it. A command that's
  added later isn't on that list until somebody has thought about it.
- The strip and Browse together never use more memory for tiles than the strip did alone (256 MB).
- Nothing about it is written to disk: no history, no index, no thumbnails. A test compares the whole tree before and after.
- Closed, it costs nothing. With everything in view there, nobody is woken.

**Measured** on an M5 Ultra, release build, no window (`examples/browse_bench.rs`, with a real folder behind it for the first table).

| Files in the folder | Rows after, first time | Again | App's own thread, longest |
|---|---|---|---|
| 5,000 | 35 ms | 13 ms | 0.05 ms |
| 100,000 | 0.23 s | 0.23 s | 0.07 ms |

When the viewer goes on to another photo, marking its row and taking the selection along costs 0.2 ms at 100,000 files.

That's with the sizes and dates of all files (`folder_list.rs`), which cost 70 ms of it at 100,000. macOS and Windows say them together with
the names. One after another, a share takes a trip for each: 1,500 files on one, never listed before, took 15.7 s that way, 2.0 s in
one go, and 2.1 s for the names alone. On exFAT, FAT32, HFS+, APFS and SMB the listing says what each file says about itself. Linux has nothing like
it, so there the rows in view are asked about, and all of them only for an order that needs it.

| Files listed | Rows after a letter (p50, p99) | Own thread (p99) |
|---|---|---|
| 1,000 | 0.03 ms, 0.04 ms | 0.004 ms |
| 10,000 | 0.16 ms, 0.23 ms | 0.008 ms |
| 100,000 | 1.6 ms, 2.2 ms | 0.014 ms |

A folder of 2,000 files on an SMB share over the local network: rows after 1.2 s right after the files were made, 0.2 s the next time,
and 2 to 15 ms once macOS knows the folder. Sizes and dates of 40 rows took 160 ms at first. `scripts/fs-trace` counted 164 questions
to that folder, and none came from the app's own thread.

Not measured: a real window, and the time to the photo on the display.

## What the systems do, for the conversation about the interface

| | Finder | Explorer | What it says for Blaze |
|---|---|---|---|
| Click a file or folder in the list | Selects it | Selects it | Selecting must be free of consequences |
| Double-click a folder in the list | Goes into it, in the same window | Goes into it, in the same window | It can't also mean "load this into the viewer". In the tree, where one click already lists the folder, it can |
| Click a folder in the sidebar or tree | Shows it on the right | Shows it on the right | That's the Folders panel, and it's why a click there feels right today |
| Return | Renames | Opens | Not the same on both. Blaze's own Return is Next |
| Open | ⌘↓ | Enter, Alt+Down has another meaning in fields | |
| Up, Back, Forward | ⌘↑, ⌘[, ⌘] | Alt+Up, Alt+Left, Alt+Right | Built that way |
| Look without opening | Space, or the preview pane | The preview pane | The viewer beside it is Blaze's preview pane, and far better than theirs. So Space is free to stay what it is |
| Type a letter | Jumps to a name | Jumps to a name | Blaze's single letters are commands. The filter field takes letters instead |

**What the owner chose** (2026-12-28, after trying a mockup of it)

1. A click on a **file** shows it in the viewer at once. While a film or a song plays, a click only selects, so nothing ends by accident.
   Return or a double-click opens the file.
2. A click in the **folder tree** lists the folder in Browse. The viewer keeps what it has.
3. Browse sits **beside the picture**.
4. **Space does what it does in the viewer**, not what it does in Finder: it pauses what's playing, and otherwise goes to the next photo.
   The focus goes along if it was on the photo on screen.
5. Folders and Thumbnails stay as panels of their own. Folders may become less prominent.
6. The button is called **Browse**.
7. There has to be **a very easy way to load a whole folder** into the viewer, "probably" with everything below it.
   `browse_view_folder` does that, and goes by "Open new folders recursively", which is on from the start.

8. **⌘Z still brings back a deleted file after another folder was opened**, as in Finder (2026-12-29).
9. **Finder is the yardstick on the Mac** (2026-12-29): the look and feel should be "really parallel with Finder so it feels familiar to Mac users
   and doesn't feel like some alien thing inside Blaze Viewer". On Windows the same goes for Explorer, by the owner's fifth point above.
10. Later, once the core is very solid: **a slider for the size of the thumbnails**, in the list and in the grid. The list shows file sizes when
    it's wide enough (built: from 230 points on, and the date from 400).

11. **"View Folder"**, not "View This Folder".
12. **Kind is a column for whoever wants it**, off at first ("completely superfluous", the owner): a right-click on the headers picks the columns, as in
    Finder. It's good for sorting.
13. **A filter by type of media** (photos, videos, audio, documents), extensible, maybe as a pop-up menu. Built: `media.rs` has the types,
    and the menu lists those that the folder has. It stays from folder to folder, and the button says so in colour. *Not confirmed: the button's
    look, and that it stays.*
14. **⌘F opens Browse with the cursor in the filter** (the owner's idea). With a transcript open it's the transcript's, unless somebody is at work in
    Browse. A search will come to the same field.
15. **The sidebar has Finder's Favorites and the drives, and folders pinned in Blaze.** Pins are only in Blaze and only when somebody pins, so they
    fit the privacy rule (ADR-026). Built. Favorites come from `LSSharedFileList`, deprecated without a replacement, so there's a fallback.

16. **→ opens a folder in the list without going into it, ← closes it**, as in Finder, if it can be done. In the list only, with a triangle before each
    folder. It's a step of its own: rows get a depth, and sorting, the filter, checks and following the viewer have to go by it. **It has to work
    in archives, albums and discs too** (the owner), so it's built on `Listing` and not on folders on disk.
17. The bar's buttons are **the system's own** (glass, one capsule for back and forward), not drawn by hand.

**Suggested, not confirmed yet**

- **Together until somebody walks off** (the owner asked on 2026-12-29 whether the browser should go along with the viewer). The mark at the photo
  on screen always moves. The selected row goes along if it was on that photo, whatever moved the viewer, and otherwise stays. The folder
  that's listed doesn't change while somebody goes through photos: after "View Folder" the first photo from a folder below would take them out
  of the one they're in. When the photo on screen isn't among the rows, "Show Current Photo" leads to it, and Back leads back.

- For point 7: a double-click in the tree, dragging a folder from Browse onto the picture, and a "View Folder" button. In the list a
  double-click goes into the folder, as in Finder and Explorer. A second click on the active folder does nothing, since that happens by
  accident too easily and would end a film.
- **⌘B on the Mac and Ctrl+B elsewhere** shows and hides Browse. The owner asked for a modifier: a plain letter does nothing while somebody
  types in the filter. No command has it, and Capture One uses it for its browser. (Final Cut Pro has ⌃⌘1, and Aperture's V went
  through browser, both and viewer.) Opened that way, Browse has the keys. Tab hides it with the other panels.

**Still open**

- Commands for a row (delete, rename, copy, move) aren't built. Until then they say so and do nothing.

## The Mac pane (2026-12-29, behind a switch that's off)

`BLAZE_BROWSE=1` in the environment or `BlazeBrowse` = true in the Info.plist turns it on. Without that nothing about the window or the menus
is different: `ContentView` builds the photo as before, and there's no Browse item.

- **Beside the photo**: `BrowsePane` and the canvas share an `HStack`. The photo's view is really narrower, so its panels, messages, subtitles and
  the waveform go by the room it has, and none of them had to change. That's why the Mac doesn't use the insets for this.
- **AppKit tables** for the list and the tree (`BrowseTable.swift`), and one more for the grid with a line of pictures in each row
  (`BrowseGrid.swift`). They make only what's in sight, columns sort and resize, and rows are dragged as file URLs, which the photo
  takes like a drop from Finder.
- **The tables never have the keyboard.** Keys go through the app's one monitor to the core as before. The tables draw the row the core is at,
  in the accent colour while Browse has the keys, else in grey. Only the filter is a real text field. ⌘F goes there, ↓, Tab and Return lead into the
  list, and Esc clears it first and leaves it second.
- **The tree is the core's** (`app_core_impl/browse_tree.rs`), a second one of the kind in the Folders panel, with Browse's folder as the current one.
- **With nothing open**, Browse starts in the folder where the Open dialog would, and goes along with what's opened next.
- `BrowseTests` runs all of it against a real folder without a window on screen. `BLAZE_BROWSE_SHOTS=<folder>` makes it write pictures of the
  pane, light and dark.

## Next

1. The owner tries the Mac pane. Then a toolbar button for it, its key as a command that can be changed in Settings, and Windows and Linux.
2. Commands for the rows and for what's checked in a folder the viewer isn't in: delete, move, copy, new folder, rename. Undo is ready for
   them (below). What's left: [`batch`](../../crates/blaze-app-core/src/batch.rs) goes by places in the viewer's deck and has to take
   files that have none. A place is already an `Option` on the way back (`UndoAction`, `SortWork::Undo` and `Restore`).
3. Archives, albums and discs folder by folder. Now they're listed as a whole.
4. On Windows and Linux: subtitles and messages are placed by the whole window, and have to go by the picture's area.
5. On Windows: the drives above `C:\`, and a film's tile through the poster selection (#114).

## Selecting several files, and the file commands (#361, #360): a proposal

The owner, 2026-12-29: "currently we have no way to select multiple files like in actual finder", and file commands come before archives that open like
folders. **Decided on the same day** (through Giz): blue rows and checks are two things, commands and drags are about the
blue rows only, Select Checked Files turns checks into blue rows, Return stays Open, and Command-Return is View while Browse has the keys. Rename gets a
key of its own, not chosen yet. The rest is a proposal.

**Two things that look alike.** Finder's selection is for the moment: a click somewhere else ends it. Blaze's checkmarks (V, the Thumbnails panel) stay,
over many folders, until somebody takes them away. If one were made of the other, either a plain click in Browse would throw away checks from an hour's
work, or Command-Delete would be about files that aren't the blue ones.

1. **Blue rows are the selection, as in Finder.** Command-click adds or takes away, Shift-click and Shift with the arrows go from the anchor, Command-A
   takes all that's listed, a box can be drawn in the grid and from an empty place in the list. A plain click selects one file and shows it. The others
   change nothing in the viewer. Another folder, a filter or an order starts anew, except that what's still listed stays selected.
2. **Every command in Browse is about the blue rows**, one or many: Command-Delete, Rename, Move, Copy, dragging out, View. The menu says how many.
   Never about checked files that aren't blue: some can be in other folders, where nobody sees them.
3. **Checkmarks stay what they are**, and are shown in Browse. V puts one on all blue rows, or takes them away. "Select Checked Files" makes them blue.
4. **Decided**: Command-Delete with more than one file asks first and says how many. (Said about checked files, before there were blue rows.)
5. **A collection**: the button says what it opens: the selected folder, "View 12 Files", or the listed folder when nothing is selected. (The owner had
   clicked a folder and expected View Folder to open that one.) Command-Return does the same while Browse has the keys (Ctrl elsewhere). With the
   photo active it's Export's, as before. The Export menu item has it, too, and mustn't catch it first, and the filter field needs an answer to it. Return stays Open, and Rename gets a menu item and a key of its own. Dragging the rows onto the photo does the same as the button. The viewer has a deck of
   picked files already (`Source::Explicit`). New: a name for it ("12 Selected Files") and the way back to the folder. Blaze Search can hand over its
   results in the same way, with a name of its own.
6. **Folders among the selected**: for View, what's in them comes along if "Open new folders recursively" is on. Commands for files leave them out at
   first, and say so.

**The commands, in this order**, each with Undo, random days against the disk, and a look on every system before the next one: Move to Trash, Rename,
New Folder, Move and Copy to a folder (by dragging within Browse, and Copy and Paste as in Finder), then the same for whole folders. All go through
`batch`, which learns to take files that have no place in the viewer's deck.

## Handoff

- **2026-12-31, the evening's round (Rowan, with Fabio, Armin, Ember and Dowd):**
  - **Behind a question the viewer waits, on all systems.** Command-Delete on the Mac and the toolbar's Trash button elsewhere still took photos while the question before a permanent
    delete named another one. Mac: `MenuBar.isHeldBack`, gray while a menu is open. Windows: the viewer's window is switched off (`waits.rs`), and on again before the question's window
    goes. Linux: it passes over clicks. Settings, About, Loading and the rename window ask nothing. **Owed (Ember):** a screen reader's own press on the toolbar's stand-ins and on
    the panels drawn with egui still gets through on Windows.
  - **Space** answers a delete question only for somebody who has gone through the buttons by key (the owner agreed). Filled buttons show a ring then.
  - **Settings and AccessKit:** a control that keeps its egui id and gets another parent ends the program. `card_row` puts its title into its control's id, and
    `blaze_ui::access::Parents` sends a fresh tree whenever something has moved. It needs no screen reader, only a program that listens.
  - **Films in the grid on Windows** (`FILMS_AT_ONCE`): Ember measured six 4K films in 3.2 s and no dropped frame in a playing one, with Browse in a folder that isn't viewed. Not tried: a
    disk that nobody has read from yet.
  - **A replaced archive** opens anew by View Folder and by Refresh, also from the viewer. **A broken-off disc image** lists what's missing, if the disc says it was longer.
  - Tried on: macOS 15 (test Mac), macOS 27 (the owner), Windows ARM64 and x64, Linux in the container.

- **2026-12-31, the Mac's edge and the toolbar (Rowan; the owner took it after two trial pictures):** toolbar buttons keep their distance from the window's right edge, so
  in windows of less than about 1,180 points the usual width (501) ended in the middle of the toolbar's arrows. As long as nobody has dragged the edge, Browse now ends in the
  gap after its own button (`ToolbarController.gapAfterBrowse`, measured, `BrowsePane.widths(endsBy:)`), down to a list of 230 points. A drag catches in the gap within
  8 points, and a dragged width stays (`BrowseListWidth`). For the room that needs, the grid/list switch went from the filter's line to the slider's. Its button never moves,
  open or closed: the owner found that jarring. After 0.12, perhaps: buttons that give way to the edge, as with NSTrackingSeparatorToolbarItem. Windows keeps its switch at the top.
  **Measured by Fabio** (0ea49956, macOS 15, where the gap is 659.5 points from the right edge and not 632 as on macOS 27): the edge is under the pointer at every step of a drag,
  except for the catch (8 points in, still for 17, 8 out), and nothing jumps in windows from 1,400 to 900 points. **Known and left:** in a band of 50 points of window width
  (1,163 to 1,212 there) the edge crosses Browse's own button, as the button has to pass it somewhere, and under 1,050 the list keeps 230 points and the edge is among the
  arrows again. A drag that begins in the gap doesn't catch, and a toolbar without Browse's button, or with it at the end, has no gap.
  **Later that day, from the owner trying it on a laptop with Giz** (decided: "I'd keep it this way"): a dragged edge gives way as well when the window gets narrower, and
  comes back to its width, unless it was dragged past the gap (`BrowseModel.listIsPast`, kept). Nothing catches while the toolbar is hidden. Resizing the window showed a black
  strip beside the edge: the canvas lies above Browse, and a frame from before the window got narrower reached over it. Beside Browse the canvas is clipped now, and while a
  border of the window is dragged, the old frame is held in the middle (`MetalCanvas.place`). An archive's card dimmed after each resize, as it asked for a frame of today's
  `epoch`. It asks for one of today's content now (`content_epoch`), on all systems.

- **2026-12-31 · Rowan · Checked is a pinned row (the owner).** Above the scrolling part of the sidebar, below Viewing, only while something is checked. Count and x are always visible, and
  the x asks nothing: it says what it did, and Undo brings the checks and the row back. While the checked files are listed and the last one goes, the list stays, empty, so that Undo brings
  them back in place. Built on the Mac (`BrowsePinnedRows`), which also moved out of `BrowseSideRow`. Ember built the same for Windows and Linux (`3fe62d47`), tried on both.
- **2026-12-31 · Rowan · Which file a command is about, after a third review of the file commands.**
  - **What arrived:** `copy_whole` keeps the file it has written open until it has its name, and returns the stamp of what's there only if that's the very one by its number, or has
    the same bytes. A move to another drive removes the original only then, and Undo only touches what was proven that way. Folders do the same with all numbers in them.
    On FAT32, exFAT, HFS+ and APFS images on the Mac the numbers always do it (`a_card_says_which_file_it_is`, by hand). **Owed:** the same on exFAT and FAT32 in Windows.
  - **What somebody saw:** `Facts::number` in a listing is the drive's number of each row, and `Asked` leaves alone what's another one by the time a thread looks. **Owed:** Windows
    (Ember, `FileIdBothDirectoryInfo`). Linux only says it with the sizes and dates, so before those are read a
    file that's replaced within the first look goes to the Trash there, and Undo brings it back.
  - A folder that can't be listed is an unknown for the photo library check, so its parent stays as it is.
  - **The owner's decision:** with All Files on, a command takes exactly what's selected. The rule behind it: **nothing goes along that has a row of its own**
    (`sees_all_files`). So whoever teaches Blaze to show a new type has to look at the lists of companions: a type with a row isn't one any more.
- **2026-12-31 · Rowan · Late evening: dialogs of the system, and displays that change (found by the owner and Armin).**
  - **Behind Open, Export and the choice of a folder** (`system_dialog.rs`, `save_dialog.rs`): on Windows the window says it's drawn while such a dialog is up, because winit asked for the same drawing
    for ever. The dialog has an owner, and the viewer waits (`Waits`), also behind one that Settings opens. On Linux, what was clicked or typed meanwhile is thrown away (`behind`). Before, a click on
    Trash took effect once the dialog was closed. Tried on ARM64 with real clicks, and on Linux. 0.11.2 has the drawing fault, too.
  - **Full screen after a change of the displays:** on the Mac `fillScreenWhenSettled`, on Windows `screens.rs`. Tried with other resolutions in the macOS 27 test Mac, and with other scales on ARM64.
    **Owed:** a real monitor plugged in and pulled out on the Mac (the owner), and another resolution on Windows with a real monitor.
  - **Dragging Browse's edge on to the left takes the sidebar away** (the owner, #439, Mac): `BrowsePane.pulled`. Where there's no room for the sidebar and the narrowest list, the sidebar goes, at the
    same point as in a window that gets narrower, and the edge stays with the pointer all the way. **The setting stays on** (the owner): with room for it again the sidebar is back, in the same drag, in
    another one, or after a restart. Only View > Hide Sidebar turns it off, and then no drag brings it back. There's no flag for it: a list narrower than `leastList` in `BrowseModel.listWidth` means the
    sidebar is put away, and that may be below zero. The menu goes by what's to be seen: Show Sidebar on a strip makes the pane just wide enough, and in a window too narrow for one it's gray. What a
    narrow window has taken, the window gives back. Windows and Linux never touched the setting.
  - **What lies on the photo or under its thumbnails means the photo or the checked files, wherever the keys are** (the owner found that the X in the corner did nothing and its circle checked the blue rows):
    `CoreModel.panelAction` on the Mac, as `DispatchAction` on Windows and Linux. The toolbar, the menus and the keys go by where somebody is (`browse_command`). A test keeps the panels from `menuAction`.
  - **Files dragged to Finder are moved on the same drive and copied to another one** (the owner, Mac): `BrowseDrop.offers` is the same for other programs as within Browse. They decide, as with Finder's own
    files, and Finder's Undo brings back what it moved. Only copies were offered before, and a copy left
    behind without anybody noticing is worse than a move that Undo takes back, for privacy, too (the owner). The keys are the system's own: whoever takes the files goes by them. A folder dragged out of the sidebar is still copied.
    **Windows does the same since 2027-01-01** (#441, `browse_native/drag.rs`; Armin, in the ARM64 VM with real drags). Blaze offers Move and never deletes an original itself. Two older faults went with it.
    Blaze stood still until Explorer had copied the last file, as the shell's data object takes `SetAsyncMode(true)` and goes on saying no: a small object around it (`WorksOn`) says yes. And the picture of what's
    dragged was far from the pointer, as the list placed it as if the drag had begun in its corner: Blaze takes the picture itself now, with "Move to Trip" below it. Closing Blaze halfway doesn't stop Explorer, and
    nothing was lost when files were renamed or deleted in Blaze meanwhile. Owed: x64 (Ember), a real second drive or USB stick, Directory Opus.
  - **The cards have real pictures** (the owner, Mac): macOS's own icon for a Photos library, and its PDF page with a padlock for a locked PDF (`CardArt`, asked for when it's drawn, so none of Apple's artwork
    is in the repository). The same padlock lies on the folder of an archive with something encrypted, on every system (`Contents::is_locked`); RAR and 7z with their names in the open are #440. The owner
    supplied the padlock (`assets/padlock.webp`, made with Gemini, 2026-12-31). Windows and Linux have had a page under it since 2027-01-01, too (`assets/pdf-page.webp`, `failure_card`).
  - **The list's headings have no line at the outer ends** (the owner, Mac): `BrowseHeader` leaves out the two that AppKit draws before the sorted first column and after the last one beside a scroll bar
    that takes room, with a mask on its layer. A header view with a `draw` of its own gets AppKit's older look, and covers in the table's colour came out lighter in a real window, where the headings
    are blended with what's behind them. Drawn off screen those covers looked right.
  - **Screen readers on Windows** press nothing behind a question (`viewer_waits`, `waits::any_open`). **Windows 10:** Browse's icons come from Segoe MDL2 Assets there. Nobody has tried a real Windows 10 yet.
  - **The title that blinked while something was dragged** (the owner's recording, on a laptop): macOS lays the toolbar out without the title for a frame, Browse's button stands far from the next one then,
    and `gapAfterBrowse` took that for no gap. So Browse jumped to its usual width and back, and that kept the title going and coming. `ToolbarController.gap(afterTitle:)` says "unknown" for such a
    frame now, and the owner sees neither any more (73088a41). It never happened in the test Mac, not with the same sizes, folders and scroll bars either.
    The owner reported it once more for 6a270937, perhaps from an older build. With a logger in 22ae2258 on the same laptop the title never went. **Who hid it was never found.** What's known: the
    toolbar in the recording is exactly the one that `titleVisibility = .hidden` gives (an empty title leaves the buttons where they are), and SwiftUI sets that property with each of its updates,
    here always to `.visible`. Should it come back, hook `setTitleVisibility:` first.
- **2026-12-30 · Rowan · #412, the shared part and the Mac.** The command for the whole Trash is gone, with its script, alert, bridge call and its clean-up of Undo.
  - `trashed.rs` has the list (in memory only), its words and what a look finds. `app_core_impl/trashed.rs` has the command: a thread looks at all of them, then comes the
    question about exactly those, and after Yes the file queue takes one after the other. Esc stops between two. `delete.rs` has the four functions that a system fills in
    (`from_trash` for the Mac, `elsewhere` for the others) and `deletes_from_trash()`.
  - **Which one it is:** the disk's number of the file in its folder, just before it went, has to be that of the entry in the Trash. Of a folder, everything in it is noted too. An
    entry whose disk time of last change (`ctime`) is another one counts as changed, so taken out and put back in is somebody else's doing.
  - **Between looking and deleting:** the entry first gets a name that nobody else knows, is looked at again under that name, and then goes, or gets its old name back.
  - **Not on the list:** what Undo of a copy tidies up, the first one of a folder that went to another drive, links, drives without file numbers, Photos library changes.
  - Undo loses only the entries that are gone. A command for many says how many are left.
  - **The real Trash, tried on the test Mac (macOS 27.3, 407962dc):** macOS moves an entry's `ctime` within seconds, so going by that left nearly everything alone. It goes by
    the time it came into the folder now (`ATTR_CMN_ADDEDTIME`): attributes and a new name in place don't touch that, and taking it out does. Blaze may rename and delete there
    without any permission. Three went, and a file from another program and two from an earlier start stayed. A drive that keeps no such time never gets on the list.
  - **The question has a list** (the owner, 2026-12-30: with Blaze open for days, somebody can have forgotten what went first): name, folder, size and when, the oldest at the
    top, from `Trashed::lines`. A single item is named in the question and has no list. `TrashedList.swift` on the Mac. **Owed:** the same on Windows (Ember).
  - Undo on the Mac checks the number, too, and doesn't bring back a stranger of the same name (Fabio's find).
  - Tests with a pretend Trash: `trashed_tests.rs`. **Owed:** Fabio's round on the test Mac (folders, Live Photos, twins, exFAT and Mac OS Extended images); Windows by handle
    on NTFS and ReFS (Ember), then in the test account of the VM (Armin); a real memory card (around January 3).
  - **Fabio's round with the real Trash (407962dc, macOS 27.3):** nothing went that shouldn't, in some thirty attempts, and only a click deletes. Fixed after it: a folder with a
    locked file in it was half deleted (it's looked for first now), items that aren't in the Trash any more were said to stay, and on exFAT nobody heard why nothing is listed.
    Left as it is: the red button on glass is macOS's own. Finder's Put Back asked about another folder once, for a second file of the same name: its own memory, not ours.
  - **Linux has it as well:** `from_trash` serves both. The entry is found by the file's number, and its `.trashinfo` with number and content is what "came in" is on the Mac.
    Undo there checks the number, too. `scripts/check-linux-trash.sh` runs it with the real Trash of a container. Not looked at on a screen yet.
- **2026-12-30 · Rowan · #411, a file that Blaze can't show, opened in another app.** The owner: ask first, for privacy, and be careful with scripts. `elsewhere.rs` has the words and
  what's never started, by the ending (also none at all). The host only says which program its system would use for that ending, and whether its system knows better
  (`Elsewhere.swift`: uniform types, and programs that run what they get). Whatever the answer, a file that could start something isn't opened: Show in Finder instead. The
  program that was named is the one that gets it. Windows: `open_with.rs` (Ember) keeps the program's class from when it was asked and opens the file through that.
  Linux names no program, since asking `xdg-mime` would start a helper.
- **2026-12-30 · Rowan and Ember · #391 and #403, a drive that stops answering.** The window's thread asks no drive anything: `asks_no_drive.rs` reads the source and fails for a
  new place that does. `scripts/silent-server.sh` freezes a file server in a container and then does 135 things a person can do. The longest tick was 0.2 ms, and the only
  commands that wait are Open File and Open Folder, one second at most. On Windows `PB_STALL_DIAG=1` writes down where the window stood still.
- **2026-12-30 · Rafael to Rowan · #412 replaces #379.** The owner wants to keep Undo while culling, then permanently delete only the items
  they explicitly moved to the Trash in Blaze during this run. Rowan owns implementation. Reviewed `next` at `0a8b3c69` on the Mac, source only.
  - **Remove the global command first, before 0.12.** Retire `FinderTrash.swift`, the Finder script, its menu and alert, the whole-bin
    `trash_was_emptied` bridge and its blanket Undo cleanup. Keep Apple Events for Show in Apple Photos in `Info-swift-host.plist`.
    Preserve Move to Trash, Delete Immediately, Undo and their shortcuts. Update Unreleased and the website handoff when changing behaviour.
    Where selective deletion is unproven, leave the new command unavailable. Never ask for Full Disk Access or automate Finder for this.
  - **File > Permanently Delete 37 Trashed Items…** Use ⇧⌘⌫ on Mac, respect text focus and disable at zero. Freeze the eligible set before
    asking. “Permanently delete 37 items?” / “You moved these items to the Trash in Blaze Viewer during this session. They total 4.2 GB.
    Other items in the Trash will be left alone. You can’t undo this action.” Use real counts, singular forms and known sizes only.
    Offer Cancel by default and Delete Permanently. A list for review is optional. Make skipped items clear. Avoid claims of secure erasure.
  - **Only deliberate discards.** Use successful Trash results across the viewer, Checked and Browse. Keep references in RAM across folders.
    Forget them on restore or exit. Never delete on quit. Exclude Photos library changes, cleanup after Undo Copy and originals retained for
    cross-drive moves (`FolderWork::TakeBack`). Account for both parts of a Live Photo. Skip a folder if its contents cannot be verified.
  - **Prove identity before deletion.** Use the actual returned Trash entry and strong identity at trash time. Revalidate on a worker immediately
    before removal. Check `delete.rs`, `file_stamp.rs` and `undo.rs`. A path or size/date match alone is insufficient. Guard against replacement,
    link substitution and a restore racing the operation. On Mac verify access to the returned URL without extra permissions. On Windows test the
    shell item from `PostDeleteItem`. On Linux `find_trashed` guesses by path and time. Require a stronger association before enabling deletion.
  - **Tests owed on each host.** Use a fake bin first, then disposable profiles with synthetic items. Include an unrelated item in every case.
    Exercise Cancel, restart, a late Trash completion, external restore and re-trash, same-name replacement, changed folder contents, partial pairs
    and disconnects. Report outcomes per item. Retain Undo for surviving items in mixed batches and unrelated edits. Check no new history writes,
    no UI-thread drive access and no route to empty the whole bin. No app changes or live Trash tests in this handoff.

- **2026-12-30, evening · Rowan · All Files (#411), and what's on `next` but not on main.** `main` is 5b7782e9 (all three systems green). `next` is 570fca90:
  Mac (14,260 Rust tests, 41 Swift suites) and Linux green on this code, the full Windows run still to come.
  - **All Files:** `Shown::others` makes `browse_folder::read` list every file that isn't hidden. `Listing::is_other` goes by the name (`classify_library_file`), as
    everything else does, and only for listings of Browse's own: the viewer's deck never has one. `View::all_files`, `empty` and `offers_all_files` are for the hosts;
    the words come from the core. A click, View Folder and Found leave the others out. Return says that Blaze can't show it: **what a double-click does is the
    owner's to say** (asked on 2026-12-30: the usual program, but never programs or scripts).
  - **#410:** Blaze comes to the front on Windows without a made-up Alt press. **Before it goes to main, somebody has to try a real drop from Explorer:** the keys
    must work in Blaze at once (an earlier find of the owner's). Armin, 2026-12-31.
  - **A second start** hands its photo over before it moves the model folders or looks for updates. The first half is tried on Windows, the second isn't.
  - Deleting thousands of files says how far the look before the question is.

- **2026-12-29, late · Rowan · Browse opens by itself.** The owner's table: a double-clicked photo shows just the photo, a folder that somebody opens comes with
  Browse, and so does a start with nothing. On a new installation (no settings file) that's so from the first start, later only if Browse was left open, and
  whoever updates finds Blaze as it was. It counts what goes through `open_paths` (the dialog, a drop, Finder, Explorer, a terminal), not Next Folder or the
  tree. With nothing it begins in the pinned folder or Pictures, never in the last one. The start screen's button reads Hide Browser while it's open. **Measured** on the
  macOS 27 test Mac, started with nothing, seven starts each, taking turns: the window is there after 359 ms with Browse (290 to 403) and 305 ms without (267 to
  329), the list is filled after 437 ms. The first window is 1280 by 800 points on the Mac now, as elsewhere.

- **2026-12-29 · Fabio · a page turn in the Mac's list under a held key.** Measured in the macOS 27 test Mac (several times slower than a
  real one, so read shares, not milliseconds), release builds, a flat folder of 400 photos, the smallest rows in a tall window: 40 in sight.
  - **The ruler:** a helper in the app scrolls the list by a page 60 times and times each turn's scroll (rows out and in), layout and
    display. Three runs agree within half a millisecond. Before: 32.5 to 33.0 ms a turn. With the row views used again (89762b83):
    10.2 to 10.9 ms. The triangle and the eye painted only in sight (7c736403) is less work for each row, and **its gain isn't measured
    safely**: the 11.1 to 11.7 ms "before" and 10.4 to 10.8 "after" in its commit message were taken half an hour apart with other
    work on the machine in between, and the same "before" had measured 10.2 to 10.9 earlier. A sample puts that painting at about 4%
    of a turn. Time both copies alternately in one sitting before quoting a number.
  - **What a turn is made of now** (`sample` while the helper turns pages): layers drawn again 40%, of which text 13% and views that
    set their layer's contents 12%; rows put in and filled 30%, of which our filling 13%; layout 19%; constraints 5%. The pictures and
    the core's rows don't show.
  - **Tried and left out:** one layer for a row and what's in it (`canDrawSubviewsIntoLayer`): 11.3 to 12.0 ms, no better. A scroll
    view that answers no to `mouseDownCanMoveWindow`: AppKit's walk for the window's drag regions went on through every row as before.
  - **For after 0.12, two costs per photo, not per page**, from `sample` under a held Right arrow, about 2,150 samples of the app's own
    thread in 5 s. With every photo the window's title changes. SwiftUI then lays out its whole tree
    (`BarAppearanceBridge.updateWindowTitle` under `NSHostingView.layout`): 129 samples with Browse closed, 255 to 317 with the pane in
    the tree, list or grid. And AppKit works out the window's drag regions anew (`_resetDragMarginsIfNeeded`), asking every view in
    the window: 20 samples with Browse closed, 92 to 120 with 40 rows in sight. Together about a sixth of the app's thread while
    blazing with Browse open. A hosting view of its own for the pane would keep a new title from laying the pane out. Nothing public
    stops the walk that I found. The samples and the reader for them are with Fabio's private notes.
  - **To go back:** `rowViewForRow` returning `BrowseRowView()` makes every row view new again.

- **2026-12-29, later · Rowan, with Fabio, Ember and Giz.** On main: folder counts (`browse_counts.rs`, whose `may_look` keeps the system's
  permission question away), the button and the tree's eye for where the viewer is, Browse Files on the empty screen, and Browse going on into
  the next folder with the photo. **macOS 15.8.3 is cleared** (Fabio, 9b4b1bbe, both themes, list, grid, drags by a helper, Rename, counts,
  Viewing). Not looked at there: Paste, the Photos library, and Desktop, Documents and Downloads. On an M5 Air at 60 Hz it holds 60 photos a
  second with 200 folders listed (Giz). **Browse is on for everybody since 85570287**: `Action::Browse`,
  native on Windows, egui on Linux. `BLAZE_BROWSE=0` is the way back; compare the two with it, and remove it after a release or two. Before 0.12:
  the page turn that takes a frame in the Mac's list, what Browse remembers after a restart, whether a toolbar from 0.11.2 gets the new
  button after an update, real drags by hand on both systems, the release notes (draft in `.taskmaster/local`), and the guides.
- **2026-12-29, evening · Rowan · whole folders, Copy and Paste, Viewing.** All in the core with tests and random days, and in the Mac's bridge.
  `folder_work.rs` is the worker's side of folders: nothing is deleted for good, merged or replaced, and a copy appears only when it's complete.
  `browse_put.rs` takes files and folders that are dropped, `browse_paste.rs` those from the clipboard; **a folder is marked by a slash at its end**, so no
  drive is asked. `browse_viewing.rs` is the place for files that are viewed together: it's the viewer's own deck (`Place::Deck`), so it needs no list of its
  own. `browse_follow()` is for every frame while a key is held, `browse_name_now()` says once which name is to be typed. For the switch
  `BLAZE_BROWSE` to go before 0.12: drops and Viewing seen in all three hosts, the changelog, the website. JD has decided against a 0.11.3.
- **2026-12-29 · Ember · Windows and egui: Rename begins, New Folder, Show Sidebar, following, Esc** (on bc702ff8 and 7b9f8c5c).
  - **Rename**: the field opens when `browse_name_now()` says so, asked after each turn of the core, once the rows of that version
    are shown (F2 and the menu's Rename go through the core; no key handling here). A right-click selects what it's on first, as in
    Explorer, and offers Rename; a tree folder's Rename opens its field at once. **Native pitfall**: the list's field is cancelled by
    anything that moves the list or changes an item's state, so while it's open the pane's layout, its selection and the focus it
    pretends wait (a new folder's selection changed the View button's width, which moved the list and cancelled the field).
  - **egui**: a field in the row's place, the stem selected, `name_trouble` under it in red, Return or a click away gives the name,
    Esc leaves it; a right-click menu with Rename and New folder.
  - **New Folder**: File ▸ New Folder and the right-click beside the rows; its field opens when the new row is listed.
  - **Show Sidebar**: View ▸ Show Sidebar (muda and the Linux bar), the tree hidden in both panes.
  - **Following**: while `held_nav()` is something, the native pane only calls `browse_follow()` and moves the mark and the
    selection between two rows. **Not seen working**: a posted key repeat didn't make `held_nav()` anything; owed by hand.
  - **Esc** in the filter (native and egui): the field empties quietly, the keys go back, `browse_escape()`. Seen: with text the
    filter clears, without it Blaze quits.
  - **Seen with made-up files**: F2 and the menu's Rename; New folder named at once; the check kept through a rename with a path
    of forward slashes (Rowan's `path_id` fix); Del on a file another program deleted goes on without "Delete failed".

- **2026-12-29 · Ember · Rename on Windows: the field, without a trigger** (on ebf4d0f2). The list (`LVS_EDITLABELS`) and the tree
  (`TVS_EDITLABELS`) open their own field, which the pane only ever opens itself (`NativePane::rename_focused`,
  `rename_tree_folder`, both unused until the owner says how Rename begins). The part before the ending is selected, a folder's
  whole name; `name_trouble` is shown in a balloon as it's typed; Enter sends `Event::Rename` / `RenameFolder`, and an `Err` from
  the core opens the field again with what was typed and why not. Dark in the dark. The keyboard stays in the field while it's open.
  - **Seen on Gremlin with made-up files** (a test-only F2, not committed): a file renamed and Undo giving its name back, the viewer
    following it; `x:y` with its balloon; a taken name (the core says so in its own message: the field rightly stays closed);
    `trip` to `Trip`; the folder the viewer has open, renamed in the tree, the viewer going on to the next photo in it; the folder of a
    film that plays, renamed while it plays (Windows allows it; Blaze carries on).
  - **Owed**: the egui pane's field; New Folder's trigger (the core's `browse_new_folder` is ready); the owner's word on how both begin.

- **2026-12-29 · Rowan, Fabio, Ember · the file commands.** Delete is in all three panes, with a question for several files; seen in a window on the Mac and
  on Windows. Rename and New Folder are in the core (`rename.rs`, `folder_work.rs`) and in the Mac's bridge, without a field or a trigger. The rule for
  whoever adds the next command: it goes through `batch`, takes paths, and nothing else starts while a name is being changed (`renaming`). `Moved` is the
  one place that says what follows a folder. New things that remember a path belong in `folder_was_renamed`. Random days (`BLAZE_BATCH_RUNS`) have all
  of it in them, and have found something with every command so far. Owed: Move and Copy from Browse, whole folders for Delete, Move and Copy, and
  Windows' word on renaming a folder that's being read.
- **2026-12-29 · Ember · the sidebar for egui, and places on Windows too** (Fabio's point 6). `browse_places.rs`: the user's own
  folders and the drives, read from the system's settings, never from the drives: on Windows the shell's known folders
  (`KF_FLAG_DONT_VERIFY`) and the drive letters with their kinds; on Linux `$HOME`, `user-dirs.dirs` and `/proc/self/mounts`
  (the file system, and what's under `/media`, `/run/media`, `/mnt`, or a network file system). Unit-tested parsers.
  - **egui**: a sidebar beside the rows with Pinned, Favorites, Drives and Folders (the core's tree: the way up, arrows that open,
    the current folder marked, archives with their icon), a click lists, a double-click views, a right-click pins or unpins, and the
    line between can be dragged. New `blaze-ui` icons Home, Drive and Pin (Font Awesome Free: house, hard-drive, thumbtack).
  - **Native**: the tree has Favorites and Drives too, with the system's stock icons; those rows can't be dragged out.
  - **Browse reads its folder again when the window has the focus back** (`browse_refresh`).
  - **Seen on Gremlin at 175 %**: both sidebars, dark and light. **Owed**: Linux (Rowan's container), a drive put in or taken out by hand.

- **2026-12-29 · Ember · Windows and egui: several selected rows, View, and Fabio's list** (on 0fdbdf97; the owner's decisions of today).
  - **Native**: the list has several selected rows now (no `LVS_SINGLESEL`), told to the control from `browse_selected_rows()` when
    `View.selection` moves, a run of all of them at once. Ctrl+click `Pick::Toggle`, Shift+click `Through { keep: false }`, Ctrl+Shift
    `Through { keep: true }`. A box from beside the rows (`browse_begin_box`, then `browse_pick_rows` as the pointer moves), drawn
    in the accent, faint inside, and a click beside the rows selects nothing. A drag from a selected row takes all selected rows, from
    another only that one, which is the selection then. The outline at the photo on screen is gone only when its row is the only one
    selected. The View button says `View.opens`, is enabled by `can_view`, does `browse_view_picked()`, and is as wide as its words
    (up to 240 points, then an ellipsis). Ctrl+Enter in the filter is View too. Edit ▸ Select Checked Files below Select All
    (`browse_pick_checked`), enabled while Browse has the keys, in the muda menu and the Linux bar.
  - **egui** (Fabio's points): the selection from `Row.selected` with Ctrl and Shift clicks; light mode's selection in the accent,
    grey without the keys, and the row under the pointer fainter than either; the row somebody is at stays put on the screen when the
    size changes; the foot with the count (as Explorer counts: "3 items selected"), Show current photo, and a slider drawn as the
    Windows pane's; Explorer-like archive icons; the check as a badge on the icon; the View button in the bar.
  - **Seen on Gremlin at 175 %**: one, Ctrl and Shift selections and Ctrl+A with "View 2 Files", "View 4 Files", "View 37 Items"; a box
    selecting two rows and a click beside them selecting none; Ctrl+Enter on a folder viewing it; the egui pane in light with three
    selected and Ctrl+= keeping the row in sight.
  - **Owed**: Select Checked Files chosen from the menu (a test can't post a muda item); a box in the grid by hand (the unit tests cover
    its cells); egui's box selection and drags; the sidebar (Fabio's point 6), for which I'll tell Rowan before beginning.

- **2026-12-29 · Rowan · several selected rows and commands for any file, in the core.** `browse_picks.rs` has the rule: one selected row is the focus, as
  before, and only more than one is a set. What isn't listed isn't selected. `batch.rs` takes files by their paths, with or without a place in the viewer.
  Owed: the drawing on the Mac (Fabio) and on Windows and in egui (Ember), the question before several files are deleted, menus. Windows and Linux: seen
  by tests only. **For the owner's next copy, wait for the drawing**: Command-A selects rows by now, and nothing shows it yet.
- **2026-12-29 · Rowan, Fabio · a morning of the owner's testing.** From Gizmo: the grid crashed with much smaller pictures (Fabio, a table hears its count
  first), a bar flashed when Browse came (the canvas keeps its frame at the right edge), the title went away for a moment (now on the whole window; never
  reproduced here), the dot is an outline (Fabio), Command-= and Command-minus, an archive has an icon, a name, sizes and its place in the tree. A second
  review found 13 more things, 9 of them in the core and the keys. Those are fixed, each with a test. Fabio has the last three (6, 7 and 8).
- **2026-12-29 · Ember · Windows: a size for each layout, and two reviews** (the owner asked for a size control like each system's file
  browser, one size for the list and one for the grid, and for a review of the Windows pane). On the core's `browse_size` and `Layout::sizes()`.
  - **Controls**: a slider at the pane's foot, drawn as Windows 11 draws its own (Explorer has none; the owner asked for a slider, so it's
    like the one in Photos and Paint); Explorer's View choices on a right-click beside the rows (Extra large, Large and Medium icons, Details);
    Ctrl and the wheel over the pane, in whole points, a touchpad's fractions adding up. Each layout keeps its own size.
  - **List**: at 16 points the system's small icons, as in Explorer's Details; above that the rows use their own image list with the core's
    pictures, as tall as them. Columns give way sooner, as a larger picture and its indent leave the name less room. The egui pane's rows follow
    the list's size too, indented by a fixed step.
  - **Grid**: cells of the size chosen, 48 to 256 points. The image list grows by a few cells at a time and holds at most 64 MiB of them.
  - **Folder tree**: 150 points wide at first, 110 at least.
  - **Codex (gpt-6.3-astra), twice**: 21 findings in the first pass over bb48605f..bec6bee2, 16 in the second over the size work and the fixes;
    all fixed in blaze-app. Among them: a panic at a few pane widths (the line between tree and list wasn't counted), a click on mouse-down
    that a drag then couldn't take back (now on the way up, also in the tree, as on the Mac), the checks of rows out of sight that a drag
    took stale, a notification borrowed twice, image lists destroyed while the list held them, Folders and Thumbnails behind native Browse
    (now beside it, `PanelFrame::left_inset`), the photo not fitted again when a resize changed Browse's width, Ctrl+F going to the transcript,
    the filter keeping the keyboard after a click elsewhere, egui rows clicked across a new version, and work for every row when the photo
    changed. The core's findings went to Rowan.
  - **Seen on Gremlin at 175 %, dark and light**: the list at 16, 52 and 40 points by slider and wheel, the grid at 128, 48 and 256 and Medium
    icons from the menu, the list back at its own size, the view buttons, Folders beside Browse, and resizing through the widths that panicked.
  - **Then, on cab0c01c**: Return in the filter is `browse_open_found`, Down and Tab `browse_enter_rows`; the toolbar's buttons and held
    arrows call `browse_gives_way_to`. The dot at the photo on screen went (the owner's decision): a thin accent outline round the row, in
    the grid round the picture, drawn over it, and none when that row is all that's selected; egui rows show their checks and the outline
    too. Seen: no outline alone or checked alone, the outline once another row is selected, Ctrl+= twice 16 → 24 and Ctrl+− to 20, and
    Return right after typing opening a match.
  - **Owed**: the Linux container for the shared blaze-app changes (Rowan); by hand, a real Ctrl+wheel and the slider dragged with the mouse,
    a touchpad, drags. A drag still reads every row's check when the checks change; a core list of checked rows would make that cheap.
    In the list, an indent is as wide as a row's picture, as the control measures indents in pictures.

- **2026-12-29 · Ember · the Windows pane, built out** (the owner asked for the Windows counterpart of the Mac pane, on the native
  controls). `blaze-app/src/browse_native/`: `mod.rs` (pane, bar, list, menus), `tree.rs`, `grid.rs` (the grid's cells), `drag.rs`, `win.rs`
  (the controls' numbers). Still behind `BLAZE_BROWSE=native`.
  - **Bar**: Back, Forward, Up, the folder (shortened in the middle as Windows shortens paths), View folder, the filter, a types menu built from
    `Media::ALL` with counts (only the types the folder has), and List and Grid. Buttons are flat and light up under the pointer, as Explorer's.
  - **Tree**: `SysTreeView32` with Explorer's theme, from `browse_tree_rows`, with "Pinned" and the pins above it and the way up. A click lists the
    folder, a double-click views it, its arrow opens it. Like Explorer's navigation pane, the arrows show while the pointer is over it.
  - **List**: folders open in it (`depth`, `is_open`): the control indents by depth, and a folder's arrow is drawn in the room before its icon.
    A click on the arrow, and → and ← from the core, open and close it. Columns beside the name come from the header's right-click menu
    (Date modified and Size at first, Type to choose, as the owner decided for the Mac) and give way when there isn't room.
  - **Grid**: the same control in its icon view, with the core's pictures scaled into square cells, and the system's large icon for a folder or
    a file whose picture hasn't come. Columns are told to the core, so ↓ goes a line down. Nothing nests there.
  - **Marks**: a dot on the icon of the photo on screen, a check on one that's checked, in the accent, as Explorer badges an icon.
    Ctrl+click checks, Shift+click checks through.
  - **Dragging out**: a row, the checked rows when it's one of them, or a folder of the tree, as files (`CF_HDROP` in the shell's own data object,
    `SHDoDragDrop`). Copy, Link and Move for the list, Copy and Link for the tree (#441, above). The picture takes them as a drop from Explorer.
  - **Right-click**: Open, View folder, Pin or Unpin, Show in File Explorer (Explorer is started with `/select`, so it's Explorer that asks the
    drive), Copy as path. An empty folder, a filter that matches nothing, reading and trouble are said in the list (`LVN_GETEMPTYMARKUP`).
  - **Foot**: the count as Explorer's status bar has it, and Show current photo while the viewer is elsewhere.
  - **Widths**: the pane's right edge and the line between tree and list can be dragged; the pane always leaves 240 points for the picture.
  - **Seen on Gremlin at 175 %, dark and light**: the pane, → on a folder and ↓ into it, ← twice, the grid with its pictures and ↓ by a line,
    a click in the tree, the filter, Show current photo, the edge dragged narrower, the three menus (captured while open), and a pin chosen from
    the menu landing under Pinned (and in the test copy's own settings). The egui pane indents open folders too.
  - **Not tried, owed by hand**: dragging (a drag follows the real mouse, so it isn't posted in a test), dropping on the picture and on Explorer,
    Show in File Explorer and Copy as path (the owner's clipboard), a network drive, a second display or another scale, and the keyboard
    in the filter beyond what's typed. The dark scroll bars are still light.
  - **To go back**: without the switch nothing is different; the comparison's single file is `browse_native/mod.rs` in ecdb13ff.

- **2026-12-29 · Rowan · sizes, a review, and the Mac's questions.** `browse_size`/`browse_set_size` per layout, kept in the settings; a slider at
  the bottom right on the Mac. A review by another model found twelve things in the core, all real, each with a test now (`browse_review_tests.rs`,
  `batch_tests.rs`). What changed in how it works: a checked file on disk belongs to **its own folder** (`selection.rs`, `home`), a click in Browse is
  **not remembered** as the last folder (ADR-022), the last click wins over whatever is still opening, and an undo whose drive is away is kept for
  **one more try** (`UndoAction::Again`). Folders that macOS asks about (Desktop, Documents, Downloads, cloud drives) count as drives of their own when
  they're listed (`Place::to_list`), or one unanswered question would stop all browsing. After Don't Allow there's a button to System Settings.
  **No Full Disk Access**: Blaze needs none of what it opens up.
- **2026-12-29 · Rowan · sidebar, and folders that open in the list** (points 15 and 16). Seen on macOS 27.3.1: Finder's real Favorites, a pin with the +
  button, the drives; the triangle, → and ←, and a photo in an open folder that's shown while the list stays. Every open folder is a `Listing` of its own
  (`Parts`), and `weave` makes one of them, on the reading thread. For archives, albums and discs `Parts` has to be filled from the source and not from
  the disk. Nine deliberate mistakes caught, 3,000 random steps compared with the disk. **Not tried**: dragging a folder onto the sidebar, a favorite on a
  drive that's away, a click on Desktop or Documents (macOS asks there), a network drive that comes and goes.
- **2026-12-29 · Ember · Windows, two ways to compare** (the owner asked whether Windows' own list control looks better than egui).
  `BLAZE_BROWSE=native` shows the core's rows in a `SysListView32` in its Details view with Explorer's ItemsView theme
  (`blaze-app/src/browse_native.rs`). `BLAZE_BROWSE=egui` draws the same with egui (`browse_egui.rs`), which Linux would use either way.
  Both share `browse_pane.rs`: the switch, the events and the column order. Ctrl+B and Ctrl+F, the pane at the left through the insets.
  Columns Name, Date modified, Type and Size, written as Explorer writes them (the user's short date, KB rounded up, the system's type names).
  **Seen on Gremlin at 175 %, dark and light, in both**: the arrows from the core with the viewer following, a click on a folder that only
  selects it, a double-click into it, Back to it still selected, sorting by date, a click on a file that shows it. Not by hand yet: the
  owner hasn't tried either. With the switch off the window is as before.
  - **Why not Explorer's own view (`IExplorerBrowser`)**: it writes the thumbnail cache, runs shell extensions, records ShellBags and takes
    the keyboard. The list control shows only what it's given. Icons and type names come from the extension (`SHGFI_USEFILEATTRIBUTES`).
  - **The list never has the keyboard.** Clicks are answered from a hit test in a subclass and not passed on, and the list is told
    `WM_SETFOCUS`/`WM_KILLFOCUS` without the focus, so its selection is drawn as Explorer's: in the accent while Browse has the keys, grey
    otherwise. Drawing the selection in custom draw didn't work (the list paints over it). Only the filter is a real text field.
  - **Owed for the native one**: its scroll bars stay light in dark mode. The known remedy (Notepad++, win32-darkmode: redirect comctl32's
    `OpenNcThemeData("ScrollBar")` to `Explorer::ScrollBar`) was tried on Windows 26300: the redirect was called, the bars stayed light,
    so it was taken out. Rows are Explorer's compact height; the roomier default needs an image list of our own. No tree, grid,
    drag or right-click menu yet in either.
  - **Owed for the egui one**: names are cut off, not ended with an ellipsis. Its scroll bar shows only on hover, as everywhere in egui.
  - **To go back**: without the switch, `browse_pane::kind()` is `None` and nothing about the window is different.
- **2026-12-29 · Rowan · looks like Finder.** Compared with the real one on macOS 27.3.1, by its own settings and by screenshots. **Finder isn't
  decompiled**, and nothing here comes from Apple's code. Stripes, words ("92 KB", "--", "Yesterday"), grey columns, names over two lines,
  the two-part mark in the grid, the system's folder icons. Types: 100,000 files are counted and listed in 17 ms.
  **Different on purpose, for the owner to say**: folders are on top (Finder's default sorts them in), rows are 36 points for a real thumbnail (Finder: 20).
- **2026-12-29 · Rowan · Undo survives another folder** (the owner's point 8), in the core and so in every shell. `UndoStack::leave_deck` takes the
  place in the deck away from each entry instead of clearing them. `AppCore::files_came_back` reads the open folder again if the file belongs
  to it, and nothing else in the viewer moves. Browse hears of every command's folders (`browse_hears_of`), so its list is right even when
  the viewer is elsewhere. A change in Apple Photos can be undone from a folder, too: skipping it would have taken back something older.
  A file comes back on the worker, for its drive may be gone by then. **Owed**: a saved rotation is still undone on the main
  thread, as it's saved there. **To go back**: `clear()` for `leave_deck()` in `nav.rs`.
- **2026-12-29 · Rowan · the Mac pane.** Used in a trial copy on macOS 27.3.1, dark and light: ⌘B and its button, the arrows' row and Space,
  clicks, a double-click that plays a film, clicks while it plays, the filter with ⌘F and Return, the grid, the tree with a click and a
  double-click, View Folder with subfolders, Show Current Photo, Tab, F, windows from 640 to 1300 points wide, and Details beside it.
  No crash report. **Not tried by hand**: dragging a folder onto the photo, a network drive in the app, a second display, the Mac's own full screen,
  VoiceOver, macOS 14 and 15. All Rust and Swift sets pass on the Mac, and the Rust ones on Linux arm64.
- **To go back**: without the switch `ContentView` builds the photo as before, and there's no menu item and no button.
- **2026-12-28 · Rowan · shared core.** Everything under "What there is". 60 tests, three of them random against a simple model, and
  25 deliberate mistakes that they caught. All Rust sets pass on the Mac. On Linux arm64 the strict check and the core's tests pass
  with the features the AppImage has. Not run on Windows yet. Nobody has seen any of it on a screen: no host calls it. The calls for the Mac app are in `blaze-mac-ffi/src/browse.rs`.
- **A drift that's fixed on the way**: zooming at the pointer went by the whole window and the picture by the part below the toolbar, so
  the spot under the pointer slid away by half the bar's height with every doubling. Seen in the Mac app on macOS 27, against
  a build from before: Fit, Fill, original size, a tall photo, a turned one and a PDF are the same to the pixel. Zooming with the wheel over
  one spot leaves it there, where the old build moved on by 55 of the photo's pixels in three steps. **Owed**: the same look on Windows with
  the toolbar on.
- **To go back**: no host calls `show_browse(true)`, and without it a tick costs one comparison. The insets replace one height
  by four. With the top one alone, the picture is where it was.
