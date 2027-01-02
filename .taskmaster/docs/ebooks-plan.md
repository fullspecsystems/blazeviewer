# Ebooks: EPUB, FB2, MOBI and AZW (#461)

Rach, 1 January 2027. Written against `66893f30`, for 0.13. The goal is JD's: a quick look at a book, in the style of our Markdown pages, and not a reading app.

Except for what's under "Decided", these are recommendations. Change them where the code or a measurement disagrees.

## Decided

- EPUB first, then FB2, then MOBI and AZW (JD). No KFX.
- Our own styling. No web engine, no scripts, and nothing is fetched.
- A locked book is named as locked and never unlocked.

## What real books look like

Counted in one private collection: 352 EPUBs and 216 Kindle files, mostly technical books and novels. It had no right-to-left books, FB2 or locked ones, so it says nothing about those.

| In an EPUB | Half have up to | 99% have up to | Most |
|---|---|---|---|
| File size | 12 MB | 217 MB | 457 MB |
| Largest chapter file | 71 KB | 590 KB | 755 KB |
| Paragraphs, list items and the like in one chapter file | 366 | 3,710 | 5,665 |
| Table cells in one chapter file | 17 | 1,698 | 2,418 |
| Chapter files in the reading order | 30 | 486 | 1,308 |
| Package file | 15 KB | 152 KB | 241 KB |

- **71 of the 352 have most of their italics only in the stylesheet,** and 87 their bold. Without any CSS, those books lose them.
- **76 have no `<h1>` to `<h6>` at all.**
- **25 have fixed pages.** In 23 of them, most pages are one picture. 21 have hardly any words.
- 10 have an `encryption.xml`, and in all ten it's only for fonts.
- 195 have tables, 6 have MathML, and 1 has audio or video.
- **The Kindle files:** 189 hold an old and a new version, 27 only the old one. None uses the HUFF/CDIC compression. The longest text is 8.4 MB.

## How it fits together

1. **A container** gives an entry by its name, up to a number of bytes. ZIP and folder for EPUB, one XML file for FB2, records for Palm.
2. **A book** has a title, author, language, cover, a list of parts in reading order, and contents that lead to a part and a place in it.
3. **One part** becomes blocks when somebody gets to it. EPUB and Kindle share one HTML reader, and FB2 has its own.
4. **The hosts draw the blocks** as they do for Markdown.

Opening a book reads its package file, its contents and one part, and never the whole file. FB2 and old MOBI are the exceptions, as each is one piece.

### From HTML to blocks

- **Use a tokenizer and no tree.** Keep our own stack of open elements, as a `Vec` with a limit, so deep nesting can't overflow anything.
- **Believe `/>` in XHTML,** also on `<title/>`, `<script/>`, `<a id="x"/>` and `<div/>`. By HTML's rules those would stay open and swallow the page. In MOBI 6 go by HTML's rules.
- **Skip** `head`, `script`, `style`, `template` and whatever is `hidden`. Show the words inside `object`, `iframe`, `audio` and `video`, which are there for readers like ours. Show a form's words, and no fields.
- Drop everything up to the end of a DOCTYPE, also one with entities of its own. Entities that a file makes up stay as written and are never filled in.
- White space counts as one space, except in `pre`. An inline element with a block in it, or the other way round, must not lose words.
- **A little CSS.** Only `tag`, `.class` and `tag.class`, and only italic, bold, struck, monospaced and `display: none`. From the book's own style files and `<style>`. Everything else is ignored: colours, sizes, margins and fonts.
- **Books without headings:** a short block that the contents lead to can become a heading. Not tried yet, so look at some first.

`Run` and `Block` need a few additions for books. Markdown can use the first as well:

- Raised and lowered text, for notes, H₂O and x².
- An anchor on any block, and not only on headings.
- A centred block. Without it a title page looks broken. If that takes long in the hosts, leave it for later.

**Ruby** shows in brackets after its word. **MathML** shows its `alttext` or its picture if there is one, and otherwise its characters. **Japanese from top to bottom** is drawn from left to right. **Hebrew and Arabic** go by each paragraph's own direction, so check that on all three systems.

