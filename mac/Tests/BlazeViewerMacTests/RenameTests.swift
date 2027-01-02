import AppKit
import BlazeMacFfi
import ImageIO
import SwiftUI
import UniformTypeIdentifiers
import XCTest

@testable import BlazeViewerMac

/// Renaming many files at once (task #369): the sheet over a real core and made-up photos in a folder of their own.
@MainActor
final class RenameTests: XCTestCase {
    private var root = URL(fileURLWithPath: "/")
    private var core: AppCoreHandle!
    private var browse: BrowseModel!
    private var rename: RenameModel!

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appending(path: "rename-\(UUID().uuidString)/Camera Dump").resolvingSymlinksInPath()
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        try photo("IMG_4021.jpg", "2026:06:14 09:12:05", (64.1466, -21.9426))
        try photo("IMG_4022.jpg", "2026:06:14 09:12:05", (64.1466, -21.9426))
        try photo("IMG_4040.jpg", "2026:06:14 18:40:11", (64.1466, -21.9426))
        try photo("IMG_4102.jpg", "2026:07:02 11:02:33", (38.7223, -9.1393))
        try photo("scan003.jpg", nil, nil)
        try photo("שיר ישן.jpg", "2026:07:05 20:01:00", nil)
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

    private func photo(_ name: String, _ date: String?, _ place: (Double, Double)?) throws {
        let context = try XCTUnwrap(
            CGContext(
                data: nil, width: 60, height: 40, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue))
        let to = root.appending(path: name) as CFURL
        let file = try XCTUnwrap(CGImageDestinationCreateWithURL(to, UTType.jpeg.identifier as CFString, 1, nil))
        var about: [CFString: Any] = [:]
        if let date {
            about[kCGImagePropertyExifDictionary] = [kCGImagePropertyExifDateTimeOriginal: date]
            about[kCGImagePropertyTIFFDictionary] = [kCGImagePropertyTIFFModel: "Made-up Phone"]
        }
        if let (lat, lon) = place {
            about[kCGImagePropertyGPSDictionary] = [
                kCGImagePropertyGPSLatitude: abs(lat), kCGImagePropertyGPSLatitudeRef: lat < 0 ? "S" : "N",
                kCGImagePropertyGPSLongitude: abs(lon), kCGImagePropertyGPSLongitudeRef: lon < 0 ? "W" : "E",
            ]
        }
        CGImageDestinationAddImage(file, try XCTUnwrap(context.makeImage()), about as CFDictionary)
        XCTAssertTrue(CGImageDestinationFinalize(file))
    }

    /// The kinds of dialog that the core has asked for.
    private var dialogs: [String] = []
    private var closed = 0

