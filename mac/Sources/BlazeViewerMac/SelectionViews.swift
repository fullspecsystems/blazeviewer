// Selecting photos (task #259): the round check, on a thumbnail and on the photo itself, the
// Thumbnails panel's All | Selected switch, and what can be done with the selection at its foot.
//
// The check on the photo is a sign, not a button: a click there goes to the photo like any other.
// `V`, the circles on the thumbnails and the Edit menu do the selecting.

import SwiftUI

extension Color {
    /// Blaze's own orange. The photo on screen has the accent colour in the strip, so what's
    /// selected needs another one.
    static let selectionMark = Color(
        .sRGB, red: 1, green: Double(0x49) / 255, blue: Double(0x15) / 255)
}

/// The round check. Empty = a ring to click.
struct SelectionMark: View {
    var on = true
    let size: CGFloat

    var body: some View {
        Circle()
            .fill(on ? Color.selectionMark : Color.black.opacity(0.3))
            .overlay(Circle().strokeBorder(.white, lineWidth: max(1.5, size / 15)))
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

/// In the window's top right corner while the photo on screen is selected.
struct SelectedSign: View {
    var body: some View {
        SelectionMark(size: 48)
            .shadow(color: .black.opacity(0.35), radius: 6, y: 1)
            .accessibilityElement()
            .accessibilityLabel("Selected")
            .allowsHitTesting(false)
    }
}

/// A thumbnail's circle. Shift-click selects everything since the last click.
struct SelectButton: View {
    let model: CoreModel
    let item: Int
    let on: Bool
    let size: CGFloat
    /// Around the circle, so it's easy to hit.
    static let reach: CGFloat = 6

    @State private var hovered = false

    var body: some View {
        Button {
            model.selectThumb(item, through: NSEvent.modifierFlags.contains(.shift))
        } label: {
            SelectionMark(on: on, size: size)
                .scaleEffect(hovered ? 1.08 : 1)
                .padding(Self.reach)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
        .accessibilityLabel("Selected")
        .accessibilityAddTraits(on ? .isSelected : [])
        .help(on ? "Deselect" : "Select")
    }
}

/// All | Selected, above the strip. It's always there, so that selecting the first photo doesn't
/// push the thumbnails away from under the pointer.
struct StripFilterBar: View {
    let model: CoreModel
    static let height: CGFloat = 38

    var body: some View {
        HStack(spacing: 2) {
            segment("All", on: !model.selectedOnly, only: false)
            segment("Selected", on: model.selectedOnly, only: true, count: model.selectedCount)
        }
        .padding(2)
        .background(.quaternary, in: RoundedRectangle(cornerRadius: 9))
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
            .font(.callout)
            .foregroundStyle(on ? Color.primary : Color.panelSecondary)
            .padding(.horizontal, 4)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background {
                if on { RoundedRectangle(cornerRadius: 7).fill(Color.primary.opacity(0.14)) }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(only ? "Selected, \(count)" : label)
        .accessibilityAddTraits(on ? .isSelected : [])
        .help(only ? model.withShortcut("Show Selected", "show_selected") : "")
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
            Text("Nothing Selected").font(.headline)
            Text(
                key.isEmpty
                    ? "Click the circle on a thumbnail to select it."
                    : "Press \(key), or click the circle on a thumbnail, to select a photo."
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

    var body: some View {
        if oneLine {
            HStack(spacing: 6) {
                SelectionMark(size: 18)
                Text(model.selectedCount, format: .number)
                    .font(.callout.weight(.semibold))
                    .monospacedDigit()
                    .lineLimit(1)
                Spacer(minLength: 4)
                if model.selectedFiles { buttons(.icon).fixedSize() }
                deselect(short: true)
            }
            .padding(.leading, 4)
            .padding(8)
            .background(Color.primary.opacity(0.05))
        } else {
            rows
        }
    }

    private var rows: some View {
        VStack(spacing: 8) {
            ViewThatFits(in: .horizontal) {
                header(short: false)
                header(short: true)
            }
            if model.selectedFiles {
                // Icon and text side by side, or the icon on top where that doesn't fit.
                ViewThatFits(in: .horizontal) {
                    buttons(.wide)
                    buttons(.stacked)
                }
            }
        }
        .padding(8)
        .background(Color.primary.opacity(0.05))
    }

    private func header(short: Bool) -> some View {
        HStack(spacing: 7) {
            SelectionMark(size: 18)
            Text(short ? "\(model.selectedCount)" : "\(model.selectedCount) selected")
                .font(.callout.weight(.semibold))
                .monospacedDigit()
            Spacer(minLength: 4)
            deselect(short: short)
        }
        .lineLimit(1)
        .fixedSize(horizontal: false, vertical: true)
        .padding(.leading, 4)
    }

    private func deselect(short: Bool) -> some View {
        Button { model.menuAction("deselect_all") } label: {
            Group {
                if short { Image(systemName: "xmark") } else { Text("Deselect") }
            }
            .font(.callout)
            .foregroundStyle(Color.panelSecondary)
            .padding(4)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Deselect All")
        .help(model.withShortcut("Deselect All", "deselect_all"))
    }

    private func buttons(_ style: FootLabel.Style) -> some View {
        HStack(spacing: 6) {
            Menu {
                let rows = model.quickSortMenuRows()
                if rows.isEmpty { Text("No Folders Configured") }
                ForEach(rows) { row in
                    Button(row.title) { model.sortSelected(row.slot) }
                }
                Divider()
                Button("Configure Slots…") { model.menuAction("settings") }
            } label: {
                FootLabel(title: "Move to…", icon: "folder", style: style)
            }
            .menuStyle(.button)
            .menuIndicator(.hidden)
            .help("Move Selected To")
            Button { model.menuAction("delete_selected") } label: {
                FootLabel(title: "Trash", icon: "trash", style: style, tint: .red)
            }
            .help(model.withShortcut("Move Selected to Trash", "delete_selected"))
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