**Notes:** a link to a note goes to its place, and Back returns. A small window for notes is for later.

## What has to be settled

### Fixed pages

- **If nearly every page is one picture with hardly any words, it's a comic.** Show its first page, and P goes into it as into a `.cbz`, in the book's order. Follow `page-progression-direction` if our comics can go from right to left, and otherwise leave it.
- Decide that from the first few pages and never by unpacking the book.
- **Other books with fixed pages** show as any book does: pictures and words one after the other. Details says "Fixed pages". Their words can come in a strange order, and that's acceptable for a quick look.

### The cover

The first that exists:

1. EPUB 3: the item with `cover-image`. EPUB 2: `<meta name="cover">`, which names an item's id. Some books put a file name there, so try that too.
2. The only picture on the first page, also as an SVG `<image>`.
3. MOBI: EXTH 201, counted from the first picture record. FB2: `coverpage`.
4. Otherwise our icon for a book, with the title on it if that's cheap.

Of the 352, 329 name their cover. It's the small picture in Browse and the Thumbnails panel, by the rules that hold for a PDF's: on a worker, only once it's visible, and never with a download. It goes through the picture limits that exist.

**EPUBs begin at their first part,** which usually is the cover. MOBI and FB2 often have none in the text, so put the cover in front.

### One chapter at a time

- A part is one file of the reading order, as the book has it. That isn't always a chapter: one file can hold many, and one chapter can be cut into several files.
- **Page Down at the end of a part goes on to the next,** and Page Up goes back to the end of the one before. No part is left out because the contents don't name it. Parts with `linear="no"` come in their place as well.
- Keep the part on screen and its neighbours. Drop the others.
- **Old MOBI is one long text.** Cut it at `<mbp:pagebreak>`, and a piece without any at a heading or a paragraph.
- **Contents** is a list with the book's own levels. Use `nav` first, then the NCX, then the parts by number. One of the 352 has neither.
- Find searches the part on screen at first, and says so. The whole book can come later.

### Next and Back

**A book is one file, so Next and Back leave it,** as with a text or a PDF's first page. Space stays "next item". Page Up and Down, the arrows, Home and End move in the book, and Home and End in the part on screen.

P opens the contents, and for a comic its pages. This is the one key that I'd show JD before it's built.

### Where a book belongs

- A book is a **document** in View > Show. Slideshows leave it out, as they do with texts.
- Endings: `epub`, `fb2`, `fb2.zip`, `fbz`, `mobi`, `azw`, `azw3`, and `prc` for what the inside says. `azw` can be MOBI 6 or KF8.
- **An `.epub` is never an archive,** and nor is `.fb2.zip`. Both are judged by name, as listing a folder opens no files.
- A folder called `x.epub` with `META-INF/container.xml` in it is a book. Apple Books keeps them that way. `markdown::is_inside` has the right rule for its files: no links that lead out, and the same drive.
- **Details:** title, author, language, format and version, number of parts, size, "Fixed pages".

### Limits

Count what comes out of the ZIP and never believe its header. All of these are far above what the 352 books have.

| What | Limit | Past it |
|---|---|---|
| `container.xml`, `encryption.xml` | 1 MiB | Damaged |
| Package file, NCX, `nav` | 8 MiB | Damaged, or no contents |
| Parts in the reading order | 10,000 | The first 10,000, with a note |
| Entries in the contents | 20,000 | The first 20,000 |
| Style files for one part | 2 MiB together | No more styles |
| One part, unpacked | 16 MiB | What fits, with a note |
| FB2 file, text of a MOBI | 64 MiB | A message |
| Open elements | 256 | Deeper ones count as their parent |
| `colspan` and `rowspan` | Not followed: one cell | |
| Blocks, runs, cells, pictures, quotes | As in `markdown.rs` | See below |

**A Markdown file past its limits shows its source, and a book has none to show.** So cut a part into several at a heading or a block, before it reaches those limits. Cut a paragraph longer than 64 KB at a space. A table that's too large becomes one line for each row.

Close a part's work when somebody goes on, as with texts. A damaged part shows a message in its place, and the rest of the book stays readable.

### Links and pictures

