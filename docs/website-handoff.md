# Blaze Viewer app and website handoff

The app team records changes here. The website team records what it checked in
`../blazeviewer-site/docs/documentation/coverage.md`. Keep both files out of
the published manual. Use the Git history of this file for earlier releases.

## Handoff

**Unreleased · Rowan, Fabio, Armin · Text files, scene art and the menu of kinds (all platforms)**

Not for the site yet, as it isn't in a release. All three systems have it.

- **Text files** open like photos: documents, code, logs, data. Read-only. Select, copy, find (Command-F and Command-G, or Ctrl+F and F3 on Windows and Linux), wrap lines, line numbers, 18 encodings (View > Text). Settings > Text has the font, its
  size, line numbers, wrapping, ligatures, and whether code and data show in folders. Command or Ctrl with + and - changes the size, and with 0 it's the usual one. Up, Down, Page Up, Page Down, Home and End move through the text. Space, Left and Right
  change files, as with photos.
- **Limits worth saying:** colors up to 4 MB, formatted JSON up to 16 MB, Markdown pages up to 2 MB, a text in an archive up to 64 MB, 64 MB for one copy. There's no limit for a plain file on a drive.
- **Markdown** opens as a page (one with more than 50,000 lines or 2,000 pictures only as its source), JSON as its source. Option-Command-U, or Ctrl+U on Windows and Linux, goes between that and the other look. Nothing is fetched: a picture on the web is its name until somebody clicks it.
- **Minified files:** JSON, XML, SVG and CSS whose first lines are far longer than anybody writes open formatted, with a line for each value or tag. Option-Command-U or Ctrl+U shows what's really in the file, and Copy copies what's on the screen. JavaScript and HTML aren't formatted.
- **The background of a text** is the one around photos (Settings > Appearance). On one that makes the words hard to read, such as a middle gray, the theme's own is used. ANSI art keeps its black screen.
- **The switch between Preview and Source** is there for SVG, OpenSCAD, Markdown, JSON, other formatted files and an `.nfo` with color codes. The second side is called Formatted where that's what it is, and a minified SVG has all three. Over a picture it comes while the pointer is near the top and goes when it rests, but not from under the pointer. Over a text it has its own room above the lines. Whoever goes through a folder of SVGs in Source stays in Source until Blaze closes, and a slideshow goes back to the pictures. The key works on all three systems.
- **RAW photos:** the switch says Preview and RAW. Preview is the picture that the camera put in the file, RAW is the developed one, and the last choice is remembered for all of them. The switch shows while the pointer is near the top. Exports and copies take the one that's on the screen. Both are ready while the photo is open, so going back and forth to compare them is quick, on a network drive as well. At 100% the same part of the photo stays in the window. On the Mac the system develops them, so it knows today's cameras. On Windows and Linux it's cameras up to about 2018, and for others a message says that it's the preview
- **Find:** two buttons beside the field, Aa (match case) and .* (regular expression), in text files and on Markdown pages. The signs are those of Advanced Rename. They're off at first and stay as they are until Blaze closes
- **Summaries:** D on a text file asks the model of the Describe tab for a short summary, and the tab says AI Summary, or AI Summary of the Beginning for more than about 4,000 letters. Only when somebody asks, also with auto-describe on. With a model server of one's own the text goes there, and Settings says so. Nothing is saved. Texts under 400 letters aren't summarized, and Ask is for pictures only
- **Captions:** `0001.txt` or `0001.png.txt` beside `0001.png` shows in the Text tab above the words found in the picture, with Copy. Only the first 64 KB, only for a picture somebody has stopped at, and nothing is downloaded for it. Not for PDFs and drawings, whose `.txt` is a document of its own.
- **Ebooks:** EPUB, MOBI, AZW, AZW3, `.prc` when it's a book, and FictionBook (`.fb2`, `.fbz`). For a look into a book, and not a reader for whole novels: no page turning, no bookmarks, no notes. A book shows one part at a time. At its end there are two round arrows, and between them the chapter's name, a line with a piece for each part (or a dot on one line from 31 parts on) and "2 of 12". A click on the line goes to that part, and its name shows while the pointer is there. P shows the book's contents in the left panel, as a third tab beside Folders and Thumbnails, and P again brings back what was there. A page that's only a picture is shown as a photo, with the arrows below it: it fits the window, and all keys for zooming, panning and exporting work. P goes into a comic, whose pages are then pictures as in a CBZ. Page Down goes on past the end of a part and Page Up back. Within one sitting Blaze knows where you were in a book, and nothing of it is saved. Books with a store's lock don't open and say so. Not KFX, and not a few old MOBI files with a rare packing (HUFF/CDIC). Space, Left and Right change files, as everywhere.
- **Connect to Server**, so far on the Mac: the last row of Locations in the file browser, the Go menu, and an address such as `smb://server/share` in the address bar. macOS asks for the name and password, Blaze never sees them, and it keeps no list of servers. Servers nearby are in the same sheet and are only looked for after a click. macOS asks once whether Blaze may look on the local network, and once about files on a network volume. Worth a line in the privacy guide and a step in the file browser's.
- **A card for files that Blaze can't show**, on all three: with All Files on in the file browser, a selected file that isn't a picture, film, song or text shows a card in the viewer with its kind, size and date, what's easily found out about it, and "Open in …" for its usual program. Nothing is opened by selecting. Programs, scripts and files without an ending have no button. Space goes past them. Worth a picture in the file browser's guide.
- **Map Network Drive**, the same on Windows: the last row under This PC in the sidebar, and the Go menu. Windows' own dialog takes the letter, the folder and the password, and Browse then goes to the new drive. A mapped drive is called by its folder now, as "photos (P:)", where it said "Network Drive (P:)" before. One that isn't connected stays in the sidebar in gray with a red cross (it was missing before). A click on it opens a small window that says where it is, with Connect, and Windows asks for the password if it needs one. A pinned folder on such a drive is gray as well. Its list says where the drive is and has a Connect button, which goes straight on to the folder. The same button is there for an address typed into the bar, such as `\\server\share`, when the server wants somebody to sign in. **Pictures of the sidebar on Windows are out of date.** On Linux it's "Connect to Server…": a window with a field for the address and "Connect with Files", which hands the address to the file manager. Shares connected in GNOME's Files are listed among the drives.
- **PDF:** Page Up and Page Down turn the pages once a PDF is open (P). In a folder they still step through folders, over a PDF's first page as well.
- **RTF** opens as a page, with its source as the other side. Pictures in it aren't shown.
- **PICT:** pictures of old Macs on all three systems, also without an ending. Worth a line of its own, as Apple's own programs show many of them blank.
- **Flash video and RealMedia:** .flv, .rm, .rmvb and .ra on all three systems. One that holds only sound plays as a song. On Windows, Flash's Screen Video, a rare format for recorded screens, doesn't play yet, and Blaze says so in a sentence. It plays on the Mac and Linux. Never .swf, and not .ram, which is only a link. Not every RealMedia file with several qualities inside plays.
- **MPEG videos on Windows** (MPEG-1 and MPEG-2 in `.mpg`, `.mpeg` and `.avi`) play with FFmpeg now, as Windows' own reader never answers for some of them. So they are deinterlaced, too,
  and the setting is called **Deinterlace DVDs and MPEG videos automatically** (Settings > Video). It was "Deinterlace DVDs automatically". `.ts`, `.m2ts` and `.mkv` still play with Windows.
- **The still picture of an interlaced video** is deinterlaced on all three, whatever the setting says. A copied frame follows the setting, as the picture on screen does.
- **ANSI art** can be exported as a picture, and its dots stay even.
- **VoiceOver on the Mac** reads a text on past the window, as Narrator does on Windows.
- **Web addresses** in the Text tab are links, in what was read from a photo and in captions. A click opens the browser, and nothing is looked up before that.
- **Describe, Summarize and Read Text** are buttons in their tabs now. **Every picture of an empty Describe or Text tab is out of date.**
- **Advanced Rename** has Match case beside Regular expression, off at first. Before, an expression always counted capitals. **Its pictures and the guide need it.**
- **Open With** lists Blaze for text files on the Mac. It doesn't make itself the default.
- **HTML** shows its source. Open in Web Browser is in View > Text and in the right-click menu.
- **.nfo and FILE_ID.DIZ** are drawn in the letters of a DOS screen, and can still be selected and searched. A ZIP's card shows its FILE_ID.DIZ above the names, where the window has room for at least four of its rows.
- **Scene art:** .ans, .ice, .xb, .idf, .tnd, and .bin or .adf when that's what they are. They count as photos. P plays a piece made of codes as it arrived by modem, at 2,400, 14,400, 28,800 or 56,000 baud (the
  speed keys). It never starts by itself.
- **What shows:** documents always. Code and data in a folder that's mostly text. The captions of photos (0001.png with 0001.txt), subtitles of films and other sidecars only under Other Files.
- **The menu of kinds** takes the place of Viewable Files, All Files and the filter by type in the file browser. A check lists a kind, an eye lets the viewer stop on it, Option-click (Alt+click on Windows and Linux) lists only that kind. The eyes are the
  same as View > Show.
- **Slideshows** pass over text files.
- **Open With on Windows** lists Blaze for text files, under Choose another app, and it never becomes the default by itself. It isn't listed for what Windows runs, installs or mounts when it's double-clicked, such as .bat, .js, .ps1 and .reg, nor for .vb, .pl and a few others that Windows counts among those.
- **Narrator on Windows** reads a text line by line and on past the window, with the headings, links and picture names of a Markdown page, and says how many words Find has found. Not claimed for Linux: nobody has listened with Orca.
- **What differs on Windows and Linux:** the keys above. Code that goes by the folder is "Code & Data (Automatic)" in View > Show, where the Mac has a dash. Copying from a Markdown page gives its words, and on the Mac their look,
  too. On Linux the commands of View > Text are in a menu of their own, Text, as long as a text is open.
- **Guides affected when it ships:** supported formats (ebooks, RTF, PICT), the file browser (its filter menu), Advanced Rename, Text and Describe, shortcuts, settings, slideshow, privacy (what a Markdown page may load). **Pictures:** every picture with the filter menu open. A scene
  piece in a picture needs its author's permission. Fabio has pieces of his own.

**0.12.0 · Rowan · Karaoke, disc images and the archive card (all platforms)**

- **Karaoke (CD+G):** a song with a .cdg or .mcg file (CAVS's packed CD+G) of the same name beside it, in a folder or in an archive. The title is shown before it plays. While it plays, the graphics fill the
  photo's part of the window, with no waveform, and the controls come and go as with a film. Works with any audio format that Blaze plays.
- **A ZIP with exactly one song and its .cdg** is a song in its folder, with its title as its small picture. Rename, Delete and the rest are about the ZIP. A ZIP with more songs
  opens as an archive. Other archive formats open as archives, and karaoke plays inside all of them.
- **Raw rips:** one .bin file with music and graphics. Blaze looks into a .bin to find out. Any other .bin isn't listed.
- **A .cdg alone** plays silently, with a message that it has no sound. Opening the .cdg of a song opens the song.
- **Details** have a Karaoke section: "2,007 damaged pieces, all repaired", "No damage found" or "Can't be checked for damage".
- **Lyrics:** the Transcript tab (W) reads the words from the graphics on the computer itself, nothing leaves it. The Mac uses Apple's text recognition. Lines and verses, a time above each verse, the sung line highlighted, and Copy
  without times. It says that a few words may be wrong. Windows and Linux use a reader of our own that knows the lettering of karaoke discs. If it can read less than 95 percent of a song, the tab says that the
  words can't be read. JD's demo song is one of those, as its font isn't from a karaoke disc, so take pictures of the lyrics on a Mac.
- **Folders inside archives:** Browse shows an open archive like a folder. No file commands in there. A compressed tar shows only what Blaze can open.
- **Disc images:** .iso, and .bin with a disc's raw sectors. Long names (Joliet, Rock Ridge) are used. UDF-only and Mac (HFS) images say that they can't be opened. Music tracks
  on a disc image don't play yet. An image that was only copied in part lists all its files, and a missing one says that it's cut off.
  When another program has replaced an open archive, View Folder and Refresh open the new one, also with Browse closed.
- **Screen readers on Windows** read the questions, Settings, the panels, the playback controls and the lines of a transcript or of lyrics. Not claimed for Linux yet: nobody has listened with Orca.
- **Folder sizes in Browse:** the Size column has them for folders on the computer's own drives, and for folders in an archive. "--" (empty on Windows and Linux) where Blaze doesn't
  look by itself: network drives, discs, folders the Mac guards (Desktop, Documents, Downloads and the like), photo libraries, folders that are only in the cloud, and those that take
  more than a minute. On the Mac, with Full Disk Access given to Blaze, the guarded folders and libraries have their sizes, too. Calculate Size in the right-click menu works for all of them and for several items together. A "+" behind a size, as in "9 KB+", means that some of the folder couldn't be read. Nothing is added up while the list has no room for its Size column. Sizes are kept in memory only. **Pictures:** every list with folders.
- **The archive card** lists what's at the top of an archive, folders first, and grays out what Blaze can't show. Encrypted names are said to be so. One that can't be read says that it may be damaged or still being copied. There's no Open button when Blaze can show nothing in it. **In Browse, one click shows the card,** and Return, P or a double-click opens the archive. TAR.GZ and its relatives keep the plain card.
- **The card of a locked PDF** has a picture now instead of the gray padlock: a PDF page with the padlock of an encrypted archive on its corner. The page is Blaze's own, the same on the Mac, Windows and Linux. The card is taller
  on Windows and Linux for it.
- **Guides affected:** audio, archives, supported formats, PDFs. **Pictures:** every picture with the card of an archive or of a locked PDF. JD's own song "Copilot" (graphics in the public blaze-cdg repo) may be used for a karaoke picture.
- **Checks still owed:** by ear on a real computer, and a real old disc image.

**0.12.0 · Ember · The toolbar on Windows (Windows only)**

- **What changed:** the toolbar is a window of Windows' own now, in the style of Explorer's command bar: Windows 11's icons (Segoe Fluent
  Icons), 48 points from one button to the next, thin lines between the groups, Windows' tooltips. The same buttons in the same order as
  before; the info line's icon is a frame with a strip along its bottom. In a narrow window it leaves out the folder buttons, then rotate,
  then random, then the counter. Linux keeps its toolbar.
- **Screenshots:** every Windows picture that shows the toolbar needs taking again. The icons have changed shape, the strip is wider, and the
  counter and Full Screen are at its right end as before.
- **Accessibility:** Narrator reads each button with its shortcut and says whether a toggle is on; a high-contrast theme's colors are used.
  Worth a line in the accessibility part of the manual.
- **The old toolbar:** `BLAZE_TOOLBAR=egui` brings it back for a comparison until 0.13. Not for the manual.

