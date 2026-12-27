# Measurements and Reproduction

[Review overview](../pre-1.0-review.md) · Rafael · #309 · 2026-12-26 · Baseline `a45ef275` · Recheck `b079ca43`

**The hidden tree now sleeps.** The cost of a quiet open tree no longer grows with the number of visible folders in these fixtures. A Details miss returns promptly but can still wait indefinitely for facts. See the [verdict and reproductions](core.md) for the remaining correctness issues.

## Setup

Apple M5 Ultra, 96 GiB, macOS 27.2 arm64, Rust 1.97.0, locked release profile, default features. An isolated `git archive`, its own Cargo target and a disposable profile kept concurrent development and personal media out. Synthetic inputs only. GitHub Actions showed no in-progress run at the timing checks. No GUI, hardware presentation, physical input, audible playback, external model service or personal catalogue was used.

The [review probe](review_probe.rs) exercises existing APIs and standalone synthetic loops. The first tables compare freshly built revisions. The original lab record below retains its own final replay and earlier checks on variation. All times below are milliseconds unless otherwise labelled. Probe percentiles use sorted sample index `floor((n−1) × p)` for p between 0 and 1. The probe uses five warmups per timed loop except the walk, which discards one run. Numbers below 0.001 ms are close to timer granularity.

## Independent Recheck · 2026-12-26

