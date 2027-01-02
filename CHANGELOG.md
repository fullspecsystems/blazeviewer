# Changelog

All notable changes to Blaze Viewer are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versions match the Git
tags / GitHub releases; the installer version is the numeric core (e.g. `0.1.0`),
with any pre-release suffix carried only by the tag.

## [Unreleased]

### Added

- **A card for files that Blaze can't show.** With All Files on, selecting one shows what it is, when it was last changed, and what Blaze can
  find out about it, such as the title, the sheets of a spreadsheet, or the small picture that its program has put into it. A button opens it in
  its usual program. Programs and scripts never get that button, and Space still goes past all of these files.
- **Connect to Server**, on the Mac. The last row of Locations in the file browser's sidebar and the Go menu connect a folder on another
  computer. You can type its address, such as smb://server/share, there or into the address bar, or look for servers nearby. macOS asks for
  the name and password. Blaze never sees them, and keeps no list of servers. A folder that you've pinned on such a drive stays in the sidebar
  while the drive is away, in gray, and Connect brings it back.
- **Map Network Drive**, on Windows. The last row under This PC in the file browser's sidebar and the Go menu open Windows' own dialog, and the file browser goes
  to the new drive. A mapped drive that isn't connected stays in the sidebar in gray, and so does a folder on it that you've pinned. Click it to connect the
  drive again. If you type the address of a shared folder, such as \\server\share, and its server wants you to sign in, the list has a Connect button, and Windows
  asks for the name and password.
- **Connect to Server**, on Linux. The last row under Drives and the Go menu take an address, such as smb://server/share, and hand it to your file manager,
  which connects and asks for the password. In GNOME and desktops related to it, a share that's connected is then listed among the drives, and a folder that you've
  pinned on one turns gray while it isn't connected.
- **Text files.** Blaze opens documents, program code, logs and data, as fast as it opens photos. Even a log of many
  gigabytes is there at once. Code has colors for more than 200 languages, in a light and a dark theme, on the same
  background as your photos. You can select and copy, but not edit. Settings has a Text tab for the font, its size, line
  numbers, wrapping and ligatures.
- **Find words in a text** with Command-F, or Ctrl+F on Windows and Linux. Command-G or F3 goes on. What you look for is
  kept nowhere.
- **Markdown as a page,** with headings, lists, tables, code and the pictures in its folder. Nothing is fetched from
  the internet. Option-Command-U shows the source, or Ctrl+U on Windows and Linux.
- **JSON with a line for each value.** Option-Command-U or Ctrl+U goes between that and the source, and numbers keep every
  digit. JSON, XML, SVG and CSS that somebody has squeezed into one long line open formatted right away.
- **Old texts.** Blaze recognizes 18 encodings, and View > Text > Text Encoding has them all. An .nfo or a FILE_ID.DIZ
  is drawn in the letters of a DOS screen.
- **See the source of an SVG or an OpenSCAD file.** A switch at the top goes between Preview and Source, for Markdown,
  formatted files and ANSI art in .nfo files, too. Over a picture, it only shows while the pointer is near. Option-Command-U or
  Ctrl+U does the same.
- **What does this file say?** Press D on a text file for a short summary by the same AI model that describes photos. It's only
  made when you ask, even if photos are described automatically, and nothing of it is saved. For a long file it's about the
  beginning.
- **Find in text files** has two buttons: **Aa** for upper and lower case, and **.\*** for regular expressions, with the same colors
  and signs as in Advanced Rename. Both stay on until you close Blaze.
- **RAW photos: the camera's picture, or the developed one.** A switch at the top, like the one for Preview and Source, goes
  between them, and Blaze remembers which you used last. It starts with the camera's own picture, which no longer changes while
  you look at it. Both are ready while the photo is open, so you can go back and forth to compare them, also on a network drive. Option-Command-U, or Ctrl+U on Windows and Linux, does the same.
- **Captions.** When a picture has a text file with the same name, such as 0001.txt beside 0001.png, the Text tab shows
  it above the text found in the picture.
- **FILE_ID.DIZ.** The card of an old ZIP shows the small picture made of text that came in it.
- **ANSI art.** .ans, .ice, .xb, .bin, .idf, .tnd and .adf files are drawn as they looked on a DOS screen, blinking
  included. A long piece fills the window's width, and you scroll through it. Press P to watch it arrive at the speed of an
  old modem, and scroll up at its end to read it again. Shift+, and Shift+. choose 2,400, 14,400, 28,800 or 56,000 baud. An .nfo with color codes is drawn that way, too, and
  Option-Command-U or Ctrl+U shows its text. Export saves a piece as a picture, with every dot the same size.
- **RTF files** open as a page with their headings, lists, tables and links, and Option-Command-U or Ctrl+U shows the source. Pictures
  in them aren't shown yet.
- **Ebooks (EPUB, MOBI, AZW and FictionBook).** A book opens as a page that you scroll through, with its headings, pictures, tables and links.
  Page Down goes on to the next part, and Page Up goes back. So do the arrows at the end of a part, and each piece of
  the line between them leads to its part. A page that's only a picture fits the window and zooms like a photo. Its cover is its small picture, and Details shows the title, the author and the
  language. Press P for the contents. In a comic, P opens its pages as pictures that you go through like those in a CBZ. Books that a store has locked don't open, and Blaze says so. Nothing in a book can run or reach the internet, and Blaze
  doesn't keep what you read.
- **Pictures from old Macs (PICT).** .pict and .pct files open on Windows, Linux and the Mac: photos, scans, screenshots,
  pictures that hold a JPEG, PNG or TIFF, and drawings with their lines, shapes, patterns and text, as QuickDraw drew them.
  Blaze reads them itself, as macOS shows many of them as a blank page. Text is in the font the picture names where your
  computer has it, and in a similar one where not. Old Macs left most of these files without an ending: open one, or stop at
  it in the file browser with All Files on, and Blaze shows it.
- **Archives from old Macs (StuffIt).** .sit and .sea archives open like a ZIP on Windows, Linux and the Mac, with their
  folders. So do .hqx files (BinHex), which hold an archive or one file as it was sent by mail, and .bin files that hold an
  archive (MacBinary). Old Macs left most files without an ending. Inside an archive Blaze goes by the type the Mac gave a
  file, so "Sunset" shows as the picture it is. An archive that's called only "Summer Pictures" is known as one when you open
  it from the file browser with All Files on. Blaze doesn't read StuffIt X (.sitx), Compact Pro, archives locked with a
  password or a few rare ways of packing, and says which it is. Nothing is unpacked to your disk.
- **Page Up and Page Down turn the pages** of a PDF that you've opened with P. In the file browser its pages are called Page 1, Page 2 and so on, as in the
  Thumbnails panel, and you can filter by the number.
- **The arrow keys scroll smoothly** through books, Markdown and RTF while you hold them. Code and plain text move by whole lines.
- **Flash and RealMedia films.** Blaze plays .flv, .rm and .rmvb files and .ra sound, such as downloads from the early
  years of YouTube and RealPlayer.
  Flash programs (.swf) aren't supported. An .f4v is an MP4 by another name.
- Describe, Summarize and Read Text are buttons in their tabs, with their keys beside them. Before, a line of words named only the key.
- In the Text tab, web addresses are links: from a photo of a poster, a QR code or a caption. Nothing is looked up before you click.
- On Windows, Narrator reads a text line by line, and the page moves along. In a Markdown page it also finds the links, and in
  Find it says how many there are.
- On Windows, Blaze is listed for text files under Open With, Choose another app. What opens them today stays as it is.
- **Choose which files show where.** A menu in the file browser lists every kind of file in the folder. Its check
  puts a kind in the browser, and its eye lets the viewer stop on it. Option-click a kind to list only that one, or
  Alt+click on Windows and Linux.
- A photo folder shows its notes, and skips program code, data and the captions of its photos. In a folder that's mostly
  text, everything shows.

### Changed

- Advanced Rename has Match case beside Regular expression. It's off at first, so an expression now finds large and small letters alike unless
  you turn it on.
- Esc in the file browser's filter goes back to the list, also when nothing is typed. In the list, it still closes Blaze.
- **View > Show** has every kind of file now, not only archives and audio files.
- In the file browser with All Files on, a text shows as soon as you stop at it, whatever its extension is, and also
  without one.
- Slideshows pass over text files.
- When a file such as an `.xmp` goes along with a photo that you move, copy or rename, the message says so.

### Fixed

- In the file browser, a click on another file shows it while a song or video is paused. It was only selected, as it still is while something plays.
- A click anywhere in the viewer gives it the keys, also one on the playback bar, a card or a panel. After some of them, they
  stayed with the file browser.
- The card for a video that can't be played is no longer called Error Displaying Image.
- Developed RAW photos look much closer to the camera's own pictures. They were too dark and had a pink tint.
- Mac: RAW photos from newer cameras can be developed, with the system's own RAW support.
- RAW portraits from newer Canon and Fuji cameras stand upright.
- A PNG, JPEG, GIF or WebP is shown whatever it's called. With the ending of a RAW photo, a PDF or a 3D model it gave an error.
- A video with the same name as a PDF, a drawing or a 3D model beside it is listed again.
- A video or song that breaks off in the middle plays as far as it goes. Some stopped a few seconds early, with an error from FFmpeg.
- A specially made video can no longer take gigabytes of memory by saying that its picture is enormous. Its card says that the picture is
  too large for Blaze.
- Windows: some .mpg, .mpeg and .avi videos never appeared, and Blaze then took seconds to close. They play now, and interlaced ones play smoothly.
- The picture of an interlaced video before you play it, and a frame that you copy from it, no longer have jagged edges, also from a DVD. With deinterlacing
  turned off, a copied frame is as it is on screen. Copying a frame from an AVI could give the one before it.
- Windows: after tens of thousands of photos without closing Blaze, choosing a subtitle or audio track, a chapter or a
  title in the menu bar could do nothing, or something else.
- The thumbnail strip no longer downloads photos from OneDrive or iCloud Drive that you haven't looked at. They have a cloud there
  until you do.
- Windows and Linux: a sign typed with AltGr, as on German and French keyboards, no longer counts as the bare key beside a photo.
  AltGr+E, the euro, opened Export.
- Windows and Linux: the loading circle at the top right is below the toolbar. Half of it was hidden there.
- While a drive was busy, the folders beside the file browser could stay away until you pressed a key or moved the mouse.
- Mac: after full screen with F, the window's title went away for a moment with every photo, and the toolbar jumped. It stays now.

## [0.12.1] - 2027-01-01

### Highlights

**Live Photos stay whole.** With All Files on in the file browser, moving or
deleting checked photos could leave a Live Photo's video behind, without
telling you. Moving them could leave an .xmp file behind, too. Both are fixed.

**Easier to install on Windows.** Setup no longer needs Microsoft's Visual C++
runtime, or admin rights to install it.

### Fixed

- With All Files on in the file browser, photos that were moved, copied or renamed could lose what belongs to them: a Live Photo's
  video or an `.xmp` file stayed behind, without a message, even when you couldn't see it. That happened with a filter, for
  example, or when you moved checked photos to another folder. When photos were deleted, the video stayed. Nothing was lost: the
  files are still in the photos' old folder. Now what you can't see goes along. Files that you see and haven't chosen stay, as
  before.
- Windows: Blaze no longer needs Microsoft's Visual C++ runtime on the PC. Where it was missing, Setup stopped to download it and
  asked for admin rights, and the portable version didn't start.
- Windows: a click into the file browser's filter field works right after a click on the photo, too. What you typed there went
  to the photo instead.
- Windows: the toolbar's icons were faint at 125%, 150% and 175% display scaling, with some lines only half as dark as
  others. They're as dark as at 100% now.

## [0.12.0] - 2027-01-01

### Highlights

**Browse your files beside the picture.** Press Command-B, or Ctrl+B on
Windows and Linux, for a file browser with your favorite folders, your
drives and folders you pin. Click a photo, and it's on screen.

**Sort it out right there.** Make folders, and rename, copy, move or delete
files, with Undo for every step. Or drag them to Finder or File Explorer.
Folders show their sizes as you look.

**Rename hundreds of files at once.** Number them, replace part of their
names, or build names from a song's tags or a photo's date. You see every
new name before anything changes, and Undo puts them all back.

**Bring checked photos together.** Press Shift-V to see every photo you've
checked, from every folder. Then move or copy them all into one place.

**See what's in an archive before you open it.** One click in the browser
shows its folders and files. Disc images (.iso) open like archives, too.

**Karaoke.** Songs with CD+G graphics play with their words on screen.

**Some keys have moved.** Quick Sort is Shift and a number now, so a number
typed by mistake can't move your photos. Fit is 9, and Crop to Fill is 8.
You can change them in Settings > Shortcuts.

**On Windows,** the toolbar looks like Windows 11's own, and screen readers
such as Narrator read the toolbar, Blaze's questions, Settings and the
panels.

### Added

- **Browse**, a file browser beside the picture. Press Command-B on the Mac, or Ctrl+B on Windows and Linux. It has a sidebar with
  your favorite folders, your drives, folders you pin yourself and a folder tree, and a list you can sort by name, date or size. On the
  Mac and on Windows it can also show a grid. Click a photo and it's on screen. Hold a key to blaze, and the list keeps up.
- Browse remembers how you left it: list or grid, the order, the size of the pictures, which columns are shown, and how wide it and
  its sidebar are. Which folder it was in, and what you selected or filtered there, is never saved.
- Command-1 shows Browse as a grid and Command-2 as a list, as in Finder. On Windows it's Ctrl+Shift+2 and Ctrl+Shift+6, as in Explorer. Both are in
  the View menu.
- What another program adds, deletes or renames in the folder you're browsing shows up by itself: at once on the Mac and on Linux, and within about
  two seconds on Windows. On a USB stick, a card or a network drive, Windows shows what Explorer does there, and everything else when you come back to Blaze.
- Moving, copying or deleting many files, or large ones, says how far it is, and Esc stops it. What has arrived stays and can be undone, and the rest
  stays where it was.
- Drag the edge of Browse far enough to the left, and its sidebar goes. What stays is a narrow strip with your files. Make Browse wider, and the sidebar is back.
- On Windows, the drives are under This PC in the sidebar with their names, and one you plug in or unplug shows up or goes at once.
- On Windows and Linux, a mouse's back and forward side buttons go back and forward in Browse, as in Explorer, and to the previous and the next photo
  over the picture.
- Folders open inside the list with the Right Arrow. Command-F, or Ctrl+F, filters the list by name, and a menu beside it filters by
  photos, videos, music and other types.
- The browser lists what Blaze can show, or all files if you choose All Files in the menu of file types. The others have their usual icons and can be
  copied, moved, renamed and deleted. The viewer leaves them out. A folder without anything to show says how many other files are in it.
- With All Files on, Blaze moves, copies, renames and deletes exactly what you've selected. Otherwise, a photo takes along the files that belong to
  it and aren't in the list, such as the video of a Live Photo or an .xmp file.
- Opening one of those other files asks first whether another app may have it, and names the app. Blaze never starts programs or scripts. On
  Linux it offers to show the file in the file manager.
- Each folder shows how many items are in it. For folders that the system would ask you about, folders on another drive, and cloud
  folders that aren't downloaded, the number appears once you've opened them.
- Select several files or folders in Browse to view just those together. A row called Viewing then stays in sight above the sidebar. Click it to list
  them, or click its x to go back to the folder you came from. Folders are listed with their files below them.
- Move or copy all the files you've checked into the folder you're in, or into the one you've selected, from the File menu or by right-clicking.
- The top of Browse shows the path. Click a folder in it to go there. Click beside the names, or press Shift-Command-G (Ctrl+L on Windows and Linux), to
  type or paste a path: folders are suggested as you type, and the path to a photo opens its folder with that photo on screen.
- All the files you've checked with V are together under Checked at the top of the sidebar, whichever folders they're in. Shift-V leads there from anywhere. Select
  them there to rename, move or delete them. Point at the entry and click the x to uncheck them all.
- Type the first letters of a name in Browse's list to go to that file or folder, as in Finder and Explorer. The line below the list shows what you've typed. Beside
  the photo, letters are shortcuts as before. Space and Backspace go to the next and the previous photo in both. Return hands the keys to the photo you've selected, and Command-K (Ctrl+K on Windows and Linux) checks files in both places.
- On Windows and Linux, the usual shortcuts work beside the letters: Ctrl+O and Ctrl+Shift+O open a file and a folder, Ctrl+E is Export, Ctrl+I shows the detailed info, and F1
  shows the shortcuts.
- **More shortcuts with Command or Ctrl**, beside the ones you know. Zoom with Command and + or -, fit the photo with Command-9, see it at its actual size with
  Command-0, and turn it with Command-R and Command-L. On Windows and Linux it's Ctrl, with Ctrl+Shift+R to turn it left. They work in Browse's list, too, where + and -
  change the size of the pictures.
- End goes to the last photo, as Home goes to the first. Ctrl+Q closes Blaze on Windows and Linux.
- An eye marks the photo you're viewing, the folder in the list that it's in, and its folder in the sidebar. When Browse shows another folder, Go to Viewed
  leads back to it.
- Rename, move, copy and delete files and whole folders in Browse, and make new ones. Drag them onto a folder, or copy and paste them,
  also from and to Finder or Explorer. Undo takes each step back. Nothing is replaced: a file whose name is taken gets a number.
  Files that you drag to Finder or File Explorer are moved on the same drive and copied to another one, as you're used to there.
- On the Mac, drag the icon in the title bar onto a folder in Browse to move the file you're viewing.
- Rename many files at once. Select them in Browse and choose Rename: replace text, add text, number them, or build the names
  from what's in the files, such as Artist / Album / 01 Title for music, or Year / Month / Date for photos. A list shows every new name
  before anything changes, a slash makes folders, and one Undo brings all the old names back. For one file it's Advanced Rename.
  A long renaming shows how far it is, and Esc stops it.
- That list has a window of its own, beside the viewer. You can go on looking at photos or playing a song while it's open. Click a row to see
  that file, click a heading to sort, and copy rows as text.
- Rename is in the File menu, too, and on F2. It works without Browse, for the photo on screen. For all the files you've checked, there's Rename Checked
  Files. If you leave out the ending of a name, the file keeps the one it had.
- Patterns for names can be typed or pasted as text, too, such as `%artist%/[%album%/]%title%`, and Find takes regular expressions.
- What Find has found is highlighted in the current and in the new name. In a regular expression each ( ) has its own color, and so do the `$1` or `\1` that
  puts it back and the letters it stands for. The ? beside Regular expression lists the most common signs.
- Capitals writes the new names in lowercase, UPPERCASE, Every Word or First word. Extension makes the endings lowercase, or gives them the common form:
  .jpeg becomes .jpg. Each works by itself, too.
- **Karaoke songs with CD+G graphics** (.cdg, and .mcg from CAVS players). The title shows before the song plays, and then the words move with the music and fill the window. That works with the
  .cdg file beside a song of any format, with both in a ZIP, which counts as one song in its folder, and with a raw rip in one .bin file. Damaged graphics are repaired while
  the song plays, and Details say how much was repaired.
- **The Transcript tab shows the words of a karaoke song**, read from its graphics. On Windows and Linux that works with the lettering of most karaoke discs, and on the Mac with any. The line being sung is highlighted, a click on a word goes there, and Copy gives you the lyrics.
- A .cdg file without its song opens as well, and plays silently. Beside its song it isn't listed by itself. Deleting, moving and renaming a song take its .cdg along.
- **Folders have their size in Browse,** in the Size column, with everything that's in them. Blaze adds that up by itself for folders on your computer's own drives, and you can sort by
  it. For anything else, such as a folder on a network drive, right-click it and choose Calculate Size. That also works for several files and folders together. Nothing is downloaded
  for it, and links aren't followed. A size such as "9 KB+" means that some of the folder couldn't be read.
- **An archive's folders are in Browse**, as on a disk: open one in the list or go into it, and Up, Back and the path at the top lead through the archive. All Files lists what Blaze can't show, too.
  What's in an archive can't be renamed, moved or deleted.
- **Disc images** (.iso) open like archives, and so does a .bin file that holds a disc with files. If the copy of a disc was broken off, the files that are missing are still listed, and Blaze says that they're cut off. Images that only use UDF, as many DVDs do, can't be opened yet. Blaze is offered under Open With
  for .cdg files, and on the Mac for .iso files. Double-clicking an .iso still mounts it. On Windows, Blaze is listed for .iso and .7z files under Open With,
  Choose another app.
- The card that stands in for an archive says what's in it: how many photos, videos and songs, and the folders and files at the top. For .tar.gz and similar files, which
  would have to be unpacked for that, it stays as it was. A padlock on its folder means that the names or some of the files are encrypted. In RAR and 7z archives, that's only known when the names are.
- The card of a locked PDF has a real picture, like the others: a page with a padlock. On the Mac, the one of an Apple Photos library has one, too.
- A photo and its Live Photo video, or a RAW file and its JPEG, always get the same name. Nothing is ever replaced.
- Browse is open when Blaze is new on a computer. After that, it opens again with the first folder you open, or when you start Blaze with
  nothing to open, if you left it open. Double-clicking a photo shows just the photo.
- On Windows, screen readers such as Narrator can read Blaze's questions, Settings, the panels and the playback controls. In the Transcript tab they read each line with its time, and
  choosing a line goes there.

### Changed

- On Windows the toolbar is drawn the way Windows 11 draws Explorer's: its icons and spacing, and Windows' own tooltips. Narrator reads each
  button with its shortcut and says whether it's on, and a high-contrast theme's colors are used as they are. The slideshow button fills
  smoothly as the photo's time goes by. In a narrow window the toolbar leaves out buttons rather than crowd them.
- Names with accents are sorted beside their letters, as in Finder and Explorer: Äpfel comes after apfel, and not after zebra. That's also the order in which
  photos follow each other.
- File > Permanently Delete Trashed Items deletes for good what you moved to the Trash or Recycle Bin in Blaze since you opened it, and
  nothing else in there. Sort through your photos with Undo at hand, then free the space in one go. Blaze asks first and lists the
  items, with their size and when you threw them away. The list is never saved, and quitting deletes nothing. The shortcut on the Mac is
  Shift-Command-Backspace.
- On the Mac, moving something to the Trash has a sound, and undoing that has another one, as in Finder. It follows Play user interface sound effects
  in System Settings, and Mute in Blaze.
- Photos with a checkmark are called checked now, and selected are the highlighted rows in Browse. The menus say so, too: Check, Show Checked and Uncheck
  All. The keys are the same.
- Rename, Advanced Rename and Delete are always about what you're looking at: the photo while you view it, or the highlighted rows while you use the list. What
  you've checked never changes that. Commands for checked files say so and count them, such as Rename 12 Checked Files and Move 12 Checked Files to Trash, and
  they include checked files in other folders.
- A slideshow waits while a menu is open, so that a command is about the photo you opened the menu for.
- Moving checked files to the Trash asks first when there are several, or when the one you've checked isn't in sight.
- Command-A or Ctrl+A while you view a photo checks everything you're viewing, even while the list is filtered. In the list, it highlights the rows that are there.
- Shift-V shows the checked files in Browse instead of the Thumbnails panel, which still has its switch. In archives, PDFs and your Photos library it shows
  them in the panel, as before.
- The screen with nothing open has a button that shows and hides Browse instead of Open Folder, which is still in the File menu with the same key. You
  can also drop a folder on the window, as before.
- **Quick Sort's keys are Shift with a number now:** Shift-1 to Shift-9 and Shift-0 for the first ten folders. The numbers alone file nothing any more, so typing a number
  by mistake can't move your photos. Folders 11 to 14 had Shift with 4 to 7 and have no key now. You can give them one in Settings > Shortcuts, and keys you chose yourself stay.
- **Fit is 9 now, and Crop to Fill is 8.** They've changed places, so that 9 and 0 are fit and actual size with Command or Ctrl and without, as in Preview. 0 still goes to actual
  size and back.
- On Windows and Linux, Recursive (This Folder) is Alt+R now, and Ctrl+R turns the photo. On the Mac it's still Control-R. Shortcuts you've changed in Settings stay as they are.
- A folder with nothing in it for Blaze says "No viewable files", and not "No images": Blaze shows videos, music, PDFs and more as well.
- The menus show the shortcut with Command or Ctrl for zoom, fit, actual size and rotate, because that one works in Browse's list as well.
- Command-Return, or Ctrl+Enter, exports only while the Export panel is open. It used to open the panel, too, which E and File > Export still do.
- Keys without Ctrl or Command go by what's printed on them, on every keyboard: on a French keyboard, M mutes from the key marked M. Menus, tooltips, Help and Settings call each key what's printed on it, such as Ù or ^. Linux still shows the US names.
- On a French or German keyboard, a key that the keyboard doesn't print, and whose place prints another shortcut's sign, can't be pressed there any more: Keyboard Shortcuts (/), and on a German keyboard also Slideshow Slower (]). Both are in the menus, and can be given another key in Settings > Shortcuts. Z and X, for random photos, aren't side by side on a French keyboard any more.
- A single-key shortcut you recorded on a non-US keyboard may now be on the key that prints its letter. If one moved, record it again in Settings > Shortcuts.
- Thumbnails of JPEG photos on a network drive come up faster. Blaze reads only the beginning of each photo, where most cameras and
  phones put a small picture, and not all of it.
- Large numbers in messages, menus and buttons are easier to read, such as 1,200 photos.
- Undo still works after you open another folder. A deleted, moved or copied photo, or a saved rotation, can be undone from anywhere,
  and the message says which folder the photo went back to.
- When you come back to Blaze after deleting or moving the file on screen with another program, a message says that it's gone. The
  picture stays.
- On the Mac, the line under the title names the archive you're in, such as "Holiday.zip · 6 of 36".
- On the Mac, an Apple photo library that you come across in a folder has a button that opens your Photos library, instead of
  telling you which menu to use.

### Fixed

