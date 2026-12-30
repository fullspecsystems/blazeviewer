// The empty-state / welcome surface (task #54, mac-first) — shown natively over the
// blank canvas when no photos are loaded. It replaces the HUD "Press O to open" panel;
// because it's a real SwiftUI view, its buttons carry their own hover/click (so the
// cursor no longer leaks through an overlaid panel to a HUD hit-rect). Kept deliberately
// minimal (owner calls 2026-07-05, 2026-12-22, 23 and 29): the opens and drag-and-drop in the
// middle, and the keys for moving through files at the bottom. Browse has a button here because
// somebody new has to find it, and F mode has no toolbar. The core owns visibility
// (`open_panel_visible`) and the shortcut lookups (`action_shortcut`); this view just
// composes them.

import SwiftUI

/// The widest of the open buttons' natural content widths, so all size to it (equal
/// width). Measured off the content itself — never a stretched frame — so there's no
/// feedback loop.
private struct OpenButtonWidth: PreferenceKey {
    static var defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value = max(value, nextValue())
    }
}

struct EmptyStateView: View {
    let model: CoreModel

    /// A button in the middle.
    enum Open: Equatable { case file, folder, browse, library }

    /// The ones there are. Browse takes the place of Open Folder, which stays in the File menu with its key (the owner,
    /// 2026-12-29). The owner is on the fence about that: to have it back, put `.folder` beside `.browse`.
    static func buttons(browse: Bool) -> [Open] { browse ? [.file, .browse, .library] : [.file, .folder, .library] }

    /// The button stays while Browse is open and closes it then, "so that it's very obvious you can toggle it" (the owner, 2026-12-29).
    static func browseLabel(isOpen: Bool) -> String { isOpen ? "Hide Browser" : "Browse Files" }

    /// The shared open-button width (0 until first layout → natural size meanwhile).
    @State private var openButtonWidth: CGFloat = 0
    /// The window's backing scale — text metrics differ between 1x and 2x (glyph
    /// advances round differently), so a width measured on one display can be a point
    /// short on another. Watched below to re-measure on a display move.
    @Environment(\.displayScale) private var displayScale

    var body: some View {
        VStack(spacing: 0) {
            // Primary actions — equal-weight (neither emphasized), each carrying its key;
            // stacked vertically so the two pills line up. Gap is the app's shared spacing
            // (`Layout.edge`) — the same used between stacked chrome elements everywhere else.
            VStack(spacing: Layout.edge) {
                ForEach(Self.buttons(browse: model.browse.on), id: \.self) { button($0) }
            }
            .onPreferenceChange(OpenButtonWidth.self) { openButtonWidth = $0 }
            // Once measured, the fixed frame BOUNDS the content, so the GeometryReader
            // can never report "the text got wider" — a clamp measured on a 1x display
            // wrapped "Open Folder" after a drag to a 2x display (owner report,
            // 2026-07-11). Re-enter measuring mode whenever the metrics' inputs change:
            // the backing scale (display move) or the keycap strings (keymap edit).
            .onChange(of: displayScale) { openButtonWidth = 0 }
            .onChange(of: model.browse.state.visible) { openButtonWidth = 0 }
            .onChange(
                of: ["open_file", "open_folder", "browse", "open_library"].map(model.shortcut).joined()
            ) {
                openButtonWidth = 0
            }

            // The drag-and-drop alternative sits under the buttons — the shared gap, pulled in
            // 8pt since it's a lighter, secondary line and reads better a touch closer.
            Text("or drag and drop here")
                .font(.callout)
                .foregroundStyle(.secondary)
                .padding(.top, Layout.edge - 6)
        }
        .padding(48)
        // No keyboard-focus ring on the opens — the core owns keys, and a blue outline
        // on the first button reads as an errant default.
        .focusEffectDisabled()
    }

    @ViewBuilder private func button(_ which: Open) -> some View {
        switch which {
        case .file:
            openButton("Open File", icon: "doc", key: model.shortcut("open_file")) { model.openFile() }
        case .folder:
            openButton("Open Folder", icon: "folder", key: model.shortcut("open_folder")) { model.openFolder() }
        case .browse:
            // The toolbar's icon, so that people know it again there.
            openButton(Self.browseLabel(isOpen: model.browse.state.visible), icon: BrowseModel.symbol, key: model.shortcut("browse")) {
                model.browse.toggle()
            }
        case .library:
            openButton(
                "Open Photos Library", icon: "photo.on.rectangle.angled", key: model.shortcut("open_library")
            ) {
                model.menuAction("open_library")
            }
        }
    }

