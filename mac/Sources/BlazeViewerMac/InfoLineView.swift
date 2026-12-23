// The one-line info readout (`i`) — the last HUD element converted to native SwiftUI. A small
// bottom-corner pill showing `folder/name · W×H · CODEC[· Live]`, reusing the shared
// panelBackground so it matches the rest of the chrome. Placement follows the Settings
// "info line alignment" (left / center / right, default right). During playback it adds
// a row of controls followed by a full-width timeline with elapsed and total time.

import SwiftUI

struct InfoLineView: View {
    let model: CoreModel
    let playbackRow: Bool

    // The pill's geometry. The codec badge is inset from the pill by ~`inset` on the top,
    // right, and bottom (its own vertical padding makes it about the row height, and the pill's
    // trailing padding drops to match the vertical one), so a badge radius of `pillRadius −
    // inset` makes its corners run roughly concentric with the pill's — parallel curves.
    private let pillRadius = PanelMetrics.cornerRadius
    private let inset: CGFloat = 6

    /// The SF Symbol marking an animated (non-Live-Photo) image beside the codec. Placeholder
    /// until the final glyph is chosen — one place to swap it.
    /// The animated-image mark (owner pick, 2026-07-12 — promoted from the
    /// Thumbnails strip's badge, which reuses this constant).
    static let animationMark = "square.stack.3d.forward.dottedline"

    var body: some View {
        if playbackRow {
            // Three-row pill: the summary on top, the interactive playback row below. A
            // reasonable min width so the scrubber is usable on short configs, capped so a
            // long filename truncates rather than spanning the screen; the summary centers
            // when it's narrower than the scrubber row. Uniform padding (the badge-concentric
            // trailing trick is a single-row nicety).
            VStack(alignment: .center, spacing: 4) {
                summaryRow
                VideoPlaybackRow(model: model)
            }
            .frame(minWidth: 200, maxWidth: 598)
            .padding(.horizontal, 11)
            .padding(.vertical, inset)
            // Clip only the material. The scrubber's non-interactive chapter
            // preview must be able to rise above the playback row.
            .background {
                Color.clear.panelBackground(cornerRadius: pillRadius, opacity: model.panelOpacity)
            }
            // One hover region includes the gaps between controls and stays
            // active while AppKit displays a button's help.
            .contentShape(RoundedRectangle(cornerRadius: pillRadius, style: .continuous))
            .onHover { model.videoBarHoverChanged($0) }
            .onDisappear { model.releaseVideoBar() }
        } else {
            // Single row (stills, and video with `i` off) — unchanged from before.
            let hasCodec = !model.infoLineCodec.isEmpty
            summaryRow
                .padding(.leading, 11)
                // Trailing padding collapses to the vertical inset when the badge is present,
                // so it's spaced equally on the exposed sides and the concentric corners align.
                .padding(.trailing, hasCodec ? inset : 11)
                .padding(.vertical, inset)
                .panelBackground(cornerRadius: pillRadius, opacity: model.panelOpacity)
        }
    }

    /// The `folder/name · W×H`, motion mark, and codec badge — the always-present summary.
    @ViewBuilder private var summaryRow: some View {
        let hasCodec = !model.infoLineCodec.isEmpty
        HStack(spacing: 8) {
            Text(model.infoLineText)
                .font(.callout)
                .foregroundStyle(.primary)
                .lineLimit(1)
                .truncationMode(.middle)
            // A Live Photo shows the livephoto mark by the codec (instead of the word "Live");
            // a video shows a film mark; any other animated image (GIF/APNG/…) shows the
            // motion mark (`animationMark`).
            if model.infoLineIsLive {
                Image(systemName: "livephoto")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            } else if model.infoLineIsVideo {
                Image(systemName: "film")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            } else if model.infoLineIsAnimated {
                Image(systemName: Self.animationMark)
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
            if hasCodec {
                Text(model.infoLineCodec)
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 6)
                    // Deliberately shorter than the callout row so the badge sits inside it and
                    // never drives the pill's height (do NOT use frame(maxHeight: .infinity) —
                    // it makes the pill fill the viewport).
                    .padding(.vertical, 2)
                    .background(
                        .quaternary,
                        in: RoundedRectangle(cornerRadius: pillRadius - inset)
                    )
            }
        }
    }
}

/// The date of the photo going by, "2019-08-24 14:05". Its length never changes and every digit is as
/// wide as the next, so the year and month stay where they are. It's a view of its own because it
/// changes with every photo, and nothing else in the window should be laid out again for that.
struct DatePassingView: View {
    let model: CoreModel

    var body: some View {
        Text(model.datePassing)
            .font(.title2.weight(.medium).monospacedDigit())
            .foregroundStyle(.primary)
            .lineLimit(1)
            .fixedSize()
            .padding(.horizontal, 14)
            .padding(.vertical, 7)
            .panelBackground(cornerRadius: PanelMetrics.cornerRadius, opacity: model.panelOpacity)
            // Far too fast to be read out.
            .accessibilityHidden(true)
    }
}