- Blaze no longer offers to delete a photo for good only because another program has it open.
- On Windows and Linux PCs with an Intel or AMD processor, a specially made AV1 video or AVIF picture can't overwrite part of Blaze's memory any more.
- When you undo a Quick Sort, Blaze says so if a file that belongs with the photo, such as an .xmp, stayed there because it was changed since.
- Moving photos with Quick Sort from a card that can only be read says that they were copied. Before, it said that they couldn't be moved, and trying again made second copies.
- When you undo a delete and there's a new file with that name, Blaze says so, and you can undo again once that file is gone.
- Everything else waits while Blaze asks you something. While it asked whether to delete a photo for good, Command-Delete on the Mac and the toolbar's Trash button on Windows and Linux still moved other photos to the Trash.
- On Windows and Linux, Space no longer says yes when Blaze asks whether to delete something. It's the key for the next photo, so it was easy to press by mistake. Enter still deletes, and so does Space once you've moved through the buttons with Tab.
- On Windows and Linux, red and orange buttons in dialogs show a frame when you get to them with Tab or the arrow keys.
- On Windows, the toolbar, the file browser and the Open dialog are always drawn while that dialog is open. Blaze could stop drawing them and keep the processor busy until you closed it.
- On Windows and Linux, clicks behind the Open dialog do nothing. They took effect once it was closed, and a click on the toolbar's Trash button moved the photo to the Trash.
- On Linux, a very short tap on Next or Previous in the toolbar works.
- On the Mac and on Windows, full screen fills the display again after you plug in a monitor, unplug it or change its resolution. On the Mac, Blaze stayed as large as the display it was on before. On Windows, the edges of photos were cut off after such a change, and leaving full screen could put the window partly off the screen.
- The card of an archive no longer dims for a moment after you resize the window.
- On the Mac, the card of an archive, and the one for a file that can't be shown, appear and go at once. They faded, which slowed down browsing and left the old card over the next photo for a moment. On Windows and Linux, they started out empty.
- When another program replaces the archive that's open in Blaze, a message says so. Open the archive again, or choose Refresh, to see what's in it now.
- Save Rotation on a photo that's in the folder through a symbolic link rotates the photo itself. Before, the link was replaced with a rotated copy.
- On Windows, a photo or folder that you move to another folder on the same drive gets that folder's permissions, as in File Explorer. Before, it kept the old ones, so others couldn't open it in a shared folder.
- On the Mac, copying a file that's locked in Finder with Quick Sort works. Before, it failed and left a temporary file behind.
- On the Mac, a file that you move to another drive with Quick Sort keeps its creation date.
- When some settings can't be read, the message says that the old file was kept.
- A photo that you edit in another program shows its new version when you come back to Blaze, or to the photo. Before, the old one stayed until you pressed F5.
- On Windows, double-clicking a .7z file opens it in File Explorer again after Blaze is installed. Windows asked which app to use instead. Blaze is now listed for .7z files under
  Open With, Choose another app, not in the Open With menu itself.
- Linux: the menus say Show in File Manager, not Show in File Explorer.
- Describe and Ask wait until the photo they're about is on screen. Right after you opened a folder, they could take its first photo while the last one was still showing.
- The license notices and the About window name three more libraries, which develop RAW photos.
- On the Mac, screen readers get a name for every button in the toolbar, for the triangles in the file browser, and for the fields and sliders in Settings.
- Several folders opened or dropped together all open, as one set, also with files among them. Before, only the first folder opened, or only the files.
- On the Mac, View > Hide Toolbar says Show Toolbar when the toolbar is hidden.
- On Windows and Linux, Tab leaves the search field in the Transcript tab. Before, the field kept the keyboard.
- On the Mac, Edit > Redo is gray when there's nothing to redo. Before, it could always be chosen and did nothing.
- On the Mac, the edges of the panels can be grabbed every time, and the pointer always shows it.
- A video whose drive is disconnected stops and says why. On the Mac it stood still while its time ran on. Photos that couldn't be read come back by
  themselves when the drive does, and a slideshow stops with a message instead of racing through error cards.
- When a drive is disconnected or a server goes away in the middle of moving or copying, Blaze says so and doesn't try the rest one by one. The files stay
  where they are, and half a file left on the drive goes with the next copy.
- A large video sent to another drive with a Quick Sort key says how far it is, and Esc stops it. Before, Esc quit Blaze or did nothing.
- Quitting a second time while a large file is copied no longer leaves half of the file behind.
- A file moved to another drive with a Quick Sort key leaves its old place only while its copy is still there and is really its copy. Before, the only copy
  could be lost if another program, such as one that syncs folders, took it away or replaced it at that moment.
- On a network folder or another drive without a Recycle Bin, Blaze no longer offers to move several files to one before it says that they'd be
  deleted permanently.
- Undo of a Quick Sort copy on a drive without a Trash or Recycle Bin only deletes the very file that Blaze made.
- A drive or server that has stopped answering no longer freezes the window when you delete the photo you're looking at, save its rotation, undo, export, or
  on Windows paste or drop files.
- The Details panel shows the year of WMA, WavPack, Monkey's Audio and TTA files that were made with FFmpeg.
- On Windows, Blaze no longer opens as a white window when it was last closed on a monitor plugged into the computer's
  built-in graphics while it draws on a graphics card. Before, the picture and toolbar didn't appear there until the window
  was moved.
- Zooming at the pointer keeps the spot under it in place when there's a toolbar or menu bar above the picture. Before, it
  slid away a little with every step.
- The Describe tab names the key you've given to Describe, not always D.
- If a drive is unplugged when you press Undo, Blaze says so and tries once more the next time, instead of giving up on the photo.
- When you undo a Quick Sort while the folder you sorted into is open, the photos disappear from it at once. Photos that are still
  on their way when you open that folder show up in it.
- Holding down Return no longer answers a question, such as whether to delete several files, before you've read it.
- When checked photos can't be moved to the Trash or Recycle Bin, Blaze Viewer stays at the photo you were on instead of the next one.
- On the Mac, a file that's locked in Finder says so when you delete or rename it, instead of asking whether to delete it for good.
- On the Mac, holding down Command-Delete moves one photo to the Trash, and not one after another until you let go.
- In a folder whose files are only in the cloud, as in OneDrive or iCloud Drive, looking at a photo downloads that one and its neighbors. Blaze used to
  fetch about sixty. While you hold a key to go through them, it still reads far ahead.
- On the Mac, Next Folder and Previous Folder go over folders that macOS would ask you about, such as Documents or Music. If you open one yourself, they work
  as usual inside it.
- Deleting a photo that another program has deleted already goes on to the next one and says so. Before, Blaze asked whether to delete
  it for good, and then said that it couldn't.
- On the Mac, Esc and Return work again in the transcript's search. Esc leaves the search, and Return plays from what was found.
- On Windows and Linux, the Open dialog starts in the folder you last opened, also right after Blaze has started. Before, it could
  start in the folder Blaze itself is in.
- On Windows, Undo brings back a deleted photo again when the Recycle Bin holds a shortcut. Before, a single shortcut there
  meant no deleted file could be undone.

## [0.11.2] - 2026-12-29

### Highlights

**Go to a chapter from Details.** Click a chapter's time in an audiobook,
a podcast, or an album in one file, and playback goes there.

**Shortcuts follow your keyboard.** With Command or Ctrl, the letter printed
on the key counts. On a French Mac keyboard, Command-Q quits again.

**Full screen on the Mac is smoother.** Globe-F enters the Mac's own full
screen, the window comes back as it was, and leaving with F is faster.

**Typing stays where you type.** On the Mac, keys meant for a text field
could act on the photo after you had been in another app.

**Speech models load once.** On Windows and Linux, going through several
recordings no longer loads the model each time.

### Added

- **Go to a chapter from Details.** In an audiobook, a podcast, or an album in one file, click a chapter's time to go there.
- Details shows which program a PNG or JPEG was last saved with, if the file says so. When an editor has left out something, such as the workflow of an AI image, you can see where it went.

### Changed

- **Mac: Globe-F enters the Mac's own full screen,** as the View menu shows. F alone is still Quick Full Screen.
- A shortcut with Ctrl, Command or Control that you recorded on a French, German or other non-US keyboard may now be on the key that prints its letter. If one moved, record it again in Settings > Shortcuts.

### Fixed

- Mac: The Globe key with a letter belongs to macOS again. Globe-D starts dictation instead of Describe, Globe-E opens Emoji & Symbols instead of Export mode, and Globe-Control-C no longer copies the photo.
- Mac: You can go from Quick Full Screen straight into the Mac's own full screen. View > Enter Full Screen and Control-Command-F did nothing there.
- Mac: In the Mac's own full screen, the View menu now says Exit Full Screen.
- Mac: After the Mac's own full screen, the window goes back to the size and place it had. Unless Blaze had been started with a file, it came back smaller and in the middle of the screen, and stayed that way the next time.
- Mac: A text field keeps the keyboard when you come back to Blaze from another app or Spotlight. The next keys you typed could act on the photo instead.
- Mac: A key typed into a password prompt is no longer saved as a shortcut while Settings waits for one.
- Mac: Closing the window while a second rotation of a photo in your Photos library was waiting no longer keeps Blaze running without a window.
- Mac: Quitting waits at most five seconds for changes to your Photos library. If a rotation was still waiting, Blaze says that it wasn't saved, or that Photos hasn't confirmed it yet.
- Mac: The file you started Blaze with from a terminal opens from Finder the first time you ask for it again.
- Mac: Previous, Next and Random work from the toolbar's overflow menu in a narrow window.
- Mac: Show in Finder in the toolbar is greyed out when there's nothing to show, and a button you add with Customize Toolbar shows the current state right away.
- Mac: With a Japanese, Chinese or Korean input method, Return, Esc and the arrow keys stay with the word you're composing in the transcript's search field.
- `--start-at`, `--shuffle` and `--reverse` only apply to what opens first, not to files you open later.
- Clicking a thumbnail right after deleting a photo opens the photo you clicked, not the one after it.
- Mac: Leaving Quick Full Screen is about four times faster, and the window no longer slides on the way. A playing video keeps running more smoothly through it.
- Mac: Settings opens over the photo when Blaze is in the Mac's own full screen. It opened on the desktop, and the Mac switched there.
- Mac: Browsing a network share no longer waits for the icon in the title bar. For a file there, the icon now appears when the pointer is over the title. A share that was slow or had stopped answering could hold the window.
- Shortcuts with Ctrl, and with Command or Control on the Mac, go by the letter printed on the key, on French, German, Dvorak and other keyboards. On a French Mac keyboard, Command-Q quits again instead of selecting every photo. Select All, Undo and Settings work from their own keys, too. The digit row and the keys without Ctrl or Command stay where they are.
- In a small window, the times under a zoomed-in waveform no longer print over the title of the chapter or track that's playing. The waveform is a little shorter instead.
- Before a song or module plays, the bar shows the same length as its card and as while it plays. It could say a second more until then.
- On Windows, a window restored from the taskbar is drawn again at once. It could stay pale, without its toolbar, until the pointer moved over it.
- On Windows, when the window grows, a long Details panel is drawn down to its new bottom at once. The new part stayed blank until the pointer was over it.
- On Windows, the edge under the menu bar keeps the menu bar's color. After the window was moved and resized at once, it could show a slice of the menu's labels, and in dark mode at 175% it was a light line.
- In a narrow Details panel, the Copy prompt and Copy parameters buttons of a generated picture go on a line under their heading instead of over its end.
- On Windows, running Setup again over an install keeps the downloaded speech models and engine. They had to be downloaded again. They are kept in `%LOCALAPPDATA%\BlazeViewer Data` now, are moved there by themselves, and uninstalling removes them.
- On Windows and Linux, going through recordings with the Transcript tab open no longer loads the speech model again for each one, which took hundreds of MB and the graphics card each time. A recording that isn't playing is transcribed once it has been on screen for half a second, and the model is freed a minute after nothing needs it.

## [0.11.1] - 2026-12-28

### Highlights

**Three crashes on the Mac are fixed:** when you closed the window with
Command-W or the red button, when you opened Blaze for the first time, and
when it started in full screen.

**Music plays on when Blaze is hidden.** On the Mac, Play Folder stopped
after the current song once nobody could see the window.

**Camera data you can read.** Details says f/1.78 and 1/700 s, without a
dozen decimals.

**Small labels stay small in Quick Look.** A P-touch label is shown at no
more than four times its size on tape.

### Changed

- Details rounds camera data: f/1.78 instead of f/1.7799999713880652, 0.6 s for a long exposure, and coordinates as 43.65247° N.
- Quick Look on the Mac shows a small P-touch label at no more than four times its size on tape, instead of filling the window with it.
- The Playback menu says Mute, instead of Mute Video and Live Photo Audio.
- When some of the files you open together are missing, Blaze shows just the others. It used to open the whole folder when only one was left.

### Fixed

- Mac: Blaze quit unexpectedly when its window was closed with Command-W or the red button.
- Mac: Blaze could quit unexpectedly the first time it was opened.
- Mac: Blaze could quit unexpectedly every time it was opened, when it had last been used in full screen or was set to start in full screen.
- Mac: after quitting in macOS's own full screen, the next window has its old size again instead of filling the screen.
- Mac: F leaves macOS's own full screen. It used to leave a window without a title bar behind.
- Mac: Play Folder goes on, and a transcript gets finished, while Blaze is hidden, minimized or covered by another window.
- Mac: when macOS lacks the language for a transcript, Blaze says so at once and offers to download it, instead of staying at "Listening…".
- Going back to another language or audio track shows its transcript and subtitles again, not those of the last one.
- A film that you'd started and that can't be reached anymore is no longer opened again and again.
- Windows and Linux: a long message takes a second line in a small window instead of losing both its ends.
- A default shortcut that you clear stays cleared after a restart.
- Windows: Blaze opens again right after you quit it with an update ready, as the new version. It used to close without a word while the update went in. This helps from the next update on.
- Windows: choosing Transcribe for a video with subtitles says where to get a speech model when there's none, instead of staying at "Listening…".
- Windows: a speech model that can't be downloaded, for example because the disk is full, keeps saying why, and it can be canceled.
- Windows: sound follows a default device that changes while Blaze is still switching to another one.

## [0.11.0] - 2026-12-28

### Highlights

**Music, podcasts and audiobooks.** They show up among your photos and
videos, with their cover and a waveform you can click, drag and zoom into.
Blaze plays nearly everything, even old tracker modules.

**Read what's said.** Press W for a transcript of a podcast or a video.
Click a word to go there, search it, or copy it. It's made on your own
computer, and on the Mac Blaze can tell the speakers apart.

**Subtitles for videos that have none.** Press C, and they appear while it
plays.

**Faster and slower.** Play anything at half to four times the speed,
without voices getting higher or lower.

**Brother P-touch labels.** They open like any picture and look the way
they print, barcodes and all.

**No waiting for slow drives.** A drive that's asleep or gone no longer
holds up the window or the photos on your other drives.

### Added

- **Play your music and other audio files.** Songs show up among your photos and videos, with their cover, or
  a card with their title, artist and album when they have none. Press P to listen. The bar, the volume and
  the keys are the same as for videos, and so is the Play/Pause media key. The music stops when you move on.
  A song's playback bar stays on screen. Tab hides it, or brings it back.
- A waveform under the cover shows where you are in the song, fine enough to find a short sound in a quiet
  recording. Click it to go somewhere else. If you'd rather
  see the song's frequencies, choose Colored waveform or Spectrogram under Show audio as in Settings > Playback.
  Colors go from red for low tones to violet for high ones. With None, there's only the cover.
- **Zoom into the waveform.** Turn the mouse wheel over it, pinch, or use the + and - beside it, until you see single
  words and the pauses between them. It glides along while it plays. Drag it, or slide it with two fingers, to move
  to another moment, or click one.
- After a jump to somewhere else in a recording, a small button with an arrow and the time, such as 42:10, takes you back
  there. It stays for a few seconds, in case the jump was a slip.
- Audiobooks, podcasts and albums in a single file have their chapters in the bar and the Playback menu.
  The title of the one that's playing is under the waveform.
  That includes cue sheets and Ogg files made of several songs. Podcast chapters that come with a picture
  show it while they play.
- Podcasts, audiobooks and recordings of 10 minutes or more go on where you left them, as videos do. Both
  remember it until you quit now, even when you open other folders. Nothing about it is saved.
- Come back to a film or a podcast you left partway, and it's shown paused right there. Press P to go on. Space
  and the arrow keys take you to the next file, as anywhere else.
- Details lists a song's tags, sound format and lyrics.
- The card and Details say how a song is encoded: "MP3, 128 kbps CBR" or "Opus, 96 kbps VBR".
- Blaze plays MP3, AAC, M4A, M4B, FLAC, WAV, AIFF, Ogg Vorbis, Opus, Speex, WMA, Apple Lossless, Monkey's
  Audio, WavPack, Musepack, TTA, TAK, Shorten, DSD, AC-3, DTS, TrueHD, AMR, GSM, CAF, AU, VOC and Matroska
  audio, in folders and in archives.
- Tracker modules from the Amiga, demos and old games play too: MOD, XM, IT, S3M and others. Their notes go by
  while you listen, with a bar for how loud each channel is. Details shows the author's message and the names
  of the samples, where many of them left greetings.
- **Play films, podcasts and songs faster or slower**, from half to four times the speed, without voices
  getting higher or lower. Press < and >, use the arrows in the playback bar, or click the number between them
  to pick a speed. A double-click on it goes back to 1×. The sound changes without a break. The speed stays for the next film or podcast until you
  change it or quit. Songs start at normal speed.
- **Read what's said in a video, a podcast or any recording** (Mac). Press W for
  the new Transcript tab in the sidebar. It writes everything down in paragraphs, with the chapters as headings, and
  marks the sentence you're hearing. Click any word to go there. Press ⌘F to search, and pick a place from the list. A video's
  own subtitles are used when it has some. Otherwise Apple's speech engine listens, on macOS 26 or later. It all
  happens on your Mac, nothing is sent anywhere, and the text is gone when you leave the folder. For a video in an
  archive, or a video in Apple Photos that's only in iCloud, press Play first. For one in iCloud, Blaze streams a small
  version, and the words are still found on your Mac.
- **See who says what in a transcript** (Mac, macOS 26 or later). Choose Tell Speakers Apart in the menu at the bottom of the
  Transcript tab, and each paragraph has its speaker above it, in a color of their own: Speaker 1, Speaker 2. Click a
  name, or the pencil beside it, to change it in the whole recording. The first time, Blaze downloads two small models
  (20 MB) from Hugging Face. After that it all happens on your Mac. A small circle at the bottom shows how far it is.
  With only one voice there are no names, and the line there says so.
- **Subtitles for videos and podcasts that have none** (Mac, macOS 26 or later). Turn on Settings > Playback >
  Automatic transcription, and Blaze shows what's said while it plays. Or press C, and it holds for the next videos
  until you quit: those with subtitles of their own show them, and the others are transcribed. On a podcast or another
  recording the words appear under the cover. Apple's speech engine does it on your Mac, and nothing is sent anywhere.
- **Transcription on Windows.** Settings > Playback > Transcription Models lists two speech models: Parakeet v3
  (356 MB), quick on any PC, and Whisper Turbo (574 MB), the most accurate for English, which uses the graphics card.
  Click Download, and Blaze fetches the model from Hugging Face and its speech engine from our server (5 MB, and 12 MB
  more for the graphics card), then uses it right away and remembers it. Press W for the Transcript tab or C for
  subtitles, or turn on Automatic transcription. Speech is recognized on your PC, and nothing is sent anywhere. Remove
  takes a model away, and the engine with the last model that needs it. The installer stays as small as before.
  On Windows on ARM the engine comes with Blaze (3 MB) and runs on the processor. Parakeet is the one to choose there,
  since Whisper Turbo may not keep up with playback.
  Whisper sometimes writes words over music or silence: with Whisper downloaded, **Skip music and silence** in the same
  place has it listen for voices first. Songs keep their lyrics either way.
- The parts you download, such as a speech model, can be repaired without waiting for the next version of Blaze. If you have
  one, Blaze asks our server once a day whether there's a repaired version. It sends nothing about you or your files, and only
  takes what we have signed. Without such a part it doesn't ask.
- View > Show > Audio Files hides songs while you browse, or brings them back. Slideshows pass over them.
- **Play a folder of music.** Turn on Playback > Play Folder, and when a song or recording has played to its end,
  the next one in the folder starts, passing over photos and videos, and stopping at the end of the folder. Each
  song starts at normal speed, and a long recording where you left it. Blaze remembers the setting. For now
  there's a moment of silence between songs. The next and previous buttons and keys go from song to song and keep
  the music playing, and so does clicking another song in Thumbnails.
- **Quick Look for music on Mac.** Select a song in Finder and press Space to hear it, for the kinds that macOS
  can't play itself: tracker modules such as MOD, XM, IT and S3M, and Monkey's Audio, WavPack, Musepack, TTA, TAK,
  Shorten, DSD, DTS, TrueHD, GSM, VOC and Matroska audio. Modules show their notes and the names of their samples,
  and other songs their cover, artist and album. Click the waveform to go somewhere else.
- **See which photos are shared, on Mac.** A photo in the Shared Library of Apple Photos has a mark with two people in
  the info line, and Details says so.
- On Windows, music and films keep playing when the sound moves to another output: unplug your headphones or
  plug in new ones, and they go on from where you were, at the same speed and volume. Paused, they stay
  paused.
- **Hide archives while browsing, on the Mac too.** View > Show > Archives takes ZIP, 7z and other
  archives out of the folders you browse, or brings them back. Opening an archive yourself always
  works.
- **Brother P-touch labels** (`.lbx`) show as they print: text, pictures, barcodes, QR codes, tables and shapes, in the
  tape's colors and sharp at any zoom. Details has the label's size on tape and lists what can't be drawn. A date that's
  set at printing shows today. Where P-touch Editor is installed, on Mac or Windows, Blaze uses its fonts, borders and
  clip art. Elsewhere it uses similar fonts and leaves fancy borders and clip art out. The Text tab (T) has a label's words
  and what's in its barcodes, exact and ready to copy. On the Mac, Quick Look shows labels, too.

### Changed

- Settings says what Describe sends to your model server along with a photo: its name and folder, date, camera and location,
  unless you write your own prompt.
- Settings > Video is called Settings > Playback now, since it's for music as well. The font, size and colors
  of subtitles are under Subtitle Appearance there.
- **Details, Help, Folders and the other panels are easier to read over a bright photo** (Windows, Linux). They let
  much less of it through, the toolbar and the info line too, and the small gray text in the dark theme is lighter.
  The setting is called Settings > Appearance > Panel opacity now, as on the Mac, and starts at 92% instead of 75%. If
  you had picked a value of your own, it's kept, but goes no lower than 50%.

### Fixed

- **Tens of thousands of folders no longer freeze Blaze on the Mac.** With Folders open in such a place, the app
  stopped answering and could quit. The panel now draws only the folders you can see, on every platform.
- **The next photo no longer waits for Details.** With Details open, Blaze read each photo a second time before it
  answered the next key, which could take seconds on a slow network drive. The details now come along with the photo.
- **Copy Image Details is always about the file that's there now.** If another program has changed a photo in the
  meantime, Blaze notices when you copy its details or open them, and shows the new photo, too.
- Details and Copy Image Details say so when a file can't be read. It looked as if the photo had no data.
- A drive that has stopped answering no longer keeps the details of photos on other drives waiting, and after ten
  seconds Blaze tells you that nothing was copied.
- **A drive that has stopped answering no longer holds up photos on the others.** Open a folder on another drive, and
  its photos load right away. Quitting doesn't wait for the drive either.
- **A drive that has stopped answering no longer freezes the window** (Mac). Going to the next photo did that, even when it
  was loaded already. The Open dialog comes up in your Pictures folder then. On a network drive that works, each step
  also has a few less trips to wait for.
- On Windows, Blaze also notices a photo that another program has changed without changing its date.
- **Opening something from a slow drive no longer freezes the window.** That goes for photos, archives, folders and
  lists of files, whether you launch Blaze with them, drop them or choose them in the Open dialog. What you had open
  stays on screen meanwhile. After a moment a small note at the top says what's being opened, with a Cancel button.
  If the drive never answers, what you had open stays, and a short message says that Blaze couldn't find the files.
- Playing a Blu-ray folder that's still copy-protected says so, and so does one whose files are empty because copying
  didn't finish. On Windows, Blaze blamed the video container.
- Crafted `.tar.zst`, SVG, STEP and 3MF files can no longer crash Blaze, use up all memory or keep it busy for hours.
- Opening an archive that begins with a film no longer holds up the window while the film is unpacked.
- On Linux, Describe could stop with a connection error when nothing was wrong with the connection.
- **A question for the AI is always about the photo you asked it for.** If another one came up while you were typing,
  Blaze sent that one. Now it says that the photo is gone.
- Choosing another AI model or server in Settings also stops a photo that was still on its way to the old one.
- Undo pressed twice quickly no longer forgets a saved rotation whose photo is still on its way back.
- Opening a second archive while Blaze asks for a password shows the right name in the question.
- A new album in Photos no longer takes a number key back that you've given another album meanwhile.
- On Linux, two open Blaze windows no longer get in each other's way when there's an update.
- `--start-at`, `--shuffle` and `--reverse` work with several files on the Mac, too.
- Hiding Folders while a slow drive was still being read kept Blaze busy until you quit. Now it rests.
- The numbers beside the folders in the Folders panel keep up while Blaze is still finding photos. They could stay at
  the first number it found, or show photos that are gone.
- On the Mac, Folders scrolls to the folder you're in when you open it. In a long list it stayed at the top.
- Subtitles inside MP4 and MOV videos show on the Mac when you turn subtitles on, in your own style. Before, macOS
  decided by itself whether to show them, and C made no difference.
- Subtitles inside a video in an archive show while it plays. Before, only separate subtitle files did.
- A large video in an archive takes far less memory, about its own size. It was unpacked several times at once.
- On a Mac with Apple's SF Pro fonts installed, Blaze took about 800 MB more memory than it needed, and longer to
  open.
- **Photos in ZIP and other archives show their resolution** in the info line. It said how large the file is
  instead.
- **SVG files show the photos and logos inside them.** They were left out, and an SVG with nothing else in it came up
  empty.

## [0.10.0] - 2026-12-24

### Highlights

**Your Apple Photos library, on the Mac.** Browse it at Blaze's speed, with your
albums, Live Photos, videos and the photos in iCloud. Add to albums, mark
favorites, rotate and delete, all from the keyboard.

**Select photos and handle them together.** Press V, or click the circle on a
thumbnail. Then move, copy or delete them all at once.

**Slideshows that play.** Your videos, Live Photos and animations can play as
part of the show.

**Dates while moving fast.** Race through years of photos and see when each one
was taken.

**Refresh.** Files that were added or changed show up with F5, or
Option-Command-R on a Mac.

### Added

- **Your Apple Photos library, on the Mac.** Choose File > Open Photos Library (Option-Command-O) to
  browse it at Blaze's speed, with your albums, favorites and media types in the panel on the left.
  Videos, Live Photos and animated images play, and a Live Photo set to Loop or Bounce repeats. macOS
  asks for your permission first. Hidden photos stay hidden.
