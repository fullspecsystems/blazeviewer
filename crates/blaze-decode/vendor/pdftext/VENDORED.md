# pdftext, Blaze's fork

Forked from pdftext 0.3.0 (<https://crates.io/crates/pdftext/0.3.0>,
<https://github.com/Ryan-Sayer/pdftext>), MIT or Apache-2.0, and maintained here (owner,
2026-12-17). blaze-decode uses it on Windows for a PDF page's own text and glyph boxes (task #182;
the evaluation is in `.taskmaster/docs/pdf-plan.md`). Every change from the published crate is
marked `Blaze patch` in the source; `git log -- crates/blaze-decode/vendor/pdftext` is the history.

Blaze feeds it hostile files, on a worker, whenever the pointer rests on a page. So the rule for
every change: **no input may crash the app, hang the worker, or take memory out of proportion to
the budget.** `catch_unwind` in `blaze-decode` catches panics, but not a stack overflow or a failed
allocation, which end the process; those must be prevented here.

## What the fork changes

1. **A meter on every read** (`guard.rs`: `metered`, `Budget`, `Spent`). The caller sets a
   budget of bytes, steps and time, and a cancel flag, for everything one read does: opening the
   document, finding the page, fonts and CMaps, every stream decoded and object parsed, and the
   page's content. Memory is charged where it is allocated or kept, before it is: token buffers
   as they grow, every parsed object, decoded streams, font tables, map entries, glyphs, letters.
   A copy that is freed again (resolving an object copies it) is charged as steps by its size
   (`Object::weight`, `charged_clone`), and a copy that is kept (filter parameters, a form's
   resources, a stream's named dictionaries) is charged as memory and refunded (`refund`) when it
   is dropped, so the byte count tracks what is held: a form drawn a thousand times isn't charged
   as a thousand copies kept. What isn't refunded (parsed objects, decoded stages) stays charged
   after it is freed, so the meter errs high, never low; `Spent::peak` is the most it held at once,
   what the budget was tested against. Once a charge is refused, every later one is, the lexer
   reports the end of input, and the parser unwinds with empty results; `metered` says why it
   stopped. A thread with no meter is never refused. `trace` and `traced` add the charges up by
   source line, for tuning.
2. **The page's own budget** (`page.rs`: `Limits`, `Stop`, `Page::content_limited`): operators,
   letters and decoded content bytes, each form charged each time it is drawn. Upstream let a
   2.3 KB file of forms drawing forms make 10 million letters in 26 s and 4.2 GB.
3. **Bounded recursion.** `Deeper` caps `Document::get` at 16 levels (an object whose `/Length`
   is another object, an object stream inside another: a cycle of either overflowed the stack).
   The lexer skips stray delimiters in a loop (a run of `)` recursed once per byte). The page
   tree is walked iteratively (`Document::walk_pages`), and `Document::page(index)` builds only
   the page asked for, its inherited attributes shared rather than copied into every page; past
   a million nodes the read is refused. So is anything past the other structural limits (forms
   nested past 12, `/Prev` past 4096 sections, a dictionary past 65,536 keys, saves past 256, a
   stream with more than 16 filters): refused, never read with part of it left out. None of the
   985 corpus files reaches one; deeply composed forms or long edit histories could.
4. **Counts checked against the data.** An object stream's `/N` is bounded by its header (one of
   10^15 reserved memory for it and aborted). Cross-reference widths are capped at eight bytes and
   `/Prev` chains at 4096 sections, recovery reads the last 4096 trailers (each unclosed one
   parsed to the end of the file), and merging trailers keeps only the keys a reader uses (it was
   quadratic in a hostile trailer). Searching for a missing `endstream` is charged as steps (a
   file of many unclosed streams scanned to its end for each). A stream's filters are kept as the
   filter each names, their parameters resolved and charged one at a time, the resolved lists
   charged while held; CID `/W` items are resolved one at a time as read; a page tree's queued
   kids are charged by what they hold; font names are kept to 256 bytes. A TrueType format 12 cmap
   is clamped to the groups present
   (four billion were walked), format 4 is binary searched, a font keeps at most 32 cmap
   subtables, and `post` glyph names are read once. A dictionary keeps 65,536 keys and a CMap 256
   codespace ranges.
5. **Decoding within the budget** (`filters.rs`). Each filter stage may produce only what the
   meter has left; a stage cut short by a limit refuses the read rather than handing on the start
   of a bomb. ASCIIHex, ASCII85 and RunLength stop exactly at the limit, LZW's table stops at 4096
   entries, and a predictor takes the decoded data, charging its row and output first, rather
   than copying it; the inflated data it takes is charged before it reserves its output.
