# Where does this code go?

**The rule: "put it on `AppCore`" is the *last* answer, not the first.** Reach for it only
when every option below has been ruled out — and when you do, put it in a concern file under
`app_core_impl/`, never in `app_core_impl.rs` itself.

This exists because the default answer used to be the only answer, and it produced a 22,000-line
file. That file is not a moral failing — it *worked*, and it got the product here. But it became
a liability: LLM tooling chokes on it (two Codex review runs produced nothing at all, exhausting
their budget just reading it), a patch landed in the wrong function because two plausible
neighbours sat 40 lines apart, "what else touches this?" needs a repo-wide grep, and every
concurrent branch conflicts in the same place.

The instructive part is **how** it grew. Task #126 created three new modules
(`background.rs`, `dir_scan.rs`, `archive_open.rs`) — and *still* added ~1,170 lines to
`app_core_impl.rs`, because the **logic** had a home and the **`impl AppCore` methods didn't**.
Nobody was careless. "Where does an `AppCore` method go?" had exactly one answer.

So this document's job is to make sure that question always has a better one.

---

## The decision procedure

Ordered. **First match wins** — stop at the first "yes".

### 1. Is it pure logic — no I/O, no GPU, no platform, no clock?

→ **`blaze-core`**, if it is about navigation, playlist, shuffle, prefetch windows, ring residency
or thumbs. That crate is 100% cfg-free and property-tested and **the purity bar is absolute**:
no `std::fs`, no `cfg`, no `unsafe`. If your function would breach that, it does not go there —
find it a home below rather than lowering the bar.

→ Otherwise a **pure module in the owning crate** (`blaze-decode`, `blaze-source`, `blaze-render`…).
A function of its arguments should be a free function in a module, not a method on a god object.

**Test:** could you unit-test it without constructing an `AppCore`? Then it does not want to be
an `AppCore` method.

### 2. Does it belong to a subsystem that already exists?

`blaze-app-core` has ~49 modules. The home very likely already exists — check before inventing.