- All Photos goes from the oldest photo to the newest, like in Photos, and opens at your newest one. Space
  goes forward in time and Backspace (⌫) back. After the newest photo comes the oldest again, and Blaze
  tells you when that happens and which key takes you back.
- Photos that are only in iCloud show right away in a smaller size, and the original loads when you
  stay on one for a moment. Photos keeps what it downloads on your Mac. With less than 16 GB free,
  Blaze stops loading originals as you browse. To use less space, or to load more ahead, change
  Photos from iCloud in Settings > General.
- In the library, Command-G goes to a date or time. Type it any way you like, such as "aug 2019" or
  "yesterday evening". The date and place a photo was taken show in the info line and in Details, in the
  local time of that place. Blaze looks places up on your Mac, not on the internet.
- Add photos to your albums from a list or with the Quick Sort number keys, mark favorites, and take
  photos out of an album. Make a new album with the + beside Albums, or right-click an album to rename
  it. Undo takes back each of these.
- Command-Delete in an album only takes the photo out of that album. Anywhere else it deletes the photo
  from your library, and macOS asks first. With iCloud Photos, that deletes it on all your
  devices, and in a shared library for everyone. For about 30 days, you can recover it in Photos,
  under Recently Deleted.
- A burst shows as one photo, with the number of photos on its thumbnail and in Details. Press P or Enter
  to go into it and look through all of them, and P again to go back. In there, you can mark, add, rotate
  or delete one photo at a time. Deleting the one that stands for the burst deletes all of it, except the
  ones you've picked in Photos.
- Save Rotation works in the library too. It's an edit like those made in Photos, so the original is
  kept, and Revert to Original in Photos brings it back. HDR, Live Photos and the camera data survive.
  Photos you've already edited in Photos are left alone, so you don't lose those edits.
- Photos that arrive while the library is open, such as from your iPhone, show up by themselves. After
  you edit one in Photos, choose View > Refresh.
- Describe (D) and Ask work in the library too, on photos and videos, with the same settings as for
  folders. Neither downloads the original from iCloud. Descriptions there are only made when you ask:
  Auto-describe doesn't apply in the library.
- Not in the library yet: search, shared albums, and copying or exporting videos.
- **Select photos, then move, copy or delete them together.** Press V to select the photo you see,
  or point at its thumbnail and click the circle. Shift-click a circle to select everything in
  between. A round check marks what's selected.
- The Thumbnails panel can show only the selected photos (Shift+V). Next, Previous and the
  slideshow then go through those alone. The buttons below send files to one of your Quick Sort
  folders or to the Trash, and one Undo brings them all back. The first button says Copy to… when
  every Quick Sort folder you've set copies. On a drive without a Recycle Bin, Blaze asks before it
  deletes them for good, and nothing changes until you answer.
- While photos are selected, a small count at the top right shows how many. Click its circle to select or
  deselect the photo you see, and its number to look at all of them. Point at it to see the X that
  deselects them all. Undo brings a selection back.
- **Select All** (Command-A, or Ctrl+A on Windows and Linux) selects everything in the open folder,
  archive or album, and says how many that is.
- Each folder keeps its selection until you quit. Nothing about it is saved, so Blaze asks before
  it quits when five or more photos are selected in folders or in your photo library.
- **Slideshows can play your videos and Live Photos.** Turn on Play videos and Live Photos in slideshows in
  Settings > General. A video plays to its end, and Space goes on to the next photo. A Live Photo plays and
  then shows its photo for the usual time, and an animated image plays at least once through. A video that
  doesn't start or gets stuck makes way for the next photo. Left alone for an hour, a slideshow of your
  Photos library doesn't load any more videos from iCloud.
- The slideshow button in the toolbar fills up as the slide goes by. During a video, it shows how far the video is.
- **Dates while moving fast.** Hold a key to race through your photos, and once they fly past too fast to
  see, the date goes by: when each one was taken, or when its file was last changed. Choose the format, or turn it off,
  in Settings > General. On Linux, the system format is 2019-08-24 with 24 hours.
- Right-click a folder in the Folders panel to show it in Finder or File Explorer, copy its path or give it a
  Quick Sort key. Not yet on Linux.
- **Refresh**, in the View menu, reads the folder again and stays at the photo you're on. Use it when files
  were added or changed while Blaze was open. The key is F5, or Option-Command-R on a Mac.
- **Home** goes to the first photo of a folder or archive, or to the first page of a PDF. It's in the
  Go menu too, and you can choose another key in Settings > Shortcuts. On a MacBook, press fn and the Left Arrow key.

### Changed

- When you go past the last photo in a folder, Blaze still starts over at the first, and now it says so.
- On Mac and Windows, copying an animated GIF copies the whole animation, not just one frame. On the Mac
  an animated PNG does too. To save a single frame, pause and choose Export. On Windows, Word pastes the
  whole GIF, and browsers still paste one frame. On Linux, Copy still takes the frame you see.
- The blank window is tidier. The keys for Next and Previous sit at the bottom, under a
  Navigation heading.
- On Windows and Linux, the key fields in Settings > Shortcuts are a little wider, so they line up.
  Number pad keys show as "Num -" or "Num 7" rather than "NumpadSubtract" or "Numpad7", as on the
  Mac, there and in the menus. Your saved shortcuts don't change.

### Fixed

- On Windows, Describe, Ask, Copy and Export work on a video that has played to its end. Many MP4 videos
  showed an error from Media Foundation there instead.
- When Apple's on-device model isn't ready, Blaze no longer claims that it's still downloading. It says
  that your Mac can run it, and what's in the way if it can tell, such as Siri being set to another
  language than your Mac. A link takes you to the right page in System Settings.
- If you ask for a description before Apple's on-device model is ready, it starts by itself as soon as
  the model is, as long as you stay on that photo with the panel open.
- On Windows and Linux, the Ask window names the right keys, Ctrl+Enter.
- On Windows, a shortcut changed in Settings shows in the menus at once, not after the next start.
- On Windows, deleting `x.jpg` and then `x.jpg.jpg` from one folder in the same second, with file
  extensions shown, no longer lets Undo bring back the first file under the second's name. When the
  Recycle Bin can't tell them apart, there's no Undo for it rather than the wrong file.
- Configure Slots… in the Quick Sort menus always opens Settings on its Quick Sort tab.
- On Windows, a folder whose name has an "&" in it shows its name in full in the Quick Sort menus. The
  "&" went missing and the next letter was underlined.
- On Windows, clicking a panel right after closing a right-click menu works without moving the mouse
  first.
- Blaze leaves Apple photo libraries alone. Opening your Pictures folder no longer looks inside
  Photos Library, shows its internal copies or asks for access to all your photos. The library
  gets a card of its own, and nothing in Blaze can move, change or delete a file inside one. On the
  Mac, the card says how to open your library. Windows and Linux can't open one yet.
- Tab hides the Thumbnails panel when it's the only panel open, and brings it back.
- A PNG or WebP that's marked as animated but has only one frame no longer shows a Play hint.
- On the Mac, the slideshow time in the toolbar counts along while you hold [ or ].
- On the Mac, videos no longer flash black for a moment when they start.
- The Text tab no longer says "Reading text…" forever for a file that can't be shown.
- A screenful of photos that can't be read no longer keeps the other thumbnails from showing.
- The Thumbnails panel always fills completely. With more than 24 thumbnails in view, some
  could stay blank until you scrolled.
- Blaze no longer decodes some photos twice, which happened when the computer was busy or many
  thumbnails were ready at once.
- A photo could stay soft until the next key press if it finished loading at just the wrong
  moment.
- A slow copy, such as text from a large photo, no longer replaces something you copied after it.
- Pause works at once while a video is loading or has just been moved to another spot. Blaze ignored it
  until the video played on.
- Undo right after a slow Quick Sort waits for that sort. It took back whatever you did before it.
- Quick Sort no longer moves a video along with an archive, PDF or 3D model of the same name. A Live
  Photo still takes its video with it.
- Messages on the console only name your files when you start Blaze in a terminal. Some Linux desktops
  keep those messages in the system's log.

## [0.9.1] - 2026-12-22

### Highlights

**Safer with your files.** Quitting waits for photos still being moved, copied
or exported. Delete, Undo and Save Rotation change only what you asked them to.

**More private copying.** Copy leaves out a photo’s location and camera details
unless you ask for the complete original file.

**Simpler keys.** The arrows change photos, Enter opens and plays, and X jumps
to a random photo. Esc in full screen asks before it quits.

**Folders of discs.** Open a folder of DVDs or Blu-rays and step from one to
the next.

**Movies on Linux,** with sound and subtitles.

**File names in more languages.** Korean, Japanese, Chinese, Arabic, Hindi and
others now read correctly on Windows and Linux.

### Added

- Movies play on Linux, with sound, subtitles, chapters and audio tracks.
- **Settings → General → Esc in full screen** chooses what Esc does there: quit, ask first,
  or leave full screen.

### Changed

- The Left and Right arrows go to the previous and next photo when the photo fits the window.
  Zoomed in, they still move around it. They still seek a video and turn a 3D model.
- Enter opens an archive or PDF and plays or pauses a video, like P. Random is now X and
  Previous Random is Z, side by side, or Shift+X. If you've saved your own shortcuts, they
  stay as they are.
- On Mac and Windows, Copy puts only the picture on the clipboard, without the photo's location,
  camera details or other metadata. The original file used to go along, and some apps pasted it.
  Blaze Viewer now asks whether to copy the complete original file instead, until you choose
  **Remember my choice**. Change it in **Settings → General → Copying a photo**.
- Opening a folder of DVDs or Blu-rays shows the discs. Each film is one item, and a disc of
  episodes shows each episode. Space and Backspace move between them, and P plays.
- In Export, Enter presses Export….
- Before AI descriptions are set up, Describe and Ask say what they need.
- Longer messages stay on screen longer.
- When Quick Sort can't move or copy a file, the message names the file and the folder, and says
  why when it can, such as a full disk.
- Pressing a key that has nothing to do, twice in a row, shows which keys change photos.
- Esc in full screen asks before it quits, unless you choose otherwise. Press Esc again to
  stay. In a window, Esc still quits.
- Files and folders sort by number the way Finder and Explorer do, so photo2 comes before
  photo10 and comics open in page order. Archives use the same order, with files before
  folders.
- Updated the video library, FFmpeg, to 8.1.4, a bug-fix release.
- On Mac, updated Sparkle, which installs updates, to 2.11.0 with security fixes.
- The Windows installer shows the current Blaze Viewer logo and artwork.
- On Windows and Linux, About shows the full Blaze Viewer logo, and the app icon no
  longer has a faint white tint inside its frame.
- Blaze Viewer's source code is now under the PolyForm Perimeter License 1.0.1.
  You can use, change and share it, but not to offer a competing product.
  Version 0.9.0 and earlier keep their original license.

### Fixed

- Previous Random goes back to the photo you were on. After a single jump, it could show an
  unrelated one.
- A permanent delete now always applies to the file named in the question, even if the
  folder changes while the question is open. If that file is no longer open, or another one
  has taken its place, nothing is deleted.
- Files that another program changes while Blaze Viewer is moving, exporting, rotating or undoing
  keep the newer version. That includes photos waiting their turn in Quick Sort.
- Undoing a Quick Sort copy never removes the last copy of a photo.
- Changing a setting in one Blaze Viewer window no longer undoes a change made in another.
- A video whose sound opens late no longer jumps back when the sound starts.
- On Mac, if a file can't be saved or sorted while Blaze Viewer is quitting, it says so.
- On Linux, a video keeps playing when the sound stops responding.
- Playing while the next photo is still loading waits for it. The video before it could start
  again on top.
- Deleting a Live Photo also deletes its movie, and Undo brings both back. A video that
  only has the same name is left alone.
- A Live Photo with a dot in its name, such as `Beach.2025.jpg`, plays its own movie.
- Undoing a delete while a folder is still loading keeps the photo on screen and the
  file list in step.
- Save Rotation changes only the photo's orientation. The date, location and other camera
  details stay exactly as they were. If a photo's metadata can't be read, Blaze Viewer says
  so and leaves the photo alone.
- Photos with one unusual metadata tag now show the rest of their details, and turn the
  right way up.
- An image file that claims an enormous size now shows an error. It could close Blaze Viewer.
- An SVG draws only what's inside the file. Pictures it links to elsewhere are left out.
- Exporting an SVG, a CAD drawing or a 3D model writes exactly the size shown in Export.
- JPEGs more than 16,384 pixels wide or tall open on Linux and are no longer marked as
  damaged.
- A damaged file inside an archive no longer stops other pictures from loading.
- One setting that Blaze Viewer doesn't recognize, such as one from a newer version, no longer
  resets all your settings. It's kept in settings.toml. If the file is damaged, Blaze Viewer
  keeps what it can read and saves the old file as settings.toml.bad. A Quick Sort folder that
  no longer says whether to move or copy is turned off.
- Quitting with files still waiting in Quick Sort finishes them first, then quits. Quit
  again to stop right away.
- Quick Sort copies to another drive appear under their real name only when they're
  complete, and keep their date on Linux. If the original can't be removed, such as on a
  locked card, Blaze Viewer says so and keeps the photo in the list.
- Quick Sort never replaces a file that's already there, and where names can differ only in
  capitals, each photo keeps its own label files.
- Opening a photo while Blaze Viewer finishes its last files before quitting keeps it open.
- On Windows, a photo you open just as Blaze Viewer is closing opens. It could be lost.
- An export never replaces a file that arrives after you choose its name.
- On Windows and Linux, Esc does what you set it to in Settings → Shortcuts.
- A damaged shortcuts file is kept as keymap.toml.bad. Changing a shortcut could erase it.
- Changing a shortcut keeps an action's other keys. They were lost if Settings didn't show them.
- Undoing a Quick Sort copy moves the copy to the Trash or Recycle Bin. If you've edited the
  copy since, it's kept.
- Sorting a JPEG no longer takes along the edits of a RAW file with the same name, or the
  movie of a Live Photo with the same name.
- On Mac, editing keys pressed in a text box, such as Command-Delete, edit the text. They
  could act on the photo behind it. Cut, Paste, Select All and Redo are in the Edit menu.
- On Mac, MP4 videos that stayed at 0:00 now play, such as HEVC files labeled "hev1".
- Quitting waits for exports to finish, however long they take. Quit again to stop right away.
- Deleting or sorting one photo no longer drops rotations you haven't saved on other photos,
  or your place in videos.
- On cards and shared drives used with a Mac, the hidden files that start with "._" no
  longer show up as broken photos.
- On Mac and Linux, choosing another audio track after a shorter one has ended keeps the picture
  going.
- On Linux, a sound server that stops answering no longer freezes Blaze Viewer.
- On Mac, Undo in a text box undoes your typing.
- On Linux, Live Photos play with sound on Ubuntu 22.04, Ubuntu 24.04 and Debian 12 too.
- On Windows and Linux, file and folder names in Korean, Japanese, Chinese, Thai and other
  scripts show their own letters in the panels, messages and questions. They were boxes.
  Names in Arabic, Hebrew, Hindi and similar scripts read in the right order, with their
  letters joined.
- On Linux, the Open File window lists photos whose names end in capitals, such as .JPG.
- On Linux, on-screen messages and the info line show whatever fonts are installed.
- On Linux, HDR photos in HEIC and AVIF format (PQ and HLG) now open. They used to
  show an "unsupported format" error.
- A folder opened while Blaze Viewer is running (Open Folder, a dropped folder, the folder
  tree, the path bar, Go to the next folder and Alt+Up) now follows "Open new folders
  recursively". Before, only a folder opened at startup did.
- Opening one photo now shows just its own folder when Blaze Viewer starts, as it
  already did when Blaze Viewer was running. The "open new folders recursively" setting
  still applies to folders. Opening a photo by
  name in a terminal now browses that folder instead of showing only the one photo.
- Comments and other hand edits in settings.toml and keymap.toml, including settings
  from a newer version, are kept when Blaze Viewer saves. Starting Blaze Viewer no
  longer rewrites settings.toml when nothing changed.
- On Windows, opening a photo right after Blaze Viewer crashed or was force-closed
  could leave later photos opening in separate windows, or open nothing.
- On Windows, Settings and Blaze Viewer's questions and messages stay in front of the
  viewer, including in full screen, even after you click the photo. When one closes,
  the viewer has the keyboard again.
- On Windows, questions, messages and About have only a Close button in the title bar.
  The Minimize and Maximize buttons there did nothing useful. Settings keeps all three.
- The screen stays on while a video or slideshow plays, and can go to sleep again once it's
  paused or stopped.
- On Windows and Linux, Reset in Settings asks before it restores the defaults, and
  names what it would clear: Quick Sort folders, AI setup and subtitle style.
- On Windows, starting Blaze Viewer again while it's running brings its window to the
  front, restoring it if it was minimized.

## [0.9.0] - 2026-12-21

### Highlights

**Movie night on Mac and Windows.** Open an unencrypted DVD or Blu-ray
folder and press **P**, or jump straight to a chapter from the poster.
Browse episodes, adjust picture subtitles, and preview scenes as you scrub.

**HDR and iPhone video on Windows.** iPhone videos and most 4K movies play
without Microsoft’s paid HEVC extension. HDR photos and videos now show at
the right brightness.

**More ways to read PDFs.** Browse PDFs inside archives, jump to a page,
and copy text on Mac, Windows, and now the Linux AppImage.

**3D model details.** Check dimensions and estimated solid volume before printing.

### Added

- Load external ASS, SSA, MicroDVD and SAMI subtitles. Blaze uses your
  subtitle settings for the text and preserves line breaks.

- **Night mode** in **Settings → Video** raises quiet scenes and softens
  loud ones during playback. It’s off by default. Reopen the movie after
  changing it. On Mac it applies to discs, MKV and other videos decoded
  by Blaze.
- The Thumbnails path bar now works inside archives. Click a folder
  inside the archive to browse it, or click the containing folder to
  return to the archive file on disk.
- Choose a DVD or Blu-ray title from **Playback → Titles** or the list
  button beside the audio controls. Thumbnails show shorter labels and
  running times. At the end of an episode, click **Play Next Title** or
  press **Shift+Space**. Turn on **Play the next episode automatically**
  in **Settings → Video** to keep watching until the extras.
- On Windows, and on Mac and Linux video builds, Blaze can apply Dolby
  Vision color mapping to compatible HEVC video, including Profile 5 files
  that would otherwise look green or purple. Supported Profile 7 UHD
  Blu-rays and MKVs can also use the enhancement layer. Open Details
  during playback to see which layers Blaze is using. Profile 5 posters
  and copied frames show the corrected colors too.
- On Windows, HEVC (H.265) video plays without Microsoft's HEVC Video
  Extensions, including iPhone videos and most 4K movies. Blaze uses the
  graphics card when supported and falls back to the CPU. Posters for these
  videos also appear faster. Live Photo motion needs no extension either,
  and it starts sooner.
- Open an unencrypted DVD folder, its `VIDEO_TS` directory or
  `VIDEO_TS/VIDEO_TS.IFO`. Press **P** to play the main feature across
  split VOB files. Browse other titles with **Space** and **Backspace**,
  jump to chapters, and choose audio and picture subtitles. Blaze tries
  the backup indexes on a damaged copy and skips incomplete titles.
  On TV discs, browse individual episodes in disc order. Blaze skips
  tiny navigation clips and looks past opening cards on long main features.
  When a DVD resets its clock at a layer change and supplies valid timing,
  picture and sound continue through the cut without a pause.
  The time bar follows the playable title and skips
  empty navigation time at the end. Open `DVD-ROM` separately for PC extras.
- Interlaced DVDs now play with cleaner edges and fewer comb-like lines
  on Mac and Windows. On Mac this also works for interlaced files
  played through FFmpeg, including MKV movies.
  Turn off automatic deinterlacing in Settings → Video and reopen
  the video to see the original.
- Choose an audio track from the poster before pressing Play. The Audio
  menu shows which track will start when the decoder knows the default.
- Jump to a page in an open PDF with **Go → Go to Page…**, **⌘G** on Mac
  or **Ctrl+G** on Windows and Linux. Count from the first page, including the cover.
- Details and Keyboard Shortcuts link to the relevant guide for a video,
  Blu-ray or PDF.

- Open a Blu-ray folder, its `BDMV` directory or `BDMV/index.bdmv`.
  Blaze shows the disc title or folder name. Press **P** to play the
  main feature or **Space** to browse artwork and extras. Playback needs
  an unencrypted folder copy with one clear movie. A movie split across
  complete clips can play on one timeline, including chapter jumps and
  seeks across clips. For competing titles or unsupported edits, choose
  **Browse Clips**.
- Blu-ray main features keep the disc's cover art on screen until you
  press Play. If the disc has no usable artwork, Blaze uses a movie frame.
- **Show in Finder** and **Show in File Explorer** select the folder
  containing `BDMV` when you're viewing the main feature. **Copy File
  Path** copies that same folder's path.
- Use external text subtitles for a Blu-ray main feature. For a folder
  named `Movie (2026)`, put `Movie (2026).en.srt` beside `BDMV` and choose
  it in the subtitle menu.
- Blu-ray main features show audio languages when the disc supplies them.
  If no track is marked forced or default, Blaze tries your computer’s
  preferred languages in order. You can still switch tracks during playback.

- Watch embedded PGS picture subtitles in Blu-ray folders, M2TS clips
  and MKV files. Choose a track in the movie controls or press **C**.
  Adjust **Picture size** in **Settings → Video → Appearance** from 40% to 133%
  without changing text subtitles. Wide captions stop at the video edges.
  Lower captions move up when the playback controls would cover them.
  The opacity setting applies to both text and pictures.

- Jump to a chapter from **Playback → Chapters** on Mac and Windows.
  You can choose where to start while the movie poster is still on screen.
  Hover over the timeline to see the chapter title and time centered above
  Play. To skip chapters, use **⇧⌘←** and **⇧⌘→** on Mac or
  **Ctrl+Shift+Left** and **Ctrl+Shift+Right** on Windows and Linux
  builds with video playback.
  The single triangles skip chapters. The double triangles move between files.
  You can still jump back to a chapter after the movie ends.

- The movie bar now puts playback controls between file details and a
  full-width timeline. Adjust volume, see when audio is muted, and choose
  audio or subtitle tracks while playing or paused. Subtitles move clear
  of the controls when needed.

- See a 3D model’s dimensions in the info bar and Details. Details also shows
  mesh counts, available design credits and approximate solid volume for
  closed meshes up to 500,000 triangles. STL dimensions assume millimetres.

- Use your keyboard’s **Play/Pause** key during video playback. On Mac it works
  in the background while Blaze is the active player in Now Playing. On Windows
  and Linux it works when the desktop sends the key to the focused Blaze window.
- **View PDFs in the Linux AppImage.** Press `P` on a multi-page PDF to browse pages
  and thumbnails, even inside archives. Saved form fields are visible on the page.
  Drag over text and press Ctrl+C to copy it, or press `T` to see the page’s text.
  Alt+Up returns to the containing folder.
- **A path bar in the Thumbnails panel on Windows**, as on the Mac. It shows where the current
  photo is, from its drive or network share down, and updates as you move through photos. Click
  a folder above to open it. Folders that don't fit are listed under the « button. For a PDF's
  pages it ends at the document, and its folder takes you back to it. Drives and shares are shown
  but don't open with one click, since that would scan everything on them.
- **Select PDF text on Windows.** Drag over a page's text to select it, then press Ctrl+C or
  right-click and choose Copy Text. Alt-drag pans over text. The Text tab shows the page's own
  text above the text found in the image. A page's text is read only once you move the pointer
  over it, so flipping through documents stays as fast as before. The text is read in a separate
  process, so the viewer stays open if text extraction crashes.
- **Open PDFs inside archives.** Press `P` on a PDF in a ZIP, 7z, RAR or tar archive to page
  through it. Return to the archive with `⌘↑` on Mac or `Alt+↑` on Windows. A locked PDF asks
  for its password, and one you've already used before you quit unlocks it for you.

### Changed

- The Linux AppImages run on Ubuntu 22.04 and later. They used to need Ubuntu
  26.04. They are also less than half the size.
- On Windows and Linux, a few icons have a slightly different look,
  including Undo, Recycle Bin, Quick Sort and Muted. **Spin** on a 3D model
  now shows a cube on a turntable.
- **Settings → Video** brings playback and subtitle settings together.
  It replaces the Subtitles tab. Your subtitle style and preferences stay the same.
- On Windows, a video that needs a Microsoft codec extension, such as AV1 or VP9, now says
  so while you browse and explains which extension to get. Its card
  and the Play dialog offer **Open Microsoft Store**, which goes straight to the Store page.
  Before, it showed an error card and a brief technical message.
- On Windows, Live Photos play through the same player as videos. Their motion starts
  the moment you press **P** after resting on the photo, fills the window at its full
  size, and its sound plays through Blaze's own audio rather than Windows' media player.
- A paused video now uses less power. Before, it woke the computer many times a
  second while it waited, which costs battery on a laptop.

### Fixed

- On Windows, updated the libraries that read HEIC and AVIF photos to versions with
  security fixes. A specially crafted photo could otherwise exploit the older ones.
- On Windows, **Ctrl+Z** brings back a deleted photo when Explorer hides file
  extensions, which is the Windows default. The photo was in the Recycle Bin,
  but Blaze showed the permanent-delete icon and Undo did nothing.
- On Windows and Linux, **Ctrl+Z** also brings back a photo you opened through a
  linked folder, such as a junction, symbolic link or `subst` drive.
- On Linux, **Ctrl+Z** could bring back an older deleted photo with the same
  name and folder. Blaze now records when each photo was deleted.
- Thumbnails of HDR photos and videos show the same colors as the main
  view. Bright, saturated colors could shift, such as orange turning yellow.
- On Windows PCs with AMD graphics, AV1 and VP9 HDR videos kept their brightest
  highlights only at full size. Shown smaller than the video, or rotated, they looked
  dull and flat.
- On Mac, starting a video with sound could briefly freeze the window
  and add up to a quarter of a second to the wait for the first frame.
- During a slideshow, a Live Photo you play with **P** now finishes and
  returns to its photo before the slideshow moves on.
- Resizing the window while a Live Photo's motion was still loading could
  leave it stuck on a frame instead of returning to the photo.
- Replaying a Live Photo right after it finished could cut the replay
  short. Sound now resumes at the displayed frame after stepping or
  unmuting, and changing mute in Settings also affects the current photo.
- A Live Photo or animation whose motion couldn't be decoded kept the app
  retrying in the background while you looked at it, so keys like **P**
  could stop responding. It now tries once, and **P** tries again and says
  so if it still can't play.
