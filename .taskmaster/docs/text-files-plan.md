# Text files, code and 90s scene art (#173)

Rach, 1 January 2027, from a conversation with JD. Written against `d4cb09b0` (0.12.0). Revised the same day after an independent review and Rowan's reading of the code.

**The goal:** landing on almost any text file shows it at once, whatever its size, extension or encoding. Blaze's edge is moving through a mixed folder without stalling. Text is the common kind that still sends people to another app.

[Rafael's design exercise](pre-1.0/text.md) traced how a new kind reaches scanning, decoding, metadata and Copy, and set the gate for #173. Read it first. This plan adds the order of work, text detection, encodings, highlighting and scene files. Where #173 says "memory-map or read in chunks", use chunks (see Phase 1).

## What JD decided

- The order: a solid plain text reader first, then highlighting, structured data and themes, then Markdown, then scene files.
- Very large files, terabytes included, must not crash Blaze.
- The default themes are his own jDracula (dark) and jAlucard (light), in [`assets/themes`](../../assets/themes/README.md).
- HTML shows as highlighted source, with a button that opens it in the default browser. Blaze doesn't render web pages.
- Blaze is for media and text. Word, WordPerfect, Pages and spreadsheets are out of scope.

Everything else below is a recommendation. Change it where the code or a measurement disagrees.

## When text files show

From JD, 1 January 2027. The idea is to separate files written for a person from files written for a program. Everything here is judged by file name alone, because listing a folder must not open its files.

- **Documents show by default:** `.txt`, `.md`, `.nfo`, `.diz` and the others listed below. Next and Previous stop on them among pictures too. A `how-we-got-here.txt` belongs with the trip's photos.
- **Code and data** (`.rs`, `.json`, `.xml`, `.yml` and the rest) show when the folder has more text files, documents included, than pictures, films, songs and PDFs together. So a code folder with a picture or two shows everything, and a photo folder skips its metadata.
- **Opening a code or data file that is being skipped** brings the folder's other text files along, as opening a song does when songs are hidden (`Shown::opened_at`).
- **Sidecars count as Other Files,** whatever their ending, and not towards the majority. A sidecar is a file named after a picture or film beside it, such as `IMG_1234.jpg.json` or `IMG_1234.txt`. Next never stops on one, but opening it shows it. Test this with a folder for training an image model: thousands of pairs like `0001.png` and `0001.txt`, where no `.txt` may show.
- **`quick_sort::companions_in` says what a sidecar is,** so that Browse, Move and Quick Sort can't disagree. It has the list of endings, knows both ways of naming, and decides which of two pictures with the same name gets one.
- **Each folder decides for itself.** With Include Subfolders on, a majority over the whole tree would be known only at the end, and files would appear or vanish late.
- **Slideshows leave all text out,** documents too, as they pass over songs today (JD, 1 January 2027).
- **Sidecars stay companions.** As long as Other Files is unchecked, a sidecar goes along when its photo is moved, copied or renamed, as now. `sees_all_files` then asks about that check. Check Quick Sort's message and its Undo as well.
- **Deleting a photo leaves its sidecars,** on purpose, as now. Without the photo, its `.txt` is an ordinary document and appears in the list. Nothing is deleted without being named, and what's left can be seen.
- Opening any text file opens it in Blaze, without the question about another app.

The folder's count follows what the folder shows by itself. The viewer's "3 / 41" follows its own list.

The majority rule was tried on the tracked files of 66 repositories on JD's Mac: of 1,689 folders holding code or data, it would skip those files in 34. The ten of those that were looked at hold mostly pictures or films, such as test fixtures. Leaving PNG and SVG out of the count lowers 34 to 13, but then one `.json` would show in a folder of 400 screenshots, so they count as pictures.

### The menu: a check and an eye for each kind

JD chose this on 1 January 2027, from a mockup. It's a job of its own, to be done before Blaze starts to list text. It replaces Viewable Files and All Files, and today's filter by type.

| | In the browser | In the viewer |
|---|---|---|
| Photos, Videos, Audio, Documents, Drawings, 3D Models, Archives | on | on |
| Code & Data | by the majority rule | by the majority rule |
| Other Files | off | never |

- **The check lists a kind in the browser. The eye lets the viewer stop on it.** The eye is the same setting as the check mark in View > Show (#290), so both use the same kinds and names.
- **Whatever the viewer stops on is in the browser.** Unchecking a kind closes its eye, and checking it again brings the eye back as it was. Opening the eye of an unchecked kind checks it.
- **Code & Data follows the majority rule until somebody touches it.** After that it does what it was told. The menu shows what happens in this folder.
- **The other kinds don't guess.** Off means off. The exception stays as it is for songs: a folder with nothing else shows them.
- **Other Files** are those Blaze can't show, and sidecars. They have no eye.
- **All Files** at the top checks every kind. Another click brings back the checks from before. It leaves the eyes alone.
- **Option-click (Alt elsewhere) lists only that kind for now,** and again goes back. The button then says "View 41 Files" and loads exactly those, as the filter does today.
- Only the kinds that the folder has are listed, with their numbers, as today. Both settings are remembered.
- **Documents** holds PDFs and labels today and gets text as well. **Code & Data** is a new type in `Media`.
- No native menu has two actions in a row, so this is a popover on each system. **It has to work with the keyboard and with screen readers as a menu does:** arrows, Space, Escape, typing to choose, and a name and state for each check and each eye.
- The eye also marks the photo that's open in the viewer. JD is fine with both, as each means "in the viewer".

### Which names are documents

By extension, whatever the case:

- **Documents:** `txt`, `text`, `md`, `markdown`, `mdown`, `mkd`, `rst`, `adoc`, `asciidoc`, `org`, `nfo`, `diz`, `asc`, `1st` and `me` (`README.1ST`, `READ.ME`).
- **Data:** `log`, `csv`, `tsv`, `ini`, `cfg` and `conf`. So are `srt`, `vtt`, `ass` and `lrc`, unless they have the name of a film or song beside them, which makes them sidecars.
- **Code:** `tex`, with the programming languages.
- **Neither:** `rtf` needs a reader of its own (see "Later: RTF"). `ans`, `ice` and `xb` become pictures in Phase 7 and show as pictures do.

Without an extension, whatever the case:

- **Documents:** `README`, `LICENSE`, `LICENCE`, `COPYING`, `NOTICE`, `CHANGELOG`, `CHANGES`, `NEWS`, `HISTORY`, `AUTHORS`, `CONTRIBUTORS`, `CREDITS`, `INSTALL`, `TODO` and `FAQ`, also with a suffix after a dash or an underscore (`README-de`, `LICENSE-MIT`).
- **Code:** `Makefile`, `GNUmakefile`, `Dockerfile`, `Containerfile`, `Gemfile`, `Rakefile`, `Vagrantfile`, `Jenkinsfile`, `Justfile`, `Procfile`, `BUILD`, `WORKSPACE`, and dot files such as `.gitignore` and `.editorconfig`.
- **Anything else** is unknown and shows only in All Files. Opening it looks inside, and it may turn out to be text.

## Rules for every phase

- **Read-only.** Select, copy and find. No editing or saving.
- **Nothing in a file runs or loads.** No scripts, includes or remote images.
- **Nothing on disk.** Line indexes, positions and search results stay in memory.
- **Every read has a limit,** and runs on a cancellable worker.
- **Space stays "next item",** as everywhere in Blaze. Arrows, Page Up and Page Down scroll the text.
- **A new item kind opts out of byte reads.** See the warning in `crates/blaze-app-core/CLAUDE.md`. Never add text to the image extension list.

## Phase 1: bounded reading

**Build the test source first.** It counts every read and fails on any whole-item call (`bytes`, `shared_bytes`, or the default `bytes_prefix`, which reads everything and then truncates).

- Add an explicit way to read part of an item, which says what the item can do: seek, already in memory, forward only, or unavailable. Start with loose files. A compressed ZIP entry only reads forward, so jumping far into one costs everything before it. An unknown length is a case of its own.
- **Keep what has been read apart from a single look's budget and deadline.** A reader whose deadline covers the whole session stops scrolling after a while. Charge what is really read and unpacked.
- `crates/blaze-app-core/src/metered.rs` has budgets, deadlines and cancellation, and its `ReadAt` is worth reusing underneath. It can't interrupt a file system call that hangs. So count blocked jobs, never wait for them on leaving a file or quitting, and keep room for what's on screen.
- **Don't memory-map user files.** If one is truncated or its drive disappears, touching the mapping can end the process, and Rust can't catch that.
- Use 64-bit offsets. Navigate by byte position, so a jump to 70% is immediate. Find the nearest line start within a limit.
- Count lines in the background and keep sparse checkpoints with a fixed memory ceiling: space them further apart as the file grows. Until the count arrives, line numbers are unknown, not guessed. Stop counting when the drive is slow or busy.
- **Cut long lines into rows at fixed places.** A row is a piece of storage with a mark that it continues. It isn't a line of the file, nor a wrapped line on screen. Where an encoding can't be entered in the middle, such as Shift-JIS, rows need checkpoints or reading from a known start.
- Carry the file's revision with each result and discard results from an older one. Growing, shortened and replaced files each need their own answer: a log that grows keeps its place, a shortened one loses the rows past its end, and a replaced one starts anew. Look at the old end again when a file grows, as a character or CRLF may have been cut there.

**Done when** the counting source passes at 2 KiB, 2 GiB, one huge line and a slow drive, a sparse multi-terabyte file opens and jumps to its end, and truncating a file while it's open doesn't crash Blaze.

### What Blaze does with a text item

Settle this in Phase 1 or right after it, because Blaze treats anything it doesn't recognize as an image today.

- **An item can be undecided** before anybody has looked inside. That's a state of its own, and neither text nor image.
- **Text has its own states:** loading, readable, unavailable and failed. It also needs its own "it's on screen". Blaze judges that by a picture's pixels, so text could leave it waiting, or leave the last photo showing underneath.
- **Moving past quickly** shows a cheap card at once.

| Part of Blaze | With a text file |
|---|---|
| Details | Size, encoding, line endings, and the line count once it's known |
| Thumbnails and Browse | An icon by type, without reading the file |
| Slideshow | Skips it, also when there's nothing else |
| Prefetch and sharpening | Leave it out |
| Export, OCR, Describe | Off, and nothing is sent by itself, also while their panels are open |
| Quick Look | Keeps its own preview with its own limit |
| File commands | Act on the file. Selecting text never starts one |

## Phase 2: is it text, and in which encoding?

Look at the first 8 KB, not the extension:

1. A byte order mark for UTF-8 or UTF-16: probably text. Look past it for the formats below first.
2. A format Blaze already knows: use that. PDF and SVG also start like text, so this comes before the general tests.
3. NUL bytes: binary, unless they alternate as in UTF-16 without a mark.
4. Valid UTF-8, allowing for a character cut off at the end of the sample: text.
5. Few control characters: probably text in an older encoding. Guess which one, and count ESC and the DOS picture characters as acceptable.
6. Anything else: the card for an unsupported file.

- **Show the guess and let people change it.** The bytes may fit several encodings. At least UTF-8, UTF-16, Windows-1252, Mac Roman, CP437 and Shift-JIS.
- **An invalid byte late in the file** shows a replacement mark. It must not blank the page or change the encoding of what's already on screen.
- **When name and contents disagree, believe the contents.** `.ts` and `.mts` are each TypeScript or video, and JD wants both to
  open. An MPEG transport stream has the byte 0x47 at the start of every packet, so check several packets in a row. Packets are 188 bytes, 192 (`.m2ts`, with 4 bytes in front) or 204, and a recording may start partway through one.
  Blaze plays `.m2ts` and `.mts` already but doesn't list `.ts` as video yet. Adding it is a small video task of its own. Test it with a real recording.
- **Don't open files to list a folder.** The test is cheap but opening is not, above all over a network. Look when somebody lands on a file, and perhaps at the next one or two on a local drive.
- **Never start a cloud download to look.** `browse_counts.rs` already recognizes files that aren't on this computer, on Mac and Windows but not on Linux. When it isn't certain, don't read ahead.
- A short extension list is still useful for icons in listings. Unknown files stay unknown until somebody lands on them.

**Done when** every file in the corpus's `text/` folder is classified correctly, and walking past 10,000 unknown files opens none of them.

## Phase 3: the plain text reader

**Start with a thin slice on the Mac,** in UTF-8 only, before the other encodings. Jump through the sparse terabyte file, select backwards past what's loaded, copy, resize, and move through it with VoiceOver. If the text view loses the selection or its place, change the approach before building on it.

Don't write a text engine. The work is feeding a small window of a large file to one that exists.

- **Mac:** an AppKit text view given the visible range and a margin. That brings font fallback and shaping. Left alone, its Copy, Select All and accessibility know only the loaded window.
- **The selection belongs to the core,** as two places in the file. The hosts draw it. It survives scrolling, resizing and wrapping. Screen readers need the whole file too, across the edges of what's loaded.
- **Windows and Linux:** `cosmic-text` is in `blaze-hud` for shaped names and subtitles. Compare it with egui's own text on selection, right-to-left text, fallback fonts and accessibility before choosing.
- System monospace face, following the system's light or dark setting. Keep leading spaces. Scroll sideways by default, with a Wrap command. Line numbers optional.
- Make invisible and direction-changing characters visible. They can make code read differently from what it does.
- **Copy gives the decoded text with the file's own line breaks.** It never includes the cuts in long lines, line numbers or the signs for invisible characters. This replaces "exact bytes" in #173, which a clipboard can't hold for old encodings. Set a limit, say so when it's reached, and never cut silently.
- Find searches in chunks, across their edges, and says how much it has covered. What somebody searches for stays off the Mac's shared find pasteboard.
- **HTML goes to the browser only when somebody asks,** and never from inside an archive.
- The scroll bar goes by position in the file, not by line.
- Colour codes in an ordinary log are not scene art. Hide or apply them, but don't treat the file as ANSI art.

**Done when** the gate in [Rafael's document](pre-1.0/text.md) passes on Mac, Windows and Linux: first screen, scroll p95 and p99, cancellation, peak memory and the next photo's latency.

### Then: a picture's text beside it

**Built on the Mac, 1 January 2027.** `caption.rs` finds and reads it, `app_core_impl/caption.rs` asks for it once somebody has stopped with the Text tab open, and `TextPanel::caption` has it for both shells. egui's section is still to do (Armin): the heading with the file's name and Copy, the words, then "In the picture" above what's there today.

JD's idea, 1 January 2027. In a folder for training an image model, each `0001.png` has its caption in `0001.txt`. Next skips the caption, but whoever goes through such a folder wants to read it with its picture. So show a picture's `.txt` in a panel beside it, changing with each picture.

- `quick_sort::companions_in` finds it. Only `.txt` at first. `.xmp`, `.json` and the others are for programs.
- Read it only once the picture is up, within a small limit, so it never slows down Next.
- Look at the panel for transcripts first, as it may be able to hold this too.
- It's read-only, like the rest of the text work.

### What Windows makes hard

From Ember, 1 January 2027, hardest first.

- **Shaping decides for `cosmic-text`.** egui doesn't shape: no ligatures, Hebrew and Arabic from left to right, no complex scripts. So the caret, the selection and where the mouse points are drawn and worked out by us over its layouts, with a cache of laid-out rows.
- **Narrator reads only what's loaded** through AccessKit. The whole file would need a text provider of our own beside it. Start with the loaded rows and an announcement when they change, and say so.
- **There's no system monospace.** Cascadia Mono where it's installed, or else Consolas. DirectWrite says which fonts have letters of equal width.
- **The menu with a check and an eye** is a small window of its own beside its button. It closes on Esc, on a click outside and when it's no longer active, and that click isn't passed on, as with Windows' menus. For Narrator, each kind is a row with two checkboxes, up and down between rows, left and right between the two.
- **Alt-click** may wake the menu bar. Try it early; Ctrl-click is the way out.
- **Ctrl with + and -** already zooms photos, and + has its own key on German and French keyboards. In a text it's the size.
- **A large copy** can be handed over only when somebody pastes it (`WM_RENDERFORMAT`).

## Phase 4: highlighting and two themes

- Try `syntect` first. It's pure Rust with a regex backend to choose, reads Sublime grammars and `.tmTheme` files, and can pick a language from the extension or the first line. Measure binary size, cold start and worst time per chunk against tree-sitter and the OpenSCAD tokenizer from Quick Look.
- Check the licence of every bundled grammar and theme.
- Plain text appears first and colour follows. Never hold the page for it.
- Syntect needs the state from the lines above. Keep checkpoints of both its parse and highlight states, with a memory ceiling. Never start in the middle as if it were the beginning. Show plain text after a jump if the state isn't cheap to get. Turn highlighting off above a size and line-length limit.
- **One light and one dark theme, no picker:** [`jDracula.tmTheme` and `jAlucard.tmTheme`](../../assets/themes/README.md). Both load in `syntect` 5 and colour a short Rust sample as intended. Other languages haven't been tried. Compare a few with Sublime, as its grammars may be newer than `syntect`'s. Dracula's MIT notice ships with them.
- Offer **View Source** for formats Blaze draws: `.scad`, SVG.

## Phase 5: JSON and structured data

- Formatted view for JSON, with a key back to the exact source. Source is the default.
- It needs the whole file, so set a size limit and say when a file is over it. Limit nesting and the size of the output as well.
- Keep key order, duplicate keys and numbers as written. Large integers must not pass through a float. If the file is invalid, show the source and where it breaks.
- Start with JSON. Add JSON Lines, XML or others when wanted.

## Phase 6: Markdown

Highlighted source until this phase, then a rendered view with a key back to source. Raw HTML shows as text. Remote images show as a placeholder and are never fetched. Local images follow `ItemSource::beside` (ADR-025).

## Later: RTF

Low priority (JD, 1 January 2027): he has hardly ever used it, but it would be handy to have something nice to open one with. TextEdit saves RTF by default, and Windows 11 no longer comes with WordPad. Word documents stay out of scope.

- It comes after Markdown, because both need the same formatted page.
- Text, bold, italics, sizes, colours, alignment, simple lists and ordinary pictures. Tables only roughly.
- **Never open embedded objects.** Show a placeholder. They're a known way to carry malware.
- macOS can read RTF by itself. For the others, look at the `rtf-parser` crate or a small reader of our own. Neither has been tried.
- An RTF is a document, so it then joins that list.

## Phase 7: scene files

`.nfo`, `.diz`, `.ans`, `.asc`, `.ice`, `.xb` and `.bin`. The aim is for these to look gorgeous, next to tracker modules and CD+G.

Art is a grid of cells drawn into a picture, which Blaze then treats as an image. It needs Phase 1's limits but not the text reader, so it can be built beside the rest. A `.nfo` is both: it should keep selectable text and use the DOS font.

### Drawing it right

Sources: the [16colo.rs FAQ](https://16colo.rs/faq/), its [page on SAUCE flags](https://16colo.rs/ansiflags.php), and measurements of its renders.

- **Play the codes into a grid.** ANSI files move the cursor around, so reading line by line isn't enough. 80 columns unless the file says otherwise. Width and height come from the file, so check them before allocating.
- **Two looks, one toggle.** DOS: cells 9 pixels wide, stretched 35% taller (720x400 shown as 720x540). Modern: cells 8 pixels wide, square pixels. Spacing and aspect are independent in the file's flags: 8-pixel cells on a DOS screen are stretched 20% (640x400 shown as 640x480). 16colo.rs stretches some 8-pixel files by 35% all the same, such as `ACID-50.XB`, so don't take its render as the rule there. Amiga fonts have shapes of their own.
- **The ninth column** repeats the eighth for characters 0xC0 to 0xDF, which covers most lines and the solid blocks. Everywhere else it's blank. So shaded blocks (0xB0 to 0xB2) have thin gaps in DOS mode, and that's correct.
- **SAUCE** is a 128-byte record at the end of many files with title, artist, group, width, font and flags. Show it in Details. In the flags byte (offset 105), bit 0 is iCE colours, bits 1 and 2 are spacing (1 = 8 px, 2 = 9 px), and bits 3 and 4 are aspect (1 = DOS, 2 = square). 0 means not given and 3 is invalid. Check the comment block, and keep the record out of the picture. It may be missing or wrong.
- **Choosing a look:** follow the flags. Without them, 16colo.rs uses DOS for artwork until 2000 and modern after that, with exceptions of its own.
- **iCE colours** turn the blink bit into bright backgrounds. Without them, blinking is real. Follow the system's reduced motion setting.
- **Scaling:** exact multiples stay sharp. The 35% stretch isn't one, so enlarge by a whole number first and then smooth down to the final size.
- **24-bit colour:** PabloDraw's `ESC[...t` sequence. One corpus file uses it 2,416 times.
- **XBIN** may carry its own font and palette. It has its own size, its own flag for blinking and an optional set of 512 characters.
- **BinaryText** (`.bin`) has no header. With SAUCE, its width is twice the file type byte. Without, it's a guess.
- **Big pieces need tiles.** `iks-oowop.XB` is 20,000 by 4,848 pixels, about 370 MiB as RGBA.

### Fonts

Fonts are small bitmap tables, 4 KB each (2 KB for 8x8), copied cell by cell. No font engine. Start with VGA 8x16, then VGA 8x8, then the Amiga set: Topaz 1 and 2 and MicroKnight, each with its "+" version, mOsOul and P0T-NOoDLE. About 40 KB in all.

`libansilove` has them as C arrays and 16colo.rs is built with ansilove. Its code is BSD 2-clause. **Before bundling, trace where each font came from,** the Amiga ones above all, since that licence may not settle it. VileR's Oldschool PC Font Pack is CC BY-SA 4.0, so adaptations must be shared on compatible terms.

### After the basics

- Play animations at modem speed: 2400, 14.4k and 28.8k.
- VT100 animations are a different terminal from DOS ANSI. Treat them as a separate, optional step.
- Show a ZIP's `FILE_ID.DIZ` as its card. Going past an archive must still never decompress anything, so read it only once the deck is still, with a small limit.

## Test corpus

On Buzz, in `../blaze-text-corpus` beside the repository. 87 files. `manifest.csv` says what each one tests, and `README.md` has the details.

| Folder | For |
|---|---|
| `text/` | Phases 2 to 6: encodings, edge cases, code, Markdown |
| `huge/` | Phase 1. `make-huge.py` writes it, and `--log-gib 2` adds a 2 GiB log |
| `ansi/`, `xbin-and-bin/`, `nfo/`, `diz/`, `ascii/`, `vt100-animation/`, `zip-cards/` | Phase 7 |
| `reference-renders/` | 15 pictures from 16colo.rs to compare with. Five use the DOS shape and ten are square |

**Never commit the scene files or the reference renders.** This repository is public and they belong to their authors. Don't use them in screenshots without the artist's permission. Everything in `text/` was written for this and may be copied into test fixtures. For scene files, make small synthetic ones for CI, covering each rule above.

Fuzz the encoding test, the ANSI player, SAUCE and XBIN. All of them read untrusted files.

## Open questions for JD

1. Where does **View Source** live for `.scad` and SVG?

## How the text view looks

JD said yes to a mock-up on 1 January 2027.

- **JSON has its colours at any size** (JD and Giz, 2027-01-01): a line is painted by itself (`Painter::paint_by_line`), after brackets that fit it. Other languages stop at 4 MB, as a comment can begin anywhere.
- **Documents** wrap at about 84 characters, also in a wide window, and begin at the left edge, as in an editor (JD, 2027-01-01: they were in the middle before). Only a Markdown page and the 80 columns of a DOS text are in the middle. Documents are a point larger than code. **Code, data and logs** start at the left and don't wrap. The margin for line numbers grows with them.
- **Line numbers** are on, except for documents of fewer than 100 lines (JD). That's decided once, with the first look at the file, so that they don't come and go: a document whose first 256 KB hold fewer than 100 lines has none.
- **Settings get a tab of their own, Text:** the font (the system's monospace, or any installed one with letters of equal width), its size, line numbers and wrapping, both as Automatic, Always and Never. Command or Ctrl with + and - changes the size while reading.
- **More themes later** (JD: "eventually"). One light and one dark one come first. They're read from `.tmTheme` files from the beginning, so that another one is only another file.
- **Ligatures** have a switch in that tab, on at first (JD). Fonts are only offered if they're installed: JD's own MonoLisa is a commercial one.
- **No font comes with Blaze** (JD, 1 January 2027). It uses the system's monospace, and screenshots needn't match between systems. On Linux, take the desktop's own setting first (`monospace-font-name` in GNOME) and then what fontconfig gives for `monospace`, as the two can differ. If there is neither, say so instead of showing an empty page.
- **Nerd Fonts** are no exception. Their icons use private characters that are common in terminals and rare in files: one of 14,219 text files in JD's repositories has any, and those aren't icons. Whoever has such a font can choose it. A private character without a glyph gets a visible sign, as invisible characters do.
- Encoding, line endings and the number of lines are in Details, not on the page.

## Handoff

1 January 2027, Rach: the plan and the corpus. The corpus files match their checksums on Buzz. None has been opened in Blaze.

1 January 2027, Rowan: Phase 1, on the branch `text-support`. The order is loose files first, then the thin slice on the Mac, then the other encodings. Scene art can be built beside them.

**State at 1 January 2027, Rowan, later the same day.** On `next`. Text is on by itself on all three systems, and `BLAZE_TEXT=0` switches it off. That switch can go once a release with it has been out for a while. Tests always run with text on. `docs/where-code-goes.md` says where everything is.

Done in the core, for every system:

- **Reading** (phases 1 to 3): a file of any size, 18 encodings and the guess among them, wrapping, selecting, copying, line numbers, a place for each file. A file in an archive, too. The first screen of a 250 MB log takes 6 ms on a Mac Studio and a jump 0.3 ms.
- **Finding** (`find.rs`): in the file's own encoding and without regard to capitals, the nearest place first, and the field says how much has been looked through.
- **Colours** (phase 4): `syntect` with the grammars of `bat`, jDracula and jAlucard. Files up to 4 MB.
- **What shows in a folder** (`beside.rs`), and the same in an archive. Subtitles in any language belong to their film, and without one they don't make a folder one of text. A disc's own XML stays out.
- **The check and the eye** (`kinds.rs`), Option-click, and a folder that says when its files aren't listed.
- **Files whose names say nothing** (`proven.rs`): `.ts` and `.mts` are a recording or TypeScript by what's in them, and a file without an ending opens here when it's a text. Only a file that somebody opens is looked into, and nothing is downloaded for it.
- **JSON** (phase 5) with a line for each value, and its source first. **Markdown** (phase 6) as a page first. Option-Command-U or Ctrl+U goes between the two (`Action::ShowSource`), as browsers show a page's source.
- **DOS files** look as they did: VGA's font is made into a TrueType font in memory (`blaze-ansi/src/outline.rs`).

Done on the Mac: the text view, its Text tab, the field for finding, View > Text and the menu of a right-click, Browse's menu of kinds, and Markdown's page. All of that is there on Windows and Linux as well.

Still to do:

- **On Linux:** somebody who listens with Orca, and a real desktop that says it wants less motion. The code for that has only talked to a made-up one. **On Windows and Linux,** in the real window: touch, an input method, AltGr, full screen, and Browse beside a text. Opening a Markdown page of 1.7 MB holds the window's thread for 66 ms, once.
- **VoiceOver** reads the lines on the screen, and not past them.
- **An `.nfo` with colour codes inside an archive** stays text. What a look into a file has said is kept by its place on a drive, and an entry has none.
- **A picture's text beside it.** It needs a mock-up first.
- **View Source** for `.svg` and `.scad`. Where it goes is JD's to say.
- **Codex's review of the code** (same day) had 25 findings, all of them real. They're fixed, each with a test where one could show it. A second review of the fixes and of what's new had 29. They're fixed as well, but for two that no real file is known to run into: in Shift-JIS and EUC without any sign of one byte for 256 KB, a long line can be cut within a letter, and a picture's folder can be exchanged for a link in the moment between the question and the reading.
- **The gate:** in an optimized build on a Mac Studio, a text that nobody has opened has its first lines in the core 0.38 ms after the key (p99 of 299), and a step of scrolling takes 0.03 ms (p99 of 20,000). Not measured: what the view adds to that, and the next photo's latency in a mixed folder.
- **Before a release:** whether Blaze offers itself for text files in Finder and Explorer.

**Windows and Linux, state at 1 January 2027, Armin.** Everything is in `crates/blaze-app`, and the two systems share all but what's named here.

- **The page** (`text_page.rs`, `text_page/`) is drawn into a texture of its own, below every other layer. `blaze-hud/src/text_lines.rs` has the fonts and places the letters with cosmic-text.
- **Markdown** (`text_page/markdown/`): `sheet.rs` makes the core's blocks into pieces, `lay.rs` places those near the screen, `roll.rs` scrolls with guessed heights for the others, `pictures.rs` reads the pictures of the page's own folder, and `paint.rs` draws.
- **The menu of kinds:** `kinds_menu.rs` has the rows and the keys. Windows draws it in `browse_native/kinds.rs`, a window of its own with real check boxes for Narrator, and egui in `browse_egui/kinds.rs`.
- **View > Text** and the menu of a right-click: `text_menu.rs`. Linux has a Text menu instead, as its menus have no flyouts.
- **Screen readers** (`text_page/access.rs`, `text_page/reading.rs`, `markdown/spoken.rs`): a text is a document in egui's AccessKit tree, with its lines, words and the place of each letter, and on a Markdown page its
  headings, links and the names of its pictures. It has what the core has loaded around the window, up to 120 lines or 16 KB each way. When a reader goes on past the window, the page scrolls and more is there. It's made anew at most
  every 150 ms, and only while a reader listens: 0.4 ms for 300 lines in a debug build. Narrator was tried with real keys and the sound off: line by line, reading on by itself past the window, K from link to link, and Find, where it
  says "2 of 11" and the word.
- **The switch between a file's sides** (`panels_ui/sides.rs`, `text_page/window.rs`): as on the Mac, in the strip above the lines (`text_over::HEAD`) that Find uses too. Over a picture it comes with the pointer and goes when that rests, but never from under it.
  Beside Find it moves to the left, and where there's no room for both it's gone until Find is closed. Find itself gives up its count first, when Browse and Details leave it less than 266 points. The choices are radio buttons for a screen reader,
  and so are those of the rename dialog now, as both are `blaze_ui::segmented`.
- **The DIZ on a ZIP's card** (`panels_ui/diz.rs`): the rule of `DoorCardView.rooms`, in whole pixels of the screen, so its letters keep even strokes at 150 % and 125 % as well. A screen reader gets its words without the blocks and lines around them.
- **Captions and the look of ANSI art:** the Text tab and Settings > Text have them, with the Mac's words.
- **Who a key belongs to** (`unseen.rs`): egui only knows where a click went once it has drawn, so a key right after a click or after Ctrl+F is given to the panels after they have been drawn, three times at most. Edit > Select All and Copy go to
  the field that somebody types in. A finger belongs to the file it went down on (`TextPage::has_fingers`).
- **Pictures of a page** are read when the page is opened. One that changes on the disk meanwhile stays as it was until the page is opened again. A reader's action on a page that has just been left does nothing, and for up to 150 ms it can
  still have that page's words.
- **What it can't do yet:** Narrator's H doesn't find headings. The reader gets them as headings in words ("heading level 2"), but AccessKit 0.16, which egui 0.29 needs, doesn't pass the level on to Windows. A table is read row by row,
  with no commands for tables. After Ctrl+End the reader is at the first line in the window, as Blaze has no caret of its own.
- **Less motion on Linux** (`blaze-fonts/src/portal.rs`, `motion_linux.rs`): the desktop's portal says `reduced-motion`, as KDE's does, or GNOME's older `enable-animations`, at the start and whenever it's changed.
- Tried in the ARM64 VM with real mouse and keys, light and dark: the page and its scroll bar, selecting, copying, Find, the Text tab, the menu of kinds, View > Text, Markdown's links and headings, and the picture of an `.nfo`. On Linux only the tests have run, and nobody has seen it there.

**Scene art, state at 1 January 2027, Fabio.** Phase 7, on by itself like the rest.

- `crates/blaze-ansi`: bytes in, cells out, and any part of the picture drawn at any size from the cells. ANSI with SAUCE, BinaryText, XBIN, and the files of Artworx (`.adf`), iCE Draw (`.idf`) and TundraDraw (`.tnd`). No I/O, no unsafe code, no dependencies, and every size is checked before anything is allocated. Four fuzz targets (`ansi_play`, `sauce`, `xbin`, `scene_editors`), run by hand so far, without a crash.
- `blaze-decode/src/scene.rs` gives Blaze the picture. `.ans`, `.ice`, `.xb`, `.idf` and `.tnd` are pictures by name. A `.bin` is one when it has a record, XBIN's magic or looks like a screen's memory, and is asked after the karaoke song and the disc image. An `.adf` is one when it begins as Artworx does, as an Amiga disk has that ending too. `.nfo`, `.diz` and `.asc` are text, and a picture only with colour codes or a record that says so.
- In the viewer: Details from the record, Copy Text from the cells, a sharp redraw when zoomed. A piece at least two windows tall starts as wide as the window, from its top: Up, Down, the wheel and the Page keys move through it, Left and Right change files, Fit shows the whole and Fit again the width. `BLAZE_LONG_ART=0` switches that off. Blinking text blinks while the whole piece is on screen, and stands still when zoomed or with Reduce Motion (Mac and Windows so far).
- P plays a piece at a modem's speed: 2,400, 14,400 (where it starts) or 28,800 baud, with Shift+, and Shift+. for a slower or faster one. Only pieces made of codes play. A long one plays on the rows the window holds and scrolls like a terminal. It never starts by itself, and anything that changes the view or the item ends it. `scene_play.rs` has the part without a clock and the worker.
- A ZIP's `FILE_ID.DIZ` is on its card on the Mac (the owner's yes, 2027-01-01, on the condition that it slows nothing down). The worker that looks into a ZIP for its card reads it too (at its top, 8 KB at most, unencrypted, one file unpacked, a ZIP of 10,000 files at most) and draws it in the DOS font into `Inside.diz`, a small picture and its words. It's between the card's head and the names, on black, at one point for each of the font's pixels, never scaled. The names and Open have the room they have without it (`DoorCardView.rooms`): the DIZ has what's left, loses rows from its end, and is left out under four rows or in a window narrower than it is. What the tests hold to: archives that go by with a key held have nothing read (`going_past_zips_reads_no_diz`), a look that's left reads none, and the DIZ comes with the names in one change, so nothing on the card moves twice. It costs a look 0.3 ms more for a pack of 40 files and 0.6 ms for 2,000, on a worker (`how_long_a_diz_takes`, a Mac's own disk). Its pixels cross to Swift once for each look: the card says a number for them every pump. `--pb-door-shot` has eight cases with a made-up one.
- Two findings of the review of the text branch, fixed: a piece no longer takes a film of its name for its own (`video::is_photo` is the one rule for the scan and the filing), and a file over 16 MB with one of the endings is refused by its size before it's read.
- An `.nfo`, `.diz` or `.asc` with colour codes, or a record that says it's art, opens as its picture, and Show Source leads to its text and back (`Form::Art` in `text_forms.rs`, the switch in `app_core_impl/scene_form.rs`). Only a file on a drive: an entry of an archive stays text. Seen in the test Mac (2027-01-01): the picture, its text, back again, and a plain `.nfo` staying text. Since then: the Mac has Show Source in View > Text and on a right-click while such a picture is up, and a text that may be a picture isn't drawn until a look has said (a quarter of a second at most), so its codes don't flash up as letters. Seen in the test Mac since: View > Text with Show Source alone over the picture and checked over the text. Not seen: the right-click (Rowan looks), and the letters not flashing, which a test stands for. A text that's turning into its picture counts as unseen until the picture is there, however long that takes. The winit shell has the key only. Also seen there: playing under Fill, and a zoom key ending the playing with the still back as it was. Fill shows a long piece's middle, as it does with any picture.
- Seven findings of its second review, fixed: in a deck of one piece, Next puts the still picture back. Playing works with Original, Fill and a turned piece, and the view from before comes back. Reading a piece for playing or blinking is one of a few readers' jobs with a token, so pieces left on a slow drive don't pile up. A paused or finished piece's worker sleeps. A look into a `.bin` or `.adf` is about one version of the file, and a read that couldn't tell is no answer. Archives pass over an entry that's too large for the scene ending it has. Limits that allow nothing give no picture.
- Fonts: VGA 8x16, 8x14 and 8x8 from the public-domain tables in the VGA BIOS of Bochs, with the source beside them in `crates/blaze-ansi/src/fonts/README.md`. With cells 9 pixels wide that's what a VGA showed. With cells 8 pixels wide, 42 glyphs of the 8x16 font are the ones of MS-DOS's code page font, from libansilove (the owner's decision, 2027-01-01): that's what ANSI art is drawn with today, and the text view's DOS font has them too, so M and W no longer touch the letter beside them. What a comparison of four tables showed is in the fonts' README: the 42 aren't "VGA's narrower letters", as an earlier note of mine had it, but where the code page font differs from the ROM's. Left out, as nobody states a licence: every Amiga font. A piece that names one is drawn with VGA and Details says so.
- Compared with the corpus's 15 reference renders, with nothing loaded from outside the repository: five match pixel for pixel, five stretched ones agree in every cell's colour, four Amiga ones in size and colours. One that the site drew with 9-pixel cells (`TCF - 16 - Colors.bin`) differs in 993 pixels, all in the 74 cells with one of the 42 glyphs: the site draws the code page font there too, and Blaze what a VGA showed. The corpus has no Artworx, iCE Draw or TundraDraw file: those are read as two other readers' sources read them, and have never met a file from the programs themselves.
- Measured on a Mac Studio: the corpus's 2,500-column piece fitted to 2,560 by 1,440 in 121 ms with 25 MB for the process. In the macOS 27 test Mac a long piece is sharp 35 to 45 ms after it lands.
- Seen in the macOS 27 test Mac with pieces of my own: landing, Page Down and Up, Fit both ways, blinking, Details, a `.bin`, and playing (the hint, both messages, pause, a faster modem, the scrolling, the end, once more, and Esc). Not tried there: the wheel, and the message Fit shows.

**Preview and Source, 1 January 2027, Rowan (the owner's idea and yes).** `.svg` and `.scad` have a source now as well. Which of the two the viewer shows is one choice for all drawings (`text_file/drawing.rs`), kept in memory. Only `video::item_kind` knows about it: `video::file_kind` is what the file is, and the file browser, the filters and the small pictures go by that. The Mac's switch is `SourceSwitch.swift`: words with a picture sign and a code sign, over a picture only while the pointer is near the top and until it rests for 2.5 seconds, over a text in the strip that Find uses too. `AppCore::text_sides()` says which sides the file on the screen has and which one shows, and `show_side()` takes the choice. That's all that a host needs. egui's is in `panels_ui/sides.rs`.

**Formatted, 1 January 2027, Rowan (the owner's idea and yes).** JSON, XML, SVG and CSS that somebody has squeezed open formatted by themselves (`text_file/pretty.rs`; `is_squeezed` looks at the first 64 KB and counts only what's outside quotes). Everything else opens as it was written. The side is called Formatted, and a squeezed SVG has three: Preview, Formatted, Source. JavaScript and HTML come later: how much a formatter for them adds to the download has to be measured first (#308).

**From the owner's first try on the laptop, 1 January 2027.** A text lies on the colour that's around photos, and not on the theme's (`theme::lies_on`, told by `refresh_theme`). If one of the theme's colours has less than 3.5 to 1 there, the theme's own background is used. jAlucard's few colours that are too pale for Blaze's light background are darkened when it's loaded, and its file stays as the owner made it. With more themes later, "Match photos" or the theme's own can be chosen with the theme. Over a link the pointer is a hand, and over words an I-beam: the canvas underneath took both away. The switch for ligatures turns off `liga`, `clig` and `calt` in the font itself, so it works for every font, in Settings' sample and in a page's code. Details has no Text and Describe tabs for a text. Whoever stops at a file in the browser's list whose name says nothing has it looked into after 0.12 seconds, and sees it if it's a text (`look_into_where_they_stay`). With a trackpad the scroll bar of a text couldn't be seen, because only a scroll view shows a scroller's knob there: `TextBar` draws its own. With All Files on, Space and Backspace in Browse's list stop at a file whose name says nothing if it's a text, and go past what Blaze can't show (`browse_ahead.rs`: a worker looks at the unknown ones after the row where somebody stays, 32 at most). The arrows and a click stop at every row. At its ends a text springs under two fingers as a page does (`TextSpring`, and `text_scroll_and_rest` says how far somebody has scrolled past a file's real end). A blinking piece only blinks at its fit, as its halves have that size. Later: pictures from the web with a button (#449), and a summary on D (#450).

**What the third review changed (Codex, 1 January 2027).** What the viewer lists as a file of its own never goes along with its photo (`quick_sort::Along`, for every command). A photo's `.xmp` stays the photo's, also when somebody has opened it once. What only a look knows follows a file to its new name, and is looked at anew when its folder is read (`proven::follow`, `look_again_in`). A name that says nothing is never read whole. Captions follow no links, and a look that nobody waits for stops. A drawing that nobody has seen can't be deleted after it has changed its side. No thumbnail starts OpenSCAD while sources show. `markdown::page` has limits (`Counts::too_many`), agreed with Armin for all three systems.

**What a second look at those repairs changed (Codex and a reviewer of ours, 1 January 2027).** What goes along is decided once, when a command is given: Copy remembers it for Paste (`Browse::copied_along`), the rename window takes it along to a folder's new name (`Along::follow`), and Undo gives files that went along their own places in the viewer again (`Batch::rows`). In a folder a photo and what belongs to it are one, whatever Browse lists elsewhere. Only files that somebody has picked one by one stand apart, and only texts. What small files could ask for is counted before it's made: `cells_to_come` runs before the Markdown parser, code's colours count as pieces, and CSS is written in one pass. At the limits the worst page, a table of 49,000 cells, takes the Mac a second to open.

Left as it is, with reasons: a slideshow's walk past 100,000 texts takes 58 ms, once between two slides. A text in the cloud is downloaded when somebody stops at it, as a photo is. An unknown kind in `viewer_skips` is lost when somebody changes that list. A caption whose name has other capitals than its photo isn't found on a drive that tells them apart. Line numbers are faint on purpose, as the theme's author made them.

Still to do: Windows and Linux both follow the system's wish for less motion, and nobody has asked a real Linux desktop yet. The speed of playing isn't kept between sittings, and VT100 animations are another terminal and not played. The plan's "two looks, one toggle" is a setting, `ansi_art_look` (Automatic, DOS screen, Square pixels; `as_file`, `dos` and `square` in settings.toml), and the core follows it: the decoder is told at the start and on every change, and the pieces, and only they, are drawn again. The Mac has its row in Settings > Text, in a section "ANSI Art" (the owner's yes, 2027-01-01, with "Automatic" for the first choice). Seen in the test Mac: the row, and that it shows what the settings file says. Not seen: choosing in it, which needs a click there; the core's and the bridge's tests stand for that. egui's row has been tried with real clicks on Windows: the piece behind it changes at once. Blinking against bright backgrounds stays as each file says: the engine can be told, and nothing tells it (Rowan, 2027-01-01). While the half without the text is up, or a piece plays, a change of the window's size finds a picture of its own on screen and stashes nothing (the renderer says so once). A `.bin` or an `.adf` inside an archive isn't listed. Nothing of this has run on Windows or Linux beyond the type check.

**What a third look changed (Codex, with Windows and Linux, 1 January 2027).** What goes along with a file goes by the rows that are on the screen (`AppCore::along`), for every command in Browse: a row that nobody has chosen stays, and everything else that belongs to a file goes along. With All Files on, 0.12.0 split photos from their `.xmp` or a Live Photo's film under a filter, in another folder and behind Tab (repaired in 0.12.1). Quick Sort of the photo on screen always takes along what belongs to it (`along_from_the_viewer`, JD, 2027-01-01). Undo gives places and checks back only to what really came back, and a second try still knows them. A film is filed before its data, and two photos with one caption are copied with it once. What went along leaves no old name in the viewer. Space's look ahead only adds stops to the viewer's own way, a held key is the viewer's, and it goes through 1,000 rows at most. A picked caption is passed over however somebody left it. On the Mac a spring ends with its text.

Left as it is, with the reason:
- **The clipboard has paths** (C). Whoever puts another folder in the old one's place between Copy and Paste gets what's there then, as in Finder and Explorer.
- **A passive open that's on its way** (N, the first part) is finished like a click on a photo, also when somebody selects something else meanwhile.
- **Text that's only in the cloud, and OpenSCAD for a neighbour** (K): as decided before.
- **A caption that's being looked at again** (V) can be copied as it's shown. Copy copies what somebody sees.
- **Work on the window's thread** (X, Z, AA, AB): measured before, at 58 ms and less but for the largest Markdown pages.
- **A text that Space has found** (AD, the second half) is counted among the other files until the folder is read again, which happens when it's opened.
- **AE, AF, AG** as before. Pictures of a page and captions on a network share on Windows are read like the photos beside them.
