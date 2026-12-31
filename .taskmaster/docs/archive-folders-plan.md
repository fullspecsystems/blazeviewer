# Folders inside archives, in the browser (#422)

JD, 31 December 2026: "can we still peruse the contents in the browser? Presumably the answer is yes, which makes this a pretty useful application for exploring archives." And then the go for 0.12:
"Yes, blaze viewer is quickly becoming the application of choice for reading old hard drives that are essentially a time capsule of some time from decades ago."

## Today

An open archive is `Place::Deck`: one flat list of what Blaze can show, each with its folder beside the name. No folders as rows, and nothing about the other files.

## The idea

**A folder in an archive is a folder with a made-up path:** the archive's own path and the folder's after it, `/photos/trip.zip/Trip/Rome`. Then it's `Place::Folder` like any other, and what goes by a folder's path
works by itself: the triangles (`Parts`, `weave`), Back and Forward, Up, the crumbs in the address bar, sorting, filtering, the size of the pictures. `browse_folder::read` gets a second way to read one: from the
archive that's open, in memory, instead of from the disk.

- `Listing.files` for such a folder is a view of the open archive's source: the items in that folder, with the names they have in the archive. So their ids are the deck's, and the eye, the checks and a click find
  them as they do today. With All Files on, the others are in it as well, from the table of contents (`blaze_source::contents`), with name and size and without bytes.
- `source.path(item)` stays `None` for all of them. That's what tells the decoders and every file command that there's no file. The made-up path is only for the browser (`AppCore::listed_path(item)`:
  the real path, or the container's with the name after it).
- `place_of_viewer` gives the folder of the photo on screen, as it does on disk. The whole archive as one list is still there: that's what the Viewing row and "with everything below" show on disk as well.

## What must not happen

1. **No file command for anything in there.** `Browse::on_disk()` is `None` for such a place. Rename, Delete, Move, Paste, New Folder, dropping files on a row and dragging files out say what they say today for an open
   archive. A made-up path must never reach a function that changes files. A test goes through all file commands with a real file of the same path beside it, which can exist: a folder called `trip.zip`.
2. **Nobody asks the disk about a made-up path:** the counts of items per folder, the watcher, the facts (size and date), the pins, the folder tree, `last_folder`.
3. **Nothing is unpacked to list it,** and nothing is written anywhere.
4. A folder on disk that's called `trip.zip` is a folder. What counts is which archive is open (`disk_container()`), not how a path looks.
5. Names from an archive are untrusted: `..`, empty parts and `/` at the beginning have been thrown out by the sources already (`sane_name`), and the same file listed twice stays one row.

## Order

1. `browse_folder::packed`: the listing of one folder from a list of names. Pure, with property tests: every file is in exactly one folder, and all folders together have all files.
2. `Place` and reading: open an archive with Browse visible, go into folders, Up, Back, the crumbs, the triangles.
3. The viewer and the list: the eye, going along with the photo, a click, checks.
4. The rule of no file commands, by a test that tries all of them.
5. All Files: the others in grey, with their usual icon. Opening one says that it's inside an archive. Taking files out is #249.
6. Hosts: Windows' native list, egui and the Mac. They draw rows by name, depth and icon, so little should be needed. The tree in the sidebar shows folders of the open archive already (`archive_scope`), by its
   own way, and stays.

## Handoff

- **31 December · Rowan.** Plan written.
- **31 December · Rowan.** Step 1 is built: `packed_folder.rs` (`Packed::list`, `View`), and the weaving of open folders in `browse_folder.rs`. Nothing uses it yet. A property test found that a name such as
  `a/./b.jpg` makes a folder that's in itself. Such parts of a name are left out now (`packed_folder::parts`). To check in step 2: whether the older tree of an archive in the sidebar can go round the same way.
- **31 December · Rowan.** Steps 2 to 4 are built, and most of 5. The place is `Place::Packed`, a kind of its own, and not `Place::Folder` as the plan said: some thirty places took that for a folder on a disk.
  A row's folder says whether it's on a disk (`Folder::on_disk`, `Folder::at`), so a command can't get a made-up path by mistake. `browse_packed_tests.rs` tries every file command. Seen on Linux with a real ZIP.
  Open: a look at the Mac and at Windows' own list, the number of items at a folder nobody has opened yet, and taking files out (#249).
- **31 December · Rowan, Ember, Armin.** Seen on the Mac (macOS 27), on Linux and on Windows ARM64, by keyboard and mouse. Ember has read the native list on Windows through: nothing there hands a made-up path to the system.
  **What Armin found:** a folder called `C:` in an archive led to the real drive on Windows, because joining `C:` to a path begins anew. A colon and a backslash have stand-ins in the made-up path now
  (`packed_folder::as_part`), and a row in an archive leads into the archive or nowhere (`go_into`). Whoever joins a name from an archive to a path anywhere else has to think of that.
  Open: the number of items at a folder nobody has opened yet, dragging with a real mouse, and taking files out (#249).