- On Windows, some iPhone Live Photos showed black strips along the right
  and bottom edges while their motion played.
- Dolby Vision videos now use the bundled decoder for posters on Mac
  and Windows. Some previously showed an SDR image or a blank tile.
- On Windows, 4K HDR posters appear faster when browsing or resizing
  the window. Blaze can pick a frame and display it in a single pass.
- HD and 4K HEVC posters load faster when Blaze uses software decoding.

- Changing photos during a resize or fullscreen switch could briefly
  flash the first image. Opening a folder or archive at the same time
  could leave the previous photo on screen.
- On Mac, seeking backward in an HEVC movie could leave playback at
  the old position, including in Dolby Vision videos.
- Surround sound on DVDs, Blu-rays and MKVs could play much too quietly
  in stereo on Mac. Blaze now keeps dialogue at its intended level and
  limits peaks when needed. On Windows, dialogue could disappear when
  the audio device rejected the original surround format.
- The Export button and file size estimate stay visible while you
  scroll through the options in a short window.
- On Mac, Quick Look could time out on very small H.264 videos before
  showing a picture.
- The loading indicator could keep spinning on widescreen DVDs and other
  videos whose displayed width or height rounds down by a pixel.
- Seeking across a clip boundary in a paused Blu-ray movie keeps it paused.

- Slow video seeks can now finish a preview while you drag the playhead.
  Releasing it goes straight to the final position. On Mac and Linux,
  releasing a Blu-ray scrub no longer skips forward to the next keyframe.
- Browsing Blu-ray extras skips small menu graphics that have no video.

- Reveal a PDF in Finder or File Explorer from any page of a standalone document.
- An earlier thumbnail or page request can no longer put a password prompt
  back over an unlocked PDF.

- On Mac, audio could briefly resume while dragging the playhead.
  Releasing it at the last preview now avoids a second seek.
- Seeking in a Blu-ray movie over a network reads less unnecessary data
  while locating the new position.
- During a slow seek, subtitles for the new scene could appear over the
  previous picture.
- Blu-ray main features use the same running time in the title, Details
  and playback controls. Audio tracks show **5.1** for side surround mixes.
- On Windows, some single-frame Blu-ray extras had no preview.

- On Windows, Blaze no longer closes when you move its window between an HDR display
  and an SDR one. The background around photos also shows its chosen color on HDR
  displays, where it was too dark.

- Resizing the window over a paused video no longer leaves a loading indicator
  spinning in the corner.

- On Windows and Linux, subtitles on a paused video now follow a window resize and
  show a newly chosen track right away. After moving between displays with
  different scaling, they could be drawn too small and in the wrong place.

- On Mac and Linux, cancelling a video preview could print a false error
  with the file path in the console.

- On Mac and Linux, seeking in M2TS videos could skip the start of a
  chapter or land several seconds late. Returning to the beginning could
  also skip the first frames.

- On Windows, seeking into the last seconds of an M2TS video on a network
  share could show no picture and end playback. A Blu-ray movie split
  across clips could also stop with an error when paused in its last clip.
  These seeks now land on the right frame, though near the end they can
  take a few seconds.

- On Windows, an M2TS or TS video opened straight at a position, such as
  a chapter in another clip of a Blu-ray movie, could show its picture
  about a second away from its sound and subtitles.

- Dragging through a long movie could leave the picture frozen until you
  stopped moving. Blaze now shows nearby frames during slow seeks and
  refines the picture at your chosen time.
- The Play/Pause button stays on Pause while you scrub a playing video
  and on Play while you scrub a paused video.
- On Mac, opening a file from Finder or `open -a` could launch Blaze
  without a viewer window.
- On Mac, pausing or seeking near the end of an MKV could put the player
  into Replay early and skip the last few frames.
- On Windows and Linux, the movie bar is at least 88% opaque, so its times and
  controls stay readable over white or brightly colored video.
- On Windows and Linux, panels and the toolbar are less see-through by default (75%
  instead of 60%), so their text is easier to read over bright pictures. A setting you
  already chose is kept. Change it in Settings > Appearance > Info panel opacity.
- Panels, the info bar, toasts and subtitles stay readable over bright HDR video and
  photos. Bright highlights no longer show through their backgrounds brighter than
  their text. On an SDR display showing an HDR picture, their text is no longer gray.
- On Mac, changes in room lighting could freeze video and audio for several
  seconds when multiple displays adjusted at once.
- Video controls stay visible while you hover over them, drag the seek bar
  or choose a subtitle track.
- Some HDR video previews were slightly too dim on Linux and on Mac when using FFmpeg.
- On Linux, full-size HDR video previews could show the wrong colors, turning reds purple.
- On Mac, saturated colors in HLG AVIF and HEIC images were too bright on screen
  and when exported.
- Seeking in Blu-ray transport streams over a network could briefly freeze playback
  while Blaze reread several seconds of audio and video.
- On Mac, the Audio menu could be empty when playing an MTS or M2TS file
  with multiple soundtracks.
- If a video seek landed more than a second past the requested time, Blaze
  could stop correcting audio and video drift until the next seek.
- Resizing a window could leave a photo or video preview blurry even when
  Blaze already had the full-resolution image ready.
- On Mac, the video info bar keeps its shape and filename truncation as it fades out.
- On Mac, pressing Space after a video ends now consistently advances to the next item.
  Press `P` to replay the video.
- On Mac, a gap in the audio during MKV playback could leave the picture ahead of the sound.
  Blaze now resumes at the last audio sample it played. Seeking also clears the old audio queue.
- Copy Image keeps supported wide-gamut color profiles on Mac and Windows.
  On Linux, Blaze converts those colors to sRGB for pasting.
- On Windows and Linux, clicking a panel just after moving the pointer could also
  pan the image or clear selected PDF text underneath.
- Short videos that start on black are more likely to show a scene in their thumbnail.
- When you move to another image, Blaze disconnects a pending AI description request
  from the model server unless you asked to copy the result.
- Quick Sort now keeps Undo and failed moves in the folder where you started them.
  Undo runs in the background, and undoing a move immediately no longer lists the photo twice.
  Blaze only retries a failed move by copying when moving between drives.
- On Mac, dragging the toolbar keeps the window under the pointer across displays
  and leaves the 3D model in place.
- Pressing Quick Sort or Delete twice in quick succession could move, copy or delete
  the next photo before you saw it. Blaze now ignores extra presses until it shows the next photo.
- On Mac, HDR photos in HEIC and AVIF could appear too bright compared with the same image in PNG.
- On Mac, saved form values and stamps that used to disappear from PDF pages now show up when you view or zoom in on the page.
- On Windows, Blaze could crash when it drew several PDF pages at once.
- On Windows, HDR photos in HEIC and AVIF show at the right brightness. They were about
  2.5 times too bright, and HLG photos far brighter than that.
- On Windows, 8-bit HDR videos play in color instead of green.
- On Windows, an HDR video's still frame shows in HDR with the same colors as playback.
  It was dim and tinted, and HLG videos showed nearly black.
- **HDR on Windows follows your SDR brightness setting.** HDR photos and videos put
  their white at the brightness you chose for SDR content in Windows' HDR settings,
  like the rest of your screen, with highlights above it up to your display's peak.
  Before, their white sat far dimmer than everything else.
- On Windows, MKV videos play at their full frame rate. Most showed only every other frame.
- On Windows, Blaze reads HDR metadata from HEVC video in MKV files.
  These videos could look washed out.
- On Windows, an HDR video keeps its color when the window is smaller than the video. It could
  turn green.
- On Windows, a rotated HDR video, like one filmed in portrait on an iPhone, plays upright and in
  color.
- On Windows, 4K AV1 videos with 10-bit color play correctly. They could show scrambled gray
  stripes instead of the picture.
- On Windows, 4K HDR videos at 50 or 60 frames per second play at the right brightness in a window
  smaller than the video. They were blown out, or too dark for HLG.
- On Windows, a video your graphics card can't decode plays on the processor instead of not
  playing.
- On Windows, a video's picture shows even if the window changes size while it loads. A 4K
  video, HDR especially, could open to an empty window with the loading circle stuck in the
  corner.
- Strong colors in HLG videos and HDR PNG images are no longer too bright. Deep blues showed
  about two thirds too bright and reds about a quarter, while the same image as HEIC or AVIF
  looked right.
- On Linux, copied text reaches Wayland apps even when there’s no X11 clipboard bridge.
  If you switch apps before Blaze can copy, it tells you to try again.
- **Selecting PDF text on Mac is more forgiving.** Start a drag on or near a letter
  to select text. Selections no longer jump to a nearby line at the start of a
  drag on a tall page. Option-drag still pans, even over text.
- On Windows and Linux, opening a photo with the toolbar visible no longer briefly
  hides the top of the photo under the toolbar.
- **Canceling a password check.** Cancel while an archive's password is being checked now
  stops opening it. On Windows, Esc in the main window does the same.
- **Unlocking a large ZIP no longer freezes the window** while its password is checked.
- **Icons line up with their labels** in the side panels' tabs and folder lists on Windows at
  150% and 200% display scaling.
- **Plainer Details for a locked PDF.** Details now just says "This PDF needs a password."
  The same goes for an OpenSCAD file that draws nothing: Details shows the reason alone.

## [0.8.0] - 2026-12-17

### Highlights

**PDFs on Mac and Windows.** See the first page of each PDF as you browse a folder of photos.
Press `P` to browse the pages and `E` to save one as an image. On Mac, you can also
drag across a passage to copy the text.

**Blaze Viewer Documentation.** Open the new guides from Help or the `?` shortcuts panel.

**File picker privacy.** Pin a folder and Blaze forgets the last folder you opened.
It won’t remember another one until you unpin it.

### Added

- **PDFs on Mac and Windows.** Browse first pages alongside photos, see the page count
  and zoom in for a sharper view. Press `P` to open a document with page thumbnails or
  unlock it with a password. PDFs and archives can reuse a password until you quit.
  Return to the folder with `⌘↑` on Mac or `Alt+↑` on Windows. Copy File Path copies
  the document's path from any page.
  Copy and Export turn a page into an easily readable picture, 1275 × 1650 for a Letter page.
  Details shows the page size and document information such as title and author.
  On Mac, annotations and filled form values may be missing from the picture.

- **Select PDF text on Mac.** Drag across a line, then press `⌘C` or right-click and
  choose Copy Text. Option-drag pans even over text. The Text tab offers the page’s
  original text separately while it recognizes text in images and reads QR codes.

- **Blaze Viewer Documentation.** Open the online guide from Help or the `?`
  shortcuts panel. Jump straight to the relevant section from Export, Text and
  Describe, or the file picker and subtitle settings. When viewing a PDF, choose
  **Read a PDF** in Details, Text or Keyboard Shortcuts.

- **Hide idle pointer.** During videos and slideshows, the pointer hides after
  three seconds of inactivity over the picture. Move it to bring it back. In
  Settings → General, choose **Always** to include ordinary browsing or **Never**
  to keep the pointer visible.

### Changed

- **AI descriptions.** Brief picks out a distinguishing detail in one sentence,
  Standard covers the main points in two or three sentences, and Detailed describes
  how the scene fits together. Leave the Prompt field blank to preview the default.
  Changing response length clears previous answers.

### Fixed

- **File picker privacy.** Pinning a folder clears the last folder Blaze remembered
  and stops saving folder history. If you already have a pin, Blaze clears the old
  entry on the next launch. After unpinning, Blaze remembers the next folder you open.
  On Mac, Blaze also clears the folder history that file dialogs store in its
  preferences. On Windows, Blaze asks the Open dialog to skip Recent Items.

- **Archives created on Mac.** Hidden Finder metadata files no longer appear as
  broken pictures or extra pages.

- **Export preview.** Quickly moving the quality slider back to its original value
  keeps the correct preview on screen, even if a previous preview finishes late.

- **A clear message for files that can't be shown (Windows).** A damaged or unsupported file
  used to leave a blank window. A card now names the file and says why.

## [0.7.0] - 2026-12-11

### Highlights

**Quick Look on Mac.** Select a file in Finder and press Space to preview the formats macOS
can't show by itself: DWG and DXF drawings, 3MF and STEP models, comics, and MKV, WebM, AVI and
WMV videos. OpenSCAD files show their code, with syntax highlighting.

**DWG drawings.** AutoCAD's own `.dwg` files open alongside your photos, with their layers,
dimensions and text.

**Tip a 3D model over.** Hold Option (Alt on Windows) and drag up or down to see a model's
underside.

### Added

- **Quick Look on Mac.** Select a file in Finder and press Space to see it, for the formats
  macOS can't show on its own: DWG and DXF drawings, 3MF and STEP models, QOI, PNM, PAM and
  farbfeld images, the first page of a CBZ or CBR comic, and MKV, WebM, AVI and WMV videos,
  which show a frame from the video with its length, size, codec and audio and subtitle
  tracks. OpenSCAD files show their code, with syntax highlighting. The previews also appear
  in Finder's preview pane and Gallery view. They are drawn by Blaze Viewer itself, keep no
  record of what you looked at, and can be turned off in System Settings > General > Login
  Items & Extensions > Quick Look.
- **DWG drawings.** `.dwg` files, AutoCAD's own drawing format, open alongside your photos and
  draw the same way DXF files do, with their layers, dimensions and text, and stay sharp when
  zoomed. A large DWG shows the preview picture saved inside it while you flip past, and draws
  in full when you stop on it. A drawing made only of things Blaze Viewer can't draw yet, such
  as 3D solids, shows its saved preview instead of an empty sheet.
- **Tip a 3D model over.** Hold Option (Alt on Windows) and drag up or down to tip the model
  itself toward or away from you. It goes all the way over with no stop, so you can look at
  its underside, and a normal drag or P then spins it around whatever now points up. Fit (8)
  stands it back up. Option and a sideways drag still roll it.

### Fixed

- A video whose audio or subtitle track names aren't valid text no longer shows them garbled
  in the track menus. The bad characters now show as a placeholder, and the rest of the name
  reads normally.
- OpenSCAD designs (`.scad`) now list Blaze Viewer under Open With, on Mac and Windows.
  Before, they opened only from inside the app.
- Windows: quitting to install a downloaded update no longer reopens Blaze Viewer. The update
  installs and the app stays closed until you open it again.
- A helix in a DXF drawing now draws as a smooth spiral, without a stray line to its center.
- Turning a 3D model no longer makes it jump to a new size. At Original 1:1 or Crop to Fill,
  zoomed, or rotated, the model used to snap to the Fit size the moment you started to turn
  it. Now it turns from where it is on screen.

## [0.6.0] - 2026-12-03

### Highlights

**CAD files.** STEP files from CAD tools open as 3D models you can turn, zoom and spin, drawn
from their exact curves. DXF drawings, the 2D files laser and CNC shops cut from, open alongside
your photos with their layers, dimensions and text.

**OpenSCAD designs.** If OpenSCAD is installed, `.scad` files open as 3D models built by your
own copy of OpenSCAD. Save a design and it rebuilds on screen at the angle you left it, and you
can choose the color of the surfaces a cut leaves.

**Drawings stay sharp when zoomed.** SVG and DXF files redraw at full sharpness when you stop
zooming or panning.

**Speak descriptions works.** On a Mac or Windows PC, AI descriptions can be read aloud in your
system voice.

### Added

- **STEP files from CAD tools.** `.step` and `.stp` files now show up with your other 3D
  models. Blaze Viewer draws them from their exact curves, so holes and rounded edges look
  smooth, and you can turn, zoom and spin them like any other model. Colors set in the CAD
  tool aren't shown yet, and in an assembly from some CAD tools a part may not be in its
  place.
- **DXF drawings.** `.dxf` files, the 2D drawings laser, CNC and sheet-metal shops cut from,
  now show up alongside your photos and 3D models, drawn on a dark sheet the way a CAD app
  shows them: layers and their colors, blocks, dimensions, dashed lines such as bend lines,
  hatching, and text. Text is drawn in one built-in CAD-style font, so it won't match a
  drawing's own fonts, and Chinese, Japanese and Korean text isn't shown yet.
- **Zoomed SVG and DXF files stay sharp.** When you stop zooming or panning, the part on
  screen is redrawn at full sharpness instead of staying an enlarged copy of the picture.
- **OpenSCAD designs.** If OpenSCAD is installed, `.scad` files show up with your other 3D
  models, built by your own copy of OpenSCAD, and you can turn, zoom and spin them. Colors set
  with `color()` are kept, and files a design includes are found when they sit beside it on
  disk. Transparent colors are drawn solid for now. If a design stops on an error, the error
  is shown in its place. A parts file that draws nothing by itself shows a preview of its
  modules instead (those that run without arguments), and a file of settings for other
  designs gets a short "Nothing to Show" note rather than an error. Save a design, or a file
  it includes, while it's on screen and it rebuilds within a second or two, keeping the angle
  you turned it to. The surfaces a `difference()` cuts are drawn in OpenSCAD's green, or in a
  color you choose with the new OpenSCAD cut color setting, and the rest of a design takes your
  3D model color.

### Changed

- **Windows and Linux: AI settings no longer show a Backend menu.** Its only other choice
  was Apple's on-device model, which runs only on a Mac, so descriptions simply use the
  model server you set.

### Fixed

- **Windows and Linux: color choices in Settings are the colors you get.** The color buttons
  for the letterbox and 3D models showed every color lighter than the one in use, and a color
  you picked was saved darker than it looked.
- **Uncolored parts of a 3MF or OBJ take your 3D model color.** When a file colors only some
  parts, the rest were always drawn gray, whatever 3D model color you had chosen.
- **Speak descriptions now speaks.** The setting in Settings > AI Descriptions was there
  but did nothing. With it on, stopping on a photo with the Describe panel open reads its
  description (or your Ask answer) aloud in your system voice, on the device, and moving on
  stops it. On a Mac with VoiceOver running, VoiceOver reads it in your own voice and speed.
  Linux doesn't offer the setting.

## [0.5.0] - 2026-11-29

### Highlights

**3D models.** STL, OBJ and 3MF files now show up alongside your photos. Stop on one and drag
to turn it, scroll or pinch to zoom, or press `P` to set it spinning. Bambu Studio and
OrcaSlicer projects open too.

**Export.** Press `E` to save a photo as PNG, JPEG, WebP, AVIF, JPEG XL or TIFF (and HEIC on a
Mac), at the size and quality you pick. The photo on screen shows exactly what the file will
look like, with its file size, before you save.

**Use the video frame you're looking at.** Copy, Describe, read the text in and export the
paused frame of a video, animation or Live Photo, at full resolution.

**Windows: touchpads feel like a Mac's.** On a precision touchpad, swiping and pinching are
smooth, and a flick keeps gliding.

**Mac: AI descriptions with Apple's on-device model** on macOS 27, with nothing leaving your
Mac.

### Added

- **3D models: STL, OBJ and 3MF.** 3D-print files now show up alongside your photos as
  shaded pictures of the model, and you can flick through a folder of them, or a ZIP
  of them straight from Printables or Thingiverse, like any other images. Bambu Studio and
  OrcaSlicer projects open too, with any colors the 3MF itself declares (filament
  colors set in the slicer aren't shown yet). A sliced project with no model inside
  shows its plate thumbnail instead. Blaze Viewer offers itself under Open With for
  these files but never takes them over from your slicer.
- **Turn 3D models around.** Drag a model, or swipe with two fingers on a trackpad,
  to spin it, and zoom with the scroll wheel, a pinch, or `+` and `−`. The arrow keys turn
  it too. Hold Shift while you drag or swipe to move the model around the window
  instead. To roll a model, say to stand an upside-down one the right way up, twist two
  fingers on the trackpad, or hold Option (Alt on Windows) and drag sideways. Press `8` (or `0`, or double-tap) to return to the original view. The model
  is drawn live on your graphics card, with smooth (antialiased) edges, and is ready
  to turn the moment you stop on it. Press `P` (or click the *Spin* hint that appears)
  to set it turning on its own like a turntable, and `P` again to let it glide to a stop.
  Flick it with the mouse and it keeps turning for a moment before it settles. Settings ▸
  Appearance has the color for models whose file doesn't color them (a 3MF's own
  colors still win) and the spin speed. Export, Copy and Describe of a model you've
  turned use the view on screen: the window's shape and full size, your angle and zoom,
  on a transparent background in a PNG.
- **Export.** Press `E` (or View ▸ Export Mode, File ▸ Export…, ⇧⌘E on a Mac, or
  right-click the photo) for Export mode: a panel in the Inspector's place where you pick a
  format (PNG, JPEG, WebP, AVIF, JPEG XL or TIFF, and HEIC on a Mac), its quality
  (`[` and `]` step it; each format remembers its own, and WebP and JPEG XL can be
  lossless) or PNG compression, and a size: full resolution, a long edge from 800
  to 3840 pixels, or Custom for any long edge, width, height or percentage (on a Mac
  you type it right in the panel; on Windows and Linux in a small window).
  Exports are never larger than the photo. While the panel is open the photo on
  screen **is the export**: what the file will actually look like, at its real
  quality and size, with the exact file size in the panel and how much of the
  original's size that is ("125 KB (42%)"; the original's own size shows beside its
  dimensions), so you can compare formats before you save. Press `Y` to switch to the original and back, or hold `Y` to
  peek at it. A smaller export is shown enlarged to the original's size; turn on
  "Show at export size" to see it at its own size, pixel for pixel at Original 1:1.
  On a Mac with keyboard navigation turned on, Tab moves into the panel's controls
  and Esc moves back to the photo. Keep browsing with the panel open and your settings stay put; press
  Export… (⌘↩ on a Mac, Ctrl+Enter elsewhere) to save the photo on screen, with
  any rotation applied, and `E` again to leave. Your format, quality and size are
  remembered for next time. Colors are kept exactly: wide-gamut photos stay
  Display P3, Adobe RGB and so on (in every format), and 16-bit images stay 16-bit
  in PNG, TIFF and JPEG XL; resizing is done in linear light, and transparency in a
  JPEG becomes white. JPEGs are made with Google's jpegli encoder, which makes files
  about 14% smaller than a standard JPEG encoder at the same visual quality. WebP, JPEG XL
  and jpegli are in the Mac and Windows versions; Linux gets them next. HDR photos are saved
  as SDR for now, and the confirmation says so. Exports carry no metadata (no
  camera details, no location) unless you uncheck Strip metadata. Then you choose
  what to keep: camera & date and copyright (on to start), location (off every
  time), AI generation data (PNG to PNG), and the original color profile. Only
  those details are copied, never maker notes, serial numbers or thumbnails.
  Exports never appear in your system's recent files. The save dialog
  opens beside the photo (or in your pinned "Open files in" folder); export from
  the same folder again and it opens where you put the last one. Nothing about
  where you export is kept after you quit. On a Mac, click the "Exported …"
  confirmation to show the file in Finder; File ▸ Show Last Export in Finder (or
  File Explorer) does the same at any time.
- **Mac: AI descriptions with Apple's on-device model.** On macOS 27 with Apple
  Intelligence turned on, Describe and Ask can use Apple's built-in model: no setup, no
  server, and nothing leaves your Mac. Auto uses it whenever it's available and your model
  server otherwise. Settings ▸ AI shows which one is in use, or why Apple's model isn't
  available.
- **Copy, read text from, describe and export the video frame you're looking at.**
  Pause a video (or let it play) and Copy, Copy Text from Image, Describe, Ask and
  Export now use the frame on screen, at full resolution, instead of the
  video's poster. The same goes for a paused animated GIF, WebP or PNG and a Live
  Photo's motion. Exported frames are named with their time, like
  `clip-0h01m23s.png`, and HDR video frames export like HDR photos.

### Changed

- **Windows: smoother touchpad panning and pinch to zoom.** On a precision touchpad, a
  two-finger swipe pans a photo smoothly and keeps gliding after a flick, and a pinch zooms
  in one continuous motion instead of in steps. On a 3D model the swipe turns it while the
  mouse wheel zooms it, as on a Mac.
- **Finer slideshow timing.** `[` and `]` now change the slideshow interval by a
  tenth of a second below 10 seconds, half a second up to 30, and a second above
  that. Hold either key to move faster: the steps grow to half a second, then one
  second, then five, the longer you hold, and drop back to tenths below one second.
  The slideshow waits while you adjust, then gives the current photo a full
  interval at the new speed.
- **Quicker slideshow speed from the menu.** View ▸ Slideshow Faster and Slower
  now jump between round values like 1, 2, 5, 10, 30 and 60 seconds, instead of
  creeping a tenth at a time.
- **Easier AI server setup.** Paste the address LM Studio shows, like
  `http://192.168.1.10:1234`, and Blaze Viewer adds the `/v1` itself. Test & list models
  shows the address it used.
- **Clearer AI description errors.** When the model server turns a request down — say,
  the loaded model can't read images — you now see the server's own explanation instead of
  a generic error.

### Fixed

- **Mac: opening a file or folder from Finder, the Dock or the command line opens one
  window.** It could open a second, unresponsive gray window with the Open buttons in front
  of the real one, which stayed hidden behind it until you quit and reopened the app.

- **Mac: Esc closes the Settings window**, as it does on Windows. It only worked while
  you were typing in one of its text fields.

- **Wide-color JPEG XL photos show their full color.** A lossy JPEG XL in a wide color
  space such as Display P3, the kind cjxl or Blaze Viewer's own export makes from an iPhone
  or camera photo, looked duller than in Preview or Safari: its most saturated reds and
  greens were toned down. They now look as vivid as they should, and exporting one to
  another format keeps its color too.
- **AI descriptions work with models that think first.** Models like Qwen 3.5 and 3.6
  could spend the whole response length thinking and fail with "Couldn't read the
  endpoint's reply". Blaze Viewer now gives a model that thinks room to finish thinking
  and still answer at the response length you chose.
- **Describe the new frame after a video plays on.** With the Describe panel open, pressing
  D (or choosing Describe Image) now describes the frame on screen if the video or animation
  has moved on since the last description, instead of closing the panel. The same goes for
  the panel's "Press D to describe this image."
- **Mac: HDR videos look right before you press play.** Parked on an HDR MP4 or MOV, the
  preview frame now shows in full HDR, as MKVs already did, instead of a flat SDR frame
  that brightened once playback started.
- **The menu shows the right keys while a video plays.** Space pauses a playing video
  and Shift+Space moves on to the next item, so the menu now says so: Next shows
  Shift+Space and Play/Pause shows Space until the video ends.
- **Copying a video no longer freezes the app.** Copy used to search for the
  video's poster frame on the main thread, which could stall everything for
  several seconds; it now happens in the background.
- **Mac: copying a video inside an archive copies a real frame**, not a gray
  placeholder.
