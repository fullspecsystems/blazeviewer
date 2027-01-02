# blaze-source — archive internals (crate-local context)

See the [shared guide](../../AGENTS.md) for privacy and the [app core guide](../blaze-app-core/CLAUDE.md) for deck integration.

## Archive viewing (ZIP + 7z + the tar family + RAR5 + RAR4 + StuffIt) — tasks #30, #102, #103, #423

Wired behind the `ItemSource` seam, decoded via `blaze_decode::decode_named_bytes`
(bytes + extension hint). One classifier — `blaze_source::archive_kind` — answers
every "is this an archive, and which kind?" question (shell `is_archive`
predicates, `scan::open_archive` dispatch, the `LibraryItemKind` door arm, double
extensions like `.tar.gz`, `.cbr`/`.cbz` comics).

- **Two access models:** **lazy** (ZIP via handle pool; plain `.tar` via a
  seek-over-data header index) and **eager decode-to-RAM** (7z; `.tar.gz` /
  `.tar.bz2` / `.tar.zst` / `.tar.xz` — solid streams have no cheap random
  access). 7z pre-flights its RAM budget from the header; a compressed tar has no
  size table, so its budget is enforced **mid-stream** (`OpenError::TooLarge`,
  still refuse-before-reserve).
- **Off-thread opens:** every kind but ZIP opens off-thread
  (`ArchiveKind::background_open`) through the one worker entry
  `scan::load_archive`, with determinate progress + Cancel.
- **Hostile-bytes hardening (tar):** metered PAX/GNU metadata quota,
  entry/name-table caps, expanded-work cap, zstd window pre-check +
  frame-checksum verify, xz dict-size pre-check; `fuzz/` has `tar_open` +
  `rar_open` targets — see the #102 plan rev2.
- **RAR5 + RAR4 (#103):** two of our own container parsers (`rar.rs` = RAR5,
  `rar4.rs` = RAR4 — completely different container shapes) over the `compcol`
  codecs (`rar5` + `rar3`; exact-pinned fork rev on the `rar3-standard-filters`
  branch until it merges + releases on crates.io). Both share one
  `RarSource`/`ItemSource` via an `EntryData::Lazy { codec: RarCodec::{Rar5,Rar3} }`
  tag: non-solid lazy / solid eager, header-CRC + entry-CRC32 verified,
  corpus-validated byte-identical to `unrar` (44 archives / 218 entries in the
  differential). RAR5 Delta/x86 filters decode (compcol's `add_file_boundary`
  makes position-dependent filters file-relative in a solid group); RAR4 LZ/PPMd
  + Delta/x86/audio filters + solid all decode. Multi-volume, encrypted RAR4
  headers (`-hp`), and unsupported encryption versions refuse with honest
  messages (`ArchiveOpenError::Unsupported`); a codec-refused member degrades
  per-entry (its solid-group tail goes unavailable), the rest of the archive
  serves.
- **RAR5 encryption** (`rar_crypt.rs`): per-file (`-p`) and full-header (`-hp`)
  RAR5 use standard PBKDF2-HMAC-SHA256 + AES-256-CBC (the tractable scheme,
  unlike RAR4's bespoke SHA-1 KDF — RAR4 `-p` refuses per-entry, `-hp` refuses at
  open), so a missing/wrong password returns `PasswordRequired` (prompts, like
  ZIP/7z) and a correct one decrypts — validated byte-identical to `unrar` over
  the corpus and a committed encrypted-solid fixture. ⚠️ RAR5 encrypted solid
  runs are padded to 16 bytes *between* files, so each run is decrypted then
  stripped to its real block length (`rar5_stream_len`) before the LZ decoder,
  which reads block framing eagerly and would choke on the padding.
- **StuffIt (#423, `stuffit.rs`):** the classic Mac's archives, `.sit` and `.sea`, also inside MacBinary, and `.hqx`
  (BinHex) around them or around one plain file. The reading is `blaze-sit`'s (pure, its own limits, fuzzed); this is
  the door. Lazy: opening reads headers and no fork, and `bytes(i)` unpacks one fork, as every fork is packed by
  itself. Only what's inside BinHex is held in memory, with the budget as its cap. The data fork is the file, and a
  resource fork is never shown. An entry's name gets the ending its Mac type stands for where it has none that the
  app knows (`Sunset` of type `PICT` is `Sunset.pict`), because everything above goes by a name's ending. A `/` in a
  Mac's name becomes `:`, so only the archive's own folders are folders. An entry over `entry_ceiling` is passed
  over, and a locked one or one packed in a way that isn't read is an item that says why in one sentence. Fixtures in
  `tests/fixtures/stuffit` are our own, made by a script. Real archives stay out of the repo. Fuzz: `sit_open`
  (through this door) and `sit` (the reader).
- **An archive whose name says nothing (#423):** `archive_kind` goes by the ending, and then asks what the app has
  found by a look into the file (`archives_known_by_a_look`, which `text_file::proven` in `blaze-app-core` answers
  from memory). A `.bin` is the same through `RawBin`. So whoever opens an archive by its path needs no rule of
  their own. Never add a second list of endings beside `archive_kind`.
- **Privacy:** RAM-only — never extracted to disk, so the no-trace guarantee
  holds (`viewing_a_{zip,7z,tar,tar_gz,rar}_writes_nothing_to_disk`, the RAR one
  covering a decrypt). Errors surface in the egui `Message` dialog.
- **Passwords:** ZIP/7z/RAR5 all prompt in-app; RAR4 and the tar family have no
  in-app decryption.
- **Crates:** `zip` + `sevenz-rust2` + `tar`/`flate2`/`bzip2`/`ruzstd`/`lzma-rust2`
  + `compcol` + `aes`/`cbc`/`hmac`/`sha2` (all pure Rust, no C build risk).
