#!/usr/bin/env bash
# Type-check the Windows code, its tests included, on a Mac or on Linux, in under a minute.
#
#   scripts/check-windows-types.sh [CRATE...]     blaze-app-core and blaze-app by default
#
# It's clippy for x86_64-pc-windows-msvc with -D warnings, as in CI, and it runs nothing. What only Windows compiles can break without anybody noticing
# here: on 2026-12-30 a test landed between a `#[cfg(not(windows))]` and the test it belonged to, and main was red.
#
# Some crates bring C code, which would need Microsoft's compiler. A check links nothing, so a stand-in that writes empty files does. Codecs
# (libheif, dav1d, ffprobe) aren't covered: they need the real libraries.
set -euo pipefail
cd "$(dirname "$0")/.."

triple=x86_64-pc-windows-msvc
if ! rustup target list --installed | grep -q "$triple"; then
    echo "Missing: rustup target add $triple" >&2
    exit 1
fi

# A folder of its own, or every check would throw away what a normal build has made, and the other way round.
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}/windows-types"
tools="$CARGO_TARGET_DIR/stand-ins"
mkdir -p "$tools"
cat > "$tools/cl" <<'STANDIN'
#!/usr/bin/env bash
# Writes an empty file wherever a compiler or librarian is told to write one.
make() { mkdir -p "$(dirname "$1")"; : > "$1"; }
before=""
for arg in "$@"; do
    case "$arg" in
        -Fo* | /Fo*) out="${arg:3}"; make "${out#:}" ;;
        -out:* | /out:* | -OUT:* | /OUT:*) make "${arg#*:}" ;;
    esac
    if [ "$before" = "-o" ]; then make "$arg"; fi
    before="$arg"
done
case "${1:-}" in cq | crs | cr | s) if [ -n "${2:-}" ]; then make "$2"; fi ;; esac
STANDIN
chmod +x "$tools/cl"
cp "$tools/cl" "$tools/lib.exe"
export CC_x86_64_pc_windows_msvc="$tools/cl" CXX_x86_64_pc_windows_msvc="$tools/cl" AR_x86_64_pc_windows_msvc="$tools/lib.exe"

crates=("$@")
if [ ${#crates[@]} -eq 0 ]; then crates=(blaze-app-core blaze-app); fi
for crate in "${crates[@]}"; do
    echo "== $crate for Windows"
    cargo clippy --locked -p "$crate" --all-targets --target "$triple" -- -D warnings
done
echo "Windows types: fine"
