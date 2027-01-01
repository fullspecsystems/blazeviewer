# Where the fonts come from

Every font here is a table of bitmaps that someone else drew. Before one goes into this folder, trace
it to a source that says what may be done with it, and write that down here. If nothing says so,
leave the font out.

## VGA 8x16, 8x14 and 8x8 (`vga_8x16.rs`, `vga_8x14.rs`, `vga_8x8.rs`)

IBM drew them for the VGA's ROM in 1987. The tables here are `vgafont16`, `vgafont14` and `vgafont8` from
the VGA BIOS that Bochs, QEMU and SeaBIOS share. The 8x16 table is the font as a VGA shows it in its text
mode, where cells are 9 pixels wide: eighteen of its letters fill all 8 columns. The file begins:

> These fonts come from ftp://ftp.simtel.net/pub/simtelnet/msdos/screen/fntcol16.zip
> The package is (c) by Joseph Gil
> The individual fonts are public domain

| | |
|---|---|
| Taken from | `vgafonts.h` of <https://github.com/qemu/vgabios>, last changed in `4b4e3d35` (2002), fetched 1 January 2027 |
| The same tables | `vgasrc/vgafonts.c` of <https://github.com/coreboot/seabios>, last changed in `2f2ec113` (2016) |
| SHA-256 of the 4,096 bytes of 8x16 | `c7dd5990fa5401649cf69e9bbb4c8a51f86865939b9318281a27de7f314eda3a` |
| SHA-256 of the 3,584 bytes of 8x14 | `657ca6588b6bf729f0ed71a3d3c781a465bd30cdfb11eb5fc7e27594c0717ea1` |
| SHA-256 of the 2,048 bytes of 8x8 | `75c79a7e7fa423dda67ec6d6d76cec86b63f85677726368750c75b0920ddf319` |

`font.rs` has a test that the tables still are these.

## The 42 glyphs for cells 8 pixels wide (`dos_8x16_letters.rs`)

With cells 9 pixels wide, Blaze draws the table above, which is what a VGA showed. With cells 8 pixels wide,
its wide letters (0, M, T, V, W, X, Y, Z, m, v, w, x and some signs) touch the letter beside them. ANSI art
with 8-pixel cells is drawn today in a font whose letters are a column narrower: ansilove draws with it, and
16colo.rs with ansilove, so that's what its artists see. With 8-pixel cells Blaze draws these 42 glyphs from
that font, and everything else from the table above. The text view's DOS font has 8-pixel cells, so it has
them as well. Lines, blocks and shades are the same in both. (The owner's decision, 1 January 2027: somebody
from the scene should see nothing wrong.)

| | |
|---|---|
| Taken from | `src/fonts/font_pc_80x25.h` of <https://github.com/ansilove/libansilove>, last changed in `7813b289` (2018), fetched 1 January 2027 |
| The same table | `lib/fonts/font_8x16.c` of <https://github.com/torvalds/linux>, last changed in `db65872b` (2026) |
| Compared with | `share/vt/fonts/vgarom-8x16.hex` of <https://github.com/freebsd/freebsd-src>, added in `1c015593` (2014), last changed in `d0b2dbfa` (2023) |
| SHA-256 of the 714 bytes here | `61206297a21464110a54b26402f43628e3ed3e6fb0c799d8c9dce35e64dd4941` |
| SHA-256 of the whole table they make, 4,096 bytes | `ff3640ffffdd774ec56ee7ecacf7bce8324a67071155ade07f4c6380fa879025` |

What a comparison of the four tables, glyph by glyph, showed on 1 January 2027:

- **libansilove's table is Linux's, byte for byte, in all 256 glyphs.** Linux's file says "Font file generated
  by cpi2fnt", and `.CPI` is the format of DOS's code page files. By that it's the 8x16 font of MS-DOS's code
  page 437, which DOS loads in place of the ROM's, and not a copy of the VGA's ROM. No code page file was
  looked at to confirm it.
- **It differs from the table above in 42 glyphs**, which are the ones in `dos_8x16_letters.rs`: 1D, 30, 4D, 54,
  56 to 5A, 60, 66, 6D, 76, 77, 78, 7C, 7E, 80, 87, 8F, 90, 91, 9B, 9D, 9E, 9F, A6, A7, AB, AC, E3, E4, E6, E8,
  E9, F1, F5, F6, FA, FC, FD and FE.
- **FreeBSD's file, which is called the VGA ROM's, is the table above in 237 glyphs.** In the other 19 its form
  is another, and in 18 of them a column narrower. Those would be the letters a VGA has two forms of: a wide
  one for cells 9 pixels wide, which the table above has, and a narrow one for 8. No ROM was looked at to
  confirm that either.
- Of those 19, the code page font has the ROM file's narrow form in 14 (↔ 0 M T V W X Y Z m w x ¥ ₧) and one
  of its own in 5 (v æ ¢ ½ ¼).
- In the other 23 (`` ` `` f | ~ Ç ç Å É ƒ ª º π Σ µ Φ Θ ± ⌡ ÷ · ⁿ ² ■) the code page font is simply drawn
  otherwise. FreeBSD's file and the table above agree there.

What's known about the rights to them, and what isn't:

- libansilove is under the BSD 2-clause licence, © 2011-2026 Stefan Vogt, Brian Cassidy and Frederic Cambus
  (`licenses/libansilove-LICENSE.txt` at the top of this repository). Its font file has no notice of its own.
  Linux has the same bytes under GPL-2.0, and FreeBSD's file has no notice either.
- None of the three projects drew the letters. They were drawn for MS-DOS and for the VGA in the 1980s, none of
  these sources says by whom, and nobody has made a statement about the letters themselves.
- An earlier version of this file called them "the 42 narrower letters of VGA's text mode", swapped in with
  cells 9 pixels wide. That was the wrong way round: the wide forms are the text mode's.

The ROM's own 19 narrow forms, from FreeBSD's file, would be the other choice for 8-pixel cells. They were left
aside because 28 glyphs would then differ from what ansilove draws.

`font.rs` has a test that the 42 still are these, and that the table they make is libansilove's.

## What's left out, and why

- **The 8x8 font of libansilove** isn't the ROM's. It's the one from MS-DOS's code page files.
- **The Amiga fonts** (Topaz 1 and 2, MicroKnight, mO'sOul, P0T-NOoDLE, and their "+" versions). Traced on
  1 January 2027 to the set everyone uses, <https://github.com/rewtnull/amigafonts> (`d4298753`, 2020), which
  libansilove's tables come from. Its README says: "These fonts are released under the GPL-FE license", and that
  Topaz is © AmigaInc., P0T-NOoDLE © Leo "Nudel" Davidson, MicroKnight © Niels Krogh "Nölb/Grafictive" Mortensen
  and mO'sOul © Desoto/Mo'Soul, with the converted files © dMG/t!s^dS!. An earlier notice of the same set, kept
  by the Hoard of Bitfonts, names Creative Commons BY-NC-SA 3.0 and allows the GPL's font exception since 2013.
  So: the people who drew the fonts gave no licence that's on record, the one who converted them allows the GPL
  with its exception for fonts in documents or non-commercial use, and neither fits a table compiled into Blaze.
  A piece that names one of them is drawn in VGA's font, and Details says which font it asked for.
