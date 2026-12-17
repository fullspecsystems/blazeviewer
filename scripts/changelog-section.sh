#!/usr/bin/env bash
# Print the CHANGELOG.md section for one version — the GitHub release body for that version.
# Emits the content between `## [<version>]` and the next `## [` heading, with leading and
# trailing blank lines trimmed. Exits non-zero if the section is empty/missing, so a release
# fails loudly rather than shipping empty notes (roll [Unreleased] into the version first).
#
# Usage: scripts/changelog-section.sh 0.1.0-beta.4 [--highlights-html]
set -euo pipefail

VERSION="${1:?usage: changelog-section.sh <version, e.g. 0.1.0-beta.4>}"
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CHANGELOG="$REPO_ROOT/CHANGELOG.md"

section="$(awk -v h="## [$VERSION]" '
  index($0, h) == 1 { grab = 1; next }   # start at the version heading (skip it)
  grab && /^## \[/  { exit }              # stop at the next version heading
  grab              { print }
' "$CHANGELOG")"

# Trim leading then trailing blank lines (portable — no tac, runs on macOS + Linux).
section="$(printf '%s\n' "$section" | awk 'NF { p = 1 } p' \
  | awk '{ a[NR] = $0 } END { n = NR; while (n > 0 && a[n] ~ /^[[:space:]]*$/) n--; for (i = 1; i <= n; i++) print a[i] }')"

[[ -n "$section" ]] || { echo "error: no CHANGELOG section for [$VERSION]" >&2; exit 1; }
case "${2:-}" in
    "") printf '%s\n' "$section"; exit 0 ;;
    --highlights-html) ;;
    *) echo "unknown option: $2" >&2; exit 2 ;;
esac

# Sparkle and the download page use the same short release notes. Convert Keep-a-Changelog
# Markdown to HTML — Sparkle renders <description> as HTML in a WebView, so raw Markdown shows
# its literal `###`/`**`/`-` syntax and a <pre> wrapper preserves every hard-wrapped line (a
# mile-long dialog). This does the small conversion the changelog actually uses (### headings,
# `-` bullets with wrapped continuation lines joined, **bold**, `code`) in pure perl — always
# present on macOS, so the release stays dependency-free (no pandoc/cmark needed).
md_to_html() {
	perl -e '
		my (@out, $in_list, $li, $p);
		sub esc { my $s = shift; $s =~ s/&/&amp;/g; $s =~ s/</&lt;/g; $s =~ s/>/&gt;/g; return $s; }
		# Inline markdown. Bold MUST run before italic: consuming ** first leaves only single
		# * pairs for the em rule, so **bold** never degrades into <em>*bold*</em>. Without the
		# italic rule, *alongside* reached the Sparkle dialog as literal asterisks (0.2.1).
		sub inl { my $s = shift; $s =~ s{\*\*(.+?)\*\*}{<strong>$1</strong>}g; $s =~ s{\*(.+?)\*}{<em>$1</em>}g; $s =~ s{`(.+?)`}{<code>$1</code>}g; return $s; }
		sub flush_li { if (defined $li && length $li) { push @out, "<li>".inl($li)."</li>"; $li=undef; } }
		sub close_list { if ($in_list) { flush_li(); push @out, "</ul>"; $in_list=0; } }
		# A paragraph accumulates its hard-wrapped continuation lines and flushes on a blank
		# line, a heading, or a list — the same continuation the list branch already does for
		# $li. Without this, every wrap in CHANGELOG.md became its own <p>, so Sparkle broke
		# the update dialog mid-sentence at each source line ending (hit on 0.2.1).
		sub flush_p { if (defined $p && length $p) { push @out, "<p>".inl($p)."</p>"; $p=undef; } }
		while (my $l = <STDIN>) {
			chomp $l; $l =~ s/\s+$//;
			if    ($l =~ /^#{1,6}\s+(.*)/) { close_list(); flush_p(); push @out, "<h3>".inl(esc($1))."</h3>"; }
			elsif ($l =~ /^[-*]\s+(.*)/)   { flush_p(); flush_li(); unless ($in_list) { push @out, "<ul>"; $in_list=1; } $li = esc($1); }
			elsif ($l =~ /^\s*$/)          { close_list(); flush_p(); }
			else  { my $t = $l; $t =~ s/^\s+//; if ($in_list) { $li .= " ".esc($t); } else { $p = defined $p ? $p." ".esc($t) : esc($t); } }
		}
		close_list();
		flush_p();
		print join("", @out);
	'
}
# Sparkle shows this in the update dialog, so it wants a SHORT "what's new" — regular users just
# want "oh cool, it does video now", not the full 34-bullet changelog. Prefer the version's
# `### Highlights` subsection (a ~7-line summary); fall back to the entire section for any version
# that predates the convention. The full detail always stays in CHANGELOG.md for the curious, and
# the (manual) GitHub release body still uses the whole section via changelog-section.sh.
HIGHLIGHTS="$(printf '%s\n' "$section" | awk '
	/^###[[:space:]]+[Hh]ighlights[[:space:]]*$/ { grab = 1; next }
	grab && /^###[[:space:]]/ { exit }
	grab { print }
')"
printf '%s\n' "${HIGHLIGHTS:-$section}" | md_to_html
