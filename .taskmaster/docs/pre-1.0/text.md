# Text Files as a Test of the Architecture

[Review overview](../pre-1.0-review.md) · Rafael · #309 · 2026-12-26 · Design exercise for #173 and #290 at `a45ef275`

**Use a 2 GB log as the first architectural test.** A viewer can show its first screen without knowing the final line count, reading the tail or deciding on a syntax highlighter. That is also the property a future search will need when it encounters a type it cannot cheaply inspect.

## What Belongs on Screen

- A plain text file gets the main canvas as a read-only reader. Preserve leading spaces and line breaks. Use a system monospace face and light/dark colours. Start with horizontal scrolling for code and an explicit Wrap command. Keep line numbers optional. Test defaults before adding preferences.
- For `.scad`, SVG and other rendered formats offer **View Source** where plain source actually exists. Keep one item and one checkmark. Switching back restores the picture or camera and the reader remembers its position in RAM. Source access must never execute code, resolve includes or fetch referenced resources. An existing rendered mode may have its own explicit workflow.
- Keep **Text** for OCR, QR codes and existing PDF tools. **Transcript** is timed speech or subtitles. **Find** searches the focused reader within the current file. A whole-tree search has a visible scope of its own. No new inspector tab for source code.
- When the reader has focus, preserve text selection, Copy, Select All, Find, keyboard scrolling and native accessibility. Keep an explicit route back to viewer navigation. A click in source must never arm a file move. Capture held-key releases when focus changes. Explain selection or copy limits before processing a very large range.

## The Trap in the Current Interfaces

A file can be listed, displayable, searchable by name, readable in ranges, editable or exportable. Those properties differ. A virtual PDF page, a Live Photo companion, an archive entry and a text source all illustrate why.

| Checkpoint | What happens today | What to establish before admitting text |
|---|---|---|
| [`scan.rs`](../../../crates/blaze-app-core/src/scan.rs) and [`video.rs`](../../../crates/blaze-app-core/src/video.rs) | `classify_library_file` begins with the extension. `item_kind` falls through to `Image` after known kinds. | Never add text to the image extension list. Explicit opens can probe a bounded prefix, including extensionless files. Normal walking should list candidates cheaply, without opening every unknown file on a share. |
| [`ItemSource`](../../../crates/blaze-source/src/lib.rs) | The default `bytes_prefix` calls `bytes` before truncating. The default `shared_bytes` can also read the entire item. `FsSource` and ZIP override the prefix path. A prefix does not imply random access. | Require an explicit bounded read capability. Distinguish seekable, sequential, already resident and unavailable. Refuse unsupported access. Start with loose regular files. A compressed entry may require work from its beginning even when only a short result is returned. |
| [`engine.rs`](../../../crates/blaze-app-core/src/engine.rs) | Image thumbnail and final decode paths can read whole contents. Display and prefetch expect pictures or typed alternatives. | Test every decode purpose with an item whose whole-read methods panic. Skip speculative text reads. Use a cheap type tile pending explicit open. Make readiness and stale-display checks work without faking an image decode. |
| [Metadata](../../../crates/blaze-app-core/src/app_core_impl/meta.rs), [capture](../../../crates/blaze-app-core/src/frame_capture.rs), [clipboard](../../../crates/blaze-app-core/src/app_core_impl/clipboard.rs) | Details, EXIF prompt context, frame capture and explicit image operations have independent byte paths. | Positively admit each operation. Basic facts may come from enumeration. Disable image-only capture, generation payloads, rotation, OCR and automatic description for pure text. Verify keyboard, menu and toolbar all agree. |
| [Mac Quick Look](../../../mac/BlazeQuickLookPages/Sources/BlazeQuickLookPages/ScadPage.swift) | Swift produces a highlighted, escaped HTML preview capped at 512 KiB and signals truncation. | Use its examples and tests as a starting corpus. A virtualised cross-platform reader needs independently bounded text and styled spans. Keep Quick Look independent. |

## First Proof, Before Picking a Grammar Library

1. **Classify safely.** Use synthetic UTF-8, BOM-marked UTF-16 in both byte orders, binary data masquerading as text and extensionless files. Check for a UTF-16 BOM before a NUL heuristic. Handle a split code point, surrogate pair, CRLF and an invalid byte late in the file. Report uncertainty. Avoid an automatic lossy conversion that changes copied text.
2. **Read one viewport.** In `blaze-source` establish a hard limit on actual I/O, decompression and retained memory. In a shared reader subsystem decode chunks, keep sparse byte-to-line checkpoints and request only the visible window plus bounded overscan. A background pass can refine line counts when asked. A minified one-line document needs a horizontal window and a hard work limit even if it contains no newline.
3. **Render and invalidate.** Use the host's text facilities for layout, accessibility and selection. A Mac text view should receive a window of text. On winit use visible rows and test font fallback. Carry source revision, requested byte range and geometry with each completion. Bound the number of spans and bytes copied across the bridge. On replacement, truncation, rapid navigation or zoom, reject obsolete results.
4. **Highlight last.** Compare a small tokenizer on the existing OpenSCAD examples with any proposed general grammar on the same files. Measure cold startup, bytes added to distribution, worst-case time per chunk, cancellation and licence impact. Keep enough lexer state to resume across chunks or fall back to plain text if the state cannot be established cheaply. Never block the first readable page on colouring.
5. **Let future search reuse the narrow part.** Share decoded ranges and source offsets. A name query never reads the file body. Explicit content search may scan further in bounded chunks at lower priority. A partial prefix cannot justify “no matches”. Search has no need to invoke layout, syntax highlighting, a web view or the rendered model.

## Gate for #173

Pass a counting source for 2 KiB, 2 GiB, a single huge line and a delayed network read. Assert that initial bytes requested and peak live buffers depend on the viewport and configured limits, with no whole-file or unbounded call. Record first readable screen, first highlighted screen, scroll p95/p99, cancellation delay, peak bytes and the next photo's latency. Use a sparse synthetic file for addressability and an actual chunk producer for throughput. A sparse file alone says little about disk speed.

Then test mixed folders, packages, archive doors, a locked document, untrusted names, an active movie, hidden panels and both feature configurations on Mac plus Windows and Linux. Verify no browsing writes or automatic sends. Keep the old format admission and rendered view available while comparing. If a source cannot prove bounded access, keep its name searchable and decline to read its body. This exercise chooses neither a new dependency nor a shipping default.
