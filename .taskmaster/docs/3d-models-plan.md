# 3D models — STL / OBJ / 3MF and friends (tasks #151–#154)

Status: **plan.** Written 2026-11-23 from an evaluation session (codebase survey + library
research). Owner decisions D1–D5 are settled (see *Owner decisions*, near the end).

| Task | What | Phase |
|---|---|---|
| **#151** | Still renders of STL / OBJ / 3MF: parse, render to a picture, browse like photos | 1 |
| **#152** | Slicer-project 3MF fidelity (Bambu / Orca / Prusa): plates, filament colours, painted multi-material, `.gcode.3mf`, print facts | 1.5 |
| **#153** | Live 3D view: orbit, zoom, pan on the GPU | 2 |
| **#154** | More formats: glTF/GLB, PLY, AMF, OFF, FBX, G-code thumbnails; research notes for STEP, USDZ | later |
| **#155** | Dependency advisories found during this research: `zip` ≥ 9 and `quick-xml` ≥ 0.41 across the tree | adjacent |

## The feature in one paragraph

A folder (or a ZIP — Thingiverse and Printables downloads are ZIPs of STLs) of 3D-print
files browses exactly like a folder of photos: every model shows as a shaded picture, blaze
mode flicks through them, the Info panel says what the model *is* (triangles, size in mm,
objects, who made it), and Copy / Export / Describe work on the picture. That is phase 1, and
it deliberately reuses the whole image path — a model is an **image item whose decoder
happens to rasterize a mesh**, the same trick SVG already plays. Phase 2 lets the user grab
the parked model and turn it: orbit, zoom, pan, reset, at refresh rate.

## The Prime-Directive read

- **Blazing:** the next likely action is "the next model". Each one needs a display-fit
  picture *before* the keypress, which means parse + render on the decode pool, inside the
  prefetch ring, cancellable. The wall is parse time on big files (a 100 MB+ 3MF is mostly
  XML text), not drawing. Slicer 3MFs carry an embedded preview PNG — the preview rung for
  free (see *Details that bite: the thumbnail jump*).
- **Parked:** the next likely action on a model is **rotate it**. Phase 2's anticipation
  rule: when the user parks on a model, keep the parsed mesh (RAM, budgeted) and upload it to
  the GPU *then*, so the first drag is a camera update, never a parse or an upload. Never
  repeat likely work: the parsed mesh is retained, so leaving 3D and coming back is a rebind.
- **Measure:** new `PB_PERF` episodes — open → first model on screen; park → first-drag-to-
  photon; orbit frame time p95 on the largest corpus mesh.

## Complexity evaluation

