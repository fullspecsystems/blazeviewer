// Selecting photos (task #259): the round check, on a thumbnail and on the photo itself, the
// Thumbnails panel's All | Selected switch, and what can be done with the selection at its foot.
//
// `V`, the circles on the thumbnails and in the count, and the Edit menu do the selecting. The check that
// stands alone on the photo is only a sign: a click there goes to the photo like any other.

import SwiftUI

/// The round check, in the accent colour. Empty = a ring to click, thin enough not to compete with
/// the picture.
struct SelectionMark: View {
    var on = true
    let size: CGFloat

    var body: some View {
        Circle()
            .fill(on ? Color.accentColor : Color.black.opacity(0.18))
            .overlay(
                Circle().strokeBorder(
                    .white.opacity(on ? 1 : 0.85), lineWidth: on ? max(1.5, size / 15) : 1.25))
            .overlay {
                if on {
                    Image(systemName: "checkmark")
                        .font(.system(size: size * 0.44, weight: .bold))
                        .foregroundStyle(.white)
                }
            }
            .frame(width: size, height: size)
    }
}

/// In the window's top right corner while the photo on screen is selected and the count isn't there.
struct SelectedSign: View {
    var body: some View {
        SelectionMark(size: 22)
            .shadow(color: .black.opacity(0.35), radius: 4, y: 1)
            .accessibilityElement()
            .accessibilityLabel("Checked")
            .allowsHitTesting(false)
    }
}

/// What's selected, small in the corner, while the Selected view isn't open (task #283). The circle is
/// the photo on screen's, as on its thumbnail: a click selects it or takes it out. A click on the number
/// leads to all of them.
///
/// Nothing moves under the pointer (the owner, 2026-12-24). An X comes up to the left, to deselect them
/// all, and a label underneath says what a click does. The system's own tooltips take seconds.
struct SelectionCount: View {
    let model: CoreModel
    /// The photo on screen is selected.
    let here: Bool

    private enum Part { case clear, toggle, show }

    @State private var near = false
    @State private var over = Part.show
    @State private var labelled = false
    static let height: CGFloat = 26
    /// Above and below, so it's easy to hit.
    private static let reach: CGFloat = 6

    var body: some View {
        let none = model.selectedCount == 0
        HStack(spacing: 0) {
            if near && !none {
                part(.clear, "deselect_all") {
                    Image(systemName: "xmark")
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(Color.panelSecondary)
                        .frame(width: 28)
                }
                .accessibilityLabel("Uncheck All")
                // Beside a lit part it would look like a step in its edge.
                Divider().frame(height: 14).opacity(over == .show ? 1 : 0)
            }
            part(.toggle, "toggle_selected") {
                ZStack {
                    if here {
                        SelectionMark(size: 16)
                    } else {
                        // Not white as on a thumbnail: this is on a panel, and has to differ from the
                        // check at a glance.
                        Circle().strokeBorder(Color.primary.opacity(0.75), lineWidth: 1.25)
                    }
                }
                .frame(width: 16, height: 16)
                .padding(.leading, 6)
                .padding(.trailing, 5)
            }
            .accessibilityLabel("Checked")
            .accessibilityAddTraits(here ? .isSelected : [])
            part(.show, "show_selected") {
                ZStack {
                    // Room for two digits, or the click that selects the tenth would move the circle.
                    Text("00").hidden().accessibilityHidden(true)
                    Text(model.selectedCount, format: .number)
                }
                .font(.callout.weight(.medium))
                .monospacedDigit()
                .padding(.leading, 3)
                .padding(.trailing, 9)
            }
            .disabled(none)
            .accessibilityLabel("\(model.selectedWords) checked. Show")
        }
        .lineLimit(1)
        .fixedSize()
        .buttonStyle(.plain)
        .background {
            Color.clear
                .panelBackground(cornerRadius: Self.height / 2, opacity: model.panelOpacity)
                .padding(.vertical, Self.reach)
        }
        .overlay(alignment: .topTrailing) {
            if near, labelled, let title = title(none) {
                Text(title)
                    .font(.callout)
                    .padding(.horizontal, 9)
                    .frame(height: 24)
                    .panelBackground(cornerRadius: 7, opacity: 1)
                    .fixedSize()
                    .padding(.top, Self.height + 2 * Self.reach)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
                    .transition(.opacity)
            }
        }
        .arrowCursorOnHover()
        .onHover { inside in
            model.pointAtCount(inside)
            withAnimation(.snappy(duration: 0.15)) { near = inside }
        }
        .onDisappear { model.pointAtCount(false) }
        // Not when the pointer only passes over.
        .task(id: near) {
            guard near else {
                labelled = false
                return
            }
            try? await Task.sleep(for: .milliseconds(150))
            if !Task.isCancelled { withAnimation(.easeOut(duration: 0.1)) { labelled = true } }
        }
        .padding(.vertical, -Self.reach)
    }

