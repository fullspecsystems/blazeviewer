# Renaming many files at once (task #369)

The owner, 2026-12-29: "a feature I'm a little personally excited about". What they used foobar2000 for: a heap of badly named music, its
format changed, and then everything renamed from its tags, with folders for artist and album. The same for photos, by year and month, or by
place. This is the plan before anything is built. The mock-ups can be typed in and run on the rules below (the link is in the private notes).

**Decided on 2026-12-29:** layout A with B's text as another view of the same pattern, "because I definitely want to be able to see the raw expression so I
can manipulate it or paste something in from Claude Code or whatever". A list of the fields to search and pick from is wanted, a panel with the
file's metadata is not: "we can kind of already do that in the viewer".

**Not decided yet:** what happens to a file whose field is missing, and whether 0.12 waits for it. Suggestions are marked.

## What somebody sees

**In the menu** (the owner, 2026-12-29): **Rename** is the field in the list, as today, and **Advanced Rename…** is the dialog, also for one file. With several
selected there's only **Rename 12 Files…**, which is the dialog. F2, and on the Mac Shift-Return, does what the first of them says. Every host draws the
dialog with its own controls. Four ways, the first three in Finder's words:

| Way | What it does |
|---|---|
| Replace Text | Find and replace. Plain text to begin with, in which `*` is any text. A box makes it a regular expression |
| Add Text | Before or after the name |
| Number | A name and a counter |
| From Metadata | A pattern of fields, text and folders |

