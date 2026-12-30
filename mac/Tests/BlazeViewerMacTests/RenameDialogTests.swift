import AppKit
import BlazeMacFfi
import ImageIO
import SwiftUI
import UniformTypeIdentifiers
import XCTest

@testable import BlazeViewerMac

/// Trying to break the Mac's sheet for renaming many files (task #369): what somebody can type, undo, paste and switch in the field
/// with capsules. Over a real core and made-up photos in a folder of their own. Nothing here touches the real pasteboard.
@MainActor
final class RenameDialogTests: XCTestCase {
    private var root = URL(fileURLWithPath: "/")
    private var core: AppCoreHandle!
    private var browse: BrowseModel!
    private var rename: RenameModel!
    private var dialogs: [String] = []

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appending(path: "rename-dialog-\(UUID().uuidString)/Trip").resolvingSymlinksInPath()
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        for (name, date) in [("IMG_1.jpg", "2026:06:14 09:12:05"), ("IMG_2.jpg", "2026:06:15 10:00:00"), ("IMG_3.jpg", "2026:07:02 11:02:33")] {
            try photo(name, date)
        }
        core = AppCoreHandle(800, 600, 2)
        browse = BrowseModel(core: core, on: true) { [weak self] in self?.pump() }
        rename = RenameModel(core: core) { [weak self] in self?.pump() }
    }

    override func tearDown() async throws {
        rename = nil
        browse = nil
        core = nil
        try? FileManager.default.removeItem(at: root.deletingLastPathComponent())
    }

    private func photo(_ name: String, _ date: String) throws {
        let context = try XCTUnwrap(
            CGContext(
                data: nil, width: 60, height: 40, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue))
        let to = root.appending(path: name) as CFURL
        let file = try XCTUnwrap(CGImageDestinationCreateWithURL(to, UTType.jpeg.identifier as CFString, 1, nil))
        let about: [CFString: Any] = [kCGImagePropertyExifDictionary: [kCGImagePropertyExifDateTimeOriginal: date]]
        CGImageDestinationAddImage(file, try XCTUnwrap(context.makeImage()), about as CFDictionary)
        XCTAssertTrue(CGImageDestinationFinalize(file))
    }

    private func pump() {
        core.tick()
        while let effect = core.next_effect() {
            switch effect {
            case .ShowDialog(let kind): dialogs.append(kind.toString())
            case .PanelsChanged:
                browse.refresh()
                rename.refresh()
            default: break
            }
        }
    }

    private func until(_ what: String, _ done: () -> Bool) {
        let end = Date.now + 10
        while !done() {
            guard Date.now < end else { return XCTFail("waiting for \(what)") }
            pump()
            RunLoop.main.run(until: .now + 0.005)
        }
    }

    /// The sheet is up for all three files.
    private func open() {
        core.browse_show(true)
        core.browse_to(root.path)
        browse.refresh()
        until("the list") { browse.state.rows == 3 && !browse.state.reading }
        browse.pickRows(browse.state.version, IndexSet(0..<3), keep: false)
        pump()
        browse.refresh()
        core.browse_rename_picked()
        until("the sheet") { dialogs.last == "rename_many" }
        rename.begin()
        settled()
        let before = rename.state.version
        rename.way = .metadata
        until("the plan from metadata") { rename.refresh(); return rename.state.version != before }
        settled()
    }

    /// Every file is read: the status no longer says that it's reading, and says something.
    private func settled() {
        until("the plan") {
            rename.refresh()
            let status = rename.state.status
            return !status.hasPrefix("Reading") && (rename.state.canGo || !rename.state.trouble.isEmpty || !status.isEmpty)
        }
    }

    /// The new names as the list shows them.
    private func newNames() -> [String] {
        (0..<rename.listed).map {
            let r = rename.row($0)
            return r.folders.toString() + r.head.toString() + r.number.toString() + r.tail.toString()
        }
    }

    private func editor(_ text: String, capsules: Bool = true) throws -> (PatternTextView, NSWindow) {
        let scroll = PatternScrollView(lines: 2)
        scroll.frame = NSRect(x: 0, y: 0, width: 600, height: scroll.height)
        let window = NSWindow(contentRect: scroll.frame, styleMask: [.titled], backing: .buffered, defer: true)
        window.contentView = scroll
        scroll.editor.model = rename
        scroll.editor.capsules = capsules
        scroll.editor.show(text)
        XCTAssertTrue(window.makeFirstResponder(scroll.editor))
        return (scroll.editor, window)
    }

    /// One key for each turn of the run loop, as it is in life: Undo's steps are made by that.
    private func type(_ text: String, in editor: PatternTextView, slowly: Bool = false) {
        for sign in text {
            editor.insertText(String(sign), replacementRange: NSRange(location: NSNotFound, length: 0))
            if slowly { RunLoop.main.run(until: .now + 0.01) }
        }
    }

    /// Another pattern, and its names are there.
    private func ask(_ pattern: String) {
        let before = rename.state.version
        let other = pattern != rename.pattern
        rename.typed(pattern: pattern)
        if other { until("another plan") { rename.refresh(); return rename.state.version != before } }
        settled()
    }

    /// As the run loop would between two keys: what the editor has put off is done.
    private func aMoment() { RunLoop.main.run(until: .now + 0.05) }

    // MARK: Undo

    /// Somebody types a field, which becomes a capsule with its second %, and then takes it all back with Undo, step by step. Every
    /// step leaves a pattern that makes sense, the last one leaves what was there before, and Redo brings all of it again.
    func testUndoTakesATypedCapsuleBack() throws {
        open()
        let (editor, window) = try editor("a ")
        let undo = try XCTUnwrap(editor.undoManager)
        type("%iso% b", in: editor, slowly: true)
        aMoment()
        XCTAssertEqual(editor.pattern, "a %iso% b")
        var seen = [editor.pattern]
        for _ in 0..<40 where undo.canUndo {
            undo.undo()
            aMoment()
            seen.append(editor.pattern)
            // What's shown and what it says are the same thing: shown again, it says the same.
            XCTAssertEqual(rename.joined(rename.pieces(editor.pattern)), editor.pattern, "after undoing to \(seen)")
        }
        XCTAssertFalse(undo.canUndo, "Undo comes to an end: \(seen)")
        XCTAssertEqual(editor.pattern, "a ", "all of it is taken back: \(seen)")
        for _ in 0..<40 where undo.canRedo { undo.redo() }
        aMoment()
        XCTAssertEqual(editor.pattern, "a %iso% b", "and Redo brings it again")
        _ = window
    }

    /// What a capsule's menu changes is one step for Undo.
    func testUndoTakesBackWhatACapsulesMenuDid() throws {
        open()
        let (editor, window) = try editor("%counter% %date%")
        let undo = try XCTUnwrap(editor.undoManager)
        func choose(_ title: String, _ n: Int) throws {
            let at = try XCTUnwrap(editor.textStorage?.attribute(.attachment, at: n, effectiveRange: nil) as? NSTextAttachment)
            let menu = try XCTUnwrap(at.attachmentCell as? CapsuleCell).menu(editor)
            let item = try XCTUnwrap(menu.items.first { $0.title == title })
            _ = item.target?.perform(item.action)
        }
        aMoment()
        try choose("001", 0)
        aMoment()
        XCTAssertEqual(editor.pattern, "$num(%counter%,3) %date%")
        try choose("Remove", 2)
        aMoment()
        XCTAssertEqual(editor.pattern, "$num(%counter%,3) ")
        undo.undo()
        aMoment()
        XCTAssertEqual(editor.pattern, "$num(%counter%,3) %date%", "the capsule is back")
        undo.undo()
        aMoment()
        XCTAssertEqual(editor.pattern, "%counter% %date%", "and its digits are as they were")
        undo.redo()
        undo.redo()
        aMoment()
        XCTAssertEqual(editor.pattern, "$num(%counter%,3) ")
        _ = window
    }

    /// The sheet's window keeps the steps for Undo of every field in it, and it lives on when somebody chooses another way of
    /// renaming, which takes the fields of the last way away. Their steps stayed behind, for a text that was gone. Typed in Find,
    /// chosen From Metadata, typed there, and Command-Z once more than there was to undo there: Blaze reached for that text and
    /// ended (the test Mac, 2026-12-29: `-[NSConcreteTextStorage _undoRedoTextOperation:]: message sent to deallocated
    /// instance`). A field's steps go with the field.
    func testAFieldTakesItsStepsForUndoWithIt() throws {
        open()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 600, height: 200), styleMask: [.titled], backing: .buffered, defer: true)
        let holder = NSView(frame: NSRect(x: 0, y: 0, width: 600, height: 200))
        window.contentView = holder
        let undo = try XCTUnwrap(window.undoManager)
        func field(capsules: Bool) -> PatternScrollView {
            let scroll = PatternScrollView(lines: 1)
            scroll.frame = NSRect(x: 0, y: 0, width: 600, height: scroll.height)
            scroll.editor.model = rename
            scroll.editor.capsules = capsules
            scroll.editor.show("")
            holder.addSubview(scroll)
            return scroll
        }
        // Find, in Replace Text.
        autoreleasepool {
            let find = field(capsules: false)
            XCTAssertTrue(window.makeFirstResponder(find.editor))
            XCTAssertTrue(find.editor.undoManager === undo, "the window's, which all fields of the sheet share")
            type("IMG", in: find.editor, slowly: true)
            XCTAssertTrue(undo.canUndo)
            // Somebody chooses From Metadata, and the field is taken away.
            window.makeFirstResponder(nil)
            find.removeFromSuperview()
        }
        aMoment()
        XCTAssertFalse(undo.canUndo, "nothing is left to undo in a field that's gone")
        // And in the next field, Undo ends with that field's own steps.
        let pattern = field(capsules: true)
        XCTAssertTrue(window.makeFirstResponder(pattern.editor))
        type("x", in: pattern.editor, slowly: true)
        undo.undo()
        aMoment()
        XCTAssertEqual(pattern.editor.pattern, "")
        XCTAssertFalse(undo.canUndo)
    }

    // MARK: Input methods, and other scripts

    /// Text that an input method is still composing isn't finished: Japanese before it's chosen, or an accent before its letter. The
    /// list of fields after a % doesn't come up over it, nothing becomes a capsule, and the composing goes on to its end.
    func testComposingIsLeftAlone() throws {
        open()
        let (editor, window) = try editor("%date% ")
        let nowhere = NSRange(location: NSNotFound, length: 0)
        // An accent by a dead key.
        editor.setMarkedText("´", selectedRange: NSRange(location: 1, length: 0), replacementRange: nowhere)
        aMoment()
        XCTAssertTrue(editor.hasMarkedText())
        editor.insertText("é", replacementRange: nowhere)
        XCTAssertFalse(editor.hasMarkedText())
        XCTAssertEqual(editor.pattern, "%date% é")
        // Japanese after a %, where the list of fields would come up for letters.
        type(" %", in: editor)
        editor.setMarkedText("にほ", selectedRange: NSRange(location: 2, length: 0), replacementRange: nowhere)
        aMoment()
        XCTAssertTrue(editor.hasMarkedText(), "it's still being composed after the list had its chance")
        XCTAssertEqual(editor.markedRange().length, 2)
        editor.setMarkedText("にほん", selectedRange: NSRange(location: 3, length: 0), replacementRange: nowhere)
        aMoment()
        XCTAssertTrue(editor.hasMarkedText())
        editor.insertText("日本", replacementRange: nowhere)
        aMoment()
        XCTAssertEqual(editor.pattern, "%date% é %日本")
        _ = window
    }

    /// Hebrew, Arabic and an emoji between capsules: the pattern has them where they were typed, and shown again it's the same.
    func testOtherScriptsBetweenCapsules() throws {
        open()
        let (editor, window) = try editor("")
        let typed = "%date% שלום %time% مرحبا 👩‍👩‍👧 %iso% é 🇨🇦%day%"
        type(typed, in: editor)
        aMoment()
        XCTAssertEqual(editor.pattern, typed)
        let fields = editor.pieces().compactMap { piece -> String? in if case .field(let id, _, _) = piece { id } else { nil } }
        XCTAssertEqual(fields, ["date", "time", "iso", "day"])
        // Selecting over all of it and copying gives the pattern. The test has a pasteboard of its own.
        let board = NSPasteboard.withUniqueName()
        board.declareTypes([.string], owner: nil)
        editor.selectAll(nil)
        XCTAssertTrue(editor.writeSelection(to: board, type: .string))
        XCTAssertEqual(board.string(forType: .string), typed)
        // Cut, and pasted back: the same again.
        editor.insertText("", replacementRange: editor.selectedRange())
        XCTAssertEqual(editor.pattern, "")
        XCTAssertTrue(editor.readSelection(from: board, type: .string))
        XCTAssertEqual(editor.pattern, typed)
        board.releaseGlobally()
        _ = window
    }

    // MARK: Fields and Pattern are one thing

    /// Whatever the text is, also one that's half typed: shown as fields and read back, it's the same text. Otherwise switching to
    /// Fields and typing one letter there would change other parts of the pattern, and names with them.
    func testAHalfTypedPatternIsTheSameInBothViews() throws {
        open()
        let texts = [
            "%da", "%", "%%", "a%b", "100%", "%date", "%date%%", "%date%%time", "[", "]", "[%date%", "%date%]", "[[%date%]]", "$", "$if2(",
            "$if2(%camera%,", "$upper(%city%", "$nothing(%city%)", "$num(%counter%,3", "$num(%counter%,)", "${", "${1", "$1", "/", "//", "a/",
            "/a", "\\", "%DATE%", "% date %", "%nothing%", "[%nothing%]", " ", "  %date%  ", "%date%\u{fffc}%time%", "\u{fffc}",
            "%date%%time%", "%date% - %time%.jpg", "[%date% - ][%time%]", "$if2(%date%,%name%)", "[%date%", "%counter%%counter%",
            "שלום %date%", "%date% 👩‍👩‍👧", "$replace(%name%,_, )", "$left(%name%,3)", "$lower($upper(%name%))", "$if(%city%,in %city%,)",
        ]
        var odd: [String] = []
        for text in texts {
            let (editor, window) = try editor(text)
            if editor.pattern != text { odd.append("\(text.debugDescription) -> \(editor.pattern.debugDescription)") }
            _ = window
        }
        XCTAssertEqual(odd, [], "as fields these say something else")
    }

    /// And the names are the same: a pattern gives the names it gave before it was shown as fields.
    func testFieldsAndPatternGiveTheSameNames() throws {
        open()
        for text in ["%date% %time%", "[%city% ]%name%", "$num(%counter%,3) %name%", "%year%/%month%/%name%", "$if2(%camera%,x) %name%"] {
            ask(text)
            let asText = newNames()
            let (editor, window) = try editor(text)
            ask("x")
            ask(editor.pattern)
            XCTAssertEqual(newNames(), asText, text)
            _ = window
        }
    }

    // MARK: Pasting

    /// What can be on a pasteboard: several lines, tabs, a field that isn't one, signs that can't be seen, and a very long text.
    /// It's one line afterwards, it says what it shows, and it's there at once.
    func testPastingOddThings() throws {
        open()
        let (editor, window) = try editor("")
        for text in ["a\r\nb\n\nc", "%date%\t%time%", "%nothing% %da", "\u{202e}gpj.%date%", "\u{fffc}\u{fffc}", "%%%%", "]][[", "$if2($if2($if2("] {
            editor.selectAll(nil)
            editor.put(text)
            XCTAssertFalse(editor.pattern.contains(where: \.isNewline), text.debugDescription)
            XCTAssertEqual(rename.joined(rename.pieces(editor.pattern)), editor.pattern, text.debugDescription)
        }
        let long = String(repeating: "%date% and %time% ", count: 2_000)
        editor.selectAll(nil)
        let began = Date.now
        editor.put(long)
        XCTAssertEqual(editor.pattern, long)
        XCTAssertLessThan(Date.now.timeIntervalSince(began), 2, "4,000 capsules")
        _ = window
    }

    // MARK: Return and Esc

    /// Return renames only when the button would. Esc ends the sheet and nothing else: Blaze doesn't quit and no file is touched.
    func testReturnAndEsc() throws {
        open()
        let (editor, window) = try editor("%nothing% [")
        rename.typed(pattern: editor.pattern)
        settled()
        XCTAssertFalse(rename.state.canGo)
        editor.insertNewline(nil)
        pump()
        XCTAssertTrue(rename.state.shown, "Return with a pattern that makes no sense does nothing")
        editor.cancelOperation(nil)
        pump()
        rename.refresh()
        XCTAssertFalse(rename.state.shown)
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: root.path).sorted(), ["IMG_1.jpg", "IMG_2.jpg", "IMG_3.jpg"])
        // And what was typed is still there for the next time.
        XCTAssertEqual(rename.pattern, "%nothing% [")
        _ = window
    }
}