| you are working on | it lives in |
|---|---|
| directory walking, deck building | `scan.rs` |
| archive opening, password flow | `archive.rs`, `archive_open.rs` |
| what a launch, a drop or the Open dialog hands over: folder, archive or files, asked on a worker for another drive | `opening.rs` |
| background worker identity / supersession | `background.rs`, `dir_scan.rs` |
| video playback, sessions, tracks | `video.rs`, `video_session.rs`, `video_native.rs`, `tracks.rs` |
| subtitles | `subtitle.rs`, `subtitle_engine.rs`, `cues.rs` |
| posters | `poster_select.rs` |
| thumbnails | `thumbs.rs` |
| photo libraries (#88): requests, albums, the album tree, commands that need the file | `library_fetch.rs`, `library_view.rs`, `library_tree.rs`, `app_core_impl/library_file.rs`; the deck is `blaze-source/src/library.rs`, Apple's Photos is the `blaze-photos` crate |
| decode scheduling, and what happens to reads that nobody can call off | `decode_pool.rs` |
| folder tree / navigation UI state | `folder_tree.rs`, `fs_tree.rs`, `follow.rs` |
| a few threads for reads that a dead share can hold on to, shared fairly between drives, and which drive a path is on | `readers.rs` (details, the folder tree, `Place` for the decode pool) |
| panels, overlays, toasts | `panels.rs`, `overlay.rs` |
| settings, keymap, launch flags | `settings.rs`, `keymap.rs`, `launch.rs`, `config.rs` |
| file edits (delete, rotation, sidecars) | `delete.rs`, `save_rotation.rs`, `sidecar.rs`, `undo.rs` |
| AI description, OCR | `describe.rs`, `image_text.rs` |
| What an audio file says about itself (titles, covers, chapters), and what FFmpeg gets to see of it | the `blaze-tags` crate: no dependencies, fuzzed (`fuzz_targets/audio_tags.rs`) |
| 3D models: parsing, framing, the still render, the live camera (pure) | the `blaze-mesh` crate; its decode entry is `blaze-decode/src/model.rs` |
| Text files, code and data: blocks of any size, encodings, lines, wrapping, selection, search, colours, JSON, Markdown, and which texts show in a folder (pure but for `session.rs`, which reads on a worker) | `text_file/` in `blaze-app-core`. What's on the screen is `app_core_impl/text_file.rs`, and a file's other form (formatted JSON, a Markdown page) `text_forms.rs`. Hosts only draw lines: `TextFile.swift`, `MarkdownPage.swift`, `text_page.rs` in `blaze-app` |
| Ebooks: EPUB, FictionBook and Kindle as the same pages that Markdown makes, their contents, covers, and links that stay inside (pure but for `shelf.rs`, which opens a book on a worker) | `book/` in `blaze-app-core`, fuzzed (`fuzz_targets/book_open.rs`). The book on the screen is `app_core_impl/book.rs`. A new format is a `Volume`, and its HTML goes through `book/html.rs` |
| RTF, and the web addresses in any text | `text_file/rtf.rs`, which makes HTML for `book/html.rs`, and `web_links.rs`. Both fuzzed (`fuzz_targets/text_page.rs`) |
| Which kinds of files Browse lists, and which ones the viewer stops on | `app_core_impl/kinds.rs`, and the settings behind it in `settings.rs` |
| Scene art: the ANSI player, SAUCE, XBIN, BinaryText, Artworx, iCE Draw, TundraDraw, the DOS fonts, and drawing any part of the grid at any size (pure) | the `blaze-ansi` crate, fuzzed (`fuzz_targets/ansi_play.rs`, `sauce.rs`, `xbin.rs`, `scene_editors.rs`); its decode entry is `blaze-decode/src/scene.rs`. Fonts need a trace first: `crates/blaze-ansi/src/fonts/README.md` |
| Apple PICT: finding the picture in a file, every command's length, the bitmaps, pictures in other formats inside it, QuickDraw's lines, shapes, patterns and regions, and what isn't drawn yet (pure) | the `blaze-pict` crate, fuzzed (`fuzz_targets/pict.rs`); its decode entry is `blaze-decode/src/pict.rs`, which lends it the other decoders and draws its text in the computer's fonts. The system's own reader is never asked: it draws many as a white page |
| StuffIt archives: listing one by its headers alone, its folders, each file's two forks and how they're packed, MacBinary and BinHex around it (pure) | the `blaze-sit` crate, fuzzed (`fuzz_targets/sit.rs`). The older container is `classic.rs`, StuffIt 5's is `five.rs`. A new way of packing is a function in `unpack.rs` and a number in `reads`. Its door into the viewer is `blaze-source/src/stuffit.rs`: which entries are items, what they're called, what one may cost |
| What an old Mac knew about a file: names in Mac Roman, the four-letter type and the ending it stands for today, dates from 1904 (pure) | the `blaze-oldmac` crate. **One table of types** for every reader of old Mac formats (`ending_of_type`): a new type is a line there |
| Live Photo motion through the video session (route, profile, revert, re-land) | `animation.rs` (`LiveRoute`) + `app_core_impl/live_photo.rs`; the session itself is `video_session.rs` |
| the live 3D model view (prepare on park, input → camera, teardown) | `live_model.rs` + `app_core_impl/live_model.rs`; the GPU pass is `blaze-render/src/mesh.rs` |
| OpenSCAD refresh: watch the design on screen and the files it reads, rebuild and swap it in on a change | `scad_watch.rs` + `app_core_impl/scad_watch.rs`; the stamps are `blaze_decode::ScadDeps` |
| sharp zoom for vector pictures (SVG, DXF, DWG): the region to redraw, the redraw worker, the settle | `vector_detail.rs` + `app_core_impl/vector_detail.rs`; drawing is `blaze_decode::VectorPicture`, the overlay is the renderer's detail layer |
| image export (save dialog, write worker) | `export.rs`, `export_worker.rs` (pixels: the `blaze-encode` crate) |
| Export mode (the panel's settings, prefs, view model, `[`/`]` key layer) | `export_panel.rs` |
| Export mode's live preview (identity, the `Y` flick's spring, the preview worker) | `export_preview.rs` |
| "which frame?" for Copy / OCR / Describe / Export of a video or animation | `frame_capture.rs` |
| metadata / EXIF / details | `meta.rs`, `media_details.rs` |
| what may be looked at besides the file itself (covers, subtitles, cue sheets, a Live Photo's movie) | `ItemSource::beside` in `blaze-source`. Ask it first, and never go by the path's parent (ADR-025) |
| whether a photo has a movie beside it, asked without holding up the window | `live_movies.rs` |
| whether a file is still the one that was read | `blaze-source/src/revision.rs`, for reading. `file_stamp.rs`, before writing, moving or deleting |
| timing, metrics, perf episodes | `timing.rs`, `metrics.rs`, `perf.rs` |
| secrets | `secret.rs` |
| the shell contract | `contract.rs`, `action.rs`, `engine.rs` |

**Test:** does the function read and write *that subsystem's* state more than `AppCore`'s? Then
it is a method on the subsystem, not on `AppCore`.

### 3. Is it a new subsystem — owned state plus behaviour over it?

→ **A new module**, and see *The two-halves rule* below.

**Test — subsystem or topic?** A *subsystem* owns state and can answer questions about it
(`VideoSession`, `ResidentRing`, `BackgroundOps`). A *topic* is just a group of related
`AppCore` methods with no state of their own (applying settings, drawing panels). Subsystems get
a module; topics get an `app_core_impl/` concern file.

### 4. Is it genuinely orchestration — coordinating several subsystems?

→ **`app_core_impl/<concern>.rs`**: a separate `impl AppCore` block in the concern's file.
Rust lets an inherent impl span modules in one crate, so this costs nothing.

→ **`app_core_impl.rs` itself only if it matches that file's charter** (below). If it doesn't,
it doesn't go there.

### 5. Is it platform I/O — a window, a menu, a native dialog, an OS API?

→ **The shell** (`blaze-app` for winit, `blaze-mac-ffi` + `mac/` for macOS).

⚠ **But split policy from mechanism first.** If the *other* shell will need the same behaviour,
the decision-making belongs in the core and only the realization belongs in the shell. This is
the #126 lesson, and it is the difference between writing a feature once and writing it twice:

- **Core:** when to show it, what it says, what cancels it, which operation it belongs to.
- **Shell:** actually creating the window / menu item / sheet.

If you are about to write a function in `blaze-app` and can imagine `blaze-mac-ffi` needing the same
one — stop and put its policy in the core.

---

## The two-halves rule (this is the anti-regrowth mechanism)

**When you add a subsystem module, create its `app_core_impl/` concern file in the same commit,
even if it starts nearly empty.**

That is precisely what #126 missed. `dir_scan.rs` existed; `app_core_impl/dir_scan.rs` did not,
so `arm_dir_scan`, `poll_dir_scan` and `cancel_dir_scan` went to the kitchen sink by default.

Two halves, always:

- `<name>.rs` — the types, the state, the pure logic. Unit-testable without `AppCore`.
- `app_core_impl/<name>.rs` — the `impl AppCore` methods that drive it from orchestration.

We do not rely on a line-count lint to prevent regrowth. **The structure is the mechanism**:
give every likely place for growth somewhere proper to live and it will not pile up in one file.
A guard would only measure the symptom, and the cheapest response to a failing threshold is to
raise the threshold.

---

## The charter for `app_core_impl.rs`

> **`app_core_impl.rs` holds the `AppCore` lifecycle, the event/action dispatch, and the
> residency & present engine. Nothing else.**

That sentence is the point. A method that does not fit it **visibly needs a home somewhere
else** — which turns "where does this go?" from a default into a question with an answer.

The file is mid-split (task #125) and still contains more than its charter. That is a known
in-progress state, **not licence to add to it.** If your method does not match the charter, it
does not go there, regardless of what its current neighbours look like.

---

## Smells — you are probably about to put it in the wrong place

- **"I'll add it next to the similar one."** Check whether the similar one is in the right place.
  This is exactly how #126's methods landed in the kitchen sink: the neighbours were there.
- **"It needs `&mut self` on `AppCore`."** Often true of orchestration, but ask *which* fields.
  If it touches one subsystem's state plus one flag, it is a subsystem method and the flag is
  the argument.
- **"It's just a small helper."** Small helpers are how a file reaches 22,000 lines. A pure
  helper is a free function in the module it serves.
- **"It's temporary."** It isn't.
- **"There's nowhere obvious."** That is the signal to *make* somewhere, not to default. If it
  genuinely fits no concern, say so in the commit message — a method that resists naming is
  either cross-cutting (and belongs to dispatch) or badly named (and wants renaming).

---

## Where the boundary is genuinely unclear

Some coupling in this codebase is **essential, not accidental**. Prefetch decisions really do
depend on view mode, zoom, fit box, playback state and archive scope — that *is* the Prime
Directive ("which interaction just became likely"). Do not force a narrow API onto genuinely
cross-cutting state; you will pay in plumbing on a per-frame path and gain nothing a user sees.

The honest position: **the residency/present policy is the one place where "it lives on
`AppCore`" is currently the right answer**, and moving it needs evidence — a bug it caused, or a
change it made hard — not architectural tidiness. Everything else has a better home.

---

## See also

- `.taskmaster/plans/125-split-app-core-impl.md` — the split in progress, its cluster inventory,
  and §9 on why anti-regrowth is structural rather than a lint.
- `.taskmaster/plans/126-dry-the-shell-orchestration.md` — the worked example of policy-in-core /
  mechanism-in-shell, and where the two-halves rule comes from.
- [Shared project guide](../AGENTS.md) covers the host boundaries and cross-machine handoff.