    private func title(_ none: Bool) -> String? {
        switch over {
        case .clear: none ? nil : model.withShortcut("Uncheck All", "deselect_all")
        case .toggle:
            model.withShortcut(
                "\(here ? "Uncheck" : "Check") This \(model.kindHere)", "toggle_selected")
        case .show: none ? nil : model.withShortcut("Show Checked", "show_selected")
        }
    }

    private func part(_ part: Part, _ action: String, @ViewBuilder _ label: () -> some View)
        -> some View
    {
        let round = Self.height / 2
        let first = part == .clear || (part == .toggle && model.selectedCount == 0)
        return Button {
            // The X goes with what it was for, and the pointer isn't on anything any more.
            if part == .clear { model.pointAtCount(false) }
            model.panelAction(action)
        } label: {
            label()
                .frame(height: Self.height)
                .background(
                    Color.primary.opacity(near && over == part ? 0.13 : 0),
                    in: UnevenRoundedRectangle(
                        topLeadingRadius: first ? round : 0, bottomLeadingRadius: first ? round : 0,
                        bottomTrailingRadius: part == .show ? round : 0,
                        topTrailingRadius: part == .show ? round : 0))
                .padding(.vertical, Self.reach)
                .contentShape(Rectangle())
        }
        // Leaving one part is coming to the next, or leaving them all.
        .onHover { if $0 { over = part } }
    }
}

/// A thumbnail's circle. Shift-click selects everything since the last click.
///
/// Like Photos' heart, the empty one is only there under the pointer. Once something is selected, the
/// others show faintly that they can be too.
struct SelectButton: View {
    let model: CoreModel
    let item: Int
    let on: Bool
    let size: CGFloat
    /// The pointer is over the thumbnail.
    let near: Bool
    /// Around the circle, so it's easy to hit.
    static let reach: CGFloat = 6

    @State private var hovered = false

    var body: some View {
        Button {
            model.selectThumb(item, through: NSEvent.modifierFlags.contains(.shift))
        } label: {
            // Only the drawing fades: the button stays, for clicks and for VoiceOver.
            SelectionMark(on: on, size: size)
                .opacity(on || near || hovered ? 1 : model.selectedCount > 0 ? 0.4 : 0)
                .animation(.easeOut(duration: 0.12), value: near)
                .scaleEffect(hovered ? 1.08 : 1)
                .padding(Self.reach)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
        // Which photo, and then whether it is. The same name as the thumbnail's.
        .accessibilityLabel("Check \(model.thumbName(item))")
        .accessibilityAddTraits(on ? .isSelected : [])
        .help(on ? "Uncheck" : "Check")
    }
}

/// All | Selected, above the strip. It's always there, so that selecting the first photo doesn't
/// push the thumbnails away from under the pointer.
struct StripFilterBar: View {
    let model: CoreModel
    static let height: CGFloat = 36
    /// Like the segmented controls in Settings: that tall, and the segment that's on fills it.
    private static let control: CGFloat = 24
    private static let corner: CGFloat = 6

    var body: some View {
        HStack(spacing: 0) {
            segment("All", on: !model.selectedOnly, only: false)
            segment("Checked", on: model.selectedOnly, only: true, count: model.selectedInPanel)
        }
        .frame(height: Self.control)
        .background(.quaternary, in: RoundedRectangle(cornerRadius: Self.corner))
        .padding(.horizontal, 8)
        .frame(height: Self.height)
    }

    private func segment(_ label: String, on: Bool, only: Bool, count: Int = 0) -> some View {
        Button { model.showOnlySelected(only) } label: {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 5) {
                    Text(label)
                    if count > 0 { number(count) }
                }
                HStack(spacing: 4) {
                    if only { Image(systemName: "checkmark.circle.fill") } else { Text(label) }
                    if count > 0 { number(count) }
                }
            }
            .lineLimit(1)
            .font(.body)
            .foregroundStyle(on ? Color.primary : Color.panelSecondary)
            .padding(.horizontal, 4)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background {
                if on { RoundedRectangle(cornerRadius: Self.corner).fill(Color.primary.opacity(0.14)) }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(only ? "Checked, \(count.formatted())" : label)
        .accessibilityAddTraits(on ? .isSelected : [])
        .help(only ? model.withShortcut("Show Checked", "show_selected") : "")
    }

