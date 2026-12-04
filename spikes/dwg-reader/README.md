# DWG reader spike (acadrust)

Throwaway measurements behind the DWG decision (task #169). On 2026-12-01 they kept DWG out
("DXF yes, DWG no", for the download size); on 2026-12-03 the owner chose to bundle acadrust
after all. Kept here so the numbers can be re-run when acadrust is bumped.

- `parse/`: reads every DWG and DXF named on the command line with acadrust, inside
  `catch_unwind`, and prints the time, entity and block counts per file, then an entity census.
- `size-base/` and `size-acad/`: the same small program without and with acadrust, built with the
  app's release profile. `measure-size.sh` builds both and prints raw, stripped and compressed
  sizes; the difference is what acadrust adds. The app's real cost is at most this, since it
  already links some of acadrust's dependencies (measured in the app separately; see the plan).
- `fetch-corpus.sh DIR`: downloads the test drawings (below) into `DIR/files`.

## The test set

LibreDWG's public test drawings, from <https://github.com/LibreDWG/libredwg> under
`test/test-data`: the top folder plus `2000`, `2004`, `2007`, `2010`, `2013`, `2018`, `r13` and
`r14`. 131 DWGs (R13 to 2018), 113 DXFs, and 75 JPGs: AutoCAD's own renderings of many of the
DWGs, which make a fidelity reference. About 36 MB. The files are not copied into this repo:
they are LibreDWG's test data, and the script fetches the current copies.

```sh
./fetch-corpus.sh ~/scratch/cadcorpus
(cd parse && cargo build --release)
cd ~/scratch/cadcorpus && find files -type f \( -iname '*.dwg' -o -iname '*.dxf' \) | sort |
  tr '\n' '\0' | xargs -0 /path/to/spikes/dwg-reader/parse/target/release/dwg-parse-spike
./measure-size.sh
```

## Results (acadrust 0.6.9, Apple M-series, release)

- **Parse:** 131 of 131 DWGs and 112 of 113 DXFs read, no panics. The one failure is
  `example_2004.dxf` ("Not implemented: DATATABLE cell type 6"). A typical file reads in about
  2 ms; the largest (`2018/Dynblocks.dwg`, 47k entities) in about 25 ms.
- **Size (2026-12-03 re-run):** base 0.44 MB stripped / 0.19 MB gzip-9; with acadrust 4.45 MB
  stripped / 2.06 MB gzip-9. So about +4.0 MB installed and +1.9 MB compressed, before
  subtracting what the app already links.
- **Entity census** (top level of model space, whole set): Line 100k, Arc 2.0k, LwPolyline 1.6k,
  Point 1.4k, MText 1.2k, Insert 684, Spline 630, Solid 568, Ellipse 468, Circle 366,
  Dimension 350, Face3D 301, then a long tail (Text, ATTDEF, 3D solids, raster images, hatches,
  viewports, regions, wipeouts, multileaders, MLINE, XLINE/RAY, tables, underlays).

## Other DWG options weighed (2026-12-01)

- LibreDWG (GPLv3+): can't be linked into the app. ODA's SDK: paid.
- `cadkit-dwg` and `cadrender-dwg` (MIT/Apache-2.0): surveyed, not tested; weeks to two months
  old with few users, so passed over for acadrust's track record.
- `behin-dwg`: GPL-3.0.
