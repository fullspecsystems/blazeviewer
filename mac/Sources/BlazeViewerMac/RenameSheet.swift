import BlazeMacFfi
import SwiftUI

/// The sheet for renaming many files (task #369), as in the mock-up the owner chose: a way to make the names, the names it makes, and one button.
struct RenameSheet: View {
    static let size = CGSize(width: 780, height: 600)

    @Bindable var rename: RenameModel

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(rename.state.title).font(.title3.weight(.semibold))
                Text(rename.state.place).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
            }
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isHeader)
            Picker("Way", selection: $rename.way) {
                ForEach(RenameModel.Way.allCases) { Text($0.title).tag($0) }
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .fixedSize()
            // As tall as the tallest, so that the list stays where it is.
            VStack(alignment: .leading, spacing: 8) {
                switch rename.way {
                case .replace: replace
                case .add: add
                case .number: number
                case .metadata: metadata
                }
                hint
            }
            .frame(height: 118, alignment: .top)
            RenameList(rename: rename)
            HStack {
                Picker("Duplicate names", selection: $rename.skip) {
                    Text("Add a number").tag(false)
                    Text("Skip").tag(true)
                }
                .fixedSize()
                Spacer()
                if rename.state.marked > 0 {
                    Toggle(rename.state.onlyMarked, isOn: $rename.onlyMarked)
                }
            }
            HStack {
                Text(rename.state.status).foregroundStyle(.secondary).lineLimit(1)
                Spacer()
                Button("Cancel") { rename.cancel() }
                    .keyboardShortcut(.cancelAction)
                Button(rename.state.button) { rename.go() }
                    .keyboardShortcut(.defaultAction)
                    .disabled(!rename.state.canGo)
            }
        }
        .padding(20)
        .frame(width: Self.size.width, height: Self.size.height)
    }

    /// What can be typed here, or what's wrong with what was typed.
    private var hint: some View {
        let trouble = rename.isInAField ? "" : rename.state.trouble
        let help =
            switch rename.way {
            case .replace where rename.regex: "In Replace with, $1 is what the first ( ) found."
            case .replace: "A * is any text. In Replace with, it puts that text back."
            case .add: ""
            case .number: ""
            case .metadata where rename.asText: "A % lists the fields, a / makes a folder, and [ ] is left out when something in it is missing."
            case .metadata: "Click a field to change it. Type between the fields. A / makes a folder."
            }
        return Text(trouble.isEmpty ? help : trouble)
            .font(.callout)
            .foregroundStyle(trouble.isEmpty ? AnyShapeStyle(.secondary) : AnyShapeStyle(.orange))
            .lineLimit(2)
            .fixedSize(horizontal: false, vertical: true)
    }

    private var replace: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .bottom, spacing: 12) {
                labelled("Find") { PatternEditor(text: $rename.find, model: rename, label: "Find").framed() }
                labelled("Replace with") { PatternEditor(text: $rename.with, model: rename, label: "Replace with").framed() }
                AddFieldButton(rename: rename)
            }
            Toggle("Regular expression", isOn: $rename.regex)
        }
    }

    private var add: some View {
        HStack(alignment: .bottom, spacing: 12) {
            labelled("Text") { TextField("Text", text: $rename.added).textFieldStyle(.roundedBorder).labelsHidden() }
            Picker("Where", selection: $rename.addAfter) {
                Text("after the name").tag(true)
                Text("before the name").tag(false)
            }
            .labelsHidden()
            .fixedSize()
        }
    }

    private var number: some View {
        HStack(alignment: .bottom, spacing: 12) {
            labelled("Name") { TextField("Name", text: $rename.name).textFieldStyle(.roundedBorder).labelsHidden() }
            labelled("Start at") {
                TextField("Start at", value: $rename.start, format: .number.grouping(.never))
                    .textFieldStyle(.roundedBorder).labelsHidden()
            }
            .frame(width: 90)
            Picker("Digits", selection: $rename.digits) {
                Text("1").tag(1)
                Text("01").tag(2)
                Text("001").tag(3)
                Text("0001").tag(4)
            }
            .fixedSize()
        }
    }

    private var metadata: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 12) {
                Picker("Preset", selection: Binding(get: { rename.pattern }, set: { rename.choose(preset: $0) })) {
                    ForEach(rename.presets, id: \.pattern) { Text($0.name).tag($0.pattern) }
                    if !rename.presets.contains(where: { $0.pattern == rename.pattern }) {
                        Divider()
                        Text("Custom").tag(rename.pattern)
                    }
                }
                .fixedSize()
                Spacer()
                Picker("Show as", selection: $rename.asText) {
                    Text("Fields").tag(false)
                    Text("Pattern").tag(true)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .fixedSize()
                AddFieldButton(rename: rename)
            }
            PatternEditor(
                text: Binding(get: { rename.pattern }, set: { rename.typed(pattern: $0) }), model: rename, capsules: !rename.asText, lines: 2,
                label: "Pattern"
            )
            .framed()
        }
    }

    private func labelled(_ title: String, @ViewBuilder _ field: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.callout).foregroundStyle(.secondary).accessibilityHidden(true)
            field()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