    private func pump() {
        guard let core else { return }
        core.tick()
        while let effect = core.next_effect() {
            switch effect {
            case .ShowDialog(let kind): dialogs.append(kind.toString())
            case .CloseDialog: closed += 1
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

    /// Browse is in the folder, with all of its files selected.
    private func open() {
        core.browse_show(true)
        core.browse_to(root.path)
        browse.refresh()
        until("the list") { browse.state.rows == 6 && !browse.state.reading }
        browse.pickRows(browse.state.version, IndexSet(0..<6), keep: false)
        pump()
        browse.refresh()
        XCTAssertEqual(browse.state.selected, 6)
        core.browse_rename_picked()
        until("the sheet") { dialogs.last == "rename_many" }
        rename.begin()
        settled()
    }

    private func settled() {
        until("the plan") { rename.refresh(); return rename.state.canGo || !rename.state.trouble.isEmpty || rename.state.status.hasPrefix("No file") }
    }

    private func names() throws -> [String] {
        // A name that's only there for a moment, while the files change theirs, can go away in the middle of the listing, which is an error then.
        for _ in 0..<50 {
            if let all = try? FileManager.default.subpathsOfDirectory(atPath: root.path) { return all.filter { !$0.hasPrefix(".") }.sorted() }
            usleep(2000)
        }
        return try FileManager.default.subpathsOfDirectory(atPath: root.path)
    }

    func testPhotosAreNamedByDateAndPlace() throws {
        open()
        XCTAssertEqual(rename.state.title, "Rename 6 Files")
        XCTAssertEqual(rename.state.place, "in “Camera Dump”")
        XCTAssertEqual(rename.presets.map(\.name).first, "Year / Month / Date Time")
        rename.way = .metadata
        rename.typed(pattern: "%country%/%date%")
        until("the photos") { rename.refresh(); return rename.state.canGo && rename.state.button == "Rename 4 Files" }
        XCTAssertEqual(rename.state.status, "4 files get new names, in 2 new folders. 2 stay as they are.")
        XCTAssertEqual(rename.state.onlyMarked, "Show only the 4 marked")
        rename.onlyMarked = true
        XCTAssertEqual(rename.listed, 4)
        XCTAssertEqual(rename.row(0).word.toString(), "Numbered")
        XCTAssertEqual(rename.row(0).number.toString(), " 2")
        XCTAssertEqual(rename.row(2).word.toString(), "No country")
        rename.go()
        XCTAssertFalse(rename.state.shown)
        XCTAssertEqual(closed, 0, "the window goes by itself, and no other dialog with it")
        until("the files") { (try? names().contains("Portugal/2026-07-02.jpg")) == true && core.menu_state().undo_label.toString() == "Undo Rename 4 Files" }
        XCTAssertEqual(
            try names(),
            [
                "Iceland", "Iceland/2026-06-14 2.jpg", "Iceland/2026-06-14 3.jpg", "Iceland/2026-06-14.jpg", "Portugal", "Portugal/2026-07-02.jpg",
                "scan003.jpg", "שיר ישן.jpg",
            ])
        core.menu_action("undo")
        until("the old names") { (try? names().count) == 6 }
        XCTAssertEqual(try names().first, "IMG_4021.jpg")
    }

    func testTheOtherWays() {
        open()
        rename.find = "IMG_*"
        rename.with = "Iceland *"
        until("the new text") { rename.refresh(); return rename.row(0).head.toString() == "Iceland 4021.jpg" }
        rename.regex = true
        rename.with = "x"
        until("the expression") { rename.refresh(); return rename.row(0).head.toString() == "x4021.jpg" }
        rename.find = "("
        until("the trouble") { rename.refresh(); return !rename.state.trouble.isEmpty }
        XCTAssertFalse(rename.state.canGo)
        XCTAssertEqual(rename.row(0).head.toString(), "x4021.jpg", "the list stays as it was")
        rename.way = .add
        rename.added = " (old)"
        until("the added text") { rename.refresh(); return rename.row(0).head.toString() == "IMG_4021 (old).jpg" }
        rename.way = .number
        rename.name = "Trip "
        rename.start = 9
        until("the numbers") { rename.refresh(); return rename.row(1).head.toString() == "Trip 10.jpg" }
        rename.cancel()
        XCTAssertFalse(rename.state.shown)
        XCTAssertEqual(try names().count, 6)
    }

    /// #381: what an expression finds has the same colour in Find, in Replace with and in both names.
    func testWhatIsFoundIsColoured() throws {
        open()
        rename.way = .replace
        rename.regex = true
        rename.find = #"(IMG)_(\d+)"#
        rename.with = #"$2-\1"#
        until("the expression") { rename.refresh(); return rename.row(0).head.toString() == "4021-IMG.jpg" }
        let first = rename.order[0]
        let at = { (spots: [RenameSpot]) in spots.map { [$0.range.location, $0.range.length, $0.number] } }
        XCTAssertEqual(at(rename.spots(first, new: false)), [[0, 8, 0], [0, 3, 1], [4, 4, 2]])
        XCTAssertEqual(at(rename.spots(first, new: true)), [[0, 8, 0], [0, 4, 2], [5, 3, 1]])
        XCTAssertEqual(rename.spots(rename.order[4], new: false), [], "scan003 has nothing of it")
        XCTAssertEqual(at(rename.signs(rename.find, in: .find)), [[0, 1, 21], [4, 1, 21], [6, 1, 22], [7, 2, 3], [9, 1, 5], [10, 1, 22]])
        XCTAssertEqual(at(rename.signs(rename.with, in: .with)), [[0, 2, 22], [3, 2, 21]])
        XCTAssertEqual(at(rename.signs("$3", in: .with)), [[0, 2, 8]], "there's no third one")
        // Letters outside of the first plane count twice for the Mac.
        XCTAssertEqual(at(rename.signs("😀.", in: .find)), [[2, 1, 4]])
        let shown = RenameNewName(row: rename.row(first), spots: rename.spots(first, new: true))
        XCTAssertEqual(String(shown.name.characters), "\u{2068}4021-IMG.jpg\u{2069}")
        XCTAssertGreaterThan(Set(shown.name.runs.map { $0.appKit.backgroundColor }).count, 2)
        // One too many: the message says what to do.
        rename.with = #"\3"#
        until("the trouble") { rename.refresh(); return !rename.state.trouble.isEmpty }
        XCTAssertEqual(rename.state.trouble, #"Find has only 2 pairs of ( ), so there's no \3. For a folder, write a / before the 3."#)
        rename.regex = false
        until("a folder") { rename.refresh(); return rename.state.trouble.isEmpty }
    }

    /// #382 and capitals: by themselves, without anything in the fields, and with Undo.
    func testEndingsAndCapitals() throws {
        XCTAssertEqual(RenameModel.capitalNames, ["Keep", "lowercase", "UPPERCASE", "Every Word", "First word"])
        XCTAssertEqual(RenameModel.endingNames, ["Keep", "lowercase", "Common form"])
        try FileManager.default.moveItem(at: root.appending(path: "scan003.jpg"), to: root.appending(path: "scan003.JPEG"))
        open()
        rename.way = .replace
        XCTAssertFalse(rename.state.canGo, "nothing is typed or chosen")
        rename.endings = 2
        until("the ending") { rename.refresh(); return rename.state.canGo }
        XCTAssertEqual(rename.state.button, "Rename 1 File")
        rename.capitals = 1
        until("small letters") { rename.refresh(); return rename.row(0).head.toString() == "img_4021.jpg" }
        rename.capitals = 0
        until("only the ending") { rename.refresh(); return rename.state.canGo && rename.state.button == "Rename 1 File" }
        rename.go()
        until("the file") { (try? names().contains("scan003.jpg")) == true && core.menu_state().undo_label.toString().hasPrefix("Undo Rename") }
        XCTAssertEqual(core.menu_state().undo_label.toString(), "Undo Rename 1 File")
        core.menu_action("undo")
        until("the old name") { (try? names().contains("scan003.JPEG")) == true }
    }

    /// The key that opened the sheet is still held.
    func testAKeyThatRepeatsRenamesNothing() throws {
        open()
        rename.find = "IMG_*"
        rename.with = "x *"
        until("the new text") { rename.refresh(); return rename.row(0).head.toString() == "x 4021.jpg" }
        let app = NSApplication.shared
        func pressReturn(again: Bool) throws {
            let key = try XCTUnwrap(
                NSEvent.keyEvent(
                    with: .keyDown, location: .zero, modifierFlags: .shift, timestamp: 0, windowNumber: 0, context: nil,
                    characters: "\r", charactersIgnoringModifiers: "\r", isARepeat: again, keyCode: 36))
            app.postEvent(key, atStart: true)
            XCTAssertEqual(app.nextEvent(matching: .keyDown, until: .now + 1, inMode: .default, dequeue: true)?.isARepeat, again)
            rename.go()
        }
        try pressReturn(again: true)
        XCTAssertTrue(rename.state.shown)
        XCTAssertEqual(try names().first, "IMG_4021.jpg")
        try pressReturn(again: false)
        XCTAssertFalse(rename.state.shown)
        until("the files") { (try? names().contains("x 4021.jpg")) == true }
    }

    /// Over the middle of the viewer, and all of it on the screen, wherever that is.
    func testTheWindowComesUpOnTheScreen() {
        let screen = NSRect(x: 0, y: 70, width: 1440, height: 1000)
        func at(_ viewer: NSRect?, _ size: CGSize = CGSize(width: 800, height: 600)) -> NSRect { RenamePanel.frame(size, over: viewer, on: screen) }
        XCTAssertEqual(at(NSRect(x: 100, y: 200, width: 1200, height: 800)), NSRect(x: 300, y: 300, width: 800, height: 600))
        XCTAssertEqual(at(NSRect(x: 0, y: 70, width: 500, height: 300)).origin, CGPoint(x: 0, y: 70), "a small viewer in the corner")
        XCTAssertEqual(at(NSRect(x: 1200, y: 900, width: 500, height: 300)).origin, CGPoint(x: 640, y: 470))
        XCTAssertEqual(at(nil, CGSize(width: 2000, height: 2000)), screen)
    }

    /// It's a window that holds nothing up, with its files in the title, and it goes when there's nothing to rename any more.
    func testItIsAWindowThatHoldsNothingUp() throws {
        open()
        let panel = RenamePanel(rename: rename, over: nil, remembers: false)
        until("the title") { panel.title == "Rename 6 Files" && panel.subtitle == "in “Camera Dump”" }
        XCTAssertFalse(panel.isModalPanel || panel.hidesOnDeactivate)
        // Above the viewer while Blaze is in front, and never above another app or a question of the viewer's.
        XCTAssertEqual(RenamePanel.level(active: true, asking: false), .floating)
        XCTAssertEqual(RenamePanel.level(active: false, asking: false), .normal)
        XCTAssertEqual(RenamePanel.level(active: true, asking: true), .normal)
        panel.takePlace(active: false)
        XCTAssertEqual(panel.level, .normal)
        // Command-Delete with a row chosen isn't about the photo on screen, and a click in the menu is.
        XCTAssertTrue(panel.takes("delete", byKey: true) && panel.takes("save_rotation", byKey: true))
        XCTAssertFalse(panel.takes("delete", byKey: false) || panel.takes("undo", byKey: true) || panel.takes("quit", byKey: true))
        XCTAssertFalse(panel.takes("copy", byKey: false), "without a row it's the photo's")
        XCTAssertTrue(panel.takes("select_all", byKey: true))
        XCTAssertEqual(rename.selected.count, 6)
        // Browse and the viewer go on under it.
        core.browse_to(root.deletingLastPathComponent().path)
        pump()
        rename.refresh()
        XCTAssertTrue(rename.state.shown)
        XCTAssertFalse(panel.windowShouldClose(panel))
        XCTAssertFalse(rename.state.shown, "closing it is Cancel")
        XCTAssertEqual(closed, 0, "and no other dialog is closed")
        panel.close()
    }

    /// Somebody can type as soon as it's open, in the first field of whichever way it is, and the columns fit beside a scroll bar that's always there, as on
    /// a Mac with a mouse (both found by Fabio).
    func testTheFirstFieldHasTheKeysAndTheColumnsFit() throws {
        open()
        let panel = RenamePanel(rename: rename, over: nil, remembers: false)
        defer { panel.close() }
        func laidOut() {
            for _ in 0..<12 {
                pump()
                panel.contentView?.layoutSubtreeIfNeeded()
                RunLoop.main.run(until: .now + 0.02)
            }
        }
        func views(_ view: NSView) -> [NSView] { [view] + view.subviews.flatMap(views) }
        for way in RenameModel.Way.allCases {
            rename.way = way
            laidOut()
            panel.makeFirstResponder(nil)
            panel.enterFirstField()
            let text = try XCTUnwrap(panel.firstResponder as? NSTextView, "\(way)")
            XCTAssertTrue(text.isEditable, "\(way)")
            if way == .replace {
                let all = views(try XCTUnwrap(panel.contentView)).compactMap { $0 as? PatternTextView }
                XCTAssertEqual(all.count, 2)
                XCTAssertTrue(text === all.min { $0.convert($0.bounds, to: nil).minX < $1.convert($1.bounds, to: nil).minX }, "Find, not Replace with")
            }
        }
        // A click on another way takes the field away that had the keys, and the first one of the new way has them.
        for way in RenameModel.Way.allCases {
            rename.way = way
            laidOut()
            let text = try XCTUnwrap(panel.firstResponder as? NSTextView, "\(way)")
            XCTAssertTrue(text.isEditable && text.window === panel, "\(way)")
        }
        for size in [RenameView.size, RenameView.least] {
            panel.setContentSize(size)
            let table = try XCTUnwrap(views(try XCTUnwrap(panel.contentView)).compactMap { $0 as? NSTableView }.first)
            let scroll = try XCTUnwrap(table.enclosingScrollView)
            scroll.scrollerStyle = .legacy
            laidOut()
            XCTAssertLessThanOrEqual(table.frame.width, scroll.contentSize.width + 1, "\(size)")
        }
    }

    /// Text sits in the middle of its field, however tall that is, and Find and Replace with are alike (the owner, 2026-12-29: "a little too high").
    func testTheTextIsInTheMiddleOfItsField() throws {
        for height in [20.0, 24, 28] as [CGFloat] {
            let scroll = PatternScrollView(lines: 1)
            scroll.frame = NSRect(x: 0, y: 0, width: 300, height: height)
            scroll.editor.show("folder/x")
            scroll.tile()
            let (layout, box) = (try XCTUnwrap(scroll.editor.layoutManager), try XCTUnwrap(scroll.editor.textContainer))
            layout.ensureLayout(for: box)
            let middle = layout.usedRect(for: box).midY + scroll.editor.textContainerOrigin.y
            XCTAssertEqual(middle, height / 2, accuracy: 0.6, "\(height)")
        }
    }

    /// A click on a heading sorts the list, the third one takes that back, and no name is another because of it.
    func testTheHeadingsSortAndRowsAreCopied() throws {
        open()
        rename.way = .number
        rename.name = "Trip "
        until("the numbers") { rename.refresh(); return rename.row(0).head.toString() == "Trip 01.jpg" }
        func now() -> [String] { (0..<rename.listed).map { rename.row($0).old.toString() } }
        let listed = now()
        let byName = RenameSort(by: .current)
        rename.sorted(by: [byName])
        XCTAssertEqual(now(), listed.sorted { $0.localizedStandardCompare($1) == .orderedAscending })
        rename.sorted(by: [RenameSort(by: .new, order: .reverse)])
        XCTAssertEqual(now(), listed.reversed())
        XCTAssertEqual(rename.row(0).head.toString(), "Trip 06.jpg", "the last one keeps its number")
        rename.sorted(by: [RenameSort(by: .new)])
        XCTAssertEqual(now(), listed)
        XCTAssertTrue(rename.sort.isEmpty)
        let board = NSPasteboard(name: .init("blaze-rename-test"))
        defer { board.releaseGlobally() }
        rename.copy([1, 0], onlyNew: false, to: board)
        XCTAssertEqual(board.string(forType: .string), "\(listed[0])\tTrip 01.jpg\n\(listed[1])\tTrip 02.jpg")
        rename.copy([1], onlyNew: true, to: board)
        XCTAssertEqual(board.string(forType: .string), "Trip 02.jpg")
    }

    /// The (i) of a note says its whole sentence, and Esc closes that before it closes the window (both found by Fabio, 2026-12-29).
    func testANoteSaysAllOfItsSentence() {
        // As it is in the list, whose cells have a single line.
        func height(_ words: String) -> CGFloat { NSHostingView(rootView: RenameNote.explanation(words).lineLimit(1)).fittingSize.height }
        let long = "Another file would get the same name, so this one gets a number at its end. Nothing is ever replaced."
        XCTAssertGreaterThan(height(long), height("Short.") + 25, "three lines")
        rename.explaining = 2
        rename.escape()
        XCTAssertNil(rename.explaining)
    }

    /// Whoever gives the small dialog's field the keys, and however often: the ending isn't selected, so typing never replaces it. Once somebody has typed,
    /// what they select is theirs.
    func testTheEndingIsNeverSelected() throws {
        let host = NSHostingView(rootView: FileNameField(name: .constant("IMG_401.jpg")) {})
        host.frame = NSRect(x: 0, y: 0, width: 300, height: 30)
        let window = NSWindow(contentRect: host.frame, styleMask: [.titled], backing: .buffered, defer: true)
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        func find(_ view: NSView) -> FileNameField.Field? {
            view as? FileNameField.Field ?? view.subviews.lazy.compactMap(find).first
        }
        let field = try XCTUnwrap(find(host))
        func selected() -> NSRange? { field.currentEditor()?.selectedRange }
        for step in ["at first", "SwiftUI's turn", "again"] {
            window.makeFirstResponder(field)
            field.selectText(nil)
            XCTAssertEqual(selected(), NSRange(location: 0, length: 7), step)
            RunLoop.main.run(until: .now + 0.03)
            XCTAssertEqual(selected(), NSRange(location: 0, length: 7), "\(step), a moment later")
        }
        let editor = try XCTUnwrap(field.currentEditor() as? NSTextView)
        editor.insertText("x", replacementRange: NSRange(location: NSNotFound, length: 0))
        XCTAssertEqual(field.stringValue, "x.jpg")
        editor.selectAll(nil)
        RunLoop.main.run(until: .now + 0.03)
        XCTAssertEqual(selected()?.length, 5)
    }

    /// File > Rename: the photo, or what's selected in Browse while that has the keys. Checked files have an item of their own, and change neither (task #414).
    func testTheFileMenuSaysWhatRenameIsAbout() {
        func says(_ id: String) -> String {
            let command = MenuBar.FileCommand.all(core.file_commands().toString()).first { $0.id == id }
            return command.map { $0.title + ($0.enabled ? "" : " (gray)") } ?? "no such item"
        }
        XCTAssertEqual(says("rename"), "Rename… (gray)")
        XCTAssertEqual(says("rename_checked"), "Rename Checked Files… (gray)")
        core.browse_show(true)
        core.browse_to(root.path)
        browse.refresh()
        until("the list") { browse.state.rows == 6 && !browse.state.reading }
        core.browse_take_keys(true)
        for row in 0..<4 { _ = core.browse_check(browse.state.version, UInt(row), false) }
        for selected in [6, 1, 0] {
            core.browse_pick_none()
            if selected > 0 { browse.pickRows(browse.state.version, IndexSet(0..<selected), keep: false) }
            pump()
            browse.refresh()
            XCTAssertEqual(says("rename"), ["Rename (gray)", "Rename", "Rename 6 Files…"][min(selected, 2)])
            XCTAssertEqual(says("advanced_rename"), ["Advanced Rename… (gray)", "Advanced Rename…", " (gray)"][min(selected, 2)])
            XCTAssertEqual(says("delete"), selected > 0 ? "Move to Trash" : "Move to Trash (gray)")
            XCTAssertEqual(says("rename_checked"), "Rename 4 Checked Files…")
            XCTAssertEqual(says("delete_selected"), "Move 4 Checked Files to Trash…")
            XCTAssertEqual(says("deselect_all"), selected > 0 ? "Deselect All" : "Deselect All (gray)")
            // The first four are checked, and the other two aren't.
            XCTAssertEqual(says("toggle_selected"), ["Check (gray)", "Uncheck", "Check 6 Files"][min(selected, 2)])
        }
        core.browse_take_keys(false)
        XCTAssertEqual(says("rename"), "Rename… (gray)", "the viewer has no photo")
        XCTAssertEqual(says("deselect_all"), "Uncheck All 4 Files", "none of them is in the viewer")
        XCTAssertEqual(says("rename_checked"), "Rename 4 Checked Files…")
    }

    /// One piece of text, so that the Mac puts a right-to-left name in order with its number in it.
    func testANameWithANumberIsOneText() throws {
        try photo("שיר.jpg", "2026:08:01 10:00:00", nil)
        try photo("שיר-1.jpg", "2026:08:01 10:00:00", nil)
        browse.refresh()
        core.browse_show(true)
        core.browse_to(root.path)
        until("the list") { browse.refresh(); return browse.state.rows == 8 && !browse.state.reading }
        browse.pickRows(browse.state.version, IndexSet(0..<8), keep: false)
        core.browse_rename_picked()
        until("the sheet") { dialogs.last == "rename_many" }
        rename.begin()
        rename.way = .replace
        rename.find = "-1"
        rename.with = ""
        until("a number") { rename.refresh(); return (0..<8).contains { !rename.row($0).number.toString().isEmpty } }
        let numbered = try XCTUnwrap((0..<8).map { RenameNewName(row: rename.row($0)) }.first { !$0.number.isEmpty })
        XCTAssertEqual(String(numbered.name.characters), "\u{2068}שיר 2.jpg\u{2069}")
        XCTAssertEqual(numbered.name.runs.filter { $0.foregroundColor == .blue }.count, 1)
        if let to = ProcessInfo.processInfo.environment["BLAZE_BROWSE_SHOTS"] {
            try shoot(RenameView(rename: rename), "rename-hebrew-light", false, to)
        }
    }

    // MARK: The editor

    private func editor(_ text: String) throws -> (PatternTextView, NSWindow) {
        rename.way = .metadata
        let scroll = PatternScrollView(lines: 2)
        scroll.frame = NSRect(x: 0, y: 0, width: 600, height: scroll.height)
        let window = NSWindow(contentRect: scroll.frame, styleMask: [.titled], backing: .buffered, defer: true)
        window.contentView = scroll
        scroll.editor.model = rename
        scroll.editor.capsules = true
        scroll.editor.show(text)
        XCTAssertTrue(window.makeFirstResponder(scroll.editor))
        return (scroll.editor, window)
    }

    func testCapsulesStandForThePattern() throws {
        open()
        let text = "%country%/[%year% - ]$if2(%camera%,%name%) $upper(%city%)"
        let (editor, window) = try editor(text)
        XCTAssertEqual(editor.pattern, text)
        XCTAssertEqual(
            editor.pieces(),
            [
                .field(id: "country", digits: 0, missing: .stay), .text("/"), .field(id: "year", digits: 0, missing: .withText), .text(" - "),
                .field(id: "camera", digits: 0, missing: .name), .text(" "), .raw("$upper(%city%)"),
            ])
        // Typed fields become capsules with their second %.
        editor.setSelectedRange(NSRange(location: (editor.string as NSString).length, length: 0))
        for sign in " %iso%x" { editor.insertText(String(sign), replacementRange: NSRange(location: NSNotFound, length: 0)) }
        XCTAssertEqual(editor.pattern, text + " %iso%x")
        XCTAssertEqual(editor.pieces().suffix(2), [.field(id: "iso", digits: 0, missing: .stay), .text("x")])
        // Copied, they're the pattern. The test has a pasteboard of its own.
        let board = NSPasteboard(name: .init("rename-test"))
        board.declareTypes([.string], owner: nil)
        editor.setSelectedRange(NSRange(location: 0, length: 6))
        XCTAssertTrue(editor.writeSelection(to: board, type: .string))
        XCTAssertEqual(board.string(forType: .string), "%country%/[%year% - ]")
        // And pasted, they're capsules again, in one line.
        editor.selectAll(nil)
        editor.put("%date%\n[%time%]")
        XCTAssertEqual(editor.pattern, "%date% [%time%]")
        XCTAssertEqual(editor.pieces().count, 3)
        board.releaseGlobally()
        _ = window
    }

    /// The list after a %: what's called so comes first. Going through it changes nothing, and choosing makes a capsule.
    func testAPercentSignListsTheFields() throws {
        open()
        let (editor, window) = try editor("x ")
        for sign in "%da" { editor.insertText(String(sign), replacementRange: NSRange(location: NSNotFound, length: 0)) }
        XCTAssertTrue(rename.isInAField)
        let range = editor.rangeForUserCompletion
        XCTAssertEqual(range, NSRange(location: 3, length: 2))
        var chosen = 0
        let all = try XCTUnwrap(editor.completions(forPartialWordRange: range, indexOfSelectedItem: &chosen))
        XCTAssertEqual(all.prefix(3), ["date", "day", "date modified"])
        editor.insertCompletion("day", forPartialWordRange: range, movement: NSTextMovement.down.rawValue, isFinal: false)
        editor.insertCompletion("day", forPartialWordRange: range, movement: NSTextMovement.cancel.rawValue, isFinal: true)
        XCTAssertEqual(editor.pattern, "x %da")
        editor.insertCompletion("day", forPartialWordRange: range, movement: NSTextMovement.return.rawValue, isFinal: true)
        XCTAssertEqual(editor.pattern, "x %day%")
        XCTAssertEqual(editor.pieces(), [.text("x "), .field(id: "day", digits: 0, missing: .stay)])
        XCTAssertFalse(rename.isInAField)
        _ = window
    }

    func testACapsuleHasAMenu() throws {
        open()
        let (editor, window) = try editor("%counter% %date%")
        func cell(_ n: Int) throws -> CapsuleCell {
            let at = try XCTUnwrap(editor.textStorage?.attribute(.attachment, at: n, effectiveRange: nil) as? NSTextAttachment)
            return try XCTUnwrap(at.attachmentCell as? CapsuleCell)
        }
        func choose(_ title: String, _ n: Int) throws {
            let menu = try cell(n).menu(editor)
            let item = try XCTUnwrap(menu.items.first { $0.title == title }, "\(menu.items.map(\.title))")
            _ = item.target?.perform(item.action)
        }
        try choose("001", 0)
        XCTAssertEqual(editor.pattern, "$num(%counter%,3) %date%")
        XCTAssertEqual(try cell(0).label, "Counter 001")
        try choose("Use the Current Name", 2)
        XCTAssertEqual(editor.pattern, "$num(%counter%,3) $if2(%date%,%name%)")
        try choose("Leave It Out", 2)
        XCTAssertEqual(editor.pattern, "$num(%counter%,3) [%date%]")
        try choose("Remove", 0)
        XCTAssertEqual(editor.pattern, " [%date%]")
        XCTAssertFalse(try cell(1).menu(editor).items.contains { $0.title == "001" }, "a date has no digits to choose")
        _ = window
    }

    /// Pictures of the sheet, for looking at it without a screen: BLAZE_BROWSE_SHOTS=a folder.
    func testPictures() throws {
        guard let to = ProcessInfo.processInfo.environment["BLAZE_BROWSE_SHOTS"] else { throw XCTSkip("only on request") }
        open()
        rename.typed(pattern: "%year%/%month% %month name% [%city%]/%date% [%time%]")
        for dark in [true, false] {
            for (name, prepare) in [
                ("metadata", { self.rename.way = .metadata; self.rename.asText = false }), ("pattern", { self.rename.asText = true }),
                ("replace", { self.rename.way = .replace; self.rename.find = "IMG_*"; self.rename.with = "%city% *" }),
                ("regex", { self.rename.regex = true; self.rename.find = #"(IMG)_(\d+)"#; self.rename.with = #"%city%-$2 $1"#; self.rename.endings = 2 }),
                ("wrong", { self.rename.find = #"(IMG_\d+"# }),
                ("number", { self.rename.way = .number; self.rename.name = "Trip "; self.rename.regex = false; self.rename.endings = 0 }),
            ] as [(String, () -> Void)] {
                prepare()
                settled()
                try shoot(RenameView(rename: rename), "rename-\(name)-\(dark ? "dark" : "light")", dark, to)
            }
            try shoot(CommonSigns { _ in }, "rename-signs-\(dark ? "dark" : "light")", dark, to)
            try shoot(AddFieldList(rename: rename) { _ in }, "rename-fields-\(dark ? "dark" : "light")", dark, to)
        }
    }

    private func shoot(_ view: some View, _ name: String, _ dark: Bool, _ to: String) throws {
        let host = NSHostingView(rootView: view.background(Color(nsColor: .windowBackgroundColor)))
        host.frame = NSRect(origin: .zero, size: host.fittingSize)
        let window = NSWindow(contentRect: host.frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        window.contentView = host
        for _ in 0..<12 {
            pump()
            host.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: .now + 0.03)
        }
        let picture = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: picture)
        try picture.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: to).appending(path: "\(name).png"))
    }
}
