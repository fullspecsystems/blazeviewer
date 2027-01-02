import BlazeMacFfi
import SwiftUI

/// What's in the window for renaming many files (task #369), as in the mock-up the owner chose: a way to make the names, the names it makes, and one
/// button.
struct RenameView: View {
    static let size = CGSize(width: 800, height: 580)
    static let least = CGSize(width: 680, height: 420)

    @Bindable var rename: RenameModel
    /// How many files, and where they are: the window's title.
    var titled: (String, String) -> Void = { _, _ in }
    /// Another way was chosen, with other fields.
    var changed: () -> Void = {}
    /// The fields are as tall as the button beside them, whatever that is on this macOS.
    @State private var buttonHeight: CGFloat = 24

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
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
            // While there's a mistake above, the rows are those from before it.
            RenameList(rename: rename).opacity(rename.state.trouble.isEmpty ? 1 : 0.45)
            // The box about the marked ones has a line of its own when there's no room beside the menus.
            ViewThatFits(in: .horizontal) {
                HStack {
                    choices
                    Spacer()
                    onlyMarked
                }
                VStack(alignment: .leading, spacing: 10) {
                    choices
                    onlyMarked
                }
            }
            HStack {
                Text(rename.state.status).foregroundStyle(.secondary).lineLimit(1)
                Spacer()
                Button("Cancel") { rename.escape() }
                    .keyboardShortcut(.cancelAction)
                Button(rename.state.button) { rename.go() }
                    .keyboardShortcut(.defaultAction)
                    .disabled(!rename.state.canGo)
            }
        }
        .padding(20)
        .frame(minWidth: Self.least.width, idealWidth: Self.size.width, minHeight: Self.least.height, idealHeight: Self.size.height)
        .onChange(of: rename.way) { changed() }
        .onChange(of: [rename.state.title, rename.state.place], initial: true) { _, new in
            if rename.state.shown { titled(new[0], new[1]) }
        }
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
                labelled("Find") { PatternEditor(text: $rename.find, model: rename, height: buttonHeight, field: .find, label: "Find").framed() }
                labelled("Replace with") { PatternEditor(text: $rename.with, model: rename, height: buttonHeight, field: .with, label: "Replace with").framed() }
                AddFieldButton(rename: rename)
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { if $0 > 0 { buttonHeight = $0 } }
            }
            HStack(spacing: 6) {
                Toggle("Match case", isOn: $rename.matchesCase).padding(.trailing, 10)
                Toggle("Regular expression", isOn: $rename.regex)
                CommonSignsButton(rename: rename)
            }
        }
    }

    private var choices: some View {
        HStack {
            Picker("Duplicates", selection: $rename.skip) {
                Text("Add a number").tag(false)
                Text("Skip").tag(true)
            }
            .fixedSize()
            .help("What happens when two files would get the same name")
            choice("Capitals", RenameModel.capitalNames, $rename.capitals)
                .help("How the letters of the new names are written")
            choice("Extension", RenameModel.endingNames, $rename.endings)
                .help("Common form also turns .jpeg into .jpg, .tiff into .tif, .mpeg into .mpg and .aiff into .aif")
        }
    }

    @ViewBuilder private var onlyMarked: some View {
        if rename.state.marked > 0 {
            Toggle(rename.state.onlyMarked, isOn: $rename.onlyMarked).lineLimit(1).fixedSize()
        }
    }

    private func choice(_ title: String, _ names: [String], _ which: Binding<Int>) -> some View {
        Picker(title, selection: which) {
            ForEach(Array(names.enumerated()), id: \.offset) { Text($0.element).tag($0.offset) }
        }
        .fixedSize()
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

extension RenameSpot {
    /// A name with what was found in it marked: all of it in yellow, and each ( ) in its own colour.
    static func coloured(_ name: String, _ spots: [RenameSpot]) -> AttributedString {
        guard !spots.isEmpty else { return AttributedString(name) }
        let text = NSMutableAttributedString(string: name)
        for spot in spots where NSMaxRange(spot.range) <= text.length {
            let colour = spot.number == 0 ? NSColor.systemYellow.withAlphaComponent(0.28) : colour(group: spot.number).withAlphaComponent(0.38)
            text.addAttribute(.backgroundColor, value: colour, range: spot.range)
        }
        return (try? AttributedString(text, including: \.appKit)) ?? AttributedString(name)
    }
}

/// The signs that most people need, behind a "?" (the owner, 2026-12-29: "I'm also not really following how we use regex here"). A click puts one into Find.
private struct CommonSignsButton: View {
    let rename: RenameModel
    @State private var open = false

    var body: some View {
        Button { open = true } label: { Image(systemName: "questionmark.circle").foregroundStyle(.secondary) }
            .buttonStyle(.plain)
            .help("Common signs in regular expressions")
            .accessibilityLabel("Common signs in regular expressions")
            .popover(isPresented: $open, arrowEdge: .trailing) {
                CommonSigns { sign in
                    open = false
                    rename.regex = true
                    DispatchQueue.main.async { rename.insert(sign: sign) }
                }
            }
    }
}

struct CommonSigns: View {
    let choose: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Find looks for this in each name, and only that part is replaced. Click a sign to put it into Find.")
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: 12, verticalSpacing: 3) {
                ForEach(RenameModel.commonSigns, id: \.sign) { sign, meaning in
                    GridRow {
                        Button { choose(sign == "( )" ? "(.*)" : sign) } label: {
                            Text(sign).font(.system(.body, design: .monospaced)).frame(minWidth: 62, alignment: .leading)
                        }
                        .buttonStyle(.bordered)
                        .controlSize(.small)
                        Text(meaning).fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
        }
        .padding(14)
        .frame(width: 430)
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

/// Every file: the name it has, the one it gets, and one word if there's something special about it. A row that's chosen shows its file in the viewer.
struct RenameList: View {
    @Bindable var rename: RenameModel

    var body: some View {
        // The rows ask the core for what they show, whenever there's another plan.
        let version = rename.state.version
        Table(rename.order, selection: $rename.selected, sortOrder: Binding(get: { rename.sort }, set: { rename.sorted(by: $0) })) {
            TableColumn("Current name", sortUsing: RenameSort(by: .current)) { row in
                let r = rename.row(row)
                Text(RenameSpot.coloured(r.old.toString(), rename.spots(row, new: false)))
                    .lineLimit(1).truncationMode(.middle).help(r.old.toString()).id(version)
            }
            .width(min: 120, ideal: 190)
            TableColumn("New name", sortUsing: RenameSort(by: .new)) { row in RenameNewName(row: rename.row(row), spots: rename.spots(row, new: true)).id(version) }
                .width(min: 160, ideal: 330)
            TableColumn("Note", sortUsing: RenameSort(by: .note)) { row in RenameNote(row: rename.row(row), id: row.id, rename: rename).id(version) }
                .width(min: 90, ideal: 110)
        }
        .tableStyle(.inset(alternatesRowBackgrounds: false))
        .accessibilityLabel("Names")
        .contextMenu(forSelectionType: Int.self) { rows in
            if !rows.isEmpty {
                Button("Copy") { rename.copy(rows, onlyNew: false) }
                Button(rows.count == 1 ? "Copy New Name" : "Copy New Names") { rename.copy(rows, onlyNew: true) }
            }
        }
        .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(.separator))
        .clipShape(.rect(cornerRadius: 6))
    }
}

/// The new name with its folders.
struct RenameNewName: View {
    let folders, head, number, tail: String
    let changes: Bool
    let spots: [RenameSpot]

    init(row: RenameRowFfi, spots: [RenameSpot] = []) {
        self.spots = spots
        folders = row.folders.toString()
        head = row.head.toString()
        number = row.number.toString()
        tail = row.tail.toString()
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
        var whole = RenameSpot.coloured(head + number + tail, spots)
        let from = whole.characters.index(whole.startIndex, offsetBy: head.count)
        let to = whole.characters.index(from, offsetBy: number.count)
        whole[from..<to].foregroundColor = .blue
        whole[from..<to].inlinePresentationIntent = .stronglyEmphasized
        return AttributedString("\u{2068}") + whole + AttributedString("\u{2069}")
    }

    var body: some View {
        HStack(spacing: 0) {
            // Without enough room it's the folders that are shortened, and the name only when they're gone.
            if !folders.isEmpty { Text(above).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle) }
            Text(name).foregroundStyle(changes ? .primary : .secondary).lineLimit(1).truncationMode(.middle).layoutPriority(1)
        }
        .help(folders + head + number + tail)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(folders + head + number + tail)
        // It's a text: without this a screen reader got something of an unknown kind that said the name (task #427).
        .accessibilityAddTraits(.isStaticText)
    }
}

/// "Numbered" or "No title", and the whole sentence about it: on hovering, and on a click, for nobody found it by hovering alone (the owner, 2026-12-29).
struct RenameNote: View {
    let word, sentence: String
    let stays: Bool
    private let rename: RenameModel
    private let id: Int

    init(row: RenameRowFfi, id: Int, rename: RenameModel) {
        (word, sentence, stays) = (row.word.toString(), row.sentence.toString(), row.stays)
        (self.id, self.rename) = (id, rename)
    }

    /// As many lines as it takes. The width goes to the text itself, or it stays on one line and is cut off (found by Fabio, 2026-12-29).
    static func explanation(_ sentence: String) -> some View {
        // The list gives its cells a single line, and what opens over a cell inherits that.
        Text(sentence).lineLimit(nil).fixedSize(horizontal: false, vertical: true).frame(width: 240, alignment: .leading).padding(12)
    }

    var body: some View {
        if !word.isEmpty {
            Button { rename.explaining = id } label: {
                Label(word, systemImage: stays ? "exclamationmark.triangle.fill" : "info.circle.fill").lineLimit(1)
            }
            .buttonStyle(.plain)
            .foregroundStyle(stays ? .orange : .blue)
            .help(sentence)
            .popover(
                isPresented: Binding(get: { rename.explaining == id }, set: { if !$0, rename.explaining == id { rename.explaining = nil } }),
                arrowEdge: .bottom
            ) { Self.explanation(sentence) }
            .accessibilityHint(sentence)
        }
    }
}
