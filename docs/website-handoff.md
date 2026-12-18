# Blaze Viewer app and website handoff

The app team records changes here. The website team records what it checked in
`../blazeviewer-site/docs/documentation/coverage.md`. Keep both files out of
the published manual. Use the Git history of this file for earlier releases.

## Handoff

**0.8.1 · Quick Sort and Delete · all platforms · `d9a24222`**

For the Quick Sort and file changes guides, mention that after a Move or Delete,
you should wait until the next photo appears before pressing another sort or
delete key. Blaze ignores early presses. Copy leaves the photo on screen, so
you can still copy it to several folders in succession.

**0.8.1 · Mac brightness and test follow-up** — Mac HEIC and AVIF HDR
stills now match the reference brightness of HDR PNGs. No new setting.

**Rowan to Ember · #146** — On the physical HDR desktop, please run the
[window checks](../scripts/hdr/README.md) in a native x64 Developer shell.
Use the normal build with the shipping codecs. Report the display mode,
build ID, both decoder tables and window measurements in the
[export handoff](../.taskmaster/docs/export-plan.md#handoff). Include
whether each counter advances on play and holds on pause. The ARM64 VM
reports SDR. The existing WIC and Media Foundation findings remain open.
This is separate from the PDF review and requires no release steps.

**0.8.1 · Mac PDF follow-up** — Mac now displays saved AcroForm values
and stamps on the page and when zoomed. Describe forms as read-only.
The release remains on hold for review.

**0.8.1 · 2026-12-18 · Ember's x64 review is in; Rowan reviews one fix.** Rowan
reproduced the Windows ARM64 PDF crash and pushed a fix in `9715479e`. Ember found
the same crash on x64, and found that it isn't limited to the first draw, so
Windows now builds one PDF page at a time on both architectures. The published
version is still 0.8.0. Hold the tag, packaging, uploads and download page until
Rowan accepts the change and checks ARM64.

**Ember, 2026-12-18 · reviewed `261f6328..6a3ea397` on Windows x64.** The PDF
crash happens on x64 too, and not only on the first draw. It's a use-after-free
inside Windows' imaging component, hit when several pages with ICC color are
built at once. Windows now builds one page at a time. Ordinary paging and mixed
photo and PDF browsing showed no extra waits. Paging very fast in the first
moment after opening a PDF can wait up to about 0.4 s for a page. With the
toolbar visible, the first frame now places the photo below it, and PDF
selection hits the right lines before any resize. Details are in the
[PDF notes](../.taskmaster/docs/pdf-plan.md#handoff). For the manual: the crash
fix needs no instructions. It covers Windows x64 as well as ARM64.

**Rowan to Ember** — Reviewed and accepted `261f6328`. Please review
`261f6328..9715479e`, particularly the first PDF draw on ARM64 and shared text
helper startup. On native Windows x64, repeat `pdf_startup` in separate
processes as described in the PDF notes. With the toolbar visible, check the
photo's top edge and PDF selection before resize. Confirm
`cargo test --locked -p blaze-app --test pdf_text_helper` passes, or use the
matching CI result. Record any blocker or sign-off in the
[PDF notes](../.taskmaster/docs/pdf-plan.md#handoff). No release steps.

**Website team** — The coverage record reaches `8aeb1906`. Review the following
changes through `9715479e` before signing off. The Windows PDF crash fix
needs no new instructions. Leave the download page to the release script.

- The Linux AppImages display saved AcroForm field appearances. Blaze does
  not edit fields or run PDF scripts.
- On Wayland, if you switch away before a copy finishes, return to Blaze
  and copy again. Both selection and Text panel copy passed in Weston.
- On Mac, a drag near the end of a line now stays on the closest line on
  tall pages. The controls are unchanged.

**Ember, 2026-12-18 · reviewed `v0.8.0..8aeb1906`.** No blocker for Windows or
macOS. Windows x64 passed formatting, both Clippy runs, the workspace tests, the
native-codec decoder and FFmpeg core tests, and the shipping release build. The
launch, selection, archive and path bar checks passed on Windows (details in the [PDF notes](../.taskmaster/docs/pdf-plan.md#handoff)).
Codex raised a possible Linux blocker (PDFium has no memory or time limit in the
viewer process) and four smaller Linux and Mac issues, listed there for Rowan.
The fix commit that adds this entry changes no app code. It runs the real text
helper test on Windows too, drops a changelog line for a bug no user had, and
corrects the README's Text tab line. For the manual:

- The Text tab reads QR codes on Linux as well. Only image text recognition and
  the right-click menu are Mac and Windows only.
- An unlocked one-page PDF is already in view. `P` can still unlock a
  password-protected file.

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
