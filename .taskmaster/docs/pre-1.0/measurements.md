# Measurements and Reproduction

[Review overview](../pre-1.0-review.md) · Rafael · #309 · 2026-12-26 · Baseline `a45ef275`

**The strongest result is a reproducible idle-work bug.** The largest measured costs depend on workload. They identify where to spend engineering time and do not establish user-facing latency.

## Setup

Apple M5 Ultra, 96 GiB, macOS 27.2 arm64, Rust 1.97.0, locked release profile, default features. An isolated `git archive`, its own Cargo target and a disposable profile kept concurrent development and personal media out. Synthetic inputs only. GitHub Actions showed no in-progress run at the timing checks. No GUI, hardware presentation, physical input, audible playback, external model service or personal catalogue was used.

The [review probe](review_probe.rs) exercises existing APIs and standalone synthetic loops. The main tables use the final replay. Earlier runs provide a check on variation. All times below are milliseconds unless otherwise labelled. Probe percentiles use sorted sample index `floor((n−1) × p)` for p between 0 and 1. Five warmups per timed loop except the walk, which discards one run. Numbers below 0.001 ms are close to timer granularity.

## 1. A Folder Reply Arrives After the Panel Closes

The fixture gives `AppCore::headless` a one-image source, an expanded root, one pending read and a controlled channel. Change visibility, deliver the reply, simulate 120 ticks, then reveal the tree. Inspect `CoreEffect::SetWake`, the pending set and `work_pending`. Each case was repeated in 20 fresh processes with identical counts.

| State when the reply arrives | Requests within one frame / 120 ticks | Outstanding paths after 120 | Work pending after reveal and one tick |
|---|---:|---:|---|
| Folders visible | 0 | 0 | No |
| Tab-hidden | 120 | 1 | No |
| Closed with the Folders toggle | 120 | 1 | No |
| Switched to Thumbnails | 120 | 1 | No |

This isolates the core's request to wake. It does not count host wakeups or watts. The strip case can also prompt the headless pool's intentional “corrupt image: headless” response. Hide and close reproduce without the strip or any decode. The core currently counts undrained tree work even when it cannot drain it. See [the first proposed fix](core.md).

## 2. Work on the Caller

A 1920 × 1080 headless viewport at scale 1, forced ticks, no renderer. One unchanged expanded root with N immediate child folders. No reads are in flight. A second case uses already recognized paragraphs of 80 ASCII characters each. This measures panel model work, excluding OCR itself and both hosts' row layout.

| Work | n | p50 | p95 | p99 |
|---|---:|---:|---:|---:|
| Folders closed, 50,000 children retained | 250 | 0.0009 | 0.0010 | 0.0010 |
| Folders open, 100 children | 250 | 0.0085 | 0.0095 | 0.0104 |
| Folders open, 1,000 | 250 | 0.064 | 0.067 | 0.071 |
| Folders open, 10,000 | 250 | 0.591 | 0.621 | 0.633 |
| Folders open, 50,000 | 250 | 3.195 | 3.333 | 3.425 |
| Text visible, 100 paragraphs | 250 | 0.0030 | 0.0031 | 0.0032 |
| Text visible, 10,000 paragraphs | 250 | 0.114 | 0.124 | 0.137 |
| Details miss, injected 20 ms sleep in `bytes` | 100 | 26.512 | 30.030 | 30.036 |
| Details hit on the same item | 100 | <0.001 | <0.001 | <0.001 |

The other two p95 values for the largest open tree were 3.484 and 3.538 ms. Together the runs put that stress case at about 40–42% of an 8.33 ms refresh interval before host UI or GPU work. This does not describe a normal folder with 50,000 photos and few subfolders. Idle viewers need not tick at all.

The slow-source test asserts that the reader runs on the calling thread. It returns 32 dummy bytes. The test introduces the pause and the OS may oversleep. This establishes synchronous coupling, not a measured disk or SMB latency. Cache hits avoided all additional reads.

