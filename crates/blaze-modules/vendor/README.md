# Vendored source

`libopenmpt/` is libopenmpt 0.8.11, unmodified, cut down to what `build.rs` compiles plus its four test
modules. `refresh.sh` puts it there from the release archive, checked against its SHA-256.

- **libopenmpt**: BSD-3-Clause (`libopenmpt/LICENSE`).
- In `libopenmpt/include`, small decoders for compressed samples: **miniz** (MIT), **minimp3** (CC0) and
  **stb_vorbis** (MIT or public domain).
