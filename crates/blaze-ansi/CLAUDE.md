# blaze-ansi

Scene art (task #173, phase 7): ANSI, BinaryText and XBIN files, those of three drawing programs (Artworx,
iCE Draw, TundraDraw in `editors.rs`), and the `.nfo` and `.diz` texts, read into a grid of cells and drawn
into a picture. `blaze-decode`'s `scene.rs` makes Blaze's picture of it.

- **Pure.** No I/O, no unsafe code (`#![forbid(unsafe_code)]`), no dependencies. Keep it so: the fuzz targets
  build it alone.
- **Every file is hostile.** A size from a file is checked against `Limits` before anything is allocated for it,
  and `Canvas` counts the cells a file makes it fill or wipe. A new code that fills or erases goes through
  `Canvas`, never around it.
- **The player follows ANSI.SYS, not a terminal of today.** The line wraps at once, the picture has no bottom,
  clearing leaves what comes after. `ansi.rs` says where it differs and why. A test file's line of 80 characters
  needs no line break after it.
- **Drawing never makes the whole picture at its own size.** `Art::draw` makes any part at any size from the
  cells. A whole multiple must stay exact (`a_whole_multiple_stays_sharp`), and mixing is in linear light.
- **Fonts: trace before adding.** `src/fonts/README.md` lists where each table comes from and what's left out.
  A font without a source that says what may be done with it stays out.
- **Never commit a corpus file or a reference render.** Tests make their own files, one for each rule.
  `examples/draw.rs` and `examples/facts.rs` are for looking at real files beside the repository.
- **Fuzz:** `ansi_play`, `sauce`, `xbin` and `scene_editors` in `fuzz/`. `tests/hostile.rs` does the same
  without coverage.

## Checked against

The 15 reference renders of the test corpus (not in the repository), on 1 January 2027, with nothing loaded from
outside the repository: five pixel for pixel, five that are stretched for a DOS screen cell for cell, and four
with Amiga fonts in size only. One that the site drew with cells 9 pixels wide differs in 74 of its 30,080
cells, all of them letters: with 9-pixel cells the site draws the font of MS-DOS's code page, and Blaze what a
VGA showed. With 8-pixel cells Blaze draws the code page's letters too (see the fonts' README).

## Not built yet

Blinking in time (`Look::blink_off` draws the dark half), playing at modem speed (`Playback` plays a file a few
bytes at a time and ends in the same grid as `open`: nothing shows it yet), VT100 animations, and a ZIP's
`FILE_ID.DIZ` as its card. The Amiga fonts are traced and left out (see the fonts' README).

Artworx, iCE Draw and TundraDraw have no reference render in the corpus. They're read as libansilove and
Perl's Image::TextMode read them (an iCE Draw run is the word 1, then a count whose low byte counts), and one
picture written in all three and as BinaryText draws the same in each.
