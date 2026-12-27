# Search Lab · Names, Tags and Exact Vectors

[Product plan](../blaze-search-plan.md) · Rafael · 2026-12-27 · Synthetic research only

**Show prefix results immediately. Keep arbitrary one- and two-character substring scans off the typing path.** At ten million rows the first 50 prefix matches arrived in about 0.044 ms at p95, while an absent two-character substring took nearly a second. A narrow structured query was also cheap. In a separate in-memory experiment, exhaustive scoring over one million vectors took 27–28 ms at p95 on one CPU thread.

These are three different workloads. The results support trying a local relational index and exact visual retrieval first. They do not demonstrate a complete search product, real-world relevance, encryption performance, a Linux server or a network round trip.

## What Ran

- Apple M5 Ultra, 96 GiB, macOS 27.2 arm64. Python 3.15.3 with SQLite 3.55.0 and FTS5. Rust 1.97.0, optimized for the local CPU. Synthetic inputs and disposable profiles. No Viewer build, media corpus, network connection to a server or user index.
- [Filename probe](search_probe.py) creates a fresh local SQLite file inside a headless child process per size. The parent issues fixed query types over private pipes. Wall time includes JSON encoding, IPC, query, result materialization and decoding. It excludes startup, rendering, path resolution and original media access. It accepts no source paths and writes no fixtures outside temporary directories.
- Two sweeps in opposite order, 100k → 1M → 10M → 10M → 1M → 100k. Prepared queries against a just-built index. No cold-cache claims. Five warmups before 200 samples, one warmup before 12 expensive scans. Nearest-rank percentiles. With 12 samples p95 and p99 both equal the maximum. Treat those as scale checks.
- One synthetic parent per hundred rows. Each group of 60 contains 12 audio tracks, 36 photos and 12 other files. Short unique ASCII basenames, integer parent IDs and repeated synthetic tags. Full paths, stable cross-device identities, text bodies, previews, vector payloads, authorization, UI and encryption are absent. These compact rows differ from the [capacity scenarios](storage-research.md).
- Every timed answer is compared with a deterministic expected result. An independent connection sees a tagged track after the first 10,000-row commit. After timing, rename one item and check both removal of the old substring and presence of the new one in the same index. This manual transaction does not test filesystem monitoring.

## Prepared Queries

Milliseconds, **p95 in the ascending / descending sweep**. Times for an exact file, structured tags and first-page results cover different result counts. The indexed and unindexed eight-digit tests use the same pattern generator and known hit count. The unindexed scan must check for further matches.

| Query | n per sweep | 100k | 1M | 10M |
|---|---:|---:|---:|---:|
| Artist and year, 12–50 tracks | 200 | 0.0354 / 0.0229 | 0.0250 / 0.0249 | 0.0649 / 0.0628 |
| Exact filename | 200 | 0.0187 / 0.0144 | 0.0160 / 0.0155 | 0.0212 / 0.0255 |
| Two-character prefix, 50 rows | 200 | 0.0431 / 0.0423 | 0.0407 / 0.0423 | 0.0438 / 0.0429 |
| Common infix, 50 rows | 200 | 0.0798 / 0.0780 | 0.0937 / 0.0979 | 0.1030 / 0.1110 |
| Eight-digit infix, one row | 200 | 0.6172 / 0.6468 | 0.8299 / 0.7983 | 2.5930 / 2.5546 |
| Same infix, full scan | 12 | 3.9137 / 3.9786 | 34.1624 / 33.1873 | 388.5507 / 382.7231 |
| Two characters, no match | 12 | 8.5225 / 8.4817 | 87.2295 / 85.8090 | 953.9508 / 998.2222 |
| Three characters, no match | 200 | 0.0275 / 0.0271 | 0.0297 / 0.0307 | 0.0442 / 0.0331 |

