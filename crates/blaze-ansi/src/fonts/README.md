# Where the fonts come from

Every font here is a table of bitmaps that someone else drew. Before one goes into this folder, trace
it to a source that says what may be done with it, and write that down here. If nothing says so,
leave the font out.

## VGA 8x16, 8x14 and 8x8 (`vga_8x16.rs`, `vga_8x14.rs`, `vga_8x8.rs`)

IBM drew them for the VGA's ROM in 1987. The tables here are `vgafont16`, `vgafont14` and `vgafont8` from
the VGA BIOS that Bochs, QEMU and SeaBIOS share, which begins:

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

## What's left out, and why

- **The 42 narrower letters of VGA's text mode.** With cells 9 pixels wide, the ROM swaps 42 glyphs
  of the 8x16 font for narrower ones: 0, M, T, V, W, X, Y, Z, some accented letters and some Greek.
  Blocks, shades and lines are the same in both. ANSI art was drawn in that mode. libansilove
  (`font_pc_80x25.h`) and FreeBSD (`share/vt/fonts/vgarom-8x16.hex`) have that set, under their
  projects' BSD licences but with no statement about the font, and Linux has it under the GPL. No
  public-domain statement was found for it. `Font::with_narrow_letters` takes such a table when
  there's a decision to bundle one.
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