**What's special about a file is a sign and one word** at the end of its row (the owner: "more concise messaging … maybe just like an icon or a single word"):
"Numbered" and "Shortened" in blue, whose names were made to fit, "No title" and "Skipped" in orange, which stay as they are. (Not "Duplicate": in programs for photos that's a copy of the same picture. Dom's idea, the owner's yes.) An added number is blue in the name itself. The
sentence for it is the tooltip, and what VoiceOver says. A box shows only the marked ones.

Below is always the same list: the current name, the new one with its new folders, and a word where something is special. It's worked out anew with
every letter. The button says how many files it's about, and is grey when there are none.

**A switch, Fields or Text,** over the same pattern. Changing from one to the other never changes a name, and what has no chip of its own (a function around
a field, text before one in `[ ]`) stays one chip with that text in it. The text can be copied and pasted as a whole. What's wrong with it is said below it,
and until it makes sense the list shows the last names that did, with Rename grey.

**Add Field lists all fields.** It's searched, also by words that aren't a field's name ("band", "lens"). Beside each is, in gray, what the first
file has for it: only as an example, so that somebody sees whether they want Artist or Album artist, and that there's no disc number. Typing a `%` in
the text opens the same list. So nobody has to look anything up, which was the owner's trouble with foobar2000.

## The pattern

| Written | Means |
|---|---|
| `%title%` | What the file has for this field |
| `[ … ]` | Left out when a field in it is missing. `[%disc%-]` |
| `/` | A folder, made if it isn't there. Only one that's typed, never one in a value |
| `$num(%track%,2)` | At least two digits. Also `$lower`, `$upper`, `$caps`, `$left`, `$replace`, `$if`, `$if2` |
| `$1`, `${1}` | In Replace with: what the first ( ) of the expression found |

- **Nobody has to know expressions** (the owner: "there's a mode that doesn't require a user to understand regular expressions"). In plain text a `*` in Find is any
  text, and a `*` in Replace with puts back what the one at its place found: find `IMG_*`, replace with `Iceland *`. Each is as short as it can be, and the last
  goes to the end of the name.
- **Regular expressions and fields go together.** Fields and functions work in Replace with: find `^.*?(\d+)\D*$`, replace with
  `$num($1,2) %artist% - %title%`. A field in Find stands for what that file has: find `%artist% - `, replace with nothing.
- **A named group is a field of its own.** `(?<nr>\d+)` read from the current name gives `%nr%`. So names are a source like any other, for files
  without tags.
- `[ ]` differs from foobar2000 on purpose: it's left out when *anything* in it is missing, not only when all of it is. That's one short sentence to
  explain, and with one field in it the two are the same.
- A field that's missing outside `[ ]` is never a "?" in a name. *Suggested:* the file stays as it is and says why. A chip can also be set to use the
  current name instead.
- Fields: music (title, artist, album artist, album, track, disc, year, genre, composer), sound (format, bit rate, length), date taken and its parts,
  city and country, camera, lens and exposure, picture size, and the file's own (current name, folder, counter, dates). **Places need no network:**
  `places.rs` has the world's places in the app already, with their time zones.
- Ready-made patterns to begin with, and own ones that somebody saves by name.

## Names that are always all right

- What a system doesn't allow in a name becomes "-": "AC/DC" gives "AC-DC". *Suggested:* what Windows doesn't allow counts everywhere, as files end up
  on shares and sticks. That can be turned off.
- Nothing leads out of the folder it's about: no `..`, no path from the root, no name that begins with a dot or that Windows keeps for itself.
- Too long is shortened at a word, never in the number or the ending, and the list says so. The limits are 255 for a name (UTF-16 units on APFS and NTFS,
  bytes on Linux) and the whole path's on Windows.
- **Nothing is ever replaced.** A name that's taken, by another of these files or by one that's there already, is known before anything is renamed. So it's
  shown in the list, and one choice is for all of them: Duplicate names, Add a number or Skip. *Suggested:* a number to begin with, since two photos from one
  second are nothing special. Nobody is asked file by file, and Cancel is the way to call it all off.
- The ending stays, unless somebody asks for another spelling of it. Case-only changes work (`respelled`).
- **What belongs together stays together:** a Live Photo and its film, RAW and JPEG, sidecars. **On by default** (the owner, 2026-12-29). They get the same name, also when it needs a number, count as one
  for `%counter%`, and share what they have: the film of a Live Photo has no date of its own that Blaze reads. And two
  that don't belong together never come to look as if they did: a photo and another one's film with one name would become a Live Photo.
- When music goes into new folders, covers and other files of an album can go along if all of its songs go to one place. Folders that end up empty can go
  to the Trash. Both are choices, and both are part of the one Undo.

## Subfolders come later

The owner, 2026-12-29: "a checkbox somewhere to toggle recursive naming, but I'm not sure if that should be out of scope for the first version, because you could
make a giant disaster of a file system if you do that wrong." **Decided the same day:** not in the first version, and the first thing after
it, since a whole music collection needs it. The owner on the rules below: "a reasonable way to rein it in".

**First version: only what's selected gets a new name.** Several selected folders get new names themselves, as in Finder, and nothing in them is touched. Files of
several folders can be selected together where those are open in the list.

**Include Subfolders, later,** needs all of this:
- Off every time the dialog opens, and never remembered.
- Only files that Blaze lists, so photos, films, music and the like. Never the names of folders, and never what's hidden, in an app or another package, in a
  library, or behind a link.
- New folders are made in the folder that was selected, and not in each one below it. Otherwise "Artist / Album" would appear again in every album.
- The list shows how many files from how many folders it is before anything happens, and Rename waits until all of them have been read.
- Refused for a whole drive, the home folder, and folders of the system.
- One Undo, the question about errors, and the list for a crash, as for any other. They have to have proved themselves on real files first.

## Doing it safely

**The order makes most in-between names unnecessary.** If a becomes b and b becomes c, b goes first. Only a circle (a and b change places) needs an
in-between name, for one file at a time, and that name begins with its old one. So whatever happens, no more than one file ever has a name that nobody chose.
Each step is a rename that refuses to replace anything (`rename_no_replace`).

1. The plan is made in RAM from what the list showed. Right before the start the files are looked at once more; what has changed since then is left out and said.
2. New folders are made as they're needed. To another drive nothing is renamed: the new folders are inside the folder it's about.
3. **An error asks** (the owner: "ask the user if they want to skip that file or abort the whole rename job"): what's wrong with which file, how many are done, and
   Skip This File, Try Again or Stop Renaming, with a box for all others with the same problem. After a stop one Undo takes back what was done.
4. **Undo** is one step for all of it: names back, and the folders this has made, as long as they're empty. It's in RAM, like every other Undo.
5. A long one shows how far it is, and can be stopped.

**If Blaze or the computer dies in the middle** (the owner: "we might have to keep some kind of data in place … but we don't want to keep track of a bunch of
metadata that could be privacy compromising"):

- Before the first file, Blaze writes a list of old and new names into its own data folder, readable for this account only. It holds names and nothing
  else, which are the ones on the disk anyway.
- **It exists only while files are being renamed,** and is deleted with the last one, whether that went well, failed or was stopped.
- If it's there when Blaze starts, somebody pulled the plug. Blaze says how many files have their new names and offers Put Old Names Back, Finish
  Renaming, and Leave as It Is. Then the list is deleted. If the drive isn't connected, it asks again when it is, or forgets it on request.
- A test makes sure that nothing is left after each of these ways out, like the ones for viewing.
- For very large jobs somebody can save the list of old names themselves. Never by itself.

## How it's built

- **A small crate of its own for the pattern,** text in and text out: parse, evaluate, explain an error with its place. No I/O, a fuzz target, and
  property tests (whatever the values are, a name never leaves its folder). Export can use the same patterns for its names later (#349, #350).
- Expressions with the `regex` crate, whose time grows only with the text, so no expression can hang Blaze. It has no look-around and no back-references.
- `rename_many.rs` in `blaze-app-core`: from new names to steps (order, circles, numbers, companions), and the list for a crash. Then `batch.rs` does them, with
  its Undo. Random days get this command, too, with a crash at a random step.
- Metadata is read by workers, only as much of each file as it takes, only for the fields that are used, and stays in RAM. The list fills up while that goes
  on, and the button waits for it.
- 10,000 files have to stay fluid: only the rows in sight are drawn, and typing never waits for the evaluation.

## In which order

1. **The pattern crate and the steps,** with all tests. Nothing to see yet.
2. **The dialog with Replace Text, Add Text and Number,** on the Mac, then Windows and Linux. Useful by itself, and as much as Finder has.
3. **From Metadata,** with chips, text, folders and ready-made patterns.
4. **Include Subfolders.**
5. Saved patterns, files that go along, fields from the current name.

*Suggested:* begin now and let 0.12 go out when Browse is ready. What's finished by then goes in.

**Not part of it:** writing tags, changing formats (#349), and libraries such as Apple Photos, whose photos have no file names to change.

## Handoff

- 2026-12-29, night · Rowan · `rename-many`: all of it on the Mac. **Core:** `rename_batch.rs` does it (units that belong together, all or nothing; a circle through
  names of its own), `rename_list.rs` is the list for a crash (locked while at work, with the disk's number of each file, because two that changed places can't be
  told apart by their names), `rename_desk.rs` plans on a thread while somebody types, `rename_work.rs` is the thread that renames, `rename_words.rs` has
  all texts, `app_core_impl/rename_many.rs` ties it into the app (one batch, one Undo, quitting waits). **Mac:** `RenameSheet.swift`, `RenameModel.swift`,
  `PatternEditor.swift` (a text view with capsules, TextKit 1). **For Windows and Linux:** set `rename_many.has_dialog`, open the dialog for
  `ShowDialog(RenameMany)`, draw `rename_view()`, `rename_row(n, marked)`, `rename_fields(text)` and `rename_presets()`, answer with `rename_ask`, `rename_go`
  and `rename_cancel`, and show `ShowRenameQuestion` and `ShowRenameInterrupted`. `blaze_pattern::{pieces, join}` turn a pattern into capsules and back.
  **By hand in the macOS 27 test Mac, the same evening:** photos and songs with the first preset, a field added from the list, a capsule's menu, Undo (names back,
  new folders gone), a locked file (`chflags uchg`) with its question, `kill -9` while that question was open, the question at the next start (twice, since
  nobody had answered the first time), and Put Old Names Back. All of it did what it should.
  **Fabio's first round** (seven kinds of disks, 1,130 real kills): no file lost by a crash, and four finds, all fixed the same evening:
  1. After a crash in the middle of a circle, a file whose number, size or time had changed counted as not renamed, because its old name was taken again. Now
     every single rename is noted, and all names on the disk are compared with every point the renaming could have reached (`how_far`). On a share the Mac
     reads the time of a new file differently a moment later, so that isn't rare there. Two whole circles look alike before and after, and only then does the
     file's number decide.
  2. A second Blaze could delete a list that was just being made.
  3. A memory card that's pulled out can say no to a rename that it did. Blaze looks now, and when neither name can be seen it stops, keeps the list, and Undo
     takes either state. It also no longer makes the folder of a drive that's gone.
  4. Memory cards and shares have no rename that refuses a taken name, so two at once could both find it free, and one file was gone. All Blazes of a person
     take turns there now (a lock on the home folder). **Still open, and known:** another program or another computer that takes the same name in the same
     instant. An empty file to reserve the name would close it, but it stays behind when a card is pulled out, which happens far more often.
  **Windows** compiles and passes (Ember, x64). Her dialog is on `ember/rename-many`: Fields is a row of pieces there, since egui's text field has no capsules.
  **Fabio's second round** found nothing wrong with the fixes: 1,080 real kills, 956 double ones (killed again while putting it right), cards pulled out, 3,300 races.
  Left over were only empty folders, which go at the next start now.
  **Not tried:** a file server without file numbers of its own, macOS 15's older exFAT driver, and names that aren't UTF-8 on Linux.
  **The dialog for Windows and Linux** (Ember, `rename_dialog.rs` and `pattern_row.rs`): Fields is a row of small text fields and capsules that behaves as one field.
  Return renames only from a text field or with nothing focused, and never while it repeats, for which the shell passes on winit's own `repeat`. Known: egui's
  text fields show Hebrew from left to right, as everywhere in Blaze there (the list shows it right), there's no Redo in the row, an input method hasn't been
  tried, and Arabic in the list is joined with slightly uneven gaps.
  **The Mac's dialog, Fabio's first look:** Command-Z could reach for the steps of a field that was gone, and Blaze ended. Fixed, as is a held Return.
  **From 10,000 files on a card** (Fabio, the same evening): quitting twice in the middle left 2,532 new names, and nothing knew of it. Now the list stays when
  Blaze goes before the end. A long renaming says how far it is every second, and Esc stops it instead of quitting (not an Undo: the rest would have none).
  While photos are read, the rows of long lists are made anew three times a second and not sixteen.
  **Last look of that day** (Fabio, release build of b9238d91, 10,000 photos): stopping with Esc, Undo of 2,554 names, quitting twice in the middle, the question at the
  next start and all old names back, the smallest window at the screen's edge, and a Hebrew name with a number. All right.
  **Owed:** the owner's own try on the Mac and on Windows, a capsule dragged with a real mouse, typing with an input method on Windows; many folders at once are followed one by one in the viewer.

- 2026-12-29, night · Rowan · `rename-many`: `rename_fields.rs` reads songs' tags, photos and films (`blaze_tags::shot`: the date by the clock of the
  place, else the index in UTC) on four workers. A film has no width and height yet. The owner asked for "a hell of a test suite": every script and
  direction, invisible and hostile signs, tags that look like patterns, paths or commands, patterns that would run forever, one song in fourteen formats
  (`every_format`, needs ffmpeg), and a folder of real files as counts (`real_photos`). They found: a photo could look like another one's Live Photo, and
  FFmpeg's year in WMA, WavPack and TTA wasn't read. Dom's reference of the language runs its ~90 examples through this code. Next: the batch.
- 2026-12-29, evening · Rowan · on the branch `rename-many`: `crates/blaze-pattern` (the language, names a disk takes, the order of renaming) and
  `blaze-app-core/src/rename_many.rs` (from what's typed to one row for each file, with duplicates, companions and the star). The random tests found that with
  Skip a file could get the name of one that then stayed after all; `give` decides anew until nobody is left out. Next: reading the fields on workers,
  then the batch with its Undo and the list for a crash, then the dialog.

- 2026-12-29 · Rowan · plan and mock-ups for the owner. Nothing is built.
- 2026-12-29, late evening · Rowan · `rename-many`: **the owner's first try, and what came of it** (theirs unless it says otherwise):
  1. **The list is a window that holds nothing up** (`rename_many.has_window`, Mac `RenamePanel.swift`, the content in `RenameView.swift`). The core sets no
     `dialog_open` for it and sends no `CloseDialog`: the window goes when `rename_view()` is None. A row that's chosen shows its file (`rename_show`). After any
     command that changed, moved or deleted files the desk begins again with what's left and with what was typed (`rename_window_looks_again`). A second
     Rename gives it other files. What another program does to the files meanwhile is only noticed when the renaming comes to that file, with its question.
  2. **Rename in the File menu,** `Action::Rename` (F2, from the keymap now) and `Action::AdvancedRename`. By the photo a small dialog has its name
     (`DialogKind::NameFile`, `file_to_name`, `name_file`). With checked photos it's about those, and the menu says how many. In Browse it's the blue rows.
  3. **Number adds no space of its own.** The name is exactly what's typed.
  4. **Presets go by the kind of file:** songs, photos and films, and everything else (PDFs, labels, drawings, models, archives). For a mixture those come
     first that every file has something for. Films have date, place and camera, and nothing of a lens.
  5. **The headings sort and rows can be copied** (`rename_order`, `rename_copy`). Sorting never changes a name or a number (Giz). A third click goes
     back to the order that the numbers go by.
  6. The note is a column of its own and says its sentence on a click, too. Nobody had found the tooltip.
  **Later, if the owner wants them:** "Count by" in Number, new names pasted in from a list, title and author of PDFs, "Checked" instead of "Selected" in
  the viewer's menus.
