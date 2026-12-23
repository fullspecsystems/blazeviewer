import SwiftUI

/// One album of the list below.
struct AlbumChoiceRow: Identifiable, Equatable {
    let id: String
    let title: String
    /// The folders it's in.
    let inside: String
    /// The number key that adds to it.
    let key: String

    /// Every word someone types is somewhere in its name or its folders.
    func matches(_ typed: String) -> Bool {
        let all = "\(inside) \(title)"
        return typed.split(whereSeparator: \.isWhitespace).allSatisfy { word in
            all.range(of: word, options: [.caseInsensitive, .diacriticInsensitive]) != nil
        }
    }
}

/// Which album photos go into (task #258). Typing narrows the list, the arrows choose, Return adds. A
/// name nobody has used yet makes a new album.
struct AlbumSheetView: View {
    let model: CoreModel
    @State private var typed = ""
    @State private var chosen: String?
    @FocusState private var focused: Bool

    private static let new = "new"

    private var rows: [AlbumChoiceRow] { model.albumChoices.filter { $0.matches(typed) } }
    private var name: String { typed.trimmingCharacters(in: .whitespacesAndNewlines) }

    /// What Return does: the chosen row, or the first one.
    private var target: String {
        let rows = rows
        if let chosen, chosen == Self.new || rows.contains(where: { $0.id == chosen }) {
            return chosen
        }
        return rows.first?.id ?? Self.new
    }

    var body: some View {
        let rows = rows
        let target = target
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 6) {
                Text(model.albumSheetTitle).font(.headline)
                if !model.choosingKey.isEmpty { KeyCap(model.choosingKey) }
            }
            TextField("Find or name an album", text: $typed)
                .focused($focused)
                .onAppear { focused = true }
                .onKeyPress(.downArrow) { move(1) }
                .onKeyPress(.upArrow) { move(-1) }
                .onChange(of: typed) { chosen = nil }
            ScrollViewReader { scroll in
                ScrollView {
                    LazyVStack(spacing: 2) {
                        ForEach(rows) { row in
                            line(row.title, row.inside, "rectangle.stack", row.key, target == row.id)
                                .id(row.id)
                                .onTapGesture { model.chooseAlbum(row.id) }
                                .accessibilityAction { model.chooseAlbum(row.id) }
                        }
                        line(
                            name.isEmpty ? "New Album…" : "New Album “\(name)”", "", "plus", "",
                            target == Self.new
                        )
                        .id(Self.new)
                        .onTapGesture { choose(Self.new) }
                        .accessibilityAction { choose(Self.new) }
                    }
                }
                .onChange(of: target) { scroll.scrollTo(target) }
            }
            .frame(height: 232)
            Text(model.albumSheetNote)
                .font(.callout)
                .foregroundStyle(.secondary)
                .lineLimit(2, reservesSpace: true)
            HStack {
                Spacer()
                Button("Cancel") { model.closeAlbumSheet() }.keyboardShortcut(.cancelAction)
                Button("Add") { add() }.keyboardShortcut(.defaultAction)
                    .disabled(target == Self.new && name.isEmpty)
            }
        }
        .padding(20)
        .frame(width: 360)
    }

    private func line(
        _ title: String, _ inside: String, _ icon: String, _ key: String, _ on: Bool
    ) -> some View {
        HStack(spacing: 8) {
            Image(systemName: icon).frame(width: 20)
                .foregroundStyle(on ? Color.white : Color.accentColor)
            VStack(alignment: .leading, spacing: 0) {
                Text(title)
                if !inside.isEmpty {
                    Text(inside).font(.caption)
                        .foregroundStyle(on ? Color.white.opacity(0.8) : Color.secondary)
                }
            }
            .lineLimit(1)
            .truncationMode(.middle)
            Spacer(minLength: 8)
            if !key.isEmpty { KeyCap(key) }
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 5)
        .foregroundStyle(on ? Color.white : Color.primary)
        .background(on ? Color.accentColor : .clear, in: RoundedRectangle(cornerRadius: 6))
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
    }

    /// Return goes to a button that may still have the closure of an earlier drawing, with the album that
    /// was highlighted then. So what's highlighted is looked up here, when it's pressed.
    private func add() {
        choose(target)
    }

    private func choose(_ id: String) {
        guard id == Self.new else { return model.chooseAlbum(id) }
        if name.isEmpty {
            chosen = Self.new // the name goes into the field above
            focused = true
        } else {
            model.nameAlbum(name)
        }
    }

    private func move(_ by: Int) -> KeyPress.Result {
        let ids = rows.map(\.id) + [Self.new]
        let at = ids.firstIndex(of: target) ?? 0
        chosen = ids[min(max(at + by, 0), ids.count - 1)]
        return .handled
    }
}

/// A key as it's drawn beside a command.
private struct KeyCap: View {
    let text: String
    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text)
            .font(.caption.monospacedDigit())
            .padding(.horizontal, 5)
            .padding(.vertical, 1)
            .overlay(RoundedRectangle(cornerRadius: 4).strokeBorder(.secondary.opacity(0.6)))
    }
}
