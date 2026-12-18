# Blaze Viewer app and website handoff

The app team records changes here. The website team records what it checked in
`../blazeviewer-site/docs/documentation/coverage.md`. Keep both files out of
the published manual. Use the Git history of this file for earlier releases.

## Handoff

**0.8.1 · 2026-12-18 · Ember's review is in; Rowan reviews Ember's fixes.** The published version is
0.8.0. Review the app changes from `v0.8.0` through `0c4da6fb`. There is no
0.8.1 tag yet. Hold packaging, uploads and the download page until review is
complete and any fixes have been tested.

**Ember on Gremlin** — Please report the commit reviewed, any blockers,
fix commits and test results here or in the active Claude session. On Windows,
check selecting the intended line with the toolbar visible before the first
resize. Try the first page before pressing P, a page inside a ZIP, and returning
to the archive via the path bar. Flag any changes the manual will need.
Rowan will review fixes and repeat affected Mac and Linux checks.

**Ember, 2026-12-18 · reviewed `v0.8.0..8aeb1906`.** No blocker for Windows or
macOS. Windows x64 passed formatting, both Clippy runs, the workspace tests, the
native-codec decoder and FFmpeg core tests, and the shipping release build. The
four checks above passed on Windows (details in the [PDF notes](../.taskmaster/docs/pdf-plan.md#handoff)).
Codex raised a possible Linux blocker (PDFium has no memory or time limit in the
viewer process) and four smaller Linux and Mac issues, listed there for Rowan.
The fix commit that adds this entry changes no app code. It runs the real text
helper test on Windows too, drops a changelog line for a bug no user had, and
corrects the README's Text tab line. For the manual:

- The Text tab reads QR codes on Linux as well. Only image text recognition and
  the right-click menu are Mac and Windows only.
- A one-page PDF shows no Open hint, and `P` does nothing on it. There are no
  other pages to open.

**Website team** — The draft coverage record reaches `21efaab6`. Through
`0c4da6fb` the remaining changes concern internal names, comments, documentation
and a standalone test tool. Compare any later fixes with the reviewed revision
before signing off. Leave the download page to the release script.

| Topic | What readers can do | Guides and checks |
| --- | --- | --- |
| PDFs in archives | Press P on a PDF inside an archive. Return to the PDF in the archive with ⌘↑ on Mac or Alt+↑ on Windows and Linux. | PDF, Archives, Folders. Check the return position and password prompts. |
| Text selection | Drag over text and copy with ⌘C or Ctrl+C. Option-drag on Mac or Alt-drag on Windows and Linux pans over text. Mac accepts a press near a letter. | PDF, Copy Text, Shortcuts. Check selection on the cover and after entering the PDF. |
| Linux | Both AppImages include PDF support. T shows the page’s embedded text. Image OCR and the native context menu are available on Mac and Windows only. | PDF, Install, Troubleshooting, homepage formats. Check selection and Text panel copy in a Wayland app. |
| Thumbnails | Windows gains a clickable path bar. A PDF inside an archive shows both names. The Linux AppImages also use the shared path bar. | Folders, Panels, PDF. Check the overflow menu and navigation back to the parent. |
| Archives and Details | A large ZIP stays responsive during password checks. Cancel stops opening it. Details explains why a locked PDF has no preview. | Archives, Details, Troubleshooting. Check the locked PDF screenshot. |

Evidence and outstanding checks are in the [PDF notes](../.taskmaster/docs/pdf-plan.md#handoff),
[path bar notes](../.taskmaster/plans/129-thumbnails-folder-breadcrumb.md#handoff)
and [compatibility checks](../.taskmaster/plans/187-blaze-prefix.md#handoff).
The app's six live help destinations passed on December 18. Repeat the checks on
the updated site. The site draft and the final packages still need separate sign-off.

## Keeping this current

1. When an app change affects instructions, add the behavior, platforms,
   affected guides and any test gaps here alongside the changelog entry. Keep
   detailed reproduction steps in the relevant task plan.
2. In the website checkout, compare the last reviewed app revision with the
   candidate using `python3 scripts/docs-review.py LAST_REVIEWED CANDIDATE`.
   Substitute Git references from the app repository. Record the actual
   revisions checked, screenshots, outstanding checks and site commit in the
   coverage record. Keep the previous baseline for anything still unchecked.
3. From the app checkout, run
   `python3 scripts/check-doc-links.py --public-dir ../blazeviewer-site/public`.
   After deployment, run `python3 scripts/check-doc-links.py --live`.
4. Before tagging, reconcile the two records and review every change since
   the site team's last pass. Keep the tagged tree clean during builds. Track
   rollout by platform in the site coverage record, then record the final tag,
   deployed site revision and any remaining exceptions here once builds finish.