- **Paths are worked out inside the book and looked up in its list.** They never become a path on the disk. This matters most for books that are folders.
- A link leads to a place in the book, or to `https:`, `http:` and `mailto:` with a click. Everything else leads nowhere. `markdown::leads` also has `File`, and a book must not use it.
- Names: undo `%20` and the like once, drop what follows `#`, and look for the exact name first and then without regard to capitals.
- Kindle has its own links: `filepos=` is a place in the text, `kindle:pos:fid:…:off:…` is a fragment and a place in it, `recindex=` and `kindle:embed:…` are pictures by number. The last three numbers are in base 32, except `recindex`.
- Only pictures from the book itself, of the kinds in `is_picture`. A remote one is a placeholder.

### Locked, or something else

- **EPUB is locked** if `encryption.xml` names a chapter or the package file with a method that isn't one of the two for fonts: `http://www.idpf.org/2008/embedding` and `http://ns.adobe.com/pdf/enc#RC`. A `rights.xml` or `license.lcpl` alone proves nothing.
- **MOBI is locked** if the encryption number in its header (bytes 12 and 13 of record 0) isn't 0.
- **Two messages:** "This book is locked by the store it came from. Blaze can't open it." And for KFX, or a Palm program with a book's ending: "This isn't a kind of book that Blaze can read."

## Which crates

| For | Use | Why |
|---|---|---|
| ZIP | `zip` 9.8 | Already here |
| Package file, NCX, FB2 | `quick-xml` 0.42 | Already here. Never fill in a file's own entities |
| Encodings | `encoding_rs` | Already here. Byte order mark first, then what the file says, then UTF-8 |
| HTML | **`html5gum` 0.9 (MIT), new** | See below |
| EPUB, FB2 | Our own small reader | Limits and single parts matter more than features |
| MOBI and KF8 | Our own small reader | See below |

**`html5gum`** is a tokenizer without a tree. In a trial with public, private and broken books, it read a 13 MB chapter in 47 ms, 100,000 nested `div`s in 9 ms, and no ordinary chapter took more than 10 ms. It only takes UTF-8, so decode first. It leaves `]>` from a DOCTYPE with entities in the text.

**Looked at and left out:**

- `mobi` 0.8 (MIT, last release 2022) reads only the old format.
- `iepub` (MIT) writes books as well and brings `image`, `imageproc` and `css-inline`.
- `rbook` (Apache-2.0) is the best of them for EPUB, but reads no Kindle files. Our limits would have to go through it.
- `epub` and `boko` are GPL. So is KindleUnpack, the usual description of KF8 in code. **Don't copy from any of the three.**
- **`kindling-mobi` (MIT) builds Kindle books,** and its `palmdoc.rs`, `indx.rs` and `huffcdic.rs` may be used as a pattern, with its notice if code is taken. Too large to depend on.

**How much work KF8 is:** a trial reader in Python for both formats took about 100 lines (`kindle-look.py`, with the corpus). Of *Alice* from Project Gutenberg, it gives all 30,603 words of the EPUB in the same order, from the old and from the new format. It trusts its file, so it's an explanation and not a pattern for Blaze: every number in a record needs a check.

**When a file holds both versions, take the new one.** The old one turns many headings into `<font>`. HUFF/CDIC can wait, with a message, as no book in the collection uses it.

## Order of work

1. **The book and the HTML reader,** with tests on the made-up books. No window needed.
2. **EPUB on all three systems:** first part, going on, contents, pictures, links, messages. **Done when** every file in `made/` does what the manifest says, and no test reads or asks for anything outside a book.
3. **Covers, comics, and the little CSS.** Look at the italics again after this.
4. **FB2.** It can run beside step 3.
5. **MOBI 6 and KF8.** **Done when** the public books have the same words in the same order as their EPUB.
6. **Fuzzing** for the HTML reader, the Palm records and the KF8 tables, before the release and not after it.

If time gets short for 0.13, EPUB alone is worth releasing. Steps 4 and 5 don't change anything in it.

## Test corpus

On Buzz in `../blaze-text-corpus/books`, beside the repository.