| Piece | Complexity | Why |
|---|---|---|
| STL parse | **Low** | Binary is an 80-byte header + count + 50 bytes/triangle; ASCII is line text. A few hundred lines hand-rolled, or a crate. Main care: size pre-flight from the count, ASCII files mislabelled as binary (header starting `solid`), hostile counts. |
| OBJ parse | **Low–medium** | Text, but polygons need triangulating, negative (relative) indices, `mtllib` side files (inside an archive or beside the file — and the decoder only gets *bytes*), no units. A crate does this well. |
| 3MF core parse | **Medium** | OPC package (ZIP + `_rels/.rels` → the root model part — don't hard-code `3D/3dmodel.model`), XML mesh, `<build>` items with 3×4 transforms, `<components>` (recursive → depth limit + cycle check against hostile files), units (micron…metre), base materials and colour groups. `zip` is already in our tree; `quick-xml` needs a new ≥ 0.41 (advisories, see *Libraries*). |
| 3MF Production extension | **Medium** | Components that point at *other* model parts in the package (`p:path`) — what Bambu Studio and Orca write. Without it a Bambu project renders **empty**. Not optional for "3MF works". |
| Slicer fidelity (#152) | **Medium–high** | Vendor-specific, undocumented-ish config files: plates, filament colours, per-object extruder, per-triangle paint (`paint_color`). Real value, real rabbit hole — separate task. |
| Still render (CPU) | **Medium** | Z-buffer rasterizer, flat shading, supersampled edges, camera auto-framing. Well-trodden; the hard part is making it fast on 1M+ triangles and making it *look* good. |
| Info panel facts | **Low–medium** | New fact rows on both shells (egui + native inspector): a model has no pixel resolution, it has a size in mm. |
| OS integration | **Low** | Picker filters, macOS document types (3MF needs an imported UTI), Windows `OpenWithProgids` — never claim the default handler. |
| Live 3D (#153) | **High** | A new render pass in `pb-render` (depth buffer, MSAA, mesh buffers), a camera, a new interaction mode that has to coexist with 2D pan/zoom and nav keys, input on two shells (incl. trackpad gestures), VRAM budgeting, and seamless still → live hand-off. Roughly the size of the export arc's rungs 1–3. |
| glTF / PLY / AMF / OFF (#154) | **Low–medium each** | Once the canonical mesh + renderer exist, each is a parser. glTF's PBR materials + textures are the expensive part if done properly. |
| STEP / IGES | **Very high** | B-rep CAD, not meshes: needs a tessellation kernel. **STEP built 2026-12-01** on monstertruck (see the Handoff entry); IGES not yet. |

**Overall:** phase 1 (#151) is a medium-sized feature, comparable to adding RAW support —
most of the work is the 3MF parser and a good-looking, fast rasterizer. Phase 2 (#153) is a
large one, mostly in `pb-render` and the interaction model.

## Libraries

Researched 2026-11-23 against crates.io / GitHub / NVD / RustSec. Versions are as of that
date; re-check before adding a dependency.

### Picks

| Format | Pick | Why |
|---|---|---|
| STL | **Hand-rolled in `pb-mesh`** | The format is trivial, and we need what no crate gives: a budget pre-flight from the header count, cancel checks, and lowering straight into our `Model`. The popular crate (`stl_io` 0.11, MIT) has no fuzzing; ours gets a target. |
| OBJ | **`tobj` 4.0.5** (MIT, fuzzed, MTL support) | ⚠ Its triangulation only does fans, so concave polygons come out wrong: load faces untriangulated and ear-clip them ourselves (or accept fans in v1 and pin it with a test). Alternative: `mesh-loader` 0.1.13 (Apache-2.0, fuzzed; STL + OBJ + Collada). |
| 3MF | **Hand-rolled in `pb-mesh`** over `zip` + `quick-xml` **≥ 0.41** | No crate is adoptable as-is (table below): none offers cancellation or refuse-before-reserve budgets, the best-tested one doesn't merge Production-extension meshes, and none reads slicer painting. The [3MF Consortium's conformance suites](https://github.com/3MFConsortium) (positive + negative files) are the test corpus. Check their licence before vendoring any file into this public repo. |
| CPU rasterizer | **Hand-rolled** | `euc` is the only established crate and its last release is from 2021. Edge functions + z-buffer + Lambert is a few hundred lines. |

### 3MF crates considered

| Crate | Licence | Production (meshes in other parts) | Materials | Fuzzed | Verdict |
|---|---|---|---|---|---|
| `threemf` 0.8.1 (Fornjot) | 0BSD | ✗ (every part parsed as an unrelated model) | base only | ✗ | Too thin |
| `threemf2` 0.4.1 | MIT OR Apache-2.0 | ✓ | ✓ (unstable API) | ✗ | Best reference / A-B candidate; one developer |
| `lib3mf` 0.1.7 (telecos) | MIT | parses + validates, doesn't merge | ✓ full | ✓ nightly + Miri + conformance suites | Best tested, but young and mostly agent-written |
| `lib3mf-core` 0.4.0 | BSD-2-Clause | ✓ (+ Bambu config parsing) | ✓ | ✓ (7 targets) | Quiet since March |
| lib3mf 2.5.0 (official, C++) | BSD-2-Clause | ✓ | ✓ | not in OSS-Fuzz; 1 CVE (2021) | No Rust bindings; ~2.3 MB native |

### Ruled out, and why

- **Assimp (via `russimp`)** — `russimp` was archived 2025-08-12, and Assimp's CVE stream is still
  running: 35 published in 2025 and 48 so far in 2026, including a heap out-of-bounds write in
  the PLY importer. Never point it at hostile files.
- **macOS QuickLook (`QLThumbnailGenerator`)** — it **writes every thumbnail to a persistent
  system cache** (confirmed 2026-11-23 on macOS 27.2: ThumbnailsAgent logs "Adding image to
  cache" then writes `com.apple.QuickLook.thumbnailcache`). That is a viewing trace and violates
  the Second Directive. It also can't do 3MF.
- **ModelIO / SceneKit** — ModelIO imports STL/OBJ/PLY/USD but not 3MF/glTF; SceneKit is deprecated
  from macOS 26. Our own cross-platform path is needed for 3MF regardless.
- **Windows.Graphics.Printing3D** — the API is still documented, but the 3D Builder and 3D Viewer apps
  around it have left the Store (the last of them on 2026-07-01). Not a foundation to build on.

### Dependency hygiene this arc has to respect

- `quick-xml` < 0.41 carries RUSTSEC-2026-0194 (quadratic duplicate-attribute check) and
  RUSTSEC-2026-0195 (unbounded namespace allocation in `NsReader`) — both reachable from a hostile
  3MF. The 3MF parser must use ≥ 0.41. (Already in the lock at 0.30 / 0.37 / 0.39 through other
  dependencies; that is task #155.)
- `zip` 2.4.2 with `aes-crypto` (what `pb-source` and `pb-app-core` use today) carries
  RUSTSEC-2026-0545 (AES entries accepted without their HMAC when truncated or empty), which is
  fixed in ≥ 9.0. Tracked as #155.
- **`pb-mesh` is on `zip` 9.8, not the tree's 2.x, and must stay ≥ 4** (2026-11-23). Bambu Studio
  writes 3MFs whose central directory carries a ZIP64 extra field with a **wrong local-header
  offset** next to a correct 32-bit one. The spec says the ZIP64 value applies only to fields
  set to `0xFFFFFFFF`; zip 2.x used it anyway, failed the entry, retried for an earlier end
  record and reported the misleading `Could not find EOCD`. zip ≥ 4 (and `unzip`) read these
  files. Pinned by `bambu_style_stale_zip64_offsets_still_open`. `pb-source` has the same bug
  for any ZIP written this way, which is another reason for #155.

### Slicer 3MF layouts (for #152 and the thumbnail rung)

From each slicer's current source, 2026-11-23. Treat these as leads, and treat the corpus as the authority.

| | Bambu Studio / OrcaSlicer | PrusaSlicer 2.9 | Cura 5.x |
|---|---|---|---|
| Thumbnail in `_rels/.rels` (standard OPC thumbnail relationship) | ✓ → `/Metadata/plate_1.png` or a designer cover `/Auxiliaries/.thumbnails/thumbnail_3mf.png`; plus Bambu-specific `cover-thumbnail-middle` / `-small` types | ✓ → `/Metadata/thumbnail.png` | ✓ → `/Metadata/thumbnail.png` |
| Per-plate images | `Metadata/plate_N.png`, `plate_N_small.png` (128²), `plate_no_light_N.png`, `top_N.png`. ⚠ **`pick_N.png` is an object-ID picking render: never show it.** Sliced projects add `plate_N.gcode` + `plate_N.json` | — | — |
| Meshes | `3D/3dmodel.model` → Production components into `3D/Objects/*.model` | one `3D/3dmodel.model` (the 3.0 alphas split objects out) | `3D/3dmodel.model` |
| Filament colours | `Metadata/project_settings.config` (JSON, `filament_colour`); also `slice_info.config` | `Metadata/Slic3r_PE.config` (`; filament_colour = …`) | not found |
| Extruder per object | `Metadata/model_settings.config`: `<object>` / `<part>` → `<metadata key="extruder" value="N"/>` | `Metadata/Slic3r_PE_model.config`: `<volume firstid lastid>` ranges | `cura:extruder_nr` |
| Per-triangle paint | `paint_color="…"` on `<triangle>` | `slic3rpe:mmu_segmentation` | — |

The paint encoding (shared by both) is a reverse-nibble hex string that encodes a **recursive
subdivision** of the triangle: 2 bits give the number of split sides, 2 bits the special side,
and leaves carry a state (the filament index; 0 = the object's default extruder; escape
nibbles for ≥ 3). It can multiply the triangle count, so count the subdivisions against the
budget before expanding. ⚠ **Bambu Studio, OrcaSlicer and PrusaSlicer are AGPL-3.0.** Read
them to learn the format, then implement from a written description (this section): never
port or translate their code.

### Typical sizes (for budgets)

Thingi10K (9,997 Thingiverse models): median **4.6k** triangles (0.23 MB binary STL), p95 201k
(10 MB), p99 719k (36 MB), max 5.67M (284 MB). 54 models exceed 1M triangles. Modern sculpts and
scans run larger; MakerWorld reportedly warns at ~1M triangles (unverified). Binary STL = 84 +
50 bytes per triangle.

### Formats for #154

| Format | Candidate | Note |
|---|---|---|
| glTF / GLB | `gltf` 1.4.1 (MIT OR Apache-2.0) | Parse with `Gltf::from_slice`. **Never** use `import`, which follows external URIs to disk (the path-traversal class Assimp keeps getting CVEs for); external buffers only through the sibling-file seam. Not fuzzed; no release since 2024-05. |
| PLY | `ply-rs-bw` 4.0.1 (MIT) | Maintained fork of the dead `ply-rs`; no `unsafe`; its CI fuzzes. |
| OFF | `off-rs` 2.0.0 (MIT OR Apache-2.0), or hand-roll | Fuzzed; the format is trivial. |
| AMF | hand-roll | XML, sometimes zipped; nothing established. |
| Collada | `dae-parser` 0.11 or `mesh-loader` | `dae-parser` is not fuzzed. |
| FBX | `ufbx` 0.11.5 bindings (MIT OR Unlicense, C via FFI) | Heavily fuzzed upstream (AFL + structured). Viable, not just research. |
| USD / USDZ | `openusd` 0.9.0 (MIT, pure Rust) | Very active, but no fuzzing and 14 `unsafe` sites, and `.usdc` is a big attack surface. |
| STEP / IGES | **`monstertruck` 0.4.3 (Apache-2.0), chosen 2026-12-01.** Also weighed: foxtrot (Formlabs; MIT/Apache, git only, untouched since 2021), `truck-stepio` 0.3 (monstertruck's upstream, no release since 2024), OpenCascade 8.0.2 (LGPL-2.1 + exception) | Verdict from a 35-file run (NIST's PMI test parts from several commercial CAD tools, plus two OpenCASCADE exports): monstertruck meshed 32, foxtrot 31, and foxtrot dropped faces and scattered two assemblies. OCCT would be LGPL, dynamic-only, and a C++ build on three platforms, for no visible gain. monstertruck-io also reads IGES (via cadmpeg), not wired. |

## Architecture — where the code goes

Per `docs/where-code-goes.md`, first match wins:

1. **New crate `pb-mesh`** (pure: bytes in, no `std::fs`, no GPU, no `cfg`). It is a new
   crate rather than more of `pb-decode` because three crates consume it — `pb-decode` (the
   still), `pb-render` (GPU buffers, phase 2) and `pb-app-core` (the camera session) — and
   because the crate boundary *is* the A/B seam (parser choice, rasterizer choice). Holds:
   - `mesh.rs` — the canonical `Model`: positions (`f32`), triangle indices (`u32`), optional
     per-triangle colour, objects + build transforms resolved, bounding box, units, a
     `ModelFacts` block for the panel. One representation every format lowers to.
   - `budget.rs` — refuse-before-reserve pre-flight: triangle count from the STL header,
     uncompressed part sizes from the 3MF ZIP directory, a cap on triangles and bytes.
   - `stl.rs`, `obj.rs`, `threemf/` (`opc.rs`, `model.rs`, `materials.rs`, `production.rs`,
     later `slicer.rs` for #152).
   - `camera.rs` — auto-framing, orbit/turntable/dolly math (pure, property-tested; phase 2
     reuses it).
   - `raster.rs` — the CPU rasterizer behind a `MeshRasterizer` trait (so a GPU offscreen
     still can be A/B'd against it later).
2. **`pb-decode::model`** — `ModelDecoder: ImageDecoder`, routed **by extension** in
   `decode_named_bytes_inner` beside SVG/RAW/TGA (none of these formats has a usable magic
   sniff: 3MF is a ZIP, STL/OBJ are arbitrary text or bytes). Calls `pb-mesh` parse +
   render, hands RGBA8 to `common::finalize`, inside `catch_panics`. Extensions go into
   `is_supported_extension`, which automatically makes the **scanner and archive indexing**
   pick them up (`scan::is_supported_archive_entry` is `is_supported_extension ∪ video`).
3. **No new `LibraryItemKind` in phase 1.** A model is `LibraryItemKind::Image`. This is the
   cheap, safe choice: every `Image` guard already reads bytes, which a model needs, and no
   exhaustive match grows a fourth arm. Phase 2 marks a decoded model the way animation is
   marked today (`DecodedImage::animated` → play-hint pill), with a capability flag rather
   than a new kind — see *Owner decisions* D1.
4. **`AppCore` touch points (phase 1):** `full_res_eligible` must exclude models (like SVG
   they are rasterized per viewport — there is no geometry-independent "original"); the
   Info/Details panel facts (`meta.rs` / `media_details.rs`). Phase 2 adds a real subsystem:
   `model_session.rs` (camera state, input routing while live, mesh retention) **plus** its
   `app_core_impl/model.rs` concern file in the same commit (the two-halves rule).
5. **Shells:** picker filters (`pb-app` `IMAGE_FILTER_EXTS` → a "3D models" group; the Mac
   open panel), `packaging/macos/Info-swift-host.plist` document types (`Alternate` rank;
   STL/OBJ/PLY/USDZ have system UTIs, 3MF needs `UTImportedTypeDeclarations`), Windows
   `default_app.rs` `OpenWithProgids` only. Phase 2: gesture wiring on both shells.

## Rendering the still (phase 1)

- **CPU rasterizer on the decode pool first.** It fits the `ImageDecoder` seam with zero new
  plumbing — the prefetch ring, cancellation, thumbnails strip, Export, Copy, Describe and
  archive entries all work unchanged — it is deterministic (golden images need no GPU), and
  the pool renders N models in parallel. A GPU offscreen render is faster per mesh but needs
  the device on decode workers and either a readback or a new resident-texture hand-off; it
  goes behind `MeshRasterizer` as the A/B alternative if the corpus p95 says the CPU path
  can't keep up. (`pb-render` already does headless offscreen renders for golden tests, so
  the alternative is not exotic.) The 2026-11-23 research argued for GPU-first on exactly
  that basis. We start on the CPU anyway: `pb-decode` stays GPU-free, still renders don't
  contend with the presenter's queue mid-blaze, and goldens stay deterministic. The
  measurement in #151.5 settles it.
- **Fast path:** flat shading means one colour per triangle — the inner loop writes a
  constant colour + depth, no per-pixel lighting. Transform all vertices once, back-face cull
  only when the mesh is known closed (two-sided otherwise), half-space rasterization with
  bounding boxes, then tile-parallel with `rayon` if one thread measures too slow.
  Estimates to verify, not facts: ~1M triangles in tens of ms at display fit.
- **Look:** recompute face normals (STL's stored normals are frequently wrong); a key + fill
  light plus ambient, gamma-correct; **transparent background** so the viewer's own backdrop
  shows, like a transparent PNG. Colour: 3MF material colours when present, else a default
  material (D3).
- **Antialiasing rides the refinement ladder.** At a 7680-wide fit, 2× supersampling is a
  15360×4320 buffer (~0.5 GB colour + depth), far too slow for a blaze frame. So the *fit*
  rung renders at 1× (hard edges, fast), and parking lets a *refined* rung re-render
  supersampled, downscaled through the existing Lanczos `finalize`, with the supersample
  factor capped by a pixel budget. That is the same "blaze shows what's ready, parking lets
  the ladder finish" contract every other format follows.
- **Camera:** a 3/4 view from front-right-above, mild perspective, auto-framed to the bounding
  sphere of everything in the build. **Up axis per format:** Z-up for STL / 3MF / AMF (3MF's
  spec mandates it; printing convention for STL), Y-up for OBJ / glTF (glTF's spec; OBJ
  convention). The aspect ratio of the rendered picture follows the framed silhouette, so a
  long thin part isn't letterboxed in a square.
- **Size semantics:** like SVG, `orig_width/orig_height` are the render size; zooming a still
  in phase 1 magnifies the fit render (honest, slightly soft — phase 2's dolly is the real
  zoom).

## Live 3D (phase 2, #153)

- **Renderer:** a mesh pass in `pb-render` — vertex/index buffers, `Depth32Float`, 4× MSAA —
  drawing into the existing fp16 scRGB intermediate, so the present / tone-map / HDR path is
  unchanged. Flat shading from screen-space derivatives (`dpdx`/`dpdy` cross product) means
  an indexed mesh with no per-face vertex duplication. Shading constants are **shared with the
  CPU rasterizer** and pinned by a parity golden test (CPU still vs GPU frame at the default
  camera, nv-flip tolerance), so the hand-off from still to live doesn't visibly jump.
- **Session:** `ModelSession` in `pb-app-core` owns the camera and routes `CoreEvent`s while
  live (pointer drag → orbit, scroll/pinch → dolly-to-cursor, secondary/modifier drag → pan),
  emits draw effects only when the camera changes (no idle 120 Hz loop), and ends on any nav
  input. Camera math lives in `pb-mesh::camera`.
- **Anticipate:** on park, upload the retained mesh to the GPU under a VRAM budget
  (refuse-before-reserve; over budget → stay a still with an honest toast). Both shells
  already forward pointer, scroll and pinch events to the core.
- **Interop:** Copy / Export / Describe of a live model capture the *current view* — the
  `frame_capture.rs` "which frame?" question gains a third answer.

## Details that bite

- **3MF is a ZIP, and must never become an archive door.** Today `archive_kind` is
  extension-only, so `.3mf` is safe — pin it with a test (`archive_kind("x.3mf") == None`,
  `classify_library_file` → `Image`) so nobody "improves" door detection into a magic sniff.
- **`full_res_eligible`** keeps an "original" for every `Image` except SVG and RAW; a model
  must be excluded the same way. (Aside: it matches `"svg"` but not `"svgz"`, a small
  existing inconsistency worth fixing at the same time.)
- **The thumbnail jump.** A slicer's embedded plate PNG is a perfect blaze-mode face *and*
  thumbnail-strip tile, but it is a different camera, lighting and colour from our render, so
  refining from it to our render visibly jumps. See D2. Find it through the standard OPC
  thumbnail relationship in `_rels/.rels` (every slicer declares one), not by guessing
  paths, and never show Bambu's `pick_N.png` (an object-ID render, not a picture).
- **OBJ polygons:** `tobj`'s built-in triangulation is fan-only, so concave faces render wrong
  unless we ear-clip them ourselves.
- **AGPL slicers:** the slicer formats are learned from AGPL-3.0 source code. Implement them from
  the written notes in *Libraries*; never port the code.
- **`.gcode.3mf`** (Bambu "sliced" projects) can carry plate thumbnails and G-code with little
  or no mesh — show the thumbnail, say so in the panel, don't error.
- **OBJ `mtllib`** references a sibling file; the decoder sees only bytes + a name. Phase 1
  ignores materials it can't reach (default material), and #154 adds a sibling-lookup seam
  (the same shape as subtitle sidecars: a list of sibling names, works for folders *and*
  archives).
- **Hostile input:** component recursion and cycles (depth limit + visited set), indices out
  of range, NaN/Inf vertices (would poison the bounding box and the camera), ZIP bombs (cap
  inflated part sizes the way `svg.rs` caps SVGZ), triangle counts that lie. Every parser gets
  a `cargo-fuzz` target in `fuzz/` before it ships.
- **Huge files:** 3MF parse is XML-bound. Stream it (`quick-xml` reader), don't build a DOM,
  and check the cancel flag every N elements so a nav input abandons a 100 MB parse.
- **Units:** STL and OBJ are unitless (assume mm and say "units" in the panel when unknown);
  3MF declares units.

## Privacy

Nothing new on disk: parse and render are RAM-only like every decode, the retained mesh
(phase 2) is a RAM/VRAM cache with a budget that dies with the process, and the no-trace test
gets a model fixture. **Never use macOS QuickLook thumbnailing** for 3D files: it was
confirmed to write every thumbnail into the system's persistent QuickLook cache (see
*Libraries → Ruled out*). Rendering is ours, end to end.

## Licensing

Pure-Rust parsers only (MIT / Apache / BSD class) for #151–#153, audited into
`THIRD-PARTY-NOTICES.md` as they land. No Assimp (see Libraries). `ufbx` (#154) would be the first
C dependency of the arc; it is permissive, so that is a build-risk question, not a licence one.
STEP via OpenCascade would be LGPL (dynamic linking only) and a large native dependency: a
separate decision, not part of this arc. Slicer source code is AGPL-3.0, so read it but never
port it.

## Tests (TDD — write first)

- **Parsers:** tiny hand-written fixtures in-tree (ASCII + binary STL, OBJ with quads and
  negative indices, 3MF core / production / materials / multi-item transforms / units), plus
  property tests: no parser panics on arbitrary bytes, a framed camera contains the whole
  bounding box, a resolved component tree never exceeds the depth limit.
- **Rasterizer:** golden images (nv-flip, as `pb-render` does) for a cube, a sphere, a
  coloured 3MF, a degenerate mesh; deterministic across platforms.
- **Integration:** a model in a folder and in a ZIP scans and decodes; `.3mf` is never a
  door; the no-trace test with a model in the sandbox; panic-safety through `catch_panics`.
- **Conformance:** run the 3MF Consortium's positive / negative conformance suites from a local
  checkout (vendor files into the repo only if their licence allows it).
- **Fuzz:** one `cargo-fuzz` target per parser.
- **Corpus** (local only — the repo is public; paths go in `.taskmaster/local/notes.md`): real
  Printables/Thingiverse STLs, a Bambu Studio project 3MF (multi-plate, painted), an Orca and
  a PrusaSlicer 3MF, a `.gcode.3mf`, a 1M+ triangle stress mesh.

## Owner decisions (2026-11-23)

- **D1 — phase 2 entry: direct manipulation.** On a parked model a drag simply starts
  orbiting (the GPU mesh is already resident); `P` is the keyboard way in; the play-hint pill
  reads "3D". Nav keys always leave.
- **D2 — embedded slicer thumbnails: thumbnail strip + fallback.** Use them for the thumbnail
  strip and as the fallback (no mesh, over budget), and for the blaze-mode preview rung **only**
  when our render of that file is measurably slow (e.g. big 3MFs). Otherwise go straight to our
  render, so the picture doesn't change composition under the user.
- **D3 — default material colour: neutral grey.** 3MF colours are always honoured. A
  user-chosen default colour may come later (a Settings option, not in phase 1).
- **D4 — models load by default.** No "Show 3D models" toggle in phase 1: STL / OBJ / 3MF in a
  folder are simply part of the deck. A toggle (mirroring *Show Archives*) stays a possible
  later addition if photo folders with stray STLs turn out to annoy.
- **D5 — file associations: alternate handler only.** Register as an *alternate* handler on both
  platforms (Open With), never the default: a slicer owns `.3mf`.

## Handoff

### 2026-12-19 — Mac toolbar drags across displays (#164.5, Rowan)

- The hit-test exclusion in `d49373c7` fixed the orbit but made AppKit
  reposition the window during a drag across displays. Reproduced with
  Rectangle closed. A single-screen drag missed this regression.
- Keep the full-size canvas in the native hit path. At mouse-down, use the
  window's `contentLayoutRect` to decide whether to forward the entire
  gesture to the viewer. Recheck a drag in each direction across a display
  boundary with a settled model, then orbit from just below the toolbar
  into it. The first gesture should move only the window, the second only
  the model.

### 2026-12-18 — Mac toolbar drags and 3D models (#164.5, Rowan)

- **Cause.** The full-size Metal view under the glass toolbar accepted a press in
  empty toolbar space while AppKit moved the window. As the window caught up
  with the pointer the model turned back, sometimes with a throw on release.
  Moving the window programmatically missed the bug. Start a real drag in the gap
  between the title and the controls.
- **Fix in `d49373c7`.** The canvas leaves hits above the top of
  `contentLayoutRect` to AppKit. A drag that starts on the canvas can continue
  across that boundary. No change to model controls or rendering.
- **Verified on macOS 27.** Turned an asymmetric STL, let it settle, dragged
  the toolbar in both axes and compared the 920 × 668 canvas below it with
  the settled view. Before the fix, 25 of 27 captures differed and the final
  pose changed. In both debug and release builds after the fix, all 27
  and the final pose matched exactly. On the release build I also started a
  drag just below the bar and continued across it. The model kept turning and
  the window stayed put. The Mac host tests cover the toolbar boundary and
  borderless mode.
- **Scope.** Swift host only. No Windows or Linux follow-up.

### 2026-12-11 — 0.7.0 on Windows: tipping, the 1:1 hand-off, lighting (Windows session, recorded by the Mac session)

The Windows session's results for the runtime checks the two 2026-12-09 entries below asked
for, sent across and written up here while it kept off `main` during the release.

- **Verified (Windows 11 x64, RTX 5090, DX12; release build of v0.7.0 `41c79c6c` with the ship
  features; the owner on screen):**
  - Alt+drag up or down tips the model, "just like the mac".
  - After an Alt+drag the next keys still reach the viewer: the menu bar doesn't take focus.
    That answers the 2026-11-26 ⚠ (Alt pressed and released activating the menu bar) for this
    gesture; no need for Ctrl+drag on Windows.
  - A tipped model is lit properly, underside included, so the appended `sky` uniform lines up
    on DX12.
  - Turning an STL from a 1:1 still (`0`) doesn't jump, and turning from Fit is unchanged. The
    owner first saw a jump, but in an old 0.6.0 copy without the fix; 0.7.0 doesn't.
  - Code read (Windows session): `gpu.rs` passes `content_top_inset` to `mesh.draw`, so the
    mesh is drawn in the same box below the top inset that the core's `live_viewport` and the
    still's placement use.
- **Not verified:** turning from a zoomed, panned, Crop-to-Fill or rotated still on Windows
  (only 1:1 was tried; the same `frame_as_shown` path, covered by the core tests); a `.dwg` on
  Windows (no sample to hand), so the 2026-12-03 entry's Windows line stays open; Linux.
- **Cross-platform debt:** struck from Windows' side — the Windows lines of the two 2026-12-09
  entries below. Still owed: DWG at runtime on Windows (2026-12-03 entry).

### 2026-12-09 (latest) — Option+up/down tips the model itself (Mac session)

- **Owner report:** with one-finger drags (so not stray trackpad twists, which they ruled out)
  they often "can't move the object any further in a direction", or a drag up/down "moves it
  kinda on a weird angle"; asked to revisit the 2026-12-02 suggestion as an escape hatch. The
  first is the turntable's pole stop (`MAX_ELEVATION`). The second wasn't diagnosed. A guess
  for later: after zooming towards a spot, the orbit still pivots on the model's centre, which
  can be off to the side, so the visible part swings in an arc.
- **Built:** `LiveView.tilt`, a unit quaternion turning the model about its centre.
  `tip_by_drag(dy)` turns it about the rolled camera's right axis at the orbit's rate (down
  brings the screen-top towards you), with no limit; the turntable and `P` still go round world
  Z, so whatever now points up is the spin axis. `reset`/`is_home`/`keep_camera_of` cover it.
  Option+drag (`live_model_option_drag`, was `live_model_roll_drag`) rolls by dx and tips by dy;
  still never thrown.
- **How it's drawn:** the tilt goes into `view_proj` as a model matrix, and `LiveFrame`'s eye,
  key and fill are handed over in the vertices' space (turned back by Rᵀ), plus a new
  `sky_dir` (world up in that space). The shader's sky term became `dot(n, u.sky.xyz)` (new
  `sky` uniform, appended), and the CPU raster's `Lights` gained `sky`; the still passes +Z, so
  stills and untipped views are unchanged. No per-vertex transform anywhere.
- **Verified:** pb-mesh (a quarter tip brings the screen-top straight at you, no stop, a full
  turn returns home, reset/keep; a tipped render equals the same model with its vertices turned,
  pixel for pixel, and fails if the sky or key light isn't turned back), pb-render on Metal (the
  sky comes from the frame), pb-app-core (vertical Option+drag tips, keeps going, never thrown,
  Fit restores), all suites, clippy, Windows clippy cross-check.
- **Not verified:** in the running app by me (the owner tries it); ~~Windows at runtime, where
  Alt+drag may also leave the menu bar focused (the 2026-11-26 ⚠ still applies)~~ — passed on
  Windows in 0.7.0, menu bar untouched (2026-12-11 entry).
- **Owner, after trying it:** "This seems to be a good enhancement." Lighting stays fixed to the
  viewpoint for turns and tips alike (offered world-fixed lights; declined): "the point of
  this isn't to provide a realistic VR experience, but to examine a model". Don't re-offer.

### 2026-12-09 (later) — the live view starts where the still is shown (Mac session)

- **Owner report:** a 3MF "shows at one size, but when I start moving it around, it expands
  considerably", on every 3MF and window size tried; pressing `8` cured it. Cause: the app was
  at Original 1:1 (a scale mode is global and sticks across files; `0` and the two-finger
  double-tap toggle it). There a model's still is its nominal 2048 px render at its own size,
  while `LiveView` always started at home, framed to fit. Crop to Fill, a zoomed or panned
  still, and a rotated one (`R`) jumped the same way. The hand-off rule held only in Fit.
- **Fix:** `LiveView::frame_as_shown(rect, quarter_turns, viewport)` sets zoom, centre and roll
  so the home silhouette lands on the still's picture as placed (the picture is the padded
  silhouette, cropped and centred, so its scale and centre say where the model is). The core
  calls it in `live_model_apply` when the view goes active, with the renderer's `image_size`
  through `view.placement` in the live viewport. A Fit still (within a pixel, unturned) leaves
  the view exactly at home, so Fit behaves as before. Reset still means home (Fit); `8`/`9`/`0`
  over a live view still only put the still back, mode unchanged.
- **Verified:** pb-mesh tests (pixel coverage of a lopsided cube, CPU `render_view` vs the still
  drawn shown-and-turned, all four quarter turns; fails with the roll reversed), a pb-app-core
  test through the renderer double (Fit stays home, Original matches the 2048 still's size, R90
  leaves home; fails without the wiring). The framing math on the owner's coupon 3MF matched to
  the pixel in four window shapes before the fix too, which is how Fit was ruled out.
  Windows clippy cross-check of pb-app clean. In the Mac app (test copy, release build): `0`
  reproduced the owner's state (the still at 1:1, clearly smaller than Fit), but the turn that
  followed never reached the copy (a stray key opened Export mode instead; the copy was killed),
  so the hand-off itself was not seen live.
- **Not verified:** ~~the turn from a 1:1 still in the running app (the owner can try it in the
  next build: `0`, then drag)~~ — the owner tried it on the Mac the same day ("Fantastic, it
  works"); ~~Windows~~ (1:1 passed in 0.7.0, 2026-12-11 entry; zoomed or rotated stills not
  tried there) and Linux at runtime (shared core code, the winit shell gets it without
  changes).

### 2026-12-09 — .scad in Open With; what Alternate rank really guarantees (Mac session)

- **Fix:** `.scad` was in both Open panels but in neither shell's file-type registration, so no
  Open With. Now: a `CFBundleDocumentTypes` entry claiming the `scad` extension (Viewer,
  Alternate) in `Info-swift-host.plist`, and `.scad` in `default_app.rs` `MODEL_EXTS`.
- **Verified (macOS 27.2):** built with `build-swift-host.sh`, registered with `lsregister -f`:
  `NSWorkspace.urlsForApplications(toOpen:)` lists Blaze Viewer for a `.scad` file. The dev
  build was unregistered afterwards.
- **Not verified:** Windows. After an install (or the hook re-registering), Explorer's Open With
  for a `.scad` should list Blaze Viewer, and must not make it the default.
- **Finding: rank only decides among apps that have been opened.** A clean two-app test (signed
  stubs; LaunchServices ignores apps under a temp dir, so they ran from `target/`): once both
  apps had been opened, the Default-rank claim beat the Alternate one in every combination (by
  extension, extension vs imported UTI, with `LSIsAppleDefaultForType`). An app that has
  **never been opened** (still quarantined, `launch-disabled` in `lsregister -dump`) is passed
  over for the default whatever its rank, though it stays in Open With. Opening the stub once
  made it win immediately.
- **What that means on the owner's Mac:** OpenSCAD and Affinity Designer 2 were never opened
  (quarantine `0181`), so Blaze Viewer is the default for `.scad` (dev build) and `.dxf` (over
  OpenSCAD's Default claim) and, with the unreleased claim, `.dwg` (over Affinity). Opening each
  app once should hand its types back; the stub test says so, the real apps weren't tried.
  (`.step` has no other claimant here, FreeCAD included, so Blaze being its default is just the
  only candidate.) **Separately, `.3mf`
  is a real tie:** Bambu Studio (opened) claims `.3mf` at Alternate too, and Blaze won it.
- **Owner decision (2026-12-09):** Blaze Viewer winning the default is fine: "I'm okay for Blaze
  to win. If I'm quickly opening a file, Blaze is way better anyways." Nothing to fix for the
  `.3mf` tie or the never-opened cases. The ranks stay Alternate (D5's claim stands: Blaze never
  *asks* to be the default); it is only no longer a defect when LaunchServices picks it anyway.
- **Correction:** an imported `org.openscad.scad` was tried first and dropped. It wasn't the
  cause of Blaze becoming the default (the never-opened OpenSCAD was), but an extension claim
  keeps working if OpenSCAD ever declares its own UTI, and changes nothing for other apps.

### 2026-12-03 — DWG drawings through acadrust, task #169.6 (Mac session)

- **Decision (supersedes "DXF yes, DWG no" below):** the owner chose to bundle acadrust for DWG
  ("tell the CAD agent to bundle acadrust, then. Seems like it's not as expensive after all, I
  suppose."), weighing the measured ~1.9 MB against the DMG and a 2027 public release. No GPL,
  no add-on system, no relicensing. cadkit-dwg / cadrender-dwg were not tried: weeks old, few
  users. The spike that made the numbers is in `spikes/dwg-reader/` (parse harness, size pair,
  the LibreDWG test-set fetch).
- **Shape:** `pb-decode/src/dxf/dwg.rs`. acadrust 0.6.9 (MPL-2.0, pinned `=`, no default
  features, so no rayon inside a pool worker) reads the DWG with failsafe on, a 1 GiB
  decompression cap and no round-trip bytes, and writes **binary DXF in RAM**; `dxf::open`
  reads that like any DXF (`dxf::Format { Dxf, Dwg }`, codec "DWG"). So DWG and DXF share one
  drawing path, and sharp zoom (`VectorPicture`), Export and the corpus test take DWGs as is.
  Binary over text: ~40% quicker to write, 2.7x the DWG's size instead of 4.7x, and all 103
  drawn test DWGs came out pixel-identical either way. Errors with nothing read is "the file is
  damaged: nothing in it could be read", not "empty".
- **Saved pictures:** `dwg::preview` reads the BMP/PNG AutoCAD saves (the header's preview seeker
  at 0x0D, acadrust's `parse_preview`, no drawing parse; <0.2 ms). 112 of the 131 test DWGs carry
  one, mostly ~256x100. A DWG of **1 MB or more** returns it for a preview request (`is_preview`,
  so the app sharpens on landing and the first frame never waits on the full read); smaller ones
  are drawn straight away (p95 5 ms), where a blurred thumbnail first would only flash. A DWG with
  nothing we draw (only 3D solids, say) shows it for good, codec "DWG (saved preview)": the test
  set's 3D files show AutoCAD's shaded view that way. Sharp zoom skips an item while
  `preview_resident` (a redraw wouldn't line up with a thumbnail).
- **Fidelity:**
  - 103 of 131 test DWGs draw (R13 to 2018, p50 2.0 ms, p95 5.3 ms, max 75 ms at 1600x1200, the
    47k-entity `Dynblocks`). The 28 that don't are the same fixtures that are empty as DXF:
    points, rays, XLINEs, MLINEs, 3D solids, underlays, unused blocks.
  - **DWG vs LibreDWG's DXF of the same drawing**, both drawn by us: 42 pairs, 40 pixel-identical,
    one off by 0.01% (2010/Leader, a leader's end), and Helix (below).
  - **vs AutoCAD's own JPGs** (15 drawings x 5 versions): arc, circle, ellipse, line, polygon,
    polyline, spline, donut and text match; each drawing renders the same across versions. Not
    drawn: RAY, XLINE, MLINE, a lone POINT (known DXF limits). AutoCAD's JPG of the 3D polyline is
    an isometric view; ours is the plan.
  - **A real DXF bug found on the way, fixed for both formats:** HELIX read its `AcDbHelix`
    subclass (axis point 10, start 11, radius 40, turns 41) as one more control point, fit point,
    knot and weight, so helixes were lumpy with a line to the axis. Now only the spline part is
    read; it matches AutoCAD's JPG (`a_helix_reads_as_its_spline_alone`).
- **Robustness:** no panics in 131 DWGs whole and cut at 30/60/90% (strict and failsafe), nor in
  13,100 random corruptions (byte flips, overwritten ranges, cuts, splices) run through
  `pb_decode::fuzz_drawing` with no panic guard; slowest 77 ms. New cargo-fuzz target
  `drawing_open` (not run: cargo-fuzz isn't installed on this Mac; run it on the Linux side, seeded
  with `spikes/dwg-reader/fetch-corpus.sh`).
- **Size, measured in the app** (release build with bundled FFmpeg, against 0.6.0's own build,
  aef8a47b): the app binary 44.1 → 50.1 MB (+6.0 MB), the installed app 63.4 → 69.3 MB (+5.8 MB),
  and a UDZO disk image of it, as the DMG is made, 28.6 → 31.2 MB (**+2.6 MB**). **Correction to
  the 1.9 MB quoted on 2026-12-01 and in the decision:** the standalone pair linked only acadrust's
  reader; its DXF writer adds 1.45 MB unpacked / 0.6 MB compressed on its own (reader + writer in
  the pair: +5.5 MB / +2.5 MB, matching the app). Two levers, both declined by the owner on
  2026-12-03 (the size is acceptable as it is), so don't re-offer them unprompted: acadrust at
  `opt-level = "z"` (a `[profile.release.package.acadrust]` override) saves ~0.48 MB compressed but
  reads ~30% slower; an adapter from acadrust's entities straight to `read::Drawing` would drop the
  writer (~0.6 MB, and the write+re-read time, 36 ms of the 2 MB file's 75 ms) at the cost of a
  second reader to keep faithful.
- **Wiring:** `is_supported_extension` + vector extensions + export (backend "acadrust"), pb-app
  picker filter, Windows Open With (`.dwg` on the Drawing ProgId, never default), Mac open panel
  and `Info-swift-host.plist` (`com.autodesk.dwg` imported, Alternate rank).
  THIRD-PARTY-NOTICES + `licenses/acadrust-*` (MPL-2.0 text, and its notices file with
  ACadSharp's MIT notice).
- **Verified:** pb-decode 371 (8 new DWG/helix tests), pb-app-core 1227; clippy (also with
  `fuzz-internals`); Windows clippy cross-check of pb-app. Mac app (that build, a separate test
  copy, `last_folder` restored after): a folder of six test DWGs lists all six; the 2 MB
  `Dynblocks` opens drawn in full, dashed line types and all; the solid-only `Cone` shows its
  saved picture (184x84, scaled up); back to `Dynblocks`, drawn again. Not exercised live: zoom
  (the injected `=` didn't land) and the Details codec row (both covered by unit tests).
- **Not verified:** Windows at runtime (Open With for `.dwg`, drawing, the saved-picture path);
  Linux. A DWG from real work: the owner has none yet, and the test set is LibreDWG's fixtures
  plus a few real drawings.
- **Follow-ups (in #169.4):** paper-space layouts drawn through their viewports (`gh44-error` and
  `example_2018` were saved on a sheet; AutoCAD would open there, we show model space); MLINE (walls
  in architectural DWGs); CJK text; ACIS solids (the saved picture covers the solid-only case).
- **Cross-platform debt:** the Windows runtime check above.

### 2026-12-02 (late) — 3e98103b's live-view refresh, verified on Windows (Windows session)

Release build of `3e98103b`, OpenSCAD 2026.11.30 via `PB_OPENSCAD`, a private test copy. The
turned-view refresh this session reported now holds: turned and tilted to look up at the
underside, then the design edited, the rebuilt model appears at that same camera (not the
still's framing), and a nudge afterwards doesn't jump. The widened block no longer clips on the
diagonal. Workspace clippy clean; pb-app-core 1232 and pb-mesh 78 with OpenSCAD present, the
new `a_refresh_keeps_the_turned_live_view_on_screen` and `a_failed_rebuild_takes_the_live_view_down`
included. Strike the #171.8 camera gap from the entry below.

### 2026-12-02 (later still) — the Windows #171.8 live-view findings, fixed (Mac session)

- **Cause confirmed as the Windows session suspected.** Every photo present hides the mesh, and
  `draw()` puts it back only when the live view is ready for the current content generation.
  `refresh_scad_design` bumped the generation, presented the new still (`load_current_sync`),
  and only then carried the ready model into the new generation. So the draw inside the present
  found nothing to put back, and when the reloaded model landed (`poll_live_model`'s
  `replacing` branch) nothing drew. **Fix:** carry the ready model before the present, and draw
  when a replacing model lands. The watcher now reports whether the rebuild built
  (`Rebuilt::built`); a broken one takes the live view down before the present, so the old
  model never sits over the error.
- **The test missed it because the test renderer did:** `MeshRecorder::set_image` didn't hide
  the mesh as the real renderer's does (`hide_mesh` on every present). It does now, and
  `a_refresh_keeps_the_turned_live_view_on_screen` checks what the renderer shows through a real
  `refresh_scad_design` (it failed before the fix, as on Windows).
  `a_failed_rebuild_takes_the_live_view_down` covers the broken case.
- **Near-plane clip:** `keep_camera_of` kept the old model's bounding radius, which sets the depth
  range. It now grows the radius to enclose the new model about the kept target, which changes
  nothing on screen. The pb-mesh test checks every corner of a 3x rebuild against the depth range
  (it failed before the fix).
- **Not verified:** on screen in either app. **Windows:** please re-run the turned-view refresh.

### 2026-12-02 (later) — #171.7, #171.8, #171.9 on Windows (Windows session)

Release build of `52b6cff5`, the official OpenSCAD 2026.11.30 snapshot via `PB_OPENSCAD`, a private
test copy. CI's x64 steps green at `52b6cff5`.

- **#171.7 works:** a parts file (`module bracket(w = 30)` and nothing drawn) previews
  `bracket()`, codec "OpenSCAD (module preview)"; a file whose only module needs an argument has
  no "- decode error" in its title and Details shows the Note ("its modules need arguments, such
  as spacer()"). The winit canvas stays black for it, as for any failure (#166.1: there is no
  card on Windows to turn into "Nothing to Show"). A failing `assert` is still an error.
- **#171.8 rebuilds work, the camera is the gap:** editing the design, then a file it `use`s,
  rebuilt it within the 4 s wait each time; a syntax error showed as a decode error with
  OpenSCAD's reason; restoring the file brought it back. **But a turned live view doesn't stay on
  screen through the refresh:** the new still appears at the default framing, and the first
  nudge afterwards jumps to the kept camera. The likely cause: `refresh_scad_design` presents
  the new still (`load_current_sync`), which hides the mesh, and when the reloaded model lands
  (`live_model.rs`, the `replacing` branch) nothing redraws the live view. The unit test checks
  core state (`active`, a frame), not what the renderer shows. Shared code, so probably the Mac
  too. Also, with the kept camera a bigger rebuilt model can cross the near plane: a corner of
  the widened block drew clipped on the diagonal.
- **#171.9 works:** the "OpenSCAD cut color" row sits under "3D model color", and a new colour
  repaints the spinning live view at once.
- **Fixed here (`1c4676f5`): the egui colour rows were reading sRGB as linear RGB.** Letterbox
  (both), 3D model and OpenSCAD cut colour went through `color_edit_button_rgb` (linear), so every
  swatch showed paler (OpenSCAD's `#9dcb51` as 206,231,153) and picks saved darker (a picked
  250,127,60 saved 244,54,12). Pre-existing for three of the rows since #46 / #153. The draft
  holds sRGB bytes now (`color_edit_button_srgb`, as the accent row did); verified by sampling
  the swatches and a pick. The Mac's colour wells are native and unaffected.

### 2026-12-02 (later) — cut faces get their own colour setting, #171 (Mac session)

The Windows entry's green-cut-faces bug. Owner: "I thought the screen cuts were on purpose…
we could allow that to be an option like the main color is… I might choose red." So the green is
now a setting, not a bug fix: **OpenSCAD cut color**, defaulting to OpenSCAD's own `#9dcb51`.

- **How:** `pb-mesh::Model::paint` reads a triangle's colour as `Paint::Model` (none, or
  `DEFAULT_COLOR` in a partly coloured model), `Paint::Cut` (`OPENSCAD_CUT_COLOR` in an OFF model)
  or `Paint::Rgb`, and a `Palette { model, cut }` turns it into sRGB. The CPU still and Export
  view go through it (`RenderOptions::palette`, pb-decode's process-wide `set_model_cut_color`,
  same look generation as the model colour). The live view flags corners by alpha (0 model,
  128 cut, 255 own) with a second uniform, so a new cut colour never re-uploads the mesh.
  `Settings::model_cut_color`; a change re-renders the model stills exactly as a model colour
  change does.
- **Also fixed:** a partly coloured model's uncoloured faces always drew `DEFAULT_COLOR` grey,
  ignoring the 3D model color setting. Every OpenSCAD design with a `difference()` is partly
  coloured (the cuts), so the setting never reached them; partly coloured 3MFs and OBJs had the
  same gap. They now take the setting. Side effect: a file that colours a face exactly
  `#c8ccd2` reads as uncoloured.
- **Verified (macOS):** new tests in pb-mesh (paint, raster cut/partly coloured), pb-render (cut
  corners on the GPU, Metal), pb-decode (cut colour moves the look generation), pb-app-core (a
  new cut colour keeps the live view, stales the stills, reaches the frame), pb-mac-ffi (form
  round trip); clippy; Windows clippy cross-check (compile only). A real OpenSCAD build of a
  bored block rendered with default, red, and blue-model + red-cut palettes: correct by eye. The
  Mac app builds.
- **Not verified:** either app at runtime: the two Settings rows (Mac `ColorPicker`, egui
  `color_edit_button_rgb`) and a live view repainting as the colour changes.

### 2026-12-02 — STEP, DXF, sharp zoom and OpenSCAD on Windows (Windows session)

The Windows runtime check the four Mac entries below asked for (STEP, DXF, #169.5, #171). No
code changed.

- **Verified (Windows 11 x64, RTX 5090, DX12; release builds of `02bcd937` and then `f150988e`
  with the ship features):** CI's x64 steps run locally at both, all green: clippy (workspace,
  and pb-decode + pb-app with `libheif,dav1d,ffprobe`), `cargo test --workspace` (pb-render's 84
  on the real GPU, the detail-pass test included), pb-decode with the ship features, pb-app-core
  with `ffprobe`.
- **OpenSCAD on Windows works**, answering the #171 entry's question: `openscad.exe` is
  GUI-subsystem, and with CREATE_NO_WINDOW and piped stdio it still writes the OFF to the pipe.
  Tested with the official 2026.11.30 snapshot zip (unpacked, not installed, via `PB_OPENSCAD`):
  pb-decode's real-build test passes (colour, `use <>`, assert, no-shapes, runaway kill); in the
  app, 7 designs of mine (CSG, colours, `use <lib/…>`, hull + minkowski + `text()`, an assert, two
  libraries) beside a photo: the good ones build and turn, the assert's reason and "makes no
  shapes" show in Details (the canvas stays black: #166.1), no console window flashed (polled
  every 50 ms through each build), no `openscad` process outlives the app. With no OpenSCAD the
  `.scad` files don't list (the folder reads 1/1). The STEP/DXF tour was re-run on `f150988e`
  (the shared model-loading change): unchanged.
- **Bug, both platforms (#171):** an uncoloured `difference()` shows its cut faces **green**.
  OpenSCAD's OFF gives cut faces its "CGAL face back" colour `157 203 81` (`#9dcb51`) beside the
  default yellow `249 215 44`; `pb-mesh::off` reads only the yellow as uncoloured. Seen here as
  a grey block with olive-green bores; the Mac's own designs may set colours explicitly and hide
  it. Likely fix: treat `#9dcb51` as uncoloured too. Not fixed here (the Mac session's open code).
- **In the app** (a private test copy: `--new-window`, scratch APPDATA), one folder of 10 DXFs
  (7 of ezdxf's `examples_dxf` and 3 real SolidWorks exports from public repos), 6 STEP files
  (OpenCASCADE / FreeCAD / KiCad StepUp exports from public repos), an SVG and a JPEG. All 18
  list and show. DXF: tables, colours, dimensions, hatches, MTEXT, the stroke font, the
  SolidWorks title text. STEP: each opens in the live view; a drag turns it, `P` spins it.
- **Sharp zoom works on DX12:** after a zoom settles, `PB_PERF` logs one redraw per view
  (`vector redraw: 2858x1779 in 4.5–19.9 ms`) for DXF and SVG alike; at about 3.5x the strokes
  stay one pixel wide (a magnified fit would be 3–4 px and soft); just before the settle they
  are visibly blotchier. A fullscreen round trip while zoomed keeps the detail crisp.
- **Corpus tests on Windows** (`the_corpus_draws` / `the_corpus_meshes`, release): DXF 10/10,
  p50 2.8 ms, p95 6.9 ms, max 17.3 ms at 1600 x 1200; STEP 6/6, 19–129 ms, 18k–74k triangles,
  millimetres. The exe is 2.8 MB larger than 0.5.0's.
- **Corrections:** the STEP entry's "the writing application becomes the Info panel's
  Application" isn't visible anywhere yet: `facts.metadata` never leaves pb-mesh (the same gap as
  #164.1), so neither shell's Details shows it. And the build now prints a future-incompat
  warning for `proc-macro-error2`, reached only through monstertruck's STEP parser
  (`step-p21-derive`); harmless today, worth a look if a toolchain bump turns it into an error.
- **Not verified:** the Open With entries for `.step`, `.stp` and `.dxf` (the install hook writes
  them, so check after the next release installs); Linux at runtime; STEP files from Fusion,
  SolidWorks or Inventor by name. Testing note: injected wheel notches arrive reversed on this
  box, so wheel *direction* was judged by the core's code, not by these runs.

### 2026-12-01 (later) — DXF drawings, task #169 (Mac session)

Not 3D, but CAD and asked for in the same breath ("dwg and DXF?"), so recorded here. The owner is
having CNC and sheet-metal parts made at JLCCNC and wants the DXFs beside the models and PNGs.

- **Decisions:** DXF yes, DWG no (**superseded 2026-12-03: DWG yes, through acadrust; see the
  entry above**). acadrust (MPL-2.0, a port of MIT ACadSharp) read 131/131 of
  LibreDWG's test DWGs but costs ~4.4 MB installed / ~1.9 MB on the download, and the owner said
  they don't want the download growing for files they don't have. For DXF, our own reader rather
  than the `dxf` crate (MIT, ~0.8 MB of dependencies, refused 4 of 113 test DXFs outright over
  objects we'd never draw); the owner agreed "if you can manage high fidelity".
- **Shape:** `pb-decode/src/dxf/` (`read.rs` tolerant group-code reader, ASCII + binary;
  `draw.rs` the walk + tiny-skia; `text.rs` + `simplex.rs` the Hershey stroke font). A DXF is an
  ordinary still (an Image item, like SVG): drawn at the display fit, excluded from full-res, on an
  opaque dark sheet (colour 7 is white; the backdrop setting can be light).
- **Fidelity method:** 155 files (LibreDWG's 113 test DXFs + 42 real laser/CNC/sheet-metal DXFs
  from public GitHub repos: SolidWorks, Inventor, Fusion, Onshape, KiCad exports) drawn by
  `the_corpus_draws` and compared side by side with ezdxf 1.4.5's matplotlib renders. All 42 real
  files match; of the 52 test files we refuse as empty, ezdxf draws nothing for 50 (object-only
  fixtures) and only infinite construction lines for 2. Fixes found that way: hatch pattern lines
  and hatch styles, line types (sheet-metal bend lines are dashed), point styles, loose ATTDEF
  tags, ACAD_TABLE blocks, spline leaders, square-ended wide polylines, and the stroke font's
  spacing (Hershey's bearings are twice a typical font's, which wrapped MTEXT boxes).
- **Speed** (1600 x 1200, release): p50 1.1 ms, p95 4.3 ms, max 29 ms (a 10 MB, 47k-entity file).
  Cost: ~134 KB of code in the Mac binary, no new dependencies (proptest is dev-only).
- **Verified:** pb-decode 344 (37 DXF, incl. a never-panics proptest), pb-app-core 1209; clippy;
  Windows clippy cross-check; every real file cut at 30/60/90% draws or reports empty, never
  panics. Mac app (separate test copy): a folder of DXFs lists and draws (the sheet-metal part's
  dashed bend lines, a title block with its parts table, hatches).
- **Owner, on trying it: "zooming in doesn't seem to re-render with a sharp view - just blows up
  the original render".** True, and the same for SVG: both were drawn once at the display fit
  and excluded from full-res. Fixed as #169.5 (below).

### 2026-12-01 (later still) — sharp zoom for SVG and DXF, #169.5 (Mac session)

Owner: "when the zoom settles, redraw the new view".

- **Shape:** `pb_app_core::vector_detail` (+ its `app_core_impl` half) watches the screen's
  `ViewKey`; once it has held still for 120 ms (`SETTLE`) and the picture is magnified past 1.15x,
  it asks a latest-wins worker for the visible part plus 10% each side at screen resolution
  (capped at 32 MP and 8192 px a side). The worker keeps the parsed `pb_decode::VectorPicture`
  between redraws. A finished redraw goes to the renderer's new **detail layer**
  (`Renderer::set_detail` / `clear_detail` / `detail_shown`, defaults refuse): a texture covering
  a UV rect of the presented image, laid out by `ViewTransform::placement_of_uv`, so it pans,
  zooms and turns with the picture. The picture is drawn only *around* the detail (scissored
  bands), so a transparent SVG's blurry edges don't show through. The detail belongs to the ring
  slot, identity and size it was drawn over; any other present drops it, and the core asks
  again.
- **Alignment:** regions are UV of the picture as decoded at `base` pixels, and both backends now
  derive their map from that pixel size alone (SVG is stretched to its rounded size, a fraction
  of a pixel; DXF re-centres on it), so a redraw lands exactly where magnifying would. Tested:
  the whole picture redrawn at its own size is byte-identical, and a zoomed half puts an edge
  within 2 px of the magnified position.
- **Verified:** pb-render 84 (incl. an offscreen GPU test of the detail pass: detail inside,
  picture around, letterbox through a transparent detail), pb-decode 348, pb-app-core 1217
  (12 new: the region rule, settle, redraw lands, a dropped detail is re-asked, photos never
  start the worker, navigating frees it), pb-mac-ffi 40; clippy; Windows clippy cross-check.
- **Not verified:** how it looks and feels in the app — the Mac's screen was locked when the
  build finished, so no live zoom was tried; the owner should try it (quit and reopen
  `target/swift-host/release/Blaze Viewer.app`). Windows (DX12 scissor path) at runtime.
- **Not verified:** Windows and Linux at runtime (Open With registers a new `<APP_IDENT>.Drawing`
  ProgId; drawing is shared code). Known gaps are #169.4.

### 2026-12-02 — OpenSCAD designs, #171 (Mac session)

Owner: "Is it also possible to add scad file support (OpenSCAD)? If it's reasonably easy, go
ahead and do it."

- **Route chosen: the user's own OpenSCAD.** A native reader means an OpenSCAD interpreter plus
  a robust CSG kernel (Manifold-class booleans, hull, minkowski, offset, text), and real designs
  lean on libraries like BOSL2: not "reasonably easy". The owner has OpenSCAD 2026.10.11 (the
  Homebrew `openscad@snapshot` cask, `/Applications/OpenSCAD.app`), whose CLI builds with
  Manifold by default. `pb-decode::scad` runs `openscad --export-format off -o - -` with the
  source on stdin, in the design's folder. **3MF can't be used:** written to a pipe (`-o -` or
  `/dev/stdout`) it comes out with no central directory. OFF carries per-face colour and alpha.
- **Privacy:** no temp files either way; a `find -newer` over OpenSCAD's support, prefs and
  cache folders after 19 builds found nothing written. Builds are RAM-only (8 / 256 MB) and
  dropped at the winit teardown.
- **Verified:** pb-mesh 74 (8 OFF tests incl. ear clipping and a proptest), pb-decode 352 (incl.
  a real build with `use <>`, colour, an assert, a library and a 0.5 s runaway kill — skipped
  where OpenSCAD is absent), pb-app-core 1219 (decode_name; the live view prepares a design with
  its include), pb-render 84, pb-mac-ffi 40; clippy; Windows clippy cross-check. The owner's 19
  designs: 11 build (0.18–1.4 s at 1600×1200), 4 parameter files say they make no shapes,
  kettle-mount / housing-concepts show the owner's own failing `assert` (line 798). Four
  compared by eye against OpenSCAD's `--render` PNGs: same shapes and colours.
- **Not verified:** the app itself (screen locked again); Windows (`openscad.exe` is
  GUI-subsystem: does piped stdout work with CREATE_NO_WINDOW?) and Linux (flatpak) at runtime.
- **Known gap:** translucent `color(c, a)` draws solid (the kettle glass hides the water) —
  #171.4.
- **Follow-up the same day (#171.7):** the owner's first try was `bloom_proxy.scad`, a parts
  library whose `bloom();` is commented out, and it got the burnt-photo error card. Owner: "show
  something more useful/helpful" and "we probably shouldn't call it an 'error' it's more like
  'info'". Now such a file previews its top-level modules that run alone, and a file with nothing
  to preview is `DecodeError::NothingToShow`: a "Nothing to Show" card with an info glyph on the
  Mac, a Details "Note", no "- decode error" in the title. Windows has no placeholder card, so
  only its title and Details change.
  **Cross-platform debt:** none in code; the Windows card question predates this.
- **Refresh on save (#171.8, same day).** Owner: "Can we also detect if an openscad file is
  stale and refresh it without re-opening the app?" The app had no file watching at all. Now each
  build stamps what it read, `scad_watch` polls the stamps once a second on its own thread while
  the design is on screen (the core polls the thread every 250 ms), and a change rebuilds the
  design off the event loop before the core swaps it in, so the swap is a kept-build parse.
  The live view stays up and keeps its camera. Verified: unit tests incl. a real include edit
  rebuilt through the watcher, the refresh's error and fixed paths, and the live view carrying a
  turned camera through a reload. **Not verified:** in the app (the owner should edit a design
  in their editor while it's on screen, turned, and watch it update); network shares (stat cost
  each second on the owner's SMB volume).
  **Correction (2026-12-04, measured):** this note used to say an opened `.scad` builds on the
  event loop and beachballs. It doesn't. Every open (File ▸ Open, a folder, a command-line path)
  goes through the scan and `rebuild_playlist`, which leaves the first decode to the pool: an
  18 s test design built on a pool worker while `sample` showed the Mac app's main thread idle
  in its run loop. The synchronous paths left are `load_current_sync` (an archive's first frame,
  undo of a delete, save-rotation, and this refresh) and the winit shell's `initial_image` for a
  launch with several files; for a design they run OpenSCAD only when its build isn't kept. The
  refresh's swap of a kept build (OFF parse + CPU still) took 77–87 ms for a 190k-triangle
  design at 1800×900 and 3886×2492; left as it is.

### 2026-12-01 — STEP files (`.step` / `.stp`) through monstertruck (Mac session)

Owner asked "Can we also add support for .step files?". #154.7's research verdict, then the build.

- **Kernel choice** (no owner question needed; evidence below): a throwaway harness ran foxtrot
  and monstertruck over 35 files (33 NIST PMI test parts, AP203 and AP242, from commercial CAD
  tools NIST doesn't name; plus the owner's two OpenCASCADE/FreeCAD exports), rendering each
  through `model_png` for a side-by-side look. monstertruck meshed 32/35 and was the more
  complete: foxtrot dropped faces (spheres, a raised ring, a box's sides) and scattered two
  assemblies. Both panicked on the same two files; neither reads AP242's ready-tessellated form.
  Dependency cost: 39 new crates (11 are monstertruck's own), all permissive; the Mac binary grew
  by about 2.5 MB.
- **`pb-mesh::step`**: `ModelFormat::Step` (`step`, `stp`). `looks_like_step` checks for
  `ISO-10303-21;` (after a BOM, whitespace, comments) before the kernel sees anything:
  SystemTap scripts use `.stp` too. 256 MB cap (the kernel holds the whole entity table). Parts
  are read and measured, then meshed once each (two `par_map` passes over monstertruck's
  assembly DAG) and placed per instance; when the assembly reader yields nothing, every shell is
  meshed in place. Kernel panics are caught inside the crate and reported as `Malformed`.
  Units come from the `GLOBAL_UNIT_ASSIGNED_CONTEXT`'s length unit (NIST files define mm and then
  assign inches; the AP203-in-inches and AP242-in-mm exports of the same part come out the same
  size). "Application" metadata is `FILE_NAME`'s originating system, else its preprocessor.
- **Tessellation tolerance** (owner: "Is that faceted look actually how the file is or just how
  we're rendering it?" — ours): 0.01% of each part's size, floored at 0.005% of the largest part
  (`PART_CHORD`, `LARGEST_CHORD`). monstertruck's example uses 0.1%, which left visible flats on
  the owner's 5 mm fillets and was also *slower* on the corpus (5.3 s vs 2.6 s total, worst file
  3.2 s vs 0.29 s). At 0.01% the corpus averages 98k triangles, max 396k.
- **Routing:** extension lists in `pb-decode` (`is_supported_extension`), the winit picker filter
  and `default_app.rs` Open-With ProgIds, the Mac open panel, and `Info-swift-host.plist`
  (Bambu Studio's imported `com.bambulab.step` plus our imported `org.iso.step`, MIME
  `model/step`). Licences: `licenses/monstertruck-LICENSE.txt` (from the repo at the 0.4.3
  release; the crates don't package one) and `licenses/step-p21-LICENSE.txt`.
- **Verified:** pb-mesh 65 (+ the ignored corpus test: `PB_STEP_CORPUS=<dir> cargo test --release
  -p pb-mesh the_corpus_meshes -- --ignored --nocapture`), pb-decode 307, pb-app-core 1209,
  pb-mac-ffi 40; clippy; Windows clippy cross-check. Mutation: at the old 0.1% the rim test fails
  (48 rim vertices). In the Mac app (separate test instance) the owner's `face.step` shows as a
  model ("STEP" codec), matches the owner's `face.stl` of the same part, and turns in the live
  view (77k triangles, 231k GPU corners).
- **Known gaps (follow-ups, #154):** colours (AP214 styled items); AP242 tessellated shapes
  (`TRIANGULATED_FACE`: easy, they are meshes already); assemblies whose product structure
  monstertruck's assembly reader misses fall back to unplaced shells (NIST `ftc_07_rd`'s pin);
  one NIST face meshes as a stray stretched surface (`ctc_02_ap203`), a monstertruck bug worth
  reporting upstream with the two panicking files. And **parse once**: the thumbnail, the still
  and the live view each tessellate the file (about 3 × 10–300 ms), the existing "parse once"
  backlog item, which STEP makes more worth doing.
- **Not verified:** Windows and Linux at runtime (the parser is pure Rust and passes the Windows
  cross-check); the Windows Open-With entry for `.step`; files from Fusion, Onshape, SolidWorks
  or Inventor by name (NIST's are from commercial tools, anonymised).
- **Testing note:** twice the test instance's live view switched on at launch with no input
  from me; it opens on the owner's left display, and a trackpad swipe over a background window
  reaches it. Fit (`8`) put the still back both times.

### 2026-11-29 — The mouse wheel zooms a model (Windows session)

- **Change (owner, 2026-11-29):** the wheel turned a model about its horizontal axis. The photo's
  default wheel action is pan, and D1 sends what pans a photo to turning the model. The owner
  found that wrong on first use: every 3D app zooms on the wheel. Now, in `AppCore::scroll`, a
  line scroll (`ScrollDelta::Lines`) over a ready model zooms it about the pointer, whatever
  `scroll_action` says and with or without Ctrl; that setting is a choice about photos.
  Sideways scrolling (`x`, a tilt wheel) still turns it. Pixel-precise scrolls (a Mac trackpad or
  Magic Mouse) take the old path and still turn it, since pinch zooms there. A Windows precision
  touchpad's two-finger swipe arrives as lines, so on Windows it now zooms instead of turning;
  drag and the arrows still turn.
- **Verified (Windows x64, release build, DX12):**
  - Test `the_mouse_wheel_zooms_a_model_whatever_the_photo_setting`: Pan / Zoom × Ctrl, a tilt
    still turns, a pixel swipe still turns, a wheel zoom leaves the turntable spinning.
  - In the app, on an STL with default settings: three notches each way zoom without turning,
    Ctrl+wheel zooms the same way, `8` puts the still back, a drag still turns it.
- **Not verified:** a Windows precision touchpad by hand; the Mac.
- **Follow-up, same day (task #158):** the owner wants a touchpad swipe to keep turning a model
  on Windows. Nothing in a wheel message says which device sent it, so the Windows shell now
  takes precision-touchpad contacts through Direct Manipulation (`pb-app/src/touchpad.rs`): the
  swipe arrives as a pixel scroll and the pinch as a pinch, exactly as from a Mac trackpad, and
  only a real wheel stays a line scroll. No core change. The owner tried it with a Magic
  Trackpad (precision-touchpad driver) the same day: "smooth as butter, similar to using a
  Mac". What's still owed is in #158. Two-finger rotate isn't there on Windows: Direct
  Manipulation has no rotation, so a twist needs the touchpad's raw contacts; Alt+drag rolls.
- **Cross-platform debt (Mac):** shared core only, no Swift changed. Check that a notched mouse
  wheel zooms a model, and that a trackpad swipe still turns it (`scrollPixels`, untouched).
- **Claimed:** nobody.

### 2026-11-26 — Windows at runtime (Windows session)

First run of the 3D work on Windows (11 x64, RTX 5090, DX12, release build with the ship features;
input synthesized with SendInput, results read back from screen captures and `PB_TRACE` /
`PB_PERF`). No 3D code was changed.

- **Verified on DX12:**
  - Stills: a generated 3MF with base materials (colours right), a generated OBJ, 12 real STLs
    and a 600k-triangle binary STL (30 MB: read 7 ms, still 143 ms, live mesh 1.8 M corners
    uploaded). Thirteen 1-byte `.stl` fakes fail cleanly ("not an STL file"), one zip-renamed-STL
    "has no triangles"; no crash.
  - Live view: drag orbits; the arrows orbit; `8` restores the still's pose exactly; `P` spins
    (frames 1.5 s apart differ, the toolbar Play lights) and `P` again coasts to a dead stop;
    Shift+drag slides at the same angle and size; Alt+drag rolls (~70° for 600 px, the expected
    rate); a flick keeps turning after release, then settles; Space to the next model leaves no
    mesh behind; the "Spin · P" pill shows once the model is ready.
  - **Alt+drag does not leave the menu bar focused** (the 2026-11-26 ⚠): the Right arrow pressed
    right after it turned the model, not the menus.
  - 4× MSAA: edges in the live view are smooth at 1:1. At 7680×2160 fullscreen the knot turned
    with 193 frames presented and no failed draw or wgpu validation error.
  - Zoom: Ctrl+wheel and held `=`/`-` zoom the model exactly as they zoom a photo (a quick `=`
    tap does little on either; held zoom is continuous). ⚠ This box runs Logi Options+ natural
    scrolling, which inverts every wheel event system-wide, injected ones included — wheel-away
    zooms *out* here for photos and models alike; that's the mouse software, not Blaze.
  - Export mode on a turned model: "The view on screen · 2982 × 1573", `colored-block-view.png`
    at that size with a transparent background; Copy puts the same view on the clipboard (#153.6).
  - Settings ▸ Appearance has "3D model color" and "3D model spin speed" (5.00 rpm).
- **Not verified on Windows:** double-tap to reset (the winit shell maps only *touch* double-taps
  and two-finger trackpad taps to it — a mouse double-click does nothing, on photos too); a
  Windows touchpad's eased zoom; the colour picker changing a model's colour live; the `.Model`
  ProgId registering / unregistering (left alone: it touches the installed app's registration);
  frame time at 8K beyond "it draws".
- **Noticed:** an unturned model's Export-mode size line shows the Fit render's size (1594 × 1628
  here) while the unturned export renders at the nominal 2048 (`decode_named_bytes_for_export`) —
  the two disagree until the model is turned.
- **Cross-platform debt:** struck from Windows' side — the phase-2 line ("Windows must launch a
  model and check drag, wheel zoom, `+`/`−`, the arrows and `8` …") and the roll entry's
  "Windows at runtime". Still owed: the phase-1 line's ProgId check.

### 2026-11-24 — Correction: an unturned model couldn't be exported (Mac session, #89)

Phase 1's "Export works unchanged" was wrong. Export (and Export mode's preview) decode through
`pb_decode::decode_named_bytes_for_export`, not `decode_named_bytes`, and that entry point had no
route for models, so Export on a model nobody had turned failed with "couldn't decode the image
(unsupported format)". A turned one worked because its view is a frame capture. The owner hit it
on switching to a new model in Export mode. Fixed: `export_named_inner` routes models to
`model::decode_model` at the nominal size, the still Copy takes and the panel sizes. Tests: the
pb-decode `an_unturned_model_exports_its_nominal_still` and the pb-app-core
`an_unturned_model_exports_its_still` (an STL exported to a file, which fails without the
route).

### 2026-11-26 (later) — roll: trackpad twist, Option/Alt+drag (Mac session)

Owner: "what I need is a roll, and two finger twist is perfect for this - so if I have an
object that's upside down, I can rotate it right side up", with Option (Alt on Windows) for
no trackpad. Asked against three alternatives (Option+drag trackball tumble, `R` lays it on its
next side, free rotation always); roll was the pick.

- `LiveView.roll` turns the camera's right/up about its line of sight (`LiveView::camera`).
  The target stays on that line, so the model rolls about its own centre on screen, wherever it
  was slid to. The eye doesn't move; the lights are camera-relative, so they stay put on screen.
  `is_home` and `reset` cover it, and the frame carries it, so Export / Copy / Describe of a
  rolled view capture it with no other change.
- `roll_by(radians)` (counterclockwise positive, as `NSEvent.rotation`) for the twist;
  `roll_by_drag(dx)` for Option+drag: right is clockwise, at the orbit's rate (half a turn
  across the short side). The vertical part of an Option+drag is ignored.
- A drag on a rolled model is un-rolled first (`unroll`), so it still turns the way the
  pointer moves. The turntable axis (and `P`) is unchanged by a roll, as the owner was told.
- The glide's pole test was "vy stops if elevation didn't change", which a roll breaks (screen
  vertical can be a pure turn). Now `LiveView::stop_at_poles` takes out only the component that
  pushes past the pole the camera rests on, in the rolled frame (`live_model_stop_at_poles`).
- Input: new `CoreEvent::Twist { degrees }` (Mac `rotate(with:)` → FFI `twist`); a photo
  ignores it. `pan_by_pixels` routes Alt → roll, then Shift → slide, else orbit. Like zoom and
  the slide, a roll leaves the turntable spinning and is never thrown.
- **Verified:** pb-mesh 53 (rolls about the model's centre, CCW positive, eye fixed; drag
  rolls clockwise at the orbit rate; a rolled drag follows the pointer; pole stop in the
  rolled frame), pb-app-core 1193 (twist rolls and keeps spinning; photos ignore it;
  Option+drag rolls and is never thrown; a rolled model's vertical flick glides), clippy,
  Windows clippy cross-check. Mac test instance (cmux-cua Option drag, traced): every event
  arrived with alt; 844 px rolled the model 90° clockwise, as computed. An earlier traced
  drag had jumps to a second pointer position (the owner's own mouse while my window was
  briefly in front), which explains the odd results of the first Shift and Option tries and,
  probably, a slideshow that started during one of them.
- **Not verified:** a real trackpad twist (cmux-cua can't synthesize one; the FFI and handler
  are trivial, and the core path is tested), and Windows at runtime. ⚠ Windows: Alt pressed
  and released can activate the menu bar; check whether an Alt+drag leaves the menu bar focused
  afterwards, and if it does, consider Ctrl+drag there instead.

### 2026-11-26 — Shift+drag slides a model (Mac session)

The owner asked for the usual 3D-app modifier for changing what a drag does. Shift is the
common one-button convention for pan (Blender's Shift+middle-drag and Shift+two-finger swipe,
SketchUp's Shift during Orbit, Cura's Shift+left-drag, three.js OrbitControls); slicers
(Bambu, Prusa, Orca) put pan on the right or middle button, and our right button is the
context menu. `LiveView::pan_by` existed but nothing called it.

- `pan_by_pixels` (drag and two-finger swipe) routes to `live_model_pan` while `mods.shift`
  is held, else to the orbit as before. Like zoom, a slide leaves the turntable spinning.
- Only a turn is thrown: `live_model_drag_moved` drops the flick samples while Shift is held
  (a mouse-drag slide stops dead, as a photo's pan does), and `apply_pan_inertia` turns a
  model's glide explicitly, so Shift pressed mid-coast can't turn it into a slide.
- The Mac core only learned modifiers from key presses, so Shift held alone never reached a
  drag. New FFI `modifiers_changed`, called by the canvas on mouse-down, drag and scroll with
  the event's own flags (the winit shell already tracks `ModifiersChanged`).
- **Verified:** pb-app-core tests (a Shift drag moves the view without moving the eye; Shift
  off turns again; spinning survives a slide; no throw; Shift mid-glide keeps turning — a
  mutation of the glide fix fails it), clippy, Windows clippy cross-check. In a separate Mac
  test instance (cmux-cua, a Shift drag held across the gesture) the model slid twice at the
  same angle and size; a temporary trace showed Shift on every drag event. One earlier Shift
  drag in a first test instance turned the model instead; it had three overlapping windows
  and the drags there were unreliable (two never landed), so I couldn't tell what happened.
- **Not verified:** Windows at runtime (core.mods comes from winit's `ModifiersChanged`, so it
  should work unchanged), a physical trackpad's Shift+two-finger swipe.

### 2026-11-25 — Export / Copy / Describe capture the turned view (#153.6, Mac session)

Owner decisions (asked 2026-11-24): a capture of a turned model is **exactly the window**
(its shape, the user's angle, zoom and pan, empty space included); **Full size = the
viewport's real pixels** (long-edge sizes resize down from it); **transparent PNG** (JPEG
flattens as any export does).

- `frame_capture`'s "which frame?" gained a fourth answer: `FrameSource::ModelView { frame,
  width, height }`, chosen whenever the live view is up on the item
  (`AppCore::live_view_capture`). `FrameKey::View { id }` hashes the camera, so a cached OCR
  or description of one view isn't served for another. The file name gets `-view`. The
  capture bakes in no `R` rotation (`capture_rotation`): the mesh ignores it on screen.
- Pixels: `pb_decode::decode_model_view` re-parses the bytes and renders the live camera on
  the CPU (`CpuRasterizer::render_view`). It uses the live view's own world → clip matrix, so
  every vertex lands where the GPU drew it, 2×2 supersampled like the still, in horizontal
  bands of about 8 M samples (about 64 MB of scratch at any window size). The still and the
  view share one triangle loop (`raster::draw`).
- Settling: a drag changes the view every frame, so the view counts as moving
  (`frame_is_moving`) while spinning or for 250 ms after any turn, zoom or pan.
  `work_pending` holds the pump until it settles, so the automatic text scan and describe
  run once, then. Export mode's panel says "The view on screen · W × H".
- Dev aid: `model_png` takes `drag_x drag_y` after the size to render a turned view through
  the same path.
- **Verified:**
  - Tests: pb-mesh 49 (at home the CPU view matches the still within 2% of edge pixels and
    3 levels of shading; camera and colour follow; bands don't show), pb-decode 285,
    pb-app-core 1148 (capture is the view at viewport size, unrotated, keyed per view, still
    after Fit; panel dims and label; moving until settled).
  - Clippy clean; Windows clippy cross-check passes.
  - In the running Mac app (a separate test instance on 3DBenchy, 5120×2880): after a drag,
    Export mode showed "The view on screen · 5120 × 2880" and Full size 5120 × 2880, and
    the save dialog suggested `3DBenchy-view.png` in the model's folder.
  - Headless, through `decode_model_view`: Benchy (225k triangles) turned, 5120×2880 with
    alpha, in about 180 ms including the re-parse. The picture was eyeballed.
- **Not verified:** the saved file from the app (cmux-cua can't drive the out-of-process
  save dialog), Copy's clipboard result and Describe of a view, and Windows at runtime.

### 2026-11-24 (late night) — a new colour redraws only the models (Mac session)

Owner ask: a colour change re-decoded every cached picture in a folder with a model in it
(photos, full-size originals, video poster searches, the whole strip), and the Mac Settings
auto-apply repeated it while the colour was being picked. **This supersedes the night entry's
"`recolor_models` … `invalidate_content`" line:** a colour is no longer a content change.

- **What `recolor_models` does now** (no epoch or `content_gen` bump):
  - The model **off screen**: `ResidentRing::evict_where` drops its slots, in any
    representation. The prefetch draws it again in its usual order.
  - The model **on screen**: it stays up and is marked `preview_resident`, so the existing
    sharpen path redraws it in place. At 100% / Fill a model still is an `Original`, and
    `drain_results` now lets a display-rep Original marked that way take the in-place upgrade
    and re-present. Before, a resident Original outcome was always a duplicate.
  - Pool jobs for models: `DecodePool::cancel_where` stops them, queued and in flight, so the
    next `set_targets` starts them afresh. A result already on its way carries
    `Outcome::look_gen`, the `pb_decode::look_generation()` read before it decoded. Anything
    older than `LiveModel::stills_look` is dropped on arrival (`model_still_outdated`, in
    `absorb_results` and `drain_results`).
  - Staged model outcomes are dropped.
  - The Fit stash is cleared if it holds a model.
  - Strip tiles: `Thumbs::refresh_where` marks them stale (`ThumbCache::mark_stale`). A stale
    tile stays on show, is re-planned by `fill_plan`, and any fresh tier replaces it. A
    per-item derive fence (an offer sequence number) drops derives that were already running
    on the old pixels.
  - `set_model_color` only moves the look generation when the colour actually changes.
- **Loading pie:** not shown for the still's redraw while the live view covers it (the new
  colour is already on screen there).
- **Verified (macOS):**
  - Suites: pb-app-core 1145, pb-core 106, pb-decode 284, pb-render 79, pb-mesh 46,
    pb-mac-ffi 40. Clippy clean.
  - New tests: ring `evict_where`, stale tiles, the per-item derive fence, pool
    `cancel_where`, colour-only-redraws-models, the old-colour arrival dropped, in-place redraw
    in Fit and at 100%, no pie under the live view. Breaking either the arrival gate or the
    Original exception fails its test.
  - Windows clippy cross-check (`--all-targets`) passes. No `AppCore` field was added (the
    fence lives in `LiveModel`).
- **Not verified, owner to check in the running app:** a colour change in a mixed folder
  should leave photos and video posters instant (no pie, no poster reload). The on-screen
  model should swap colour with no blank frame. Model tiles in the strip should update
  without blinking. Dragging the colour wheel should stay smooth.

### 2026-11-24 (night) — flick momentum, model colour and spin speed (Mac session)

Owner asks: a little momentum after a flick; the model's colour in Settings ▸ Appearance with
a spin-speed slider under it. The owner OK'd the spin speed (30°/s), the pill wording and the
FA Pro `360-degrees` icon.

- **Momentum:**
  - Both shells' mouse button now goes through `AppCore::set_dragging`, where it used to write
    `core.dragging` directly. Down cancels any glide. Up over a turning model throws it, using
    `live_model::DragVelocity`: a fixed 16-sample ring of drag moves, the last 80 ms, nothing
    if the pointer rested 50 ms first, capped at 6000 px/s.
  - The throw reuses the touch fling (`fling_pan` → `apply_pan_inertia`, UIKit's decay).
    `apply_pan_inertia` no longer kills a glide over a model on its first tick (it watched
    `view.pan`), and its vertical axis stops at the poles.
  - Photos still stop dead on a mouse release, the Mac convention.
  - Trackpad two-finger swipes already carried macOS's own momentum events and are
    unchanged. A Windows touch fling now turns a model too.
- **Colour:** `Settings::model_color`, default `pb_mesh::DEFAULT_COLOR`.
  - Still: `RenderOptions::base_color`, fed from a process-wide value
    (`pb_decode::set_model_color`, the accent's pattern). `refresh_theme` sets it, and runs
    before the first prefetch on both shells.
  - Live view: uncoloured corners carry alpha 0 and the shader substitutes
    `MeshFrame::base_color`, a uniform. A change never re-uploads, and the camera and spin
    survive it.
  - On a change, `recolor_models` re-renders the stills with `invalidate_content` plus a
    prefetch, and carries the live model across the generation bump. A deck with no model
    pays nothing.
  - A 3MF's own colours win. Its uncoloured triangles in a *partially* coloured file stay
    `DEFAULT_COLOR` (baked by the parser).
- **Spin speed:** `Settings::model_spin_rpm`, an `f32` from 0.25 to 20 in quarter steps
  (owner: down to 0.25), default 5 (= 30°/s). Every path into it goes through
  `settings::clamp_spin_rpm`. A running spin eases to a new value (`Spin::set_cruise`).
- **UI:** Mac `SettingsView` Appearance, under the background pickers: a `ColorPicker` and a
  stepped slider. egui `dialog.rs`: two `card_row`s. Labels say "color": the owner then made
  US English the rule for all user-facing copy (root `CLAUDE.md`, *User-facing copy*).
- **Verified (macOS):**
  - All suites: pb-app-core 1138, pb-decode 283, pb-render 79, pb-mesh 46, pb-mac-ffi,
    pb-ui.
  - New tests cover the throw (flick, rest, photo, touch fling, pole), the colour (CPU still,
    GPU uniform, decode global, the recolour keeping the live view, a photo deck paying
    nothing), spin speed, and the settings round-trip and clamp.
  - Windows clippy cross-check passes.
- **Not verified:**
  - The flick's feel and the Settings rows in the running app on either shell. A test
    instance under a scratch `HOME` came up as a first run and never opened the file.
  - Windows at runtime.

### 2026-11-24 (evening) — `P` spins a model; the pill advertises it (Mac session)

Owner call: `P` on a model is a turntable, and the play-hint pill doubles as the cue that a
model can be turned at all.

- **Turntable:** 30°/s (a turn every 12 s), easing up and down over 0.4 s
  (`live_model::Spin`, `SPIN_RADIANS_PER_SEC` / `SPIN_EASE_SECS`); `LiveView::spin_by`
  turns the azimuth the way a drag to the right does.
- **Rules:**
  - `P` again coasts it to a stop, leaving the live view where it stopped.
  - A drag, swipe or arrow takes it off the turntable; zooming leaves it spinning.
  - `8`/`0`/double-tap stops it and brings the still back.
  - Navigating away drops it.
  - `P` before the mesh is on the GPU is remembered (`spin_wanted`) and spins as it lands.
  - A model too big for the live view isn't claimed, so `P` does nothing on it.
- **The pill:** `play_hint_kind` = **4** once the model is ready and the live view isn't up.
  It flashes once per item; any turn, zoom or spin retires it. The Mac shows SF `rotate.3d` +
  "Spin" + `P`; egui shows `Icon::Spin` (FA `360-degrees`) + "Spin". Kind 3 is skipped: it was
  the archive door's while that had a pill, and `pb-app-core/CLAUDE.md` still describes that.
- **The toolbar's Play button** enables on a ready model (`current_has_motion`) and lights
  while it spins (`motion_playing`), so the context menu's Play also spins.
- **Tick:** `spin_live_model` turns the camera quietly before the held-key/inertia appliers.
  The tick draws once for it only when none of them drew. `work_pending` holds the loop at
  frame rate while a spin exists.
- **Verified (macOS):**
  - 8 new core tests: P spins and coasts, P before ready, a forgotten wanted spin, drag vs
    zoom, Fit, the hint flashing once and retiring, P on a photo.
  - 3 tests of the pure `Spin` and 1 of `spin_by`.
  - In the real app a model spun (two screenshots seconds apart differ; `PB_TRACE` shows the
    live view up and continuous frames).
  - Windows clippy cross-check passes.
- **Not verified:**
  - The pill's look on either shell. cmux-cua caught only a black placeholder for a
    background-launched window. The SF symbol name resolves.
  - Windows at runtime.
- **Noticed, not fixed:**
  - `pump diag` showed one 190 ms main-thread tick around the first model landing (Benchy,
    675k corners). Likely the mesh pipelines being built, or the upload, on first use. Worth
    measuring; pre-building `MeshPass` at renderer start would take it off the settle path.
  - Pan inertia dies on its first tick over a model, because it watches `view.pan`, which an
    orbit never moves. There is no flick momentum for models yet.

### 2026-11-24 (later) — antialiasing: 4× MSAA, budgeted (Mac session)

The live view now renders the mesh into a **4× MSAA** target and resolves it to a
coverage-premultiplied texture. A composite pass then blends that over the letterbox with
the scene's SDR scale, so the letterbox is never lifted, matching the photo path.

- **Compact attachments:** 8-bit sRGB colour (the still's own precision) and 16-bit depth
  (ample over a bounding sphere). That is 24 B/px at 4×, about 354 MB for 5K.
- **Budget:** over `MSAA_BUDGET_BYTES` (512 MB, so beyond ~5K, e.g. 8K) it renders at 1×,
  refusing before reserving.
- **Why 4× only:** WebGPU guarantees 4× for both formats on every backend; 2× and 8× would
  need adapter-specific features.
- **A/B lever:** `PB_MESH_MSAA=1|4`.

- **Verified (macOS):**
  - 7 headless GPU tests. A diagonal edge gives ≥ 30 partially covered pixels at 4× and none
    at 1×. Lighting still matches the CPU formula within 1% through the 8-bit target.
    Depth, top inset and the budget (5K → 4×, 8K → 1×) are covered too.
  - The real app at 2560×1682: a drag activated the live view and 30 frames presented at 4×
    with no wgpu validation error.
  - A native-resolution A/B: `aa_report`, an ignored test (`PB_MESH_MODEL=… PB_MESH_OUT=…
    cargo test -p pb-render aa_report -- --ignored`) renders a real model at 1× and 4×. The
    staircase at 1× is gone at 4×.
- **Not verified:** DX12/Vulkan MSAA at runtime (Windows); frame time at 5K fullscreen with
  4×; Vulkan's sRGB resolve (the spec allows non-linear resolve; Metal and D3D resolve in
  linear).
- **Testing note:** cmux-cua's window capture of a backgrounded Metal canvas sometimes returns
  a black placeholder, and its crop works at the downscaled screenshot resolution. Use the
  `aa_report` images for pixel-level checks and `PB_TRACE` for "did it draw".

### 2026-11-24 — phase 2 first cut: the live view works (Mac session)

**Built:**
- **`pb-mesh::live`**: `LiveView`, a turntable `Orbit` that starts at the still's exact pose
  and framing. The still and the live view now share `Orbit::home`, `silhouette`, `FILL` and
  the lighting constants, so they can't drift.
- **`pb-render::mesh`**: a depth-tested triangle-soup pass drawn into the fp16 intermediate in
  place of the photo quad. It uses flat normals from screen-space derivatives and the still's
  lighting verbatim. The geometry is chunked to the device's buffer limit. Every photo present
  hides it.
- **`pb-app-core`**: `live_model.rs` and `app_core_impl/live_model.rs`:
  - The mesh is prepared on a worker as soon as the user settles on a model (not while
    blazing), then uploaded.
  - Following D1, a drag or two-finger swipe orbits; pinch, Ctrl+scroll, `=`/`-` (and now
    `Shift+=`, i.e. `+`) and the menu zoom; the arrows orbit; Fit, 100% and double-tap put
    the still back.
  - `draw()` re-asserts the frame each time, so a resize re-frames for free and navigation
    can't leave a mesh on screen.
  - Everything for a model is freed on the next tick once the user moves on.
- **`PB_TRACE=1`** logs the lifecycle by item index only.

- **Verified (macOS, real app):** a separate instance on 3DBenchy (225k triangles) prepared and
  uploaded the mesh on settle with no input. A real drag turned it live, under the glass
  toolbar, lit like the still. `8` restored the still's pose. Also verified: 10 core tests (the
  routing, prepare-on-settle, navigation teardown and a new deck at the same index), 6 `pb-mesh`
  live tests (including "the home frame lands where the still drew", within 1.5 px), 4 headless
  GPU tests on Metal (shader validates, a lit face matches the CPU formula within 1%, the depth
  test, top-inset mapping), and the Windows clippy cross-check with tests (compile-only; the new
  `AppCore` field is in `pb-app`'s struct literal).
- **Not verified:**
  - **Windows at runtime.** The pass is plain wgpu; DX12 is untested.
  - **Pinch, the scroll gestures and held-key zoom** in the real app (unit-tested only).
  - **Huge meshes:** VRAM use and frame time on a 5M-triangle model.
  - **Windows touchpad eased zoom** (`queue_zoom_ease` routes to the live view; untested).
- **Known gaps (next):**
  - **The "3D" play-hint pill** (D1). Nothing yet tells the user a model can be turned, apart
    from the open-hand cursor.
  - ~~MSAA or another antialiasing for the live view~~ — done the same day (4× MSAA, above).
  - **Copy / Export / Describe capture the still**, not the turned view (#153.6).
  - **The mesh is parsed twice**, once for the still and once for the live view. Retaining the
    decode's `Model` would make it once.
  - **Right-drag / Shift-drag pan**, inertia, a turntable spin on `P`.
  - **A live-view triangle cap**, `LIVE_MAX_TRIANGLES` = 6M. It's fixed; it should come from
    the machine's VRAM.
- **Cross-platform debt:** ~~Windows must launch a model and check drag, wheel zoom, `+`/`−`, the
  arrows and `8`, and that navigating away shows the next photo (no stuck mesh).~~ Verified on
  Windows 2026-11-26 (entry at the top of this Handoff).

### 2026-11-23 — phase-1 groundwork landed (Mac session)

**Built:** the `pb-mesh` crate (canonical `Model`, `Limits`, STL hand-rolled, OBJ via `tobj`,
3MF hand-rolled with core + Production + base materials / colour groups + metadata + the OPC
thumbnail, auto-framing camera, the CPU rasterizer behind `MeshRasterizer`);
`pb-decode::model` routed by extension, `is_supported_extension` + `is_model_extension`; models
(and `.svgz`) excluded from `full_res_eligible`; the Mac open panel, Mac `Info.plist` document
type (Alternate) + imported `io.3mf.3mf` UTI, the winit picker filter, a fourth Windows ProgId
`<APP_IDENT>.Model` (Open With only); a `mesh_parse` fuzz target; the no-trace test seeds an
STL; `examples/model_png` (renders a model to PNG through the real decode path); CHANGELOG.

- **Verified (macOS):** `pb-mesh` 37 tests, `pb-decode` 283, `pb-app-core` 1102, `pb-source` 91;
  clippy `-D warnings` on those crates; the Windows cross-check (`cargo clippy -p pb-app
  --all-targets --target x86_64-pc-windows-msvc -- -D warnings`), which is **compile-only**; the Swift host
  builds, and the built `Info.plist` carries the 3D Model type. A real-file sweep: all 93 models
  bundled with Bambu Studio (STLs + calibration 3MFs, which use Production components and
  colour groups) decode with no errors. At a 3840×2160 fit the render (release, one thread) takes
  **p50 12.6 ms, p95 26.9 ms, max 63 ms** (3DBenchy, 11 MB, ~225k triangles). The first cut
  tested every bounding-box pixel and was 7× slower on thin triangles; the rasterizer now walks
  per-row spans.
- **Not verified:**
  - **The app itself, on either platform.** Nobody has launched it on a folder of models yet.
    Owner to test on the Mac: a folder of STLs, a ZIP of STLs, a Bambu project 3MF, blaze
    through them, the thumbnail strip, Export / Copy of a model.
  - **Finder / Explorer "Open With".** LaunchServices has to pick up the new document type
    (an installed build or `lsregister`) and Windows has to re-register.
  - **The fuzz target was never run** (cargo-fuzz isn't installed on this Mac). The proptest
    "no parser panics on arbitrary bytes" is the only hostile-input sweep so far.
  - **OBJ on real files** (there were none in the corpus) and **real Bambu / Orca project files**
    (multi-plate, painted). The calibration 3MFs are small.
- **Known gaps in this cut (still #151):**
  - **No cancellation inside a parse**, so a nav input can't abandon a 100 MB 3MF mid-parse.
  - **The D2 thumbnail is only the fallback.** It isn't the blaze-mode preview rung yet.
  - **No supersampled refinement rung when parked.** Large fits render at 1×.
  - **The Info panel's "resolution" row shows the render size.** Model facts are #151.7.
  - **The limits are fixed constants**, not derived from the machine's RAM.
  - **Concave OBJ faces fan-triangulate wrongly** (`tobj`).
  - **No golden images yet.** The rasterizer tests are structural: coverage, shades, aspect,
    determinism.
- **Decisions / corrections:** D1–D5 settled by the owner 2026-11-23 (above). The default grey
  became `#C8CCD2` and peak lighting is capped at ~0.95 after a white-filament Bambu file
  (`#F6F6F3`) clipped flat at the first settings.
- **Correction (same day, owner test):** real Bambu Studio 3MFs failed to open with `not a 3MF
  package: … Could not find EOCD`. The bundled calibration files had passed because they don't
  carry the stale ZIP64 extras (see *Dependency hygiene*). Fixed by moving `pb-mesh` to zip 9.8;
  all 8 3MFs in the owner's reporting folder (Bambu projects and plain exports) now render.
  Lesson: the bundled-app corpus is not a stand-in for files the slicer *writes*.
- **Cross-platform debt:** ~~**Windows must run** `pb-app`'s tests (`viewing_a_folder_writes_nothing_to_disk`
  now seeds `sub/part.stl` and expects 7 items)~~ — passed on Windows 2026-11-26. ~~**check**
  that the `.Model` ProgId registers~~ — verified 2026-11-29 by the real 0.5.0 self-update on
  Windows x64: before it, no `BlazeViewer.Model`; after `--veloapp-updated`, the ProgId exists
  and `.stl` / `.3mf` / `.obj` list it under `OpenWithProgids`, with no default handler taken
  (D5). Still owed: that it **unregisters** cleanly (an uninstall, not run on the owner's box).
- **Claimed:** nobody.
