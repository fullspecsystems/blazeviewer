#!/usr/bin/env bash
# Bundle FFmpeg dylibs into the .app so it runs with NO external FFmpeg
# (no Homebrew, no /usr/local) — task #84 plan §9-dist / §7 distribution.
#
# Pipeline:
#   1. Copy the FFmpeg dylibs (libav*, libsw*) from --libdir into Contents/Frameworks,
#      each under its soname (the LC_ID_DYLIB basename the app binary loads).
#   2. Rewrite install names to `@rpath`: each dylib's own id, its inter-lib
#      dependencies, and every FFmpeg reference in the load commands of whatever loads FFmpeg:
#      the shared core, Contents/Frameworks/libblaze_mac_ffi.dylib (task #172), or under
#      build-swift-host.sh --static-core the app binary itself.
#   3. Ensure each of them can find Frameworks: the binary an `@executable_path/../Frameworks`
#      rpath (Package.swift already adds one for Sparkle — this is a guard), the core
#      `@loader_path` (it sits in Frameworks beside FFmpeg).
#   4. Ad-hoc re-sign the mutated Mach-O (install_name_tool invalidates the
#      signature; arm64 won't launch unsigned). release-macos.sh re-signs with the
#      Developer ID over top — bundling MUST run before that signing step, and the
#      FFmpeg dylibs must be signed inside-out (before the app binary).
#   5. AUDIT: fail if any load command in the binary, the core, the Quick Look extension's
#      executable or a bundled dylib resolves OUTSIDE the bundle/system (the plan's "automated
#      failure if any dep resolves outside the bundle"). This is the real ship gate.
#
# Source the dylibs from scripts/build-ffmpeg-macos.sh's LGPL build for a SHIPPABLE bundle.
# Each copied FFmpeg library is checked for its configure line: one built with --enable-gpl or
# --enable-nonfree is refused (task #172, plan §4.1 step 6: the load-command audit alone passes
# for Homebrew's GPL build). Pointing --libdir at Homebrew's lib to test the MECHANICS needs
# --allow-gpl, and yields a NON-redistributable bundle.
#
# Usage:
#   scripts/bundle-ffmpeg-macos.sh <"Blaze Viewer.app"> --libdir <dir> [--no-sign] [--audit-only] [--allow-gpl]
set -euo pipefail

APP=""
LIBDIR=""
SIGN=1
AUDIT_ONLY=0
ALLOW_GPL=0
while [[ $# -gt 0 ]]; do
	case "$1" in
		--libdir) LIBDIR="$2"; shift 2 ;;
		--no-sign) SIGN=0; shift ;;
		--audit-only) AUDIT_ONLY=1; shift ;;
		--allow-gpl) ALLOW_GPL=1; shift ;;
		-*) echo "unknown flag: $1" >&2; exit 2 ;;
		*) APP="$1"; shift ;;
	esac
done

[[ -n "$APP" && -d "$APP" ]] || { echo "error: pass the path to the .app bundle" >&2; exit 2; }
# Read the executable's name out of the bundle rather than hardcoding it. It contains a
# space ("Blaze Viewer") and it has already been renamed once (task #101) — deriving it
# means a future rename can never silently break this audit.
BIN_NAME="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$APP/Contents/Info.plist" 2>/dev/null || true)"
[[ -n "$BIN_NAME" ]] || { echo "error: no CFBundleExecutable in $APP/Contents/Info.plist" >&2; exit 1; }
BIN="$APP/Contents/MacOS/$BIN_NAME"
FRAMEWORKS="$APP/Contents/Frameworks"
[[ -x "$BIN" ]] || { echo "error: $BIN not found" >&2; exit 1; }
# The shared core (task #172), when the app was built with it: FFmpeg's real consumer then.
CORE="$FRAMEWORKS/libblaze_mac_ffi.dylib"
CONSUMERS=("$BIN")
[[ -f "$CORE" ]] && CONSUMERS+=("$CORE")

# The FFmpeg libs the app links (soname majors — must match ffmpeg-sys-next 8.1).
FF_LIBS=(libavcodec libavformat libavfilter libavutil libswscale libswresample)

# A Mach-O's dependencies, one install name per line (names may contain spaces). Fails if
# otool does, so an unreadable file can never audit as "no dependencies".
deps_of() {
	local out
	out="$(otool -L "$1")" || return 1
	# Header lines end in ':' (one per architecture slice of a universal binary); no install
	# name does.
	printf '%s\n' "$out" | grep -v ':$' | sed -E 's/^[[:space:]]+//; s/ \(compatibility version.*$//'
}

