# pdftext probe (task #182.1)

A throwaway evaluation of [pdftext 0.3.0](https://docs.rs/crate/pdftext/0.3.0) as the Windows
source of a PDF page's text and glyph boxes. Nothing here ships; results are in
`.taskmaster/docs/pdf-plan.md` under "Windows x64 pdftext evaluation". Outside the workspace
(`exclude = ["spikes"]`), so it builds on its own. Since the evaluation it builds against the copy Blaze
ships, `crates/blaze-decode/vendor/pdftext` (`[patch.crates-io]`), so its fuzz loop tests that
patch: 100,000 mutations of 38 seeds, no panics (upstream: 2 in 20,000).

- `src/text.rs`: a page's text layer from pdftext's letters, as the Mac's `PageText` has it: text
  in content order, explicit spaces kept, a space for a gap over 0.10 em, a line break when the
  baseline moves, ligature presentation forms expanded, right-to-left lines turned to logical
  order, and one normalized top-left box per char with the crop box and `/Rotate` applied. Its
  tests are the handoff's first checks (one space, the left column in both directions, the Mac's
  cropped and rotated hit) plus ligatures, RTL, CJK and combining marks.
- `src/main.rs`: `corpus <list> <out.csv>` (timings and word agreement with Poppler's
  `pdftotext` for every file in a list), `spacing`, `diag`, `fonts`, and `mem <file> [page]`
  (private bytes at each stage, including the `Arc<Vec<u8>>` to `Arc<[u8]>` copy).
- `src/bin/hostile.rs`: `fanout <depth> <n>`, `stream <MB>` and `fuzz <iterations> <seeds…>`.
  Run the first two in a child process with a timeout: they are built to exhaust memory.

## Run

```sh
mkdir -p fixtures
python gen_fixtures.py fixtures          # the hand-written Helvetica PDFs
# The embedded-font PDFs (ligatures, Arabic, Hebrew, CJK, combining marks, CSS columns) are
# printed by Chrome from html/*.html with a throwaway profile, and not committed (they embed
# font subsets). PowerShell, per file:
#   chrome --headless=new --user-data-dir=<scratch> --no-pdf-header-footer
#          --print-to-pdf=fixtures\<name>.pdf file:///<this dir>/html/<name>.html
cargo test --release                     # needs pdftotext (Poppler) only for the corpus tools
cargo run --release -- corpus <list.txt> corpus.csv
cargo run --release --bin hostile -- fuzz 20000 fixtures/*.pdf
```

Keep corpus lists and CSVs local: they name private files.