- **HDR colors stay true in SDR.** Exporting or copying an HDR photo or video frame, and
  viewing HDR on a non-HDR screen, could shift bright, saturated colors — reds turned
  magenta and oranges yellow. Highlights now keep their color.
- **HDR PNGs show in HDR.** PNGs tagged as HDR (PQ or HLG — the 2025 PNG standard) used
  to look flat and gray; they now show with full HDR brightness, like HDR HEIC and AVIF
  photos. PNGs tagged with a wide-gamut color space this way get correct colors too.
- **Some ZIPs that wouldn't open now do.** ZIPs saved by some tools, the way Bambu Studio
  saves its files, were turned away as damaged with "Could not find EOCD". They now open
  like any other ZIP.

### Security

- **Files in password-protected ZIPs are verified.** A photo or video you open from an
  encrypted ZIP is now checked against the archive's authentication code, so a damaged or
  tampered file shows an error instead of opening as if it were genuine.

- **The built-in video library (FFmpeg) is updated to 8.1.3 on Mac and Windows**, picking up
  upstream fixes for crashes and memory-safety bugs that a damaged or deliberately malformed
  video file could trigger.

## [0.4.0] - 2026-11-12

### Highlights

**Quick Sort: file photos with one keypress.** Set up to sixteen destination folders, then press
`1`–`7` (or `Shift+1`–`Shift+7`) to move or copy the photo you're looking at and go straight on to
the next. Built for long culling and sorting sessions.

**See how an AI image was made.** The details panel (`Shift+I`) now shows the prompt, model, seed
and settings saved in ComfyUI and Automatic1111 images, with buttons to copy the prompt or the
whole workflow.

**Touchscreens work on Windows** — tap, pan, pinch to zoom, flick, double-tap and press-and-hold.

**Better video.** Long videos no longer eat your memory, playback from a network share stays
smooth, Space pauses a playing video, and short iPhone clips on the Mac play from their very first
frame.

### Added

- **Touch works.** On a touchscreen, tapping the picture now does what tapping
  ought to do: the tap lands where your finger did, folder-tree rows open, and
  sliding a finger pans the image exactly as dragging with the left mouse button
  does. Until now a finger did nothing at all on a Windows touch display — the
  window is handed native touch the moment the system has a touchscreen, which
  stops Windows from quietly turning taps into mouse clicks, and nothing was
  listening on the other side.
  - **Pinch and spread to zoom**, about the point between your fingers rather
    than wherever the mouse was left.
  - **A flick keeps going.** Throw a zoomed-in picture and it glides to a stop
    instead of halting dead the moment your finger leaves the glass. It stops
    at once if you touch down again, comes to rest cleanly at the edges rather
    than grinding against them, and holding still before you lift places the
    picture instead of throwing it.
  - A quick pinch carries a little past your fingers as well, then stops — a
    light follow-through rather than a zoom that runs away on its own.
  - **Double-tap** toggles between fitting the window and 100% — as does a
    two-finger tap, matching the trackpad gesture.
  - **Press and hold** opens the photo's context menu, the way a right-click
    does with a mouse.
  - A tap is allowed a little wobble before it counts as a pan, so the picture
    stops creeping out from under your finger on a deliberate press.
  - The first finger down steers; a second finger, or a palm resting on the
    glass, can't take the photo away from it. Touching a panel and touching the
    photo stay separate, so opening the thumbnail strip no longer confuses one
    for the other.

- **See how an AI image was made.** Open the details panel (`Shift+I`) on a
  picture generated by ComfyUI or an Automatic1111-style tool and a
  **Generation** section now leads the table: the prompt and negative prompt,
  the model and any LoRAs, the seed, steps, CFG, sampler and size, plus a line
  for each refinement pass. Ordinary photos are untouched.
  - It reports only what the file actually says. Where a prompt was assembled by
    the workflow rather than typed in — so the exact wording was never saved —
    it says so instead of showing you a plausible guess. The same goes for every
    other fact: when a workflow is ambiguous about which settings produced the
    image, the row is left out rather than filled in with the wrong number.
  - **Copy buttons sit on the Generation heading.** *Copy prompt* takes just the
    prompt text, ready to paste into a generator, and appears only when there is
    one to take. *Copy JSON* takes the entire ComfyUI workflow exactly as it was
    written, so it loads straight back into ComfyUI (on an Automatic1111 image
    the button reads *Copy parameters*, since that metadata is not JSON). Both
    are also in the Edit menu, and can be given keyboard shortcuts in Settings.
  - The details still copy in full, so the whole recipe pastes into a note.

- **Quick Sort** — file the photo you're looking at into a folder with one
  keypress, then move straight on to the next. Set up to sixteen destination
  folders in **Settings ▸ Quick Sort**; `1`–`7` fill the first seven and
  `Shift+1`–`Shift+7` the next seven (all remappable, and the last two slots are
  yours to bind). Built for long culling and labeling passes: a whole afternoon
  of "this one goes there" becomes one key at a time.
  - Each slot can **move** (the default — the source folder drains as you go) or
    **copy**, and a pill names the destination as it files, so you can see which
    key you hit without looking away from the photo.
  - **Companion files come along.** Anything named after the photo travels with
    it, so nothing is left orphaned:
    - sidecars — `.xmp`, `.txt`, `.json`, `.yaml`, `.aae` and friends, so an ML
      training set keeps its labels and a RAW keeps its edits;
    - a **Live Photo's motion component** — filing `IMG_1234.HEIC` takes
      `IMG_1234.MOV` with it instead of quietly breaking the Live Photo;
    - a **video's subtitles**, including language and forced tags:
      `movie.en.forced.srt` follows `movie.mkv` and keeps its tags.
  - **Undo** (`⌘Z` / `Ctrl+Z`) puts the photo, its companions, and its place in
    the deck back — several times over, so a mis-hit in a fast run is cheap.
  - Nothing at the destination is ever overwritten. If the name is taken the
    incoming file lands as `IMG_1234-1.jpg`, and its companions move with it
    under matching names so they stay attached.
  - Reachable by mouse too: **File ▸ Quick Sort**, and the same flyout on the
    photo's right-click menu, each row showing the key it answers to.
  - Blaze Viewer still records nothing about what you filed or where — only the
    folders you chose, and **Clear All Destinations** in Settings removes even
    those.
  - *macOS first:* the keys and the menus work everywhere, but the Settings ▸
    Quick Sort pane is macOS-only for now. On Windows and Linux the slots are
    configured by hand in `settings.toml` until that pane lands.

### Changed

- Pressing Space while a video is playing now pauses it (and resumes when
  paused) instead of skipping to the next item — the same contextual override
  the arrow keys already do for seeking. Once the clip ends, Space goes back to
  being "next". The menu's "Next image" and the `P` key are unchanged. To skip
  forward mid-clip: **Shift+Space** ("Next even while playing", remappable like
  every shortcut, and it hold-blazes) or the new **skip button** beside play in
  the video controls (macOS). Pausing and resuming now briefly reveal the
  playback controls, so a Space-pause visibly acknowledges instead of silently
  freezing the picture. A "Skip to Next Item" entry appears in the Playback
  menu while a video is up (hidden otherwise — with no video, plain Next
  covers it).
- The Shortcuts editor now lists **every** action that has a key binding —
  seventeen bound commands (Undo, Slideshow, Thumbnails, Describe, audio and
  subtitle track keys, Copy Path, and more) had shortcuts that worked but were
  invisible and un-remappable in Settings. A test now guards the rule.
- Trackpad pinch-zoom is smoother. On Windows a precision-touchpad pinch arrives
  as coarse zoom steps, so zooming used to jump in visible increments; it now
  eases between steps into a continuous glide. (Set `PB_EASE_ZOOM=0` to restore
  the old instant-step behavior.)

### Fixed

- **Short iPhone clips play from the very beginning on the Mac.** Some videos —
  high-frame-rate (slow-motion) iPhone captures especially — started most of the
  way through, and pressing `P` to replay skipped the same stretch again: a
  1.3-second clip began at 0.93 s. macOS was quietly starting playback at the
  clip's first full keyframe instead of its first frame; Blaze Viewer now checks
  where playback really starts and puts it back at the start (a few
  milliseconds, only for the clips that need it).
- **Watching a long video no longer eats all your memory.** Every FFmpeg-backed
  playback path (video, audio, posters, subtitles) leaked each compressed
  packet it read — roughly the file's bitrate per open stream, gigabytes over a
  feature film — which on smaller-RAM machines ended in the whole system
  swapping and the app (or the OS) dying. Memory now stays flat for the length
  of the film. This also explains earlier "playback gets choppy after several
  minutes" reports on laptops: the machine was quietly drowning in swap.
- Playing a video from a network share (SMB/NAS) no longer turns choppy in
  high-bitrate scenes: playback now buffers a bounded amount of the stream
  ahead in RAM (nothing is written to disk), so network hiccups are absorbed
  instead of freezing the picture. `PB_READAHEAD_MB` tunes the budget
  (`0` disables).
- Pressing Enter or Space to answer a dialog no longer also acts on the viewer
  behind it. Confirming a permanent delete with Enter used to jump to a random
  image as well, and holding the key could keep going. A key you were already
  holding when the window regains focus is no longer treated as a new press.

## [0.3.1] - 2026-07-22

### Highlights

**Zooming in now shows real detail.** Zoom used to enlarge the screen-sized picture, so the more
you zoomed the blurrier it got. It now uses the full-resolution image the app already keeps ready —
every pixel the file has, up to 100%, and just as instant as the 1:1 key.

**Damaged photos that other viewers open now open here too.** Some JPEGs — often from scanners or
government software — are technically malformed but display fine in Preview; Blaze used to refuse
them outright and spin forever. It now salvages them, and the details panel notes what it recovered.
A truly unopenable file gets a clear "can't display this" card instead of an endless spinner.

**Smoother archives, and a folder path in the Thumbnails panel.** Opening an archive no longer
flashes a spinner for a split second, the password box behaves when you retype a wrong password, and
a password you've already entered is kept for the next archive. The Thumbnails panel now shows the
current photo's folder path across the top, so you always know where you are. (Windows and Linux
also get the same quiet scanning pill macOS already had.)

### Added

- The Thumbnails panel now shows the current photo's folder as a path bar across the top — each
  folder with its icon, matching the folder tree — and it keeps up as you move between photos in
  different subfolders, so you always know where you are. Click any parent folder to jump straight
  up the tree without switching to the Folders tab. In a narrow pane the beginning of the path
  collapses into a menu so the current folder stays visible. (macOS.)

### Changed

- Scanning a big folder on Windows and Linux now shows the same unobtrusive progress pill as
  the rest of the walk, instead of a separate "Scanning Folder" window that appeared first and
  then handed over to the pill. It shows the folder being walked, a live count and a Cancel
  button, and it no longer takes over the screen before your first photo arrives. macOS already
  worked this way.

### Fixed

- Zooming in now shows real detail instead of magnifying the screen-sized picture. Blaze
  already keeps the full-resolution photo ready, which is why the 1:1 key is instant.
  Zooming with `=`/`-`, a pinch, or the scroll wheel now uses it too, so you see every pixel
  the file has, up to 100%. It is instant for the same reason 1:1 is: the picture was
  already loaded.
- Fixed a rare glitch where moving to the next photo could advance the window title — and, in a
  folder of archives, leave the "door" card for a ZIP/7z — over the *previous* image, which stayed
  frozen on screen. Blaze now switches a photo only once its new frame is genuinely on screen, and
  re-loads automatically if the display and the decoder ever briefly fall out of step, so you never
  see a stale or mismatched picture under a newer title.
- Malformed-but-viewable images now display instead of getting stuck on the loading spinner
  forever. Some files — for example JPEGs exported by government or scanner software — are
  technically damaged (stray bytes between headers, a cut-off tail) yet decode fine in Preview
  and other viewers; Blaze Viewer was refusing them outright. It now salvages them the way
  those other viewers do, and the file's details panel notes that it was recovered from a
  damaged file, and why.
- A genuinely undecodable image no longer leaves a spinner turning forever over a blank (or,
  worse, the previous) photo. The canvas clears and a clear "Error Displaying Image" card names
  the file and the reason, and the details panel carries the same. (macOS; the Windows/Linux
  card is still to come.)
- Opening an archive no longer flashes a progress spinner for a split second. The "Opening…"
  window now appears only if the archive actually takes a moment to open, the way folder
  scanning has always worked. It also waits a little longer than the folder pill does before
  appearing, since it is a window rather than a quiet corner badge.
- Opening a password-protected archive no longer blows the toolbar and panels up to a huge,
  stretched size. They stayed that way until you resized the window; now they don't.
- The password box no longer draws its "Checking…" spinner underneath the buttons when you
  retry after a wrong password.
- Canceling a slow archive part-way through no longer forgets the password you already
  entered. Open a smaller archive with the same password next and it just opens.
- Entering the wrong password for an encrypted archive now tells you so, instead of silently
  clearing the box and leaving you guessing. This only ever worked for plain `.zip` files; for
  `.7z` and the tar family — and any archive unlocked by a remembered password — the message
  was suppressed.
- After a wrong password, the cursor stays in the password box on macOS, so you can just type
  the next attempt instead of clicking back into the field first.
- Canceling a folder scan before any photo has appeared now returns you to the welcome
  screen instead of leaving a blank window.
- The About box's tagline now mentions video, not just images, and the FFmpeg license line no
  longer wraps awkwardly mid-parenthetical on macOS.

## [0.3.0] - 2026-07-19

### Highlights

**Everything you do to a photo you've stopped on is instant now.** Fullscreen, resizing, and
the 1:1 toggle used to pause and re-sharpen every single time. They no longer do: the app keeps
the full-resolution photo ready and scales it on the graphics card, so the crisp picture is
there immediately, and toggling back to a size you were just at costs nothing at all.

**Video grew up.** HDR films play in real HDR, heavy 4K decodes on the graphics card instead of
stuttering, seeking lands faster, and films with Dolby or DTS sound are no longer silent on
Windows. You can pick the audio track (`A`) and the subtitle track, and subtitles themselves are
new: press `C` for captions, from inside the file or an `.srt` sitting beside it, styled however
you like in Settings.

**Movies show up straight away.** Browsing a folder of films no longer waits on poster frames,
and thumbnails appear in a fraction of a second rather than after a minute of blank tiles.

**More archives open, and they open in place.** RAR (including old RAR4), `.cbr`/`.cbz` comics,
and tarballs join ZIP and 7z. Archives now appear as cards while you browse, press `P` to step
inside one and `Alt+↑` to come back out, and a password you've already entered is tried
automatically on the next archive in the folder. Nothing is ever unpacked to disk.

### Added

- **HDR videos play in HDR.** Video mastered in HDR — most 4K movies (HDR10/PQ or HLG) and
  clips from recent iPhones — used to be flattened to standard range, dulling its color and
  highlights. It now plays with full HDR color and brightness on an HDR display (and is mapped
  correctly on a standard display). The app decodes the 10-bit video and applies the HDR curve
  on the graphics card, so it costs nothing on the way.
- **Switching between fit-to-screen and 1:1 is instant now.** When you stop on a photo, the
  app keeps its full resolution ready in the background, so toggling to actual pixels (and
  back) is immediate instead of pausing to re-decode each time — the same when you land on the
  next photo. How many nearby photos are kept ready is a new setting (default: the current one
  plus its immediate neighbors); a slower or lower-memory machine can dial it down. Videos,
  archives, vector art and enormous gigapixel images are left out (there's no meaningful "1:1"
  to hold), so they never balloon memory.
- **Big photos show instantly instead of a black screen.** Opening a large JPEG — especially
  over a network share — used to sit on black for several seconds while the whole file loaded.
  Now the photo's own embedded thumbnail appears right away (blurry but there), the loading
  dial keeps spinning so you know the sharp version is still coming, and it snaps into full
  detail the moment it finishes. Opening a folder's Thumbnails panel also shows the photos
  you've already seen immediately and fills in the rest as it goes.
- **Pick a video's audio track on Windows and Linux.** Films with several audio tracks
  (other languages, commentaries) can now switch between them mid-playback: the new
  **Playback ▸ Audio Track** menu lists every track with a check on the one playing, and
  `A` / `Shift+A` cycle through them (on Linux the menu shows **Next Audio Track**, since
  its menu bar has no submenus). The switch keeps your place in the video, and the app
  only confirms a change that really happened: a rare track that can't be decoded is
  refused with a message while the current sound keeps playing. This brings Windows and
  Linux up to par with the Mac.
- **Archives show up while you browse, and `P` opens them.** A `.zip`, `.7z`, `.rar`, `.cbz`,
  `.cbr` or `.tar.*` sitting in a folder is no longer invisible: it shows a card in the middle
  of the screen — a zippered folder, the file's name, and an **Open** button — and pressing `P`
  opens the archive as its own deck, exactly as if you had picked it from Open File. `Alt+Up`
  takes you back out to the folder, so you can go straight into the next one. Encrypted archives
  ask for the password the same way they always have. A folder that holds nothing but archives
  now opens instead of reporting no images. Browsing past an archive never opens or unpacks it —
  only pressing `P` does.
- **`Cmd+↓` / `Alt+↓` open, the way Finder does.** Both now do whatever `P` does — go into an
  archive, play a video or an animation — so the chord your fingers already know works here, and
  pairs with the `Cmd+↑` / `Alt+↑` that go back out to the enclosing folder. `P` still does
  everything it did.
- **Enter an archive password once for a whole folder.** When you unlock an encrypted archive,
  the app remembers that password for the rest of the session and tries it automatically on the
  next encrypted archive, so a folder of same-password archives only asks once. It's silent
  when a saved password works, and it falls back to asking if none fit. The passwords are kept
  in memory only, never written anywhere, and are wiped when you quit — matching how 7-Zip and
  WinRAR behave.
- **Turn off archives in the deck when you don't want them.** A new **View ▸ Show Archives**
  toggle (also in Settings, under Recursive) controls whether archives show as cards while you
  browse a folder. It's on by default; turn it off in a folder like Downloads that's full of
  archives you'll never flick through, and they stay out of your way. There's also a shortcut:
  when you open an archive that has no images, the "no images" notice now offers a **Don't show
  archives** checkbox that flips the setting right there. Opening an archive from Open File still
  works either way — this only changes whether a folder *lists* them.
- **Move between archives like you move between folders.** With Show Archives on, `Alt+←/→`
  (`⌘←/→`) steps through an archive's own folders, and once you're past the last one it moves to
  the previous / next archive in the same folder on disk. Pressing `Alt+↑` (`⌘↑`) to leave an
  archive drops you back on that archive in the folder, so `space` carries on to the next one
  instead of restarting at the top.
- **Archives show in the folder tree.** With Show Archives on, the `⇧F` folder tree now lists
  archives alongside folders, drawn with a zipper icon; clicking one opens the archive. Toggling
  the setting updates the tree live.
- **RAR archives open too, including older RAR4.** `.rar` files (both the modern RAR5 format
  and the older RAR4 format) and `.cbr`/`.cbz` comic books now open as browsable decks, with
  the contents verified byte-for-byte against the reference unrar tool during development —
  including archives that use RAR's compression filters, solid compression, and PPMd. RAR4
  archives whose headers are encrypted, multi-volume sets, and unsupported encryption are
  declined with a plain message saying exactly what is not supported, instead of a generic
  error or garbled images.
- **Password-protected RAR archives open.** RAR5 archives encrypted with a password —
  whether just the file contents (`-p`) or the whole archive including the file names
  (`-hp`) — now prompt for the password and decrypt in memory, the same way ZIP and 7z
  already do. A wrong password re-prompts rather than showing a confusing error.
- **Tarballs open like folders.** Blaze Viewer now views images and plays videos inside
  `.tar`, `.tar.gz` (`.tgz`), `.tar.bz2` (`.tbz2`), `.tar.zst` (`.tzst`), and `.tar.xz`
  (`.txz`) archives, alongside the existing ZIP and 7z support. A plain `.tar` opens
  near-instantly even when huge; compressed tarballs show a progress bar with a working
  Cancel while they load into memory, and one that would not fit in memory is refused
  up front with a clear message. Everything stays in RAM — nothing is ever extracted to
  disk, damaged or malicious archives fail with an honest error instead of a crash, and
  archive opens no longer freeze the app while a large file is read. The Details panel now names a Dolby Vision stream's
  profile and what its base layer amounts to ("Profile 8 — HDR10-compatible base layer"),
  and playing a **Profile 5** file — the one flavor whose colors cannot be shown correctly
  without Dolby's own processing — says so in a toast instead of leaving you wondering why
  the picture looks green and purple.
- **Subtitles on videos.** Press `C` to turn captions on and off; your choice is remembered.
  Blaze Viewer reads both the subtitle tracks stored **inside** an MKV or MP4 and a subtitle file sitting **beside** the video (the usual `Movie.eng.srt` or
  `Movie.vtt`) — SubRip (`.srt`), WebVTT (`.vtt`), ASS/SSA, and MP4's own timed text, all
  including non-Latin scripts and right-to-left languages. Text is rendered sharply at your
  display's real resolution, with a black outline so it stays readable over bright scenes.
  `C` prefers a forced/signs track matching the audio, then the file's own default track,
  then whatever it can read. (Image-based subtitles — PGS, VobSub — are not text and are
  still not shown.)
- **Forced subtitles now show on their own**, the way every other video player does it. The
  signs and foreign dialogue a film means everyone to read (the Elvish in *Lord of the
  Rings*) appear even with subtitles switched off. Pressing `C` still gives you the full
  dialogue track, and **Settings ▸ Subtitles ▸ Always show forced subtitles** turns the
  behavior off if you want a guaranteed-clean picture.
- **Pick a subtitle track from a list.** The new **Playback ▸ Subtitle Track** menu lists
  every track the file carries — named by language and format ("English · SubRip · Forced"),
  with a tick on the one you're watching. On macOS a button on the playback bar, just right of
  the running time, opens the same list. `Shift+C` steps through those very same tracks
  everywhere. Turning subtitles off and on again brings back the track *you* chose, rather
  than reverting to the app's guess.
- **Your subtitle language follows you to the next film.** Choose "Arabic (SDH)" on one
  episode and the next one starts on its Arabic track — even though the two files number
  their tracks differently, and even if one says `ara` where the other says `ar`. If a film
  hasn't got that language, it falls back to its usual choice instead of showing nothing.
- **Choose the audio track** (macOS): **Playback ▸ Audio** lists every track a film carries —
  the director's commentary, the second language, the stereo mix beside the 5.1 — with a tick
  on the one you're hearing, or press **`A`** to step through them (**`Shift+A`** goes back).
  It changes the sound without interrupting the picture. Blaze Viewer only ever says a track
  changed once it actually has, so the message can be trusted.
- **A new Playback menu** gathers the things that only apply to something playing —
  Play/Pause, frame stepping, subtitle tracks, and Live Photo audio — instead of leaving them
  scattered through View and Image. (Choosing the **audio** track from the menu is macOS-only
  for now.)
- **Garbled subtitles repair themselves.** Subtitle text that arrives mangled — `â™ª`
  instead of `♪`, `Iâ€™m` instead of `I'm` — is a mis-encoding that has been quietly
  breaking subtitles everywhere for decades. Blaze Viewer now detects and undoes it, and
  only ever when it can prove the text really was mangled, so correctly-written text
  (`café`, `señor`) is never touched.
- **Subtitle appearance is yours to set**: a new **Settings ▸ Subtitles** tab with
  font, size, color and opacity, outline, drop shadow, background, and vertical position —
  including **below the picture, down in the black letterbox bar**, which almost no player
  lets you do. Outline, shadow, and background scale with the text, so changing the size
  keeps everything in proportion. A live preview shows exactly what you'll get, drawn by the
  same renderer that draws the real thing, so it can't mislead you. Your choices are
  remembered.

### Changed

- **Holding a pan or zoom key ramps up more gently.** The hold-to-pan/hold-to-zoom
  acceleration now starts slower, takes a bit longer to build, and tops out lower, so
  fine framing at the start of a hold feels more controlled instead of lurching to speed.
- **Movie posters are chosen once and stay consistent.** A video's poster frame is now picked
  by a single scan per film, and its thumbnail is cut from the same frame — the strip and the
  main view can no longer show different pictures for the same movie. The pick itself is
  smarter about bright title cards (it judges every candidate at one fixed size, so film grain
  can no longer sneak a white intro card past the check), and once chosen, the frame is
  remembered for the session: showing it again after a resize or a long browse takes a fraction
  of a second instead of re-scanning the file.
- **Browsing movie folders never waits on posters.** Landing on a video now shows something
  instantly — its thumbnail if one exists, otherwise a placeholder tile — and the real poster
  appears in place when ready. Paging quickly through a folder of films no longer pauses on
  clips whose posters haven't been generated yet, and parking on a film quietly prepares its
  full-quality frame so fullscreen and window-size changes are as instant as they are for
  photos.
- **Fullscreen and window-size changes sharpen instantly.** Toggling fullscreen (or resizing
  the window) used to show a slightly soft image for about a second while the photo was
  re-processed at the new size. The sharp version is now produced directly on the graphics
  card from the full-resolution copy the app already holds, so the crisp image appears
  immediately and the second-long re-processing pause is gone. The fullscreen toggle also
  reacts faster now (it no longer waits out the delay meant for window-edge dragging).
- **Stepping back (or forward) right after paging is sharp much sooner.** When you stop
  paging, the app now readies the sharp versions of the photos *nearest* you first — the one
  right behind you used to be nearly last in line. And when a photo's full-resolution copy is
  already on hand, its sharp view is now produced directly on the graphics card in about a
  millisecond instead of re-processing the file from disk.
- **Skipping around in a video lands faster, especially on 4K clips.** To reach the spot you
  seek to, the app has to decode the frames leading up to it — but it used to fully process
  (color-convert and copy) every one of those in-between frames only to throw them away. It
  now processes just the single frame you land on. Seeks that pass through many frames — big
  jumps, and any seek on a hardware-decoded 4K video — are noticeably quicker (measured on a
  4K60 clip: the skipped-over decode dropped from ~200 ms to ~80 ms).
- **Heavy 4K video plays more smoothly.** Demanding 4K clips (roughly 4K30 and up) now decode
  on the graphics card instead of the CPU, so they hold full frame rate where before they
  could stutter. Lighter videos are unchanged — the CPU path is actually faster for them, so
  the app picks whichever is quicker for each clip.
- **Sharper GPU downscaling when a photo is fit to the window.** The full-resolution copy the
  app keeps ready is now mip-mapped, so when it's scaled to fit (a fullscreen toggle, a resize,
  or 1:1→fit) it uses high-quality trilinear filtering instead of plain bilinear — no more soft,
  faintly-aliased look on the instant frame. The result is close enough to the full re-decode
  that the brief re-sharpen after a fullscreen toggle is now hard to notice.
