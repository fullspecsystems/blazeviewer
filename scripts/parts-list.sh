#!/usr/bin/env bash
# The signed list of downloadable parts (task #308, .taskmaster/docs/components-plan.md §4a). On the release Mac.
#
#   scripts/parts-list.sh new-key                       make the key, once. It goes into the login keychain, and nowhere else
#   scripts/parts-list.sh public                        its public half, for KEY in crates/blaze-app-core/src/parts_list.rs
#   scripts/parts-list.sh backup FILE                   write the key to a file, for a password manager. Delete the file afterwards
#   scripts/parts-list.sh sign LIST.json [--takes-back] check and sign a list: dist/parts.txt. What isn't in it any more goes
#                                                       back to what's compiled in, so it asks for --takes-back then
#   scripts/parts-list.sh show FILE                     check a signed list with the key that Blaze has compiled in
#
# Uploading is a step of its own: the file goes to downloads.blazeviewer.app/components/parts.txt. The files it names have to
# be there first.
{ set +x; } 2>/dev/null # `bash -x` would print the key
set -euo pipefail

# Where the person is, before going to the repository.
where() { printf '%s/%s\n' "$(cd "$(dirname "$1")" && pwd -P)" "$(basename "$1")"; }
command="${1:-}" file="${2:-}"
case "$command" in backup | sign | show) file="$(where "${file:?which file?}")" ;; esac
cd "$(dirname "$0")/.."

SERVICE="${PARTS_KEY_SERVICE:-Blaze Viewer parts list}"
ACCOUNT="blazeviewer"
KEYCHAIN="${PARTS_KEYCHAIN:-}" # tests use one of their own

tool() { cargo run --quiet --locked -p blaze-app-core --example parts_list -- "$@"; }
key() { security find-generic-password -a "$ACCOUNT" -s "$SERVICE" -w ${KEYCHAIN:+"$KEYCHAIN"}; }

case "$command" in
new-key)
	if key >/dev/null 2>&1; then
		echo "There's a key already. A new one would make every installed Blaze refuse our lists." >&2
		exit 1
	fi
	secret="$(tool new-key)"
	# Through stdin, so that the key is never in the list of processes.
	printf 'add-generic-password -a "%s" -s "%s" -w "%s" %s\n' "$ACCOUNT" "$SERVICE" "$secret" \
		"${KEYCHAIN:+\"$KEYCHAIN\"}" | security -i
	[ "$(key)" = "$secret" ] || { echo "The keychain didn't take the key." >&2; exit 1; }
	echo "The key is in the keychain as \"$SERVICE\". Back it up now: scripts/parts-list.sh backup FILE"
	echo "For crates/blaze-app-core/src/parts_list.rs:"
	key | tool public
	;;
public) key | tool public ;;
backup)
	if git -C "$(dirname "$file")" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
		echo "Not in a repository, where it could be committed by accident." >&2
		exit 1
	fi
	[ ! -e "$file" ] || { echo "$file is there already" >&2; exit 1; }
	(umask 077 && key >"$file")
	echo "Put what's in $file into the password manager, and delete it."
	;;
sign)
	mkdir -p dist
	trap 'rm -f dist/parts.txt.new' EXIT
	key | tool sign "$file" ${3:+"$3"} >dist/parts.txt.new
	mv dist/parts.txt.new dist/parts.txt
	echo "dist/parts.txt"
	;;
show) tool show "$file" ;;
*)
	sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'
	exit 2
	;;
esac