# A Mach-O's LC_RPATH entries, expanded: @loader_path is the file's own folder,
# @executable_path the folder of the executable whose load chain this is ($2).
rpaths_of() {
	local out dir
	out="$(otool -l "$1")" || return 1
	dir="$(dirname "$1")"
	printf '%s\n' "$out" | awk '/cmd LC_RPATH/ { want = 1; next }
		want && $1 == "path" { sub(/^[[:space:]]*path /, ""); sub(/ \(offset [0-9]+\)$/, ""); print; want = 0 }' |
		sed -e "s#^@loader_path#$dir#" -e "s#^@executable_path#$2#"
}

# Walk one executable's load chain the way dyld resolves it: every @rpath, @loader_path and
# @executable_path dependency must resolve to a file, searching the rpaths of the image and
# of every image that loaded it; anything else must be a system path. Recurses into what it
# resolves inside the bundle. $1 file, $2 the executable's folder, $3 the chain's rpaths
# (newline-separated), $4 a label. Bash 3.2: no associative arrays, so the visited set is a
# newline-delimited string in VISITED.
audit_chain() {
	local file="$1" exe_dir="$2" chain="$3" label="$4" bad=0 deps own rpaths dep base r found
	deps="$(deps_of "$file")" || { echo "  ✗ $label: otool can't read $file" >&2; return 1; }
	own="$(rpaths_of "$file" "$exe_dir")" || { echo "  ✗ $label: otool can't read $file" >&2; return 1; }
	rpaths="$(printf '%s\n%s\n' "$own" "$chain" | sed '/^$/d')"
	while IFS= read -r dep; do
		[[ -z "$dep" ]] && continue
		found=""
		case "$dep" in
			/usr/lib/*|/System/Library/*) continue ;;
			@rpath/*)
				base="${dep#@rpath/}"
				while IFS= read -r r; do
					[[ -n "$r" && -e "$r/$base" ]] && { found="$r/$base"; break; }
				done <<< "$rpaths"
				;;
			@loader_path/*) [[ -e "$(dirname "$file")/${dep#@loader_path/}" ]] && found="$(dirname "$file")/${dep#@loader_path/}" ;;
			@executable_path/*) [[ -e "$exe_dir/${dep#@executable_path/}" ]] && found="$exe_dir/${dep#@executable_path/}" ;;
			*) echo "  ✗ $label -> $dep (outside the bundle and the system)" >&2; bad=1; continue ;;
		esac
		if [[ -z "$found" ]]; then
			echo "  ✗ $label -> $dep (resolves to nothing from this load chain)" >&2
			bad=1
			continue
		fi
		# The image's own self-reference (a dylib lists its install name first).
		[[ "$found" -ef "$file" ]] && continue
		case $'\n'"$VISITED"$'\n' in *$'\n'"$found"$'\n'*) continue ;; esac
		VISITED="$VISITED"$'\n'"$found"
		# Recurse into Mach-O files only (a framework's binary, a dylib).
		if file -b "$found" | grep -q 'Mach-O'; then
			audit_chain "$found" "$exe_dir" "$rpaths" "$(basename "$found")" || bad=1
		fi
	done <<< "$deps"
	return $bad
}

run_audit() {
	echo "==> Auditing dependency closure (no external FFmpeg allowed)"
	local fail=0 f
	VISITED=""
	audit_chain "$BIN" "$(dirname "$BIN")" "" "$BIN_NAME" || fail=1
	# App extensions' executables (the Quick Look extension) load the core from the app's
	# Frameworks through their own rpath: each is its own load chain.
	while IFS= read -r f; do
		[[ -z "$f" ]] && continue
		VISITED=""
		audit_chain "$f" "$(dirname "$f")" "" "$(basename "$f") (extension)" || fail=1
	done <<< "$(find "$APP/Contents/PlugIns" -path '*.appex/Contents/MacOS/*' -type f 2>/dev/null)"
	if [[ $fail == 1 ]]; then
		echo "==> AUDIT FAILED: a dependency resolves outside the bundle and the system, or not at all." >&2
		return 1
	fi
	echo "==> Audit OK: every dependency resolves inside the bundle or the system."
}

if [[ $AUDIT_ONLY == 1 ]]; then
	run_audit
	exit $?
fi

[[ -n "$LIBDIR" && -d "$LIBDIR" ]] || { echo "error: --libdir <dir with libav*.dylib> required" >&2; exit 2; }
mkdir -p "$FRAMEWORKS"

# 1) Copy each FFmpeg dylib under its soname. `cp -L` follows the bare-name symlink
# (libavcodec.dylib -> libavcodec.NN.MM.PP.dylib) to the real file; the soname is the
# dylib's own id basename (e.g. libavcodec.62.dylib) — the name the binary/inter-deps load.
echo "==> Copying FFmpeg dylibs from $LIBDIR"
declare -a BUNDLED=()
for name in "${FF_LIBS[@]}"; do
	src="$LIBDIR/$name.dylib"
	[[ -e "$src" ]] || { echo "error: $src not found (build with scripts/build-ffmpeg-macos.sh)" >&2; exit 1; }
	soname="$(basename "$(otool -D "$src" | tail -1)")"
	[[ -n "$soname" ]] || soname="$name.dylib"
	cp -Lf "$src" "$FRAMEWORKS/$soname"
	chmod u+w "$FRAMEWORKS/$soname"
	# FFmpeg embeds its configure line in each library (av*_configuration()).
	if [[ $ALLOW_GPL == 0 ]] && grep -aqE -- '--enable-(gpl|nonfree)' "$FRAMEWORKS/$soname"; then
		echo "error: $soname was configured with --enable-gpl or --enable-nonfree; only the pinned LGPL build (scripts/build-ffmpeg-macos.sh) ships. (--allow-gpl to test the mechanics with Homebrew.)" >&2
		exit 1
	fi
	BUNDLED+=("$soname")
	echo "  $name -> Frameworks/$soname"
done

# 2) Rewrite install names to @rpath.
echo "==> Rewriting install names to @rpath"
for soname in "${BUNDLED[@]}"; do
	f="$FRAMEWORKS/$soname"
	install_name_tool -id "@rpath/$soname" "$f"
	# Point any inter-lib dependency at its bundled soname, whatever the source
	# path was (@rpath already, Homebrew absolute, or the build prefix).
	while IFS= read -r dep; do
		depbase="$(basename "$dep")"
		for other in "${BUNDLED[@]}"; do
			if [[ "$depbase" == "$other" && "$dep" != "@rpath/$other" ]]; then
				install_name_tool -change "$dep" "@rpath/$other" "$f"
			fi
		done
	done < <(otool -L "$f" | tail -n +2 | awk '{print $1}')
done

# 3) Point every FFmpeg load command at @rpath (the core's, or the static app binary's), and
# make sure each consumer can find Frameworks.
echo "==> Repointing FFmpeg consumers + verifying rpaths"
for consumer in "${CONSUMERS[@]}"; do
	while IFS= read -r dep; do
		depbase="$(basename "$dep")"
		for soname in "${BUNDLED[@]}"; do
			if [[ "$depbase" == "$soname" && "$dep" != "@rpath/$soname" ]]; then
				install_name_tool -change "$dep" "@rpath/$soname" "$consumer"
			fi
		done
	done < <(otool -L "$consumer" | tail -n +2 | awk '{print $1}')
done
# Captured, then matched: `otool | grep -q` under pipefail fails whenever grep matches early.
BIN_LC="$(otool -l "$BIN")"
if [[ "$BIN_LC" != *"path @executable_path/../Frameworks "* ]]; then
	echo "  adding missing rpath @executable_path/../Frameworks"
	install_name_tool -add_rpath "@executable_path/../Frameworks" "$BIN"
fi
CORE_LC="$([[ -f "$CORE" ]] && otool -l "$CORE" || true)"
if [[ -f "$CORE" && "$CORE_LC" != *"path @loader_path "* ]]; then
	echo "  adding missing rpath @loader_path to the core"
	install_name_tool -add_rpath "@loader_path" "$CORE"
fi

# 4) Ad-hoc re-sign the mutated Mach-O (release re-signs with the Developer ID).
if [[ $SIGN == 1 ]]; then
	echo "==> Ad-hoc signing mutated Mach-O (release re-signs inside-out with Developer ID)"
	for soname in "${BUNDLED[@]}"; do
		codesign --force --sign - "$FRAMEWORKS/$soname"
	done
	[[ -f "$CORE" ]] && codesign --force --sign - "$CORE"
	codesign --force --sign - "$BIN"
fi

# 5) Audit.
echo
run_audit
