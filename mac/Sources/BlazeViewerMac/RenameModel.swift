import AppKit
import BlazeMacFfi
import Observation

/// A field that a file name can have, as Add Field lists it, with what the first file has for it.
struct RenameField: Identifiable, Equatable {
    let group, id, label, example: String
}

/// A piece of a pattern (`blaze_pattern::Piece`).
enum PatternPiece: Equatable {
    case text(String)
    /// What only the text can say, such as `$upper(%city%)`.
    case raw(String)
    case field(id: String, digits: Int, missing: Missing)

    enum Missing: Int { case withText, stay, name, leaveOut }

    init?(line: Substring) {
        let parts = line.split(separator: "\t", maxSplits: 1, omittingEmptySubsequences: false)
        guard parts.count == 2 else { return nil }
        switch parts[0] {
        case "t": self = .text(String(parts[1]))
        case "r": self = .raw(String(parts[1]))
        default:
            let of = parts[1].split(separator: "\t", maxSplits: 2, omittingEmptySubsequences: false)
            guard of.count == 3, let digits = Int(of[0]), let missing = Int(of[1]).flatMap(Missing.init) else { return nil }
            self = .field(id: String(of[2]), digits: digits, missing: missing)
        }
    }

    var line: String {
        switch self {
        case .text(let text): "t\t\(text)"
        case .raw(let text): "r\t\(text)"
        case .field(let id, let digits, let missing): "f\t\(digits)\t\(missing.rawValue)\t\(id)"
        }
    }
}

/// How the list is sorted. The core does it, for what's in the rows is only made when they're drawn.
struct RenameSort: SortComparator, Hashable {
    enum By: UInt8 { case current = 1, new, note }
    let by: By
    var order = SortOrder.forward
    func compare(_ a: RenameModel.Row, _ b: RenameModel.Row) -> ComparisonResult { .orderedSame }
}

/// Renaming many files at once (task #369): what its window shows, and what somebody has typed. The core has the files, the plan and all the words.
@MainActor @Observable
final class RenameModel {
    enum Way: Int, CaseIterable, Identifiable {
        case replace, add, number, metadata
        var id: Int { rawValue }
        var title: String {
            switch self {
            case .replace: "Replace Text"
            case .add: "Add Text"
            case .number: "Number"
            case .metadata: "From Metadata"
            }
        }
    }

    struct State: Equatable {
        var shown = false
        var version: UInt64 = 0
        var title = "", place = ""
        var rows = 0, marked = 0
        var onlyMarked = "", trouble = "", status = "", button = ""
        var canGo = false
    }

    /// A row is known by its number among the files, wherever a heading has put it.
    struct Row: Identifiable, Equatable { let id: Int }

    private(set) var state = State()
    /// The rows as the list has them, sorted, and only those with a mark if somebody wants that.
    private(set) var order: [Row] = []
    private(set) var sort: [RenameSort] = []
    /// One that's chosen shows its file in the viewer.
    var selected: Set<Int> = [] {
        didSet {
            guard selected != oldValue, state.shown, selected.count == 1, let row = selected.first else { return }
            core.rename_show(UInt(row))
            pump()
        }
    }
    private(set) var presets: [(name: String, pattern: String)] = []

    // It's still there when somebody opens the window again. Blaze never writes it down.
    var way = Way.replace { didSet { ask() } }
    var find = "" { didSet { if find != oldValue { ask() } } }
    var with = "" { didSet { if with != oldValue { ask() } } }
    var regex = false { didSet { ask() } }
    var added = "" { didSet { if added != oldValue { ask() } } }
    var addAfter = true { didSet { ask() } }
    var name = "" { didSet { if name != oldValue { ask() } } }
    var start = 1 { didSet { ask() } }
    var digits = 2 { didSet { ask() } }
    var pattern = "" { didSet { if pattern != oldValue { ask() } } }
    var skip = false { didSet { ask() } }
    /// The pattern as text, and not as capsules.
    var asText = false
    var onlyMarked = false { didSet { if onlyMarked != oldValue { arrange() } } }

    /// Somebody is in the middle of typing a field, so there's nothing wrong yet with one that has no end.
    var isInAField = false

    /// Where Add Field puts a field: the editor somebody was in last.
    @ObservationIgnored weak var editor: PatternTextView?

    @ObservationIgnored private let core: AppCoreHandle
    @ObservationIgnored private let pump: () -> Void

    init(core: AppCoreHandle, pump: @escaping () -> Void) {
        self.core = core
        self.pump = pump
    }

    /// The window comes up, or it's there and gets other files.
    func begin() {
        onlyMarked = false
        isInAField = false
        selected = []
        sort = []
        refresh()
        arrange()
        presets = lines(core.rename_presets().toString()).map { ($0[0], $0.count > 1 ? $0[1] : "") }
        if !presets.contains(where: { $0.pattern == pattern }), pattern.isEmpty || !typedPattern {
            pattern = presets.first?.pattern ?? ""
        }
        ask()
    }