The indexed infix uses random valid IDs such as `LIKE '%01234567%'` on an external-content FTS5 trigram table with `detail=none`. The prefix is case-sensitive `GLOB 'ph*'` on the ordinary name index. A two-character miss (`zz`) took orders of magnitude longer than a three-character miss (`zzz`). [SQLite's trigram documentation](https://sqlite.org/fts5.html#the_trigram_tokenizer) describes short-pattern limits and the restrictions on `LIKE` with `ESCAPE`.

**Interaction proposal.** Immediately show exact and prefix matches, while indicating when broader matching is pending. Schedule a cancellable wider search if the user pauses or explicitly asks for it. A prefix miss must never be presented as proof that a substring does not exist. Test wildcard punctuation, literal underscores and percent signs, normalization, accents, short non-Latin terms and long paths before picking a production tokenizer. The sets of numeric hits differ in sample count and warmups, so these runs are not matched-pair speedup statistics.

<details>
<summary>Ten-million-row tails · p50 / p95 / p99 in milliseconds</summary>

| Query | First build | Second build |
|---|---:|---:|
| Artist and year, 12–50 tracks | 0.0496 / 0.0649 / 0.0838 | 0.0499 / 0.0628 / 0.0801 |
| Exact filename | 0.0198 / 0.0212 / 0.0241 | 0.0201 / 0.0255 / 0.0323 |
| Two-character prefix, 50 rows | 0.0403 / 0.0438 / 0.0452 | 0.0400 / 0.0429 / 0.0453 |
| Common infix, 50 rows | 0.1003 / 0.1030 / 0.1058 | 0.1009 / 0.1110 / 0.1371 |
| Eight-digit infix, one row | 2.2161 / 2.5930 / 2.7564 | 2.1846 / 2.5546 / 2.7306 |
| Same infix, full scan | 384.2474 / 388.5507 / 388.5507 | 376.9583 / 382.7231 / 382.7231 |
| Two characters, no match | 947.4262 / 953.9508 / 953.9508 | 939.8862 / 998.2222 / 998.2222 |
| Three characters, no match | 0.0311 / 0.0442 / 0.0629 | 0.0308 / 0.0331 / 0.0359 |

</details>

## Build and Storage

File lengths in bytes, identical across both builds. Times are seconds in the same sweep order. Base includes table, name index and partial artist/year/album/track index. The second phase adds a trigram index on the basename alone. SQLite used full synchronous commits and a rollback journal. The timing starts after schema and sequence setup.

| Items | Base bytes | Trigram increment | Total bytes | Base s | Trigram s |
|---|---:|---:|---:|---:|---:|
| 100,000 | 7,786,496 | 2,772,992 | 10,559,488 | 0.056 / 0.058 | 0.051 / 0.051 |
| 1 million | 77,164,544 | 30,134,272 | 107,298,816 | 0.976 / 0.971 | 0.758 / 0.744 |
| 10 million | 786,964,480 | 287,813,632 | 1,074,778,112 | 14.683 / 14.454 | 10.130 / 10.131 |

First 10,000 generated rows visible to the second connection in 4.9–5.1 ms across the six runs. Rows were **generated inside SQLite**. Reading real directories, opening files, extracting tags and building full-text or model evidence could dominate time to first use. The steady file length excludes temporary build space, journals, memory and writes over time.

## Vector Storage

A second mode creates 50,000 separate 2,048-byte BLOBs in a fresh rowid table with an integer primary key, no secondary indexes and no compression. It verifies total payload and actual page size, closes the file and reads its logical length. This is a layout control using zero-filled bytes. It does not measure allocated disk blocks.

| SQLite page bytes | File bytes | Bytes per vector |
|---:|---:|---:|
| 4,096 | 205,303,808 | 4,106.08 |
| 8,192 | 136,716,288 | 2,734.33 |
| 16,384 | 117,129,216 | 2,342.58 |
| 65,536 | 105,840,640 | 2,116.81 |

The smallest page size tried here costs almost double the payload. Compare packed blocks, compression or reduced precision, lookup cost and encrypted page updates alongside disk use before choosing a layout. A larger page changes read and write costs. Keep sensitive vector data within the protection boundary. See the [SQLite file format](https://sqlite.org/fileformat2.html#b_tree_pages).

## Exact Retrieval

[Vector probe](vector_probe.rs) scans prepared arrays, one CPU thread, no GPU or specialized library. Each vector has 512 float32 values drawn from ±1 with a deterministic seed. All norms are equal. The query is a copy of an eligible row. The probe keeps the best 50 scores, checks the top result on every sample and compares the full top 50 with a separate reference sort on 100,000 rows for each stride. The full allocation is 2,048,000,000 payload bytes. Allow memory overhead.

Milliseconds, **p50 / p95 / p99**, five warmups and 100 timed queries per case in each of two processes. The smaller candidate set scores every hundredth row, a controlled approximation to a precomputed filter. Selecting those rows, generating embeddings, database access and decrypting data are outside the timed loop.

| Stored rows considered | Scored candidates | Run 1 | Run 2 |
|---|---:|---:|---:|
| 100,000 | 100,000 | 2.667 / 2.734 / 2.769 | 2.678 / 2.726 / 2.752 |
| 100,000 | 1,000 | 0.043 / 0.054 / 0.059 | 0.041 / 0.043 / 0.048 |
| 1 million | 1 million | 26.991 / 27.337 / 27.515 | 27.062 / 28.057 / 28.420 |
| 1 million | 10,000 | 1.089 / 1.150 / 1.156 | 1.090 / 1.180 / 1.233 |

This tests arithmetic and memory traversal. The inputs cannot establish semantic accuracy or a production latency guarantee. A large collection may not fit in RAM. Use exact scoring as the reference for an approximate index, with real embeddings, a hard metadata filter and recall at 10 and 50. Include a less powerful CPU and the intended server before choosing a crossover point.

## Replay

From the repo root, allow a few GiB of free space. Run sequentially. The database probe expects FTS5 with trigram support. The vector probe uses the repo's pinned Rust compiler. All fixtures and binaries are disposable. For a quick check run only the first command below without its six size arguments. The worker creates its own temporary home. For the recorded runs the outer process also had a disposable home.

```sh
python3 -I -B .taskmaster/docs/blaze-search/search_probe.py 100000 1000000 10000000 10000000 1000000 100000
python3 -I -B .taskmaster/docs/blaze-search/search_probe.py --packing
python3 -I -B - <<'PY'
from pathlib import Path
import tempfile,os,subprocess
with tempfile.TemporaryDirectory() as d:
    env = os.environ.copy()
    env.setdefault('RUSTUP_HOME', str(Path.home()/'.rustup'))
    env.setdefault('CARGO_HOME', str(Path.home()/'.cargo'))
    env.update(HOME=d,TMPDIR=d+'/',XDG_CONFIG_HOME=d)
    program=Path(d)/'vector_probe'
    subprocess.run(['rustc','--edition','2021','-D','warnings','-C','opt-level=3','-C','target-cpu=native',
                    '.taskmaster/docs/blaze-search/vector_probe.rs','-o',program],env=env,check=True)
    for _ in range(2):
        subprocess.run([program],env=env,check=True)
assert not Path(d).exists()
PY
```

## Handoff

**2026-12-27 · Follow-up at `975b5eca`.** Replayed the 100,000-row filename smoke check, packing controls and one-million-vector reference checks on macOS arm64. Keep these synthetic baselines distinct from the [later storage measurements](storage-research.md#measured-follow-up) and [Viewer recheck](reuse-audit.md#viewer-recheck).

**2026-12-27 · Rafael · `82590ff2` · macOS arm64.** Both probes passed their synthetic checks. These research scripts do not implement the production service. Repeat with real consented fixtures, encrypted storage, concurrent updates and instrumented client filesystem calls before turning provisional targets into release criteria.