    /// An equal-weight open button: icon + label on the left, shortcut keycap pushed to
    /// the right edge (menu-item style), both buttons sized to the wider one's content.
    ///
    /// The `Spacer` is what right-aligns the key — but a `Spacer` is greedy, so measuring
    /// it directly would stretch to the window and feed a runaway width. The trick:
    /// `.fixedSize` **only while measuring** (`openButtonWidth == 0`) collapses the Spacer
    /// to its minimum so the `GeometryReader` reads the true content width; once that width
    /// is known, the *fixed* frame bounds the Spacer, so it fills the slack (right-aligning
    /// the key) instead of ballooning. A fixed width can't grow → no feedback loop.
    private func openButton(
        _ label: String, icon: String, key: String, action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            HStack(spacing: 0) {
                Image(systemName: icon)
                // One line, always: if a stale width clamp is ever a point short (the
                // single frame before a re-measure lands), truncate — never wrap the
                // pill to two lines.
                Text(label).lineLimit(1).padding(.leading, 8)
                Spacer(minLength: 14)
                if !key.isEmpty {
                    ShortcutView(shortcut: key)
                }
            }
            .font(.callout)
            // Equal width: measure only the *content* (both buttons size to the wider), so the
            // padding + material below wrap an already-equal width — the pills match.
            .fixedSize(horizontal: openButtonWidth == 0, vertical: false)
            .frame(width: openButtonWidth > 0 ? openButtonWidth : nil, alignment: .leading)
            .background(
                GeometryReader { g in
                    Color.clear.preference(key: OpenButtonWidth.self, value: g.size.width)
                }
            )
            // Same pill as the play hint: the shared chrome material / border / shadow at the
            // chrome radius, not a system bordered button — so the on-canvas controls read as
            // one design language.
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .panelBackground(opacity: model.panelOpacity)
            .contentShape(RoundedRectangle(cornerRadius: PanelMetrics.cornerRadius))
        }
        .buttonStyle(.plain)
        // These sit directly on the photo canvas (not a panel), so they get the on-image
        // hover cue too — the same "alive" language as the play hint, not a panel's.
        .onImageHoverGlow()
        // Disable both while an NSOpenPanel is already up (either button spawns one) — else
        // a fast double-click, or clicking the other button, stacked a second panel on top
        // of the first. `.disabled` must come after `.onImageHoverGlow` so the environment
        // reaches it and the glow doesn't light up a control that can't respond right now.
        .disabled(model.panelOpen)
    }
}

/// The two keys that move through files, under a heading at the bottom of the empty window, and
/// no more (owner, 2026-12-22): that screen should stay nearly blank. The keycaps match the open
/// buttons', but there is nothing to press yet, so these are plain text.
struct NavigationTipsView: View {
    let model: CoreModel

    var body: some View {
        let tips = [("Next", "next"), ("Previous", "prev")]
            .map { (word: $0.0, key: Self.keyName(model.shortcut($0.1))) }
            .filter { !$0.key.isEmpty }
        if !tips.isEmpty {
            VStack(spacing: 12) {
                Text("Navigation").fontWeight(.semibold)
                    .accessibilityAddTraits(.isHeader)
                HStack(spacing: 26) {
                    ForEach(tips, id: \.word) { tip in
                        HStack(spacing: 7) {
                            ShortcutView(shortcut: tip.key)
                            Text(tip.word)
                        }
                        .accessibilityElement(children: .combine)
                    }
                }
            }
            .font(.callout)
            .foregroundStyle(.secondary)
            .fixedSize()
        }
    }

    /// A word beside Space, for someone who doesn't know the symbol. Never "Delete": on most
    /// keyboards that's the other key, the one that deletes the photo (owner, 2026-12-24).
    static func keyName(_ shortcut: String) -> String {
        shortcut == "\u{232b}" ? "Backspace" : shortcut
    }
}

/// An album of the photo library with nothing in it (task #88). The panel beside it has the others.
struct EmptyAlbumView: View {
    let text: String

    var body: some View {
        VStack(spacing: 10) {
            Image(systemName: "photo.on.rectangle")
                .font(.system(size: 34))
            Text(text).font(.title3)
        }
        .foregroundStyle(.secondary)
        .allowsHitTesting(false)
    }
}