    /// Whether the pattern is somebody's own, and not one of those to begin with.
    @ObservationIgnored private var typedPattern = false

    func choose(preset: String) {
        typedPattern = false
        pattern = preset
    }

    func typed(pattern new: String) {
        guard new != pattern else { return }
        typedPattern = true
        pattern = new
    }

    /// Something has changed, perhaps here.
    func refresh() {
        guard state.shown || core.rename_view().shown else { return }
        let v = core.rename_view()
        let new = State(
            shown: v.shown, version: v.version, title: v.title.toString(), place: v.place.toString(), rows: Int(v.rows),
            marked: Int(v.marked), onlyMarked: v.only_marked.toString(), trouble: v.trouble.toString(), status: v.status.toString(),
            button: v.button.toString(), canGo: v.can_go)
        if new != state {
            let other = new.version != state.version
            // Files have gone, and the numbers are others' now.
            if new.rows != state.rows { selected = [] }
            state = new
            if other { arrange() }
        }
        if new.marked == 0, onlyMarked, new.trouble.isEmpty, new.canGo { onlyMarked = false }
    }

    private func ask() {
        guard state.shown else { return }
        switch way {
        case .replace: core.rename_replace(find, with, regex, skip)
        case .add: core.rename_add(added, addAfter, skip)
        case .number: core.rename_number(name, UInt64(max(0, start)), UInt(digits), skip)
        case .metadata: core.rename_pattern(pattern, skip)
        }
        pump()
        refresh()
    }

    private func arrange() {
        let by = sort.first
        let new = core.rename_order(onlyMarked, by?.by.rawValue ?? 0, by?.order == .reverse).map { Row(id: Int($0)) }
        if new != order { order = new }
    }

    /// Somebody has clicked a heading. The third click on the same one leads back to the order the files are numbered in. No name is another because of it.
    func sorted(by new: [RenameSort]) {
        let back = sort.first?.order == .reverse && new.first?.order == .forward && new.first?.by == sort.first?.by
        sort = back ? [] : Array(new.prefix(1))
        arrange()
    }

    /// How many rows the list has.
    var listed: Int { order.count }

    /// The `n`th row of the list.
    func row(_ n: Int) -> RenameRowFfi { row(order[n]) }
    func row(_ row: Row) -> RenameRowFfi { core.rename_row(UInt(row.id), false) }

    /// A line for each of these rows, as they're listed: the name now and the new one, with a tab between, as a spreadsheet takes it.
    func copy(_ rows: Set<Int>, onlyNew: Bool, to board: NSPasteboard = .general) {
        let these = RustVec<UInt>()
        order.filter { rows.contains($0.id) }.forEach { these.push(value: UInt($0.id)) }
        board.clearContents()
        board.setString(core.rename_copy(these, onlyNew).toString(), forType: .string)
    }

    private func lines(_ text: String) -> [[String]] {
        text.split(separator: "\n").map { $0.split(separator: "\t", omittingEmptySubsequences: false).map(String.init) }
    }

    func fields(_ text: String) -> [RenameField] {
        lines(core.rename_fields(text).toString()).compactMap {
            $0.count == 4 ? RenameField(group: $0[0], id: $0[1], label: $0[2], example: $0[3]) : nil
        }
    }

    func pieces(_ text: String) -> [PatternPiece] {
        core.rename_pieces(text).toString().split(separator: "\n", omittingEmptySubsequences: false).compactMap(PatternPiece.init(line:))
    }

    func joined(_ pieces: [PatternPiece]) -> String {
        core.rename_join(pieces.map(\.line).joined(separator: "\n")).toString()
    }

    /// Put a field where somebody was typing last.
    func insert(_ id: String) {
        if let editor, editor.window != nil {
            editor.insert(field: id)
        } else {
            switch way {
            case .replace: with += "%\(id)%"
            case .metadata: typed(pattern: pattern + (asText ? "%\(id)%" : "[%\(id)%]"))
            case .add, .number: break
            }
        }
    }

    /// Return, or the button. Not while the key repeats: Shift-Return opens the window, and whoever holds it a moment too long would rename without
    /// having seen the list.
    func go() {
        let event = NSApplication.shared.currentEvent
        let held = event?.type == .keyDown && event?.isARepeat == true
        guard state.canGo, !held else { return }
        core.rename_go()
        end()
    }

    /// The row whose note is explained in a popover.
    var explaining: Int?

    /// Esc: first the popover goes, and only then the window.
    func escape() {
        if explaining == nil { cancel() }
        explaining = nil
    }

    func cancel() {
        explaining = nil
        core.rename_cancel()
        end()
    }

    private func end() {
        editor = nil
        pump()
        refresh()
    }
}