extension View {
    /// The frame and the ground of a text field.
    fileprivate func framed() -> some View {
        background(Color(nsColor: .textBackgroundColor), in: .rect(cornerRadius: 5))
            .overlay(RoundedRectangle(cornerRadius: 5).strokeBorder(.separator))
    }
}

/// All fields that these files can have, with what the first one has for each.
private struct AddFieldButton: View {
    let rename: RenameModel
    @State private var open = false

    var body: some View {
        Button("Add Field…") { open = true }
            .popover(isPresented: $open, arrowEdge: .bottom) {
                AddFieldList(rename: rename) { id in
                    open = false
                    // The editor gets the keys back once the popover is gone.
                    DispatchQueue.main.async { rename.insert(id) }
                }
            }
    }
}

struct AddFieldList: View {
    let rename: RenameModel
    let choose: (String) -> Void
    @State private var text = ""
    @State private var chosen: String?
    @FocusState private var typing: Bool

    var body: some View {
        let fields = rename.fields(text)
        let groups = fields.map(\.group).reduce(into: [String]()) { if !$0.contains($1) { $0.append($1) } }
        VStack(spacing: 0) {
            TextField("Search, like “band” or “lens”", text: $text)
                .textFieldStyle(.roundedBorder)
                .focused($typing)
                .onSubmit { (chosen ?? fields.first?.id).map(choose) }
                .onKeyPress(.downArrow) { step(1, fields) }
                .onKeyPress(.upArrow) { step(-1, fields) }
                .padding(10)
            ScrollViewReader { scroll in
                List(selection: $chosen) {
                    ForEach(groups, id: \.self) { group in
                        Section(group) {
                            ForEach(fields.filter { $0.group == group }) { field in
                                HStack {
                                    Text(field.label)
                                    Spacer(minLength: 16)
                                    Text(field.example).foregroundStyle(.secondary).lineLimit(1).truncationMode(.tail)
                                }
                                .contentShape(.rect)
                                .onTapGesture { choose(field.id) }
                                .accessibilityElement(children: .combine)
                                .accessibilityAddTraits(.isButton)
                                .accessibilityAction { choose(field.id) }
                            }
                        }
                    }
                }
                .listStyle(.inset)
                .onChange(of: chosen) { _, id in id.map { scroll.scrollTo($0) } }
            }
            Divider()
            Text("In gray, as an example: what the first file has.")
                .font(.caption).foregroundStyle(.secondary)
                .padding(8)
        }
        .frame(width: 340, height: 400)
        .onAppear { typing = true }
        .onChange(of: text) { chosen = nil }
    }

    /// The arrows go through the list while somebody types.
    private func step(_ by: Int, _ fields: [RenameField]) -> KeyPress.Result {
        guard !fields.isEmpty else { return .handled }
        let at = fields.firstIndex { $0.id == chosen } ?? (by > 0 ? -1 : fields.count)
        chosen = fields[min(max(at + by, 0), fields.count - 1)].id
        return .handled
    }
}

