# What Blaze Search Can Reuse

[Product plan](../blaze-search-plan.md) · Research B · Rafael · 2026-12-27 · baseline `82590ff2` · recheck `975b5eca`

**Keep the tag parser independent and use Viewer’s existing file open.** The music trial used the parser without a GUI or playback stack. Search answers from its index. Opening a result deliberately hands control to Viewer, including normal folder navigation. See the [recheck](#viewer-recheck) for the difference between discovery permissions and launch policy.

Keep one repository. Give Search its own engine, desktop shell and optional server host. Test the same engine with no display from day one. Ship the desktop as soon as its own checks pass. Server installation, remote access and offline synchronization have separate release gates.

## What the Dependency Graph Actually Contains

At the baseline revision `82590ff2` the [workspace](../../../Cargo.toml#L13) already separated several reusable libraries. I measured the normal Cargo dependency graph in a disposable export on macOS arm64, using the pinned Rust and Cargo 1.97.0 and the checked-in lockfile.

| Roots selected together | Linux x64 | Mac arm64 | Windows x64 |
|---|---:|---:|---:|
| `blaze-tags` | 1 | 1 | 1 |
| `blaze-core` | 1 | 1 | 1 |
| `blaze-source` | 62 | 64 | 63 |
| `blaze-source` + `blaze-tags` | 63 | 65 | 64 |
| `blaze-decode` | 219 | 219 | 264 |
| `blaze-source` + `blaze-tags` + `blaze-decode` | 257 | 258 | 283 |
| `blaze-ui` | 55 | 53 | 55 |
| `blaze-app-core` | 382 | 382 | 423 |
| `blaze-cli` | 396 | 396 | 439 |

Each cell counts distinct package name and version pairs **including roots**, with default features. Shared dependencies count once. Commands ran separately for each cell. The following example uses an export of the pinned revision with dependencies cached.

```sh
set -o pipefail
cargo tree --locked --offline --target x86_64-unknown-linux-gnu -e normal \
  --prefix none --format '{p}' -p blaze-source -p blaze-tags -p blaze-decode |
  awk 'NF >= 2 {print $1, $2}' | LC_ALL=C sort -u | wc -l
```

Change the `-p` arguments per row. Other targets were `aarch64-apple-darwin` and `x86_64-pc-windows-msvc`. I also repeated the single-root source, decode and app-core commands with `--no-default-features`. Their package sets were unchanged on all three targets. Turning off defaults alone leaves the full decoder graph in place. Even [source access](../../../crates/blaze-source/Cargo.toml#L8) includes DVD, ZIP and 7-Zip support.

These are source graph measurements. They exclude dev and build edges, native libraries supplied outside Cargo, model files and the standard library. They do not measure binary size, load time, actual linkage or target compatibility. Three dependencies deserve closer attention.

- [`blaze-cli`](../../../crates/blaze-cli/Cargo.toml#L19) returns Viewer launch settings. It pulls [`blaze-app-core`](../../../crates/blaze-app-core/Cargo.toml#L27), which includes `ureq` and `blaze-render → wgpu`. A server command-line host needs its own small argument parser. A headless `AppCore` fixture is useful for Viewer tests, but would import the same dependency graph.
- [`blaze-decode`](../../../crates/blaze-decode/Cargo.toml#L36) already works at a lower layer. Its Linux default graph contains no `wgpu`. It brings RAW, drawing and mesh support even for a caller interested only in EXIF. `blaze-encode` has no encoder features in that graph. Selecting `blaze-app-core` enables default encoders, including AVIF via `rav1e`. Check effective features with `--format '{p} | {f}'` on each product root.
- The [Linux Viewer packaging script](../../../scripts/release-linux.sh#L51) enables `ffvideo,livephoto,libheif,linux-pdf`. Treat native codecs and PDF extraction as explicit worker capabilities. Count loaded libraries and verify licences in the eventual server image. An extra three normal packages for `blaze-decode --features ffprobe` on Linux (222 total) says little about the cost of shipping FFmpeg.

### Viewer Comparison Points

These additional graphs use explicit features from the build scripts. Use the same command with the named package and `--features` list. They give each Viewer build a starting point for detecting accidental dependencies when Search joins the workspace.

| Build configuration | Root | Features in addition to defaults | Packages |
|---|---|---|---:|
| [Linux x64](../../../scripts/release-linux.sh#L51) | `blaze-app` | `ffvideo,livephoto,libheif,linux-pdf` | 531 |
| [Mac arm64 Rust bridge](../../../scripts/build-swift-host.sh#L147) | `blaze-mac-ffi` | `ffvideo,export-codecs,avif-asm` | 412 |
| [Windows x64 with optional codecs and assembly](../../../scripts/build-windows.ps1#L75) | `blaze-app` | `libheif,dav1d,ffprobe,export-codecs,avif-asm` | 508 |

The Windows script selects features based on available tools. The Mac count covers the Rust graph alone. Save package names, versions and features from a fresh control build for every comparison. Equal totals could hide a substitution.

## Two Small Executable Checks

I built only `blaze-tags` and `blaze-core` using `cargo build --locked --offline --lib -p blaze-tags -p blaze-core` in the export. A disposable Rust harness called their public APIs on synthetic inputs. These are deterministic byte and routing checks.

### 1. An Album Query Can Start Cheaply

I passed [`tags`](../../../crates/blaze-tags/src/lib.rs#L251) a counting [`ReadAt`](../../../crates/blaze-tags/src/lib.rs#L42) that served an ID3v2.3 header followed by zeroes. Both a 64 MiB and a 4 GiB logical source gave identical results in each case. No audio, real media, network, file reads or cover decode were involved in this fixture.

| Layout | Successful reads | Bytes returned | Result with a 1 MiB read budget |
|---|---:|---:|---|
| Artist, album, year | 2 | 8,352 | All three tags |
| Same plus a 16 MiB attached-picture payload | 3 | 16,544 | All three tags and a reference to the picture |

To repeat, use zero flags and Latin-1 text frames `TPE1`, `TALB` and `TYER` with the values `Band`, `Album` and `1997`. Append an optional `APIC` with encoding zero, JPEG MIME type, front-cover kind, empty description and the zero-filled payload. Return an I/O quota error before any read that would exceed the cumulative budget. Do not call `Picture::load`. At 8 KiB all four combinations retained the three fields **and** returned `Tags::stopped = Some(Refused::Source(...))`. Preserve those useful fields with partial coverage. Other containers and [encoded picture forms](../../../crates/blaze-tags/src/id3.rs#L296) can need larger reads.

**Tagged years need provenance.** In a separate ID3v2.4 probe, `TDRC` set `Field::Date` and `TDRL` alone left it empty. The [current mapping](../../../crates/blaze-tags/src/id3.rs#L219) combines several date fields. Use a tagged-year filter in the first demo. Preserve field origin, precision and multiple values before promising separate recording and release years. Likewise, [`date_taken`](../../../crates/blaze-decode/src/date_taken.rs#L12) treats the camera clock as if it were UTC and can fall back to digitization or modification. A cross-device index needs the evidence behind that value.

### 2. Opening One Match Can Trigger a Folder Walk

The harness confirmed that [one normal file](../../../crates/blaze-core/src/open.rs#L95) under a parent produces a flat `Source::Scan` and a cursor on that file. Two paths produce `Source::Explicit` in order. Retire the earlier suggestion to force every result through an explicit list. Use the ordinary single-file route for Viewer. Keep the no-discovery requirement for Search results and previews.

## Viewer Recheck

**2026-12-27 · `975b5eca` · macOS arm64.** [ADR-025](../decisions.md#adr-025--reading-an-item-looking-beside-it-and-knowing-which-version-it-is-are-three-questions) separates byte access, folder discovery, offered companions, scheduling, file freshness and request generation. #316 and #317 are implemented at this pin. The follow-up task update in `0ef73566` records the working direction on opening and Live Photo deletion.

| Question | Observation and consequence |
|---|---|
| Can the original stay accessible without discovery? | Yes. [`ItemSource::beside`](../../../crates/blaze-source/src/lib.rs#L274) defaults to `None`. Keeping `path` avoids a whole-item request for audio input. Hiding the path made the test source supply every byte. Embedded art still decoded without a folder. |
| Does an explicit list restrict discovery? | No. [`open_plan`](../../../crates/blaze-app-core/src/app_core_impl/open.rs#L21) skips the playlist scan, but [`FsSource`](../../../crates/blaze-source/src/lib.rs#L459) permits discovery. A source can independently offer specific companions through callbacks without granting directory access. |
| Can one slow folder block artwork elsewhere? | **Confirmed and fixed in #315.** At baseline the shared lock covered folder I/O. [The new lookup](../../../crates/blaze-app-core/src/track_picture.rs#L287) releases that lock before looking. The regression test held one lookup open while another folder answered. Only a disc directory consults the album above. |
| Can the receiving build open the selection? | An explicit MP3 was admitted with `ffvideo` and omitted with default features. [Playlist construction](../../../crates/blaze-app-core/src/scan.rs#L640) can fold a same-stem movie beside a still. Targeting the movie kept both. Search retains IDs and ordering and offers a fallback for unsupported files. |
| What still waits? | #317 moved routine discovery for navigation off the critical path on known remote drives. #322 tracks synchronous initial opens. A path through a link may look local. Record open latency separately from result browsing. |
| Does `None` provide a sandbox? | No. Designs and films can contain references followed independently by another reader. Search should skip rendering when it cannot confine reads. #318 tracks later reopens by name. #321 is deferred. Viewer handles paired deletion (#323). |

### Checks and Limits

I ran 68 selected app-core tests with `ffvideo`, six source revision tests, the separate Mac filesystem trace and nine standalone music checks. All passed. Three audio-corpus diagnostics were skipped. Simulated stalls covered another folder progressing, duplicate requests for a settled album, cancellation, slow reads, thumbnails and shutdown. I did not exercise a running shell, a real failing share, Windows ARM64 or Windows and Linux filesystem traces.

The [trace test](../../../crates/blaze-app-core/src/app_core_impl/beside_tests.rs#L251) saw other filesystem calls on the normal controls and no such attempts on the restricted source for two songs, a film, a photo and a design. A separate repeated-cover check saw zero off-item calls with discovery disabled. With discovery enabled, eight requests made one listing in a settled ordinary folder, two for a settled disc and album, and sixteen when the album directory was freshly modified. The [three-second settling rule](../../../crates/blaze-app-core/src/track_picture.rs#L265) explains the latter. A cached cover path still requires metadata and image reads. This tracer cannot observe separate system services.

**Timing interpretation.** Alternating two folders defeats the last-folder cache and measures the path that includes listing. It does not estimate per-track cost when playing through an album. In two runs on an Apple M5 Ultra with local temporary storage, 100 measurements per condition after five warmup pairs, the 4,098-entry folder took 1.430 and 1.517 ms at p95 when alternating with a two-entry folder. Repeating the same settled folder took 0.037 and 0.034 ms at p95. The calls included tag reads and decoding the same small cover with a 96-pixel fit. These are headless worker timings from a development build with `ffvideo`. No network or window was involved.

To repeat the public checks, use a fresh export on a Mac with the pinned toolchain, development FFmpeg and cached Cargo dependencies. Preserve the toolchain locations before switching to a disposable profile. The trace includes denied attempts.

```sh
set -eu
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export HOME="$PWD/test-home" CARGO_TARGET_DIR="$PWD/target" CARGO_NET_OFFLINE=true
export TMPDIR="$HOME/tmp/" XDG_CONFIG_HOME="$HOME"
mkdir -p "$TMPDIR"
cargo test --locked --offline -p blaze-app-core --features ffvideo --lib -- \
  beside_tests:: track_picture:: live_movies:: decode_pool:: readers:: --test-threads=2
cargo test --locked --offline -p blaze-source --lib -- revision::
bash scripts/fs-trace/run.sh
```

## What to Share, in Order

### 1. Catalogue Files Without Loading Viewer

**Search needs its own scan.** The [Viewer walker](../../../crates/blaze-app-core/src/walk.rs#L86) sorts a complete directory before returning children. An inaccessible root yields no entry. A failed listing looks empty, and failed entries and file types drop out. Using this to reconcile an index could remove every record in a disconnected folder.

- Stream bounded batches of permitted regular files. Pause enumeration when the writer falls behind. Publish names before extracting content. Mark each parent complete, excluded, cancelled or incomplete with its scan generation. Only infer removals from a successful, still-current enumeration of that parent. On interruption, retry or reconcile. Revoke access immediately when permissions change.
- Keep the [rule that leaves managed photo libraries closed](../../../crates/blaze-source/src/kind.rs#L102) and [walker fixtures](../../../crates/blaze-app-core/src/walk.rs#L177). Explicitly validate the chosen root, aliases, links, mount boundaries and exclusions. The walker can follow a link at the root while skipping links below it. Keep [Apple Photos](../../../crates/blaze-photos/Cargo.toml#L9) a separate future provider with its own consent. Its current crate depends on Viewer.
- Keep distinct records for every permitted file, including unknown types, with separate fields for kind, available analysis and available open actions. [Viewer classification](../../../crates/blaze-app-core/src/video.rs#L206) and [admission](../../../crates/blaze-app-core/src/scan.rs#L213) are useful references for the last two. Extract a common file-kind table once both clients need it. Test an unknown extension, an extensionless file, a film and still sharing a stem, hidden descendants and two identical basenames on different roots.
- Use [`Revision::of`](../../../crates/blaze-source/src/revision.rs#L31) on the open file as a session freshness check only. Windows now requests change time as well as length and modified time when available. Missing filesystem support, coarse clocks and metadata-only changes limit what can be inferred. A rename or tag edit can invalidate the observation. Never store Viewer’s `Revision`. Keep Search’s own provider evidence, authorization, stable identity and request generation separate. Check again before publishing and keep uncertain labels unresolved.

### 2. Share Readers at Their Smallest Useful Boundary

| Consumer | Existing code worth using | Next experiment |
|---|---|---|
| Music | `blaze-tags` accepts independent sources. [ID3](../../../crates/blaze-tags/src/id3.rs#L212) already distinguishes album artist, performer, disc, track, chapters and embedded lyrics. | Store typed fields and selective text under the user's scope. Test compilation albums, multiple discs, alternate titles, missing tags, corrupt data and quota stops. Keep literal artist and title matches ahead of approximate matches. |
| File I/O | [`Budget`, `Stop` and `MeteredFile`](../../../crates/blaze-app-core/src/metered.rs#L19) already implement byte and seek limits, deadline checks and cancellation. [`MeteredEntry`](../../../crates/blaze-app-core/src/metered.rs#L176) depends on archive access. | If both applications need this adapter, consider moving it with its tests to `blaze-tags` or a small library beside it (#320). Give each caller its own limits. Leave the archive adapter separate. [Open and metadata](../../../crates/blaze-app-core/src/metered.rs#L102) precede the deadline clock. A blocking OS call can outlast that clock. |
| Archives | [`ItemSource::bytes_prefix`](../../../crates/blaze-source/src/lib.rs#L224) can read a whole item and then truncate it. [Disk](../../../crates/blaze-source/src/lib.rs#L509) and [ZIP](../../../crates/blaze-source/src/lib.rs#L962) override it. | Index the outer file first. Require a declared bounded path before inspecting contents. Measure underlying reads, decompression, memory, item count and nesting depth. Skip locked entries. Never persist Viewer passwords. |
| Photo fields | [`read_exif_facts`](../../../crates/blaze-decode/src/metadata.rs#L22) returns display strings and can yield an empty record for undecodable input. [Viewer Details](../../../crates/blaze-app-core/src/media_details.rs#L464) truncates the ordinary field list at 64 KiB after parsing and reads [up to 32 MiB](../../../crates/blaze-app-core/src/media_details.rs#L495) of a photo. | Start with the existing decoder in an optional worker. Return typed fields, origin, units and evidence of truncation or parse failure. Limit memory before decoding. Compare a narrower metadata library only if packaging, memory or start time justifies a split. |
| Previews and vision | [JPEG preview first](../../../crates/blaze-decode/src/thumb.rs#L294), [thumbnail derivation](../../../crates/blaze-decode/src/thumb.rs#L22) and [named decode](../../../crates/blaze-decode/src/lib.rs#L881) offer different costs and fidelity. | Use a bounded preview where adequate. Test orientation, colour, tiny subjects and insufficient resolution against the original. Version preprocessing alongside model and output. Charge pixels, decoder scratch space and model memory. Search owns any approved persistent preview cache. |

### 3. Keep Analysis Providers Optional

- **Text and OCR.** Preserve [PDF page boundaries and extraction refusals](../../../crates/blaze-decode/src/pdf/text.rs#L15). Evaluate the [bounded helper](../../../crates/blaze-decode/src/pdf/text_helper.rs#L532) independently from rendering. Skip locked and disallowed documents. The [current Linux OCR path](../../../crates/blaze-app-core/src/image_text.rs#L471) reports unavailable even though QR decoding works. Distinguish unavailable, incomplete, failed and completed without text.
- **Speech.** [`blaze-speech`](../../../crates/blaze-speech/src/lib.rs#L46) alone advertises no engine by default. The [`ggml` build](../../../crates/blaze-speech/build.rs#L13) needs a native shim and libraries. The [Viewer speech feature](../../../crates/blaze-app/Cargo.toml#L43) also enables `ffprobe` for [audio extraction](../../../crates/blaze-app-core/src/transcription.rs#L19). Share the 16 kHz mono input contract and timed words when the second consumer needs them. Test one backend and track end to end on the actual target before advertising speech support.
- **Timed results.** The [transcript store](../../../crates/blaze-app-core/src/transcription/store.rs#L19) knows coverage intervals but keys the recording by playlist index and generation. Search needs stable item and revision, exact track, language, model version, settings and covered intervals. Preserve corrections separately. [Viewer Find](../../../crates/blaze-app-core/src/transcription/text.rs#L278) matches substrings. For a future timed handoff, test whole-word “rain” against “train” and validate the track and time.
- **AI and model installs.** Reuse suitable [image preparation](../../../crates/blaze-app-core/src/describe.rs#L294) behind an explicit Search provider. Viewer [automatic selection](../../../crates/blaze-app-core/src/app_core_impl/describe.rs#L428) can choose an endpoint. Offline Search must work with networking denied. The [component manager](../../../crates/blaze-app-core/src/components.rs#L5) reconciles installed versions with its compiled manifest. Keep each product's installation records separate. Consider immutable verified model files shared by version only after testing independent upgrades, rollback and uninstall.

### 4. Keep Interactive Work Responsive and Private

Viewer’s [small reader pool](../../../crates/blaze-app-core/src/readers.rs#L241) allows four active jobs, two per place, with room for local reads. The [decode pool](../../../crates/blaze-app-core/src/decode_pool.rs#L928) uses a different strategy after #315. A cancelled read still stuck after 250 ms can trigger temporary extra capacity elsewhere. The blocked read remains charged to its own drive. No permanent local decoder reservation is needed on this evidence. Keep Search queries independent of original-file workers. Bound its queue, coalesce duplicate requests, count blocked reads until they return and test slow sources alongside fresh local requests.

Reuse [`blaze-ui`](../../../crates/blaze-ui/Cargo.toml) controls where appropriate. Keep native hosts and shell dependencies out of the engine. Keep Search focus by stable ID. Never replace a Viewer playlist just because results arrived. On an intentional open, let Viewer use its normal picker rules and navigate the folder. Keep the selected row in Search.

Start with the [explicit transfer policy](architecture.md#the-viewer-boundary). A user may choose to save compatible analysis to an approved location. Validate scope, revision, coverage and producer before accepting it. A session may request existing analysis without handing Viewer a database handle or key. Closing or locking ends subscriptions and discards late replies. Keep queries, prompts, navigation and passive use out of durable job priorities.

## Build and Release Checks

1. **Headless regression check.** Use a disposable directory and write index data separately. Begin with `blaze-tags`, ordinary file attributes and the smallest local search store. Keep the scanner, store and query engine together behind the [same operations](architecture.md#headless-from-day-one). Replay discovery, query, continuation, cancellation and open resolution in process and over a private pipe. Require identical IDs, order, coverage and denials. Query before enumeration completes. Run the headless process without a display, GPU, network or Viewer. Give the client no source mounts.
2. **Separate packages.** Build each product root in a separate locked Cargo invocation with a clean target directory. Keep [workspace CI](../../../.github/workflows/ci.yml#L114) for integration. Before adding server-specific native requirements, separate their build jobs so a missing optional SDK cannot block a desktop-only release. Verify the minimal server has no Viewer core, renderer, GUI, model or decoder dependency. Check actual native linkage, licence notices, binary size, peak memory, open handles, network attempts and writes in addition to Cargo graphs.
3. **Viewer control.** Before each extraction, capture an unchanged Viewer build with the same lockfile and feature set where possible. Compare graphs and installed contents. Run shared parser fixtures in both consumers. Preserve [Viewer privacy](../../../AGENTS.md#privacy) and [performance checks](../../../AGENTS.md#performance), including `viewing_a_*_writes_nothing_to_disk`. In a disposable profile test Search absent, installed but idle, locked and actively indexing. Passive viewing must produce zero Search requests, launches or retained viewing records. Exercise #205 and #260 without Search.
4. **Contention and rollback.** Compare startup, first preview, parked full quality, held-key presentation and playback gaps on the same hardware and corpus, cold and prepared. Record sample counts and p50/p95/p99, separating submission from display. Repeat during a large scan and with stalled reads. Block any unexpected dependency or privacy change and any reproducible regression in display cadence or playback. Disable the affected worker or revert the shared extraction independently. A remote packaging failure defers that capability while the local desktop proceeds through its own checks.

## Reproduce the Library Checks

<details>
<summary>Rust harness for the tag and launch assertions</summary>

Run from a disposable export of `975b5eca` (also tested at `82590ff2`) on a 64-bit host with the pinned toolchain and dependencies already cached. Use a throwaway home. This writes only build output under `target` in the export. Success is a zero exit status. The small ID3v2.4 text frames have lengths below 128, so their size bytes are the same in both tested versions.

```sh
set -eu
export CARGO_TARGET_DIR="$PWD/target"
cargo build --locked --offline --lib -p blaze-tags -p blaze-core
rustc --edition 2021 --extern blaze_tags=target/debug/libblaze_tags.rlib \
  --extern blaze_core=target/debug/libblaze_core.rlib -o target/tag-check - <<'RS'
use blaze_tags::{tags, Field, ReadAt, Refused};
use blaze_core::{plan, Cursor, LaunchInput, Source};
use std::{io, path::PathBuf};

struct Input {
    head: Vec<u8>, size: usize, limit: usize, calls: usize, count: usize,
}

impl ReadAt for Input {
    fn len(&self) -> u64 { self.size as u64 }
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let offset = offset as usize;
        let n = buf.len().min(self.size.saturating_sub(offset));
        if self.count + n > self.limit { return Err(io::ErrorKind::QuotaExceeded.into()) }
        self.count += n;
        self.calls += 1;
        buf[..n].fill(0);
        let k = n.min(self.head.len().saturating_sub(offset));
        if k > 0 { buf[..k].copy_from_slice(&self.head[offset..offset+k]) }
        Ok(n)
    }
}

fn main() {
    let a = PathBuf::from("album/track.mp3");
    let b = PathBuf::from("album/other.mp3");
    let one = plan(LaunchInput::Files(vec![a.clone()]));
    assert_eq!(one.source, Source::Scan { roots: vec!["album".into()], recursive: false });
    assert_eq!(one.cursor, Cursor::At(a.clone()));
    let two = plan(LaunchInput::Files(vec![a.clone(), b.clone()]));
    assert_eq!(two.source, Source::Explicit(vec![a,b]));

    for (version, date) in [(3,b"TYER"), (4,b"TDRC"), (4,b"TDRL")] {
        for art in [0usize, 16<<20] {
            if version == 4 && art > 0 { continue }
            let mut head = b"ID3\0\0\0\0\0\0\0".to_vec();
            head[3] = version;
            let mut frame = |id: &[u8], value: &[u8], extra: usize| {
                head.extend(id);
                head.extend(((value.len()+extra) as u32).to_be_bytes());
                head.extend([0u8;2]);
                head.extend(value);
            };
            frame(b"TPE1", b"\0Band", 0);
            frame(b"TALB", b"\0Album", 0);
            frame(date, b"\x001997", 0);
            if art > 0 { frame(b"APIC", b"\0image/jpeg\0\x03\0", art) }
            let size_field = head.len() - 10 + art;
            for i in 0..4 { head[9-i] = ((size_field>>(7*i))&127) as u8 }
            for size in [64<<20, 4usize<<30] {
                for limit in [8192, 1<<20] {
                    let mut f = Input { head: head.clone(), size, limit, calls: 0, count: 0 };
                    let t = tags(&mut f);
                    assert_eq!(t.get(Field::Artist).next(), Some("Band"));
                    assert_eq!(t.get(Field::Album).next(), Some("Album"));
                    assert_eq!(t.get(Field::Date).next(), (date != b"TDRL").then_some("1997"));
                    if limit == 8192 {
                        assert!(matches!(t.stopped, Some(Refused::Source(_))));
                    } else {
                        assert!(t.stopped.is_none());
                        if version == 3 {
                            let expected = if art == 0 { (2,8352) } else { (3,16544) };
                            assert_eq!((f.calls,f.count), expected);
                            assert_eq!(t.cover().map(|c| c.len()).unwrap_or(0), art as u64);
                        }
                    }
                }
            }
        }
    }
}
RS
target/tag-check
```

</details>

## Handoff

**2026-12-27 · Rafael · Viewer `975b5eca` · macOS arm64.** Replayed the tag and launch assertions and [rechecked Viewer](#viewer-recheck). Keep the single-method discovery boundary and existing shared crates. Defer a general byte-range API until a pathless source actually needs long-form playback. Treat the earlier package counts as a baseline. The earlier recommendation for a special open command is retired.

**2026-12-27 · Rafael · Viewer `82590ff2` · macOS arm64.** Measured Cargo graphs for three targets and ran the two library probes in an isolated export. This baseline motivated the headless experiment and the trace of secondary folder reads. The later decision supersedes the explicit-source recommendation. No product changes, full application build, real media, SMB trace, Linux or Windows execution, model inference or performance comparison. The release checks above remain prospective.
