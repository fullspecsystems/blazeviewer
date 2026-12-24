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

/// What's in the list, and what Return takes.
struct AlbumSearch {
    enum Choice: Hashable {
        case new
        case album(String)
    }

    var albums: [AlbumChoiceRow]
    var typed = "" {
        didSet { if typed != oldValue { chosen = nil } }
    }
    private var chosen: Choice?

    init(_ albums: [AlbumChoiceRow]) { self.albums = albums }

    var rows: [AlbumChoiceRow] { albums.filter { $0.matches(typed) } }
    /// What was typed, as a name for a new album.
    var name: String { typed.trimmingCharacters(in: .whitespacesAndNewlines) }

    /// What's highlighted: where the arrows went, or the first album. New Album is above that one, but
    /// only comes by itself when there's no album. Otherwise the name of an album and Return would make
    /// another one with that name.
    var target: Choice {
        let all = choices
        if let chosen, all.contains(chosen) { return chosen }
        return all.count > 1 ? all[1] : .new
    }

    private var choices: [Choice] { [.new] + rows.map { .album($0.id) } }

    mutating func move(_ by: Int) {
        let all = choices
        let at = all.firstIndex(of: target) ?? 0
        chosen = all[min(max(at + by, 0), all.count - 1)]
    }

    /// Photos allows several albums with the same name. That's rarely what someone wants.
    static func isTaken(_ name: String, by albums: [AlbumChoiceRow]) -> Bool {
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        return albums.contains { $0.title.localizedCaseInsensitiveCompare(name) == .orderedSame }
    }
}

/// Which album photos go into (task #258).
struct AlbumSheetView: View {
    let model: CoreModel

    var body: some View {
        AlbumPicker(
            title: model.albumSheetTitle, key: model.choosingKey, note: model.albumSheetNote,
            action: "Add", choices: model.albumChoices, choose: model.chooseAlbum,
            create: model.nameAlbum, cancel: model.closeAlbumSheet)
    }
}

/// A list of albums. Typing narrows it, the arrows choose, Return takes what's highlighted. New Album…
/// asks for the name in a dialog of its own, as New Folder does when saving a file: a field that both
/// searched and named was confusing (the owner, 2026-12-23).
struct AlbumPicker: View {
    let title: String
    var key = ""
    var note = ""
    let action: String
    let choices: [AlbumChoiceRow]
    let choose: (String) -> Void
    let create: (String) -> Void
    let cancel: () -> Void

    @State private var search = AlbumSearch([])
    @State private var naming = false
    /// The name someone gave. The album is made when that dialog has gone, because this one goes then,
    /// and a sheet can't leave under another.
    @State private var named: String?
    @FocusState private var focused: Bool

    var body: some View {
        let rows = search.rows
        let target = search.target
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 6) {
                Text(title).font(.headline)
                if !key.isEmpty { KeyCap(key) }
            }
            searchField
            VStack(spacing: 4) {
                // Above the list, so that it's there however long that is.
                line(newTitle, "", "plus", "", target == .new)
                    .onTapGesture { naming = true }
                    .accessibilityAction { naming = true }
                Divider()
                ScrollViewReader { scroll in
                    ScrollView {
                        LazyVStack(spacing: 2) {
                            ForEach(rows) { row in
                                line(
                                    row.title, row.inside, "rectangle.stack", row.key,
                                    target == .album(row.id)
                                )
                                .id(row.id)
                                .onTapGesture { choose(row.id) }
                                .accessibilityAction { choose(row.id) }
                            }
                        }
                    }
                    .onChange(of: target) {
                        if case .album(let id) = target { scroll.scrollTo(id) }
                    }
                }
                .frame(height: 218)
                .overlay {
                    if rows.isEmpty {
                        Text(choices.isEmpty ? "No albums yet" : "No albums found")
                            .foregroundStyle(.secondary)
                    }
                }
            }
            if !note.isEmpty {
                Text(note)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack {
                Spacer()
                Button("Cancel", action: cancel).keyboardShortcut(.cancelAction)
                Button(action) { takeHighlighted() }.keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 360)
        .onAppear {
            search = AlbumSearch(choices)
            focused = true
        }
        .sheet(isPresented: $naming, onDismiss: namingEnded) {
            NewAlbumView(
                name: search.name, albums: choices,
                create: {
                    named = $0
                    naming = false
                },
                cancel: { naming = false })
        }
    }

    private func namingEnded() {
        if let named {
            create(named)
        } else {
            focused = true // back to the search
        }
    }

    private var searchField: some View {
        HStack(spacing: 5) {
            Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
            TextField("Search albums", text: $search.typed)
                .textFieldStyle(.plain)
                .focused($focused)
                .onKeyPress(.downArrow) { move(1) }
                .onKeyPress(.upArrow) { move(-1) }
            if !search.typed.isEmpty {
                Button {
                    search.typed = ""
                    focused = true
                } label: {
                    Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Clear Search")
            }
        }
        .padding(.horizontal, 7)
        .padding(.vertical, 5)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 6))
        .overlay {
            RoundedRectangle(cornerRadius: 6)
                .strokeBorder(focused ? Color.accentColor : Color.secondary.opacity(0.4))
        }
    }

    private var newTitle: String {
        let looked = search.rows.isEmpty && !search.name.isEmpty
        return looked ? "New Album “\(search.name)”…" : "New Album…"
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
    private func takeHighlighted() {
        switch search.target {
        case .new: naming = true
        case .album(let id): choose(id)
        }
    }

    private func move(_ by: Int) -> KeyPress.Result {
        search.move(by)
        return .handled
    }
}

/// The + beside Albums, and Rename (tasks #285 and #286).
struct AlbumNameSheetView: View {
    let model: CoreModel

    var body: some View {
        NewAlbumView(
            name: model.renaming, was: model.renaming, albums: model.albumChoices,
            create: model.albumNamed, cancel: model.closeAlbumSheet)
    }
}

/// The name of a new album, or another one for an album that's there.
private struct NewAlbumView: View {
    @State var name: String
    var was = ""
    let albums: [AlbumChoiceRow]
    let create: (String) -> Void
    let cancel: () -> Void
    @FocusState private var focused: Bool

    private var trimmed: String { name.trimmingCharacters(in: .whitespacesAndNewlines) }

    /// Its own name is no surprise, also with other capitals.
    private var taken: Bool {
        (was.isEmpty || trimmed.localizedCaseInsensitiveCompare(was) != .orderedSame)
            && AlbumSearch.isTaken(name, by: albums)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(was.isEmpty ? "New Album" : "Rename Album").font(.headline)
            TextField("Name", text: $name)
                .focused($focused)
                .onAppear { focused = true }
            Text(taken ? "You already have an album with this name." : " ")
                .font(.callout)
                .foregroundStyle(.secondary)
            HStack {
                Spacer()
                Button("Cancel", action: cancel).keyboardShortcut(.cancelAction)
                Button(was.isEmpty ? "Create" : "Rename") { if !trimmed.isEmpty { create(trimmed) } }
                    .keyboardShortcut(.defaultAction)
                    .disabled(trimmed.isEmpty)
            }
        }
        .padding(20)
        .frame(width: 300)
    }
}

/// A key as it's drawn beside a command.
struct KeyCap: View {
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
