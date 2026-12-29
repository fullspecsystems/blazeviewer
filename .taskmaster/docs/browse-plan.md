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
| Double-click a folder | Goes into it, in the same window | Goes into it, in the same window | It can't also mean "load this into the viewer" |
| Click a folder in the sidebar or tree | Shows it on the right | Shows it on the right | That's the Folders panel, and it's why a click there feels right today |
| Return | Renames | Opens | Not the same on both. Blaze's own Return is Next |
| Open | ⌘↓ | Enter, Alt+Down has another meaning in fields | |
| Up, Back, Forward | ⌘↑, ⌘[, ⌘] | Alt+Up, Alt+Left, Alt+Right | Built that way |
| Look without opening | Space, or the preview pane | The preview pane | The viewer beside it is Blaze's preview pane, and far better than theirs |
| Type a letter | Jumps to a name | Jumps to a name | Blaze's single letters are commands. The filter field takes letters instead |

**Open, for the owner**

1. A click on a **file** in Browse: only selects it, or shows it in the viewer at once? Rafael's lab shows it at once, which makes the
   viewer a preview. While something plays, a click must not end it.
2. How a folder gets into the viewer: a "View this folder" button that's always in sight, and the context menu. A double-click goes into
   it, as everywhere.
3. Space: preview as in Finder, pause what's playing, or check?
4. Where it lives: a pane beside the picture, the whole window, or a window of its own. The first is the smallest step.
5. What becomes of Folders and Thumbnails once Browse is there.
6. Commands for a row (delete, rename, copy, move, reveal) aren't built. Until then they say so and do nothing.

## Next

1. The Mac bridge and a first interface behind a switch, once the points above are talked through.
2. Commands for the rows and for what's checked in a folder the viewer isn't in ([`batch`](../../crates/blaze-app-core/src/batch.rs)
   goes by the viewer's deck).
3. Archives, albums and discs folder by folder. Now they're listed as a whole.
4. On Windows and Linux: subtitles and messages are placed by the whole window, and have to go by the picture's area.
5. On Windows: the drives above `C:\`, and a film's tile through the poster selection (#114).

## Handoff

- **2026-12-28 · Rowan · shared core.** Everything under "What there is". 60 tests, three of them random against a simple model, and
  25 deliberate mistakes that they caught. All Rust sets pass on the Mac. On Linux arm64 the strict check and the core's tests pass
  with the features the AppImage has. Not run on Windows yet. Nobody has seen any of it on a screen: no host calls it.
- **A drift that's fixed on the way**: zooming at the pointer went by the whole window and the picture by the part below the toolbar, so
  the spot under the pointer slid away by half the bar's height with every doubling. **Owed**: a look at it on Windows with the toolbar
  on, and on the Mac.
- **To go back**: no host calls `show_browse(true)`, and without it a tick costs one comparison. The insets replace one height
  by four. With the top one alone, the picture is where it was.