    private func number(_ count: Int) -> some View {
        Text(count, format: .number).monospacedDigit()
    }
}

/// The Selected view without anything in it.
struct NothingSelectedView: View {
    let model: CoreModel

    var body: some View {
        let key = model.shortcut("toggle_selected")
        VStack(spacing: 8) {
            SelectionMark(size: 26).opacity(0.8)
            Text(model.selectedCount == 0 ? "Nothing Checked" : "Nothing Checked Here").font(.headline)
            Text(
                key.isEmpty
                    ? "Click the circle on a thumbnail to check it."
                    : "Press \(key), or click the circle on a thumbnail, to check a photo."
            )
            .font(.callout)
            .foregroundStyle(Color.panelSecondary)
        }
        .multilineTextAlignment(.center)
        .padding(16)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

/// How many are selected, and what can be done with them.
struct SelectionFoot: View {
    let model: CoreModel
    /// In a low window: everything in one line, the commands as icons.
    let oneLine: Bool
    /// An album has one command more than fits beside each other in the narrowest panel.
    private var narrow: Bool {
        model.canChangeLibrary && model.canRemoveFromAlbum && model.treeWidth < 156
    }

    var body: some View {
        if oneLine || narrow {
            HStack(spacing: 6) {
                SelectionMark(size: 18)
                ViewThatFits(in: .horizontal) {
                    count(model.selectedWords)
                    count(model.selectedCount.formatted())
                }
                Spacer(minLength: 4)
                if model.selectedFiles || model.canChangeLibrary {
                    ViewThatFits(in: .horizontal) {
                        buttons(.icon).fixedSize()
                        more
                    }
                }
                deselect(short: true)
            }
            .padding(.leading, 4)
            .padding(8)
            .background(Color.primary.opacity(0.05))
            .help(model.selectedElsewhere)
        } else {
            rows
        }
    }

    private var rows: some View {
        VStack(spacing: 8) {
            ViewThatFits(in: .horizontal) {
                header("\(model.selectedWords) checked", short: false)
                header(model.selectedWords, short: false)
                header(model.selectedWords, short: true)
                header(model.selectedCount.formatted(), short: true)
            }
            // The thumbnails above are only those of this folder, and the commands below are about all of them.
            if !model.selectedElsewhere.isEmpty {
                Text(model.selectedElsewhere)
                    .font(.caption)
                    .foregroundStyle(Color.panelSecondary)
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.leading, 29)
            }
            if model.selectedFiles || model.canChangeLibrary {
                // Icon and text side by side, or the icon on top where that doesn't fit.
                ViewThatFits(in: .horizontal) {
                    buttons(.wide)
                    buttons(.stacked)
                    buttons(.icon)
                }
            }
        }
        .padding(8)
        .background(Color.primary.opacity(0.05))
    }

    private func count(_ text: String) -> some View {
        Text(text)
            .font(.callout.weight(.semibold))
            .monospacedDigit()
            .lineLimit(1)
    }

    private func header(_ text: String, short: Bool) -> some View {
        HStack(spacing: 7) {
            SelectionMark(size: 18)
            count(text)
            Spacer(minLength: 4)
            deselect(short: short)
        }
        .lineLimit(1)
        .fixedSize(horizontal: false, vertical: true)
        .padding(.leading, 4)
    }

    private func deselect(short: Bool) -> some View {
        Button { model.panelAction("deselect_all") } label: {
            Group {
                if short { Image(systemName: "xmark") } else { Text("Uncheck") }
            }
            .font(.callout)
            .foregroundStyle(Color.panelSecondary)
            .padding(4)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Uncheck All")
        .help(model.withShortcut("Uncheck All", "deselect_all"))
    }

    @ViewBuilder
    private func buttons(_ style: FootLabel.Style) -> some View {
        if model.canChangeLibrary { albumButtons(style) } else { fileButtons(style) }
    }

    /// All of them behind one button.
    private var more: some View {
        Menu {
            Menu(model.canChangeLibrary ? "Add to" : copies ? "Copy to" : "Move to") { places }
            if model.canChangeLibrary {
                if model.canRemoveFromAlbum {
                    Button("Remove from Album") { model.panelAction("remove_selected_from_album") }
                }
                Button(favorite.help) { model.panelAction("favorite_selected") }
                Divider()
                Button("Delete from Library…") { model.panelAction("delete_selected") }
            } else {
                Divider()
                Button("Move to Trash") { model.panelAction("delete_selected") }
            }
        } label: {
            FootLabel(title: "More", icon: "ellipsis.circle", style: .icon)
        }
        .menuStyle(.button)
        .menuIndicator(.hidden)
        .buttonStyle(.plain)
        .fixedSize()
        .help("What to Do with the Checked Photos")
    }

    /// The number keys' albums or folders.
    @ViewBuilder private var places: some View {
        let rows = model.quickSortMenuRows()
        if rows.isEmpty, !model.canChangeLibrary { Text("No Folders Configured") }
        ForEach(rows) { row in
            Button(row.title) { model.sortSelected(row.slot) }
        }
        if model.canChangeLibrary {
            if !rows.isEmpty { Divider() }
            Button("Choose Album…") { model.panelAction("add_selected_to_album") }
        } else {
            Divider()
            Button("Configure Slots…") { model.menuAction(CoreModel.configureSlots) }
        }
    }

    private var copies: Bool { model.sortSelectedButton.hasPrefix("Copy") }

    /// When they all are favorites, the button takes them out, as in Photos.
    private var favorite: (title: String, icon: String, help: String) {
        model.selectedAreFavorites
            ? ("Unfavorite", "heart.slash", "Remove from Favorites")
            : ("Favorite", "heart", "Add to Favorites")
    }

    /// For the photos of a library (task #258).
    private func albumButtons(_ style: FootLabel.Style) -> some View {
        HStack(spacing: 6) {
            Menu {
                places
            } label: {
                FootLabel(title: "Add to…", icon: "rectangle.stack.badge.plus", style: style)
            }
            .menuStyle(.button)
            .menuIndicator(.hidden)
            .help("Add Checked to Album")
            if model.canRemoveFromAlbum {
                Button { model.panelAction("remove_selected_from_album") } label: {
                    FootLabel(title: "Remove", icon: "rectangle.stack.badge.minus", style: style)
                }
                .help(model.withShortcut("Remove Checked from Album", "remove_selected_from_album"))
            }
            Button { model.panelAction("favorite_selected") } label: {
                FootLabel(title: favorite.title, icon: favorite.icon, style: style)
            }
            .help(model.withShortcut(favorite.help, "favorite_selected"))
            Button { model.panelAction("delete_selected") } label: {
                FootLabel(title: "Delete", icon: "trash", style: style, tint: .red)
            }
            .help(model.withShortcut("Delete Checked from Library", "delete_selected"))
        }
        .buttonStyle(.plain)
    }

    private func fileButtons(_ style: FootLabel.Style) -> some View {
        HStack(spacing: 6) {
            Menu {
                places
            } label: {
                FootLabel(title: model.sortSelectedButton, icon: "folder", style: style)
            }
            .menuStyle(.button)
            .menuIndicator(.hidden)
            .help(copies ? "Copy Checked To" : "Move Checked To")
            Button { model.panelAction("delete_selected") } label: {
                FootLabel(title: "Trash", icon: "trash", style: style, tint: .red)
            }
            .help(model.withShortcut(model.fileCommands.first { $0.id == "delete_selected" }?.title ?? "", "delete_selected"))
        }
        .buttonStyle(.plain)
    }
}

private struct FootLabel: View {
    enum Style { case wide, stacked, icon }

    let title: String
    let icon: String
    let style: Style
    var tint: Color = .primary

    @State private var hovered = false

    var body: some View {
        let layout =
            style == .stacked
            ? AnyLayout(VStackLayout(spacing: 3)) : AnyLayout(HStackLayout(spacing: 6))
        layout {
            Image(systemName: icon).font(.system(size: 14)).frame(width: 18, height: 17)
            if style != .icon { Text(title).font(style == .stacked ? .caption : .callout) }
        }
        .accessibilityElement()
        .accessibilityLabel(title)
        .lineLimit(1)
        .fixedSize()
        .foregroundStyle(tint)
        .padding(.horizontal, 6)
        .padding(.vertical, 6)
        .frame(maxWidth: .infinity)
        .background(
            Color.primary.opacity(hovered ? 0.14 : 0.08), in: RoundedRectangle(cornerRadius: 9)
        )
        .contentShape(Rectangle())
        .onHover { hovered = $0 }
    }
}
