# pdftext

[![crates.io](https://img.shields.io/crates/v/pdftext.svg)](https://crates.io/crates/pdftext) [![docs.rs](https://img.shields.io/docsrs/pdftext)](https://docs.rs/pdftext)

Pull text out of PDFs in Rust, and know exactly where every letter sits on the page.

I built this because I needed to read tables out of generated reports (statements, invoices, that
kind of thing), and the options were either a C library you have to ship next to your app (pdfium)
or crates that give you a blob of text with no positions. For tables, *where* a number is printed
matters as much as the number, so this gives you both.

No native libraries and no `unsafe`, so `cargo add pdftext` is the whole setup.

```rust
let bytes = std::fs::read("statement.pdf")?;
let document = pdftext::Document::open(bytes)?;

for page in document.pages() {
    let content = page.content();

    // The text, line by line, the way you'd read it
    for line in content.lines() {
        println!("{}", line.text);
    }

    // Every letter, with its position, size and font box
    for letter in &content.letters {
        println!("{:?} at {:?}", letter.text, letter.bbox);
    }

    // The table borders drawn on the page
    for rule in content.rules(8.0, 2.5) {
        println!("rule {:?}", rule.bbox);
    }
}
# Ok::<(), pdftext::Error>(())
```

## What you get

- **Letters with geometry.** Each letter comes with its baseline start and end, advance width, glyph
  box, point size and orientation.
- **Words and lines.** Letters are grouped into words by nearest neighbour, so kerning, justified
  text and letters drawn out of order still come out as proper words. This is a port of PdfPig's
  word extractor, so if you've used that you'll get the same words.
- **Ruling lines.** The lines and boxes drawn on the page, which is usually how you find a table's
  columns.
- **Password-protected files.** RC4 (40 to 128 bit), AES-128 and AES-256, with the user or the owner
  password. `Document::open_with_passwords` tries each one you give it.
- **Unlock a file.** `Document::save_decrypted` writes a copy with the encryption taken off. It
  reads back with the same text and the same letter positions.
- **Broken files still open.** If the cross-reference table is broken it's rebuilt by scanning, the
  same way PDF viewers do it, and a damaged stream gives you whatever decoded before the damage.
- **What the page paints.** `Page::marks` lists every path (with its curves, colours and line width)
  and every image (with its samples and where it sits), in page coordinates. Enough to draw the page
  yourself, which is what [`pdftext-ocr`](ocr) does.
- **Threads.** `Document` is `Send + Sync`, so read pages on as many threads as you want.
- **Same result everywhere.** It never reads system fonts or runs font programs, so a file reads the
  same on Windows, Linux and macOS.

## What it reads

| | |
| --- | --- |
| Structure | xref tables and streams, hybrid files, incremental updates, object streams, recovery by scanning |
| Filters | Flate, LZW, ASCII85, ASCIIHex, RunLength, PNG/TIFF predictors |
| Fonts | Type 1, TrueType, Type 3, Type 0/CID, encodings with differences, ToUnicode and embedded CMaps, the standard 14 fonts' metrics |
| Content | the full text state, form XObjects, paths and their colours, images and inline images (samples handed out; JPEG, JPEG 2000, CCITT and JBIG2 left encoded) |

Glyph boxes, which decide how tall a word is and so which line it joins, are measured the same way
PdfPig does it: from the TrueType `glyf` table if the font is embedded, from a Type 3 glyph's `d1`,
from the standard 14 metrics, otherwise from the font descriptor.

## What it doesn't do (yet)

- No OCR in this crate. A scanned PDF is just pictures, so there's no text to pull out; that's what
  [`pdftext-ocr`](ocr) is for, kept separate because it needs a neural network and its model files.
- Image codecs (JPEG and friends) aren't decoded here, and there's no rendering to pixels.
- No writing PDFs (apart from the decrypted copy).

## Try it

```sh
cargo run --release --example text -- file.pdf [password…]
cargo run --release --example letters -- file.pdf [count]
cargo run --release --example unlock_check -- folder [--passwords-json file] [password…]
```

## Licence

MIT or Apache-2.0, whichever you prefer. The Adobe font metrics in `data/afm` come with Adobe's
terms in [`data/afm/MustRead.html`](data/afm/MustRead.html), and the glyph lists in `data/glyphlist`
with the licences in their headers.
