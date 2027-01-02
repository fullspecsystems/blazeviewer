// The play hint (▶ / Live Photo / 3D spin) — the last on-image HUD overlay converted to native
// SwiftUI. It flashes bottom-center, just above the info line, when you settle on a motion item,
// and invites you to press P (or click it) to play. On a 3D model it reads "Spin" once the model
// is ready to turn (task #153), which doubles as the cue that it can be turned by hand. Built to
// match the info line: same pill, and the "P" key hint sits in the same concentric rounded badge
// as the info line's codec. Fades after ~3s (CoreModel owns the timer) unless the pointer holds
// it open.
//
// An archive door has no pill: its affordance is the door card (task #105), still to be
// built on this shell.

import SwiftUI

struct PlayHintView: View {
    let model: CoreModel
    /// Set on click so the pill keeps its lit look and fades away *with* it, instead of
    /// snapping back to the resting look before the fade (which read as janky).
    @State private var dismissing = false

    // Match InfoLineView's geometry so the "P" badge is concentric with the pill.
    private let pillRadius = PanelMetrics.cornerRadius
    private let inset: CGFloat = 6

    /// A Live Photo gets Apple's livephoto mark, a 3D model the 3D-rotation arrow, any other
    /// animation play ▶. Kinds come from `AppCore::play_hint_kind`.
    private var symbol: String {
        switch model.playHintKind {
        case 1: return "livephoto"
        case 3: return "doc.on.doc"
        case 4: return "rotate.3d"
        case 5: return "opticaldisc"
        case 8: return FolderTreePanelView.mediaIcons[10]
        case 9: return "list.bullet"
        default: return "play.fill"
        }
    }

    private var label: String {
        switch model.playHintKind {
        case 3: return "Open"
        case 4: return "Spin"
        case 5: return "Play Main Feature"
        case 6: return "Play Next Title"
        case 8: return "Open Burst"
        case 9: return "Contents"
        default: return "Play"
        }
    }

    var body: some View {
        HStack(spacing: 2) {
            Button {
                dismissing = true
                model.triggerPlay()
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: symbol)
                    Text(label)
                    let key = model.shortcut(model.playHintKind == 6 ? "skip_next" : "play_pause")
                    if !key.isEmpty { Keycap(text: key) }
                }
                .padding(inset)
                .contentShape(Rectangle())
            }
            if model.playHintKind == 7 && !model.thumbsVisible {
                Divider().frame(height: 14)
                Button {
                    model.menuAction("thumbnails")
                } label: {
                    HStack(spacing: 8) {
                        Text(model.browseTitlesLabel)
                        let key = model.shortcut("thumbnails")
                        if !key.isEmpty { Keycap(text: key) }
                    }
                    .padding(inset)
                    .contentShape(Rectangle())
                }
            }
        }
        .buttonStyle(.plain)
        .font(.callout)
        .foregroundStyle(.primary)
        .lineLimit(1)
        .panelBackground(cornerRadius: pillRadius, opacity: model.panelOpacity)
        // Make the *whole* pill (padding + material, not just the text) the hover/click region —
        // without this the padded areas don't hit-test, so hover often never fires.
        .contentShape(RoundedRectangle(cornerRadius: pillRadius))
        // `dismissing` keeps the lit look through the click's fade-out.
        .onImageHoverGlow(extraActive: dismissing) { model.playHintHover($0) }
        .onChange(of: model.playHintKind) { _, _ in dismissing = false }
    }
}