- **The side panels resize narrower now (macOS).** The folder / thumbnails pane shrinks all
  the way to 120 pt (was 200 pt) — once it's too narrow for the "Folders" / "Thumbnails" tab
  labels, they give way to just their icons rather than truncating. The info inspector goes a
  touch narrower too, down to 260 pt (was 280 pt).

### Fixed

- **The About panel on macOS now carries its open-source attribution.** It credits FFmpeg and
  its GNU LGPL v2.1 license and points at the full license texts inside the app bundle, which
  Windows and Linux already did. The bundle also now includes Sparkle's license text alongside
  the others.
- **Movie thumbnails appear almost immediately instead of after a minute of blank placeholders.** A film's poster is now kept as its thumbnail the moment it's generated, even with the thumbnail strip closed, so opening the strip shows the films you've already browsed past straight away rather than re-scanning every one of them (macOS and Linux; Windows already worked this way). Measured over a network share: first thumbnail 0.2 s, down from roughly a minute.
- **Films are no longer scanned twice over the network (macOS and Linux).** Every film in view
  was being scanned once for its main poster and again, at the same time, for its thumbnail —
  two trips over the network for a picture the first scan was already going to produce. The
  second scan is gone, so posters and thumbnails on a network share arrive appreciably sooner
  and no longer compete with each other for the same workers.
- **Toggling back to a size you were just at is instant.** Fullscreen/windowed is a
  two-state switch, and the app now keeps the exact pixels each side was showing —
  toggling back re-uses them immediately instead of re-processing the photo. This also
  makes toggles instant for color-managed and RAW photos, which can't use the GPU
  fast path.
- **Parking on a photo arms its instant fullscreen toggle much sooner.** The full-quality
  copy that makes toggles instant used to queue behind every neighboring photo's refill
  work, so on large photos the "toggle is now instant" moment could lag many seconds behind
  the loading indicator. It now loads immediately after the photo you're parked on.
- **Repeated fullscreen toggles no longer blur over and over.** Toggling fullscreen (or
  resizing) used to cancel the full-resolution copy the app was quietly preparing for the
  photo you're parked on — so each toggle re-blurred and re-sharpened, sometimes four or
  five times in a row, and advancing right after a toggle was blurry too. Work that doesn't
  depend on the window size (full-resolution copies, thumbnails, movie poster picks) now
  survives those changes, so after the first sharpening a toggle is instantly crisp and
  neighboring photos stay ready.
- **A failed thumbnail or photo gets a second chance.** A momentary network hiccup used to
  leave that photo's tile blank (or the photo showing an error) for the rest of the session.
  Coming back to it now retries once; only a genuinely unreadable file stays marked failed.
- **Raw Blu-ray rips (`BDMV` folders) show real posters.** Their stream files refuse the
  skip-ahead scanning used on normal videos; the poster is now taken from the opening frames
  instead of failing outright.
- **Moving to the next photo right after a fullscreen change stays sharp.** Toggling
  fullscreen used to throw away the high-quality copies of the neighboring photos, so
  pressing next/previous immediately afterwards showed a small blurry thumbnail for a couple
  of seconds. The app now keeps those full-resolution copies across the change and produces
  the sharp view from them instantly.
- **A photo can no longer get stuck blurry.** Two causes fixed. Paging quickly could
  occasionally make the app decode a photo's small placeholder twice and mistake the second
  copy for proof that no sharper version exists — that photo then stayed blurry until a
  window change; the duplicate is now recognized and ignored. And as a backstop, the app now
  notices any photo that has lingered blurry for a couple of seconds and fetches its sharp
  version on its own — even when its own bookkeeping (or the keyboard tracking) claims
  otherwise.
- **Fullscreen and window resizing stay sharp now — no blurry reload.** Toggling fullscreen (or
  resizing the window) on a large photo used to flash the photo's low-resolution embedded
  thumbnail and then re-sharpen, the same reload the Fit↔1:1 (`0`) toggle already avoids.
  Fullscreen now reuses the full-resolution copy the app keeps ready for the current photo:
  the picture is crisp immediately and stays crisp while the new size finishes decoding — it
  never drops to a lower-quality preview of the same photo mid-resize.
- **Photos no longer get stuck on a blurry preview after a fullscreen toggle.** Flicking to
  fullscreen while quickly moving between photos could leave one frozen on its low-resolution
  embedded thumbnail. It never sharpened until you resized the window or switched away and back.
  A fullscreen transition can briefly report a tiny viewport, so the sharp copy came back
  undersized and the app mistook that undersized frame for the finished image and stopped trying.
  The app now recognizes an undersized frame and keeps decoding until the real full-quality
  version lands.
- **The archive "open" card no longer gets stuck on top of a photo.** Opening an archive while a
  folder was still loading (or opening a folder while an archive was still opening) could leave the
  archive's card sitting over a stale, unrelated photo — pressing space changed the filename in the
  title bar but never the picture, and only resizing the window recovered it. The cause was a race
  between the folder-scan and archive-open background workers: a late batch from the folder scan
  could quietly swap the deck back to the folder while the screen still showed the archive. Opening
  either kind now cancels the other, and a stale batch is ignored, so they can't cross. The card
  also waits until the archive's own frame is actually on screen before it draws.
- **Opening an archive no longer occasionally shows a blank screen until you resize.** The first
  image of a freshly opened archive is decoded and shown immediately, the same way the app paints
  the first photo at startup, instead of waiting on a background decode that could intermittently
  get dropped and leave the deck blank until a window resize forced a redraw.
- **Dialogs no longer let a keypress slip through to the photo (Windows).** When a message like
  "This archive has no images to show" appeared, pressing Enter or Space to dismiss it also
  advanced to the next photo. The dialog is now properly modal: the key that closes it does only
  that, and no keypress reaches the viewer while a dialog is open.
- **Video thumbnails are no longer black or blank-white on Windows.** A film that opens on a
  black screen, a studio logo, a fade-in, or a bright title card used to show a black or
  washed-out thumbnail, because the app grabbed one of those first frames. It now looks for
  real, textured content — not just "something bright" — and, when a clip opens on an intro,
  seeks a little way past it to find a genuine scene. Home videos and photos, which open on
  content, are unaffected and just as fast.
- **Restoring the window from minimized no longer flashes a solid color (Windows).** A minimized
  window reports a zero-size client area, which the app was treating as a real resize: it shrank
  the photo to a single pixel, so on restore that one pixel was stretched to fill the screen for a
  moment before the full image reappeared. A minimize is now ignored, so restoring is instant.
- **Movies are no longer silent on Windows.** Films with Dolby (AC-3, E-AC-3) or DTS
  audio played without sound, because Windows has no built-in decoder for those formats.
  The app now decodes them itself, so nearly any film plays with sound. This also picks
  the film's intended default track (the one the disc authored as default) instead of
  whichever track happened to be listed first.
- **Faster video seeking on Windows.** Tapping the arrow keys to jump forward a couple of
  seconds — especially over a network share — used to take about a second because the app
  rebuilt its whole reader for every jump. A small forward jump now continues from where it
  already is, so it lands in about a seventh of the time.
- **Softer, tighter shadows on the floating panels and buttons (macOS).** Every floating
  surface — the welcome screen's Open buttons, the folder/thumbnails/inspector/Help panels, the
  pills, and the new archive card — shared one drop shadow that was invisible in dark mode but a
  large, hazy halo in light mode. It's now a subtle, tight lift in both themes.
- **Video playback is smooth again (macOS).** MKV and WebM files now play through the same
  renderer as everything else, instead of a path that quietly dropped a few frames every
  second on high-refresh displays. Audio-track switching (`A` / **Playback ▸ Audio**), the
  tick on the playing track, subtitles, seeking, and resume all carry over to the new path.
- **The info line and playback controls could vanish for an entire video.** Pressing play
  before the poster frame finished loading (near-guaranteed for a movie on a network share)
  left the app without the file's metadata, silently disabling the info line, the `i`
  toggle, and the on-hover playback controls until the video was closed. The metadata is
  now picked up mid-playback the moment it's ready.
- **Occasional stutters on videos played from a network share.** Playback now buffers up to
  ~1 second of decoded video ahead (within the same memory budget as before), so a brief
  slow read from a NAS/SMB share no longer outlasts the buffer and shows as a stutter every
  few minutes. Local playback gets the same headroom for free.
- **Seeking after a resume lands where you asked (all platforms).** Reopening a video at a
  remembered position and then scrubbing could silently aim the *audio* at the wrong spot —
  offset by the resume position — leaving it churning through minutes of sound or ending
  early. Both seeks are now measured from the start of the file, as they always should have
  been.
- **A click on the playback bar seeks once, not twice** (macOS). Clicking used to seek on the
  press and again on the release; it now seeks immediately on press, previews live while you
  drag, and only re-seeks on release if you actually moved to a new spot.
- **The scrubber knob no longer drifts out from under your cursor** (macOS). Clicking and
  holding on the playback bar could make the knob slide away and the video seek on its own,
  because the elapsed-time label changed width (e.g. crossing the one-hour mark) and nudged
  the whole bar sideways under the held pointer. The time now keeps a fixed width, so the bar
  stays put.
- **Seeking no longer pauses the video** (macOS). Clicking or dragging the scrubber on an
  MKV/WebM would stop playback dead — a click fires two internal seeks in a millisecond, and
  the second one mistook the first's momentary clock-hold for "the user paused." Playback now
  keeps whatever play/pause state it had across a seek, and the sound comes back with it.
- **Seeking forward in an MKV now actually goes forward.** Pressing `→` jumped the film
  *back* to the nearest 5-second mark instead of advancing 2 seconds; seeking backward was
  unaffected, which is why it looked so strange.
- **Resumed MKV/WebM videos keep their sound in step** (macOS). Reopening a video where you
  left off moved the picture to your spot but left the audio playing from the start, so it
  was silent or lagging until the sound caught up. Both now resume together.
- **The scrubber no longer flashes back after a click-seek** (macOS). Clicking ahead on the
  playback bar jumped to the spot, snapped back to where you were, then landed on the spot
  again; the knob now holds the position you asked for until the video actually gets there.
- **Rapid scrubbing lands where you let go** (macOS). Dragging quickly could let an earlier
  position win over your final one; only the last seek now takes effect.

## [0.2.1] - 2026-07-14

### Highlights

**PhotoBlaze is now Blaze Viewer** — new name, new home at blazeviewer.app. The feature
this app exists for, holding a key to race through your images, is now called **Blaze**.

⚠️ **Install this one, then remove the old PhotoBlaze.** Because the name changed, your
computer sees Blaze Viewer as a different program: it installs *alongside* PhotoBlaze
rather than replacing it, and PhotoBlaze will never update itself into it. Your settings
and shortcuts don't carry over, so any custom keys need setting once more.

Also in this release: **audio and subtitle tracks listed properly** in the Details panel
instead of a bare "Audio: Yes", **MKV and WebM playing through the system decoder on macOS**
with correct Dolby Vision, and **video posters appearing 2–4× faster**.

### Changed
- **PhotoBlaze is now Blaze Viewer.** The app, its website (blazeviewer.app), and everything
  in it have been renamed. The fast-flick feature this app exists for is now called
  **Blaze** — holding a key to race through photos is "Hold to Blaze".
  > ⚠️ **This version installs alongside the old one rather than replacing it.** The rename
  > changes the app's identity, so your computer treats Blaze Viewer as a brand-new
  > program: PhotoBlaze will not auto-update into it. **Uninstall PhotoBlaze first**
  > (Windows: Settings ▸ Apps — this also cleans up its "Open with" entries, which is why
  > deleting the folder by hand isn't enough; macOS: drag it to the Trash; Linux: delete
  > the old AppImage), *then* install Blaze Viewer. Your settings and keyboard shortcuts
  > are not carried over — they live in a new folder — so you'll need to redo any
  > customized shortcuts once.
- **About now links to blazeviewer.app** instead of the source repository, which is private.

### Added
- **Videos remember where you left off — for the current session.** Switch away from a video and
  come back (for example, press Space expecting pause — which actually advances to the next item —
  then Backspace) and playback resumes near where you were instead of restarting. Positions are kept
  only in memory and never written to disk; they're forgotten when you quit. A glance at the first or
  last few seconds isn't remembered (it just starts over), and a video you watched to the end restarts
  from the top. Works for every video and format on all platforms.
- **Opening photos from Explorer now reuses the running window (Windows).** Double-clicking a
  photo, or selecting several and pressing Open, hands them to the Blaze Viewer you already have open
  instead of launching a separate copy for each file. A multi-selection opens as one playlist, and
  the existing window comes to the front.
- **About now credits the open-source libraries Blaze Viewer builds on** — libheif, libde265, dav1d
  and FFmpeg — with each one's copyright and license. Their full license texts now ship alongside
  the app (in the `licenses` folder next to it on Windows and Linux, or inside the app bundle on
  macOS).

### Changed
- **MKV/WebM videos play through the system decoder on macOS, with correct Dolby Vision.** Videos in
  containers macOS can't open on its own now hand the compressed video to the system (VideoToolbox)
  decoder — the same engine the built-in player uses — so Dolby Vision and HDR render the way the film
  was mastered, at lower CPU cost, instead of the app converting color itself. Audio and seeking run
  on one shared clock for tight A/V sync. Anything the system can't decode from that path falls back
  automatically to the previous player; set `PB_NO_SAMPLE_BUFFER=1` to force the old path.
- **Keyboard zoom and pan ease in more gently.** Holding the zoom/pan keys now starts slower and
  builds up along a smooth curve instead of ramping linearly, so small taps make fine adjustments
  (handy for nudging a letterboxed film to fill the screen) while a longer hold still moves quickly.
  The top speed is also a touch lower.
- **Video posters appear much faster (macOS/Linux).** The still frame shown for a video (before
  you press play) is generated ~2–4× quicker: it now uses hardware decode and finds the first
  non-black frame at a small scale, converting only the chosen frame at full resolution instead of
  every candidate at 4K. On a 4K HDR film that's ~1.5s → ~0.6s of decode work — so a video opened as
  the first item stops sitting blank for several seconds.
- **HDR and 10-bit video now decode with more headroom (macOS/Linux).** The per-frame color
  conversion for 4K HDR (Dolby Vision / HDR10 / HLG) and 10-bit video moved onto the GPU, so the
  CPU does far less work per frame — smoother playback with margin to spare, especially on demanding
  files. Colors are unchanged (verified against a from-spec reference); rotated and unusual-format
  clips keep the previous path automatically. (Set `PB_VIDEO_NO_PLANAR=1` to opt out.)
- **Video details now list every audio and subtitle track, instead of just "Audio: Yes".** The
  Inspector's Details tab (`Shift+I`) shows each track on its own line — language, codec, channel
  layout, sample rate, and whether it's the default, forced, a commentary, or SDH — so a film with a
  director's commentary and three subtitle tracks reads as exactly that. Image-based subtitle formats
  (like PGS or VobSub) are still listed, marked "Unsupported". Details
  that genuinely can't be read say so, rather than claiming a file has no audio. Copy all details
  (`Shift+I` → copy) includes the tracks; if you copy while a video is still being read, the copy
  waits and gives you the complete set rather than a half-filled one. Reading a video's details never
  stalls the viewer — it happens in the background, so a damaged file or one on a slow network share
  can't freeze the window; the panel says "Reading video details…" until it's ready. A video inside a
  ZIP or 7z now reports exactly what the same file reports loose, and Windows, macOS and Linux all
  read the same file the same way.
- The info line (`i`) now defaults to the **bottom-center** of the screen instead of the
  bottom-right. (Existing users keep whatever position they've already set; this only affects
  fresh installs.)
- **Videos with several audio tracks pick a track deliberately.** A file that carries more
  than one audio track (say Dolby TrueHD plus a stereo mix) now honors the one the container
  marks as default or forced, instead of a blind guess.

### Fixed
- **A video's left/right arrows now seek reliably instead of occasionally doing nothing.** The
  arrows seek a playing video only when it isn't zoomed in enough to pan sideways. A rounding-level
  overflow — a video that fills the width, or an imperceptible zoom you didn't notice — could leave
  a sub-pixel sliver that flipped the arrows into an invisible pan, so they appeared dead even in
  Fit mode. Overflow smaller than a pixel is now treated as "fits," so the arrows seek.
- **Resizing the window, switching scale mode, or opening a folder no longer freezes on HEIC
  libraries.** These used to re-decode the current photo on the spot, stalling the app for a
  moment (about a quarter second on a 12-megapixel HEIC, longer on RAW). The current frame now
  stays on screen and rescales instantly while the sharper version is prepared in the
  background, so the app never hangs.
- **Seeking a video on a network share no longer kills the audio.** Jumping into a large
  movie stored on a NAS/SMB share used to make the audio cut out for the rest of playback
  (and stutter for a while). Two causes: the audio track was sought the slow way — a byte-by-byte
  scan through the file because the seek index only covers the video track — which took ~73
  seconds over the network on a 16 GB 4K film and left the audio decoder wedged; and on films
  with widely-spaced keyframes a large jump (especially backward) made the decoder briefly read
  more than expected while realigning, which was mistaken for a corrupt stream and cut the audio.
  Audio now seeks through the video index like the picture does (tens of milliseconds), realigns
  without giving up, and lands right on target, so sound stays in sync after a jump either way.
- **Demanding video audio no longer competes with the interface (macOS).** The audio for
  session-backed videos (MKV/WebM and other FFmpeg-decoded formats) is now decoded on its own
  background thread instead of the main UI thread, so heavy tracks (Dolby TrueHD/Atmos, large
  surround mixes) and rapid seeks stay smooth and don't hitch the window.
- **A corrupted audio tail is no longer mistaken for the clean end of a video.** A decode error
  partway through the audio now surfaces as an error rather than silently "ending" playback as if
  the stream had finished.
- **Holding a seek key no longer crackles or restarts the audio for every hop.** While
  you hold an arrow (or drag the playback bar), audio now pauses once, the video scrubs
  freely, and when you let go the audio rejoins in sync at the final position with a
  single clean resume — instead of tearing down and refilling the audio stream for every
  intermediate ±2 s step.
- **Video recovers instantly after falling behind.** When decoding briefly couldn't keep
  up, playback used to show every late frame one screen-refresh apart — a slow-motion
  crawl until it caught up. It now skips straight to the newest frame that should be on
  screen and stays in step with the audio.
- **A brief video hiccup no longer stutters the audio.** A momentary decode spike (a
  heavy scene, a GOP boundary) used to pause the audio the instant the next frame was
  late and resume it a beat later — an audible stop/start. Playback now rides out short
  video stalls (up to ~300 ms) by holding the current frame while audio continues
  uninterrupted; only a genuine sustained stall pauses for a real rebuffer.
- **4K HDR video can no longer get stuck "buffering" forever.** The decoded-frame
  memory budget could never hold the two HDR frames playback insisted on before starting
  (each 4K HDR frame is ~63 MiB against a ~95 MiB budget), so some window/scale modes
  never left the buffering state. The budget is now sized for HDR frames, and playback
  starts from however many frames actually fit rather than waiting for an impossible fill.
- **Short forward jumps in video are near-instant.** An arrow-key ±2 s skip forward now decodes
  ahead from where you are instead of seeking back to the previous keyframe and grinding the whole
  GOP. (Backward and long jumps still seek to a keyframe.)
- **HDR video plays more smoothly in large windows.** The per-frame HDR color conversion now runs
  across CPU cores (leaving headroom for audio), so it keeps up at higher resolutions instead of
  dropping frames. (A GPU-based conversion is the planned long-term replacement.)
- **Seeking in high-bitrate 4K / HDR videos is dramatically faster.** Jumping around a long-GOP
  clip used to stall for 1–3 seconds while it needlessly color-converted (and HDR-tone-mapped)
  every frame between the keyframe and your target — frames it only threw away. It now decodes
  those frames but converts only the one it lands on, cutting the wait roughly 7–10× (e.g. a 3.1 s
  seek down to ~0.5 s). macOS MKV/WebM and all Linux video.
- **Video poster frames for feature films.** Long films that open on a studio logo over black
  or a slow fade-in used to get an all-black thumbnail. The poster picker now seeks past the
  intro and chooses the most visually detailed frame it finds, so you get a real picture.
  (Mac MKV/WebM and all Linux video for now; MP4/MOV on Mac and Windows to follow.)

## [0.2.0] - 2026-07-13

### Highlights
- **Video playback** — clips (and videos inside ZIP/7z archives) with sound, seeking, and frame-stepping, on every platform.
- **Thumbnails panel** (`Shift+T`) — a scrollable strip to glance through and jump around your photos.
- **Undo a delete** (`Ctrl+Z` / `⌘Z`) — get a photo back if you trash it by mistake.
- **A mouse toolbar** (Windows/Linux) and **live Windows accent-color** matching.
- **Command-line launching** — open a folder, start a slideshow, shuffle, and more.
- **Faster, smoother** Live Photos, animation, and 4K video (now GPU-accelerated).
- Plus animated AVIF playback, Linux self-updates, and a batch of fixes.

### Added
- **Video playback.** Camera clips (MP4, MOV, MKV, WebM, AVI, and more) appear alongside your
  photos with poster frames and details (duration, codec, frame rate, audio). `P` plays with
  sound; arrow keys seek (`Shift` for ±10s, hold to scrub); `,` / `.` step frames. The info line
  grows an interactive scrub bar with a play/pause button. Plays any length at constant memory and
  leaves no trace on disk. Videos inside ZIP/7z archives play too (entries over 1 GiB are skipped).
  Windows and Linux (Linux is beta); a codec Windows lacks shows a dark tile, not an error.
- **Video playback on macOS, hardware-accelerated.** Clips play through the system player
  (AVPlayer/VideoToolbox) with a bundled FFmpeg fallback, so nearly every codec plays — with all
  the same controls, posters, and archive support.
- **Undo a delete — `Ctrl+Z` (`⌘Z` on macOS).** Restore a photo you sent to the Trash / Recycle Bin
  (also Edit ▸ Undo Delete); it comes back in place and PhotoBlaze jumps to it, even if it was the
  last photo in the folder. All platforms. A permanent delete (`Shift+Del`, or `⌥⌘⌫`) can't be undone.
- **Thumbnails panel — `Shift+T`.** A scrollable strip in the left pane (Folders / Thumbnails tabs)
  shows previews around your position with badges for videos, Live Photos, and animations. Click to
  jump — a far jump shows the thumbnail instantly, so there's no black flash. It follows as you
  navigate, reflects your rotations, and is resizable. Memory-only — no thumbnail files written. All
  platforms.
- **A toolbar for mouse control (Windows/Linux).** A button row under the menu in windowed mode:
  previous/next and random (hold to fly), folders, play/pause, slideshow, rotate, delete, panel
  toggles, a photo counter, and fullscreen. Toggles fill with your accent color. On by default —
  hide it from **View ▸ Show Toolbar**. (macOS has its own native toolbar.)
- **PhotoBlaze follows your Windows accent color.** Buttons, tabs, and selection match the accent
  you pick in Windows Settings and update live (Settings ▸ Appearance ▸ Accent: **System**,
  **Custom**, or **Blaze Orange**). A too-faint custom color is nudged to stay visible and button
  text stays readable. (Linux and macOS keep Blaze Orange for now.)
- **Command-line options.** `photoblaze --help` lists them all. Open files, a folder, or a
  `.zip` / `.7z`, and shape a single launch without touching your saved settings:
  `--slideshow[=SECS]`, `--shuffle` / `--reverse`, `--scale`, `--theme`, `--windowed` /
  `--fullscreen`, `--recursive`, `--start-at N|NAME`, `--mute`, and more. On macOS, install the
  `photoblaze` command once from **PhotoBlaze ▸ Install Command-Line Tool…**.
- **Animated AVIF plays (Windows and Linux).** `avis` image sequences show the play hint and loop
  like a GIF with correct timing and wide-gamut color. (HDR animated AVIF stays on the full-HDR
  still path; animated HEIC stays first-frame.)
- **Linux updates itself.** The AppImage checks in the background, downloads and verifies a new
  version, and swaps itself in on quit — the same hands-off updating Windows and macOS have. Update
  checks send only your version and CPU architecture, never anything about the photos you view.
- **Photoshop files without a flattened preview show something instead of nothing.** A `.psd` saved
  without "Maximize Compatibility" used to open blank; it now falls back to the embedded preview
  thumbnail. (macOS renders CMYK and other PSDs at full resolution via the system decoder.)
- **The About dialog shows the build's CPU architecture** (e.g. `Build 1ad1043 · ARM64`), so you
  can tell the native Windows ARM64 build from the x64 one at a glance.

### Changed
- **`Del` / `⌘⌫` no longer silently loses a photo when the Recycle Bin / Trash is unavailable.** On
  a Windows drive set to skip the Recycle Bin, or a macOS volume with no Trash (read-only or
  network), it now asks you to confirm a permanent delete — the same prompt as `Shift+Del` / `⌥⌘⌫` —
  instead of quietly deleting (Windows) or just failing (macOS).
- **Edit ▸ Undo names what it will undo** — "Undo Delete a.jpg" / "Undo Rotate a.jpg" (long names
  shortened) instead of a bare "Undo". All platforms.
- **Settings save as you change them (Windows/Linux).** Each change applies live and sticks — no
  Save/Cancel, just Done to close (as macOS already worked). "Reset settings" still restores defaults.
- **4K video plays on your graphics card.** Clips above 4K30 decode and color-convert on the GPU
  (~3× the 4K60 HEVC headroom, faster start); lighter clips keep the software path (also the
  fallback without a capable GPU). HDR (HLG/Dolby Vision) stays on software so brightness is correct.
- **Live Photos start almost instantly, every platform.** `P` begins as soon as the first frames
  are ready and extends while the rest decodes — a ~1–2s wait on Windows drops to a fraction, and P3
  color stays correct. On a slow machine it may briefly pause, then resume.
- **Smoother animation and Live Photo playback** — frames reuse one resident texture and upload
  buffer instead of allocating per frame (95th-percentile present overhead down ~3× at 1080p).
- **`F` is the full screen shortcut everywhere** (View menu and exit hint) instead of `F11`, which
  stays bound as a secondary. A keymap that had dropped `F` is healed on launch.
- **Renamed "Show All EXIF Info" to "Show Detailed Info"** (View menu), matching the panel it opens.