| Folder | What | May be used |
|---|---|---|
| `made/` | 58 made-up books: 19 good, 3 locked, 36 broken. `manifest.csv` says what each tests and what should happen. `make-books.py` writes them | Freely. Copy the small ones into the fixtures |
| `public/` | 16 EPUB 3 samples, and two Project Gutenberg books in several formats. `SOURCES.csv` has the source and licence of each | For tests on this computer. Most are CC BY-SA, so leave them out of the repository |
| `private/`, `locked/` | JD's own | **Only there.** No title, author or picture in the repository, in tests, in tasks or in messages |

**Three to be careful with,** all in `made/broken/`: `bomb-chapter.epub` unpacks to 1.5 GiB, `bomb-package.epub` to 1 GiB, and `bomb-entities` to 20 GB. Run them only with a memory limit.

**Still missing:** a real KF8 with fixed pages, a real locked AZW3, a file with HUFF/CDIC, and an FB2 that a person has made. Ours come from a script and from pandoc.

## For JD

1. Does P open a book's contents, and a comic's pages?
2. Should Blaze remember the page after it quits? This plan assumes that it doesn't.

## Handoff

**2 January 2027, Rowan, at night.** The owner has read through their own books on the Mac and found them good. Since then, all on `next`:

- **A page that's only a picture is a photo** (`NO_PICTURES` in `engine.rs`, and `BookWays.swift` and `book_bar.rs` for the arrows below it). "By the page, not by the book": in one book, some pages are and others aren't.
- **P goes into a comic** as into a `.cbz`. In every other book it shows the contents (`app_core_impl/book_contents.rs`, `BookContentsPanel.swift`, `panels_ui/contents.rs`), as the third tab of the left panel. The mock-up's arrow keys within that list were left out: the arrows belong to the book.
- **The line's pieces are links**, and pictures stand in the middle with their captions.
- **Attacked on purpose** (`book/attack_tests.rs`, `old_formats_attack_tests.rs`, all `#[ignore]`): `cargo test --release -p blaze-app-core --lib -- attack_ --ignored --nocapture --test-threads=1`. What they found in books, RTF and StuffIt is repaired. Run them again after every change to a reader.


**1 January 2027, Rowan, in the evening.** Steps 1, 2, 4, 5 and the covers of step 3 are built, on the branch `text-support`.

- **`crates/blaze-app-core/src/book/`** reads the books: `epub.rs`, `fb2.rs` and `kindle.rs`, each behind `Volume`. All of them give HTML to `html.rs`, which makes the blocks that Markdown's page has. `shelf.rs` opens a book by what's in it, on a worker, and keeps it open. `cover.rs` makes the small picture.
- **`app_core_impl/book.rs`** is the book on the screen. It's a text file to the rest of Blaze, with a chapter as its page and the chapter's words as its text. So Find, Copy, D and a screen reader work without knowing about books.
- **The hosts** ask for four things more than with Markdown: where a page begins (`page_begins`), to go on past its end (`book_turn`), a picture's bytes (`book_picture`), and a link to a block (`Leads::Block`).
- **Headings from the contents** (`headings.rs`) for a chapter that has none of its own: a short paragraph that the contents lead to, with the same words. Old MOBI files go from 0 to exactly the number of lines in their contents.
- **A line at the end of each page** has "‹ Back", "Part 2 of 12" and "Next ›", for whoever reads with a mouse. That wasn't in the plan.

**Checked:** every made-up book does what the manifest says. *Alice* as MOBI 6 and KF8 has the words of its EPUB in the same order. The owner's own books were only counted: no part unread, no dead link within a part, no picture missing, 1 to 41 ms to open. `BOOKS=folder` with `count_the_books_of_a_folder` does that again.

**Still to do:**

- **An `.epub` that is a folder.** A ZIP with an `.fb2` in it (`.fb2.zip`) is an archive, and the book opens in there.
- **HUFF/CDIC** has no sample, so those say that Blaze doesn't know how they're packed.
- **Fuzzing** is there: `scripts/fuzz.sh book_open 600 FOLDER` and `text_page` for RTF, without cargo-fuzz. Run both again before the release.
- **Windows and Linux** in the real window. So far only the tests have seen a book there.