## 3. Enumerating and Filtering

Two local, warm fixtures each contain 5,000 empty JPG names and 5,000 empty TXT names. `scan::image_walker` yields 10,000 items in both. A separate `stream_scan` with `Shown::ALL` produces 5,000 playlist entries in both. Supported media admission works as designed. This is not a list of every file.

| Recursive walker, time from start | n | p50 | p95 | p99 |
|---|---:|---:|---:|---:|
| 100 folders of 100, first file | 100 | 0.158 | 0.198 | 0.263 |
| 100 folders of 100, all files | 100 | 8.280 | 8.826 | 9.333 |
| One flat directory of 10,000, first file | 100 | 10.086 | 10.357 | 10.414 |
| One flat directory of 10,000, all files | 100 | 10.184 | 10.471 | 10.510 |

`Walk::read` collects and sorts a directory before returning a child. The outer loop checks cancellation between entries. A huge flat directory or a blocking OS read can therefore dominate time to first hit or cancellation. Production `stream_scan` also has a 150 ms publication interval with early and final cases and an explicit-target gate. Unit tests use zero. The table measures iterator yield, excluding snapshot construction, delivery and paint. Measure first visible result separately.

The next loop builds synthetic 39-byte ASCII paths and collects matching indices for the same literal `day-17`. Both strategies return identical indices. The prepared variant pays for a lowercase copy up front, outside the timed loop. It adds 63,000,000 bytes for one million paths including string headers and excluding allocator overhead. The comparison is a cost model only. It makes no choice of Unicode matching rules, index or production search implementation.

| Work over prepared inputs | n | p50 | p95 | p99 |
|---|---:|---:|---:|---:|
| 100,000 names, lowercase each time | 100 | 1.569 | 1.619 | 1.637 |
| 100,000 names, lowercase already available | 100 | 0.307 | 0.321 | 0.338 |
| 1 million names, lowercase each time | 100 | 16.181 | 16.862 | 17.314 |
| 1 million names, lowercase already available | 100 | 3.096 | 3.174 | 3.216 |
| 16 calls to `Selection::random` with 10,000 selected | 100 | 0.088 | 0.091 | 0.102 |
| Same, 100,000 selected | 100 | 0.890 | 0.931 | 0.948 |
| Same, 1 million selected | 100 | 8.965 | 9.132 | 9.365 |

Earlier million-item p95 values were 17.23–19.67 ms for repeated lowercase conversion and 3.37–3.39 ms with prepared strings. Keep work on a cancellable thread either way. Sixteen random calls are a sensitivity test, not the count guaranteed for a keystroke. The actual window depends on direction, residency and capacity.

**Word matching.** `Page::of_words` with four one-second-spaced tokens, “Rush, brush rushing RUSH.”, returns hits at 0, 1, 2 and 3 seconds for `find("Rush")`. A whole-word query should return 0 and 3 in this example. This test exercises existing Find without running any transcription engine.

## 4. Ordinary Navigation as a Control

The existing [`nav_bench`](../../../crates/blaze-app-core/examples/nav_bench.rs) used 180 synthetic 2560 × 1440 JPEGs fitted to 1920 × 1080, real decode workers, a counting renderer, panels closed and a warmed initial image. Two runs of the same build follow. Timings are p50 / p95 / p99. The benchmark uses index `min(floor(n × p), n−1)`.

| Measurement | Samples per run | Run 1 | Run 2 |
|---|---:|---:|---:|
| Tap to target caught up | 40 | 0.038 / 0.083 / 0.099 | 0.058 / 0.092 / 12.395 |
| Tap to non-preview resident | 40 | 0.038 / 0.083 / 0.099 | 0.058 / 0.092 / 12.395 |
| Back and forth, target caught up | 40 | 0.042 / 0.055 / 0.058 | 0.050 / 0.066 / 0.073 |
| Held, core tick work | 1,169 and 1,016 | 0.186 / 0.239 / 0.330 | 0.158 / 0.322 / 0.359 |
| Resize to non-preview resident | 12 | 31.244 / 31.303 / 31.303 | 37.355 / 37.502 / 37.502 |

