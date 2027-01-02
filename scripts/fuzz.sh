#!/usr/bin/env bash
# Run a target of fuzz/ for a while, without cargo-fuzz: the flags below are what it would set. Needs a nightly toolchain.
#
#   scripts/fuzz.sh book_open 60 [folder with files to begin with …]
#
# What it has learned stays in fuzz/corpus/<target>, which Git ignores. A file that breaks something is kept in fuzz/artifacts/<target>.
set -euo pipefail
target=${1:?which target}
seconds=${2:-60}
shift $(($# < 2 ? $# : 2))
seeds=()
for folder; do seeds+=("$(cd "$folder" && pwd)"); done
cd "$(dirname "$0")/../fuzz"
host=$(rustc -vV | sed -n 's/^host: //p')
jobs=${FUZZ_JOBS:-4}

export RUSTFLAGS="-Cpasses=sancov-module -Cllvm-args=-sanitizer-coverage-level=4 \
  -Cllvm-args=-sanitizer-coverage-inline-8bit-counters -Cllvm-args=-sanitizer-coverage-pc-table \
  -Cllvm-args=-sanitizer-coverage-trace-compares -Cdebug-assertions -Coverflow-checks -Ccodegen-units=1 --cfg fuzzing"
# sevenz-rust2 also builds itself as a library for C, where nobody has the counters.
case $host in
*-apple-*) RUSTFLAGS+=" -Clink-arg=-Wl,-undefined,dynamic_lookup" ;;
esac
# A target behind a feature of the crate names it in FUZZ_FEATURES (`films` for `film_open`, which needs FFmpeg), and
# FUZZ_RUSTFLAGS adds flags for it, such as where its libraries are at run time.
RUSTFLAGS+="${FUZZ_RUSTFLAGS:+ $FUZZ_RUSTFLAGS}"
# CARGO_TARGET_DIR can lead to another drive.
cargo +nightly build --release --locked --target "$host" --bin "$target" ${FUZZ_FEATURES:+--features "$FUZZ_FEATURES"}
program="${CARGO_TARGET_DIR:-target}/$host/release/$target"

mkdir -p "corpus/$target" "artifacts/$target"
"$program" "corpus/$target" ${seeds[@]+"${seeds[@]}"} -max_total_time="$seconds" -timeout=5 -rss_limit_mb=1024 -max_len="${FUZZ_MOST:-65536}" \
  -fork="$jobs" -ignore_crashes=0 -artifact_prefix="artifacts/$target/" -print_final_stats=1