### Fixed
- **Undo no longer forgets an earlier edit after you delete a photo.** Saving a rotation and then
  deleting a photo used to silently drop the rotation from undo history. Undo now keeps every action
  — rotations and deletes, in any mix — until you open a different folder. All platforms.
- **Icons are crisp at 125%/150% display scaling** (and over Remote Desktop) — no longer blurred or
  flattened at the bottom.
- **Older camera clips play with sound on Windows.** Motion JPEG AVIs from 2000s point-and-shoots
  (Canon, Fujifilm `.AVI`) played silently; audio now goes through the same media layer as the
  picture. Modern MP4/MOV are unaffected.
- **Dropping files onto the window focuses PhotoBlaze** — the arrows and Space work immediately,
  without a click.
- **The folder tree (`Shift+F`) shows for ZIP and 7z archives** — it now falls back to the archive's
  own folder tree, and clicking a folder re-scopes the view.
- **ZIP/7z archives open on machines with less RAM** — the over-conservative memory guard no longer
  refuses every archive (even a tiny one) on an ~8 GB machine.
- **The About and Settings dialogs open on VMs / GPUs without a low-power Direct3D adapter**
  (e.g. Parallels on Apple Silicon) — they now use the viewer's Direct3D backend instead of failing
  to appear.
- **The Keyboard Shortcuts panel (`/` or `?`) no longer clips its last rows** on short windows.
- **The play hint (`▶ Play` / Live Photo pill) fades out cleanly** — background, border, and keycap
  fade with the label — and on Linux it no longer stays stuck until you move the mouse.

## [0.1.1] - 2026-07-08

### Added
- **macOS now updates itself.** PhotoBlaze checks for new versions in the background and, when
  one is available, downloads it and installs it the next time you quit — the same hands-off
  updating the Windows version already has, so you no longer need to re-download the DMG by
  hand. There's a **PhotoBlaze ▸ Check for Updates…** menu item to check on demand, and two
  switches in **Settings ▸ General ▸ Startup** — "Automatically check for updates" and
  "Download and install updates automatically" — if you'd rather manage it yourself. Update
  checks send only your version and macOS version, never anything about the photos you view.
- **Photoshop `.psd` files now open.** PhotoBlaze shows the flattened composite Photoshop
  saves inside the file (the default "Maximize Compatibility" merged image), so a `.psd` in a
  folder displays and flicks past just like any other photo — no Photoshop, no layer
  flattening, no slowdown.
- **macOS: transparent toolbar** (Settings ▸ Appearance ▸ "Transparent toolbar", on by
  default) — a zoomed or filled photo now extends up under the translucent glass toolbar
  instead of being cut off by an opaque bar, so you see more of the image. A soft gradient
  keeps the title readable over a bright photo. Fit-to-window is unchanged, and you can turn
  it off.
- **macOS: hold the toolbar nav / random buttons to "blaze"** — press and hold ‹ ›, the
  shuffle pair (or click-and-hold) and the toolbar flies through photos exactly like holding
  the arrow keys or Space: self-paced to how fast frames decode, so it never skips or stalls.
  A quick click is still a single step. Mouse users get the same fast flick-through the
  keyboard has always had.
- **macOS: "Set as Default" photo viewer** (Settings ▸ General ▸ File Associations). One click
  makes PhotoBlaze the default for every image type it supports — JPEG, PNG, GIF, TIFF, BMP,
  ICO, WebP, HEIC/HEIF, AVIF, JPEG XL, SVG, TGA, and **each camera's RAW format**
  (Sony/Nikon/Canon/Adobe DNG/Fuji/Panasonic/Olympus/Samsung/Pentax) — instead of hunting
  through Finder's Get Info ▸ "Change All…" one type at a time. It also updates the Quick Look
  "Open with" button (same setting). The row shows whether PhotoBlaze is already your default,
  and prompts you to move the app to Applications first if it's running from a quarantined copy.

### Changed
- **"Quick Full Screen" is now named as such**, everywhere it appears (View menu, toolbar,
  keyboard help, the exit hint, and the right-click menu) — so our instant borderless mode
  reads clearly apart from macOS's native full screen sitting right below it. Its shortcut is
  **F** (with **⌥⏎** alongside). On macOS, **F11** is no longer surfaced as the secondary
  shortcut in Settings ▸ Shortcuts — it needs the **fn** key and clashes with Mission Control,
  so it's now a hidden alternate that still works. F11 stays the visible secondary on Windows.

### Fixed
- **Panels no longer stretch while you resize the window.** As you dragged the window edge, the
  Folders tree, the Inspector, and the info line were stretched to the new window size (their
  text and rows squished or elongated) until you let go. They now redraw at the new size every
  step of the drag, so they keep their shape and reflow smoothly.
- **Panels no longer leak scrolled-off rows past their edges.** When the Folders tree or
  the Inspector held more rows than fit, a thin slice of the next scrolled-out row was
  painted outside the panel — into the header above and over the photo below. Rows now
  clip exactly at the panel's edge.
- **macOS: the Folders and Details panels are easier to resize.** Hovering the draggable inner
  edge of either panel now shows the ↔ resize cursor (the photo canvas was reasserting the plain
  arrow over the whole window and hiding it), the grab zone is wider and centered on the border
  so it's no longer a near-invisible one-pixel target, and dragging tracks the pointer smoothly
  instead of flickering between two widths.
- **macOS: the panels now fade in and out smoothly and consistently.** The Folders and Details
  panels used to pop instantly on close and, when hidden together with Tab, briefly collapse
  their contents before disappearing — a visible height jump. Now the Folders panel, the
  Details panel, the info line, and Help all share one quick, gentle fade whether you toggle
  them individually or hide everything at once, holding their full size the whole way out.

## [0.1.0] - 2026-07-07

### Added
- **macOS: a window toolbar** (customizable, hideable) for mouse-driven control — a
  discoverability layer over the keyboard-first core. The default set centers a **Previous /
  Next** pair, a **Random / Previous-Random** pair, a **Previous / Next Folder** pair (double
  chevrons — jump to a sibling folder), a **Slideshow** control that shows the current interval
  (e.g. "4s"), and a **Play Animation** button that dims on stills and lights
  up while a Live Photo / animation plays; trailing are a **Rotate ⟲ / ⟳** pair, toggles for the
  **Folders**, **Image Info**, and **Details** panels (which light up with a tinted background
  while open), and a **Fullscreen** button (kept until last as the window narrows, so it stays
  reachable). Every control just fires the command its keyboard shortcut and menu item already
  do. It merges into the title bar (which now shows the filename
  with the **folder name and "N of M" counter** as a subtitle — e.g. "Vacation · 2 of 147"),
  rendered in the system's Liquid Glass, and
  because it lives up there it doesn't eat into the image. Entering fullscreen **by the
  toolbar/menu** briefly shows how to get back out ("Press F to exit fullscreen") — skipped when
  you used the key yourself. **View ▸ Hide Toolbar** (⌥⌘T) turns it off, **View ▸ Customize
  Toolbar…** lets you drag your own set in or out (Scale, Zoom, Save Rotation, Pin, Compare,
  Copy, Copy Path, Show in Finder, Delete, Describe, Text, Open, Settings, Enclosing Folder),
  and it auto-hides in full-screen — so power users can make the window
  completely chrome-less again.
- **Windows: the rich panels are now a real UI (egui).** On the Windows/winit build, the
  **Help** (`?`), **Inspector** (Details / Text / Describe — `⇧I`, `T`, `D`), and **folder
  tree** (`⇧F`) panels are drawn with a proper retained-mode UI over the photo instead of the
  CPU-rasterized overlay — so they **scroll**, you can **select and copy** text, the folder
  tree has **disclosure chevrons** (browse without loading) and count badges, the Inspector
  has a **tabbed** header, and long metadata / descriptions no longer get cut off. They track
  the OS light/dark theme and composite correctly on SDR and HDR displays, with no cost to
  the flick-through hot path (the panel is only redrawn when it changes). This brings the
  Windows panels toward parity with the native macOS panels; drag-to-move and resize are still
  to come, and the toasts stay on the fast CPU layer.
- **Windows: the image info line (`i`) is now a real UI too**, matching the panels: it shows
  `folder/name · W×H`, a **Live-Photo** or **animation** mark, and a **codec badge**, and it
  **auto-ducks** — the folder tree / inspector shrink so they never cover it. Its fields
  (folder / filename / resolution / codec), position, and *show-by-default* are all in Settings
  ▸ Appearance, and the *Info panel opacity* slider now drives the whole chrome.
- **Windows: the folder-scan progress is now an ambient pill**, matching the panels and the
  macOS scan pill. When you open a large or deeply-nested folder, a top-center pill shows a
  spinner, the folder name and a live **N found** count, the sub-folder currently being
  scanned, and a **Cancel** button — so a slow scan is clearly in progress and stoppable
  without ever blocking your browsing (whatever's already found stays put when you cancel).
- **The image info line is now configurable** (Settings ▸ Appearance ▸ *Image Info*): a
  **"Show image info by default"** toggle sets whether the `i` readout starts shown on launch
  (the `i` key still toggles it live), a **Position** picker places it, and per-field
  checkboxes for **Folder**, **Filename**, **Resolution**, and **Codec** let you dial in
  exactly what it lists (Folder is prepended to the filename with a `/`). Field changes apply
  live, and at least one field always stays on.
- **A "Panel opacity" slider** (Settings ▸ Appearance) sets how much of the photo shows
  through the native panels — the folder tree, inspector, and scan pill. It defaults high to
  keep text crisp, and you can dial it down to ~50% to see more of the image behind the
  chrome. The panels now share one consistent backdrop (material, border, shadow), and the
  scan pill's heavier blur is dialed back to match the rest.
- **Finder-style folder browser on macOS** — the **⇧F** folder tree is now a real
  filesystem browser: **disclosure chevrons** expand/collapse folders (pure browsing — no
  scan), so you can walk through photo-less folders to *find* the one you want, then click a
  folder's **name** to open it. Siblings show at every level, the current folder is
  highlighted with a photo-count badge, an "up to *parent*" row climbs a level, and it
  scrolls. **Drag its right edge to widen it.** Reads happen off-thread, so a slow network
  share never freezes a click. (Archives keep the simple scoped list.) As you navigate, the
  tree **scrolls the current folder into view** and **auto-collapses branches you've moved
  past** — while leaving any folder you expanded yourself open — so it stays tidy on a tall
  tree or a short window.
- **Native Inspector panel on macOS** — Details, Text, and Describe are now one tabbed
  macOS panel (top-right, parallel to the folder tree) instead of three separate on-image
  overlays: crisp native text, an **icon + label** tab bar for Details / Text / Describe,
  selectable values you can copy, and a **✕** to close. **Drag its left edge to widen it.**
  It stays live — switching photos, or waiting on OCR / an AI description, updates in place.
  A **Copy button** (⧉ in the header) copies the whole active tab — details, recognized
  text, or the AI description — in one click, and you can now **drag-select across the whole
  readout** instead of one value at a time. **AI descriptions render full Markdown** —
  headings and bullet/numbered lists, not just inline bold/italic. The Describe tab has an
  **Ask** button that opens the follow-up-question dialog right there (no ⇧D needed).
- **Redesigned welcome screen on macOS** — with no photos open, the window shows a clean
  **Open File** / **Open Folder** pair (each with its shortcut key) and nothing else.
  Dragging images onto the window still works.
- **Native keyboard-shortcuts panel on macOS** — the **?** help panel is now a real
  macOS panel: crisp native text, keys shown as little keycaps (with plain separators
  so a `/` key never reads as "or"), two columns per section for a compact scan, and a
  **✕ close button** so you can dismiss it without hunting for the key. (First of the
  on-image panels to go native on Mac; the rest follow.)
- **File info position (Left / Center / Right)** — choose where the one-line info
  readout (**I**) sits along the bottom edge, under **Settings ▸ Appearance**.
  Whatever it shares a corner with gets out of the way: the detailed panel lifts
  above it, the folder tree shortens, and even a long filename spanning the width on
  a narrow window pushes both aside — so the info never overlaps another panel.
  Defaults to the right (unchanged).
- **Hide Panels (Tab)** — press **Tab** to hide every on-image panel (the detailed
  info / text / description panel, keyboard help, and the folder tree) without
  closing them, and Tab again to bring them all back — the Photoshop-style
  "unclutter my view" toggle. Any panel shortcut pressed while hidden reveals the
  panels instead of appearing to do nothing. Also in **View ▸ Hide Panels**. Toasts
  and the one-line info readout are unaffected.
- **AI image descriptions (D) + Ask about an image (⇧D)** — describe the current
  photo with a vision model, entirely on hardware you control. Press **D** for a
  description in an on-image panel (press **D** again to retry if it failed), or **⇧D**
  to type your own multi-line question — *"What products are visible?"*, *"What year
  does this look like?"* — and get an answer in the same panel. **Edit ▸ Copy AI
  Description** (and the right-click menu) puts the text on the clipboard. Configure it
  under **Settings ▸ AI**: point it at any OpenAI-compatible local model server (LM
  Studio, Ollama, llama.cpp — on this machine or your own network), pick a response
  length, and customize the prompt. Opening the tab fills a **model picker** with what
  the server is already serving — vision-capable models listed first — so you choose
  from a list instead of typing an exact model name; **Test & list models** re-checks
  it after starting a different model. Optional **auto-describe** describes each
  photo as you move to it while the panel is open. The prompt includes salient photo
  metadata (time, camera, location) framed as *unverified* so the model trusts what it
  sees. Nothing is uploaded except to the endpoint you configure; results are kept in
  RAM only. Available on Windows and Mac.
- **Copy Text from Image + text panel (T)** — read and copy the text visible in a
  photo, entirely on your machine. Press **T** to see the recognized text (and any
  QR-code contents, listed on top) in an on-image panel, or use **Edit ▸ Copy Text
  from Image** / the right-click menu to put it straight on the clipboard — the toast
  confirms what you got ("Copied 214 characters", "Copied text + 1 QR code"). Works
  on rotated photos and inside archives; results are kept in RAM only and nothing is
  ever uploaded. Recognized text is grouped back into **paragraphs**, so copied text
  reads as flowing blocks instead of hard-broken lines. Text recognition uses your
  operating system's built-in on-device OCR — Windows OCR on Windows, Apple Vision on
  the Mac — and QR codes are read on both.
- **Light mode** — a new **Theme** setting under Settings ▸ Appearance: **System**
  (default) follows your OS light/dark theme live, or pin **Light** / **Dark**. In light
  mode the on-image overlays (info panels, toasts, help, folder tree, scan card) switch
  to dark text on a translucent white panel, and the light and dark themes each get
  their own background color around the photo (both pickable in Settings). Available on
  Windows and Mac; on the Mac a pinned theme also restyles the menus and windows.
- **Folder tree overlay (⇧F)** — press Shift+F for a "you are here" view in the top-left
  corner: the opened folder shown **among its neighbors** under its parent, then **every
  folder at every level** down the path to the current photo's folder — the path expands
  in place, tree-style, so even when opening a big library lands you deep in its first
  folder, all the top-level folders stay one click away, and after hopping into a folder
  its adjacent folders are still right there (very deep paths collapse in the middle).
  The current folder is highlighted, its subfolders nest below it, and rows carry a
  photo-count badge where the count is already known. **Click a folder to open it**
  (exactly like Open Folder), including
  the topmost row — the parent of what you opened — to go up; rows light up on hover.
  Long lists show "… n more" rows — click them to page. The tree keeps tracking the
  current folder even while you hold a key and fly, works over an *empty* folder (so a
  photo-less folder is a navigation point, not a dead end), and shows an archive's
  internal folders for a `.zip`/`.7z`. Press ⇧F again to dismiss.
- **Folder navigation inside archives** — the ⇧F tree's rows are clickable for
  `.zip`/`.7z` decks too: click an internal folder to view just that folder, and click
  the archive's own row to bring the whole archive back. Switching folders is instant
  even for a huge solid `.7z` — the archive is never re-read or re-decompressed, and an
  unlocked encrypted archive never re-asks for its password. Nothing is ever extracted
  to disk.
- **Go commands** — walk the folder hierarchy without the picker: **Parent Folder**
  (⌘↑ on Mac, Finder's chord; Alt+↑ on Windows, Explorer's) plus **Previous / Next
  Folder** (⌘←/⌘→ / Alt+←/→) to step between sibling folders — the fast way to review
  a folder-per-day library. In the new Go menu, rebindable in Settings ▸ Shortcuts.
  They work inside archives too: Parent Folder steps back out one folder level at a
  time (then to the folder on disk containing the archive), and Previous/Next Folder
  step between the archive's sibling folders.

### Changed
- **Windows: a one-click installer with automatic updates.** PhotoBlaze now installs on Windows
  in a few seconds with no admin prompt (a per-user install), and keeps itself current — new
  versions download in the background and install when you quit, so you never fetch an installer
  again. This replaces the old Windows Installer (`.msi`) package.
- **Windows: crisper panel corners.** The egui chrome (info pill and codec badge, the Help /
  Inspector / folder-tree panels, the scan pill, keycaps, tab selector, and the Open buttons)
  now draws its rounded rectangles with an analytic signed-distance-field shader instead of
  egui's tessellated corners, so they're clean and resolution-independent on HiDPI instead of
  reading soft or jagged — closer to the native macOS panels. The codec badge's `JPEG` / `BMP`
  label is also vertically centered on its ink now (it used to ride high). No cost to the
  flick-through hot path (the chrome is only redrawn when it changes).
- **Fullscreen's primary shortcut is now `F`** (was `F11`) — the Mac-idiomatic single key,
  shown on the View-menu badge, the keyboard-help panel, and the toolbar's exit hint. `F11`
  and `Alt`/`Option`+`Enter` still work for Windows muscle memory.
- **Windows: the Live-Photo / animation play hint is now a real UI (egui).** When you settle on a
  Live Photo or animated image, a `Play` button (with the keyboard shortcut) flashes bottom-center
  above the info line — matching the welcome buttons — and clicking it plays; it holds while you
  hover and fades on its own otherwise. Replaces the CPU-rasterized hint.
- **Windows: the empty-state welcome screen is now a real UI (egui).** When no photos are open,
  the centered **Open File** / **Open Folder** buttons (each showing its keyboard shortcut) are
  drawn with proper buttons over "or drag and drop here", matching the macOS welcome screen —
  instead of the CPU-rasterized hint.
- **Settings polish.** The Settings tabs now have icons (General / Appearance / AI / Shortcuts),
  each section's heading sits **above** its card (like macOS System Settings) with a clearer gap
  grouping the heading to the settings it labels, and empty shortcut slots show a dimmed
  **Set / Add** placeholder so it's obvious which keys aren't bound yet. Secondary text in the
  panels (counts, sub-labels) is also a shade lighter in dark mode for better contrast over a
  bright photo.
- **All transient notifications are now native on macOS.** Every toast — Copied, rotate,
  Saved rotation, Pinned/Unpinned, muted/unmuted, deleted, "Scan stopped", "No photos in
  *Foo*", "Recursive folders: on", … — is one consistent **bottom-center SwiftUI pill**
  (matching the panel chrome) instead of the old CPU-rasterized HUD overlay, with a fitting
  icon (or icon-only for rotate/mute/save). One notification surface for the whole app.
- **Scanning a large folder no longer blocks you with a modal dialog.** On macOS a slow
  folder walk used to pop a modal "Scanning…" dialog. Now a compact, non-blocking pill sits
  at the top-center — "Scanning *Folder* · N found" plus the sub-folder being walked, with a
  **Cancel** — so you keep browsing the photos already streaming in while the rest scans.
- **A folder's own photos now come before its subfolders' photos** (files-before-folders),
  instead of interleaving them by name. So browsing — and previous/next folder (⌘←/→) —
  finishes a folder's photos and *then* descends into its subfolders, reading the way the
  folder tree looks top-to-bottom, rather than bouncing in and out of subfolders mid-folder.
- The one-line info readout (**I**) is now fully independent of the bigger panels:
  it has its own spot in the bottom-right corner and can be shown **at the same time**
  as the detailed info, text, or description panel (which now sits just above it)
  rather than replacing it. Its View-menu checkmark tracks independently of **Show
  All EXIF Info** — both can be checked at once.
- **The welcome screen's Open File / Open Folder buttons now share the play hint's on-image
  hover cue** (a subtle glow + 1% grow) — one consistent "this floats on your photo and
  responds to you" language for on-canvas controls, distinct from ordinary panel/dialog
  buttons.

### Fixed
- **Windows: photos are no longer clipped at the bottom edge in fullscreen.** The borderless
  fullscreen window was being sized to the monitor while the menu bar was still attached, so it
  ended up one menu-bar taller than the screen and its bottom hung off the display — cropping the
  bottom of any photo that filled the height. The menu is now hidden before the window is sized, so
  fullscreen matches the monitor exactly.
- **Windows: the image info line no longer jumps around between photos** when it's centered or
  right-aligned. It was positioned from the *previous* photo's width, so every photo landed it in a
  slightly different spot; it's now pinned to the correct spot from each photo's own width.
- **Random photo ([enter]) is actually random now.** The shuffle order was seeded with a fixed
  constant, so opening the same folder always produced the exact same "random" sequence — every
  launch, every day. Each open now draws a fresh seed, so the order varies from one open to the
  next as intended.
- **Flying through photos stays smooth with the Inspector's Text or Describe tab open.** OCR
  and AI-description scans were being kicked on *every* photo you flew past — an OCR thread or a
  describe network round-trip per frame — competing with decode and stuttering the flight. They
  now wait until you settle, so the current photo is scanned the moment you stop, and nothing
  expensive runs during a held fast scrub.
- **Tab (Hide Panels) now also hides the basic info line, not just the folder tree and
  Inspector/Help.** It stayed on screen after Tab, leaving one piece of chrome behind when
  everything else was supposed to declutter. It comes back — along with anything else Tab had
  hidden — the moment you press Tab again or **i**.
- **The welcome screen's Open File / Open Folder buttons no longer stack up multiple file
  pickers.** Clicking either button again (or clicking the other one) while an Open panel was
  already up spawned a second one on top instead of doing nothing — both buttons now disable
  while a panel is open.
- **Opening a folder with no photos no longer interrupts you with a modal alert.** On macOS,
  opening an empty folder popped a blocking "No supported images" dialog you had to dismiss.
  Now it keeps the photos you were already viewing and shows a brief "No photos in *Foo*"
  toast instead — a mis-click into an empty or deep folder never interrupts browsing.
- **Open Parent (⌘↑, or `P`) now climbs one level at a time from the folder you're viewing.**
  It went up from the folder you originally *opened*, so after a recursive open it jumped
  toward `/Users` or `/`. It also used to **get stuck**: when a parent had no photos of its
  own, opening it re-landed you in the same deep subfolder, so the next ⌘↑ went nowhere. Now
  it steps up from the current photo's folder and each further press continues up from the
  last, so repeated presses walk cleanly up the tree instead of oscillating.
- **Folders now sort case-insensitively (like Finder), not by raw byte order.** A recursive
  open landed on whatever subfolder sorted first by ASCII — where *every* uppercase letter
  beats *every* lowercase one, so `Screenshots` came before `onlinethumbnailcache` and the
  first photo showed up somewhere unexpected. Now folders and files order the way you'd
  expect (and the way the folder tree already showed them), so the first photo is in the
  first folder alphabetically — and ⌘←/→ lines up with the tree.
- **Previous/next folder (⌘← / ⌘→, Alt+← / →) is now "next photo, but by folder."** It used
  to jump to a sibling of the *opened* folder — after a recursive open, a seemingly random
  far-away subtree. Now it steps to the next/previous **folder boundary in the deck's
  sequence**: it enters subfolders, walks siblings, and climbs back up exactly as you'd
  traverse the tree — landing on that folder's first photo. Instant, no re-scan, and it can't
  dead-end (every jump lands on a real photo). (A single-folder deck still opens the next
  folder on disk.)
- Pressing **I**, then **⇧I**, then **I** again now does what you'd expect (turns the
  one-line readout off) instead of appearing to do nothing — the line and the detailed
  panel are no longer entangled.
- **Encrypted 7z archives with many files open dramatically faster.** The AES key was
  being re-derived from the password for every file in the archive (tens of
  milliseconds each, slower still with a long password), which dominated the whole
  open on stored, per-file-encrypted archives — the kind 7-Zip makes with "Store"
  compression plus a password. The key is now derived once and reused, the same way
  7-Zip does it: a 3,000-file encrypted archive drops from about 4 s to under 0.1 s,
  and a many-thousand-photo archive that took ~24 s now opens in the time it takes to
  read it from disk.

- **Solid 7z archives open about 2.5–3× faster.** A solid archive packs everything into
  one compressed block, which used to decode on a single core. When enough RAM is free,
  PhotoBlaze now decodes the block's independent chunks across many cores (a 10 GB
  archive drops from roughly 30 s to about 10 s). Non-solid archives already decoded in
  parallel and are unchanged, and on machines without the spare RAM the open simply
  works as before.

- **The Mac app is now a native SwiftUI/AppKit application** — the same fast Rust engine, with
  the chrome rebuilt Mac-native: real menus with shortcut hints on every command, native dialogs
  (Finder-style delete confirmation, password prompts for encrypted archives, progress for big
  archives and folder scans), a native Settings window (⌘,) with a **keyboard-shortcut editor**
  (every command rebindable, two slots each), a true borderless fullscreen that uses every pixel,
  window position/size remembered across launches, and the title-bar proxy icon. It replaces the
  previous Mac build under the same app identity, so file associations and permissions carry over.

- **The Open dialog now starts in your last-used folder.** On a fresh launch with nothing
  open yet, pressing O opens the picker in the folder you last viewed, so you're back in
  your library in one keystroke — the bare launch itself stays on the empty open screen and
  never auto-opens anything. Pinning a folder in Settings makes the picker always start
  there instead; once photos are open, the picker follows the current photo's folder.
- **Holding a key waits a touch longer (250 ms) before it starts flying**, so a slow tap on
  next/previous no longer skips ahead by accident (new-install default; an existing hold-delay
  setting is unchanged).
- **macOS: the About panel now shows the full app details** — the build stamp (git commit)
  alongside the version, the tagline, a clickable link to the GitHub page, and the copyright.
- **macOS: Settings now save automatically** — every change (including shortcut edits) applies
  and persists the moment you make it, the Mac way; the Save and Cancel buttons are gone. The
  window is sized to fit its content (long lists like Shortcuts scroll).

