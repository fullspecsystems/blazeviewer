# pdftext 0.3.0, vendored with Blaze's patch

Upstream: <https://crates.io/crates/pdftext/0.3.0> (<https://github.com/Ryan-Sayer/pdftext>),
MIT or Apache-2.0. pb-decode uses it on Windows for a PDF page's own text and glyph boxes
(task #182; the evaluation is in `.taskmaster/docs/pdf-plan.md`). The published crate is copied
as is, apart from the changes below. Each is marked `Blaze patch` in the source.

1. **A budget and a cancel flag per page** (`page.rs`: `Limits`, `Stop`,
   `Page::content_limited`). Upstream has no limit on how much work a page can take: a 2.3 KB
   file of forms, each drawing the next ten times, made 10 million letters in 26 s and 4.2 GB.
   The budget counts operators, letters and decoded bytes (each form charged every time it is
   drawn) across the page and its forms, and the interpreter stops when any runs out or the
   flag is set. `Page::content` is unchanged.
2. **An open that shares the caller's buffer** (`document.rs`: `Document::open_shared`).
   Upstream takes an `Arc<[u8]>`, so Blaze's `Arc<Vec<u8>>` had to be copied: a 181 MB file
   went from 182 to 364 MB. The document now reads either in place.
3. **Lexer bounds** (`lexer.rs`, `cmap.rs`, `document.rs`). The cursor could step past the end
   of the input, and slicing from it panicked (2 in 20,000 fuzzed files, `lexer.rs:369`).
   `Lexer::rest` reads the remainder safely, and `next_token` clamps the cursor.

`Cargo.toml` also drops the example and test targets, whose files aren't copied, and the
profile section, which a dependency's manifest can't set.

## Upstream, and dropping this copy

Offer all three upstream (a pull request needs the owner's go-ahead: it posts to someone else's
repository). Once a release has them, depend on it from crates.io and delete this directory, as
was done for sevenz-rust2.

To update: copy the new release's `src/` over this one, run `python blaze_patch.py` here (it
applies all three and fails loudly where upstream moved), and rerun pb-decode's `pdf::text`
tests and the fuzz loop in `spikes/pdftext-probe`. `rustfmt.toml` is upstream's, kept so
`cargo fmt --all`, which also formats local path dependencies, leaves upstream's code as it is.
