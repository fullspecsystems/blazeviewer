import SwiftUI

/// What can be done with the checked files, at the foot of the list (task #396; the owner, 2026-12-30: "The button bar is actually quite nice. I like it."). It's there
/// while something is checked, in whichever folder that is. The idea: check files here and there, go to where they belong, and press one button.
///
/// "Here" is always the folder that's listed. The menu's commands go into a selected folder, and say so.
struct BrowseCheckedBar: View {
    let browse: BrowseModel
    let checked: BrowseCheckedActions
    let width: CGFloat

    /// From here on everything is in one line.
    static let inLine: CGFloat = 440
    /// Below that the buttons say only "Move" and "Copy". The icon stays: who has used them before knows them by it (the owner, 2026-12-30).
    static let roomy: CGFloat = 310

    var body: some View {
        VStack(spacing: 6) {
            HStack(spacing: 6) {
                SelectionMark(size: 16).accessibilityHidden(true)
                Text(checked.says).font(.callout.weight(.semibold)).monospacedDigit()
                Spacer(minLength: 4)
                if width >= Self.inLine || !checked.here { buttons(wide: false) }
                close
            }
            if width < Self.inLine, checked.here { HStack(spacing: 6) { buttons(wide: true) } }
        }
        .lineLimit(1)
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .background(Color.accentColor.opacity(0.10))
        .overlay(alignment: .top) { Divider() }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Checked files")
    }

    /// `wide`: they share a line of their own.
    @ViewBuilder private func buttons(wide: Bool) -> some View {
        if checked.here {
            let here = width >= Self.roomy ? " Here" : ""
            put("Move" + here, "folder", checked.moves, wide) { browse.putCheckedHere(moving: true) }
            put("Copy" + here, "doc.on.doc", checked.copies, wide) { browse.putCheckedHere(moving: false) }
        }
        Button { browse.trashChecked() } label: { Image(systemName: "trash").frame(width: 30, height: 24) }
            .buttonStyle(CheckedButton())
            .help(checked.trash)
            .accessibilityLabel(checked.trash)
    }

    private func put(_ title: String, _ icon: String, _ tip: String, _ wide: Bool, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 5) {
                Image(systemName: icon)
                Text(title)
            }
            .padding(.horizontal, wide ? 4 : 9)
            .frame(maxWidth: wide ? .infinity : nil)
            .frame(height: 24)
        }
        .buttonStyle(CheckedButton())
        .disabled(!checked.can)
        .help(tip)
        .accessibilityHint(tip)
    }

    private var close: some View {
        Button { browse.uncheckAll() } label: {
            Image(systemName: "xmark").font(.system(size: 10, weight: .semibold)).foregroundStyle(.secondary)
                .frame(width: 24, height: 24).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help("Uncheck All")
        .accessibilityLabel("Uncheck All")
    }
}

private struct CheckedButton: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.callout)
            .opacity(isEnabled ? 1 : 0.4)
            .background(.quaternary.opacity(configuration.isPressed ? 1 : 0.8), in: Capsule())
            .brightness(configuration.isPressed ? -0.08 : 0)
            .contentShape(Capsule())
    }
}
