import AppKit
import BlazeMacFfi

/// A text as VoiceOver has it (task #173): the lines on the screen and those around them, so that it reads on past the edge. Made only when
/// somebody asks for it.
struct TextAloud {
    /// A line's row in the file and where in that it begins. It stays the same when the text scrolls.
    typealias Name = TextLine.Name

    let text: NSString
    let starts: [Int]
    let names: [Name]
    /// The lines on the screen.
    let shown: Range<Int>
    let selected: NSRange?

    init(_ ffi: TextAloudFfi) {
        text = ffi.text.toString() as NSString
        let lines = Array(ffi.lines)
        let firsts = stride(from: 0, to: lines.count - lines.count % 3, by: 3)
        starts = firsts.map { Int(lines[$0]) }
        names = firsts.map { Name(row: lines[$0 + 1], from: UInt32(lines[$0 + 2])) }
        let first = min(Int(ffi.first), starts.count)
        shown = first..<min(first + Int(ffi.shown), starts.count)
        let (from, to) = (Int(ffi.selected_from), Int(ffi.selected_to))
        selected = to > from ? NSRange(location: from, length: to - from) : nil
    }

    /// The line that this letter is in.
    func line(of letter: Int) -> Int {
        max((starts.firstIndex { $0 > letter } ?? starts.count) - 1, 0)
    }

    /// The letters of a line, with the line break after it.
    func range(of line: Int) -> NSRange {
        guard starts.indices.contains(line) else { return NSRange(location: text.length, length: 0) }
        let end = line + 1 < starts.count ? starts[line + 1] : text.length
        return NSRange(location: starts[line], length: end - starts[line])
    }

    var visible: NSRange {
        guard !shown.isEmpty else { return NSRange(location: 0, length: 0) }
        return NSUnionRange(range(of: shown.lowerBound), range(of: shown.upperBound - 1))
    }

    func clamped(_ range: NSRange) -> NSRange {
        NSIntersectionRange(range, NSRange(location: 0, length: text.length))
    }
}

/// What AppKit asks a text for.
extension TextFileView {
    override func accessibilityValue() -> Any? { aloud.text }
    override func accessibilityNumberOfCharacters() -> Int { aloud.text.length }
    override func accessibilityVisibleCharacterRange() -> NSRange { aloud.visible }
    override func accessibilityString(for range: NSRange) -> String? { aloud.text.substring(with: aloud.clamped(range)) }
    override func accessibilityAttributedString(for range: NSRange) -> NSAttributedString? {
        NSAttributedString(string: aloud.text.substring(with: aloud.clamped(range)))
    }
    override func accessibilityLine(for index: Int) -> Int { aloud.line(of: index) }
    override func accessibilityRange(forLine line: Int) -> NSRange { aloud.range(of: line) }
    override func accessibilityInsertionPointLineNumber() -> Int { aloud.line(of: reader) }
    override func accessibilitySelectedTextRange() -> NSRange { aloud.selected ?? NSRange(location: reader, length: 0) }
    override func accessibilitySelectedText() -> String? { aloud.selected.map(aloud.text.substring) ?? "" }

    /// VoiceOver goes somewhere, and the page goes along. Nothing is selected by that.
    override func setAccessibilitySelectedTextRange(_ range: NSRange) {
        let aloud = aloud
        guard !aloud.names.isEmpty else { return }
        let line = aloud.line(of: range.location)
        cursor = (aloud.names[line], range.location - aloud.starts[line])
        let (first, last) = (aloud.shown.lowerBound, aloud.shown.upperBound - 1)
        if line < first { scroll(lines: CGFloat(line - first)) } else if line > last { scroll(lines: CGFloat(line - last)) }
    }

    /// Where the words are on the display. Above or below the window for a line that isn't in it.
    override func accessibilityFrame(for range: NSRange) -> NSRect {
        let aloud = aloud
        guard let window, let cell = cellSize, !aloud.starts.isEmpty else { return .zero }
        let lines = (aloud.line(of: range.location), aloud.line(of: max(NSMaxRange(range) - 1, range.location)))
        var box = NSRect(
            x: 0, y: firstLine + CGFloat(lines.0 - aloud.shown.lowerBound) * cell.height, width: bounds.width,
            height: CGFloat(lines.1 - lines.0 + 1) * cell.height)
        if lines.0 == lines.1 {
            (box.origin.x, box.size.width) = (textLeft + CGFloat(range.location - aloud.starts[lines.0]) * cell.width, CGFloat(max(range.length, 1)) * cell.width)
        }
        return window.convertToScreen(convert(box, to: nil))
    }

    /// The letter where the reader is: where VoiceOver went last, as long as that's on the screen, and the first line there if not. So each
    /// Down and Page Down reads what has come up.
    private var reader: Int {
        let aloud = aloud
        if let cursor, let line = aloud.names.firstIndex(of: cursor.line), aloud.shown.contains(line) {
            return min(aloud.starts[line] + cursor.at, max(NSMaxRange(aloud.range(of: line)) - 1, aloud.starts[line]))
        }
        return aloud.starts.indices.contains(aloud.shown.lowerBound) ? aloud.starts[aloud.shown.lowerBound] : 0
    }
}
