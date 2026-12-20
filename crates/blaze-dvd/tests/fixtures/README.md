Generated with spikes/dvd-probe/fixtures.sh. The NTSC VIDEO_TS.IFO,
VTS_01_0.IFO and captions.spu describe a synthetic three-second extra
followed by a twelve-second feature in one 12,304,384-byte VOB. Only
the indexes and two test subtitle packets are checked in. The tests
create sparse files to model VOB splits without storing video.

To exercise real decoding, use the tools listed in `spikes/dvd-probe/README.md`.
From the repository root run the following in a shell with FFmpeg development
libraries. For Windows use the `ffprobe` feature and the updated DLLs from
`scripts/setup-libheif.ps1`.

```sh
samples="$(mktemp -d)"
script="$PWD/spikes/dvd-probe/fixtures.sh"
(cd "$samples" && "$script")
for disc in ntsc/split pal/disc; do
    DVD_TEST_ROOT="$samples/$disc/VIDEO_TS" cargo test --locked -p blaze-decode \
        --features ffvideo --test dvd dvd_feature -- --ignored
done
```

For optional checks with a local unencrypted feature, set `BLAZE_DVD_FOLDER`
to its `VIDEO_TS` directory. The clock check expects a linear title with
DVD navigation packs. The seek check expects audio and a picture.

```sh
cargo test --locked -p blaze-dvd dvd_chapters_follow -- --ignored --nocapture
cargo test --locked -p blaze-decode --features ffvideo --test dvd dvd_local_seeks -- --ignored --nocapture
```

The first test prints approximate split positions for the Mac Movie Lab.
Use the normal private lab profile with `BLAZE_DISC_TEST=1`, `BLAZE_DVD=1`,
`BLAZE_SEQUENCE=dvd-joins` and the printed `BLAZE_DVD_JOINS` list. The lab
starts playback two seconds before each split and checks the chapter session
and transport on the other side.