All new tables are Rafael's runs. A is `a45ef275` and B is `b079ca43`. Ran A1, B1, B2, A2 sequentially on the same machine with separate exports and targets, identical options and one synthetic navigation corpus. This compares whole revisions. Small changes cannot be assigned to a particular patch. [Rowan's handoff](../pre-1.0-review.md#handoff) began at `85c0410b` and was updated with the spinner patches. Its Mac and Windows app, large-tree scrolling, processor and real-photo figures are Rowan's or Ember's. None are inputs to these tables.

### #310 · Hidden and Visible Reads

`ed2ba8b1`, `cbc9b2aa` (test only), `9c0c6b5d` and `b079ca43`. Twenty fresh processes per build, 120 synthetic ticks per case. Every run agreed. Counts are ticks requesting a wake within one frame after a controlled completion. In B, the strip settled before delivery and the probe counted *all* requested deadlines as well.

| State | A frame wakes | B frame wakes | B any deadline | B pending paths before → after reveal |
|---|---:|---:|---:|---:|
| Visible | 0 | 0 | 0 | 0 → 0 |
| Tab-hidden | 120 | 0 | 0 | 1 → 0 |
| Closed | 120 | 0 | 0 | 1 → 0 |
| Thumbnails | 120 | 0 | 0 | 1 → 0 |

B reported no pending work in any of these settled states. A retained work in all three hidden cases. The separate no-reply, re-root, reopen and expansion checks are in [core section 1](core.md). A pending path can remain in memory without requesting another frame.

### #311 and #312 · Caller and Completion

`e76fbc4d` and `87a701af`. **Microseconds, p50 / p95 / p99.** Prepared core ticks use 250 timed samples per case. Each Details case uses 100. Same dimensions and fixtures as the original lab below. The original synthetic tree had no receiver. A connected control follows.

| Work | A1 | B1 | B2 | A2 |
|---|---:|---:|---:|---:|
| 100 open | 7.792 / 7.916 / 8.000 | 3.084 / 3.208 / 3.750 | 2.541 / 2.625 / 2.666 | 7.916 / 8.042 / 8.583 |
| 1,000 open | 65.667 / 69.167 / 70.625 | 2.708 / 2.792 / 3.292 | 2.500 / 2.625 / 2.708 | 66.375 / 68.750 / 70.583 |
| 10,000 open | 617.541 / 639.625 / 648.958 | 2.542 / 2.625 / 2.708 | 2.167 / 2.292 / 2.375 | 635.584 / 654.791 / 667.083 |
| 50,000 open | 3322.750 / 3426.833 / 3466.750 | 1.750 / 1.833 / 1.875 | 1.583 / 1.792 / 1.834 | 3409.375 / 3491.959 / 3497.334 |
| 50,000 closed | 0.958 / 1.000 / 1.000 | 1.541 / 1.583 / 1.584 | 1.541 / 1.584 / 1.625 | 0.958 / 1.000 / 1.042 |
| Details miss, caller | 28008.583 / 30041.833 / 30051.584 | 29.375 / 45.375 / 50.875 | 30.917 / 44.584 / 50.083 | 28198.000 / 30056.792 / 30073.375 |
| Details through completion | 28008.583 / 30041.833 / 30051.584 | 25842.583 / 31118.792 / 31473.583 | 26844.125 / 30382.250 / 30423.083 | 28198.000 / 30056.792 / 30073.375 |
| Details hit | 0.042 / 0.084 / 0.084 | 0.042 / 0.084 / 0.084 | 0.042 / 0.084 / 0.084 | 0.042 / 0.084 / 0.084 |
| Text, 10,000 paragraphs | 137.875 / 141.667 / 142.875 | 179.166 / 205.833 / 207.791 | 170.708 / 196.000 / 196.334 | 140.375 / 146.334 / 158.542 |

A did the 20 ms synthetic read inline, so its caller and completion are one observation. B asserts a different reader thread. The first timer stops on return from `ensure_exif_cached`, the second after collecting a result with a 1 ms polling sleep. Both allow scheduler oversleep. Neither measures time until a real panel redraw. Hits caused no further reads. Closed-panel work rose slightly in these runs. The Text control still scales with cached content.

**Connected receiver control, µs, p50 / p95 / p99.** Added an empty channel, the appropriate `FsTreeIo` for each revision and a fully loaded tree. No real reads. Both builds held 250 timed samples per case. B checked that `looked_at` caught up to the version and the pending set stayed empty. Two consecutive row requests held different allocations on A and the same `Arc` on B.

| Children | A | B |
|---|---:|---:|
| 100 open | 15.375 / 18.250 / 20.875 | 2.250 / 2.334 / 2.583 |
| 1,000 open | 102.792 / 130.125 / 133.833 | 2.250 / 2.333 / 2.375 |
| 10,000 open | 641.750 / 798.083 / 810.041 | 1.958 / 2.042 / 2.125 |
| 50,000 open | 3363.584 / 3533.458 / 3581.875 | 1.584 / 1.708 / 1.791 |
| 50,000 closed | 1.000 / 1.042 / 1.084 | 1.417 / 1.500 / 1.542 |

**Facts and memory.** Parsing one synthetic Make tag took 1.750 / 1.916 / 2.042 µs in B1 and 0.875 / 0.958 / 1.125 µs in B2 (1,000 parses each). This is a tiny in-memory fixture. Rowan's typical-photo parse times and roughly 1 KB retained are a different workload. I measured 616 bytes inline for `ItemDetails` plus at least 57 bytes for this field, including the pair of string headers. Excludes capacity slack, allocator, shared ownership and map overhead. The parser retained 32,768 bytes for two long prompts. Inserting cloned entries and ticking with an item displayed kept 1,280 and trimmed 1,281 to 1,024. The 40 MiB figure in [core section 3](core.md) counts prompt bytes alone. I did not measure peak RSS.

### Navigation Control

**Milliseconds, p50 / p95 / p99.** Same `nav_bench` setup and percentile rule as original section 4. Panels closed, prepared first image. The held samples were 968, 969, 969 and 970 respectively.

| Interaction (n) | A1 | B1 | B2 | A2 |
|---|---:|---:|---:|---:|
| Tap, caught up (40) | 0.093 / 0.140 / 0.174 | 0.092 / 0.136 / 0.173 | 0.093 / 0.141 / 0.369 | 0.093 / 0.116 / 0.116 |
| Tap, sharp (40) | 0.093 / 0.140 / 0.174 | 0.093 / 0.137 / 0.173 | 0.094 / 0.141 / 0.369 | 0.093 / 0.116 / 0.116 |
| Back and forth (40) | 0.074 / 0.116 / 0.117 | 0.077 / 0.151 / 0.153 | 0.087 / 0.124 / 0.146 | 0.085 / 0.118 / 0.134 |
| Held, core tick | 0.145 / 0.287 / 0.333 | 0.145 / 0.279 / 0.338 | 0.143 / 0.277 / 0.337 | 0.145 / 0.276 / 0.347 |
| Resize, sharp (12) | 37.434 / 37.530 / 37.530 | 37.429 / 37.527 / 37.527 | 37.422 / 37.525 / 37.525 | 37.428 / 37.532 / 37.532 |

All four held runs advanced 64.8 photos/s in this harness. No clear shift in held tick cost. B2's 0.369 ms tap p99 is one sample. These runs do not establish frame delivery, cold-start cost, standby CPU use or host parity.

<details>
<summary>Other unchanged lab controls from the paired runs</summary>

The original probe also ran the iterator, string and selection loops. Same fixtures as original section 3, 100 samples per run. These are controls only. **Microseconds, p50 / p95 / p99.**

| Work | A1 | B1 | B2 | A2 |
|---|---:|---:|---:|---:|
| Walker, nested first | 155.000 / 160.208 / 174.708 | 151.333 / 159.917 / 177.042 | 155.208 / 175.250 / 189.917 | 152.500 / 156.750 / 171.333 |
| Nested all | 8057.833 / 8183.750 / 9143.625 | 7852.791 / 8388.917 / 8836.459 | 8081.625 / 8852.875 / 9763.666 | 7894.292 / 8033.875 / 8235.166 |
| Flat first | 10160.792 / 10326.875 / 10663.042 | 10016.000 / 10220.917 / 10399.042 | 9978.833 / 10163.000 / 10247.542 | 10052.292 / 10450.500 / 10620.959 |
| Flat all | 10247.667 / 10415.500 / 10750.209 | 10103.083 / 10307.834 / 10485.667 | 10065.917 / 10254.250 / 10334.708 | 10139.333 / 10597.083 / 10710.917 |
| 100k names, convert | 1930.625 / 1970.166 / 1973.375 | 2062.291 / 2153.875 / 2171.208 | 2080.541 / 2158.750 / 2167.375 | 1906.750 / 1974.667 / 2026.292 |
| 100k prepared | 304.709 / 313.042 / 321.375 | 306.208 / 315.792 / 329.875 | 306.000 / 313.334 / 324.833 | 302.167 / 308.875 / 325.375 |
| 1M names, convert | 19282.959 / 19749.458 / 19974.000 | 21055.417 / 21809.250 / 21893.125 | 20798.791 / 21327.833 / 21770.417 | 19222.750 / 19623.291 / 19711.834 |
| 1M prepared | 3060.459 / 3114.042 / 3183.375 | 3077.125 / 3123.250 / 3137.125 | 3083.250 / 3118.542 / 3134.334 | 3046.958 / 3104.041 / 3217.833 |
| 16 random, 10,000 | 87.708 / 87.875 / 88.375 | 87.709 / 87.917 / 88.042 | 87.750 / 87.917 / 88.000 | 87.708 / 87.958 / 88.042 |
| 16 random, 100,000 | 876.792 / 894.333 / 895.791 | 876.791 / 896.375 / 899.375 | 876.583 / 893.583 / 896.208 | 876.875 / 895.625 / 898.667 |
| 16 random, 1,000,000 | 8835.708 / 8892.625 / 8950.333 | 8834.917 / 8906.667 / 9009.625 | 8837.750 / 8948.958 / 9078.500 | 8837.959 / 8936.625 / 9078.625 |

</details>

### Which Tests Catch the Old Behaviour?

All **174 selected core tests passed** at B, with zero failed or ignored. This includes the initial 40 tree and Details checks. Counts below refer to separate diagnostics. I ran seven unchanged test bodies in disposable examples against both libraries. The harness supplied the revision's own fixtures, created the pending tree through public fields and adapted `FsTreeIo`. Six failed on A, all seven passed on B. A separate count assertion failed on both. No product or in-tree test changes.

| Check in B | What the comparison showed |
|---|---|
| `tree.rs:914,947` hidden and visible waits | Both failed on A with 120 frame requests where the tests expected zero. Both passed on B. `cbc9b2aa` waits out independent Thumbnails work. |
| `tree.rs:987,1034` replacement and retained expansions | The expansion test passed on both, protecting old behaviour. An equivalent hidden re-root sequence requested 120 frames on A and zero on B. The private receiver replacement and late send assertions ran only on B. |
| `tree.rs:1006` and `fs_tree.rs:576` lazy rows and projection | B-only cache and version APIs prevent a literal A run. The connected control found separate buffers on A and reuse on B. The randomized comparison checks freshness against the same row builder. It cannot detect a missing input to that builder. |
| `panels_ui.rs:6112` spinner | In a headless egui harness the final test failed against A (0 ms) and `9c0c6b5d` (16 ms). B met the 64–67 ms request and over-60 s idle assertions. No measured Windows CPU or actual frame rate. |
| `panels_ui.rs:6150` layout | The test passed with B and with a deliberately eager helper that invoked the callback for every row. A separate callback counter on B measured 13 visits per pass at 300,000 rows, height 300 and offset 1,000,000. Count before `rect.intersects` in the regression test. |
| `details_read_tests.rs:113,134` delayed key and failed-read retry | A took 1.501 s against a 500 ms ceiling and attempted 126 reads in 200 ms against one expected. B passed both. Rowan's 131 retries were a separate run. |
| `details_read_tests.rs:184,216` delayed Copy and repeated raw Copy | A reported “No generation metadata” prematurely and blocked on raw Copy. B passed both, including one clipboard effect after repeated requests. |
| `details_read_tests.rs:145,169,323,359` concurrency, hiding, revisit, archive | These full tests ran only on B. Separate controls found no asynchronous photo job and one cached entry after hiding on A, versus an active job then no entry on B. Archive size was immediately `Ready` on A and initially `Loading` on B. The concurrency test releases its gate and does not require three active reads. |
| `details_read_tests.rs:240,288,343` decode, late facts and prompt | B-only internal APIs. The tests cover first/prefetched facts, explicit invalidation and constructing a prompt. No direct A failure established. The prompt test calls a helper. The independent mock below exercised the worker. |

The egui diagnostics used the repository's row, spinner and layout functions and test bodies with the locked libraries in a temporary Rust harness. Only required actions were included. The unused count pill was stubbed. A second isolated harness exercised `TreeRows` from the Rust Mac bridge. No Swift view or winit host ran. The winit target is unsupported on this Mac and the container daemon was unavailable.

### Reproducing the Remaining Cases

Use `--checks-only` with the B probe. The probe prints the observed failures and asserts the controls. A successful exit still requires reading those observations. The headless pool can report its intentional decode error during synthetic navigation.

- `up_during_read` injects both parent and child completion orders. `badges` extends a loaded recursive deck from one to two items without changing the current folder. Check the badge and version after five ticks.
- `saturated` waits for three actual entries into a gated source, rebuilds to a local deck without decoded facts, requests Copy and polls for 500 ms. No clipboard effect before release, one correct effect after release. The gates have a 10 s safety release. The queue has no way to progress if none of the active reads return. I used no network drive.
- `replacement` waits for the worker to drop its source reference, overwrites the file at the same path with an equal-length JPEG before polling and requests Copy again. Two old makes in two copies. Rebuilding fixed the next copy.
- `failure` compares a valid untagged JPEG to an I/O error with the same known size. Compare both the rendered text model and clipboard effects. `consumers` holds the first Details read, checks a PNG signature and a mock on-device prompt, then releases the read and checks Copy. No real clipboard writes, network or AI inference.

## Original Lab Record · `a45ef275`

Sections 1–4 below are the original baseline measurements. The wake loop, row rebuilding and blocking reader describe that revision only.

## 1. A Folder Reply Arrives After the Panel Closes

The fixture gives `AppCore::headless` a one-image source, an expanded root, one pending read and a controlled channel. Change visibility, deliver the reply, simulate 120 ticks, then reveal the tree. Inspect `CoreEffect::SetWake`, the pending set and `work_pending`. Each case was repeated in 20 fresh processes with identical counts.

| State when the reply arrives | Requests within one frame / 120 ticks | Outstanding paths after 120 | Work pending after reveal and one tick |
|---|---:|---:|---|
| Folders visible | 0 | 0 | No |
| Tab-hidden | 120 | 1 | No |
| Closed with the Folders toggle | 120 | 1 | No |
| Switched to Thumbnails | 120 | 1 | No |

This isolates the core's request to wake. It does not count host wakeups or watts. The strip case can also prompt the headless pool's intentional “corrupt image: headless” response. Hide and close reproduce without the strip or any decode. That build counted undrained tree work even when it could not drain it. #310 corrected this.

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

The original slow-source probe asserted that the reader ran on the calling thread. It returned 32 dummy bytes. The test introduces the pause and the OS may oversleep. This establishes synchronous coupling, not a measured disk or SMB latency. Cache hits avoided all additional reads.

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

From the repository root on the Mac, use the original probe from `3da22636` with A and the [updated probe](review_probe.rs) with B. They have different channel fields, row types and thread assertions. The commands assume the pinned toolchain and dependencies are cached. Output goes to the terminal. Fixtures and both targets are temporary. Allow memory for the million-row control.

```sh
(
  set -eu
  review_dir="$(mktemp -d)"
  trap 'rm -rf -- "$review_dir"' EXIT
  export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
  mkdir -p "$review_dir/profile" "$review_dir/nav-fixture"
  export HOME="$review_dir/profile" TMPDIR="$review_dir/profile/" XDG_CONFIG_HOME="$review_dir/profile"
  ffmpeg -nostdin -hide_banner -loglevel error -f lavfi -i 'testsrc2=size=2560x1440:rate=24' \
    -frames:v 180 -threads 4 -q:v 3 "$review_dir/nav-fixture/%04d.jpg"
  probe=.taskmaster/docs/pre-1.0/review_probe.rs
  for rev in a45ef275 b079ca43
  do
    dir="$review_dir/$rev"
    mkdir "$dir"
    git archive "$rev" | tar -xf - -C "$dir"
    dest="$dir/crates/blaze-app-core/examples/review_probe.rs"
    if [ "$rev" = a45ef275 ]
    then
      git show "3da22636:$probe" > "$dest"
    else
      cp "$probe" "$dest"
    fi
    (
      cd "$dir"
      export CARGO_TARGET_DIR="$dir/target"
      cargo build --release --locked --offline -p blaze-app-core --example review_probe --example nav_bench
      for run in $(seq 1 20)
      do
        target/release/examples/review_probe --idle-only
      done
    )
  done
  for rev in a45ef275 b079ca43 b079ca43 a45ef275
  do
    echo "$rev"
    bin="$review_dir/$rev/target/release/examples"
    "$bin/review_probe"
    "$bin/nav_bench" "$review_dir/nav-fixture" 1920 1080
  done
  cd "$review_dir/b079ca43"
  export CARGO_TARGET_DIR="$PWD/target"
  target/release/examples/review_probe --connected-tree
  cargo test --locked --release --offline -p blaze-app-core --lib -- \
    details_read_tests fs_tree:: app_core_impl::tree::tests app_core_impl::meta::tests \
    app_core_impl::nav::tests app_core_impl::export::tests app_core_impl::describe::tests \
    app_core_impl::clipboard::tests app_core_impl::save_rotation::tests app_core_impl::undo::tests \
    media_details::tests trim_caches_bounds details_probe details_generation genmeta::tests folder_tree::tests
)
```

The extra A connected control used the B probe through the end of `ticks`, with `main` calling `ticks(true)`. Omit `asked`, `looked_at` and its assertion. Hold the first vector alive and compare its `as_ptr()` to the next vector's instead of asserting `Arc::ptr_eq`. The separate negative-control and bridge harnesses were disposable. The script runs the maintained probe and selected core tests only.

### Original Test Selection

The following historical filters ran inside the A export with the same disposable environment and offline dependencies. They are separate from the 174 in the recheck. Count the picker subprocess once and exclude an overlapping earlier run.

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