6. **Fonts and CMaps.** A glyph's text is bounded where it is made (`encoding::bounded`, 256
   chars, the 512 bytes ISO 32000 allows a mapping; a glyph name of at most 32 parts), so the copy
   each letter takes is small. A font's name is one `Arc<str>`. CID widths, map entries and glyphs
   are charged. A CMap's ranges are indexed (`find_range`) and a by-code map answers writers that
   key the wrong length, so large CJK maps don't cost a scan per glyph. A content stream resolves
   its XObject and Font dictionaries once (`Named`), not for every `Do` and font change: a page
   that drew thousands of forms copied a large dictionary thousands of times, gigabytes in all.
   Fonts are cached by the stream and name that named them; inline fonts were keyed by an address
   a later form's copy could reuse. A stream's names and inline fonts go when it ends (a form drawn
   thousands of times kept a set for each drawing), and what they were charged is given back;
   fonts by reference stay shared. The names and text a simple font's encoding gives its codes
   are charged. A form with no resources of its own
   borrows its parent's rather than copying them at each level of nesting.
7. **Permissions** (`crypt.rs`: `Decryptor::copy_allowed`, `Document::copy_allowed`). `/P` must
   be an integer, and from revision 5 on the encrypted `/Perms` must repeat it; otherwise copying
   counts as not allowed. A given password is tried as the owner's first (for AES-256, the owner
   check alone, even when the password is also the user's), and the owner lifts restrictions, as
   PDFKit does; the empty password is never the owner's; for AES-256 each path needs its own
   wrapped key whole (32 bytes), so a damaged `/OE` doesn't lock out the user's password. The
   revision 6 key derivation's scratch, which repeats the password, is wiped (`zeroize`). A
   trailer's claim of encryption counts even when its index is set aside, and so does a hybrid
   file's cross-reference stream's, and so does a section's whose rows can't be read
   (`section_claims`). A document whose trailer named an encryption that recovery lost
   (`Document::claimed_encryption`) isn't copyable.
8. **Decryption before the catalog**: a catalog in an encrypted object stream was read, and
   cached, undecrypted. A recovered trailer gets its own decryptor, and the object-stream cache is
   cleared whenever the index or the decryption changes.
9. **The interpreter, for text** (`page.rs`). A read for text builds no paths (they only feed
   rules and marks, and an unfinished one grew without limit). Saving the graphics state deeper
   than 256 refuses the read, where dropping a save let its `Q` restore the wrong state. An
   operator keeps the newest 1024 operands. Shown strings, `TJ` arrays and inline-image
   dictionaries are charged.
10. **Smaller things**: a crop box clipped to the media box; non-finite numbers in a box ignored;
   a non-ASCII `uni…` glyph name no longer sliced mid-character (it panicked); stream data copies,
   decryption output and joined content streams charged; `Document::open_shared` reads Blaze's
   `Arc<Vec<u8>>` in place (copying a 181 MB file doubled it); `Lexer::rest` and a clamped cursor
   (it stepped past the end).

`Cargo.toml` drops the example and test targets, whose files aren't copied, and the profile
section, which a dependency's manifest can't set, and adds `zeroize` (already in the app). `rustfmt.toml` is upstream's, kept so
`cargo fmt --all`, which also formats local path dependencies, leaves the code in its own style.

## Checking a change

- The fork's own tests: `cargo test --manifest-path crates/blaze-decode/vendor/pdftext/Cargo.toml`.
- The hostile-file suite and the adapter's tests: `cargo test -p blaze-decode --lib pdf::text`
  (they run on the test thread's small stack, so a recursion regression fails there, and call the
  reader without its panic guard, so a panic fails them).
- Real peak memory: `cargo test -p blaze-decode --test pdf_text_memory -- --nocapture` (a counting
  allocator; each hostile case must stay under 700 MB).
- The fuzzer: `pwsh scripts/pdf-text-fuzz.ps1 -Out <scratch dir>` (blaze-decode's `pdf_text_fuzz`
  example: generated attacks and mutated seeds, a crash kept as its input, each read's peak heap
  and time reported).
- Real documents: `pdf_text_corpus` in `blaze-decode/src/pdf/text.rs`, which must refuse none.

If a second PDF parser on Windows (this and lopdf) ever stops being worth its attack surface, the
replacement is a text interpreter over lopdf, not a new parser.