The twelve-second held runs advanced 74.9 and 66.3 photos/s. The harness sleeps between ticks and requests an 8.333 ms period. Neither run demonstrates display cadence. The second tap p99 is a single worst sample. Both runs had just one stop sample, already sharp. No conclusion about parked tails, display latency, cold launch, playback, peak memory or the cause of that outlier is warranted. The final RSS sample printed by `peak_mb` cannot establish a peak.

## Replay

From the repository root on the Mac, use a disposable export. The probe creates synthetic names under the temporary directory, removes its own fixtures and writes no personal data. Allow memory for the million-row stress test. Use `--idle-only` after the binary name for the small wake reproduction.

```sh
review_dir="$(mktemp -d)"
git archive a45ef275 | tar -xf - -C "$review_dir"
cp .taskmaster/docs/pre-1.0/review_probe.rs "$review_dir/crates/blaze-app-core/examples/"
(
  set -eu
  cd "$review_dir"
  mkdir -p profile nav-fixture
  export CARGO_TARGET_DIR="$PWD/target"
  cargo build --release --locked -p blaze-app-core --example review_probe --example nav_bench
  export HOME="$PWD/profile" TMPDIR="$PWD/profile/" XDG_CONFIG_HOME="$PWD/profile"
  target/release/examples/review_probe
  ffmpeg -nostdin -hide_banner -loglevel error -f lavfi -i 'testsrc2=size=2560x1440:rate=24' \
    -frames:v 180 -threads 4 -q:v 3 'nav-fixture/%04d.jpg'
  target/release/examples/nav_bench "$PWD/nav-fixture" 1920 1080
)
```

Remove only the disposable export after comparing results. The lab used cached dependencies with `--offline`. The focused tests ran in the same isolated source with disposable profile variables and the pinned Rust and Cargo homes retained. The following selection passed, counting the picker subprocess once and excluding an overlapping earlier run.

```sh
cargo test --locked --release -p blaze-app-core --test picker_privacy
cargo test --locked --release -p blaze-app-core --lib -- \
  transcription:: transcript_tab:: selection:: fs_tree:: walk:: tree::tests:: scan::tests:: \
  keymap:: overlay:: ask_describe_bypasses library_describe a_generation_prompt_never \
  pinned_picker viewing_a_pdf_writes_nothing_to_disk thumbs:: trim_caches_bounds door \
  nav::tests:: panels::tests:: picker_ media_details::tests:: archive_path_bar focus_loss quit::tests::
cargo test --locked --release -p blaze-core --lib -- thumbs:: playlist:: prefetch::
cargo test --locked --release -p blaze-source --lib -- bytes_prefix_is_bounded
```

**404 focused tests passed** (1 + 350 + 52 + 1), zero failed or ignored among those selected. No host build, winit privacy suite, live screen, physical display timing, device tests or FFmpeg playback checks. The synthetic JPEG generator is separate from the app build. No production code changed.

## Next Comparison

Use identical builds, hardware, display mode, corpus and power state. Alternate control and candidate runs. Separate cold, prepared and network conditions. Compare viewer alone, browser hidden, open with no query, exact filter running, metadata loading and optional local work active. Record actual bytes read, simultaneous jobs, cancelled work, peak RAM and VRAM, time to first correct hit and time to coverage. Collect enough independent interactions to interpret tails, aiming for at least 1,000 for p99. Record missed frames and audio underruns separately. Use `--metrics` and `PB_PERF=1` for stages, host presentation timestamps for submitted versus presented frames and a physical measurement for keypress to photon. Use muted `PB_VIDEO_DIAG=1` trials for playback. Repeat on Windows x64, ARM64 and the Linux package with codecs before making platform claims.