### Fixed
- **Toggling fullscreen (F) on the Mac no longer stretches what's on screen or leaves
  it the wrong size.** The transition used to briefly balloon/squeeze the current
  photo — or the "Open File" / "Open Folder" buttons on the empty start screen — for a
  frame, and returning to a window could leave the buttons stuck mis-sized until you
  nudged the window or moved the mouse. Content now holds its natural size through the
  transition and settles to the new window within a frame; if the app ever misses a
  size change (e.g. moving between displays with different scales), it now self-corrects
  immediately instead of staying stuck.
- **Previous/Next Folder (⌘←/⌘→, Alt on Windows) now skip folders with no photos.**
  Stepping into an empty sibling folder used to stop everything with a "No supported
  images in that selection." dialog — and since the deck never moved, every re-press
  hit the same folder again. The commands now hop straight to the nearest sibling
  folder that actually contains photos (each candidate is checked only until its first
  image, in the background, bounded so one enormous photo-less tree can't stall a
  keypress); if nothing in that direction has photos, a quiet "No more folders with
  photos" toast says so. Explicitly opening an empty folder (the picker, a tree click,
  drag-drop) still reports it — clicks never get redirected.
- **The folder tree can no longer freeze the app on a slow drive.** Opening the tree
  (⇧F), crossing into a new folder with it open, and the Previous/Next Folder commands
  used to read the disk on the spot — on a network share or a spun-down external drive
  that could hang the whole app for seconds. The tree now appears instantly from what's
  already known and fills in folder listings in the background.
- **Windows: hidden system folders no longer show in the folder tree.** `$RECYCLE.BIN`,
  `System Volume Information`, and other attribute-hidden folders Explorer hides are now
  filtered out.
- **The folder tree tracks correctly when photos from more than one folder are open**
  (e.g. two folders dropped together) — it used to stop updating as you moved between
  the extra folders.
- **Old zips with Windows-style folder names now show their folder structure.** Archives
  written with backslash entry paths (some legacy Windows archivers) appeared flat, with
  the folder tree unable to group or track them.
- **Windows: a pinned Light or Dark theme now themes the whole window.** The title bar,
  menu bar, and menu dropdowns follow the Theme setting instead of staying on the OS
  scheme, so dialogs no longer render a light body under a dark title bar (or vice versa).
- **Light mode consistency:** the loading pie now renders in the light scheme instead of
  staying a dark disc; the "Press P to play" button re-themes even while hovered; and
  launching on a light desktop no longer flashes the open screen in dark colors for the
  first frame.
- **Windows: installing a build over an existing install now actually replaces it.**
  Same-version installs (all betas carry the numeric version 0.1.0) used to pile up as
  separate entries in "Installed apps" while leaving the previously installed files in
  place — you had to uninstall by hand to really update. The installer now treats an
  equal-version install as a full upgrade: old entries are removed (including any
  duplicates already accumulated) and the new files land fresh.
- **macOS: toggling fullscreen (F) no longer wipes the menu bar.** Entering or leaving the
  borderless fullscreen mode could reset the menus to a bare default set (just PhotoBlaze /
  View / Window / Help) until relaunch; the full File / Edit / Image / View menus now
  survive the toggle — and anything else that tries to replace them.
- **macOS: the Settings tab icons no longer shift upward on the first tab change.** The
  toolbar icons (General / Appearance / Shortcuts) used to render a touch too small and low
  when the window opened, then visibly snap into place on the first tab switch; they now
  render in their final position from the start.
- **macOS: ⌘W closes the frontmost window again** (Settings, About, or the viewer) — a
  standard Close Window item is back in the File menu.
- **macOS: closing the last window now quits the app.** ⌘W on the viewer used to leave
  PhotoBlaze running with no window and no way to get one back — File ▸ Open and
  Open Folder silently did nothing. PhotoBlaze is a single-window app, so closing that
  window now exits cleanly (the same no-trace teardown as Esc); ⌘W on Settings or About
  still just closes that window.
- **macOS: quitting in borderless fullscreen no longer restarts the app on the wrong
  monitor.** Launching back into fullscreen now lands on the display you were using, exiting
  fullscreen restores your last windowed spot (not a default frame), and the fullscreen state
  itself is now reliably remembered across launches. Restoring a window saved on a display
  with a different scale factor (e.g. a 1x ultrawide vs. a Retina display) also lands
  correctly now instead of falling back to the default screen.
- **macOS: opening a huge folder tree no longer blocks browsing behind the Scanning
  dialog.** The progress sheet now disappears the moment the first photo is found (you can
  start flicking immediately), and the corner **scan chip** — `Scanning "Folder" — N images
  found`, with a Cancel button — now shows on macOS while the rest of the tree streams in,
  matching Windows.
- **macOS: a keypress landing right after a dialog, menu, or panel closed could be silently
  ignored** (most visibly as "Esc needs pressing twice to quit") — keys aimed at the viewer
  window now register even before macOS finishes handing keyboard focus back to it.
- **macOS: HDR highlights now render at the panel's full brightness** (the previous build could
  crush them toward SDR on launch), and the display's HDR headroom follows the window across
  monitors — including HDR being toggled while the app is running.
- **macOS: sharp/blurry rendering after launch or moving between displays with different scale
  factors** (e.g. a 1x ultrawide and a Retina display) is fixed — the canvas now tracks backing-
  scale changes immediately, so on-screen buttons stay crisp and clickable.

### Added
- **Flicker compare mode — pin a photo, then flip.** Press **Y** to pin the photo you're on
  ("Pinned for compare"), browse anywhere, then press **Y** to flip between the pinned photo
  and where you are — full screen, at full resolution, instantly (the pinned photo stays
  ready on the GPU no matter how far away you fly). It's the blink-comparator way to pick
  the best of a burst: your eye catches what *changes*, which side-by-side can't do. Zoom
  into a detail first and the same crop carries across the flip (for same-size photos, like
  a burst pair). **Shift+Y** moves the pin to the current photo — or unpins, if it's already
  the pin. Both commands live in the Image menu and the right-click menu, both keys are
  rebindable in Settings ▸ Shortcuts, and the pin is forgotten when the app closes (nothing
  is ever written to disk).
- **Show the current photo in Finder / File Explorer.** A new **File ▸ Show in Finder** (macOS)
  / **Show in File Explorer** (Windows) command opens the photo's containing folder with the file
  selected, so you can jump from the viewer straight to the file on disk. It's grayed out for
  photos inside an archive (there's no file to reveal) and on the empty open screen.
- **Right-click a photo for a context menu.** A secondary-click over the image brings up the
  common per-photo commands — Next / Previous / Random / Previous Random, Rotate Left / Right,
  Play/Pause (for animated photos and Live Photos), Start/Stop Slideshow, Copy Image, Copy File
  Path, Copy Image Details, Show in Finder / File Explorer, and Enter/Exit Fullscreen. It works
  in fullscreen too, where the menu bar is hidden — so it's the easy way back out.
- **Copy a photo's details** to the clipboard as text (from the right-click menu) — the same
  facts the info panel shows (dimensions, format, size, and every EXIF tag).
- The **About** dialog now shows a **build identifier** (the git commit the build came from,
  with a `-dirty` marker for a build with local changes) under the version — so a specific
  build can be traced back to the exact code it was built from.
- **Play animated images on demand.** Animated **GIF, APNG, and animated WebP** (plus
  animated AVIF/HEIC on macOS) can now be played back — press **P** to play/pause. Landing on
  an animated photo flashes a brief **▶ Press P to play** hint (never while you're flicking
  through a folder). Step through frames one at a time with **.** (next) and **,** (previous) —
  stepping pauses playback, and holding either key scrubs. Browsing stays exactly as fast as
  before: flicking through a folder still only decodes each photo's first frame, and the whole
  animation is decoded only when you actually ask to play it. Once you pause on an animated
  photo it's quietly prepared in the background, so pressing **P** plays **instantly** even for
  slower formats (a large WebP or AVIF used to take a second or two to start). All three
  shortcuts are remappable (Settings ▸ Shortcuts) and available under the **Image** menu.
- The detailed info panel (**Shift+I**) now shows animation properties for an animated photo —
  the current frame / total frames (live while it plays or steps), the frame rate, the
  duration, and the loop count.
- **Live Photos play** (macOS): landing on an Apple Live Photo (a still with a companion
  `.mov` — both the older JPEG and newer HEIC variants) shows a **Live Photo ◉ Press P to play**
  hint; pressing **P** plays the motion using the same controls as animations (play/pause,
  frame-step with **.** / **,**). The motion is prepared in the background while you look at the
  still, so playback starts promptly, and it snaps back to the crisp full-res photo a beat after
  it finishes. The Live Photo's **audio** plays with the motion; mute it with **M** (or Image ▸
  Mute Live Photo Audio — the choice is remembered). The detailed info panel shows it's a Live
  Photo (with frame count / rate / duration), and the basic info line marks it **· Live**.
- **Live Photos play on Windows too.** The same Live Photo experience that landed on macOS
  now works on Windows: landing on an Apple Live Photo (a still with a companion `.mov`)
  shows the **Live Photo ◉ Press P to play** hint, **P** plays the motion with sound (mute
  with **M**), and frame-step / info-panel details all work identically. The motion decodes
  through the Windows OS decoder, so H.264 clips (iPhone 6s) work out of the box and HEVC
  clips (iPhone 7 and later) use the same **HEVC Video Extensions** the viewer already
  relies on for HEIC stills — plus the frames now follow the clip's true per-frame timing.
- **The open screen is now interactive.** With no photo loaded, PhotoBlaze shows two clickable
  buttons — **Open File** and **Open Folder** — each with its keyboard shortcut shown dimmed and
  right-aligned, menu style (`O` and, on macOS, `⇧ O`), reflecting anything you've remapped in
  Settings ▸ Shortcuts. They light up on hover and open the picker on click; the keyboard
  shortcuts still work exactly as before. (Replaces the old "Press O to open…" text hint.)

### Changed
- **HEIC is much faster on Windows.** Full-resolution HEIC decoding now uses a parallel
  CPU decoder (libheif) instead of the Windows built-in codec, which can only decode one
  photo at a time no matter how many cores the machine has. Measured on the reference
  corpus: ~4.9× the throughput (45 vs 9 full decodes per second on a 12 MP iPhone HEIC),
  with lower per-photo latency too. Combined with the existing look-ahead, sharp
  full-resolution HEICs are now pre-decoded around the photo you're on as you browse,
  instead of each one sharpening only after you land on it. (Ships in the installer
  build; H.264/HEVC hardware requirements are unchanged.) It also **renders some HEICs
  more faithfully**: full-range HEICs (e.g. photos received through Apple shared albums)
  were decoded by the Windows codec as TV-range — washed out, with the deepest shadows
  and brightest highlights clipped. The new decoder honors the file's tags, so those
  photos get their real contrast back.
- **"Set default…" now opens PhotoBlaze's own page** in Windows Settings ▸ Default apps —
  with every image type PhotoBlaze handles listed for one-click switching — instead of
  dumping you at the top of the generic Default apps list. Works on existing installs
  (the button registers the app for your user account if the installer hasn't), and new
  installs register machine-wide.
- **The keyboard-help overlay (`?`) has been redesigned.** It's now grouped into sections
  (Browse, View & Zoom, Animation, Files & App) with each command's shortcut shown dimmed and
  right-aligned, menu style, at a more compact size that fits on screen. On macOS the shortcuts
  use the real Mac symbols (⌘, ⇧, ⌥, ⌫) matching the menu bar — so **Move to Trash** shows ⌘⌫
  and **Copy** shows ⌘C, not the legacy keys. It also now lists shortcuts that were missing:
  Play/pause and frame-step, Mute Live Photo audio, Copy, Copy path, Save rotation, Undo, Move
  to Trash, and Delete permanently. All reflect any bindings you've remapped in Settings.
- The animation / Live Photo **"Play" hint** now matches the open-screen buttons — a play icon,
  "Play", and the dimmed **P** shortcut — instead of the old "Press P to play" text, and it's a
  **real button**: hovering it holds it open (pausing the fade) and lights it up, and clicking it
  plays, just like pressing **P**.
- The **Image** menu now shows each command's keyboard shortcut — Next, Previous, Random,
  Rotate, Play/Pause, and frame-step — reflecting any shortcut you've remapped in
  Settings ▸ Shortcuts. (On macOS these are single, unmodified keys like Space or R that a
  native menu can't display as a shortcut without hijacking the key, so those items stay
  label-only there; the ⌘-based commands such as Copy and Settings show their shortcuts as
  usual.)
- **Open a folder and start browsing immediately — even huge, deeply nested ones.** Folders
  now **stream in**: the first photo appears almost at once and the rest of the library loads
  in the background while you flick through what's already there, instead of waiting for the
  whole tree to be scanned. Applies everywhere a folder opens — the picker, drag-and-drop,
  double-click / file association at launch (the window shows right away now), and the
  recursive toggle (**Ctrl+R**). A small status card in the top-right names the folder and
  shows the image count climbing as it loads, with a **Cancel Scan** button (or
  **File ▸ Stop Scanning**) to stop early and keep whatever has loaded so far. Toggling
  recursion **off** mid-scan instantly drops to just the current folder. Quick folders still
  open instantly with no chrome; a "Scanning Folder" dialog only appears in the rare case the
  very first photo is slow to find.
- The on-image overlays (the info pill, toasts, the EXIF/help panel, and the "Press O to
  open" hint) now have wider, balanced side margins, so their text no longer sits tight
  against the left and right edges.

### Fixed
- **Show in File Explorer now actually shows the photo** (Windows). For almost any real
  path — anything with a space in it, like `My Photos`, or a comma — it opened a Documents
  window with nothing selected instead of the photo's folder, because of how Explorer's
  `/select` argument was quoted. Paths with spaces, commas, and non-ASCII characters all
  select correctly now.
- **A slow folder scan no longer waits for you to move the mouse.** On a slow scan of a
  quiet app, the first photo (and the scanning progress card) could stall until the next
  input event woke the app; the app now keeps checking on its own while a scan streams in.
- **Opening another archive while a large 7z is still loading is now reliable.** The
  superseded load could finish late and replace the archive you'd just opened; and if an
  archive open died mid-load, its "Opening…" spinner could stay up forever.
- **The "Scroll wheel" setting (pan vs zoom) now applies to a macOS trackpad**, not just a
  mouse wheel. A two-finger swipe was hard-wired to pan and ignored the setting; now Pan stays
  the default but choosing **Zoom** makes a swipe zoom, and **Ctrl+swipe** always does the other
  action (so zoom is reachable even in Pan mode). Pinch-to-zoom is unchanged.
- **Copy Image (Ctrl/⌘C) now works on macOS** — it previously showed "Copy failed" because the
  image clipboard was implemented only on Windows. Like on Windows, it copies **both** the
  picture and a reference to the file, so a paste does the right thing wherever it lands: paste
  into an image editor or document to get the **pixels** (with any unsaved rotation baked in),
  into **Finder** to copy the **file**, or into a **terminal** to paste its **path**. (An image
  from inside an archive has no file, so it copies just the pixels.) Linux copies the pixels via
  arboard. Copying the *file path* as text (⇧⌘C) already worked everywhere.
- **Opening a photo is instant again — no more multi-second freeze on RAW or large images.**
  The first frame is now decoded **preview-first**: for RAW and HEIC the embedded preview shows
  immediately (and refines to full resolution in the background a moment later), instead of
  running a full sensor demosaic on the UI thread — which could beachball the app for many
  seconds when opening a large RAW from Finder. Plain photos (JPEG/PNG/…) open the same as
  before, just without ever blocking the window.
- Overlay text (the scan card, info/EXIF panel, loading spinner, "Press O to open" hint) now
  stays crisp when you drag the window between monitors of different pixel density (e.g. a
  regular display and a Retina one) — previously it was baked at the starting monitor's DPI
  and looked soft or wrong-sized on the other. The viewer photo itself was already correct.
- macOS app icon: the Clear/Tinted (monochrome) appearance now reads high-contrast
  instead of washed-out, using dedicated white artwork shown only in that mode.

## [0.1.0-beta.4] - 2026-06-30

### Added
- **Mouse & trackpad zoom & pan** (Windows + macOS): plain scroll pans the image — a
  mouse wheel or a precision-trackpad two-finger swipe, both axes — and **Ctrl+scroll**
  zooms toward the cursor. Prefer the reverse? Settings ▸ General ▸ Navigation Feel ▸
  **Scroll wheel** switches the default to zoom (then Ctrl+scroll pans). Click-and-drag
  also pans when zoomed in (the pointer shows an open hand when panning is available, a
  closed hand while dragging).
- **Trackpad gestures** (macOS): native pinch to zoom and two-finger swipe to pan, both
  centered on the pointer — a pinch zooms toward wherever the cursor is. A two-finger
  double-tap toggles 100% (the same as pressing `0`). On Windows these arrive as scroll
  events, so two-finger swipe pans and zoom is Ctrl+scroll (native pinch isn't available
  there).
- All of the above drive the same zoom/pan as the keyboard, so they share its limits and
  reset framing on each new photo.
- **Undo** (Ctrl+Z, ⌘Z on macOS, or Edit ▸ Undo) reverses a saved rotation, restoring
  the file's previous EXIF orientation. The Edit menu names what will be undone (e.g.
  "Undo Save Rotation") and is grayed out when there's nothing to undo. Multiple saves
  can be undone in turn.
- Fullscreen now also toggles with the **F** key, alongside F11 and Alt+Enter — a
  memorable, discoverable shortcut for the app's most-used view toggle.
- **Copy File Path** (Shift+Ctrl+C, or Edit ▸ Copy File Path) copies the current
  photo's full path to the clipboard as text — handy for pasting a filename into a
  message or terminal. (Archive entries copy their entry name.)
- macOS: a native **Window menu** — Minimize (⌘M), Zoom, and Bring All to Front,
  with the standard live window list — so the menu bar feels like a real Mac app.
- macOS: the title bar now shows the current photo's **proxy icon** (in windowed
  mode) — ⌘-click it for the enclosing-folder path, or drag it into Finder, Mail, or
  Messages to move or attach the file, just like a native document window.
- macOS: **file associations** — PhotoBlaze now registers for images (JPEG, PNG, HEIC,
  AVIF, GIF, TIFF, BMP, WebP, JXL, SVG, ICO, JP2, TGA, camera RAW) and image archives
  (ZIP, 7z). Double-click one in Finder, drag it onto the Dock icon, or use "Open With ▸
  PhotoBlaze" and it opens — whether or not the app is already running. It registers as a
  candidate handler (never silently seizes a file type's default).

### Changed
- New **brand accent color**: the chrome's accent is now PhotoBlaze orange (`#FF4915`,
  matching the logo) instead of the old Windows blue — it colors primary buttons, the
  active settings tab underline, selection, slider and toggle fills, and accent icons.
  Destructive actions (the Delete button, danger icons) use a darker red sibling so they
  stay clearly distinct from the primary action.
- The **Settings** dialog's section tabs (General / Display / Shortcuts) are now a clean
  underlined pivot — the active section is marked by a slim accent underline instead of a
  filled blue button, so it no longer competes with the Save button, and the labels have
  room to breathe.
- The View menu's info items are now clearer: **Info Panel** → **Show Image Info**
  and **Full EXIF** → **Show All EXIF Info**.
- macOS: the **Enter Full Screen** menu item (⌃⌘F) now flips to **Exit Full Screen**
  while in full screen, matching standard Mac apps — and stays correct whether you
  toggle from the menu, ⌃⌘F, the green window button, or a Mission Control gesture.
- macOS: the borderless fullscreen (F / ⌥⏎) is now truly **chromeless** — it auto-hides
  the menu bar and Dock, reclaiming that screen space for the photo (and no longer
  clipping the photo's top edge behind the menu bar), while staying in the current Space
  (no full-screen animation). The menu bar and Dock still slide down/up on hover.
- macOS: the File menu's delete items now use Finder's idioms — **Move to Trash (⌘⌫)**
  and **Delete Immediately… (⌥⌘⌫)** — with the shortcuts shown in the menu. (The Del /
  Shift+Del keys still work too.) ⌥⌘⌫ is used rather than ⇧⌘⌫, which Finder reserves for
  Empty Trash.
- macOS: on-screen text overlays (the toasts and the info / EXIF panels) now render
  in **SF Pro**, the macOS system font, instead of Arial — a cleaner, native look.
- macOS: the 7z-archive memory check now reads the machine's actual available RAM
  instead of assuming a fixed 8 GB, so the "archive too large to open safely" guard
  is accurate on every Mac.

### Fixed
- The View menu's **Show Image Info** and **Show All EXIF Info** items now show a
  checkmark when their panel is on, so the menu reflects what's actually displayed.
- Opening a **large or deeply nested folder** (e.g. your whole Pictures library, or
  macOS's `~/Library`) no longer freezes the window — or crashes — while it's scanned.
  The folder is now walked off the main thread (the current photo stays interactive,
  and a slow scan shows a brief "Scanning folder…" note), and the scan can no longer
  loop forever on a folder symlink/alias that points back at itself.

## [0.1.0-beta.3] - 2026-06-29

### Added
- Settings now lets you choose where the **Open dialog starts**: the current photo's
  folder (default) or a specific folder you pin. Pinning a folder also stops the dialog
  from quietly remembering — and revealing — where you last browsed, on the next launch.
- Opening a 7z archive now shows a **progress bar with a Cancel button** instead of
  a spinner that could appear to hang forever — with the percentage and bytes
  decoded — so a large archive shows real progress and can be stopped at any time.

### Changed
- Opening a second archive while one is still loading now cancels the first instead
  of decompressing both at once (which could exhaust memory).

### Fixed
- Pressing Open (the file picker) while viewing photos inside an archive now opens in
  the folder that contains the archive, instead of trying to browse inside it — which
  failed on an encrypted archive with "Windows cannot open the folder."
- Password-protected 7z archives now open dramatically faster — often 30–40×. Two
  separate problems were fixed: the decryptor read the compressed stream in 512-byte
  chunks straight off disk (millions of tiny reads on a large archive — slow when
  cached, near-hung when not), now solved by buffering; and an archive of many small
  images (one encrypted block per image) derived each image's decryption key one after
  another. Those independent blocks now decode in parallel across all CPU cores — the
  way 7-Zip does it — turning a ~3-minute open of a 3,000-image encrypted archive into
  a few seconds, with memory still bounded.
- Canceling a large archive open now stops promptly — even partway through a single
  big block — instead of only at the next block boundary.
- An archive mixing photos with large non-image files (videos, documents) opens
  faster: blocks containing no images are skipped instead of being decompressed.
- Hardened against malformed/hostile archives: an oversized or decompression-bomb
  entry (including a compressed SVG) is refused with bounded reads, so it can't
  exhaust memory before the decoder rejects it.
- Settings dialog now animates without needing the mouse to move: combo dropdowns
  open on click, the "Checking…" spinner advances, and the text cursor blinks —
  by honoring egui's requested repaint timing (immediate re-arm for zero-delay
  requests, a scheduled wake for timed ones) in the dialog loop.

## [0.1.0-beta.2] - 2026-06-28

### Added
- Empty-state screen: a centered "Press O to open…" panel over the letterbox
  background when no image is loaded (bare launch, or after the last photo is
  deleted), cleared the moment a photo is shown.
- View menu: **Slideshow Faster** (`[`) and **Slideshow Slower** (`]`) items.

### Fixed
- Dialog windows are clamped to the monitor, so a saved or newly-opened dialog
  can't land off-screen after a monitor/resolution change (multi-monitor aware).
- A toast that ended up jammed in the corner after a fullscreen toggle is now
  re-shown in the correct position.
- The slideshow interval is clamped to its `[min, max]` bounds, so the `[` / `]`
  keys can't drive it to zero or negative.

## [0.1.0-beta.1] - 2026-06-28

Initial beta — a fast, keyboard-driven Windows photo viewer.

### Added
- Fit-to-screen viewing, keyboard navigation, and hold-to-fly fast scrubbing.
- Scaling modes (fit / crop-to-fill / original 1:1), zoom, and rotation with a
  lossless EXIF-orientation save.
- Slideshow mode with an adjustable, persisted interval.
- Multi-codec decode (JPEG, PNG, GIF, BMP, TIFF, WebP, JXL, SVG, RAW; AVIF/HEIC
  via Windows codecs) with in-shader ICC color management plus wide-gamut and
  HDR output.
- EXIF info panel, copy-image-to-clipboard, and delete to Recycle Bin or
  permanent delete.
- ZIP and 7z archive viewing (RAM-only — never extracted to disk).
- Privacy guarantee: no persistent record of which photos were viewed.
- Signed WiX/MSI installer with file associations and an "Open with PhotoBlaze"
  folder verb.

[Unreleased]: https://github.com/fullspecsystems/blazeviewer/compare/v0.12.1...HEAD
[0.12.1]: https://github.com/fullspecsystems/blazeviewer/compare/v0.12.0...v0.12.1
[0.12.0]: https://github.com/fullspecsystems/blazeviewer/compare/v0.11.2...v0.12.0
[0.11.2]: https://github.com/fullspecsystems/blazeviewer/compare/v0.11.1...v0.11.2
[0.11.1]: https://github.com/fullspecsystems/blazeviewer/compare/v0.11.0...v0.11.1
[0.11.0]: https://github.com/fullspecsystems/blazeviewer/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/fullspecsystems/blazeviewer/compare/v0.9.1...v0.10.0
[0.9.1]: https://github.com/fullspecsystems/blazeviewer/compare/v0.9.0...v0.9.1
[0.9.0]: https://github.com/fullspecsystems/blazeviewer/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/fullspecsystems/blazeviewer/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/fullspecsystems/blazeviewer/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/fullspecsystems/blazeviewer/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/fullspecsystems/blazeviewer/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/fullspecsystems/blazeviewer/compare/v0.3.1...v0.4.0
[0.3.1]: https://github.com/fullspecsystems/blazeviewer/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/fullspecsystems/blazeviewer/compare/v0.2.1...v0.3.0
[0.2.1]: https://github.com/fullspecsystems/blazeviewer/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/fullspecsystems/blazeviewer/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/fullspecsystems/blazeviewer/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/fullspecsystems/blazeviewer/compare/v0.1.0-beta.4...v0.1.0
[0.1.0-beta.4]: https://github.com/fullspecsystems/blazeviewer/compare/v0.1.0-beta.3...v0.1.0-beta.4
[0.1.0-beta.3]: https://github.com/fullspecsystems/blazeviewer/compare/v0.1.0-beta.2...v0.1.0-beta.3
[0.1.0-beta.2]: https://github.com/fullspecsystems/blazeviewer/compare/v0.1.0-beta.1...v0.1.0-beta.2
[0.1.0-beta.1]: https://github.com/fullspecsystems/blazeviewer/releases/tag/v0.1.0-beta.1