/// Every file: the name it has, and the one it gets.
struct RenameList: View {
    let rename: RenameModel

    struct Row: Identifiable { let id: Int }

    var body: some View {
        // The rows ask the core for what they show, whenever there's another plan.
        let version = rename.state.version
        Table((0..<rename.listed).map(Row.init)) {
            TableColumn("Current name") { row in
                let r = rename.row(row.id)
                Text(r.old.toString()).lineLimit(1).truncationMode(.middle).help(r.old.toString()).id(version)
            }
            .width(min: 120, ideal: 220)
            TableColumn("New name") { row in RenameNewName(row: rename.row(row.id)).id(version) }
                .width(min: 200, ideal: 460)
        }
        .tableStyle(.inset(alternatesRowBackgrounds: false))
        .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(.separator))
        .clipShape(.rect(cornerRadius: 6))
    }
}

/// The new name with its folders, and one word if there's something special about it.
struct RenameNewName: View {
    let folders, head, number, tail, word, sentence: String
    let stays, changes: Bool

    init(row: RenameRowFfi) {
        folders = row.folders.toString()
        head = row.head.toString()
        number = row.number.toString()
        tail = row.tail.toString()
        word = row.word.toString()
        sentence = row.sentence.toString()
        stays = row.stays
        changes = row.changes
    }

    /// Hebrew in one part doesn't turn the others around.
    private static func apart(_ text: String) -> String { text.isEmpty ? "" : "\u{2068}\(text)\u{2069}" }

    private var above: String {
        folders.split(separator: "/").map { Self.apart(String($0)) + " / " }.joined()
    }

    /// The whole name is one piece of text, with its number in blue. As three pieces, each of them was laid out from left to right, and a Hebrew
    /// name with a number read the other way round from the same name without one.
    var name: AttributedString {
        var added = AttributedString(number)
        added.foregroundColor = .blue
        added.inlinePresentationIntent = .stronglyEmphasized
        return AttributedString("\u{2068}\(head)") + added + AttributedString("\(tail)\u{2069}")
    }

    var body: some View {
        HStack(spacing: 8) {
            HStack(spacing: 0) {
                // Without enough room it's the folders that are shortened, and the name only when they're gone.
                if !folders.isEmpty { Text(above).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle) }
                Text(name).foregroundStyle(changes ? .primary : .secondary).lineLimit(1).truncationMode(.middle).layoutPriority(1)
            }
            .help(folders + head + number + tail)
            Spacer(minLength: 0)
            if !word.isEmpty {
                Label(word, systemImage: stays ? "exclamationmark.triangle.fill" : "info.circle.fill")
                    .labelStyle(.titleAndIcon)
                    .foregroundStyle(stays ? .orange : .blue)
                    .fixedSize()
                    .help(sentence)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(folders + head + number + tail)
        .accessibilityValue(sentence)
    }
}

extension NSWindow {
    /// A sheet hangs from the middle of its window, also where that's off the screen. So a window that's smaller than its sheet moves as far as
    /// the sheet needs, and no further.
    func makeRoom(for sheet: CGSize) {
        guard let visible = screen?.visibleFrame, !styleMask.contains(.fullScreen) else { return }
        let move = Self.room(for: sheet, below: contentLayoutRect.maxY, of: frame, on: visible)
        if move != .zero { setFrameOrigin(NSPoint(x: frame.minX + move.width, y: frame.minY + move.height)) }
    }

    /// `top`: where the sheet hangs from, counted from the window's bottom.
    static func room(for sheet: CGSize, below top: CGFloat, of window: NSRect, on visible: NSRect) -> CGSize {
        let (left, bottom) = (window.midX - sheet.width / 2, window.minY + top - sheet.height)
        let right = min(0, visible.maxX - left - sheet.width)
        let across = left < visible.minX ? visible.minX - left : right
        // The title bar stays where somebody can reach it.
        let up = max(0, min(visible.minY - bottom, visible.maxY - window.maxY))
        return CGSize(width: across, height: up)
    }
}