**0.12.0 · Rowan, Ember · Renaming many files at once (all platforms)**

- **Opening it:** in Browse select several files and choose Rename 12 Files… (right-click, the File menu, F2, or Shift-Return on the Mac). For one file it's
  Advanced Rename… in the same menus. Plain Rename for one file is still the field in the list.
- **Without Browse,** or while the photo has the keys: File > Rename… (F2) asks for the new name of the photo on screen in a small dialog, and Advanced
  Rename… opens the list for it. **Rename 12 Checked Files…** is an item of its own below it (#414), without a key. It's gray for what can't
  be renamed: photos in an archive, pages of a PDF, a photo library.
- **It's a window and holds nothing up:** move it, look at other photos, play a song, delete a file. A click on a row shows that file. A file that's deleted or renamed
  in Blaze meanwhile leaves the list or changes in it. Rename with other files selected gives the window those, and what was typed stays.
- **The headings** (Current name, New name, Note) sort the list, and a third click takes that back. That never changes a name or a number. Selected rows can be copied:
  Command-C or Ctrl+C gives the old and the new name with a tab between, for a spreadsheet. Right-click also has Copy New Names.
- **Number** takes the name exactly as it's typed: "spice" gives spice01, "spice " with a space gives spice 01.
- **The presets go by the files:** four for music, four for photos and videos, and three for everything else, such as PDFs: Date modified Name, Folder Counter, Folder - Name.
- **Four ways:** Replace Text (a `*` is any text, and a box makes it a regular expression), Add Text, Number, and From Metadata with presets.
- **Fields and Pattern** are two views of the same thing. A field is a capsule with a menu: what to do when a file doesn't have it, and the number of digits.
  A dashed capsule may be left out. Add Field… and a typed `%` list all fields, with what the first file has as an example.
- **The list** shows every new name first, with a word under Note where there's something to know (click it, or hover, for the whole sentence): Numbered, Skipped, Shortened, No title, In the cloud, Can't be read.
- **A long one** says how far it is, "Renaming: 2,532 of 10,000. Esc stops.", every second. Esc then stops the renaming and doesn't quit Blaze, and Undo is about the ones
  that were renamed. Whoever quits in the middle, twice, is asked at the next start, as after a crash.
- **Afterwards** one Undo takes all of it back, new folders included if they're empty. If one file can't be renamed, Blaze asks: Skip This File, Try Again, Stop
  Renaming. After a crash in the middle the next start asks once whether to put the old names back or to finish.
- **Privacy, for the page about that:** while it's renaming, and only then, a list with the old and new names is on the disk, so that a crash can be put right. It's
  deleted when the renaming is done.
- The reference of the pattern language is Dom's (`rename-patterns`). Only selected files are renamed. Subfolders come later.

**0.12.0 · Rowan, Fabio, Ember · Browse, a file browser beside the picture (all platforms)**

This is the big one of 0.12.0. It needs a guide of its own, new pictures, and a look at every guide that mentions the Folders panel, Open
Folder, Undo, deleting or moving files.

- **Opening it:** Command-B on the Mac, Ctrl+B on Windows and Linux (Settings > Shortcuts can change it), View > Browse, the first button in
  the toolbar, and Browse Files on the screen with nothing open, which reads Hide Browser while it's open. Open Folder isn't on that screen any more,
  only in the File menu.
- **When it opens by itself:** on a new installation, and later if it was left open: with a folder that somebody opens (Open Folder, a drop, Finder or Explorer, a
  terminal), and when Blaze starts with nothing. Then it begins in Pictures, or in the folder pinned in Settings, never in the last one. A double-clicked
  photo shows just the photo, and Next Folder never opens Browse. Whoever closes it has it closed from then on. Updating from 0.11 changes nothing.
- **The sidebar:** Favorites, Pinned, the drives, and a folder tree. View > Hide Sidebar. Pins are Blaze's own and are never written into Finder
  or Explorer. Favorites are read from the system. The drives are under "This PC" on Windows, "Locations" on the Mac and "Drives" on Linux. On Windows the headings fold (a click), and card
  readers without a card aren't shown.
- **The list and the grid** (no grid on Linux): columns by right-clicking the headings, sizes with Command-Plus and Command-Minus or the slider. On the Mac, the switch between
  the two is at the bottom left of the list, on the slider's line (since 2026-12-31, so pictures with it beside the filter are out of date). On Windows it's at the top.
  Right Arrow opens a folder in the list, Left Arrow closes it. A click shows a photo. Double-click or Return opens a folder.
- **Filter:** Command-F or Ctrl+F by name, and a menu for the types of files. Esc clears it and goes back to the list, where the next Esc closes Blaze.
- **Numbers at the folders:** as many as Browse would list in there, one level down. None for Desktop, Documents, Downloads, other drives, other
  programs' data and cloud folders that aren't downloaded, until somebody has opened them. That's so that no permission question appears because
  of a number. Worth a sentence in the guide, because people will ask.
- **Browse and the viewer:** they go together until somebody goes elsewhere in Browse. Then a button beside View Folder has an eye and says "Go to Viewed", whatever
  is in the viewer, and leads to its folder with the file selected. The tooltip has the file's name. In a very narrow pane it's the eye alone. (Until 2026-12-30 it had the folder's name, so older pictures are out of date.) The same eye marks the photo in the list and the folder in the tree.
  When the photo is inside a folder that's listed, the eye is right after that folder's name.
- **Typing letters in Browse's list** goes to the name that begins with them. Letters within a second belong together, capitals and accents don't count, the same letter again goes
  to the next one, and a space in the middle of a name is part of it. So **bare letters and numbers are no shortcuts while the list has the keys** (its selected rows are blue
  then). What still works there: everything with Command, Ctrl or a function key, Space for the next photo and Backspace for the previous one, + and -, /, Shift-V. Return on a photo gives the keys to the
  photo, as a click on it does. **New shortcut:** Command-K, Ctrl+K on Windows and Linux, for Check, beside V. Every guide that lists shortcuts needs a sentence about it.
- **Combinations for looking at a photo**, beside the bare keys, which stay. Mac: Command with + and - (zoom), 9 (fit), 0 (actual size and back), 8 (crop to fill), R (rotate
  right) and L (rotate left). Windows and Linux: Ctrl with the same keys, and Ctrl+Shift+R for rotate left. They also work while Browse's list has the keys, where + and -
  change the size of the pictures. **End** goes to the last photo (Go > Last Photo). **Ctrl+Q** closes Blaze on Windows and Linux; Esc still does everywhere.
  **Command-Return** (Ctrl+Enter) exports only while the Export panel is open, and no longer opens it: that's E, Shift-Command-E on the Mac and Ctrl+E on Windows and Linux.
  **Quick Sort's keys have changed:** Shift with 1 to 9 and 0 for the first ten folders. It was 1 to 7, and Shift with 1 to 7 for folders 8 to 14. A bare number says "Quick Sort is
  Shift+1 now" where a folder is set up, and files nothing. This is on every system, for folders and for albums. Guides: Quick Sort (text and pictures, also Settings > Quick Sort and the
  folder's right-click menu), Photos library, Keyboard shortcuts. The menus show the combination for zoom, fit, actual size and rotate.
  **Three keys have changed:** Fit is 9 (was 8), Crop to Fill is 8 (was 9), and Recursive is Alt+R on Windows and Linux (was Ctrl+R, still Control-R on the Mac).
  Guides: Keyboard shortcuts, Zoom and Pan, Folders (Recursive), and every place with 8, 9 or Ctrl+R in it.
- **The usual shortcuts on Windows and Linux**, beside the letters, which stay: Ctrl+O, Ctrl+Shift+O, Ctrl+E (Export), Ctrl+I (Show Detailed Info, as Command-I on the Mac), F1 (the shortcuts). The menus show these
  now. The Mac had its own in the menus already. Pictures of Windows menus with a bare O, Shift+O, E, I or / beside a command are out of date.
- **Rename, new:** *Capitals* and *Extension* below the list, for all four ways and by themselves (Common form: .jpeg, .jpe and .jfif to .jpg, .tiff to .tif, .mpeg to .mpg,
  .aiff to .aif; two files with one name never come out the same, one is marked "Still .jpeg"). What Find has found is highlighted in both names. With Regular
  expression on, each ( ) has a color, `\1` is the same as `$1`, and a ? lists the common signs. "Duplicate names" is called "Duplicates" now. On all three systems. On Windows and Linux, a name in Hebrew, Arabic or the like is shown without the colors.
- **The address bar** at the top, in place of the folder's name: a folder icon and the names of the path with narrow chevrons between them, "Users > me > Pictures", and every one is a button (since 2026-12-30
  without the drive's name, so pictures with "Macintosh HD >" are out of date). A click beside them makes a field of it, and the names stay where they are. On Windows and Linux each name is exactly where the field has it, so only the chevrons change. That's how it ships, so pictures of it are fine. A click on one goes
  there. What doesn't fit is a menu behind "…". A click beside the names, Go > Go to Folder… or Shift-Command-G (Windows and Linux: Ctrl+L, Alt+D) makes a field of it. It takes `~`, paths in
  quotation marks, `file:` addresses, `..`, and names in the current folder. The arrows and Tab choose a suggested folder, Return goes there, Esc or a click
  elsewhere leaves. The path to a file opens its folder with that file. While typing, nothing is suggested for folders that macOS asks about or on drives that nobody has opened
  yet, so no question appears in the middle of a word. Nothing that's typed is kept.
- **Viewing:** what's in the viewer and isn't one folder has a row of its own at the top of the sidebar: "Viewing 6 Files", "Viewing 3 Folders", or "Viewing 5 Items"
  for a mixture. It stays there while the sidebar scrolls (it was a heading with an entry before, so older pictures are out of date). A click lists them. The x closes them and
  goes back to the folder from before, in the viewer, too.
- **View Folder / View 3 Folders / View 6 Files / View 5 Items:** the button never has a folder's name in it now. Several folders open together, each with its subfolders if Include
  Subfolders is on.
- **Move 3 Checked Files Here, Copy 3 Checked Files Here:** in the File menu, and by right-clicking an empty part of the list or the grid. They're about the folder that's listed. With a folder
  selected, as right after New Folder, they say "to “Best”" and go there, as they do in the menu of a folder's row. What's been moved or copied isn't checked any more, and Undo brings both back. (On all three systems.)
- **View Folder's tooltip** says what the button loads: "Load everything in this folder into the viewer", or the name of the selected folder. With a photo selected it named the photo.
- **The message after renaming** has a pencil, and the one after New Folder a folder with a plus. Both had the sign for "moved into a folder".
- **The Linux menus say "Show in File Manager"** and "Show Last Export in File Manager". They said File Explorer, which is a program on Windows.
- **Browse on Linux:** the edge between the browser and the picture can be dragged, and Ctrl+click and Shift+click select several rows, as on the Mac and Windows.
- **Several folders viewed together** are rows of the list, open, with their files below. The grid has all of their pictures side by side.
- **Check in the menus** shows Command-K (Ctrl+K on Windows), because that works beside the photo and in the list. V still checks beside the photo, and is in Settings and Help.
- **Checked** (moved on 2026-12-31): a row above the part of the sidebar that scrolls, below Viewing, with the number of checked files and an x that unchecks them all (Undo brings them
  back). It's there while something is checked. New pictures of the sidebar need it there and not in Favorites. The same on Mac, Windows and Linux. It lists them from all folders, with a column that says which. Shift-V leads there,
  and a second time back. Command-A selects them all for a command. The x under the pointer, or Uncheck All, takes the checks away, and Undo brings them back.
  Checks are never saved. Files on disk only: what's checked in an archive, a PDF or the Photos library is in the Thumbnails panel.
- **What the commands mean (changed with task #414, see its entry above):** Rename, Advanced Rename and Delete are about the photo or the highlighted rows, never about
  checked files. Those have commands that name them. The small count in the corner and the bar below the thumbnails have the whole number, with "2 in other folders" below it.
  The panel's own All | Checked shows only those of its folder.
- **Checked and selected are two things.** V checks, the checkmark says so, and it goes along from folder to folder. Selected are the blue rows of one list. Right-click has Check,
  Check 12 Files, and Select Checked Files. **All guides that say "selected" for photos with a checkmark need the new word**, and the pictures of those menus.
- **View Folder** and **Go to Viewed** are beside the filter now, or in a line of their own in a narrow window.
- **New files:** what another program adds, deletes or renames in the listed folder shows up by itself: at once on the Mac and Linux, within about two seconds on Windows. On Windows, a USB stick, card or network drive shows only what Explorer does there, and the rest when Blaze comes to the front. The size of a file that is still being written can be out of date in the list for a while.
- **Progress:** moving, copying or deleting many or large files says how far it is after half a second. Esc stops it, what has arrived stays, and Undo takes
  it back.
- **One large file by Quick Sort key:** the same since 2026-12-30: "Copying to Films: 34%. Esc stops." after half a second, and stopped, "Stopped. (name) wasn't copied", or "stays where it is" for a move. Quitting a second time stops the copy, too, and no half file stays behind.
- **Next Folder on the Mac** goes over folders that macOS asks about: Desktop, Documents, Downloads, Music, Library, cloud drives, other drives. Opened by name they work.
- **Cloud folders:** looking at a photo downloads that one and its two neighbors, not sixty. Holding a key reads ahead as before.
- **Grid or list by key:** Command-1 and Command-2 on the Mac, Ctrl+Shift+2 and Ctrl+Shift+6 on Windows. View > Browse as Grid, Browse as List. They open Browse if
  it's closed. Linux has only the list.
- **Viewing is never saved** and is gone when something else is opened. Back leads to the folder and keeps the row, the x leads back for good.
- **Files and folders:** Rename (F2, on the Mac also Shift-Return), New Folder (Shift-Command-N, Ctrl+Shift+N), dragging, Copy and Paste
  (Option-Command-V moves on the Mac, which has no Cut for files, like Finder; Windows and Linux have Cut), Command-Delete or Delete. With more than one, deleting asks first. Undo brings all of it back, step by step.
  Nothing is replaced or merged: a file whose name is taken becomes `Canoe-1.jpg`, a folder `Trip 2`.
- **On the Mac,** the icon in the title bar can be dragged onto a folder in Browse.
- **Dragging files from Browse to Finder or File Explorer** moves them on the same drive and copies them to another one, as Finder and File Explorer do with their own. Option on the Mac and Ctrl on Windows copy
  instead, and Shift moves on Windows. Bringing them back is up to Finder's or File Explorer's own Undo, not Blaze's. A folder dragged from the sidebar is always copied.
- **Limits to mention:** what other programs change shows up when you come back to Blaze. No Redo yet.
- **Privacy:** which folder Browse was in is not remembered. Your pins, the sidebar, the layout, its sizes and columns, and the order are.
- **Pictures:** on the Mac with macOS 27 in both themes, and on Windows (`PB_SHOT_BROWSE=1` draws the welcome screen with Browse). Made-up files only.

- **Rename, one file:** the small dialog has the name selected and not its ending. Without an ending the file keeps its old one; typing another one that Blaze knows
  changes it (`.jpeg` to `.jpg`).

**0.12.0 · Rowan, Ember, Rafael · Which files a command is about (task #414)**

- **Three words, three things:** the photo you're **viewing**, the rows you've **selected** (blue, in one list), and the files you've **checked** (a checkmark, across folders).
- **Ordinary commands follow the keys.** Rename (F2), Advanced Rename and Delete are about the photo while you view it, and about the blue rows while you're in the list. Checking
  files never changes that. With nothing selected in the list they do nothing and say "Nothing is selected in the file list".
- **Commands for checked files name them and count them:** Rename 12 Checked Files…, Move 12 Checked Files to Trash… (Recycle Bin on Windows), Move or Copy 12 Checked Files Here. They
  include checked files in other folders and those that a filter hides, and they work from the list as well. The first two have no key. Somebody can give them one under Shortcuts.
- **Moving checked files to the Trash asks** when there are several, and when the single one isn't in sight. The three dots in the menu say so beforehand.
  "In sight" means the photo on screen, or a row in the visible part of the list.
- **When the Trash refuses a file,** the photo and the highlighted row stay at it. Mac: a file that's locked in Finder gets the message "A file that's locked in Finder
  can't be changed." for the Trash, for Delete Immediately and for Rename, and no question.
- **A page of a PDF or a photo in an archive** can be checked and viewed, but Rename and Move to Trash are gray for it. The commands for checked files are about files on disk.
- **An example worth having in the guide:** a folder with 100 photos, and a filter that finds 8. While you view a photo, Command-A (Ctrl+A) checks all 100. In the list it selects the
  8, and Command-K (Ctrl+K) then checks those. To view only the 8, choose View, and then Command-A by the photo checks those 8.
- **Correct every guide that says Rename, Move or Delete by the photo act on the checked files.** Pictures of the File menu are out of date, too.

**0.12.0 · Rowan · What goes along with a file (task #411)**

- The rule in one sentence: **Blaze only takes along what you can't see.** In the usual list, moving a photo also moves its `.xmp` file or a Live Photo's video, because those aren't
  listed. With All Files on, everything has its own row, so only what's selected is moved, copied, renamed or deleted.
- Worth a tip in the guide: for a RAW file with edits in an `.xmp`, or for a Live Photo, use the usual list, or select both.

**0.12.0 · Rowan, Ember · Opening other files from the browser (task #411)**

- With All Files on, a double-click or Return on a file that Blaze can't show asks first: "Open “plan.docx” in Pages?", with Open in Pages, Show in Finder and Cancel. It asks because
  the other app may remember what it opened, which Blaze never does.
- Programs, scripts and links are never opened from Blaze. For those there's only Show in Finder.
- Windows has the same question, with Show in File Explorer. Linux names no app and offers Show in File Manager.

**0.12.0 · Rowan · Permanently delete what was trashed in this session (task #412)**

- **File > Permanently Delete 37 Trashed Items… (Shift-Command-Backspace).** Deletes for good what somebody has moved to the Trash in Blaze since it was started. Everything
  else in the Trash stays, whichever program put it there. It's gray while there's nothing.
- It asks first, with the number, the size and a list: each item with its folder, its size and when it went, the oldest at the top. Cancel is what Return and Esc do. There's no Undo for it, and Undo goes on with whatever is left.
- What was brought back isn't in it. Neither is a photo deleted from the Apple Photos library, nor anything from an earlier session: the list is only in memory, and quitting deletes
  nothing.
- An item that was changed, replaced, or taken out of the Trash and put back since then is left alone, and Blaze says so. A Live Photo goes with its video, or both stay.
- Don't call it secure erasure. Windows has it too, without a shortcut, on NTFS and ReFS drives. A file that another program has open stays, and Blaze says how many did.
- A locked item, or a folder with something locked in it, stays whole. On a memory card (exFAT) Blaze can't tell for sure which item is which, so nothing there is offered, and
  it says so.
- There's no command for the whole Trash. If a draft mentions Empty Trash in Blaze, it never shipped.

**0.12.0 · Rowan · A sound for the Trash (Mac)**

- Moving something to the Trash makes the Mac's own sound for that, and undoing it makes another one, as in Finder: once for a command, however many files.
  Delete Immediately has none.
- It follows System Settings > Sound > Play user interface sound effects, and it's off while Blaze is muted. There's no setting of its own. Windows and Linux have no such
  sound.

**0.12.0 · Rowan · A photo library in a folder has a button (Mac)**

- An Apple photo library that's come across as a file (Pictures has one) shows a card. It now has the button Open Photos Library, which opens the
  library that the Photos app uses. The card says that Blaze can't open other photo libraries yet. Before, it named the menu instead.
- Windows and Linux: the card is as it was.

**0.12.0 · Rowan · Undo reaches back into other folders (all platforms)**

- Opening another folder no longer empties the Undo history. Undo takes back the last command wherever it was: deleting, Quick Sort,
  moving or copying selected photos, a saved rotation, and changes in Apple Photos. The open folder and the photo on screen stay, and a
  message says where the photo went, such as: Restored IMG_1.jpg to “Trip”. Edit > Undo names the command beforehand, as it did.
- If the photo belongs to the open folder, or to a subfolder that's shown with it, it's in the list again.
- The history still ends when Blaze is closed.
- Guides: Delete and Undo, Quick Sort (an entry for 0.8.1 below says that changing folders ends the history; that's over).

**0.12.0 · Fabio, Ember · Keys by what they print (all platforms)**

- Every shortcut is the key that prints its letter or sign, on every keyboard, with or without Ctrl or Command: on a French keyboard M
  mutes from the key marked M. Before, a key without Ctrl or Command went by its place on a US keyboard.
- Menus, tooltips, Help and Settings call each key what's printed on it on Windows and the Mac (Ù, ^, Ü); Linux shows the US names.
- Two things people on other keyboards will notice: a key that their keyboard doesn't print and whose place prints another shortcut's
  sign can't be pressed (French: Keyboard Shortcuts, /; German: also Slideshow Slower, ]), so use the menu or give it another key;
  and a single-key shortcut they recorded before may have moved to the key that prints its letter.
- Guides: Keyboard shortcuts (a line for other keyboards). No pictures.

**0.11.2 · Rowan · Which program saved a picture (all platforms)**

- Details has a row "Last saved with" for a PNG or JPEG whose file keeps a history of its saves, as Photoshop, Affinity and GIMP write it.
  A PNG that only names a program has "Software" instead. Most pictures have neither.
- Guides: Details, and where the data of AI images is explained: an editor may leave that data out when it exports a picture, and this row
  shows it. Blaze's own Export leaves it out, too, unless "Generation data" is kept.

**0.11.2 · Fabio, Rowan · Small things on the Mac**

- For a file on a network share, the icon in the title bar appears when the pointer is over the title.
- Settings opens over the photo in the Mac's own full screen.
- Leaving Quick Full Screen no longer slides the window. No pictures needed.
- Quitting waits at most five seconds for changes to a Photos library, and says what wasn't saved or confirmed. Guides: Apple Photos, if it
  says what happens to a rotation when Blaze quits.

**0.11.2 · Fabio · Globe-F and the Mac's own full screen (Mac)**

- Globe-F enters the Mac's own full screen and leaves it, as the View menu shows. F alone is still Quick Full Screen, and it leaves the
  Mac's full screen, too.
- From Quick Full Screen, Globe-F, Control-Command-F and View > Enter Full Screen go straight into the Mac's.
- The Globe key with a letter belongs to macOS (dictation, emoji, Fill and Center), and can't be recorded in Settings > Shortcuts.
- Guides: Shortcuts, Zoom and Pan, and wherever full screen on the Mac is explained. No pictures.

**0.11.2 · Rowan · Chapter times in Details (all platforms)**

- In Details, the time of each chapter is a link: a click goes there. That's for audiobooks, podcasts and albums in one file. Films don't
  list their chapters in Details.
- What plays goes on from there, what's paused stays paused, and what hasn't been played yet starts there. The chapter menu, the waveform and
  the transcript do the same.
- Guides: Audio (Chapters, Audiobooks, and Albums in One File; Read a Song's Details). A picture of Details with chapters would show it.

**0.11.2 · Ember · Where the speech models are kept (Windows)**

- The downloaded speech models and the speech engine are in `%LOCALAPPDATA%\BlazeViewer Data` (`models`, `components`), no longer in
  `%LOCALAPPDATA%\BlazeViewer`. They're moved there by themselves at the first start, and running Setup again keeps them.
  Uninstalling removes them. Guides: Transcripts, if it says where models are kept or how to free the space.

**0.11.2 · Ember and Fabio · Shortcuts on other keyboards (all platforms)**

- With Ctrl (Command or Control on the Mac), a shortcut goes by the letter or punctuation printed on the key: Ctrl+A is the key marked A on a French keyboard. Without
  Ctrl, keys keep their place, so Z and X stay side by side. The digit row and the number pad always keep their place.
- Keyboards without Latin letters (Russian, Greek, Hebrew) use the keys where a US keyboard has the letters.
- Guides: Keyboard shortcuts, if it says anything about other keyboards. No pictures.

**Unreleased · Fabio · Archives from old Macs, StuffIt (all platforms)**

Not for the site yet, as it isn't in a release. Nobody has looked at it in a running app yet: it's tested from the file to the decoded picture.

- `.sit` and `.sea` archives open like a ZIP: what Blaze shows in them is a playlist, and Browse goes into their folders. Nothing is unpacked to a disk.
- `.hqx` (BinHex) opens when there's an archive inside, or one file that Blaze shows, such as a picture somebody mailed in 1996. A `.bin` opens when it's MacBinary around an archive. Blaze finds that out by a look, as for a disc image called `.bin`.
- Old Mac files have no ending, as the Mac knew a file by its type. Inside an archive Blaze goes by that type and shows the file under its name with the ending added: `Sunset` of the type PICT is listed as `Sunset.pict`, a text as `Read Me.txt`. Types it knows this way include pictures (PICT, JPEG, GIF, TIFF, PNG, BMP, Photoshop), text, PDF, QuickTime films, AIFF and WAV.
- An archive that itself has no ending is known as one once somebody opens it in Browse with All Files on, or hands it over. The first time it's dropped on Blaze, its folder opens with the archive's card, and Return goes in.
- The Open dialogs list `.sit`, `.sea` and `.hqx` on all three systems. On the Mac, Finder offers Blaze under Open With for them, never as the default. On Windows, Blaze is offered under Open with, and isn't one of the type's programs.
- Only the data fork is shown. A resource fork never is: fonts, old applications and icons live there, and an archive with nothing else says "Blaze can't show these files. They're in a format that only old Macs used, such as icons or fonts."
- **What isn't read,** each with one sentence in place of the picture or the archive: StuffIt X (`.sitx`), Compact Pro (many `.sea` files are that), DiskDoubler, entries locked with a password, and the ways of packing that few archives used (StuffIt's methods 5, 6, 8 and 14). Of 10,264 files in 1,422 real archives from the nineties and 2000s, 9,844 open, 246 are locked and 165 are packed in a way that isn't read.
- Worth saying on the site: the reader is Blaze's own and was attacked before it went in (fuzzed, and reviewed for archives made to take time or memory). A file inside can't be larger than its kind allows, and no name in an archive can leave the archive.
- Guides: Supported formats (archives), and the old-Mac story if there is to be one page for it. Screenshots: none yet.

**Unreleased · Fabio · Pictures from old Macs, PICT (all platforms)**

Not for the site yet, as it isn't in a release, and drawings are still to come.

- `.pict` and `.pct` files open like any picture on all three systems, with Copy and Export.
- The Open dialogs list them on all three systems. On the Mac, Finder offers Blaze under Open With for `.pict`, `.pct` and files of the type PICT, never as the default: Preview keeps that, though it shows many of them blank.
- Old Macs left most PICT files without an ending. Blaze knows such a file by how it begins, once somebody hands it over: opened by itself, dropped on Blaze, or stopped at in Browse with All Files on. From then on it's one of its folder's pictures for as long as Blaze runs. A folder full of them isn't searched on its own, as listing a folder opens no files. (It comes with the texts without an ending, so it's behind the same switch until those are released.)
- Blaze reads them with its own reader everywhere. On the Mac that's a difference to see: Preview and Quick Look show many old PICT files as a blank white page.
- What's drawn: bitmaps of every depth, pictures in another format inside a PICT (JPEG, PNG, TIFF, and QuickTime's unpacked ones), and drawings: lines, rectangles, ovals, arcs, polygons and regions, with their patterns and colours, cut to the clip's shape. A scan is shown at its own resolution. Drawings look as they did on a Mac's screen, at 72 points to the inch and without smoothing.
- Text is drawn in the font the picture names where the computer has it (Times, Helvetica, Courier, Geneva and Monaco on a Mac), and in one of its kind where not. The first Macs' screen fonts, such as Chicago, exist nowhere now as they were, so a label can be a little wider or narrower than it was. It begins where it did.
- What isn't drawn: pictures packed with old QuickTime video formats (Cinepak, Road Pizza, Animation). Such a file shows what a Mac without that format showed, "QuickTime and a Cinepak decompressor are needed to see this picture", and Details has a row "Not drawn" that names the format. Outlined and shadowed text is drawn plain.
- No screenshots yet.

**Unreleased · Rowan · Brother P-touch labels (all platforms)**

- `.lbx` files open like any picture: in folders, archives and Quick Look (Mac), with sharp zoom, Copy and Export.
- Drawn everywhere: text, pictures, QR codes, the common barcodes (Code 128, Code 39, Codabar, ITF, EAN, UPC, ISBN), Data Matrix, tables, shapes, plain
  borders.
- Drawn where P-touch Editor is installed (Mac, or version 6 on Windows): its fancy borders, clip art and symbols, and its own fonts.
- A date that P-touch Editor sets when it prints shows today, and Details says so in a row called "Date". A fixed date stays as it is.
- Also PDF417, POSTNET, Intelligent Mail and text along a circle or an ellipse.
- Not yet: GS1 DataBar, MaxiCode, MicroPDF417, QR model 1, and text along other curves. Details says which of them a label has, in a row
  called "Not drawn".
- A letter that the label's font doesn't have, such as an ohm sign, is taken from another font, and Details says from which. Chinese, Japanese, Korean,
  Cyrillic, Greek, Thai, Hindi, Hebrew and Arabic work that way too, and emoji are pictures.
- The Text tab and Copy Text take the words, the dates and what's in the codes from the file itself. So they're exact and there at once.
- Open With lists Blaze. P-touch Editor stays the default.
- Guides: Formats, Quick Look. Pictures only of labels made for them.

**Unreleased · Rowan · Zooming into the waveform (all platforms)**

- **In:** the wheel over the waveform (up is closer), a pinch, a swipe up with two fingers, or the **+** and **-** that come with the
  pointer. They're to the right of the waveform, one above the other (side by side when the window is too low for that), and in a narrow window on it. From half of the recording down to 10 seconds.
- **Zoomed in:** the line stays in the middle and the waveform glides by under it, with times below. A click goes to that moment. Dragging the
  waveform, or sliding it with two fingers sideways, moves the moment that's played: the sound follows once it's let go. There's no separate
  view that could be somewhere else than the sound.
- **Out:** the same ways, or a double-tap with two fingers for all of it. The next file starts zoomed out.
- **An arrow and a time, "42:10",** on the left lead back there, for 12 seconds after a jump of at least 5 seconds: on the waveform, on the playback bar, to a chapter or
  from the transcript. Also zoomed out.
- Two fingers do one thing at a time: where they've gone altogether says whether they slide it or zoom, until they leave the trackpad.
- For the waveform and the colored one. The spectrogram can't be zoomed yet. The wheel anywhere else still does what Settings says.
- No new keys. Guides: Audio. **Pictures of a song or a podcast:** one zoomed in would be nice, colored, with someone talking.

**Unreleased · Rowan · Repaired downloads between two versions (all platforms)**

- Whoever has downloaded an optional part (a speech model, the speech engine, the models that tell speakers apart) gets a repaired one
  without waiting for the next version of Blaze. It comes by itself, and counts from the next start.
- **For the Privacy guide:** with such a part on the computer, Blaze asks downloads.blazeviewer.app once a day whether there's a repaired
  one. It's the same server as for updates, and nothing about the person or their files is sent. Without such a part it never asks. On the
  Mac, turning off "Automatically check for updates" stops this, too.
- Only lists that FullSpec Systems has signed count, and every file is checked before it's used.

**0.11.0 · Rowan · Panels that can be read over a white photo (Windows, Linux)**

- **Info panel opacity** in Settings ▸ Appearance is called **Panel opacity** now, as on the Mac. It goes from 50% to 100% and
  starts at **92%** instead of 75%. It counts for the panels, the info line and the toolbar.
- The same number looks more solid than before in the dark theme, and the small gray text there is lighter.
- A value somebody chose is kept (at least 50%). One that was still at a former default, 60% or 75%, becomes 92%.
- Guides: Settings ▸ Appearance names the setting and its 75% for Windows and Linux. With this, both platforms have the same
  sentence. Pictures of Windows and Linux that show a panel over a photo look a little different, so take them with the next round.

**Unreleased · Rowan · Pictures inside an SVG (all platforms)**

- An SVG with a photo or a logo embedded in it shows them now, also when zoomed and exported. Before, they were left out.
- Pictures it links to by a path or an address stay out, as before. Text that isn't turned into outlines isn't drawn either, as before.
- Guides: Formats, if it says anything about SVG. No pictures change.

**Unreleased · Rowan · Playback speed (all platforms)**

- Films, podcasts and songs play at 0.5, 0.75, 1, 1.25, 1.5, 1.75, 2, 2.5, 3 or 4 times their speed, and voices keep their pitch.
- **In the playback bar**, right of the transport: the speed between two arrows. The number is in the accent color when it isn't 1×.
  A click on it opens the list, whose heading is "Speed (double-click for 1×)", and that's how to get back. In a narrow window the
  arrows go first, then the number. The keys and the menu still work then.
- **Keys:** **<** and **>** (Shift with the comma and the period), the keys that step a frame without Shift. They can be changed
  in Settings ▸ Shortcuts, where "Play at normal speed" can have one, too.
- **Playback ▸ Speed** on the Mac and Windows has Slower, Faster and the list. On Linux the menu has Slower and Faster.
- **The next file:** the speed stays for films, podcasts and audiobooks until it's changed or Blaze quits, and it's never saved.
  A song always starts at 1×. Blaze knows a podcast or an audiobook by its genre, or by the name .m4b. Live Photos always play at 1×.
- Above 1× the picture leaves out frames that nobody would see. A film that's too much for the computer shows fewer pictures and
  stays with the sound.
- The time in the bar is the film's own, so an hour stays an hour.
- Guides: Video, Audio, Shortcuts. **Every picture that shows the playback bar changes**, so wait for the audio pictures and take them
  together.

**Unreleased · Rowan · Opening from a slow drive (all platforms)**

- The window no longer stands still while a slow drive or a share says what's there. The small note at the top that says
  "Scanning Photos" says **"Opening photo.jpg"** before that, without a count. Its Cancel ends it, and what was open stays open.
- If the drive gives up or files are gone, what was open stays, and a message says so: "Couldn't find “photo.jpg”", or "Couldn't find 2 of the
  5 files" while the others open.
- Guides: nothing has to change. If one says that a slow share freezes Blaze, take that out.

**Unreleased · Rowan · Which photos are shared (Mac)**

- With the Apple Photos library open, a photo in the iCloud **Shared Library** has two small people in the info line, before the Live
  Photo mark, and Details ▸ Photo has a row **Library: Shared**. The person's own photos have neither.
- Tried on macOS 27.2. Apple has no official way for an app to ask, so another version of macOS may show nothing.
- Guide: Apple Photos, one sentence. A picture isn't needed.

**Unreleased · Rowan · Bit rate on the audio card (all platforms)**

- The card's **Format** row has the bit rate now: "MP3, 128 kbps CBR, 44.1 kHz, stereo". CBR, ABR or VBR is said for MP3, and VBR for
  Vorbis, Opus, Speex and Musepack. Others have the rate alone, and WAV and AIFF don't, since it says nothing there. "about" is for
  files that don't say their rate.
- Details ▸ Bitrate has the same words. It said "245 kbps, variable" before.
- **Pictures of a card change**: take them again.

**Unreleased · Rowan · Quick Look for music (Mac)**

- Space on a song in Finder **plays it**, for the kinds macOS can't play itself. That's the tracker modules (MOD, XM, IT, S3M, MPTM,
  MO3, MTM, 669, MED, OKT, STM, ULT and rarer ones), APE, WavPack, Musepack, TTA, TAK, Shorten, DSD, DTS, TrueHD, GSM, VOC, RF64, MKA
  and WebA. MP3, AAC, FLAC, WAV, AIFF, WMA, AC-3, Ogg and Opus stay with macOS's own preview.
- It starts by itself in the Quick Look window, as macOS does it. In Finder's column and gallery views it waits for the Play button.
- Modules: notes, channel levels, sample and instrument names, the author's message. Other songs: cover or card, facts. Both have a
  waveform that can be clicked. No speed control, no volume.
- A cover that's a separate file in the folder isn't shown there: macOS lets a preview read only the file itself.
- It's a **second extension** in System Settings ▸ General ▸ Login Items & Extensions ▸ Quick Look, also called Blaze Viewer. macOS
  switches it on once the new version of Blaze has been opened.
- Guides: Quick Look, Audio. Pictures: a module and a song with a cover, on macOS 27.

**Unreleased · Rowan and Ember · Subtitles from speech (Mac with macOS 26 or later for now)**

- **Settings ▸ Playback ▸ Automatic transcription**, off at first. It covers videos without subtitles, podcasts, audiobooks and recordings
  of 10 minutes or more. Turning it on also turns subtitles on. Songs are left alone.
- For a video without subtitles: **C**. It's also in the subtitle menu as **Transcribed (English)**, at the end. C holds for the next videos
  until Blaze is quit: a video that has its own subtitles shows those, and the others are transcribed. For one recording: **C**, or the subtitle button in the bar,
  which only podcasts and long recordings have. The words are between the cover and the waveform.
- **Windows x64 (Ember):** Settings ▸ Playback ▸ **Transcription Models** lists Parakeet v3 (356 MB, quick on any PC) and Whisper
  Turbo (574 MB, uses the graphics card), with Download, Cancel, Use and Remove. The engine (5 MB, plus 12 MB for the graphics card)
  downloads with the model from downloads.blazeviewer.app, the model from Hugging Face; nothing is in the installer. The Transcript
  tab is **W** there too. With Whisper downloaded, the same card has **Skip music and silence** (off by default): Whisper listens
  for voices first and writes nothing over music or silence, but leaves out singing in videos and podcasts; songs keep their
  lyrics either way. Windows ARM64 and Linux follow; please wait with Windows pictures until JD has tried a real download.

**Unreleased · Rowan · The Transcript tab (Mac for now)**

- Videos and recordings have a fourth, or second, tab in the sidebar: **Transcript**. A video that has
  subtitles as text, inside or beside it, shows those, on any Mac. Everything else is written down by Apple's engine on the Mac itself,
  which needs macOS 26 or later. Nothing is sent anywhere, and nothing is saved. Songs and podcasts have the tabs Details and Transcript.
- A video in an archive has to play first: until then the tab says **Play this video to see its transcript**. Text subtitles inside such a
  video now show on screen as well, on every platform. In `archives.md`, drop any word that only separate subtitle files work there.
- Videos in Apple Photos can be transcribed too. One that's only in iCloud has to play first, as in an archive. Then Blaze streams it a
  second time in the smallest size, about 9 MB a minute in the one we measured, and the tab says **Getting this video from iCloud…** until
  that begins. With Automatic transcription, that follows Photos from iCloud in Settings, and slideshows never do it.
- **Fixed on the Mac:** subtitles inside an MP4 or MOV follow **C**, the subtitle menu and Subtitle Appearance, like those in an MKV. With
  subtitles off, only the ones for signs and foreign words remain. If a guide says that macOS draws them, please correct it.
- **Tell Speakers Apart**, in the menu at the bottom right: each paragraph has its speaker above it in color, "Speaker 1", "Speaker 2",
  numbered as they first speak. A click on a name, or on the pencil beside it, changes it in the whole recording (the pencil is always there
  while it's a number, and later when the pointer is on the name): Return keeps it, Esc doesn't, and an empty one is the
  number again. Names are forgotten with the transcript when the folder is left. Off until it's switched on, then on for every recording.
  A recording with one voice has no names. Copy has the names too.
  - While it listens, a small circle at the bottom left fills up beside "Telling speakers apart…". If there's one voice only, the line
    says "All transcribed, only one voice" in the end.
  - The first time the menu says **Tell Speakers Apart (20 MB)…** and downloads two models from Hugging Face. That's the only thing it uses the
    internet for. For the Privacy guide: the sound and the voices never leave the Mac, and nothing about a voice is saved.
  - It's good with a podcast of three, and can be wrong when people talk over each other or say very little. Please don't promise more.
- **W** opens and closes it (Playback ▸ Transcript). On a song, so does T. New in Shortcuts, under the playback keys.
- Paragraphs with their times, chapters as headings. A click on a word goes there. The spoken sentence is marked and kept in sight.
  After scrolling away, **Back to 24:10** leads back.
- **⌘F** searches: a list of the places by chapter, ↑ and ↓ to choose, Return to go there, Esc to leave.
- The menu at the bottom right has the video's subtitles and the languages for speech. macOS downloads another one only when it's chosen there.

**Unreleased · Ember and Rowan · Play Folder (all platforms)**

- **Playback ▸ Play Folder**, a checked item under Play/Pause, off by default and remembered. Nothing on the playback controls.
  No default key; one can be given in Settings ▸ Shortcuts ("Play folder").
- With it on, when a song or recording has **played to its end**, the next audio file in the folder starts and the view moves to
  it, as if Right had been pressed. Photos, videos and hidden files are passed over. After a random step (X) it follows the random
  order. It stops at the end of the folder; it doesn't start over, unlike a slideshow.
- A seek to the very end, a failure or moving on by hand doesn't start the next one. While it
  plays, **moving on by hand keeps the music going**: Next, Previous and Random (keys, menu and the bar's buttons) go to a song, past
  photos and videos, and a click on a song in Thumbnails plays it. A click on a photo, or moving on while it's paused, is as before.
- Each song starts at normal speed. A long recording, a podcast or an audiobook starts where it was left.
- A moment of silence between songs for now; songs that run into each other (gapless) come later.
- Guide: Audio. A picture of the Playback menu changes.

**Unreleased · Ember · The sound follows the output (Windows)**

- When the output goes away (headphones unplugged, a USB or Bluetooth device turned off) or Windows makes another one the default
  (headphones plugged in), a song or a film's sound goes on there from where it was, at the same speed and volume. Paused, it stays
  paused and plays on the new output. A film's picture carries on meanwhile; the change takes a few milliseconds on Gremlin.
- With no output at all for 5 seconds, a song says there's no audio output and a film plays on without sound. **P goes on from
  where the song was**, on all three systems.
- The Mac does this for films already; for songs it hasn't been tried. Linux leaves it to PulseAudio or PipeWire.
- Guides: Audio and Video could say it in a sentence. No pictures change.

**Unreleased · Rowan · Settings ▸ Video is now Settings ▸ Playback (all platforms)**

- The tab has a new name and keeps its film icon and its place. Everything that was in it is still there.
- Its first group, which was called Playback, is **Video** now (deinterlacing, Night mode, next episode). **Show audio as** has a group
  of its own, **Audio**. The subtitle group **Appearance** is called **Subtitle Appearance** now.
- Every mention of "Settings ▸ Video" in the guides changes, and so do pictures that show the row of tabs. Keep the address of the
  help page or redirect it, since Blaze 0.10 and older link to it.

**Unreleased · Rowan and Ember · Audio files (all platforms)**

The largest news of the next release. It needs a guide of its own.

- **What it looks like:** a song's cover, with its waveform under it: a line for every pixel, with the peaks in a softer color
  behind the loudness. Without a cover there's a card with the title, artist,
  album, format and length. Tracks in Thumbnails have a small waveform mark.
- **Playing:** **P** starts it, the way it starts a video, and Space pauses it. The bar, volume, M and the Play/Pause media key work
  as for a video. Unlike a video's, a song's bar stays on screen, playing or paused, in the window and in full screen. **Tab** hides it
  with the panels, and brings it back. Clicking the waveform goes to that place, and starts the song there if it isn't playing yet. The music stops when you go to another file.
- **Going on where you left off:** a podcast, an audiobook or any recording of 10 minutes or more starts again where it was left,
  2 seconds earlier, as films do. Shorter songs start at the beginning. The place is kept in memory until Blaze quits,
  also while other folders are opened, and never saved. That's new for films as well: they forgot it with the folder until 0.10.
- **A song's bar is there before it plays,** at 0:00 with a Play button. Space and the arrow keys go on to the next item until then.
- **Back at something left partway,** a film or a recording is shown as if it were paused there: the bar with the place and a Play
  button, the played part of the waveform, and a film's picture from that moment instead of its poster. Space and the arrow keys
  still go on to the next item. **P** or the Play button goes on from there, and only then does Space pause it. Films in archives,
  in a photo library and on discs still show their poster.
- **Settings ▸ Playback ▸ Show audio as:** Waveform (default), Colored waveform, Spectrogram or None. A colored waveform has the
  same shape, and its color says how high the music sounds there: red for a deep bass, over orange, yellow, green and blue to
  violet. So a chorus, a break or a change of speaker can be seen. What was already played is dimmed. With None, only the cover
  or card is there, in the middle, and Blaze doesn't read the whole file for a picture.
- **The current title:** in a file with several chapters or tracks, the one that's playing is named under the waveform, with its
  place: "3 of 9  Street Lamps Blur Into a Line". It follows the knob while you drag, and stays while it's paused. Chapters
  without a title show none.
- **Chapters** of audiobooks (M4B) and podcasts (MP3, M4A), with their pictures while they play. A **cue sheet** beside an
  album in one file gives it its songs. An Ogg file made of several songs has them as chapters.
- **Details:** tags, audio format, bitrate, ReplayGain, embedded pictures, chapters and lyrics. Text and Describe work on the
  cover.
- **View ▸ Show ▸ Audio Files**, on by default. Slideshows pass over songs. Quick Sort takes a song's lyrics file (.lrc) and
  cue sheet along.
- **Formats:** the changelog has the list. FFmpeg's decoders do all of it, on every platform.
- **Tracker modules** (MOD, XM, IT, S3M, MPTM, MO3 and about 20 rarer kinds) play like any other song. Details adds the author's
  message, the instrument and sample names with their greetings, the tracker, channels and patterns.
  Its card is small, with the title, format, length and the file with its folders (cut off on the left if it's long), and **the notes** are between it and the waveform. They wait on
  the first row and go by while it plays. The highlighted row is the one that's heard. Over each channel is a bar for how loud it is. With many channels, or in a
  narrow window, each shows only note and instrument, or only the note. In a low window the small card goes, and then the notes.
  After the end they stay on the last row.
- **A file's length** is a guess in some MP3 and AAC files. Details says "about 45:23" until Blaze has read all of it.
- **Privacy:** nothing about what was played is kept, and nothing is looked up online.
- **Opening from Finder, Explorer or a file manager:** Blaze offers itself for audio files and doesn't replace
  the app that opens them now. Where no app does, macOS picks Blaze: on a new Mac that's FLAC, Ogg, Opus and WMA, among others.
- Guides: a new one for audio, plus Video (the settings tab), Shortcuts, Folders (View ▸ Show), Quick Sort, Archives and the list
  of formats. Screenshots affected: Settings ▸ Playback, and the open View ▸ Show submenu.

**Unreleased · Rowan and Ember · View ▸ Show (all platforms)**

- A new submenu, **View ▸ Show**, says what a folder shows besides photos and videos: **Archives** and **Audio Files**. The Mac had
  no switch for archives before. On Windows and Linux it was View ▸ Show Archives.
- Guides: Archives, Folders, and the menu names in Shortcuts. No screenshot shows the open View menu.

**Unreleased · Ember · Wider key fields in Settings ▸ Shortcuts (Windows, Linux)**

- The key fields are a little wider, so the column of keys and Add buttons lines up. Previous and Next Chapter
  (Ctrl+Shift+Left and Right) and Export's Ctrl+Num Enter are still wider than the rest.
- Number pad keys read **Num -**, **Num +**, **Num 7**, **Num Enter**, as they already did on the Mac, in Settings, the menus
  and tooltips. The saved keymap keeps the full names, so nobody's shortcuts change.
- Screenshot affected: `features/windows/shortcuts.webp`.

**Unreleased · Rowan · Videos and Live Photos in slideshows (all platforms)**

- **Settings ▸ General ▸ Play videos and Live Photos in slideshows**, under Slideshow interval, off by default. Off, everything goes by
  as a picture, as before.
- A video plays to its end, however long, and the next slide follows at once. A Live Photo plays, then its photo shows for the
  interval. An animated image, or a Live Photo set to Loop or Bounce, shows for the interval and at least once through, at most
  about a minute.
- **Space** goes on to the next slide, also during a video the slideshow started. **P** pauses the video, and the slideshow with it.
- Nothing holds it up: a video that isn't moving after 6 seconds makes way, without a message. Sound follows Mute (M).
- Photos library (Mac): the next slide's video starts loading while the slide before it is up. An hour after the last key, click or movement, no more videos are fetched from iCloud. Those already on the Mac
  still play. The same goes for Conserve disk space, Low Data Mode and a nearly full disk.
- **The slideshow button in the toolbar fills from the left** as the slide goes by. For a video it shows how far the video is, and it
  stands still while that's paused. Not with an interval under 2 seconds. On the Mac the color is the system's: the accent color, or
  gray before macOS 26 and in a background window.
- Screenshots affected: Settings ▸ General, and any of the toolbar with a slideshow running.

**Unreleased · Rowan · Why Apple's on-device model isn't ready (Mac only)**

- Settings ▸ AI and the Describe panel used to say "still downloading" whenever macOS said "not ready". Now they say that this Mac
  can run the model, and what's in the way:
  - "Siri is set to English (United States) and your Mac to English (Canada), and Apple Intelligence needs them to match. Change
    Siri's language in System Settings ▸ Siri."
  - A Mac language that the model doesn't know is named.
  - Otherwise macOS may still be downloading it, and System Settings ▸ Siri shows if something's missing.
- **System Settings ▸ Siri** in these messages is a link to that page, in Settings and in the panel.
- **D or a question before the model is ready isn't lost.** The panel adds "Your description starts by itself once the model is ready."
  (or "Your answer comes by itself…"), with a spinner while nothing but the download is missing. Going to another photo, closing the
  panel or choosing another backend calls it off. Nothing else gets described by itself.
- The line in Settings ▸ AI has the same spinner and changes by itself.
- Windows and Linux: the Ask window says **Ctrl+Enter to ask**. It said ⌘Enter, though Ctrl+Enter always worked.
- Worth a line in the guide on setting up a vision model: **Siri and the Mac need the same language, region included**. English (Canada)
  and English (United States) don't match. Apple's requirements: support.apple.com/121115.
- No screenshots affected.

**Unreleased · Rowan · Describe and Ask in the Photos library (Mac only)**

- **D** and **Ask About Image** work on the library's photos and videos, with the settings in Settings ▸ AI. With Apple's
  on-device model nothing leaves the Mac. With a model server, that server gets a smaller copy of the picture.
- A video is described as it looks on screen, so pause it at the frame you mean. One you haven't played is described by its still
  picture. A Live Photo that's playing works like a video.
- A photo that's only in iCloud needs an internet connection, but its original isn't downloaded for this. If the picture doesn't come,
  the panel says "Couldn't load this photo. Check your internet connection and try again."
- **Auto-describe doesn't apply in the library.** Press D for each photo or video.
- No screenshots affected.

**Unreleased · Rowan · The Apple Photos library (Mac only)**

The largest news of the next release. It needs a guide of its own, and a place on the home page.

- **Opening:** File ▸ Open Photos Library (⌥⌘O), or the button on the blank window. macOS asks for access once.
  After "Don't Allow", trying again leads to System Settings ▸ Privacy & Security ▸ Photos. It's the library that
  Photos uses. Other `.photoslibrary` files show a card. Windows and Linux can't open any.
- **Finding your way:** the Albums panel has All Photos, Favorites, your albums and folders, and media types. ⌘← and ⌘→ go
  from album to album, and Open Parent (**All Photos** in the Go menu) shows the photo among all the others. **Home**, or the
  small arrow beside the open album, goes to the newest photo.
- **The order:** All Photos, Favorites and the media types go from oldest to newest, like in Apple's Photos, and open at the newest
  photo. Space goes forward in time, ⌫ back. Past the newest photo comes the oldest, with a message: "Now at the oldest photo. ⌫ goes
  back to the newest." Albums keep the order from Photos and start at their first photo.
- **Dates:** ⌘G takes a date or time as people write it: "aug 24 2019 3pm", "last summer", "2 years ago". ⌥⌘← and ⌥⌘→ go
  month by month. Times are local to where the photo was taken. Places come from a list inside the app (GeoNames),
  so nothing is sent anywhere.
- **What plays:** videos (edited, slow-motion and so on, as in Photos), Live Photos, and animated images. A Live Photo set to
  **Loop or Bounce** in Photos repeats until P. In a folder it can't: an exported copy doesn't say so.
- **iCloud:** a small picture shows at once, the original after about half a second on a photo. Photos keeps what it
  downloads. Say this plainly: 1,000 photos you stop at are about 4 GB. **Settings ▸ General ▸ Photos from
  iCloud**: Conserve disk space, Automatic, Full quality. Under 16 GB free, nothing is downloaded for browsing.
- **Changing it:** only on a command. Number keys (Quick Sort) add to albums, and Add to Album lists them all. Also Favorite and
  Remove from Album. The **+** beside Albums makes an empty album, and a right-click on an album offers Rename, Quick Sort
  Key and New Album (New Album and Rename Album are in the File menu too). Undo works for all of these. After undoing a new
  album, macOS asks before it goes.
- **Right-click in the Folders panel** (Mac and Windows, not just for libraries): Show in Finder or Show in File Explorer, Copy
  Path and Quick Sort Key. Choosing the key that's checked takes it away. Linux doesn't have this menu yet.
- **Deleting, in words nobody can misread:** ⌘⌫ in an album only takes the photo out of that album. In All Photos and
  Favorites it deletes from the library, and in an album that's **⌥⌘⌫**. macOS asks. With iCloud Photos the photo goes from every
  device, and in an iCloud Shared Photo Library for everyone in it. Blaze can't tell shared photos from
  one's own, and can't undo a deletion. Photos ▸ Recently Deleted keeps it for about 30 days. A burst shows as one photo.
  Its thumbnail has a mark with the number of photos, and Details says "Burst of 30". Deleting it deletes the whole burst, and
  Blaze's message and macOS's question both give the number.
- **Looking through a burst:** a short "Open Burst" hint shows on one, and **P** or **Enter** goes in, at the photo that was on screen.
  Inside, the photos run in the order they were taken, so holding an arrow key plays them. **P** again, or ⌘↑ (in the
  Go menu with the album's name), goes back. In there each photo is one of its own: Favorite, Add to Album, Save Rotation, Copy, Export and Delete are about that
  one only. The exception is the photo that stands for the burst: deleting that deletes all of them, and macOS says how many.
- **Photos picked in a burst** (Make a Selection in Photos) are the odd ones, and that's Photos' doing. They stand beside the burst in
  All Photos. When the burst is deleted, they stay as ordinary photos. Deleting a picked one only takes that mark away the
  first time, whatever macOS's question says. The second time deletes it. Blaze looks afterwards and says which it was.
- **Save Rotation** (Command-S) works in the library: R to rotate, then save. It's an edit in Photos, which keeps the
  original (Image ▸ Revert to Original there), and one Undo in Blaze. HDR, Live Photos and camera data survive.
  Not for photos that were edited in Photos, RAW, spatial or animated ones, or videos: Blaze says why. Like
  any edit it reaches every device, and everyone in a Shared Library.
- **By itself:** photos that arrive join with the next step. One that was edited in Photos needs View ▸ Refresh.
- **Privacy guide:** Blaze keeps no list of what was viewed, and no copies. Photos' own downloads stay with Photos. Hidden photos
  are never shown.
- **Not yet:** search, Shared Albums, copying or exporting a library's videos, AI descriptions, moving
  albums into another order. A **Shared Album** isn't the **Shared Library**: the Shared Library's photos are among
  all the others in Blaze, and Shared Albums don't show at all.
- Pictures: the library with the Albums panel, Go to Date/Time, the bar for selected photos. Only with test
  photos, never someone's own library.

**Unreleased · Rowan · The ends of a folder (all platforms)**

- Next after the last photo still leads to the first, and Previous from the first to the last. Now a short message says so: "Back to
  the beginning" or "Jumped to the end". Not with three photos or fewer, and not in a slideshow.

**Unreleased · Rowan · Selecting photos (all platforms)**

- **V** selects the photo on screen or takes it out.
- A thumbnail shows a circle in its top right corner when the pointer is over it, to click.
  **Shift-click** selects everything from the last click to this one.
- **The count** in the window's top right corner: a circle and a number, while photos are selected. The circle is for the photo on
  screen, like the one on its thumbnail: a click selects it or takes it out, same as V. It's filled with the accent color (blue on
  most Macs, orange on Windows and Linux) when the photo is selected. A click on the number opens the selected ones in the Thumbnails
  panel. Under the pointer an X comes up to the left for Deselect All, and a label underneath says what a click does. One Undo
  brings the selection back. The count isn't there while the panel shows the selected ones, in a slideshow, or with the
  panels hidden (Tab). Then a small colored check alone marks a selected photo.
- **Select All** (⌘A, Ctrl+A; Edit menu) selects everything in the open folder, archive or album. A message says
  how many. While a large folder is still being read, the rest joins. In a text field, the key selects the text.
- **All | Selected** at the top of the Thumbnails panel, also **Shift+V**. While it shows Selected, Next,
  Previous, Random and the slideshow go through those only.
- At the panel's foot: how many, **Deselect** (⇧⌘A, Ctrl+Shift+A), **Move to…** with the Quick Sort folders
  (a slot set to Copy copies; the button reads **Copy to…** when every slot that's set copies), and
  **Trash** (**Delete** on Windows and Linux). One Undo takes the whole command back, and the photos are
  selected again. On a drive without a Recycle Bin (Windows), Delete asks first and nothing moves until
  the answer.
- Also in the menus: Edit ▸ Select, Show Selected, Deselect All, and File ▸ Move Selected To (not in the
  Linux menu bar) and Move Selected to Trash (Delete Selected on Windows and Linux).
- Every other key still acts on the photo on screen only. Say so plainly: Delete deletes one photo.
- Files can be moved and deleted, photos inside an archive or pages of a PDF can only be selected.
- Kept for each folder until Blaze quits, never saved. The Privacy guide can say that.
- With five or more selected, counting other folders too, Blaze asks before it quits: **Keep Browsing**
  (Return and Esc) or **Quit**.
- Guides: Thumbnails or a new Selecting guide, Quick Sort, Delete and Undo, Shortcuts. New pictures of
  the Thumbnails panel, Mac and Windows. Exporting several at once doesn't exist yet.

**Unreleased · Rowan, Ember · Dates while moving fast (all platforms)**

- While someone holds a key to race through photos, the date goes by in the info line's place, with the
  time in small type under it. Also in a very fast slideshow, or when tapping four photos in a second.
  It goes a second after the last one, and the info line comes back.
- It's the date the photo was taken (EXIF), or else when its file was last changed.
- **Settings ▸ General ▸ Navigation ▸ Dates while moving fast**: Off, System format (the default, with
  the system's 12 or 24 hours), 2019-08-24, Aug 24, 2019 and 24 Aug 2019. On Windows the card is
  called Navigation Feel, and System format follows the short date and time in Windows' region
  settings. On Linux, System format is 2019-08-24 with 24 hours.
- Guides: Browsing, Settings. One picture taken while holding a key would explain it best.

**Unreleased · Rowan · Home (all platforms)**

- **Home** goes to the first photo of the folder or archive, or to the first page of a PDF (**Go ▸ First Photo**). The key
  is new in the shortcuts list and can be changed in Settings ▸ Shortcuts, under Navigation. A MacBook has no
  Home key: it's fn and the Left Arrow key. In a photo library it goes to the newest photo, which belongs to the library's own notes.

**Unreleased · Rowan · Refresh (all platforms)**

- **View ▸ Refresh** reads the open folder again: new files appear, and deleted or changed ones are brought up to
  date. The photo on screen and the selection stay. Keys: **F5**, and on a Mac also **⌥⌘R**.
- Archives, PDFs, discs and files picked by hand can't be refreshed, and Blaze says so.
- Guides: Browsing folders, Shortcuts. No screenshot needed.

**Unreleased · Rowan · Apple photo libraries stay closed (all platforms)**

- A `.photoslibrary` (or an iPhoto or Aperture library) shows as one item with a card. On Windows and
  Linux it says "Blaze Viewer doesn't support Apple photo libraries yet.", and on the Mac how to open one's
  own library. Before, a folder scan went
  inside, showed the library's internal files, and on the Mac made macOS ask for access
  to every photo.
- Opened directly, the library shows in its folder, like a file. It isn't in the folder list.
- Delete, Quick Sort moves and Save Rotation refuse for a file inside a library, however
  it was opened. Copying one out with Quick Sort still works.
- Guides: Opening files could say this in a sentence. No screenshot needed.

**Unreleased · Rowan · Blank window (all platforms)**

- The keys for **Next** and **Previous** moved to the bottom of the blank window, under a
  **Navigation** heading, each key before its word. The Mac spells out **Delete**
  there instead of showing its symbol. A message takes their place while it shows.
- The website shows 0.9.1, so its pictures of the blank window stay as they are until
  the next release. Both need retaking then, Mac and Windows.

**Unreleased · Rowan · Copying an animation copies all of it (Mac and Windows)**

- **Copy** on an animated GIF or PNG puts the whole animation on the clipboard, with the frame on screen beside it for apps
  that can't show one. Which of the two an app takes is up to the app. The message says "Copied animation".
- Comments and camera data in the file are left out, as from any photo. When it's rotated, or a WebP, it's one frame as before.
- For one frame, pause and **Export**.
- **Windows:** GIFs only, and an animated PNG copies its frame. Word pastes the whole GIF (tried). Edge still pastes one frame, and
  so should other browsers, Teams and the new Outlook, which weren't tried. Linux copies the frame.
- Guide: Copy and Reveal.

**0.9.1 is released (December 22).** The app is tagged `v0.9.1` at `1f1fbd3b`. The
site is live at `7b15b0a`, with the text and the new Mac and Windows pictures. Every
entry below marked Unreleased, down to the 0.9.0 ones, shipped in it.

**Unreleased · Rowan · A folder of discs (all platforms)**

- Opening a folder that holds DVD or Blu-ray folders shows the discs. Before, it
  looked empty. A film is one item. A disc of episodes shows each episode, and a
  bonus disc each title. Space, Backspace, X and Z move between them, P plays.
- Opening one disc's own folder still shows its title menu, extras and artwork.
- With subfolders included, discs are found at any depth, and other photos and
  videos follow them. A folder with files of its own at the top is treated as an
  ordinary one, and its subfolders aren't searched for discs.
- Next Folder and Previous Folder stop at discs too.
- Guides: DVD and Blu-ray say to open the disc's own folder. Its parent works now.

**Unreleased · Rowan · Copy leaves the original file out (Mac and Windows)**

- **Copy** puts only the picture on the clipboard. Before, the original file went
  along, with its location, camera details and other metadata, and some apps
  pasted that instead of the picture.
- After copying a photo, Blaze asks "Include all info from the original photo?"
  **Image Only** is the default, **Complete Original File** copies the photo again
  with its file, and closing the question leaves the copy as it is. **Remember my
  choice** works as in the Esc question: without it, the next Copy asks again.
  The setting is **Settings > General > Copying a photo** (Ask first, Image only,
  Complete original file).
- Linux has always copied only the picture. It has no question and no setting.
- Frames of a video and PDF pages never had a file to include, so nothing asks.
- Guides: Copy and Reveal and the Privacy guide both warn that Copy can include
  the original file. That's now only true for people who choose it. Settings
  needs the new row.

**Unreleased · Rowan · Arrows, Enter, Random and Previous Random (all platforms)**

- **Left** and **Right** go to the previous or next photo when there's nothing to
  pan sideways, and holding one blazes, like Space. Zoomed in, they pan and stop
  at the edge. They still seek a video, playing, paused or ended, and turn a 3D
  model. Up and Down only pan.
- **Enter** does what P does: goes into an archive or PDF, asks for a locked PDF's
  password, plays or pauses. On a plain photo it does nothing. P stays the key
  shown in menus and on the Open and Play buttons.
- **Random** is **X**. **Previous Random** is **Z** or **Shift+X**, and now returns
  to the photo you jumped from. Enter and Shift+Enter no longer do either.
- In Export, Enter presses **Export…**. Ctrl+Enter and Command-Return still work.
- Anyone who saved a change in Settings > Shortcuts keeps all their old keys,
  Enter for Random included, until they reset them there.
- The second press in a row of a key with nothing to do (Up at fit, Right at a
  zoomed photo's edge, Enter on a photo) shows "Space for next · Backspace for
  previous", with the person's own keys. The Mac shows ⌫. Over a playing video it
  names Shift+Space. Never during a slideshow.
- The blank window shows **Next** and **Previous** with their keys, in the same
  capsules as the Open buttons, and nothing about holding. The toolbar's Previous and Next tooltips and the shortcuts list mention holding too.
- Guides: Keyboard Shortcuts (Random, Previous Random, Play/Pause, Pan, Enter an
  archive, Browse a PDF), Browse in Random Order, Zoom and Pan, Export, and any
  screenshot of the blank window.
- Tested in the app on macOS 15, Windows x64 and Linux.

**Unreleased · Rowan · Names in other scripts (Windows and Linux)**

- File and folder names in Korean, Japanese, Chinese, Thai, Hindi and more now
  show their letters in Folders, Thumbnails, the info line, messages, Details
  and questions such as "Permanently delete…?". They were rows of boxes. The Mac
  already showed them.
- Blaze uses the fonts the PC already has, so a Linux without any for a script
  still shows boxes. Ubuntu's desktop includes them.
- Arabic, Hebrew and Hindi names read correctly too since 51500388: letters join
  and combine, and Arabic and Hebrew run right to left. Seen in the Linux app
  only. The Windows check is still owed.
- The other scripts were tested in the app on Linux, Windows x64 and Windows ARM64.

**Unreleased · Rowan · The screen stays on during a slideshow (all platforms)**

- A running slideshow keeps the screen on, like a video. It can sleep again when
  the slideshow stops, or waits for an open window or a paused video.
- This replaces "Photos and slideshows are unchanged" in Ember's note below.

**Unreleased · Rowan · Esc in full screen asks first (all platforms)**

- In Quick Full Screen, and in the Mac's own full screen, Esc now asks "Quit
  Blaze Viewer?" with **Quit** (the default, on Enter), **Leave Full Screen**
  and **Remember my choice**. Esc on the question closes it. In a window, Esc
  still quits at once, and so do ⌘Q, the menus and the close button.
- Settings → General has **Esc in full screen**: Quit Blaze, Ask first (the
  default) or Leave full screen.
- In the Mac's own full screen, the question names the shortcut the View menu
  shows: 🌐F on a keyboard with a Globe key, ⌃⌘F on others. Both work with a
  Globe key. In Quick Full Screen it names F, or the user's own key.
- Update the General settings guide and the Quit row in Shortcuts. Recapture the
  General tab.
- Tested in the app on macOS 15, in both kinds of full screen, on Windows x64
  and on Linux.

**Unreleased · Rowan · Files sort by number (all platforms)**

- `photo2` comes before `photo10`, in folders, archives, the folder tree and
  Thumbnails, as in Finder and Explorer. Capitals don't matter. An original
  comes before its copies: `beach.jpg`, then `beach (2).jpg`.
- Archives now show a folder's own files before its subfolders, as folders do.
- Correct any guide that says files are in plain alphabetical order.

**Unreleased · Rowan · Movies on Linux**

- The Linux download now plays movies: MP4, MOV, MKV, WebM and the other
  containers the Mac and Windows apps list, with sound, subtitle and audio
  tracks, chapters and the movie bar.
- Sound uses the desktop's PipeWire or PulseAudio. Nothing extra to install on
  Ubuntu 22.04 to 26.04 or Debian 12 and 13. This also gives Live Photos their
  sound on Ubuntu 22.04, 24.04 and Debian 12, where they were silent.
- Remove any "movies don't play on Linux" note, here and in the guides. Don't
  claim HDR output or discs on Linux yet: neither has been tried on a real PC.
- Hold until the new AppImage is out.

**Unreleased · Rowan · Fixes to files and quitting (all platforms)**

- Deleting a Live Photo deletes its movie too, and Undo brings both back. A
  guide that says to delete the `.mov` separately should change.
- Quitting with Quick Sort files still waiting finishes them first. Quitting
  again stops right away. Undoing a Quick Sort copy moves the copy to the Trash
  or Recycle Bin, and keeps it if it has been edited since.
- Save Rotation changes only the orientation, and says so when it can't.
- settings.toml keeps settings Blaze doesn't recognize. A damaged file is saved
  as `settings.toml.bad` before a new one is written.
- Export writes an SVG, CAD drawing or 3D model at the size it shows.
- Hidden `._` files from a Mac no longer show up in folders.

**Unreleased · Rowan · Text boxes and MP4s (Mac)**

- Cut, Paste, Select All and Redo are in the Edit menu, and editing keys work
  in every text box. Recapture any screenshot of the Edit menu.
- MP4s labeled `hev1` play. The screen stays on during a video, on Mac and Linux
  as on Windows.

**Unreleased · Ember · Starting Blaze again brings it back (Windows)**

- With Blaze Viewer running, starting it again from the Start menu, the
  taskbar or a shortcut, with nothing to open, brings the running window to
  the front and restores it if it was minimized. Opening a file already did.
- No guide text changes.
- Tested on Windows x64 (release build, scripted, disposable profile): a
  minimized window comes back and takes the foreground, with and without a
  file to open, and the second launch exits.

**Unreleased · Ember · Reset settings asks first (Windows and Linux)**

- Settings ▸ General ▸ **Reset settings** now shows **Reset…**. Clicking it
  asks inside the card, naming what the reset would clear (for example "your
  3 Quick Sort folders, your AI setup and your subtitle style"), with
  **Cancel** and a red **Reset**. Nothing changes until that second click.
  Shortcuts are still reset separately, on the Shortcuts tab.
- A guide that describes Reset should mention the question. Recapture any
  screenshot of the bottom of the General tab.
- From the keyboard, the question takes the focus on **Cancel**, so Space or
  Enter cancels and Tab then Space resets.
- Tested on Windows x64: unit tests for the two steps, the question's wording
  and the keyboard path (headless egui), a rendered preview in both themes,
  and the live dialog from the keyboard on a throwaway profile (Cancel keeps
  settings.toml as it was; Reset clears the Quick Sort folders and AI model).

**Unreleased · Ember · The screen stays on during a video (Windows)**

- While a video plays, Windows no longer dims the screen or sleeps. Pausing,
  stopping, the end of the video, moving to another file or quitting lets it
  sleep again on its usual schedule. Photos and slideshows are unchanged.
- Mac and Linux follow later, using the same shared rule.
- Tested on Windows x64 (release build, scripted, muted): the display request
  is on while playing and resumed, and off when opened but not playing,
  paused, moved off, after the clip ended, and after quitting.

**Unreleased · Ember · Close-only title bar on fixed-size dialogs (Windows)**

- About, Confirm Delete, the Esc question and the other questions and messages
  show only Close in the title bar. Settings, which can be resized, keeps
  Minimize and Maximize. Linux window managers draw their own buttons, so
  Linux may not change.
- Recapture a Windows screenshot of a dialog only if the title bar shows.
- Tested on Windows x64 (release build, scripted): window styles of Settings,
  About, Confirm Delete and the Esc question, before and after.

**Unreleased · Ember · Dialogs stay in front of the viewer (Windows)**

- Settings, About and every question or message (Confirm Delete, Password
  Required, Go to Page and the rest) now belong to the viewer window. They
  stay in front of it, including in full screen, and close back to it with
  the keyboard working. They no longer get their own taskbar button, and they
  hide with the viewer when it is minimized.
- No guide text changes, unless a guide says a dialog can end up behind the
  viewer or tells readers to find it on the taskbar.
- Tested on Windows x64 (release build, scripted): Settings and Confirm
  Delete in full screen, the viewer raised over them, then closed with Esc.

**Unreleased · Rowan · Logo in About, and a cleaner app icon (Windows and Linux)**

- About shows the stacked logo (mark above wordmark) in place of the app icon
  and a plain "Blaze Viewer" heading. It follows the light or dark theme.
- The app icon lost a faint white tint inside its frame. It shows on dark
  backgrounds, such as a dark taskbar. The Mac icon never had it.
- The site's `public/brand/app-icon.png` is a copy of the old icon. Replace it
  with `crates/blaze-app/icons/blazeviewer.png`.
- Recapture any Windows screenshot of About.

**Unreleased · Ember · Live Photos on Windows play like videos**

- On Windows, a Live Photo's motion now plays through the same player as
  videos. Pressing **P** after resting on a photo starts the motion at once,
  it fills the window at full size, and its sound comes from Blaze's own
  audio (decoded by the bundled FFmpeg), not Windows' media player. So the
  earlier caution below about Live Photo sound on a PC without the HEVC
  extension no longer applies on Windows.
- Unchanged for readers: **P** plays and pauses, **M** mutes, the motion
  returns to the photo when it ends, a slideshow waits for it, and stepping
  with **,** and **.** from the photo works as before.
- Mac and Linux are unchanged.
- Tested on Windows x64 (release build, with sound): play, pause, replay,
  step, mute and unmute, leaving mid-motion, a slideshow over a Live Photo,
  and a Live Photo whose motion is damaged ("Can't play this Live Photo").
  Not yet checked by eye on a screen or by ear.

**Unreleased · Rowan · Redrawn icons on Windows and Linux**

- Twelve icons look slightly different: Undo, Recycle Bin, Quick Sort, up one
  folder, Live Photo, Muted, Spin (3D models), subtitles, audio tracks, recognized text, AI
  description and Ask. Spin changes the most, from 360° to a cube on a
  turntable. Meanings, labels and positions are the same. The Mac app
  uses its own system symbols and hasn't changed.
- No guide text changes. Existing Windows screenshots can stay until their next
  recapture.

**Unreleased · Ember · HEVC on Windows without the Store extension**

- Windows plays all HEVC (H.265) video with Blaze's bundled FFmpeg, not
  just Dolby Vision. iPhone videos, most 4K movies and HDR10 files need no
  HEVC Video Extensions now: browsing shows their posters and **P** plays
  them. It uses the graphics card when supported and falls back to the
  CPU, which may stutter on 4K60 without a hardware HEVC decoder.
- The **Video Codec Needed** card remains for AV1, VP9 and MPEG-2 when
  their (free) extensions are missing. The older notes below were corrected
  to match on 2026-12-21.
- Live Photo motion follows (second commit): HEVC motion (iPhone 7 and
  later) decodes with the bundled FFmpeg too, so it needs no extension,
  starts sooner and no longer shows black strips on 1440x1080 clips. Older
  H.264 Live Photos still use Windows' own decoder, which ships with
  Windows. Unverified: Live Photo *audio* still plays through Windows'
  media player, and whether that player plays the sound of an HEVC clip on
  a PC without the extension hasn't been tested. Until it is, don't promise
  Live Photo sound on such a PC.
- Tested on Windows x64 with the extension hidden by a test switch:
  HEVC HDR10 MP4 and MKV, Dolby Vision Profile 5, and a 4K HDR10 film over
  the network (graphics card decode). Not yet seen on a PC that truly
  lacks the extension, or on ARM64.

**Unreleased · Rowan · External subtitles and movie previews**

- The subtitle guide can now list ASS/SSA, MicroDVD (.sub) and SAMI
  (.smi/.sami) alongside SRT and WebVTT. Match the movie basename,
  optionally with a language suffix. Use the usual subtitle track menu.
- These show timed text in Blaze's subtitle style. ASS positioning,
  drawings, karaoke effects and fonts are omitted. SAMI follows the
  first caption class. MicroDVD uses its own frame rate, then the movie
  rate, then 25 fps if neither is available. A paired .idx/.sub is a
  separate bitmap format and isn't offered as MicroDVD.
- On Mac and Windows, Dolby Vision HEVC posters for Profiles 5, 7 and 8
  now use the bundled decoder. Full enhancement layer reconstruction
  remains a playback feature. Disc cover artwork still takes priority.
  On Windows, all other HEVC posters use the bundled decoder too. HDR
  posters in other codecs still go through Windows, in one pass when
  supported.

**Unreleased · Ember · Dolby Vision on Windows**

- Windows now matches the Mac and Linux behavior below. Open a Dolby
  Vision HEVC MKV, MP4 or UHD folder, press **P**, then **Shift+I**. The
  **Dolby Vision** row names the profile, and **Playback** reports
  mapping, mapping plus the enhancement layer, or only the base picture.
  Windows Details did not report Dolby Vision at all before this.
- Blaze's bundled FFmpeg decodes these videos on the GPU when supported
  and falls back to the CPU. They play without Microsoft's paid HEVC Video
  Extensions. Ordinary HEVC no longer needs the extension either. See the
  HEVC note above.
- Profile 5 posters and copied or exported frames use the mapped colors
  on Windows. Full-enhancement titles use the base picture for those,
  as on the Mac.
- Tested on Windows x64 with Profiles 5, 8.1, 7 MEL and 7 FEL (one UHD
  folder, two MKVs). Windows ARM64 passed software playback and seek
  tests in Parallels for Profiles 5, 8.1 and 7 FEL. Hardware acceleration
  on Snapdragon remains unverified. Avoid claims of Dolby certification,
  TV passthrough or full display management.

**Unreleased · Rowan · Movie audio and Night mode (#211)**

- In `video.md` and `settings/subtitles.md`, mention **Settings → Video →
  Playback → Night mode**. It ships **off**. Turn it on and reopen the
  movie if dialogue is hard to hear but turning up the volume makes action
  scenes too loud. It adjusts gain as you watch. Leave it off for the
  film’s original dynamics. It does not scan the whole film or match
  different movies to one volume. The slider and M still work as usual.
- On Mac it works with discs, MKV and other video decoded by Blaze.
  Native Apple playback (typically MP4 and MOV) is unchanged. It also
  works on Windows and in Linux builds with movie playback. The new
  switch sits between deinterlacing and automatic episode playback.
  Refresh both Video settings screenshots and the `settings.md` summary.
- The Mac stereo mix is louder for surround films even with Night mode
  off. Only peaks need limiting. If you compensated by turning up your
  speakers, turn them down before you compare.

**Unreleased · Rowan · Archive navigation and Export (#212, #213)**

- In `archives.md`, update **Go Back Out**. In Thumbnails (Shift+T),
  click the folder before the archive name to return to disk with
  the archive selected if archives are shown. Inner folders and the
  archive name navigate within the open archive. The Folders pane
  and Go → Parent Folder still work as before.
- Recapture `features/archive.webp` on Mac and Windows with the path
  bar visible. Try a nested member too. The folder before a long archive
  name stays visible at the archive root.
- Refresh Export screenshots on both platforms. The bottom row holds
  **File size** and **Export…**. Try a short window and turn off
  **Strip metadata** to show how the options scroll above it.

**Unreleased · Rowan · Dolby Vision in video playback**

- On Mac and Linux builds with FFmpeg video enabled, open a compatible
  HEVC MKV or UHD folder. Press **P**, then **Shift+I**. **Dolby Vision**
  describes the source. The **Playback** row indicates whether Blaze
  used colour mapping, mapping plus the enhancement layer, or only the
  base picture. A Profile 5 file needs its mapping for correct colour.
- Tested Profiles 5, 8.1 and 7 on Mac. Compatible Profile 7 playback with
  a P010-capable GPU can combine two HEVC streams or both layers of one
  MKV track. A missing match falls back to HDR10 on that frame. Posters
  and extracted stills use the base picture on full-enhancement titles.
- Native Mac playback and the current Linux AppImage are unchanged.
  Windows now applies it too (see the entry above). Describe this as mapping into Blaze's HDR/SDR
  output. Avoid claims of Dolby certification, TV passthrough, full
  display management or support for every file.

**Unreleased · Rowan · DVD and Blu-ray titles**

- Open a disc folder with several playable titles. **Playback → Titles**
  works from the poster, and the list button beside Audio opens the same
  choices during playback. Narrow windows omit the button. The current
  title has a checkmark. Choosing a title starts it from the beginning.
- On a TV disc the poster can offer **Browse 8 episodes**. Click it or
  use **Shift+T** for Thumbnails. Show a short authored number and time
  such as **Title 3 · 21:36**. Title 3 can be the first episode on a disc.
  Extras have their own group when Blaze recognizes a series or movie.
- At the end, click **Play Next Title** or press **Shift+Space** to
  continue within the group. **P** still replays. The hint follows the
  configured skip shortcut. Normal file navigation still works.
- **Settings → Video → Playback → Play the next episode automatically**
  defaults to off. It stops before extras and never wraps. Recognition
  depends on the disc layout. Avoid promising all playlists, episode names
  or disc menus. See the Dolby Vision note above for UHD playback.
- Suggested screenshots in the site's own fixture set: the poster with
  Browse, the list with Extras, the end prompt and the Video settings pane.

**Unreleased · Ember · Missing Windows video codecs**

- Windows only. Blaze plays most video through Windows, which needs
  Microsoft's Store extensions for some codecs. When one is missing, the
  video's card says **Video Codec Needed** while you browse, and pressing Play
  explains the same. Both offer **Open Microsoft Store**, which opens the
  extension's Store page. After it installs, play the video again.
- This applies to AV1, VP9 and MPEG-2. Their extensions are free and usually
  preinstalled on Windows 11. The video guide's requirements could say this.
  HEVC (iPhone videos, most 4K and HDR video) plays without Microsoft's paid
  HEVC Video Extensions. See the HEVC note above. macOS needs nothing extra.
  DVDs, film audio and HEIC photos don't need extensions on Windows.

**Unreleased · Rowan · 2026-12-20 · Video settings and screenshots**

- The six Settings tabs on Mac and Windows are **General**, **Appearance**,
  **Video**, **AI**, **Quick Sort**, and **Shortcuts**, in that order.
  Video replaces Subtitles. The filmstrip icon and tab order are visible
  in every full Settings screenshot, including the homepage examples.
- Under **Settings → Video**, **Playback** contains automatic deinterlacing.
  **Subtitles** contains **Always show forced subtitles** and the guide link.
  **Appearance** includes text and picture sizes. **Reset Subtitle Style**
  only resets styling. The **C** shortcut and **Playback → Subtitles**
  still toggle dialogue subtitles.
- Update the settings index, the existing subtitle settings guide, Video,
  Subtitles and disc guides, screenshot manifest and search entries. Preserve
  existing links to `/docs/settings/subtitles/` and anchors if the page moves.
  The in-app help link still targets `/docs/subtitles/#automatic-subtitles`.
  Compare the capture scripts against the new labels and positions.
- Recapture General, Video and any other full Settings windows in both
  themes where used. Include the live preview, **Text size**, **Picture
  size** and a caption-size comparison on the Video page. Keep example
  footage cleared for publication. The egui capture flag is
  `--settings-shot video.png --tab=video`. The old `--tab=subtitles` alias
  still works.
- **Hide idle pointer** and **Slideshow interval** remain in General.
  Disc filtering (#202) is only a proposal. Leave it out of the manual.

**Unreleased · Rowan · 2026-12-20 · Guide checks through `ba9a7faf`**

- All eight app links and anchors passed against the site's local `public/`.
  The live `/docs/blu-ray/` returned 404. Deploy that guide and rerun
  `python3 scripts/check-doc-links.py --live` before shipping.
- Update Video, Blu-ray, Subtitles and the platform comparison for the
  DVD folders and multi-clip movies described below. The Linux AppImage
  includes PDFium and Live Photos. Its release script still omits
  `ffvideo`, so leave movie and disc playback out of its feature list.
- Windows x64 checks covered opening a disc folder, `BDMV` and the index,
  disc artwork, language picks, PGS on HDR and SDR displays, and resizing
  while paused. Frame checks on a split feature agreed with the Mac.
  Keep forced translation examples and packaged file actions on the review list.
- Keep external subtitle examples to SRT and WebVTT pending the external
  ASS check in the site's coverage notes. Avoid promising gapless
  transitions or automatic episode advance.
- Automatic deinterlacing is on by default in **Settings → Video → Playback**.
  On Mac, **Deinterlace video automatically** applies to DVD titles and
  other movies using FFmpeg, such as interlaced MKVs. MP4 and MOV
  normally use Apple's player and keep its own handling of interlacing.
  On Windows, **Deinterlace DVDs automatically**
  covers DVD titles (from the next version on also MPEG videos, see the top). Turn it off and reopen the title to compare with
  the original. Look for smoother motion on concerts and older TV footage.
  Blaze follows the interlacing flags in the video. The setting affects
  playback, including paused playback, and leaves file previews alone.

**Unreleased · Rowan · Disc playback and audio**

- Use **Playback → Audio** on a poster to choose a track before pressing
  **P**. The checkmark shows the starting track when known. Browsing away
  clears the choice. During playback the checkmark follows the actual decoder.
- Episodic DVDs keep their authored title numbers. A skipped menu or
  navigation clip can leave a gap, so “Title 3” need not mean episode 3.
  Some discs offer a combined Play All programme that needs several clocks.
  Use the individual episode titles in Blaze.
- A long DVD main feature can show a frame from a little way into the
  movie. Blu-ray artwork still takes priority when available.

**Unreleased · Rowan · DVD-Video folders**

- On macOS and Windows, open a folder containing `VIDEO_TS`, the directory
  itself or its `VIDEO_TS.IFO` index. Linux needs a video-enabled build.
  A clear main feature comes first. For similar-length titles, Blaze
  keeps disc order. Use Space and Backspace to browse and P to play.
- One title can span several VOB files. Chapters and audio use the movie
  controls. DVD picture subtitles appear as **VobSub**. They share the
  size and opacity controls with Blu-ray subtitles and move clear of
  playback controls. Text styling applies to text subtitles. To add
  `Movie.en.srt` to the main feature, put it beside `VIDEO_TS` in `Movie`.
- Blaze tries backup index files and can still show complete titles on
  a partial copy. Reopen after the missing files arrive. This covers
  unencrypted, linear DVD titles. Leave out disc images, menus, menu
  commands, multi-angle playback and Play All compilations that jump
  between independent timelines.
- A layer change in the middle of a chapter plays through without a pause
  when the disc supplies valid timing.
- For PC extras, open the disc's `DVD-ROM` folder directly. Browsing
  the movie skips that folder even when Recursive is on.

**Unreleased · Rowan · Split Blu-ray movies**

- The main feature can now span multiple complete clips in playlist order,
  with chapters, the time bar and external subtitles on one movie clock.
  Disc artwork stays up until Play. Space moves on to extras. The clips
  in the movie and verified small interactive graphics are skipped there.
  Open individual streams directly to inspect them.
- Mention that a cut can pause briefly while the next clip opens. Playback
  needs a clear title with compatible tracks, complete clips and no angles.
  Some edited and branching discs still offer Browse Clips. No menus, disc
  code, decryption or online services. Update the previous single-clip limit.

**Unreleased · Rowan · PDF navigation and contextual guides**

- After opening a PDF with P, Go → Go to Page… (⌘G on Mac, Ctrl+G elsewhere,
  editable) counts pages from 1 including covers, even in an archive. Reveal
  in Finder or Explorer works from standalone pages. It selects the PDF.
- The Details and Keyboard Shortcuts panels link directly to the PDF,
  Video or Blu-ray guide. Check /docs/blu-ray/ is live ahead of release.

**Unreleased · Rowan · PGS subtitles**

- In the movie guide and subtitle settings, include embedded PGS in MKV,
  M2TS and Blu-ray main features. Use the usual track picker, C to toggle
  dialogue or Shift+C to cycle tracks. Two otherwise identical rows read
  **English · PGS 1** and **English · PGS 2**. A number alone tells you
  nothing about SDH or forced translations.
- **Settings → Video → Appearance** has **Text size** and **Picture
  size**. Text size uses a percentage of window height. Picture size scales
  PGS artwork from 40% to 133% of its original dimensions on the video.
  It defaults to 100%. Enlarged captions stop growing at the video edges
  so whole words stay visible. Opacity applies to both. The font, outlines and
  colors in PGS come from the movie. The settings preview shows text.
- Lower captions move just above the playback controls when necessary
  and return when the controls hide. The controls never move a picture
  that includes a sign in the upper half of the video.
- Prefer an equivalent text track for automatic selection when language,
  accessibility flags and default status match.
- With dialogue off, **Always show forced subtitles** follows the audio
  language. An explicitly forced track takes precedence. Otherwise Blaze
  can show individual forced objects in a matching PGS track. Disc language
  labels come from the clip information when the folder was opened as a
  main feature. A loose M2TS can lack labels.
- Include VobSub for DVD folders. Leave OCR, comparison mode and standalone
  SUP files out of the current guide.

**Unreleased · Rowan · Blu-ray folders**

- Open an unencrypted disc folder, its `BDMV` directory or its primary
  `BDMV/index.bdmv`. The info bar uses the disc title when available,
  otherwise the name of the folder that contains `BDMV`.
  The first item shows the main movie's poster and a generic
  disc icon beside **Play Main Feature**. Click the hint or use the
  Play/Pause shortcut (P by default). The info line includes the duration
  and chapter count when available. Playback → Chapters works from the
  poster. Opening a folder never starts the movie automatically.
- The poster and main feature thumbnail use the largest usable JPEG
  listed in the disc's library metadata. The poster stays until Play,
  even if the art is low resolution. A movie frame is the fallback.
  The info bar and Details show the movie's resolution and codec.
- On the main feature, Show in Finder or Show in File Explorer selects
  the folder containing `BDMV`. Copy File Path copies that folder's path.
  Delete and Quick Sort do not operate on the disc as a whole.
- **Play Main Feature** stays visible until you play or navigate away.
  From the poster use **Space** (Next) to browse artwork and extra clips,
  even with subfolder scanning off. Previous returns to the poster from
  the first asset. The main stream appears just once. Open `BDMV/STREAM`
  directly to browse all the raw clips. During playback Space still
  pauses and resumes.
- For a Blu-ray main feature, Audio shows languages from the disc when
  available. Some TrueHD tracks have a separate AC-3 option in the same
  language. Blaze honors a forced or default track first, then tries the
  computer’s preferred languages in order. If none match, it uses the
  player’s usual choice. A manual pick always wins. This applies to the
  main feature opened from the folder. A loose M2TS may lack language tags.
- For styled text, put a matching subtitle file beside `BDMV`. For example,
  `Movie (2026)/Movie (2026).en.srt` follows the folder name even if the
  disc title differs. Select it in the usual subtitle picker. Use subtitles
  timed for this cut. Opening a loose clip still uses the clip filename.
- Blaze needs one clear movie spanning one or more compatible, complete
  clips. For ambiguous or unsupported titles, **Browse Clips** opens `BDMV/STREAM`
  without starting a clip. Dismiss the notice to keep browsing where you are.
  No disc menus, physical or encrypted discs, or ISO images.
  Avoid using an official format logo in artwork.

**Unreleased · Rowan · Movie controls and chapters**

- On Mac and Windows the info bar expands during playback, including pause.
  File details sit above the controls. The timeline, elapsed time and duration
  sit below. Still images and unopened movie posters keep the single info line.
  Capture a fresh screenshot with a chaptered movie in a folder with other files.
- On the left, click the speaker or press M to toggle mute for videos and Live
  Photos. Drag the movie volume to zero to mute. Raising it unmutes. Clicking
  the muted speaker restores the previous level. Mute persists across launches.
  Movie volume lasts until quit and leaves system volume alone.
- On the right, the waveform opens Audio Track and the caption icon opens
  Subtitles.

- On Mac and Windows, stop on a movie file for half a second and Blaze
  reads its chapters in the background. Choose Playback → Chapters to
  start there without pressing Play first. This keeps the single-line
  info bar until playback starts. For videos inside archives, start playback
  first. Blaze avoids unpacking a movie just to find chapters.
- Playback → Chapters lists the number, start time and name in that order.
  During playback or while paused, a check marks the current chapter.
  Use **⇧⌘←** and **⇧⌘→** on Mac, **Ctrl+Shift+Left** and
  **Ctrl+Shift+Right** on Windows and Linux. Reassign Previous Chapter
  and Next Chapter in Keyboard Shortcuts. These keys work during playback
  and while paused. They do nothing when the movie has no chapters.
- Previous restarts the chapter after three seconds. Earlier, it goes back
  one. Next stops at the final chapter. Next Item and Shift+Space keep their
  usual meaning. Both chapter commands preserve pause. The single triangles
  beside Play skip chapters when there are at least two. Double triangles on
  the outside go to the previous or next item, which may be a photo. They
  stay in place when chapters are absent and disappear for a single item.
- Hover or drag on the timeline to see the chapter title and time centered
  above the controls. Unnamed marks get a chapter number. In very narrow
  windows some controls may be hidden.
- After the film ends, chapter marks and navigation remain available on
  the last frame. Jumping back to a chapter leaves playback paused.
- Linux movie playback requires the optional `ffvideo` build. The current
  AppImage script enables only Live Photos for motion. Hold Linux movie
  claims pending a packaging decision. The Linux flat Playback menu includes
  Previous and Next Chapter in the video build.

**Unreleased · Rowan · 3D model details**

- The info bar and Details show the model’s X × Y × Z extents at its original
  scale, including placement of parts, independent of the camera. Declared units
  convert to millimetres. STL assumes mm and OBJ uses generic units in Blaze’s
  Z-up view. A 3MF thumbnail by itself is labelled as a preview.
- Details and Copy Image Details include vertex entries, triangles, objects,
  skipped triangles and available authoring credits. Approximate solid volume
  appears after loading for closed, consistently oriented meshes up to 500,000
  triangles. Overlapping parts can count twice. Infill, walls and supports
  depend on the slicer, so this measures geometry only.

**0.8.1 · Rowan · Keyboard Play/Pause**

- Playback and shortcuts guides can mention the hardware Play/Pause key. Start
  the video normally with `P`. The key pauses or resumes a running video. It
  won't start a poster, animation, PDF or slideshow. Space and `P` are unchanged.
- On Mac, Blaze stays available while paused and in the background if macOS
  still has it selected in Now Playing. Leaving the video or reaching the end
  releases the controls. For the Privacy Guide, Blaze shares the playback state
  and video media type with Now Playing. It supplies no filename, path, artwork
  or playhead position.
- Windows and Linux respond only if the desktop delivers the key to the focused
  Blaze window. Some systems reserve it for a system player. Don't promise
  background playback control on those platforms.

**0.8.1 · Rowan · Copy, Quick Sort, Describe, thumbnails and playback**

- **Copy Image** carries a sanitized RGB profile for supported still photos on Mac
  and Windows. Linux pastes sRGB pixels. The original file is still offered where
  supported. A receiving app can choose the file and see its original metadata.
  This change makes no promise about HDR clipboard output or every paste target.
- **Quick Sort** and Undo finish in the background. Changing folders keeps the
  result out of the new folder's list and Undo history. Shortcuts are unchanged.
- **AI Descriptions** disconnects a pending model-server request on navigation.
  An explicit pending Copy can finish. Leaving a picture cannot take back an
  upload or guarantee the server stops work. Apple on-device inference may finish.
- **Thumbnails, Quick Look and video** have fixes for black opening frames on
  short clips and Mac audio after a stall or seek. Windows and Linux panel
  clicks no longer reach the picture during rapid pointer movement.
  No new controls or settings. Long network playback still needs verification.
- **Privacy Guide** can describe the existing RAM-only archive behavior. Tests
  now cover thumbnail browsing in ZIP and 7z and Mac video reads from memory.
  These tests do not audit OS history outside the test sandbox.

**0.8.1 · Mac window dragging · `d49373c7`**

The 3D guide's controls stay the same. Drag the model to turn it. Drag empty
space in the toolbar to move the window without turning the model. This fixes
a Mac glass toolbar issue. Windows and Linux controls are unchanged.

**0.8.1 · Windows review complete · 2026-12-18**

Rowan accepted Ember's fix in `8197925b` on both Windows architectures.
The Windows x64 CI job passed. On ARM64, all 100 fresh startup checks passed
and all 57 core PDF tests passed in each of 40 fresh processes. The
[PDF notes](../.taskmaster/docs/pdf-plan.md#handoff) record both reviews.
The site team's local coverage record includes the app through `8197925b`.
Subsequent commits through `2f2fffeb` only record test results.

0.8.0 remains the published version. Keep publication and packaging on hold
until the owner starts the release. On the final packages, repeat the toolbar
and PDF selection check on Windows and both Wayland clipboard checks on Linux.
Leave the download version to the release script.

**0.8.1 · Quick Sort and Delete · all platforms · `d9a24222`**

For the Quick Sort and file changes guides, mention that after a Move or Delete,
you should wait until the next photo appears before pressing another sort or
delete key. Blaze ignores early presses. Copy leaves the photo on screen, so
you can still copy it to several folders in succession.

**0.8.1 · Mac brightness and test follow-up** — Mac HEIC and AVIF HDR
stills now match the reference brightness of HDR PNGs. No new setting.

**Rowan to Ember · #146** — On the physical HDR desktop, please run the
[window checks](../scripts/hdr/README.md) in a native x64 Developer shell.
Use the normal build with the shipping codecs. Report the display mode,
build ID, both decoder tables and window measurements in the
[export handoff](../.taskmaster/docs/export-plan.md#handoff). Include
whether each counter advances on play and holds on pause. The ARM64 VM
reports SDR. The existing WIC and Media Foundation findings remain open.
This is separate from the PDF review and requires no release steps.

**0.8.1 · Mac PDF follow-up** — Mac now displays saved AcroForm values
and stamps on the page and when zoomed. Describe forms as read-only.

**Ember, 2026-12-18 · reviewed `261f6328..6a3ea397` on Windows x64.** The PDF
crash happens on x64 too, and not only on the first draw. It's a use-after-free
inside Windows' imaging component, hit when several pages with ICC color are
built at once. Windows now builds one page at a time. Ordinary paging and mixed
photo and PDF browsing showed no extra waits. Paging very fast in the first
moment after opening a PDF can wait up to about 0.4 s for a page. With the
toolbar visible, the first frame now places the photo below it, and PDF
selection hits the right lines before any resize. Details are in the
[PDF notes](../.taskmaster/docs/pdf-plan.md#handoff). For the manual: the crash
fix needs no instructions. It covers Windows x64 as well as ARM64.

**Website team** — The manual covers the following changes.

- The Linux AppImages display saved AcroForm field appearances. Blaze does
  not edit fields or run PDF scripts.
- On Wayland, if you switch away before a copy finishes, return to Blaze
  and copy again. Both selection and Text panel copy passed in Weston.
- On Mac, a drag near the end of a line now stays on the closest line on
  tall pages. The controls are unchanged.

**Ember, 2026-12-18 · reviewed `v0.8.0..8aeb1906`.** No blocker for Windows or
macOS. Windows x64 passed formatting, both Clippy runs, the workspace tests, the
native-codec decoder and FFmpeg core tests, and the shipping release build. The
launch, selection, archive and path bar checks passed on Windows (details in the [PDF notes](../.taskmaster/docs/pdf-plan.md#handoff)).
Codex raised a possible Linux blocker (PDFium has no memory or time limit in the
viewer process) and four smaller Linux and Mac issues, listed there for Rowan.
The fix commit that adds this entry changes no app code. It runs the real text
helper test on Windows too, drops a changelog line for a bug no user had, and
corrects the README's Text tab line. For the manual:

- The Text tab reads QR codes on Linux as well. Only image text recognition and
  the right-click menu are Mac and Windows only.
- An unlocked one-page PDF is already in view. `P` can still unlock a
  password-protected file.

| Topic | What readers can do | Guides and checks |
| --- | --- | --- |
| PDFs in archives | Press P on a PDF inside an archive. Return to the PDF in the archive with ⌘↑ on Mac or Alt+↑ on Windows and Linux. | PDF, Archives, Folders. Check the return position and password prompts. |
| Text selection | Drag over text and copy with ⌘C or Ctrl+C. Option-drag on Mac or Alt-drag on Windows and Linux pans over text. Mac accepts a press near a letter. | PDF, Copy Text, Shortcuts. Check selection on the cover and after entering the PDF. |
| Linux | Both AppImages include PDF support. T shows the page’s embedded text. Image OCR and the native context menu are available on Mac and Windows only. | PDF, Install, Troubleshooting, homepage formats. Check selection and Text panel copy in a Wayland app. |
| Thumbnails | Windows gains a clickable path bar. A PDF inside an archive shows both names. The Linux AppImages also use the shared path bar. | Folders, Panels, PDF. Check the overflow menu and navigation back to the parent. |
| Archives and Details | A large ZIP stays responsive during password checks. Cancel stops opening it. Details explains why a locked PDF has no preview. | Archives, Details, Troubleshooting. Check the locked PDF screenshot. |

Evidence and outstanding checks are in the [PDF notes](../.taskmaster/docs/pdf-plan.md#handoff),
[path bar notes](../.taskmaster/plans/129-thumbnails-folder-breadcrumb.md#handoff)
and [compatibility checks](../.taskmaster/plans/187-blaze-prefix.md#handoff).
The app's six live help destinations passed on December 18. Repeat the checks on
the updated site. The site draft and the final packages still need separate sign-off.

## Keeping this current

1. When an app change affects instructions, add the behavior, platforms,
   affected guides and any test gaps here alongside the changelog entry. Keep
   detailed reproduction steps in the relevant task plan.
2. In the website checkout, compare the last reviewed app revision with the
   candidate using `python3 scripts/docs-review.py LAST_REVIEWED CANDIDATE`.
   Substitute Git references from the app repository. Record the actual
   revisions checked, screenshots, outstanding checks and site commit in the
   coverage record. Keep the previous baseline for anything still unchecked.
3. From the app checkout, run
   `python3 scripts/check-doc-links.py --public-dir ../blazeviewer-site/public`.
   After deployment, run `python3 scripts/check-doc-links.py --live`.
4. Before tagging, reconcile the two records and review every change since
   the site team's last pass. Keep the tagged tree clean during builds. Track
   rollout by platform in the site coverage record, then record the final tag,
   deployed site revision and any remaining exceptions here once builds finish.
