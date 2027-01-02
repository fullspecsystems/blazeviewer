# Blaze Viewer — Design & Research Docs

> Prime directive for every decision in here: **"Will this make it faster, or
> have basically zero performance impact?"** If the answer is neither, it doesn't
> ship.

This folder holds the thinking behind Blaze Viewer: a chrome-less photo viewer
whose only obsession is how fast you can flick through thousands of images.

Earlier plans and test reports use the original crate names. See the [internal rename notes](../plans/187-blaze-prefix.md) for current source paths and the identifiers that stayed the same.

## Synthesis docs (read these first)

| Doc | What it is |
|-----|------------|
| [Before 1.0](./pre-1.0-review.md) | Five reviews of whole-tree browsing, private search, shared code, text viewing and measured performance. |
| [View, Browse and Inspect](./viewer-workflows.md) | What people need beside the media, the first Mac layout trial and three experiments to run next. |
| [Which files will this command affect?](./interaction-model-plan.md) | #414 for 0.12. Current, Selected and Checked, focus and command rules, implementation order and cross-platform tests. |
| [Browse: a file browser beside the viewer](./browse-plan.md) | For 0.12.0. The groundwork in the shared core is built, no interface yet. What the owner decided, and what's open for the conversation about the interface. |
| [Text files, code and 90s scene art](./text-files-plan.md) | #173, not started. Bounded reading, text detection, the plain reader, highlighting, JSON, Markdown, then ANSI art and NFO files. |
| [Ebooks](./ebooks-plan.md) | #461, not started. EPUB, FB2, MOBI and KF8 as the blocks of a Markdown page: parts, covers, comics, limits, locked books, crates and the test corpus. |
| [Several tools, one viewing session](./panel-architecture-plan.md) | Proposed 0.12.0 inspector work, performance gates and the route to movable tabs (#351, #352). |
| [`architecture.md`](./architecture.md) | The system: threads, pipeline, caches, the keypress→photon path. |
| [`decisions.md`](./decisions.md) | Architecture Decision Records + the open questions awaiting the owner. |
| [`roadmap.md`](./roadmap.md) | Phased build plan; seed for `.taskmaster/tasks/tasks.json`. |
| [`owner-manual-checks.md`](./owner-manual-checks.md) | Checks that need JD's eyes, ears or hardware, riskiest first. |
| [`bluray-plan.md`](./bluray-plan.md) | Draft for chapters, playing the main feature from a Blu-ray folder and PGS picture subtitles. |

## Research (deep dives, with sources)

| Doc | Scope |
|-----|-------|
| [`research/gpu-decode-pipeline.md`](./research/gpu-decode-pipeline.md) | GPU decode (nvImageCodec/nvJPEG/NVDEC), CUDA↔graphics interop, the wgpu zero-copy limitation, VRAM budgeting, Metal/UMA portability. |
| [`research/cpu-decode-libraries.md`](./research/cpu-decode-libraries.md) | Per-format Rust decode crates: speed, SIMD, scaled-decode, Windows build friction. |
| [`research/windowing-gpu-presentation.md`](./research/windowing-gpu-presentation.md) | winit, refresh-rate detection, wgpu vs ash vs D3D12, low-latency present modes, HDR output. |
| [`research/svg-raw-color.md`](./research/svg-raw-color.md) | SVG (resvg/vello), RAW (embedded-preview fast path), color management (moxcms). |
| [`research/perf-instrumentation-testing.md`](./research/perf-instrumentation-testing.md) | Benchmarking, Tracy/wgpu-profiler, keypress→photon measurement, A/B harness, golden-image TDD, coverage. |
| [`research/prior-art-viewers.md`](./research/prior-art-viewers.md) | How the fastest existing viewers (Photo Mechanic, JPEGView, mpv, …) achieve their speed. |

## Code map

```
crates/
  blaze-core    pure nav / precomputed-random / prefetch / cache-residency  (no I/O, no GPU, fully tested)
  blaze-decode  decode abstraction: decode-to-fit + preview-first, swappable backends
  blaze-render  fit-to-screen geometry today; wgpu presenter later
  blaze-app     the binary: winit event loop wiring it all together
```
