import AppKit
import BlazeMacFfi
import SwiftUI
import XCTest

@testable import BlazeViewerMac

/// Browse's pane (task #260) over a real folder and a real core, in a window that's never shown.
@MainActor
final class BrowseTests: XCTestCase {
    private var root = URL(fileURLWithPath: "/")
    private var core: AppCoreHandle!
    private var browse: BrowseModel!

    override func setUp() async throws {
        // The eye is what a build shows. The tests of the outline ask for the outline.
        BrowseMark.now = .eye
        root = FileManager.default.temporaryDirectory.appending(path: "browse-\(UUID().uuidString)/Pictures")
            .resolvingSymlinksInPath()
        for folder in ["Iceland/Day 2", "Rome"] {
            try FileManager.default.createDirectory(at: root.appending(path: folder), withIntermediateDirectories: true)
        }
        let files = ["Black beach", "Geyser", "Glacier walk", "Northern lights", "Waterfall"]
        try picture(3).write(to: root.appending(path: "Rome/Fountain.jpg"))
        for (i, name) in files.enumerated() {
            try picture(i).write(to: root.appending(path: "Iceland/\(name).jpg"))
        }
        core = AppCoreHandle(800, 600, 2)
        // Made up: a test shows nobody's own favorites and drives.
        let place = { [root] (name: String, symbol: String) in
            BrowsePlace(name: name, path: root.appending(path: name).path, symbol: symbol)
        }
        let places = BrowsePlaces(
            favorites: [place("Rome", "folder"), BrowsePlace(name: "Pictures", path: root.path, symbol: "photo")],
            drives: [BrowsePlace(name: "Macintosh HD", path: "/", symbol: "internaldrive")])
        browse = BrowseModel(core: core, on: true, places: places) { [weak self] in self?.work() }
    }

    override func tearDown() async throws {
        // Whoever runs this has settings of their own, and one of these tests once left its folder in them.
        core.browse_pin(root.path, -1)
        for _ in 0..<3 { core.tick() }
        let home = URL(fileURLWithPath: ProcessInfo.processInfo.environment["HOME"] ?? NSHomeDirectory())
        let settings = home.appending(path: "Library/Application Support/BlazeViewer/settings.toml")
        let text = (try? String(contentsOf: settings, encoding: .utf8)) ?? ""
        XCTAssertFalse(text.contains(root.deletingLastPathComponent().lastPathComponent), "a test wrote in the settings")
        browse?.watch.watch([]) // its folder goes away below
        browse = nil
        core = nil
        try? FileManager.default.removeItem(at: root.deletingLastPathComponent())
    }

    /// A picture with a colour of its own.
    private func picture(_ i: Int) throws -> Data {
        let rep = try XCTUnwrap(
            NSBitmapImageRep(
                bitmapDataPlanes: nil, pixelsWide: 300, pixelsHigh: 200, bitsPerSample: 8, samplesPerPixel: 4,
                hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0))
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
        NSColor(hue: CGFloat(i) / 5, saturation: 0.6, brightness: 0.9, alpha: 1).setFill()
        NSRect(x: 0, y: 0, width: 300, height: 200).fill()
        NSGraphicsContext.restoreGraphicsState()
        return try XCTUnwrap(rep.representation(using: .jpeg, properties: [:]))
    }

    /// As the app does with every frame. Taking the effects also begins what the core wants done, such as reading a folder.
    private func work() {
        guard let core else { return } // somebody has something to say after the test is over
        core.tick()
        while let effect = core.next_effect() {
            // The core asks for the clipboard's files. A test has none to give, and never looks at the real one.
            if case .PasteFiles(let moving) = effect { pasteAsked.append(moving) }
        }
    }
    private var pasteAsked: [Bool] = []

    /// Let the core work until `done`. The limit is generous, because other tests may be running beside these. What takes long is said.
    private func wait(_ what: @autoclosure () -> String, _ done: () -> Bool) {
        let began = Date()
        defer { if Date().timeIntervalSince(began) > 8 { print("slow: \(what()), \(Int(Date().timeIntervalSince(began))) s") } }
        while Date().timeIntervalSince(began) < 30 {
            work()
            browse.refresh()
            RunLoop.main.run(until: Date().addingTimeInterval(0.005))
            if !browse.state.pending, !browse.state.reading, done() { return }
        }
        XCTFail("never: \(what())")
    }

    private func names() -> [String] { (0..<browse.state.rows).map { browse.row($0).name } }

    private func open(_ folder: String) {
        core.browse_show(true)
        core.browse_to(root.appending(path: folder).path)
        browse.refresh()
        wait("the tree has the folder") { (0..<browse.treeCount).contains { browse.treeRow($0).here } }
    }

    private func table(in view: NSView) -> [NSTableView] {
        ((view as? NSTableView).map { [$0] } ?? []) + view.subviews.flatMap(table)
    }

    func testTheRowsAreWhatsInTheFolder() throws {
        open("Iceland")
        XCTAssertEqual(
            names(), ["Day 2", "Black beach.jpg", "Geyser.jpg", "Glacier walk.jpg", "Northern lights.jpg", "Waterfall.jpg"])
        XCTAssertTrue(browse.row(0).isFolder)
        XCTAssertNil(browse.row(0).size)
        XCTAssertGreaterThan(try XCTUnwrap(browse.row(1).size), 100)
        XCTAssertLessThan(abs(try XCTUnwrap(browse.row(1).modified).timeIntervalSinceNow), 60)
        XCTAssertEqual(browse.url(BrowseAt(row: 1, version: browse.state.version), isFolder: false)?.path, root.appending(path: "Iceland/Black beach.jpg").path)
        let tree = (0..<browse.treeCount).map { browse.treeRow($0) }
        XCTAssertTrue(tree[0].isUp)
        XCTAssertEqual(tree.dropFirst().map(\.name), ["Pictures", "Iceland", "Day 2", "Rome"])
        XCTAssertEqual(tree.filter(\.here).map(\.name), ["Iceland"])
        browse.setFilter("wa")
        wait("filtered") { browse.state.rows == 2 }
        XCTAssertEqual(BrowsePane.count(browse.state), "2 of 6 items")
        browse.openFound()
        wait("what was found") { browse.state.onScreen >= 0 && browse.state.hasKeys }
        XCTAssertEqual((0..<2).map { browse.row($0) }.filter(\.here).map(\.name), ["Glacier walk.jpg"])
    }

    /// A click on a heading sorts, and AppKit reports it like one beside the rows, which selects nothing. What's selected stays (Fabio, 2026-12-31).
    func testAClickOnAHeadingKeepsTheSelection() throws {
        open("Iceland")
        let (list, table, show) = try aList()
        show()
        let window = try XCTUnwrap(table.window)
        let header = try XCTUnwrap(table.headerView)
        func click(_ view: NSView, _ at: NSPoint) throws -> NSEvent {
            try XCTUnwrap(
                NSEvent.mouseEvent(
                    with: .leftMouseUp, location: view.convert(at, to: nil), modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber, context: nil,
                    eventNumber: 0, clickCount: 1, pressure: 0))
        }
        let name = header.headerRect(ofColumn: 0)
        XCTAssertTrue(list.isOnHeading(try click(header, NSPoint(x: name.midX, y: name.midY))))
        XCTAssertFalse(list.isOnHeading(try click(table, NSPoint(x: 20, y: table.rect(ofRow: 1).midY))))
        XCTAssertFalse(list.isOnHeading(try click(table, NSPoint(x: 20, y: table.visibleRect.maxY - 2))), "below the rows")
        // And the core keeps what's selected through a sort.
        browse.pickRows(browse.state.version, [1, 2], keep: false)
        let picked = browse.picked.map(\.path).sorted()
        XCTAssertEqual(picked.count, 2)
        browse.setSort(2, reversed: true)
        wait("sorted") { !browse.state.pending }
        XCTAssertEqual(browse.picked.map(\.path).sorted(), picked)
    }

    /// What the tables do with it: the row the core is at is selected, a click on a header sorts, a narrow list has fewer
    /// columns, and rows are dragged as files.
    func testTheListFollowsTheCore() throws {
        open("Iceland")
        let forget = { UserDefaults.standard.removeObject(forKey: "BrowseColumns") }
        forget()
        defer { forget() }
        let list = BrowseList.Coordinator(browse)
        let scroll = list.make()
        scroll.frame = NSRect(x: 0, y: 0, width: 400, height: 300)
        let table = try XCTUnwrap(scroll.documentView as? NSTableView)
        list.show(browse.state, width: 400)
        XCTAssertEqual(table.numberOfRows, 6)
        XCTAssertFalse(table.acceptsFirstResponder, "keys go to the core")
        browse.click(0)
        wait("focused") { browse.state.focus == 0 }
        list.show(browse.state, width: 400)
        XCTAssertEqual(table.selectedRow, 0)
        XCTAssertTrue(browse.state.hasKeys)
        XCTAssertEqual(list.tableView(table, selectionIndexesForProposedSelection: []), [0], "a click beside the rows")
        XCTAssertEqual(list.tableView(table, selectionIndexesForProposedSelection: [2]), [2])
        // The header of Size, once and once more.
        let size = try XCTUnwrap(table.tableColumns[2].sortDescriptorPrototype)
        table.sortDescriptors = [size]
        XCTAssertEqual([browse.state.sortBy, browse.state.reversed ? 1 : 0], [2, 1], "the largest first")
        table.sortDescriptors = [try XCTUnwrap(size.reversedSortDescriptor as? NSSortDescriptor)]
        XCTAssertEqual([browse.state.sortBy, browse.state.reversed ? 1 : 0], [2, 0])
        XCTAssertEqual(table.tableColumns.map(\.title), ["Name", "Date Modified", "Size", "Kind"])
        XCTAssertEqual(table.tableColumns.map(\.isHidden), [false, false, false, true])
        XCTAssertLessThanOrEqual(table.rect(ofColumn: 2).maxX, 400, "all of them are in sight")
        list.show(browse.state, width: 300)
        XCTAssertEqual(table.tableColumns.map(\.isHidden), [false, true, false, true])
        list.show(browse.state, width: 560)
        XCTAssertEqual(table.tableColumns.map(\.isHidden), [false, false, false, true], "Kind is for whoever wants it")
        // A right-click on the headers.
        let menu = try XCTUnwrap(table.headerView?.menu)
        let choose = { (title: String) in
            menu.delegate?.menuNeedsUpdate?(menu)
            menu.performActionForItem(at: menu.indexOfItem(withTitle: title))
        }
        menu.delegate?.menuNeedsUpdate?(menu)
        XCTAssertEqual(menu.items.map(\.title), ["Date Modified", "Size", "Kind"])
        XCTAssertEqual(menu.items.map(\.state), [.on, .on, .off])
        choose("Kind")
        XCTAssertEqual(table.tableColumns.map(\.isHidden), [false, false, false, false])
        XCTAssertLessThanOrEqual(table.rect(ofColumn: 3).maxX, 560)
        // In a narrow list the one just chosen is there, or it would look as if nothing had happened.
        list.show(browse.state, width: 300)
        XCTAssertEqual(table.tableColumns.map(\.isHidden), [false, true, true, false])
        for title in ["Kind", "Size"] { choose(title) }
        XCTAssertEqual(table.tableColumns.map(\.isHidden), [false, false, true, true])
        // It's kept, for a list made later.
        let other = BrowseList.Coordinator(browse)
        let again = try XCTUnwrap(other.make().documentView as? NSTableView)
        other.show(browse.state, width: 560)
        XCTAssertEqual(again.tableColumns.map(\.isHidden), [false, false, true, true])
        // The sizes of the folders may have come meanwhile, and the rows are in another order then.
        wait("the rows") { browse.state.rows == 6 }
        list.show(browse.state, width: 560)
        let dragged = list.tableView(table, pasteboardWriterForRow: 0) as? NSURL
        XCTAssertEqual(dragged?.path, root.appending(path: "Iceland/Day 2").path)
    }

    /// The menu of kinds has what the folder has, with a check for the list and an eye for the viewer.
    func testKindsOfFiles() throws {
        try Data("x".utf8).write(to: root.appending(path: "Iceland/Lake.mp4"))
        open("Iceland")
        XCTAssertEqual(browse.kinds.prefix(2).map { "\($0.name) \($0.count) \($0.listed) \($0.viewed == true)" }, ["Photos 5 true true", "Videos 1 true true"])
        let (photos, videos) = (browse.kinds[0], browse.kinds[1])
        browse.listOnly(videos)
        wait("only videos") { !browse.state.pending && browse.state.rows == 2 }
        XCTAssertTrue(browse.row(0).isFolder, "somebody has to be able to go on")
        XCTAssertEqual(browse.onlyKind?.name, "Videos")
        XCTAssertEqual(browse.kinds.map(\.listed), [false, true])
        XCTAssertEqual(browse.kinds[0].count, 5, "as many as there are, not as are listed")
        XCTAssertEqual(BrowsePane.count(browse.state), "2 of 7 items")
        browse.listOnly(videos)
        wait("all") { !browse.state.pending && browse.state.rows == 7 && browse.onlyKind == nil }
        // Photos stay out of the list until somebody checks them again, and the button says so.
        XCTAssertFalse(browse.hidesSome)
        browse.list(photos, false)
        wait("no photos") { !browse.state.pending && browse.state.rows == 2 }
        XCTAssertTrue(browse.hidesSome)
        XCTAssertEqual(browse.kinds[0].viewed, false, "the viewer stops on nothing that isn't listed")
        browse.list(photos, true)
        wait("photos") { !browse.state.pending && browse.state.rows == 7 }
        XCTAssertEqual(browse.kinds[0].viewed, true)
        browse.view(videos, false)
        wait("the eye") { browse.kinds[1].viewed == false }
        XCTAssertEqual(browse.state.rows, 7, "they're still listed")
        browse.view(videos, true)
        wait("the eye again") { browse.kinds[1].viewed == true }
    }

    /// Pictures of that menu, with `BLAZE_BROWSE_SHOTS`.
    func testKindsToLookAt() throws {
        guard let to = ProcessInfo.processInfo.environment["BLAZE_BROWSE_SHOTS"] else { throw XCTSkip("no folder") }
        let texts = text_enabled()
        text_switch(true)
        defer { text_switch(texts) }
        for name in ["Lake.mp4", "how-we-got-here.txt", "places.json", "old.zip", "plan.pdf", "x.docx"] {
            try Data("x".utf8).write(to: root.appending(path: "Iceland/\(name)"))
        }
        open("Iceland")
        wait("the kinds") { browse.kinds.count >= 6 }
        browse.view(browse.kinds[1], false)
        wait("the eye") { browse.kinds[1].viewed == false }
        for dark in [true, false] {
            let list = BrowseKindsList(browse: browse, at: BrowseKindsPlace(row: 3)) {}
            let host = NSHostingView(rootView: list.background(Color(nsColor: .windowBackgroundColor)))
            host.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            host.frame = NSRect(origin: .zero, size: host.fittingSize)
            let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentView = host
            RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.3))
            let it = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
            host.cacheDisplay(in: host.bounds, to: it)
            let png = try XCTUnwrap(it.representation(using: .png, properties: [:]))
            try png.write(to: URL(filePath: to).appending(path: "kinds-\(dark ? "dark" : "light").png"))
        }
    }

    /// The arrows go through that list as through a menu, and letters find a kind.
    func testTheKeysInTheListOfKinds() {
        let eyes = [false, true, true, false]
        var at = BrowseKindsPlace()
        at.go(.up, eyes)
        XCTAssertEqual(at, .init(row: 3), "around the end")
        at.go(.right, eyes)
        XCTAssertEqual(at, .init(row: 3), "the other files have no eye")
        at.go(.first, eyes)
        at.go(.down, eyes)
        at.go(.right, eyes)
        at.go(.down, eyes)
        XCTAssertEqual(at, .init(row: 2, eye: true))
        at.go(.down, eyes)
        XCTAssertEqual(at, .init(row: 3))
        at.find("vi", ["All Files", "Photos", "Videos", "Other Files"])
        XCTAssertEqual(at, .init(row: 2))
        at.find("x", ["All Files"])
        XCTAssertEqual(at, .init(row: 2))
        // The folder changes meanwhile: the keys stay with their kind, and with none that isn't there any more.
        at = .init(row: 2, eye: true)
        XCTAssertEqual(at.after([5, 7, 9], [3, 5, 7], 1), .init(row: 3, eye: true))
        XCTAssertNil(at.after([5, 7, 9], [5, 9], 1))
        XCTAssertEqual(BrowseKindsPlace().after([5], [], 1), BrowseKindsPlace(), "All Files is always there")
        at = .init(row: 9)
        at.go(.right, eyes)
        XCTAssertEqual(at, .init(row: 3))
    }

    /// Files that Blaze can't show are listed when somebody wants all of them, and a folder with nothing else says that they're there.
    func testAllFiles() throws {
        let papers = root.appending(path: "Rome/Papers")
        try FileManager.default.createDirectory(at: papers, withIntermediateDirectories: true)
        for name in ["one.xlsx", "two.docx", ".hidden"] {
            try Data("words".utf8).write(to: papers.appending(path: name))
        }
        try Data("words".utf8).write(to: root.appending(path: "Rome/notes.docx"))
        open("Rome")
        let browse = try XCTUnwrap(browse)
        let names = { (0..<browse.state.rows).map { browse.row($0).name } }
        wait("the folder") { names() == ["Papers", "Fountain.jpg"] }
        XCTAssertEqual(browse.state.allFiles, false)
        browse.goTo(papers.path)
        wait("the papers") { browse.state.offersAllFiles }
        XCTAssertEqual(browse.state.empty, "No viewable files. There are 2 other files in here.")
        browse.setAllFiles(true)
        wait("all of it") { names() == ["one.xlsx", "two.docx"] }
        XCTAssertEqual(browse.state.allFiles, true)
        XCTAssertEqual(browse.state.empty, "")
        XCTAssertEqual(browse.kinds.last?.name, "Other Files")
        XCTAssertEqual(browse.kinds.last?.count, 2)
        browse.back()
        wait("back") { names() == ["Papers", "Fountain.jpg", "notes.docx"] }
        browse.setAllFiles(false)
        wait("as before") { names() == ["Papers", "Fountain.jpg"] }
    }

    func testTheListOfTrashedItems() throws {
        let all = TrashedLine.all("a\tb.jpg\u{1f}Trip\u{1f}4.2 MB\u{1f}1798650000\u{1e}c.jpg\u{1f}\u{1f}5 bytes\u{1f}1798650001\u{1e}")
        XCTAssertEqual(all.map(\.name), ["a\tb.jpg", "c.jpg"])
        XCTAssertEqual(all.map(\.folder), ["Trip", ""])
        XCTAssertEqual(TrashedLine.all(""), [])
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = .current
        let now = try XCTUnwrap(calendar.date(from: DateComponents(year: 2026, month: 12, day: 30, hour: 9)))
        let ago = { (days: Int) in TrashedLine.words(calendar.date(byAdding: .day, value: -days, to: now)!.addingTimeInterval(3600), now: now, calendar: calendar) }
        XCTAssertFalse(ago(0).contains(","))
        XCTAssertTrue(ago(1).hasPrefix("Yesterday, "), "ten in the morning, though it's less than a day ago")
        XCTAssertTrue(ago(2).hasPrefix("Monday, "), ago(2))
        XCTAssertTrue(ago(9).hasPrefix("Dec 21, "), ago(9))
        XCTAssertEqual(TrashedList.height(2), 74)
        XCTAssertLessThan(TrashedList.height(5000), 240)
        let alert = CoreModel.trashedAlert("Permanently delete 2 items?\nThey total 4.2 MB.", all)
        XCTAssertEqual(alert.accessoryView?.frame.width, TrashedList.width)
        XCTAssertIdentical(alert.window.initialFirstResponder, alert.buttons[0])
    }

    /// BLAZE_TRASH_SHOT=FILE draws the question with a list, for looking at.
    func testPictureOfTheTrashedItems() throws {
        guard let to = ProcessInfo.processInfo.environment["BLAZE_TRASH_SHOT"] else { throw XCTSkip("no BLAZE_TRASH_SHOT") }
        let names = ["DSC_0412.NEF", "DSC_0413.NEF", "Harbour at dusk, second try with the long lens.jpg", "IMG_2210.HEIC", "Old exports", "DSC_0497.NEF", "DSC_0498.NEF", "DSC_0502.NEF"]
        let hours = [51.0, 50.9, 26, 25.5, 4, 1.2, 0.4, 0.1]
        let lines = names.enumerated().map { n, name in
            TrashedLine(id: n, name: name, folder: n < 4 ? "Lighthouse" : "Winter walk", size: ["48.1 MB", "47.9 MB", "12.4 MB", "3.1 MB", "212 MB"][n % 5], when: .now - hours[n] * 3600)
        }
        for dark in [false, true] {
            let text = "You moved these items to the Trash in Blaze Viewer during this session. They total 470 MB. Other items in the Trash will be left alone. You can’t undo this action."
            let alert = CoreModel.trashedAlert("Permanently delete 8 items?\n\(text)", lines)
            alert.window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            alert.layout()
            let view = try XCTUnwrap(alert.window.contentView)
            view.layoutSubtreeIfNeeded()
            let rep = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
            view.cacheDisplay(in: view.bounds, to: rep)
            try rep.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: to + (dark ? "-dark.png" : "-light.png")))
        }
    }

    /// Which program would get a file, and what's never started (task #411). By the ending alone.
    func testWhatOpensAFileElsewhere() {
        let edit = URL(fileURLWithPath: "/Applications/TextEdit.app"), terminal = URL(fileURLWithPath: "/System/Applications/Utilities/Terminal.app")
        let usual = { (name: String, app: URL?) in Elsewhere.usual(for: name, opener: { _ in app }) }
        XCTAssertEqual(usual("notes.txt", edit), .init(app: edit, starts: false))
        XCTAssertEqual(usual("notes.txt", edit).name, "TextEdit")
        XCTAssertEqual(usual("odd.txt", terminal).starts, true, "whoever gets it runs it")
        XCTAssertEqual(usual("notes.txt", Bundle.main.bundleURL).app, nil, "not Blaze itself")
        for name in ["go.command", "a.sh", "Some.app", "a.webloc", "a.pkg", "a.scpt", "a.py"] {
            XCTAssertTrue(usual(name, edit).starts, name)
        }
        for name in ["a.docx", "a.txt", "a.csv", "a.html"] { XCTAssertFalse(usual(name, edit).starts, name) }
        XCTAssertEqual(usual("tool", edit), .init())
        let asks = [
            ElsewhereFfi(title: "Open “plan.docx” in Pages?".intoRustString(), text: "Blaze Viewer can’t show this file. Pages may remember that you opened it.".intoRustString(), open: "Open in Pages".intoRustString(), show: "Show in Finder".intoRustString()),
            ElsewhereFfi(title: "Blaze Viewer doesn’t open programs or scripts".intoRustString(), text: "“setup.command” could start something on this computer. If you trust it, open it from Finder.".intoRustString(), open: "".intoRustString(), show: "Show in Finder".intoRustString()),
        ]
        for (n, ask) in asks.enumerated() {
            let alert = Elsewhere.alert(ask)
            alert.layout()
            XCTAssertEqual(alert.buttons.map(\.title), n == 0 ? ["Open in Pages", "Show in Finder", "Cancel"] : ["Show in Finder", "Cancel"])
            XCTAssertEqual(alert.buttons.last?.keyEquivalent, "\u{1b}")
        }
        XCTAssertEqual([.alertFirstButtonReturn, .alertSecondButtonReturn, .alertThirdButtonReturn, .cancel].map { Elsewhere.answer($0, opens: true) }, [0, 1, 2, 2])
        XCTAssertEqual([.alertFirstButtonReturn, .alertSecondButtonReturn, .cancel].map { Elsewhere.answer($0, opens: false) }, [1, 2, 2])
    }

    /// What was thrown away in this session goes for good only on a click (task #412).
    func testTheQuestionAboutTrashedItems() {
        let alert = CoreModel.trashedAlert("Permanently delete 37 items?\nThey total 4.2 GB. You can’t undo this action.")
        XCTAssertEqual(alert.messageText, "Permanently delete 37 items?")
        XCTAssertEqual(alert.informativeText, "They total 4.2 GB. You can’t undo this action.")
        XCTAssertEqual(alert.buttons.map(\.title), ["Cancel", "Delete Permanently"])
        XCTAssertEqual(alert.buttons.map(\.keyEquivalent), ["\u{1b}", ""], "Esc cancels, and nothing on the keyboard deletes")
        XCTAssertIdentical(alert.window.initialFirstResponder, alert.buttons[0], "with full keyboard access, Space would press the one with the ring")
        XCTAssertTrue(alert.buttons[1].hasDestructiveAction)
    }

    /// The Mac doesn't let Blaze look into a folder. The pane knows that it's this, and not a folder that's gone.
    func testAFolderThatIsntAllowed() throws {
        let shut = root.appending(path: "Shut")
        try FileManager.default.createDirectory(at: shut, withIntermediateDirectories: true)
        try FileManager.default.setAttributes([.posixPermissions: 0], ofItemAtPath: shut.path)
        defer { try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: shut.path) }
        open("Shut")
        XCTAssertTrue(browse.state.notAllowed)
        XCTAssertEqual(browse.state.trouble, "Blaze isn’t allowed to look in this folder")
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: shut.path)
        browse.readAgain()
        wait("allowed now") { !browse.state.notAllowed && browse.state.trouble.isEmpty }
        core.browse_to(root.appending(path: "Gone").path)
        wait("it's gone") { !browse.state.trouble.isEmpty }
        XCTAssertFalse(browse.state.notAllowed)
    }

    /// A folder's triangle shows what's in it below its row, and hides it again.
    func testAFolderOpensInTheList() throws {
        try picture(1).write(to: root.appending(path: "Iceland/Day 2/Ferry.jpg"))
        open("Iceland")
        let (list, table) = (BrowseList.Coordinator(browse), { ($0 as NSScrollView).documentView as? NSTableView })
        let view = try XCTUnwrap(table(list.make()))
        list.show(browse.state, width: 400)
        let arrow = { (row: Int) -> NSButton? in
            let cell = view.view(atColumn: 0, row: row, makeIfNecessary: true)
            return cell?.subviews.compactMap { $0 as? NSButton }.first { !$0.isHidden }
        }
        XCTAssertNil(arrow(1), "a file has none")
        XCTAssertEqual(arrow(0)?.said, "Expand Day 2")
        arrow(0)?.performClick(nil)
        wait("open") { browse.state.rows == 7 }
        list.show(browse.state, width: 400)
        XCTAssertEqual([browse.row(0).isOpen, browse.row(1).isOpen], [true, false])
        XCTAssertEqual([browse.row(1).name, "\(browse.row(1).depth)"], ["Ferry.jpg", "1"])
        XCTAssertEqual(arrow(0)?.said, "Collapse Day 2")
        XCTAssertTrue(browse.state.folder.hasSuffix("/Iceland"), "nobody goes in")
        arrow(0)?.performClick(nil)
        wait("closed") { browse.state.rows == 6 }
    }

    /// Finder's, those pinned in Blaze, the drives, and the folders around this one, in that order.
    func testTheSidebar() throws {
        open("Iceland")
        wait("the tree") { browse.treeCount > 2 }
        let side = BrowseSidebar.Coordinator(browse)
        let table = try XCTUnwrap(side.make().documentView as? NSTableView)
        side.show(browse.state)
        let said = {
            side.rows.map { row in
                switch row {
                case .head(let title): "[\(title)]"
                case .pins: "[Pinned]"
                case .place(let place, let pinned): place.name + (pinned ? "*" : "")
                case .connect: "[Connect]"
                case .folder(let i): "/" + self.browse.treeRow(i).name
                }
            }
        }
        let marked = { table.selectedRowIndexes.map { said()[$0] } }
        XCTAssertEqual(
            Array(said().prefix(8)), ["[Favorites]", "Rome", "Pictures", "[Pinned]", "[Locations]", "Macintosh HD", "[Connect]", "[Folders]"])
        XCTAssertEqual(marked(), ["/Iceland"])

        // A pin, and another one before it.
        let iceland = root.appending(path: "Iceland").path
        browse.pin(iceland)
        browse.pin(root.path, at: 0)
        side.show(browse.state)
        XCTAssertEqual(Array(said()[3...6]), ["[Pinned]", "Pictures*", "Iceland*", "[Locations]"])
        XCTAssertEqual(marked(), ["Iceland*", "/Iceland"], "wherever it is")
        // Where a folder that's dropped lands: among the pins, never in the tree.
        XCTAssertEqual(side.pinPlace(0), 0)
        XCTAssertEqual(side.pinPlace(5), 1)
        XCTAssertEqual(side.pinPlace(6), 2)
        XCTAssertEqual(side.pinPlace(9), 2)
        XCTAssertNil(side.pinPlace(10), "a drag that ends where it began")

        // A favorite is listed with a click, and the viewer hears of it with a double-click.
        browse.goTo(root.appending(path: "Rome").path)
        wait("Rome is listed") { browse.state.folder.hasSuffix("/Rome") && browse.state.rows == 1 }
        side.show(browse.state)
        XCTAssertEqual(marked(), ["Rome", "/Rome"])
        XCTAssertEqual(browse.state.onScreen, -1, "nothing is loaded by it")
        browse.openPlace(root.appending(path: "Rome").path)
        wait("Rome is viewed") { !browse.state.away && browse.state.onScreen >= 0 }

        browse.unpin(iceland)
        browse.unpin(root.path)
        side.show(browse.state)
        XCTAssertEqual(Array(said()[3...4]), ["[Pinned]", "[Locations]"])
    }

    /// By the address alone, for a drive may be asleep.
    func testWhatOfFindersListIsShown() {
        let folder = URL(fileURLWithPath: "/Volumes/Away/Photos", isDirectory: true)
        XCTAssertTrue(BrowsePlaces.shows(folder))
        XCTAssertEqual(BrowsePlaces.symbol(folder), "folder")
        XCTAssertFalse(BrowsePlaces.shows(URL(fileURLWithPath: "/Applications", isDirectory: true)))
        XCTAssertFalse(BrowsePlaces.shows(URL(fileURLWithPath: "/Applications/Blaze Viewer.app", isDirectory: true)))
        XCTAssertFalse(BrowsePlaces.shows(URL(fileURLWithPath: "/a/Recents.cannedSearch", isDirectory: true)))
        XCTAssertFalse(BrowsePlaces.shows(URL(string: "nwnode://domain-AirDrop")!))
        XCTAssertEqual(BrowsePlaces.usual().map(\.symbol).first, "menubar.dock.rectangle")
        XCTAssertEqual(BrowsePlaces.symbol(URL(fileURLWithPath: NSHomeDirectory(), isDirectory: true)), "house")
    }

    /// ⌘F opens Browse if it's closed, and asks for the filter either way.
    func testFindOpensBrowse() {
        open("Iceland")
        browse.toggle()
        wait("closed") { !browse.state.visible }
        let asked = browse.filterAsked
        browse.askForFilter()
        wait("open") { browse.state.visible }
        browse.askForFilter()
        XCTAssertTrue(browse.state.visible, "it doesn't close it")
        XCTAssertEqual(browse.filterAsked, asked + 2)
    }

    /// The words are Finder's: "92 KB", "--", "JPEG image".
    func testItSaysThingsAsFinderDoes() {
        let row = { (name: String, folder: Bool, size: Int64?) in
            BrowseRow(name: name, isFolder: folder, folder: "", checked: false, here: false, size: size, modified: nil)
        }
        XCTAssertEqual(BrowseList.Coordinator.size(row("a.jpg", false, 92_000)), "92 KB")
        XCTAssertEqual(BrowseList.Coordinator.size(row("a.mp4", false, 15_100_000)), "15.1 MB")
        XCTAssertEqual(BrowseList.Coordinator.size(row("Trip", true, nil)), "--")
        var part = row("Trip", true, 92_000)
        part.more = true
        XCTAssertEqual(BrowseList.Coordinator.size(part), "92 KB+")
        XCTAssertEqual(BrowseIcon.kind(row("a.JPG", false, 1)), "JPEG image")
        let old = BrowseRow(
            name: "a.jpg", isFolder: false, folder: "", checked: false, here: false, size: 1,
            modified: Calendar.current.date(byAdding: .day, value: -1, to: .now))
        XCTAssertEqual(BrowseList.Coordinator.date(old, time: false), "Yesterday")
        XCTAssertTrue(BrowseList.Coordinator.date(old, time: true).hasPrefix("Yesterday at "))
        XCTAssertEqual(BrowseList.Coordinator.date(row("Trip", true, nil), time: false), "--")
        XCTAssertEqual(BrowseIcon.kind(row("Trip.jpg", true, nil)), "Folder")
        XCTAssertEqual(BrowseIcon.kind(row("README", false, 1)), "")
    }

    /// A word that's a letter or two too long for its line doesn't leave those alone on the next one, as "Waterfall.jp" and
    /// "g" (2026-12-29). It loses them in the middle, as the long names do. A break at a space stays, and so does a second
    /// line with enough on it.
    func testANameDoesntStrandItsLastLetters() {
        let field = BrowseName.makeField()
        func lines(_ text: String, _ width: CGFloat) -> Int {
            field.stringValue = text
            let height = field.cell?.cellSize(forBounds: NSRect(x: 0, y: 0, width: width, height: 1000)).height ?? 0
            return Int((height / BrowseName.line).rounded())
        }
        let name = "Waterfall.jpg"
        var (stranded, kept) = (0, 0)
        for width in (40...110).map({ CGFloat($0) }) {
            let fit = BrowseName.fit(name, width)
            switch lines(name, width) {
            case 1: XCTAssertEqual(fit.text, name, "\(width)")
            case 2 where lines(String(name.dropLast(3)), width) == 1:
                stranded += 1
                XCTAssertTrue(fit.text.contains("…") && fit.text.hasPrefix("W") && fit.text.hasSuffix("jpg"), "\(fit.text) at \(width)")
                XCTAssertEqual(lines(fit.text, width), 1, "\(fit.text) at \(width)")
                XCTAssertLessThan(fit.size.height, 20)
            case 2:
                kept += 1
                XCTAssertEqual(fit.text, name, "\(width): a second line with enough on it")
            default: break
            }
        }
        XCTAssertGreaterThan(stranded, 0, "at no width was it a letter or two too long")
        XCTAssertGreaterThan(kept, 0)
        // A short last word after a space is a line of its own, and a good one.
        let words = "Glacier walk at"
        var broken = 0
        for width in (40...130).map({ CGFloat($0) }) where lines(words, width) == 2 && lines("Glacier walk", width) == 1 {
            broken += 1
            XCTAssertEqual(BrowseName.fit(words, width).text, words, "\(width)")
        }
        XCTAssertGreaterThan(broken, 0)
    }

    /// A name takes two lines at most. What's left out is in its middle, so its ending can be read.
    func testALongNameGoesOverTwoLines() {
        XCTAssertEqual(BrowseName.fit("Geyser.jpg", 100).text, "Geyser.jpg")
        XCTAssertLessThan(BrowseName.fit("Geyser.jpg", 100).size.height, 20)
        let two = BrowseName.fit("Northern lights.jpg", 90)
        XCTAssertEqual(two.text, "Northern lights.jpg")
        XCTAssertGreaterThan(two.size.height, 25)
        // On the test Mac the second word of these was on a line that nobody saw (2026-12-29).
        for (name, width) in ["Black beach.jpg", "Glacier walk.jpg", "Old church.jpg"].flatMap({ n in (60...130).map { (n, $0) } }) {
            let fit = BrowseName.fit(name, CGFloat(width))
            let field = BrowseName.makeField()
            field.stringValue = fit.text
            let needs = field.cell?.cellSize(forBounds: NSRect(x: 0, y: 0, width: width, height: 1000)).height ?? 0
            XCTAssertLessThanOrEqual(needs, fit.size.height, "\(name) at \(width)")
        }
        let long = BrowseName.fit("Everybody at the harbour in the evening, waiting for the last ferry of the year.jpg", 90)
        XCTAssertTrue(long.text.contains("…") && long.text.hasPrefix("Every") && long.text.hasSuffix(".jpg"), long.text)
        XCTAssertLessThanOrEqual(long.size.height, 31)
        XCTAssertLessThanOrEqual(long.size.width, 90)
        XCTAssertFalse(BrowseName.fit("IMG_20250615_090612345_HDR_PORTRAIT_BURST_COVER.jpg", 90).text.isEmpty)
    }

    /// The mark is at the photo on screen, and goes along without the rows being made anew.
    func testTheMarkFollowsThePhoto() throws {
        open("Iceland")
        func marked() -> [String] { (0..<browse.state.rows).map { browse.row($0) }.filter(\.here).map(\.name) }
        XCTAssertEqual(marked(), [])
        browse.click(1)
        wait("on screen") { marked() == ["Black beach.jpg"] }
        let before = browse.state
        browse.click(4)
        wait("another one") { marked() == ["Northern lights.jpg"] }
        XCTAssertEqual(browse.state.version, before.version)
        XCTAssertNotEqual(browse.state.onScreen, before.onScreen)
        XCTAssertNotEqual(browse.state, before)
        XCTAssertFalse(browse.state.away)
        core.browse_to(root.appending(path: "Rome").path)
        wait("elsewhere") { browse.state.away }
        browse.showCurrent()
        wait("back at the photo") { !browse.state.away && browse.state.focus == 4 }
    }

    /// The pictures: as many side by side as fit, and the arrows go by those lines.
    func testTheGridHasLines() throws {
        let lines = { (width: CGFloat, size: CGFloat) in BrowseGrid.Lines(width, size) }
        XCTAssertEqual([100, 230, 345, 455].map { lines($0, 92).columns }, [1, 2, 3, 4])
        // All of them fit in, with something between them, and the picture is as large as it says.
        for (width, size) in [(190, 48), (190, 256), (260, 92), (340, 92), (340, 160), (700, 256), (1200, 48)] as [(CGFloat, CGFloat)] {
            let l = lines(width, size)
            XCTAssertGreaterThanOrEqual(l.gap, BrowseGrid.gap - 0.01, "\(width) \(size)")
            XCTAssertLessThanOrEqual(l.x(l.columns - 1) + l.tile.width, width)
            XCTAssertGreaterThanOrEqual(l.tile.width, min(size + 12, width - 12))
        }
        open("Iceland")
        browse.setGrid(true, columns: 3)
        let grid = BrowseGrid.Coordinator(browse)
        let scroll = grid.make()
        scroll.frame = NSRect(x: 0, y: 0, width: 345, height: 300)
        let table = try XCTUnwrap(scroll.documentView as? NSTableView)
        grid.show(browse.state, width: 345)
        XCTAssertEqual(table.numberOfRows, 2)
        browse.click(0)
        core.key_down("Down", false, false, false, false, false)
        browse.refresh()
        XCTAssertEqual(browse.state.focus, 3)
        grid.show(browse.state, width: 230)
        XCTAssertEqual(table.numberOfRows, 3)
    }

    /// A click on List while it's the list already takes the keys, and a click on the photo gives them back (Giz, 2026-12-29: they
    /// stayed in Browse).
    func testTheLayoutThereIsTakesTheKeysToo() {
        open("Iceland")
        for grid in [false, true] {
            browse.setGrid(grid)
            browse.leave()
            XCTAssertFalse(browse.state.hasKeys)
            browse.setGrid(grid)
            XCTAssertTrue(browse.state.hasKeys, "the model knows it at once")
            browse.leave()
            XCTAssertFalse(browse.state.hasKeys)
            XCTAssertFalse(core.browse_view().has_keys)
        }
    }

    /// Several files viewed together are a place of their own, and its x leads back to the folder.
    func testFilesViewedTogether() throws {
        open("Iceland")
        XCTAssertNil(browse.viewing)
        let names = { (0..<self.browse.state.rows).map { self.browse.row($0).name } }
        let files = names().indices.filter { !browse.row($0).isFolder }
        browse.pickRows(browse.state.version, [files[0], files[2]], keep: false)
        let two = [names()[files[0]], names()[files[2]]]
        browse.viewPicked()
        wait("just those") { names() == two }
        XCTAssertEqual(browse.viewing, BrowseViewing(name: "2 Files", here: true, folders: 1, says: "2 files from Iceland", from: "Iceland"))
        XCTAssertEqual(browse.state.title, "2 Files")
        browse.back()
        wait("the folder again") { names().count > 2 && self.browse.state.selected == 2 }
        XCTAssertEqual(browse.viewing?.here, false)
        browse.showViewing()
        wait("there again") { names() == two }
        browse.closeViewing()
        wait("the folder, for good") { self.browse.viewing == nil && names().count > 2 }
    }

    /// The files viewed together have a section of their own at the top of the sidebar: one row, marked while Browse lists
    /// them. A click goes there, and its x, which is there only under the pointer, leads back to the folder for good.
    func testTheSidebarHasTheFilesViewedTogether() throws {
        open("Iceland")
        let side = BrowseSidebar.Coordinator(browse)
        let scroll = side.make()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 200, height: 500), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scroll
        let table = try XCTUnwrap(scroll.documentView as? NSTableView)
        func show() {
            side.show(browse.state)
            scroll.layoutSubtreeIfNeeded()
        }
        show()
        XCTAssertEqual(side.rows.first, .head("Favorites"), "no section without them")

        let files = (0..<browse.state.rows).filter { !browse.row($0).isFolder }
        browse.pickRows(browse.state.version, [files[0], files[2]], keep: false)
        browse.viewPicked()
        wait("just those") { browse.state.rows == 2 && browse.viewing?.here == true }
        show()
        let viewing = try XCTUnwrap(browse.viewing)
        XCTAssertEqual(side.rows.first, .head("Favorites"), "it's above the part that scrolls, and none of its rows")
        XCTAssertEqual(table.selectedRowIndexes, [], "nothing in there is listed")
        XCTAssertEqual(BrowsePinnedRows.closeHelp(viewing), "Close these and go back to “Iceland”")

        // The line at the bottom has the core's words there.
        XCTAssertEqual(BrowsePane.count(browse.state, browse.viewing), "2 files from Iceland")
        XCTAssertEqual(BrowsePane.count(browse.state), "2 items")
        XCTAssertEqual(BrowseSidebar.backHelp(viewing), "Back to Iceland")

        // Back to the folder: the row stays, not marked, and a click on it goes there again.
        browse.back()
        wait("the folder again") { browse.state.rows > 2 && browse.viewing?.here == false }
        show()
        XCTAssertFalse(table.selectedRowIndexes.isEmpty)
        XCTAssertEqual(BrowsePane.count(browse.state, browse.viewing), BrowsePane.count(browse.state))
        browse.showViewing()
        wait("there again") { browse.state.rows == 2 && browse.viewing?.here == true }
        show()

        // The x: back to the folder for good.
        browse.closeViewing()
        wait("the folder, for good") { browse.viewing == nil && browse.state.rows > 2 }
        show()
        XCTAssertEqual(side.rows.first, .head("Favorites"))
    }

    /// A film is sorted away with a key, but its folder has gone meanwhile. It's still in the viewer then, with a card that says what's wrong and not in plain black, and
    /// with its folder it comes back (Fabio, 2026-12-30).
    func testAFilmWhoseMoveFailsHasACard() throws {
        let film = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appending(path: "../../../crates/blaze-decode/tests/fixtures/video/color_with_tone.mp4").standardized
        for others in [0, 1] {
            let (films, away) = (root.appending(path: "Films\(others)"), root.appending(path: "away\(others)"))
            try FileManager.default.createDirectory(at: films, withIntermediateDirectories: true)
            for name in ["film.mp4", "other.mp4"].prefix(others + 1) {
                try FileManager.default.copyItem(at: film, to: films.appending(path: name))
            }
            browse.openPlace(films.path)
            wait("the film") { core.current_file_name().toString() == "film.mp4" }
            core.quick_sort_set_slot(0, root.appending(path: "Rome").path, "", 0)
            try FileManager.default.moveItem(at: films, to: away)
            core.menu_action("quick_sort_1")
            // Under load the film's decoder notices it first, and then the card says "Can't play this video." before that.
            var card = ""
            wait("the card, but \(card)") {
                card = core.current_decode_error().toString()
                return card.hasSuffix("The drive or folder isn't there anymore.")
            }
            XCTAssertEqual(core.current_file_name().toString(), "film.mp4")
            try FileManager.default.moveItem(at: away, to: films)
            wait("it's back") { core.current_decode_error().toString().isEmpty }
        }
    }

    /// Wherever somebody clicks in the viewer's half, its keys are the viewer's again: on the photo, a book's arrows, the playback bar or a card (the owner, 2027-01-02).
    func testAClickAnywhereInTheViewerTakesTheKeysFromBrowse() throws {
        let model = CoreModel(testPlaces: BrowsePlaces(favorites: [], drives: []))
        model.browse.toggle()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 900, height: 600), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let canvas = MetalCanvasNSView(frame: NSRect(x: 400, y: 0, width: 500, height: 600))
        window.contentView?.addSubview(canvas)
        model.canvasView = canvas
        let click = { (point: NSPoint, other: NSWindow?) -> Bool in
            model.browse.takeKeys()
            XCTAssertTrue(model.browse.state.hasKeys)
            model.pressed(in: other ?? window, at: point)
            return !model.browse.state.hasKeys
        }
        for (x, y, name) in [(650, 300, "the photo"), (450, 40, "an arrow of a book"), (880, 20, "the playback bar"), (650, 560, "the switch")] {
            XCTAssertTrue(click(NSPoint(x: x, y: y), nil), name)
        }
        XCTAssertFalse(click(NSPoint(x: 200, y: 300), nil), "a row")
        XCTAssertFalse(click(NSPoint(x: 401, y: 300), nil), "the edge between the two")
        XCTAssertFalse(click(NSPoint(x: 650, y: 300), NSWindow()), "a popover, or another window")
    }

    /// Whoever clicks a photo's row, a picture of the grid or a folder in the sidebar has left the filter, and types a name or a command there (Fabio, 2026-12-30).
    func testAClickInTheListLeavesTheFilter() throws {
        open("Iceland")
        let (list, table, _) = try aList()
        let window = try XCTUnwrap(table.window)
        let filter = NSSearchField(frame: NSRect(x: 0, y: 0, width: 100, height: 22))
        table.addSubview(filter)
        let typing = { window.makeFirstResponder(filter); XCTAssertNotNil(filter.currentEditor()) }
        for row in [1, -1] {
            typing()
            list.click(row: row)
            XCTAssertNil(filter.currentEditor(), "a click on row \(row)")
            XCTAssertTrue(browse.state.hasKeys)
        }
        typing()
        list.click(row: 2, with: .command)
        XCTAssertNil(filter.currentEditor())
        // Text that somebody only reads keeps what's selected in it.
        let text = NSTextView(frame: filter.frame)
        text.isEditable = false
        table.addSubview(text)
        window.makeFirstResponder(text)
        list.click(row: 1)
        XCTAssertTrue(window.firstResponder === text)
    }

    /// Move and Copy for what's checked: in the menu of a folder's row they go into that folder, and in the menu of the empty part into the one that's listed (task #396).
    func testTheCheckedFilesAreBroughtTogetherFromTheMenus() throws {
        open("Rome")
        XCTAssertNil(browse.putCheckedTitles(), "nothing is checked")
        XCTAssertTrue(core.browse_check(browse.state.version, 0, false))
        open("Iceland")
        let (list, table, show) = try aList()
        func titles(_ row: Int) -> [String] {
            let menu = NSMenu()
            list.rowMenu(menu, row: row)
            return menu.items.map(\.title).filter { $0.contains("Checked File") || $0 == "New Folder" }
        }
        XCTAssertEqual(browse.row(0).name, "Day 2")
        XCTAssertEqual(titles(0), ["Move 1 Checked File to “Day 2”", "Copy 1 Checked File to “Day 2”"])
        XCTAssertEqual(titles(1), [], "a photo's menu is about the photo")
        list.click(row: 0)
        show()
        XCTAssertEqual(browse.putCheckedTitles()?.move, "Move 1 Checked File to “Day 2”", "the folder that's selected")
        XCTAssertEqual(titles(-1), ["New Folder", "Move 1 Checked File Here", "Copy 1 Checked File Here"])
        let menu = NSMenu()
        list.rowMenu(menu, row: -1)
        menu.performActionForItem(at: menu.indexOfItem(withTitle: "Copy 1 Checked File Here"))
        wait("it's here") { names().contains("Fountain.jpg") }
        XCTAssertTrue(FileManager.default.fileExists(atPath: root.appending(path: "Rome/Fountain.jpg").path))
        _ = table
    }

    /// Folders that are viewed together are listed with their files below, from the first folder on: its row isn't out of sight above its first photo (#393).
    func testFoldersViewedTogetherAreRows() throws {
        browse.listWidth = 400
        open("Iceland")
        core.browse_to(root.path)
        wait("the folders") { names().contains("Rome") }
        let model = CoreModel(testPlaces: BrowsePlaces(favorites: [], drives: []))
        let folders = names().enumerated().filter { ["Iceland", "Rome"].contains($0.element) }.map(\.offset)
        browse.pickRows(browse.state.version, IndexSet(folders), keep: false)
        browse.viewPicked()
        wait("together") { browse.viewing?.here == true && browse.state.rows > 6 }
        XCTAssertEqual(names().filter { ["Iceland", "Rome", "Fountain.jpg", "Geyser.jpg"].contains($0) }, ["Iceland", "Geyser.jpg", "Rome", "Fountain.jpg"])
        XCTAssertEqual((0..<browse.state.rows).map { browse.row($0).depth }.max(), 1)
        // A pane that has just been opened, as with a drop on Blaze.
        let view = NSHostingView(rootView: BrowsePane(model: model, browse: browse, room: 700, gap: nil).frame(height: 300))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 700, height: 300), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = view
        for _ in 0..<30 { work(); browse.refresh(); RunLoop.main.run(until: Date().addingTimeInterval(0.01)) }
        view.layoutSubtreeIfNeeded()
        let list = try XCTUnwrap(self.table(in: view).first { $0.numberOfRows == browse.state.rows })
        let sight = BrowseHold.sight(try XCTUnwrap(list.enclosingScrollView))
        XCTAssertGreaterThanOrEqual(list.rect(ofRow: 0).minY, sight.minY - 1, "Iceland's row is in sight")
    }

    /// Edit > Redo is for text that has one. It could always be chosen and did nothing (Fabio, 2026-12-30).
    func testRedoIsOnlyForText() throws {
        let redo = NSMenuItem(title: "Redo", action: Selector(("redo:")), keyEquivalent: "z")
        MenuBar.nameRedo(redo, nil)
        XCTAssertFalse(redo.isEnabled, "nobody types")
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 200, height: 100), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let text = NSTextView(frame: NSRect(x: 0, y: 0, width: 200, height: 100))
        text.allowsUndo = true
        window.contentView = text
        window.makeFirstResponder(text)
        text.insertText("Norway", replacementRange: NSRange(location: 0, length: 0))
        text.breakUndoCoalescing()
        MenuBar.nameRedo(redo, text)
        XCTAssertFalse(redo.isEnabled, "nothing has been undone yet")
        text.undoManager?.undo()
        MenuBar.nameRedo(redo, text)
        XCTAssertTrue(redo.isEnabled)
        MenuBar.nameRedo(redo, nil)
        XCTAssertFalse(redo.isEnabled)
        XCTAssertEqual(redo.title, "Redo")
    }

    /// A song's card keeps what it says when its drive goes and the window gets another size, which has its picture made again (Fabio, 2026-12-30).
    func testASongKeepsItsCard() throws {
        let (songs, away) = (root.appending(path: "Songs"), root.appending(path: "away"))
        try FileManager.default.createDirectory(at: songs, withIntermediateDirectories: true)
        func word(_ n: Int, _ bytes: Int) -> Data { Data((0..<bytes).map { UInt8(n >> (8 * $0) & 255) }) }
        let sound = Data(count: 8000 * 2 * 3)
        var wav = Data("RIFF".utf8) + word(36 + sound.count, 4)
        wav += Data("WAVEfmt ".utf8) + word(16, 4)
        for (n, bytes) in [(1, 2), (1, 2), (8000, 4), (16000, 4), (2, 2), (16, 2)] { wav += word(n, bytes) }
        wav += Data("data".utf8) + word(sound.count, 4)
        wav += sound
        for name in ["one.wav", "two.wav"] { try wav.write(to: songs.appending(path: name)) }
        func card() -> [String] { core.song_card().map { $0.as_str().toString() } }
        browse.openPlace(songs.path)
        // A build without the video backend (`build-swift-host.sh --no-ffvideo`) knows no songs, and the folder is empty for it. There's
        // no card to test then, and "never: the song" after thirty seconds said nothing about the card (2026-12-31).
        // Five seconds for the first song to be the one on screen: a build that knows songs has it at once. (Asking Browse's list for rows
        // skipped the test in every build: this test never shows the list.)
        let asked = Date()
        while core.current_file_name().toString().isEmpty, Date().timeIntervalSince(asked) < 5 {
            work()
            browse.refresh()
            RunLoop.main.run(until: Date().addingTimeInterval(0.005))
        }
        try XCTSkipIf(core.current_file_name().toString().isEmpty, "this build knows no songs: it was made with --no-ffvideo")
        wait("the song") { core.current_file_name().toString() == "one.wav" && card().contains("Duration") }
        let whole = card()
        XCTAssertTrue(whole.contains("Size"), "\(whole)")
        for _ in 0..<60 { wait("a moment") { true } }
        try FileManager.default.moveItem(at: songs, to: away)
        for i in 0..<120 {
            if i % 40 == 0 { core.resized(UInt32(900 + i), 700, 2) }
            wait("a moment") { true }
            XCTAssertEqual(card(), whole, "after \(i)")
        }
        try FileManager.default.moveItem(at: away, to: songs)
        for i in 0..<40 {
            if i == 10 { core.resized(1000, 700, 2) }
            wait("a moment") { true }
            XCTAssertEqual(card(), whole, "and with its folder again, \(i)")
        }
    }

    /// How long the window's own thread is kept busy at a time by a folder with thousands of folders in the sidebar (task #394). BLAZE_MANY_FOLDERS=7000.
    func testManyFoldersInTheSidebar() throws {
        guard let many = ProcessInfo.processInfo.environment["BLAZE_MANY_FOLDERS"].flatMap(Int.init) else { throw XCTSkip("only on request") }
        for i in 0..<many { try FileManager.default.createDirectory(at: root.appending(path: "Many/folder \(i)/in"), withIntermediateDirectories: true) }
        let model = CoreModel(testPlaces: BrowsePlaces(favorites: [], drives: []))
        browse.listWidth = 400
        browse.treeWidth = 200
        open("Iceland")
        let view = NSHostingView(rootView: BrowsePane(model: model, browse: browse, room: 900, gap: nil).frame(height: 700))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 900, height: 700), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = view
        func turns(_ what: String, for seconds: Double) {
            var (times, coreTimes) = ([Double](), [Double]())
            let end = Date().addingTimeInterval(seconds)
            while Date() < end {
                let from = CFAbsoluteTimeGetCurrent()
                work()
                let mid = CFAbsoluteTimeGetCurrent()
                browse.refresh()
                RunLoop.main.run(until: Date())
                view.layoutSubtreeIfNeeded()
                times.append((CFAbsoluteTimeGetCurrent() - from) * 1000)
                coreTimes.append((mid - from) * 1000)
                Thread.sleep(forTimeInterval: 0.004)
            }
            let slow = times.filter { $0 > 16 }
            print(String(format: "LOOK %@: rows %d, longest %.0f ms (core %.0f), over 16 ms: %d, together %.0f ms", what, browse.treeCount, times.max()!, coreTimes.max()!, slow.count, slow.reduce(0, +)))
        }
        turns("before", for: 1)
        core.browse_to(root.appending(path: "Many").path)
        turns("the folder is listed", for: 3)
        func row(_ name: String) -> BrowseTreeRow? { (0..<browse.treeCount).map { browse.treeRow($0) }.first { $0.name == name } }
        for i in [3, 5000 % many, 6000 % many] {
            guard let r = row("folder \(i)") else { print("LOOK no row for", i); continue }
            browse.toggleTree(r)
            turns("folder \(i) opened in the tree", for: 1.5)
        }
        core.browse_to(root.appending(path: "Many/folder 40").path)
        turns("into one of them", for: 1.5)
    }

    /// The edge between Browse and the photo, and the sidebar's: from 4 points inside to 8 outside, every press there moves it, at any height, and the pointer says
    /// so with every move (the owner, 2026-12-30: "half the time I can't grab it").
    func testTheEdgesAreGrabbedEveryTime() throws {
        open("Iceland")
        wait("the tree") { browse.treeCount > 2 }
        let model = CoreModel(testPlaces: BrowsePlaces(favorites: [], drives: []))
        browse.listWidth = 400
        browse.treeWidth = 200
        let view = NSHostingView(rootView: BrowsePane(model: model, browse: browse, room: 900, gap: nil).frame(height: 420).frame(width: 1000, alignment: .leading))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1000, height: 420), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = view
        func settle() {
            for _ in 0..<10 {
                core.tick()
                browse.refresh()
                RunLoop.main.run(until: Date().addingTimeInterval(0.005))
            }
            view.layoutSubtreeIfNeeded()
        }
        settle()
        func all(_ v: NSView) -> [ResizeEdge] { (v as? ResizeEdge).map { [$0] } ?? v.subviews.flatMap(all) }
        func edges() -> [ResizeEdge] { all(view).sorted { $0.convert($0.bounds, to: nil).minX < $1.convert($1.bounds, to: nil).minX } }
        XCTAssertEqual(edges().count, 2)
        func event(_ type: NSEvent.EventType, _ x: CGFloat, _ y: CGFloat) throws -> NSEvent {
            try XCTUnwrap(
                NSEvent.mouseEvent(
                    with: type, location: NSPoint(x: x, y: y), modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber, context: nil, eventNumber: 0,
                    clickCount: 1, pressure: 1))
        }
        for (i, name) in ["the sidebar's", "Browse's"].enumerated() {
            let width = { i == 0 ? self.browse.treeWidth : self.browse.listWidth }
            for by in stride(from: CGFloat(-12), through: 12, by: 1) {
                let edge = edges()[i]
                // Where the line is, by the widths.
                let line = edge.convert(edge.bounds, to: nil).minX + ResizeEdge.inside
                let (x, y) = (line + by + 0.5, by.truncatingRemainder(dividingBy: 2) == 0 ? CGFloat(20) : 300)
                let there = by >= -4 && by < 8
                XCTAssertEqual(edge.takes(try event(.mouseMoved, x, y)), there, "\(name) edge, \(by) points from it")
                XCTAssertEqual(browse.pointerIsAtAnEdge, false, "that's the other model's")
                XCTAssertEqual(model.desiredCursor == .resizeLeftRight, there)
                let was = width()
                XCTAssertEqual(edge.takes(try event(.leftMouseDown, x, y)), there)
                XCTAssertEqual(edge.takes(try event(.leftMouseDragged, x + 9, y + 200)), there, "wherever the pointer goes now")
                XCTAssertEqual(edge.takes(try event(.leftMouseUp, x + 9, y + 200)), there)
                XCTAssertEqual(width(), was + (there ? 9 : 0), accuracy: 0.5, "\(name) edge, \(by) points from it")
                settle()
                if there { i == 0 ? (browse.treeWidth = was) : (browse.listWidth = was) }
                settle()
            }
        }
        // The line itself is where the pane ends.
        let last = edges()[1]
        XCTAssertEqual(last.convert(last.bounds, to: nil).minX + ResizeEdge.inside, 200 + 1 + 400, accuracy: 1)
        // No narrower than it may be, and nothing that began elsewhere.
        let x = last.convert(last.bounds, to: nil).midX
        XCTAssertFalse(last.takes(try event(.leftMouseDragged, x, 100)))
        XCTAssertTrue(last.takes(try event(.leftMouseDown, x, 100)))
        XCTAssertTrue(last.takes(try event(.leftMouseDragged, 5, 100)))
        XCTAssertTrue(last.takes(try event(.leftMouseUp, 5, 100)))
        settle()
        XCTAssertEqual(edges().count, 1, "that far, the sidebar goes")
        let strip = try XCTUnwrap(edges().last)
        XCTAssertEqual(strip.convert(strip.bounds, to: nil).minX + ResizeEdge.inside, BrowsePane.leastList, accuracy: 1)
    }

    /// The row of what's viewed together comes in above the part of the sidebar that scrolls. Whoever has scrolled down there still sees the same rows in the
    /// same place, and whoever is at the top sees the top (the owner, 2026-12-30: "it could also be annoying to scroll it on behalf of the user").
    func testTheRowOfWhatsViewedTogetherMovesNothing() throws {
        open("Iceland")
        wait("the tree") { browse.treeCount > 2 }
        let model = CoreModel(testPlaces: BrowsePlaces(favorites: [], drives: []))
        let view = NSHostingView(rootView: BrowsePane(model: model, browse: browse, room: 760, gap: nil).frame(height: 230))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 760, height: 230), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = view
        func settle() {
            for _ in 0..<20 {
                core.tick()
                browse.refresh()
                RunLoop.main.run(until: Date().addingTimeInterval(0.005))
            }
            view.layoutSubtreeIfNeeded()
        }
        settle()
        func find(_ v: NSView) -> BrowseSideScroll? { v as? BrowseSideScroll ?? v.subviews.lazy.compactMap(find).first }
        let scroll = try XCTUnwrap(find(view))
        let table = try XCTUnwrap(scroll.documentView as? NSTableView)
        /// Where a row is in the window.
        func place(_ row: Int) -> CGFloat { table.convert(table.rect(ofRow: row), to: nil).maxY }
        func viewTwo() {
            let files = (0..<browse.state.rows).filter { !browse.row($0).isFolder }
            browse.pickRows(browse.state.version, [files[0], files[2]], keep: false)
            browse.viewPicked()
            wait("those two") { browse.viewing?.here == true && browse.state.rows == 2 }
            settle()
        }
        XCTAssertGreaterThan(table.frame.height, scroll.frame.height + 100, "there's something to scroll")
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 40))
        let (before, height) = (place(5), scroll.frame.height)
        viewTwo()
        XCTAssertEqual(scroll.frame.height, height - BrowsePinnedRows.height(1), accuracy: 0.5)
        XCTAssertEqual(place(5), before, accuracy: 0.5, "it hasn't moved")
        browse.closeViewing()
        wait("the folder") { browse.viewing == nil && browse.state.rows > 2 }
        settle()
        XCTAssertEqual(place(5), before, accuracy: 0.5, "and again")
        // The first check brings a row, too, and what's viewed together one above it. (The owner, 2026-12-31.)
        let photo = try XCTUnwrap((0..<browse.state.rows).first { !browse.row($0).isFolder })
        XCTAssertTrue(core.browse_check(browse.state.version, UInt(photo), false))
        settle()
        XCTAssertEqual(scroll.frame.height, height - BrowsePinnedRows.height(1), accuracy: 0.5)
        XCTAssertEqual(place(5), before, accuracy: 0.5, "with the checked files")
        viewTwo()
        XCTAssertEqual(scroll.frame.height, height - BrowsePinnedRows.height(2), accuracy: 0.5)
        XCTAssertEqual(place(5), before, accuracy: 0.5, "with both")
        browse.closeViewing()
        wait("the folder") { browse.viewing == nil && browse.state.rows > 2 }
        browse.uncheckAll()
        settle()
        XCTAssertEqual(place(5), before, accuracy: 0.5, "with neither")
        // From the top it stays at the top.
        scroll.contentView.scroll(to: .zero)
        viewTwo()
        XCTAssertEqual(scroll.contentView.bounds.minY, 0)
    }

    /// The checked files have a row above the part of the sidebar that scrolls, below what's viewed together, and only while something is checked (the owner, 2026-12-31).
    /// It leads to a list of their own from every folder. Its x takes all checks away without asking, and Undo brings them back, and the row with them.
    func testTheCheckedFilesHaveARowAboveTheSidebar() throws {
        func rows() -> Int { BrowsePinnedRows.count(viewing: browse.viewing, checked: browse.checkedFiles) }
        open("Iceland")
        XCTAssertEqual(rows(), 0, "nothing is checked, so there's no row")
        // One here and one in Rome.
        let first = try XCTUnwrap(names().firstIndex(of: "Geyser.jpg"))
        XCTAssertTrue(core.browse_check(browse.state.version, UInt(first), false))
        browse.refresh()
        XCTAssertEqual(rows(), 1)
        XCTAssertEqual(BrowsePane.count(browse.state), "6 items, 1 checked")
        open("Rome")
        XCTAssertTrue(core.browse_check(browse.state.version, 0, false))
        browse.refresh()
        XCTAssertEqual([rows(), browse.checkedFiles.count], [1, 2])

        browse.showChecked()
        wait("the checked files") { browse.checkedFiles.here && browse.state.rows == 2 }
        XCTAssertEqual(names(), ["Geyser.jpg", "Fountain.jpg"])
        XCTAssertEqual([browse.state.title, browse.state.opens], ["Checked", "View 2 Files"])
        XCTAssertEqual(browse.checkedFiles.folders, 2)
        XCTAssertEqual(BrowsePane.count(browse.state, listsChecked: true), "2 items")
        browse.pickRows(browse.state.version, [0, 1], keep: false)
        XCTAssertEqual(BrowsePane.count(browse.state, listsChecked: true), "2 items, 2 selected")
        XCTAssertEqual(browse.toCheck.files, 2)
        XCTAssertTrue(browse.toCheck.checked)

        // The x, while they're listed: the list stays, so that Undo brings them back in place.
        browse.uncheckAll()
        wait("nothing") { browse.state.rows == 0 && browse.checkedFiles.count == 0 }
        XCTAssertEqual(rows(), 0)
        XCTAssertTrue(browse.state.trouble.hasPrefix("Nothing is checked"), browse.state.trouble)
        XCTAssertEqual(core.menu_state().undo_label.toString(), "Undo Uncheck All")
        core.menu_action("undo")
        wait("back") { browse.checkedFiles.count == 2 && browse.state.rows == 2 }
        XCTAssertEqual(rows(), 1)
        browse.back()
        wait("Rome") { BrowsePane.title(browse.state) == "Rome" }
        XCTAssertFalse(browse.checkedFiles.here)

        XCTAssertEqual(BrowseMenu.checkTitle(1, checked: false), "Check")
        XCTAssertEqual(BrowseMenu.checkTitle(12, checked: false), "Check 12 Files")
        XCTAssertEqual(BrowseMenu.checkTitle(12, checked: true), "Uncheck 12 Files")
        XCTAssertEqual(MenuBar.allTitle(rows: true, text: false), "Select All")
        XCTAssertEqual(MenuBar.allTitle(rows: false, text: false), "Check All")
    }

    /// Among files viewed together from several folders the list says which folder each is from, in a column that's there
    /// by itself and goes first when there's little room. With one folder it would say nothing, and it isn't there.
    func testTheFolderColumnIsThereAmongFilesFromSeveralFolders() throws {
        try picture(4).write(to: root.appending(path: "Iceland/Day 2/Ice cave.jpg"))
        open("Iceland")
        let forget = { UserDefaults.standard.removeObject(forKey: "BrowseColumns") }
        forget()
        defer { forget() }
        let (list, table, _) = try aList()
        func shown() -> [String] { table.tableColumns.filter { !$0.isHidden }.map(\.title) }
        let folder = { table.tableColumn(withIdentifier: .init("folder")) }
        XCTAssertNil(folder(), "the table has none at all until it's needed")
        XCTAssertEqual(shown(), ["Name", "Date Modified", "Size"])

        // Two files of one folder: no column.
        let files = (0..<browse.state.rows).filter { !browse.row($0).isFolder }
        browse.pickRows(browse.state.version, [files[0], files[1]], keep: false)
        browse.viewPicked()
        wait("just those") { browse.state.rows == 2 && browse.viewing?.here == true }
        list.show(browse.state, width: 400)
        XCTAssertEqual(browse.viewing?.folders, 1)
        XCTAssertNil(folder())
        browse.closeViewing()
        wait("the folder") { browse.viewing == nil && browse.state.rows > 2 }

        // One from the folder and one from a folder inside it.
        browse.setOpen(BrowseAt(row: 0, version: browse.state.version), true)
        wait("Day 2 is open") { names().starts(with: ["Day 2", "Ice cave.jpg"]) }
        browse.pickRows(browse.state.version, [1, 2], keep: false)
        browse.viewPicked()
        wait("those two") { browse.state.rows == 2 && browse.viewing?.here == true }
        XCTAssertEqual(browse.viewing?.folders, 2)
        list.show(browse.state, width: 480)
        XCTAssertEqual(shown(), ["Name", "Folder", "Date Modified", "Size"])
        list.show(browse.state, width: 400)
        XCTAssertEqual(shown(), ["Name", "Folder", "Size"], "it takes its room before the others")
        let column = table.column(withIdentifier: .init("folder"))
        let said = (0..<2).map { (table.view(atColumn: column, row: $0, makeIfNecessary: true) as? NSTableCellView)?.textField?.stringValue }
        XCTAssertEqual(Set(said), ["Day 2", "Iceland"], "every file says its folder, the first one, too")
        // With little room it's the one that stays.
        list.show(browse.state, width: 250)
        XCTAssertEqual(shown(), ["Name", "Folder"])
        // Nothing of it is kept for everywhere else.
        XCTAssertNil(UserDefaults.standard.stringArray(forKey: "BrowseColumns"))
        browse.back()
        wait("the folder again") { browse.viewing?.here == false }
        list.show(browse.state, width: 400)
        XCTAssertNil(folder())
        XCTAssertEqual(shown(), ["Name", "Date Modified", "Size"])
    }

    /// Edit > Paste is about files while Browse has the keys and nobody is typing: it means what Command-V means there,
    /// and the core asks for the clipboard's files. In a field it stays the text's, and by the photo it's nobody's.
    func testPasteInTheMenuIsAboutFilesWhileBrowseHasTheKeys() throws {
        open("Iceland")
        core.browse_take_keys(true)
        browse.refresh()
        XCTAssertTrue(browse.state.hasKeys)
        XCTAssertEqual(MenuBar.pasteGoes(typing: false, browse: browse.state), .files)
        XCTAssertEqual(MenuBar.pasteGoes(typing: true, browse: browse.state), .text, "a name or a filter is being typed")
        browse.pasteByKey()
        XCTAssertEqual(pasteAsked, [false], "the core asks for the files, to copy them")

        core.browse_take_keys(false)
        browse.refresh()
        XCTAssertEqual(MenuBar.pasteGoes(typing: false, browse: browse.state), .text, "by the photo")
        browse.pasteByKey()
        XCTAssertEqual(pasteAsked, [false], "and Command-V means no files there")
        var hidden = browse.state
        (hidden.visible, hidden.hasKeys) = (false, true)
        XCTAssertEqual(MenuBar.pasteGoes(typing: false, browse: hidden), .text, "Browse isn't there")
    }

    // MARK: What Browse remembers

    /// How wide the sidebar and the list are is how somebody has set the pane up: both come back with the next start. A
    /// width no pane can have isn't taken, and a model that's given nowhere to keep them writes nothing.
    func testTheWidthsComeBack() throws {
        let name = "blaze-browse-test-\(UUID().uuidString)"
        let kept = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { kept.removePersistentDomain(forName: name) }
        let first = BrowseModel(core: core, on: true, kept: kept) {}
        XCTAssertEqual([first.treeWidth, first.listWidth], [160, 340], "the usual ones")
        XCTAssertNil(kept.object(forKey: BrowseModel.listKey), "nothing is written for a width nobody has changed")
        first.treeWidth = 212
        first.listWidth = 478
        let second = BrowseModel(core: core, on: true, kept: kept) {}
        XCTAssertEqual([second.treeWidth, second.listWidth], [212, 478])

        kept.set(Double.nan, forKey: BrowseModel.treeKey)
        kept.set(1e9, forKey: BrowseModel.listKey)
        let third = BrowseModel(core: core, on: true, kept: kept) {}
        XCTAssertEqual([third.treeWidth, third.listWidth], [160, 340], "a width no pane can have")
        kept.set("wide", forKey: BrowseModel.listKey)
        XCTAssertEqual(BrowseModel(core: core, on: true, kept: kept) {}.listWidth, 340)

        // The tests' own model keeps nothing anywhere.
        browse.listWidth = 401
        XCTAssertNil(UserDefaults.standard.object(forKey: BrowseModel.listKey))
    }

    /// Without the sidebar the pane can be a strip of thumbnails. It's as narrow after the next start: what's kept is what the list has beside the sidebar's room, and that may be
    /// next to nothing, or less. It was taken for a width no pane can have, and Browse came back more than twice as wide (Giz, 2026-12-31).
    func testANarrowStripComesBack() throws {
        let name = "blaze-browse-test-\(UUID().uuidString)"
        let kept = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { kept.removePersistentDomain(forName: name) }
        func pane(_ model: BrowseModel) -> (tree: CGFloat?, list: CGFloat, extra: CGFloat) {
            BrowsePane.widths(room: 800, treeWidth: model.treeWidth, listWidth: model.listWidth, something: true, sidebar: false)
        }
        for sidebar in [140.62, 160, 330] as [CGFloat] {
            let first = BrowseModel(core: core, on: true, kept: kept) {}
            first.treeWidth = sidebar
            // As the divider says it, dragged as far to the left as it goes.
            first.chooseList(BrowsePane.leastList - pane(first).extra, past: false)
            XCTAssertEqual(pane(first).list, BrowsePane.leastList, accuracy: 0.01)
            XCTAssertEqual(pane(BrowseModel(core: core, on: true, kept: kept) {}).list, BrowsePane.leastList, accuracy: 0.01, "sidebar \(sidebar)")
        }
    }

    // MARK: Where the viewer is (task #260)

    /// The bar as it's drawn at this width, and how high it comes out.
    private func drawn(_ bar: (CGFloat) -> BrowseBar, width: CGFloat) throws -> (picture: Data, height: CGFloat) {
        let view = NSHostingView(rootView: bar(width).frame(width: width))
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: width, height: 160), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.appearance = NSAppearance(named: .aqua)
        window.contentView = view
        view.frame.size = view.fittingSize
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        view.layoutSubtreeIfNeeded()
        let rep = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: rep)
        return (try XCTUnwrap(rep.tiffRepresentation), view.fittingSize.height)
    }

    /// Go to Viewed and View have their words wherever both fit: beside the filter, or in a line of their own. In a pane too narrow for that the first one is its
    /// eye alone, and View keeps its words (the owner, 2026-12-30). A click on a row changes both, and the bar is as high after it as before, or the list would move
    /// under the pointer.
    func testTheButtonsOfTheBarHaveTheirWords() throws {
        open("Iceland")
        func bar(_ tip: String, _ opens: String = "View Folder") -> (CGFloat) -> BrowseBar {
            var now = browse.state
            (now.opens, now.canView) = (opens, true)
            return { [browse] in BrowseBar(browse: browse!, state: now, viewing: nil, viewedTip: tip, width: $0) }
        }
        BrowseGlass.isDrawn = false
        defer { BrowseGlass.isDrawn = true }
        let tip = "Go to “Geyser.jpg”, which is in the viewer"
        XCTAssertEqual(browse.goToViewed, "Go to Viewed")
        let words = { (text: String) in (text as NSString).size(withAttributes: [.font: NSFont.systemFont(ofSize: 13)]).width }
        XCTAssertLessThanOrEqual(words(browse.goToViewed), BrowseBar.toViewed)
        XCTAssertLessThanOrEqual(words("View 12 Folders"), BrowseBar.usualWords)
        XCTAssertLessThanOrEqual(BrowseBar.inLine, 465, "the usual width has them beside the filter, in a small window as well")
        // However little room there is, neither gets narrower than its words: at the usual width one was drawn over the other.
        func least(_ view: some View) -> CGFloat { NSHostingController(rootView: view).sizeThatFits(in: CGSize(width: 1, height: BrowsePane.bar)).width }
        let usual = bar(tip, "View 12 Folders")(501)
        XCTAssertEqual(least(usual.toViewed(eyeAlone: false)), BrowseBar.around + words(browse.goToViewed), accuracy: 8)
        XCTAssertEqual(least(usual.loads(tight: false)), BrowseBar.around + words("View 12 Folders"), accuracy: 8)
        XCTAssertEqual(least(usual.toViewed(eyeAlone: true)), BrowsePane.bar, accuracy: 1)
        let lines = { (n: CGFloat) in n * BrowsePane.bar + (n - 1) * 6 + 16 }
        for (width, high) in [(660, 2), (501, 2), (BrowseBar.inLine - 1, 3), (330, 3), (BrowseBar.sideBySide - 1, 3), (BrowsePane.leastList, 3)] as [(CGFloat, CGFloat)] {
            let with = try drawn(bar(tip), width: width)
            XCTAssertEqual(with.picture, try drawn(bar(tip), width: width).picture, "the same twice, or the rest says nothing (\(width))")
            XCTAssertNotEqual(with.picture, try drawn(bar(""), width: width).picture, "the button is there at \(width)")
            XCTAssertNotEqual(with.picture, try drawn(bar(tip, "View 3 Files"), width: width).picture, "the other one's words at \(width)")
            for other in [bar(""), bar(tip, "View 12 Folders"), bar(tip, "View 1,234 Files")] {
                XCTAssertEqual(try drawn(other, width: width).height, lines(high), accuracy: 1, "\(width)")
            }
            if let shots = ProcessInfo.processInfo.environment["BLAZE_BROWSE_SHOTS"] {
                try with.picture.write(to: URL(fileURLWithPath: shots).appending(path: "viewed-\(Int(width)).tiff"))
            }
            // Nothing sticks out of the pane.
            let view = NSHostingView(rootView: bar(tip, "View 12 Folders")(width))
            XCTAssertLessThanOrEqual(view.fittingSize.width, width + 0.5, "\(width)")
        }
    }

    // MARK: The address bar (task #380)

    /// The folder somebody is in always stays, and the nearest ones before those that are far.
    func testWhatDoesntFitIsBehindTheEllipsis() {
        var path = ""
        let steps = ["Macintosh HD", "Users", "me", "Pictures", "Trips", "Iceland"].map { name in
            path = path.isEmpty ? "/" : (path as NSString).appendingPathComponent(name)
            return BrowseStep(name: name, path: path, opens: name != "Iceland", isArchive: false)
        }
        let names = BrowseAddress.pieces(steps)
        XCTAssertEqual(names.map(\.name), ["Users", "me", "Pictures", "Trips", "Iceland"], "the drive is the first slash")
        XCTAssertEqual(names.map { $0.chevron == nil }, [true, false, false, false, false])
        for (one, next) in zip(names, names.dropFirst()) {
            XCTAssertEqual(next.at - (one.at + one.width), 10, accuracy: 0.6, "between \(one.name) and \(next.name)")
        }
        XCTAssertEqual(BrowseAddress.pieces([steps[0]]).map(\.name), ["Macintosh HD"], "a slash alone would say little")
        XCTAssertEqual(BrowseAddress.hidden(names, into: 900), 0)
        XCTAssertEqual(BrowseAddress.hidden(names, into: 10), 4)
        XCTAssertEqual(BrowseAddress.hidden([], into: 100), 0)
        var last = names.count
        for width in stride(from: 40 as CGFloat, through: 900, by: 5) {
            let hidden = BrowseAddress.hidden(names, into: width)
            XCTAssertLessThanOrEqual(hidden, last, "more room never shows less (\(width))")
            last = hidden
        }
    }

    /// The names lead up. A click beside them, or Shift-Command-G, makes a field of them, with the folders that fit below it.
    func testTheAddressBar() throws {
        open("Iceland")
        XCTAssertEqual(browse.steps.last?.name, "Iceland")
        XCTAssertEqual(browse.steps.first?.path, "/")
        XCTAssertEqual(browse.steps.first?.name, "Macintosh HD", "what its button says")
        XCTAssertFalse(browse.steps.last!.opens)
        let above = try XCTUnwrap(browse.steps.dropLast().last)
        XCTAssertTrue(above.opens)
        browse.goAbove(above.path)
        wait("the folder above") { browse.state.folder == above.path }
        XCTAssertEqual(browse.steps.last?.path, above.path)
        browse.back()
        wait("back") { BrowsePane.title(browse.state) == "Iceland" }

        // In a window: the field has the keys and the whole path selected.
        let bar = { [browse] in BrowseBar(browse: browse!, state: browse!.state, viewing: nil, viewedTip: "", width: 501) }
        let view = NSHostingView(rootView: bar().frame(width: 501, height: 400, alignment: .top).background(.white))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 501, height: 400), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.appearance = NSAppearance(named: .aqua)
        window.contentView = view
        func settle() {
            for _ in 0..<20 {
                core.tick()
                browse.refresh()
                RunLoop.main.run(until: Date().addingTimeInterval(0.005))
            }
            view.layoutSubtreeIfNeeded()
        }
        func field() -> NSTextField? {
            func find(_ v: NSView) -> NSTextField? {
                (v as? NSTextField).flatMap { $0.accessibilityLabel() == "Path" ? $0 : nil } ?? v.subviews.lazy.compactMap(find).first
            }
            return find(view)
        }
        settle()
        XCTAssertNil(field())
        core.menu_action("go_to_folder")
        settle()
        let typing = try XCTUnwrap(field())
        let editor = try XCTUnwrap(typing.currentEditor() as? NSTextView)
        XCTAssertEqual(typing.stringValue, browse.state.folder)
        XCTAssertEqual(editor.selectedRange().length, (browse.state.folder as NSString).length, "all of it, so that typing replaces it")
        let trips = (browse.state.folder as NSString).deletingLastPathComponent + "/"
        editor.insertText(trips + "Ro", replacementRange: editor.selectedRange())
        wait("an offer") { browse.address.offers == ["Rome"] }
        XCTAssertEqual(browse.address.chosen, 0)
        editor.doCommand(by: #selector(NSResponder.insertTab(_:)))
        XCTAssertEqual(typing.currentEditor()?.string, trips + "Rome/")
        editor.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        wait("Rome") { BrowsePane.title(browse.state) == "Rome" && !browse.address.open }
        settle()
        XCTAssertNil(field(), "the names are back")

        // Not a letter moves when the names become a field: only the frame, the caret and the selection are new.
        browse.openAddress()
        settle()
        let its = try XCTUnwrap(field())
        let line: CGRect = its.convert(its.bounds, to: view).insetBy(dx: -1, dy: 0) // the hosting view counts from the top
        browse.closeAddress()
        settle()
        func text() throws -> ClosedRange<Int> {
            field()?.currentEditor()?.selectedRange = NSRange(location: 0, length: 0)
            (field()?.currentEditor() as? NSTextView)?.insertionPointColor = .clear
            settle()
            let picture = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
            view.cacheDisplay(in: view.bounds, to: picture)
            let scale = picture.pixelsWide / Int(view.bounds.width)
            let ground = try XCTUnwrap(picture.colorAt(x: Int(line.minX) * scale, y: Int(line.midY) * scale)?.usingColorSpace(.deviceRGB))
            let isInk = { (x: Int, y: Int) -> Bool in
                guard let c = picture.colorAt(x: x, y: y)?.usingColorSpace(.deviceRGB) else { return false }
                return abs(c.brightnessComponent * c.alphaComponent - ground.brightnessComponent * ground.alphaComponent) > 0.12
            }
            let across = Int(line.minX + 1) * scale..<Int(line.maxX - 1) * scale
            let down = Int(line.midY - 4) * scale..<Int(line.midY + 4) * scale // not the round corners
            let columns = across.filter { x in down.contains { y in isInk(x, y) } }
            if let shots = ProcessInfo.processInfo.environment["BLAZE_BROWSE_SHOTS"] {
                let name = (browse.address.open ? "address-field" : "address-names") + (browse.state.folder.count < 20 ? "-short" : "")
                try picture.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: shots).appending(path: name + ".png"))
            }
            return try XCTUnwrap(columns.first)...XCTUnwrap(columns.last)
        }
        /// It's as it stays from its very first picture: in between the names jumped (the owner, 2027-01-01).
        func opensAtOnce() throws {
            browse.openAddress()
            view.needsLayout = true
            view.layoutSubtreeIfNeeded()
            let new = try XCTUnwrap(field(), "no turn of the run loop has gone by")
            let editor = try XCTUnwrap(new.currentEditor() as? NSTextView)
            XCTAssertEqual(editor.selectedRange(), NSRange(location: 0, length: (new.stringValue as NSString).length))
            let line = try XCTUnwrap(editor.textStorage)
            XCTAssertEqual(line.size().width, BrowseAddress.spaced(line.string).size().width, accuracy: 0.01, "the room beside the slashes")
            let (at, wide) = (editor.visibleRect, editor.frame.width)
            settle()
            XCTAssertEqual(editor.visibleRect, at)
            XCTAssertEqual(editor.frame.width, wide)
        }
        // Too long for the bar: both show its end.
        let names = try text()
        try opensAtOnce()
        let typed = try text()
        XCTAssertLessThanOrEqual(abs(names.upperBound - typed.upperBound), 2, "the last letter: \(names) and \(typed)")
        browse.closeAddress()
        // One that fits.
        let listed = browse.state.folder
        browse.goAbove("/private/tmp")
        wait("a short path") { browse.state.folder == "/private/tmp" }
        settle()
        let short = try text()
        try opensAtOnce()
        let shortTyped = try text()
        let itsCoordinator = try XCTUnwrap(field()?.delegate as? BrowseAddressField.Coordinator)
        XCTAssertTrue(itsCoordinator.watches, "a click elsewhere is noticed with a short path, too")
        // The field has the first slash before it.
        let slash = Int((BrowseAddress.spaced("/").size().width * CGFloat(try XCTUnwrap(view.window?.backingScaleFactor))).rounded())
        XCTAssertLessThanOrEqual(abs(short.lowerBound - shortTyped.lowerBound - slash), 2, "the first letter: \(short) and \(shortTyped)")
        XCTAssertLessThanOrEqual(abs(short.upperBound - shortTyped.upperBound), 1, "and the last one")
        browse.closeAddress()
        browse.back()
        wait("back") { browse.state.folder == listed }
        settle()

        // A click elsewhere puts the names back, though nothing there takes the keyboard. One on the scroll bar doesn't.
        browse.openAddress()
        settle()
        let open = try XCTUnwrap(field() as? BrowseAddressText)
        let coordinator = try XCTUnwrap(open.delegate as? BrowseAddressField.Coordinator)
        let press = { (at: NSPoint) in
            let event = NSEvent.mouseEvent(
                with: .leftMouseDown, location: at, modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)
            coordinator.clicked(try XCTUnwrap(event), open)
        }
        try press(open.convert(NSPoint(x: open.bounds.midX, y: open.bounds.midY), to: nil))
        XCTAssertTrue(browse.address.open, "a click in the text is for the caret")
        browse.pointerIsAtAnEdge = true
        try press(NSPoint(x: 250, y: 40))
        XCTAssertTrue(browse.address.open)
        browse.pointerIsAtAnEdge = false
        try press(NSPoint(x: 250, y: 40))
        settle()
        XCTAssertFalse(browse.address.open)
        XCTAssertNil(field())
        XCTAssertFalse(coordinator.watches, "and nobody watches after it")

        // And whoever goes somewhere else isn't typing any more.
        browse.openAddress()
        settle()
        browse.back()
        wait("back") { BrowsePane.title(browse.state) == "Iceland" }
        XCTAssertFalse(browse.address.open)
        browse.forward()
        wait("forward") { BrowsePane.title(browse.state) == "Rome" }

        // Esc, and a path that leads nowhere.
        browse.openAddress()
        settle()
        let again = try XCTUnwrap(field()?.currentEditor() as? NSTextView)
        again.insertText("/nowhere/at/all", replacementRange: again.selectedRange())
        again.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        wait("it says so") { !browse.address.trouble.isEmpty }
        XCTAssertTrue(browse.address.open)
        again.doCommand(by: #selector(NSResponder.cancelOperation(_:)))
        settle()
        XCTAssertFalse(browse.address.open)
        XCTAssertEqual(BrowsePane.title(browse.state), "Rome")
    }

    /// The same with keys, through what stands before every key in the app: none of the letters reached the field, and Esc quit Blaze (Fabio, 2026-12-30).
    func testKeysAreTypedIntoTheAddress() throws {
        let model = CoreModel(testPlaces: BrowsePlaces(favorites: [], drives: []))
        let browse = model.browse
        func settle() {
            for _ in 0..<20 {
                model.pump()
                browse.refresh()
                RunLoop.main.run(until: Date().addingTimeInterval(0.005))
            }
        }
        browse.toggle()
        browse.openAddress()
        browse.addressTyped(root.path)
        browse.addressGo()
        for _ in 0..<100 where browse.state.reading || browse.address.open { settle() }
        XCTAssertEqual(URL(fileURLWithPath: browse.state.folder).lastPathComponent, root.lastPathComponent)
        let bar = BrowseBar(browse: browse, state: browse.state, viewing: nil, viewedTip: "", width: 501)
        let view = NSHostingView(rootView: bar.frame(width: 501, height: 400, alignment: .top))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 501, height: 400), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = view
        model.hostWindow = window
        browse.openAddress()
        settle()
        let editor = try XCTUnwrap(window.firstResponder as? NSTextView, "the field has the keys")
        XCTAssertTrue(editor.delegate is BrowseAddressText)
        func press(_ text: String, _ code: UInt16, _ flags: NSEvent.ModifierFlags = []) throws {
            for type in [NSEvent.EventType.keyDown, .keyUp] {
                let event = try XCTUnwrap(
                    NSEvent.keyEvent(
                        with: type, location: .zero, modifierFlags: flags, timestamp: 0, windowNumber: window.windowNumber, context: nil,
                        characters: text, charactersIgnoringModifiers: text, isARepeat: false, keyCode: code))
                XCTAssertTrue(event.window === window)
                if let left = model.forward(event) { window.sendEvent(left) }
            }
        }
        try press("/", 0x2C)
        try press("f", 0x03) // full screen, by the photo
        try press(" ", 0x31)
        XCTAssertEqual(editor.string, "/f ")
        try press("\u{7F}", 0x33) // the photo would go to the Trash
        XCTAssertEqual(editor.string, "/f")
        XCTAssertEqual(browse.address.text, "/f", "the core has heard of it")
        try press("\r", 0x24, .command)
        for _ in 0..<100 where browse.address.trouble.isEmpty { settle() }
        XCTAssertFalse(browse.address.trouble.isEmpty, "Command-Return tried to go there, and exported nothing")
        XCTAssertTrue(browse.address.open)
        try press("\u{1B}", 0x35)
        settle()
        XCTAssertFalse(browse.address.open, "Esc is the field's")

        // In the list, letters lead to a name, and beside the photo they're shortcuts.
        browse.openAddress()
        browse.addressTyped(root.path + "/Iceland")
        browse.addressGo()
        for _ in 0..<100 where browse.state.rows == 0 || browse.address.open { settle() }
        browse.takeKeys()
        XCTAssertTrue(browse.state.hasKeys)
        let last = browse.state.rows - 1
        let name = browse.row(last).name
        for letter in name.prefix(3) { try press(String(letter).lowercased(), 0x2E) }
        settle()
        XCTAssertEqual(browse.state.typed, "Go to “\(name.prefix(3).lowercased())”")
        XCTAssertTrue(browse.row(try XCTUnwrap(browse.state.focus)).name.lowercased().hasPrefix(name.prefix(3).lowercased()))
        try press("\u{F701}", 0x7D, [.numericPad, .function])
        settle()
        XCTAssertEqual(browse.state.typed, "", "an arrow is no letter")
        browse.toggle()
        XCTAssertFalse(browse.state.visible)
    }

    /// #385: beside the photo, the commands mean the checked files of other folders, too. So the bar below the thumbnails has the whole number and says so, and the
    /// panel's own count is that of its folder.
    func testTheCheckedFilesOfOtherFoldersCount() throws {
        let model = CoreModel(testPlaces: BrowsePlaces(favorites: [], drives: []))
        let browse = model.browse
        func until(_ what: String, _ done: () -> Bool) {
            let end = Date.now + 10
            while !done() {
                guard Date.now < end else { return XCTFail("waiting for \(what)") }
                model.pump()
                browse.refresh()
                RunLoop.main.run(until: .now + 0.005)
            }
        }
        func go(_ folder: String) {
            browse.openAddress()
            browse.addressTyped(root.appending(path: folder).path)
            browse.addressGo()
            until(folder) { !browse.address.open && !browse.state.reading && browse.state.folder.hasSuffix(folder) && browse.state.rows > 0 }
        }
        func file(_ n: Int) throws -> Int { try XCTUnwrap((0..<browse.state.rows).filter { !browse.row($0).isFolder }.dropFirst(n).first) }
        browse.toggle()
        go("Rome")
        let shown = try file(0)
        browse.click(shown)
        until("a photo") { browse.row(shown).here }
        browse.check(path: root.appending(path: "Rome/\(browse.row(shown).name)").path, near: shown)
        go("Iceland")
        for n in 0..<2 { browse.check(path: root.appending(path: "Iceland/\(browse.row(try file(n)).name)").path, near: try file(n)) }
        until("three checks") { model.selectedCount == 3 }
        XCTAssertEqual(browse.checkedFiles.count, 3)
        XCTAssertEqual(model.selectedInPanel, 1)
        XCTAssertEqual(model.selectedWords, "3 photos")
        XCTAssertEqual(model.selectedElsewhere, "2 in other folders")
        for width in [150, 190, 260] as [CGFloat] {
            let view = NSHostingView(
                rootView: SelectionFoot(model: model, oneLine: false).frame(width: width).background(Color(nsColor: .windowBackgroundColor)))
            view.frame = NSRect(origin: .zero, size: view.fittingSize)
            // The thumbnails above get what the panel reckons is left (`ThumbnailsPanel.chromeHeight`).
            XCTAssertLessThanOrEqual(view.fittingSize.height, width < 160 ? 110 : 98, "\(width)")
            XCTAssertGreaterThan(view.fittingSize.height, 86, "\(width)")
            guard let to = ProcessInfo.processInfo.environment["BLAZE_BROWSE_SHOTS"] else { continue }
            let window = NSWindow(contentRect: view.frame, styleMask: [.borderless], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.appearance = NSAppearance(named: .darkAqua)
            window.contentView = view
            RunLoop.main.run(until: .now + 0.1)
            let rep = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
            view.cacheDisplay(in: view.bounds, to: rep)
            try rep.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: to).appending(path: "foot-\(Int(width)).png"))
        }
        browse.uncheckAll()
        until("none") { model.selectedCount == 0 }
        XCTAssertEqual(model.selectedElsewhere, "")
        browse.toggle()
    }

    /// The folder the viewer is in has the eye in the sidebar's tree, at the row the core names, and nowhere else. Among
    /// files viewed together it's at their row instead. The button's name is the same folder's.
    func testTheEyeInTheTreeGoesWithTheViewer() throws {
        open("Rome")
        browse.click(0)
        wait("Rome's photo is in the viewer") { inViewer() == ["Fountain.jpg"] }
        open("Iceland")
        wait("Browse is somewhere else") { browse.viewedTip == "Go to “Fountain.jpg”, which is in the viewer" }
        XCTAssertEqual(browse.eyeInTree, root.appending(path: "Rome").path)

        let side = BrowseSidebar.Coordinator(browse)
        let scroll = side.make()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 200, height: 500), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scroll
        let table = try XCTUnwrap(scroll.documentView as? NSTableView)
        func show() {
            side.show(browse.state)
            scroll.layoutSubtreeIfNeeded()
        }
        /// What the rows with an eye are.
        func eyes() -> [String] {
            side.rows.indices.compactMap { i -> String? in
                guard eye(in: table.view(atColumn: 0, row: i, makeIfNecessary: true)) != nil else { return nil }
                return switch side.rows[i] {
                case .folder(let n): "tree: " + browse.treeRow(n).name
                case .place(let place, _): "place: " + place.name
                case .head, .pins, .connect: "a heading"
                }
            }
        }
        show()
        XCTAssertEqual(eyes(), ["tree: Rome"], "in the tree, and not at the favorite of the same name")

        // The viewer goes to another folder, and the eye with it.
        browse.click(1)
        wait("Iceland's photo is in the viewer") { browse.eyeInTree == root.appending(path: "Iceland").path }
        show()
        XCTAssertEqual(eyes(), ["tree: Iceland"])
        XCTAssertEqual(browse.viewedTip, "", "Browse is there: no button")

        // Files viewed together: they have a row of their own, above these.
        let files = (0..<browse.state.rows).filter { !browse.row($0).isFolder }
        browse.pickRows(browse.state.version, [files[0], files[2]], keep: false)
        browse.viewPicked()
        wait("just those") { browse.state.rows == 2 && browse.viewing?.here == true }
        show()
        XCTAssertEqual(eyes(), [], "none of the folders is what's in the viewer")
    }

    // MARK: How much is in a folder (task #365)

    /// A view of this kind somewhere in that one, if it's shown.
    private func shown(_ id: NSUserInterfaceItemIdentifier, in view: NSView?) -> NSTextField? {
        guard let view else { return nil }
        if view.identifier == id { return view.isHiddenOrHasHiddenAncestor ? nil : view as? NSTextField }
        return view.subviews.lazy.compactMap { self.shown(id, in: $0) }.first
    }

    private func aRow(_ name: String, folder: Bool = true, count: Int?) -> BrowseRow {
        BrowseRow(name: name, isFolder: folder, folder: "", checked: false, here: false, size: nil, modified: nil, count: count)
    }

    /// In the list a folder says how much is in it with a grey number at the end of its row, which stays whole while a
    /// long name is shortened. Nothing is drawn for a number that isn't known, 0 is drawn, and no name is laid out
    /// again when a number arrives. Where the column is narrow the number is small on the folder's icon instead.
    func testAFolderSaysHowMuchIsInIt() throws {
        let cell = BrowseNameCell()
        func lay(_ row: BrowseRow, _ counts: BrowseNameCell.Counts, width: CGFloat = 300) -> (name: NSRect, end: NSTextField?, icon: NSTextField?) {
            cell.frame = NSRect(x: 0, y: 0, width: width, height: 36)
            cell.show(row, nil, size: 30, counts: counts)
            cell.layoutSubtreeIfNeeded()
            return (cell.textField?.frame ?? .zero, shown(BrowseCount.atEndID, in: cell), shown(BrowseCount.onIconID, in: cell))
        }
        let long = "A folder whose name is far too long for a row of this width"

        // At the end of the row.
        let unknown = lay(aRow(long, count: nil), .atEnd)
        XCTAssertEqual(unknown.end?.stringValue, "", "nothing is drawn for what isn't known")
        XCTAssertNil(unknown.icon)
        let known = lay(aRow(long, count: 12), .atEnd)
        XCTAssertEqual(known.end?.stringValue, "12")
        XCTAssertEqual(known.end?.textColor, .secondaryLabelColor)
        XCTAssertEqual(known.name, unknown.name, "no name moves when its number arrives")
        let end = try XCTUnwrap(known.end)
        XCTAssertLessThanOrEqual(known.name.maxX, end.frame.minX, "the name ends before the number")
        XCTAssertEqual(end.frame.maxX, 297, accuracy: 2, "at the end of the row")
        XCTAssertGreaterThanOrEqual(end.frame.width, end.intrinsicContentSize.width, "the number is whole")
        XCTAssertEqual(lay(aRow(long, count: 0), .atEnd).end?.stringValue, "0", "0 is a number")
        let many = lay(aRow(long, count: 1_234_567), .atEnd)
        XCTAssertEqual(many.end?.stringValue, 1_234_567.formatted(), "with the separator of the Mac's region")
        XCTAssertGreaterThanOrEqual(try XCTUnwrap(many.end).frame.width, try XCTUnwrap(many.end).intrinsicContentSize.width)
        XCTAssertLessThan(many.name.maxX, known.name.maxX, "the name gives way to a long number")
        // A file has none, and its name has the whole row.
        let file = lay(aRow(long, folder: false, count: nil), .atEnd)
        XCTAssertNil(file.end)
        XCTAssertGreaterThan(file.name.maxX, known.name.maxX)

        // On the icon: the names have the whole row again, and a number that isn't known is still nothing.
        let small = lay(aRow(long, count: 12), .onIcon, width: 160)
        XCTAssertNil(small.end)
        XCTAssertEqual(small.icon?.stringValue, "12")
        XCTAssertEqual(small.name.maxX, lay(aRow(long, folder: false, count: nil), .onIcon, width: 160).name.maxX)
        XCTAssertNil(lay(aRow(long, count: nil), .onIcon, width: 160).icon)
        XCTAssertEqual(lay(aRow(long, count: 0), .onIcon, width: 160).icon?.stringValue, "0")
        XCTAssertNil(lay(aRow(long, folder: false, count: nil), .onIcon, width: 160).icon)
        // As large as fits across the icon: more digits are smaller.
        let (few, lots) = (BrowseCount.font("7", icon: NSSize(width: 30, height: 30)), BrowseCount.font("12,345", icon: NSSize(width: 30, height: 30)))
        XCTAssertGreaterThan(few.pointSize, lots.pointSize)

        // Which of the two goes by the column's width and the pictures' size, for all rows alike.
        XCTAssertEqual(BrowseNameCell.counts(column: 200, size: 30), .atEnd)
        XCTAssertEqual(BrowseNameCell.counts(column: 150, size: 30), .onIcon)
        XCTAssertEqual(BrowseNameCell.counts(column: 200, size: 64), .onIcon, "large pictures leave the names less")

        // What VoiceOver says.
        XCTAssertEqual(BrowseCount.said("Holiday", 12), "Holiday, 12 items")
        XCTAssertEqual(BrowseCount.said("Holiday", 1), "Holiday, 1 item")
        XCTAssertEqual(BrowseCount.said("Holiday", 0), "Holiday, 0 items")
        XCTAssertEqual(BrowseCount.said("Holiday", nil), "Holiday")
        _ = lay(aRow("Holiday", count: 12), .atEnd)
        XCTAssertEqual(cell.accessibilityLabel(), "Holiday, 12 items")
        // The row says it, so the number beside the name and the icon aren't read out again: a screen reader asks their cells.
        let inRow = cell.subviews.compactMap { $0 as? NSControl }
        XCTAssertEqual(inRow.first { $0.identifier == BrowseCount.atEndID }?.isSaid, false)
        XCTAssertEqual(inRow.compactMap { $0 as? NSImageView }.filter(\.isSaid).count, 1, "only the check is read out, as Checked")
    }

    /// The numbers come from the core with the rows, in the list and in the grid, where they're always on the icon.
    func testTheListAndTheGridShowTheCoresNumbers() throws {
        for name in ["a", "b", "c"] { try picture(1).write(to: root.appending(path: "Iceland/Day 2/\(name).jpg")) }
        open("Iceland")
        let (list, table, show) = try aList()
        // The core counts the folders that are in sight, so the list has to have said what is.
        wait("the folder is counted") {
            show()
            return browse.row(0).count == 3
        }
        XCTAssertNil(browse.row(1).count, "a file has none")
        show()
        XCTAssertEqual(list.counts, .atEnd)
        let cell = table.view(atColumn: 0, row: 0, makeIfNecessary: true)
        XCTAssertEqual(shown(BrowseCount.atEndID, in: cell)?.stringValue, "3")
        XCTAssertNil(shown(BrowseCount.onIconID, in: cell))
        XCTAssertNil(shown(BrowseCount.atEndID, in: table.view(atColumn: 0, row: 1, makeIfNecessary: true)))
        // A narrow list: on the icon, for every row.
        table.window?.setContentSize(NSSize(width: 200, height: 300))
        list.show(browse.state, width: 200)
        XCTAssertEqual(list.counts, .onIcon)
        let narrow = table.view(atColumn: 0, row: 0, makeIfNecessary: true)
        XCTAssertEqual(shown(BrowseCount.onIconID, in: narrow)?.stringValue, "3")
        XCTAssertNil(shown(BrowseCount.atEndID, in: narrow))

        browse.setGrid(true, columns: 3)
        browse.setSize(124)
        let grid = BrowseGrid.Coordinator(browse)
        let scroll = grid.make()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 470, height: 400), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scroll
        let tiles = try XCTUnwrap(scroll.documentView as? NSTableView)
        grid.show(browse.state, width: 470)
        draw(tiles, scroll)
        let line = try XCTUnwrap(tiles.view(atColumn: 0, row: 0, makeIfNecessary: true))
        let (folder, file) = (try XCTUnwrap(line.subviews.first as? BrowseTile), try XCTUnwrap(line.subviews.dropFirst().first as? BrowseTile))
        line.layoutSubtreeIfNeeded()
        folder.layoutSubtreeIfNeeded()
        let number = try XCTUnwrap(shown(BrowseCount.onIconID, in: folder))
        XCTAssertEqual(number.stringValue, "3")
        XCTAssertEqual(folder.accessibilityLabel(), "Day 2, 3 items")
        let picture = try picture(in: folder)
        XCTAssertTrue(picture.frame.insetBy(dx: -1, dy: -1).contains(number.frame), "on the icon: \(number.frame) in \(picture.frame)")
        XCTAssertNil(shown(BrowseCount.onIconID, in: file))
        // For a screen reader a tile is one thing, which says its name, what's in it, that it's in the viewer and that it's checked. Its picture, its name
        // below, the eye and the check don't say any of it again: there was an image without a name and the name a second time in every tile, and the eye
        // was "show" (task #427).
        for tile in [folder, file] {
            let name = tile.accessibilityLabel() ?? ""
            XCTAssertTrue(NSAccessibility.unignoredChildren(from: tile.accessibilityChildren() ?? []).isEmpty, name)
            XCTAssertEqual(tile.subviews.compactMap { $0 as? NSControl }.filter(\.isSaid).count, 0, name)
        }
    }

    /// A new folder, and another name for it and for a file. In a folder of the test's own.
    func testRenameAndNewFolder() throws {
        open("Rome")
        XCTAssertNil(browse.newFolder())
        let named = { self.browse.state.focus.map { self.browse.row($0).name } }
        wait("the new folder is selected") { named() == "untitled folder" && !self.browse.state.pending }
        XCTAssertTrue(browse.waitsForAName, "its name is to be typed, once somebody shows the row")
        XCTAssertNil(browse.nameNow(), "the core says it once")
        XCTAssertEqual(browse.follow.focus, browse.state.focus)
        XCTAssertEqual(browse.follow.version, browse.state.version)
        let at = { BrowseAt(row: self.browse.state.focus ?? 0, version: self.browse.state.version) }
        XCTAssertEqual(browse.rename(at(), to: "a/b"), browse.trouble(with: "a/b"))
        XCTAssertNotNil(browse.trouble(with: ""))
        XCTAssertNil(browse.rename(at(), to: "Best"))
        wait("it has its name") { named() == "Best" && !self.browse.state.pending }
        var there: ObjCBool = false
        XCTAssertTrue(FileManager.default.fileExists(atPath: root.appending(path: "Rome/Best").path, isDirectory: &there))
        XCTAssertTrue(there.boolValue)
    }

    /// The core knows what's selected, and this only carries it over.
    func testSeveralRowsSelected() throws {
        open("Iceland")
        let at = { BrowseAt(row: $0, version: self.browse.state.version) }
        browse.click(at(1))
        browse.pickThrough(at(3))
        browse.toggle(at(0))
        XCTAssertEqual(browse.selectedRows, IndexSet(0...3))
        XCTAssertEqual(browse.state.selected, 4)
        XCTAssertTrue(browse.row(2).selected)
        XCTAssertEqual(browse.state.opens, "View 4 Items")
        XCTAssertEqual(browse.picked.map(\.lastPathComponent), (0...3).map { browse.row($0).name })
        let was = browse.state.selection
        browse.beginBox()
        browse.pickRows(browse.state.version, [2, 4], keep: false)
        XCTAssertEqual(browse.selectedRows, [2, 4])
        XCTAssertNotEqual(browse.state.selection, was)
        browse.pickNone()
        XCTAssertEqual(browse.selectedRows, [])
        XCTAssertEqual(browse.picked, [])
        XCTAssertEqual(browse.state.opens, "View Folder")
        XCTAssertFalse(browse.has(BrowseAt(row: 0, version: browse.state.version + 1)))
    }

    /// What an archive and a photo library are drawn with. The Mac knows a ZIP, and Blaze has a picture for what it doesn't.
    func testArchivesHaveIcons() throws {
        for name in ["Trip.zip", "Strange.blazetest"] { try Data([1]).write(to: root.appending(path: "Rome/\(name)")) }
        open("Rome")
        let row = try XCTUnwrap((0..<browse.state.rows).map { browse.row($0) }.first { $0.name == "Trip.zip" })
        XCTAssertTrue(row.isArchive)
        let blank = NSWorkspace.shared.icon(for: .data).tiffRepresentation
        XCTAssertNotEqual(BrowseIcon.of(row).tiffRepresentation, blank)
        XCTAssertEqual(BrowseIcon.of(row).tiffRepresentation, NSWorkspace.shared.icon(for: .zip).tiffRepresentation)
        let art = try XCTUnwrap(CoreModel.loadDoorArtwork())
        XCTAssertEqual(BrowseIcon.archive("Strange.blazetest").size, art.size)
        let library = BrowseRow(
            name: "Photos.photoslibrary", isFolder: false, folder: "", checked: false, here: false, size: nil, modified: nil)
        XCTAssertNotEqual(BrowseIcon.of(library).tiffRepresentation, blank)
        XCTAssertEqual(browse.state.title, "Rome")
    }

    /// The canvas has to know before it gets narrower, or a bar flashes beside the photo.
    func testItSaysThatItsComingBeforeItDoes() {
        open("Iceland")
        var said: [[Bool]] = []
        browse.willShow = { [browse] shown in said.append([shown, browse!.state.visible]) }
        browse.toggle()
        browse.toggle()
        browse.refresh()
        XCTAssertEqual(said, [[false, true], [true, false]])
    }

    /// The keys are where somebody is at work: in Browse after a click on one of its buttons, and by the photo after one on
    /// the toolbar that's about the photo.
    func testTheKeysGoWhereSomebodyIs() {
        open("Iceland")
        browse.click(1)
        for (name, act) in [
            ("up", { self.browse.up() }), ("back", { self.browse.back() }), ("size", { self.browse.setSize(40) }),
            ("order", { self.browse.setSort(2, reversed: false) }), ("grid", { self.browse.setGrid(true) }),
            ("kinds", { self.browse.listAll(false) }),
        ] as [(String, () -> Void)] {
            browse.leave()
            XCTAssertFalse(browse.state.hasKeys)
            act()
            browse.refresh()
            XCTAssertTrue(browse.state.hasKeys, name)
        }
        core.browse_gives_way_to("info")
        browse.refresh()
        XCTAssertTrue(browse.state.hasKeys, "Details may be beside it")
        core.browse_gives_way_to("rotate_cw")
        browse.refresh()
        XCTAssertFalse(browse.state.hasKeys)
    }

    /// ⌘= and ⌘−, and ⌘↑ only once.
    func testCommandKeysInBrowse() {
        open("Iceland/Day 2")
        browse.takeKeys()
        let size = browse.state.size
        core.key_down("Equal", false, false, false, true, false)
        XCTAssertTrue(core.browse_took_key())
        browse.refresh()
        XCTAssertGreaterThan(browse.state.size, size)
        core.key_down("Minus", false, false, false, true, false)
        browse.refresh()
        XCTAssertEqual(browse.state.size, size)
        core.key_down("Up", false, false, false, true, false)
        XCTAssertTrue(core.browse_took_key(), "or the Go menu goes up as well")
        wait("up") { BrowsePane.title(browse.state) == "Iceland" }
        core.key_down("Q", false, false, false, true, false)
        XCTAssertFalse(core.browse_took_key())
    }

    /// The slider: the rows and the tiles get as large as it says, each layout has its own size, and what somebody looks at
    /// stays where it is.
    func testTheSizeOfThePictures() throws {
        for i in 0..<40 { try picture(1).write(to: root.appending(path: "Rome/Many \(i + 10).jpg")) }
        open("Rome")
        XCTAssertEqual([browse.state.size, browse.sizes.lowerBound, browse.sizes.upperBound], [30, 16, 64])
        let list = BrowseList.Coordinator(browse)
        let scroll = list.make()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scroll
        let table = try XCTUnwrap(scroll.documentView as? NSTableView)
        func show() {
            list.show(browse.state, width: 400)
            scroll.layoutSubtreeIfNeeded()
        }
        show()
        XCTAssertEqual(table.rowHeight, 36)
        /// The first row that's in sight below the headers.
        func top(_ table: NSTableView, _ scroll: NSScrollView) -> Int {
            table.row(at: NSPoint(x: 5, y: scroll.contentView.bounds.minY + scroll.contentView.contentInsets.top + 2))
        }
        // Nobody is at a row, so the one on top stays there, however long the slider is dragged.
        table.scroll(NSPoint(x: 0, y: table.rect(ofRow: 20).minY - scroll.contentView.contentInsets.top))
        XCTAssertEqual(top(table, scroll), 20)
        for size in [31, 40, 52, 64, 48, 33, 16, 24, 30] as [CGFloat] {
            browse.setSize(size)
            show()
            XCTAssertEqual(browse.state.size, size)
            // At the smallest size the end of the list comes into view.
            if size >= 30 { XCTAssertEqual(top(table, scroll), 20, "\(size)") }
        }
        browse.setSize(16)
        show()
        XCTAssertEqual(table.rowHeight, 20, "as high as Finder's")
        browse.setSize(1000)
        XCTAssertEqual(browse.state.size, 64)
        show()
        // Somebody is at a row, and that one stays in sight.
        browse.click(35)
        show()
        for size in [16, 64, 20, 50] as [CGFloat] {
            browse.setSize(size)
            show()
            let row = table.rect(ofRow: 35)
            XCTAssertGreaterThanOrEqual(row.minY, BrowseHold.sight(scroll).minY - 1, "\(size)")
            XCTAssertLessThanOrEqual(row.maxY, BrowseHold.sight(scroll).maxY + 1, "\(size)")
        }
        // Into another folder and back: the same row is on top again, and not below the headers.
        table.scroll(NSPoint(x: 0, y: table.rect(ofRow: 12).minY - scroll.contentView.contentInsets.top))
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        browse.goTo(root.appending(path: "Iceland").path)
        wait("Iceland") { BrowsePane.title(browse.state) == "Iceland" && !browse.state.pending }
        show()
        browse.back()
        wait("Rome") { BrowsePane.title(browse.state) == "Rome" && !browse.state.pending }
        XCTAssertEqual(browse.state.top, 12)

        browse.setGrid(true, columns: 3)
        XCTAssertEqual([browse.state.size, browse.sizes.upperBound], [92, 256], "a size of its own")
        let grid = BrowseGrid.Coordinator(browse)
        let around = grid.make()
        window.contentView = around
        let tiles = try XCTUnwrap(around.documentView as? NSTableView)
        for size in [92, 48, 150, 256, 100] as [CGFloat] {
            browse.setSize(size)
            grid.show(browse.state, width: 400)
            around.layoutSubtreeIfNeeded()
            let lines = BrowseGrid.Lines(400, size)
            XCTAssertEqual(tiles.numberOfRows, (browse.state.rows + lines.columns - 1) / lines.columns)
            let line = tiles.rect(ofRow: 35 / lines.columns)
            XCTAssertGreaterThanOrEqual(line.minY, BrowseHold.sight(around).minY - 1, "\(size)")
            XCTAssertLessThanOrEqual(line.maxY, BrowseHold.sight(around).maxY + 1, "\(size)")
        }
        browse.setGrid(false)
        XCTAssertEqual(browse.state.size, 50)
    }

    /// As after drawing: what's in sight has its views, so the table has something to lay out again.
    private func draw(_ table: NSTableView, _ scroll: NSScrollView) {
        scroll.layoutSubtreeIfNeeded()
        let sight = table.rows(in: table.visibleRect)
        for row in sight.location..<sight.location + sight.length {
            _ = table.view(atColumn: 0, row: row, makeIfNecessary: true)
        }
    }

    /// How the grid divides this width, as its coordinator does.
    private func lines(_ width: CGFloat, _ size: CGFloat, _ scroll: NSScrollView) -> BrowseGrid.Lines {
        let bar = scroll.scrollerStyle == .legacy ? NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy) : 0
        return BrowseGrid.Lines(width - bar, size)
    }

    /// Ask for what the table could ask for itself: the lines in sight, its first and last ones, and a few past the end.
    private static func ask(_ table: NSTableView) {
        let (known, sight) = (table.numberOfRows, table.rows(in: table.visibleRect))
        var lines = Set(sight.location..<sight.location + sight.length)
        lines.formUnion(0..<min(2, known))
        lines.formUnion(max(0, known - 2)..<known + 2)
        for line in lines.sorted() {
            for column in table.tableColumns where !column.isHidden {
                _ = table.delegate?.tableView?(table, viewFor: column, row: line)
            }
        }
    }

    /// A table on screen lays out the lines it knows as soon as it hears of their new height, which one in a test doesn't.
    /// So by then it has to know how many there are (`count`), and this asks for each of them as it would.
    private func watchHeight(_ table: NSTableView, count: @escaping @MainActor () -> Int) -> NSKeyValueObservation {
        table.observe(\.rowHeight, options: [.prior]) { table, change in
            guard change.isPrior else { return }
            MainActor.assumeIsolated {
                let known = table.numberOfRows
                XCTAssertEqual(known, count(), "the table hears how high its lines are before it knows how many there are")
                guard known == count() else { return }
                BrowseTests.ask(table)
            }
        }
    }

    /// A folder of 41 pictures in a grid that's 400 points wide, one in a line, scrolled to the end.
    private func aLongGrid() throws -> (BrowseGrid.Coordinator, NSScrollView, NSTableView, NSWindow) {
        for i in 0..<40 { try picture(1).write(to: root.appending(path: "Rome/Many \(i + 10).jpg")) }
        open("Rome")
        browse.setGrid(true, columns: 1)
        let grid = BrowseGrid.Coordinator(browse)
        let scroll = grid.make()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scroll
        let table = try XCTUnwrap(scroll.documentView as? NSTableView)
        browse.setSize(256)
        grid.show(browse.state, width: 400)
        XCTAssertEqual(table.numberOfRows, 41, "one in a line")
        table.scrollRowToVisible(40)
        draw(table, scroll)
        return (grid, scroll, table, window)
    }

    /// Smaller pictures fit side by side, so there are fewer lines. The table laid out the lines it knew as soon as it heard
    /// of their new height, asked for one past the end, and Blaze quit (2026-12-29).
    func testSmallerPicturesInAGridThatsScrolledDown() throws {
        let (grid, scroll, table, window) = try aLongGrid()
        let watch = watchHeight(table) { [unowned self] in
            let columns = lines(400, browse.state.size, scroll).columns
            return (browse.state.rows + columns - 1) / columns
        }
        defer { watch.invalidate() }
        browse.setSize(48)
        grid.show(browse.state, width: 400)
        draw(table, scroll)
        let columns = lines(400, 48, scroll).columns
        XCTAssertGreaterThan(columns, 1)
        XCTAssertEqual(table.numberOfRows, (41 + columns - 1) / columns)
        // And back, where the lines get more.
        browse.setSize(256)
        grid.show(browse.state, width: 400)
        draw(table, scroll)
        XCTAssertEqual(table.numberOfRows, 41)
        _ = window
    }

    /// Whoever asks for a line that isn't there any more gets an empty one. A table may ask at any moment for what it knew.
    func testALinePastTheEndOfTheGridIsEmpty() throws {
        let (grid, scroll, table, window) = try aLongGrid()
        browse.setSize(48)
        grid.show(browse.state, width: 400)
        let columns = lines(400, 48, scroll).columns
        let count = (41 + columns - 1) / columns
        XCTAssertEqual(table.numberOfRows, count)
        let line = { (line: Int) in grid.tableView(table, viewFor: table.tableColumns.first, row: line) }
        XCTAssertEqual(line(count - 1)?.subviews.count, 41 - (count - 1) * columns, "the last one")
        for past in [count, count + 1, 40, 5000] {
            XCTAssertEqual(line(past)?.subviews.count, 0, "\(past)")
        }
        _ = window
    }

    /// The same numbers every time, so that a failure can be had again.
    private struct Dice {
        var state: UInt64
        mutating func next() -> UInt64 {
            state &+= 0x9E37_79B9_7F4A_7C15
            var z = state
            z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
            z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
            return z ^ (z >> 31)
        }
        mutating func upTo(_ n: Int) -> Int { Int(next() % UInt64(max(1, n))) }
        mutating func between(_ range: ClosedRange<CGFloat>) -> CGFloat {
            (range.lowerBound + CGFloat(next() % 10_001) / 10_000 * (range.upperBound - range.lowerBound)).rounded()
        }
    }

    /// Sizes, widths, places and filters at random, in the grid and in the list. The table knows how many lines there are
    /// before it hears how high they are, whatever it could ask for is there, and a row that somebody is at and that's in
    /// sight stays in sight when the pictures or the pane get another size.
    func testSizesWidthsAndPlacesAtRandom() throws {
        for i in 0..<70 { try picture(i % 5).write(to: root.appending(path: "Rome/Many \(i + 10).jpg")) }
        open("Rome")
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 400, height: 320), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let filters = ["", "", "Many 1", "Many 3", "Fountain", "nothing like it"]
        /// Whether all of this row or line can be seen.
        func inSight(_ line: Int, _ table: NSTableView, _ scroll: NSScrollView) -> Bool {
            guard line < table.numberOfRows else { return false }
            let (row, sight) = (table.rect(ofRow: line), BrowseHold.sight(scroll))
            return row.minY >= sight.minY - 1 && row.maxY <= sight.maxY + 1
        }
        // A short walk every time. `BLAZE_BROWSE_LONG=1` makes it four long ones, for when these files are changed.
        let long = ProcessInfo.processInfo.environment["BLAZE_BROWSE_LONG"] == "1"
        for seed in 1...(long ? 4 : 1) as ClosedRange<UInt64> {
            for inGrid in [true, false] {
                var dice = Dice(state: seed)
                browse.setFilter("")
                wait("everything is listed") { browse.state.rows == 71 }
                browse.setGrid(inGrid, columns: 1)
                let (grid, list) = (BrowseGrid.Coordinator(browse), BrowseList.Coordinator(browse))
                let scroll = inGrid ? grid.make() : list.make()
                window.contentView = scroll
                let table = try XCTUnwrap(scroll.documentView as? NSTableView)
                var width: CGFloat = 400
                /// How many items a line has.
                func across() -> Int { inGrid ? lines(width, browse.state.size, scroll).columns : 1 }
                func show() {
                    if inGrid { grid.show(browse.state, width: width) } else { list.show(browse.state, width: width) }
                    draw(table, scroll)
                }
                let watch = watchHeight(table) { [unowned self] in (browse.state.rows + across() - 1) / across() }
                show()
                for step in 0..<(long ? 150 : 60) {
                    let what = dice.upTo(7)
                    let note = "seed \(seed), \(inGrid ? "grid" : "list"), step \(step), \(what)"
                    let at = browse.state.focus
                    let seen = at.map { inSight($0 / across(), table, scroll) } ?? false
                    switch what {
                    case 0, 1: browse.setSize(dice.between(browse.sizes))
                    case 2:
                        width = dice.between(150...900)
                        window.setContentSize(NSSize(width: width, height: 320))
                    case 3: if table.numberOfRows > 0 { table.scrollRowToVisible(dice.upTo(table.numberOfRows)) }
                    case 4: if browse.state.rows > 0 { browse.click(dice.upTo(browse.state.rows)) }
                    default:
                        browse.setFilter(filters[dice.upTo(filters.count)])
                        wait("the filter") { true }
                        // Other rows and another size at once, as with a key held while a folder is still being read.
                        if what == 6 { browse.setSize(dice.between(browse.sizes)) }
                    }
                    show()
                    XCTAssertEqual(table.numberOfRows, (browse.state.rows + across() - 1) / across(), note)
                    let height = inGrid
                        ? lines(width, browse.state.size, scroll).tile.height
                        : browse.state.size + max(4, (browse.state.size / 5).rounded())
                    XCTAssertEqual(table.rowHeight, height, note)
                    Self.ask(table)
                    if what < 3, seen, let at, browse.state.focus == at {
                        XCTAssertTrue(inSight(at / across(), table, scroll), note)
                    }
                }
                watch.invalidate()
            }
        }
        browse.setFilter("")
        browse.setGrid(false)
    }

    /// The names of the rows that are in the viewer.
    private func inViewer() -> [String] { (0..<browse.state.rows).map { browse.row($0) }.filter(\.here).map(\.name) }

    /// Let the core do whatever it was asked, and then some.
    private func settle() {
        for _ in 0..<40 {
            work()
            browse.refresh()
            RunLoop.main.run(until: Date().addingTimeInterval(0.005))
        }
    }

    /// By name the other way round. The model hears of it, but no table is drawn again.
    private func turnTheOrder() {
        let before = names()
        browse.setSort(1, reversed: !browse.state.reversed)
        wait("the other order") { names() != before }
    }

    /// A row is a number, and once the rows have changed the same number is another file. Whatever somebody does with a row of
    /// a list that's still drawn as it was isn't done to that other file: it's refused.
    func testALateClickInTheListMeansNoOtherFile() throws {
        open("Iceland")
        let list = BrowseList.Coordinator(browse)
        let scroll = list.make()
        scroll.frame = NSRect(x: 0, y: 0, width: 400, height: 300)
        let table = try XCTUnwrap(scroll.documentView as? NSTableView)
        list.show(browse.state, width: 400)
        XCTAssertEqual(Array(names()[1...2]), ["Black beach.jpg", "Geyser.jpg"])
        let menu = NSMenu()
        list.rowMenu(menu, row: 2)
        XCTAssertEqual(menu.items.first?.title, "Open")
        turnTheOrder()
        XCTAssertEqual(Array(names()[1...2]), ["Waterfall.jpg", "Northern lights.jpg"], "where the list still shows the others")
        XCTAssertNil(list.tableView(table, pasteboardWriterForRow: 1), "a drag")
        list.click(row: 1)
        settle()
        XCTAssertEqual(inViewer(), [], "a click")
        list.open(row: 2)
        settle()
        XCTAssertEqual(inViewer(), [], "a double-click")
        menu.performActionForItem(at: 0)
        settle()
        // A menu may be open for seconds. It's about the file it was opened on, and never about the one that has its row
        // by the time something is chosen.
        XCTAssertEqual(inViewer(), ["Geyser.jpg"], "Open, in a menu that was made before: the file it was made for")
        let late = NSMenu()
        list.rowMenu(late, row: 2)
        XCTAssertEqual(late.items.map(\.title), [], "a menu for a row that isn't drawn as it is")
        // Drawn again, each of them means the file it shows.
        list.show(browse.state, width: 400)
        XCTAssertEqual((list.tableView(table, pasteboardWriterForRow: 1) as? NSURL)?.lastPathComponent, "Waterfall.jpg")
        list.click(row: 1)
        wait("the photo that was clicked") { inViewer() == ["Waterfall.jpg"] }
        list.rowMenu(late, row: 2)
        late.performActionForItem(at: 0)
        wait("the photo that was opened") { inViewer() == ["Northern lights.jpg"] }
    }

    /// The same for a folder's triangle: it opens the folder it's drawn beside, or none.
    func testALateTriangleOpensNoOtherFolder() throws {
        try FileManager.default.createDirectory(at: root.appending(path: "Iceland/Zoo"), withIntermediateDirectories: true)
        open("Iceland")
        let list = BrowseList.Coordinator(browse)
        let view = try XCTUnwrap(list.make().documentView as? NSTableView)
        list.show(browse.state, width: 400)
        let arrow = { (row: Int) -> NSButton? in
            let cell = view.view(atColumn: 0, row: row, makeIfNecessary: true)
            return cell?.subviews.compactMap { $0 as? NSButton }.first { !$0.isHidden }
        }
        let open = { [unowned self] in (0..<browse.state.rows).map { browse.row($0) }.filter(\.isOpen).map(\.name) }
        let first = try XCTUnwrap(arrow(0))
        XCTAssertEqual(first.said, "Expand Day 2")
        turnTheOrder()
        XCTAssertEqual(Array(names()[0...1]), ["Zoo", "Day 2"])
        first.performClick(nil)
        settle()
        XCTAssertEqual(open(), [], "the triangle that was drawn beside Day 2")
        list.show(browse.state, width: 400)
        XCTAssertEqual(arrow(1)?.said, "Expand Day 2")
        arrow(1)?.performClick(nil)
        wait("open") { open() == ["Day 2"] }
    }

    /// And in the grid: a press that began on one file doesn't end on another, and neither does a menu or VoiceOver's press.
    func testALatePressInTheGridMeansNoOtherFile() throws {
        open("Iceland")
        browse.setGrid(true, columns: 3)
        let grid = BrowseGrid.Coordinator(browse)
        let scroll = grid.make()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scroll
        let table = try XCTUnwrap(scroll.documentView as? NSTableView)
        func show() {
            grid.show(browse.state, width: 400)
            draw(table, scroll)
        }
        show()
        let across = lines(400, browse.state.size, scroll).columns
        XCTAssertEqual(across, 3)
        /// The view that shows this item now.
        func tile(_ item: Int) throws -> NSView {
            let line = try XCTUnwrap(table.view(atColumn: 0, row: item / across, makeIfNecessary: true))
            line.layoutSubtreeIfNeeded()
            return line.subviews[item % across]
        }
        func mouse(_ type: NSEvent.EventType, on view: NSView) throws -> NSEvent {
            let at = view.convert(NSPoint(x: view.bounds.midX, y: view.bounds.midY), to: nil)
            return try XCTUnwrap(
                NSEvent.mouseEvent(
                    with: type, location: at, modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber, context: nil,
                    eventNumber: 0, clickCount: 1, pressure: 1))
        }
        let pressed = try tile(1)
        XCTAssertEqual(pressed.accessibilityLabel(), "Black beach.jpg")
        let other = try tile(2)
        let menu = try XCTUnwrap(other.menu(for: mouse(.rightMouseDown, on: other)))
        XCTAssertEqual(menu.items.first?.title, "Open")
        // The button goes down on Black beach. Before it comes up, the rows are others.
        pressed.mouseDown(with: try mouse(.leftMouseDown, on: pressed))
        turnTheOrder()
        pressed.mouseUp(with: try mouse(.leftMouseUp, on: pressed))
        settle()
        XCTAssertEqual(inViewer(), [], "a press on what's drawn as Black beach")
        XCTAssertTrue(pressed.accessibilityPerformPress())
        settle()
        XCTAssertEqual(inViewer(), [], "VoiceOver's press on it")
        menu.performActionForItem(at: 0)
        settle()
        // A menu may be open for seconds. It's about the file it was opened on, and never about the one that has its row
        // by the time something is chosen.
        XCTAssertEqual(inViewer(), ["Geyser.jpg"], "Open, in a menu that was made before: the file it was made for")
        // Drawn again, a whole click means the file it shows.
        show()
        let now = try XCTUnwrap(try tile(1) as? BrowseTile)
        XCTAssertEqual(now.accessibilityLabel(), "Waterfall.jpg")
        now.mouseDown(with: try mouse(.leftMouseDown, on: now))
        now.mouseUp(with: try mouse(.leftMouseUp, on: now))
        wait("the photo that was clicked") { inViewer() == ["Waterfall.jpg"] }
        // The button goes down on Northern lights. Before it comes up the view is used for another file of the same rows, as
        // when the list is scrolled from elsewhere. The press is still about the file it began on.
        let used = try XCTUnwrap(try tile(2) as? BrowseTile)
        XCTAssertEqual(used.accessibilityLabel(), "Northern lights.jpg")
        used.mouseDown(with: try mouse(.leftMouseDown, on: used))
        used.show(BrowseAt(row: 4, version: browse.state.version), browse.row(4), nil, strong: false)
        XCTAssertEqual(used.accessibilityLabel(), "Geyser.jpg")
        used.mouseUp(with: try mouse(.leftMouseUp, on: used))
        wait("the photo the press began on") { inViewer() == ["Northern lights.jpg"] }
    }

    /// Whether a row or a tile has the outline of the photo that's in the viewer.
    private func outlined(_ view: NSView?) -> Bool {
        view?.subviews.contains { $0.identifier?.rawValue == "BrowseInViewer" && !$0.isHidden } ?? false
    }

    /// The check of a row or a tile, wherever it is among its views.
    private func check(in view: NSView) -> NSImageView? {
        if let image = view as? NSImageView, image.image?.accessibilityDescription == "Checked",
            !image.isHiddenOrHasHiddenAncestor
        {
            return image
        }
        for inner in view.subviews {
            if let found = check(in: inner) { return found }
        }
        return nil
    }

    /// The photo in the viewer has an outline over its row, and a check lies on the small picture. Neither takes room: the
    /// name stays where it is and as long as it was. The outline is left out while that photo is the only thing selected.
    func testThePhotoInTheViewerIsOutlinedInTheList() throws {
        BrowseMark.now = .outline
        let long = "A photograph with a very long name of a waterfall in the north of Iceland in the rain.jpg"
        try picture(2).write(to: root.appending(path: "Iceland/\(long)"))
        open("Iceland")
        let list = BrowseList.Coordinator(browse)
        let scroll = list.make()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scroll
        let table = try XCTUnwrap(scroll.documentView as? NSTableView)
        func show() {
            list.show(browse.state, width: 400)
            scroll.layoutSubtreeIfNeeded()
        }
        show()
        let row = try XCTUnwrap(names().firstIndex(of: long))
        func cell() throws -> NSTableCellView {
            let cell = try XCTUnwrap(table.view(atColumn: 0, row: row, makeIfNecessary: true) as? NSTableCellView)
            cell.layoutSubtreeIfNeeded()
            return cell
        }
        /// Where the name is in its cell.
        func name() throws -> NSRect {
            let cell = try cell()
            let text = try XCTUnwrap(cell.textField)
            return cell.convert(text.bounds, from: text)
        }
        func line(_ row: Int) -> NSView? { table.rowView(atRow: row, makeIfNecessary: true) }
        let plain = try name()
        XCTAssertFalse(outlined(line(row)))

        // In the viewer and the only thing selected: the selection says it.
        browse.click(row)
        wait("in the viewer") { inViewer() == [long] }
        show()
        XCTAssertEqual(try name(), plain, "the name of the photo in the viewer")
        XCTAssertFalse(outlined(line(row)), "the selection says it")

        // Somebody is at a folder now: the outline says which photo is in the viewer.
        browse.click(0)
        wait("at the folder") { browse.state.focus == 0 }
        show()
        XCTAssertEqual(inViewer(), [long])
        XCTAssertTrue(outlined(line(row)))
        XCTAssertFalse(outlined(line(0)))
        XCTAssertFalse(outlined(line(row + 1)))
        XCTAssertEqual(try name(), plain)

        // Back at the photo, with another file checked: a check is something else and doesn't matter for the outline
        // (task #361). The photo's row is the only one selected, so the selection says it.
        browse.click(row)
        wait("back at it") { browse.state.focus == row }
        XCTAssertTrue(core.browse_check(browse.state.version, UInt(row + 1), false))
        browse.refresh()
        show()
        XCTAssertEqual(browse.state.checked, 1)
        XCTAssertFalse(outlined(line(row)))

        // Its own check lies on the picture, and the name doesn't give way to it.
        XCTAssertTrue(core.browse_check(browse.state.version, UInt(row), false))
        browse.refresh()
        show()
        let mark = try XCTUnwrap(check(in: try cell()))
        XCTAssertLessThanOrEqual(try cell().convert(mark.bounds, from: mark).maxX, plain.minX, "the check is before the name")
        XCTAssertEqual(try name(), plain, "the name of a photo that's checked")
        XCTAssertEqual(try cell().accessibilityLabel(), "\(long), in the viewer")
    }

    /// In the grid the outline is around the picture, by the same rule.
    func testThePhotoInTheViewerIsOutlinedInTheGrid() throws {
        BrowseMark.now = .outline
        open("Iceland")
        browse.setGrid(true, columns: 3)
        let grid = BrowseGrid.Coordinator(browse)
        let scroll = grid.make()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scroll
        let table = try XCTUnwrap(scroll.documentView as? NSTableView)
        func show() {
            grid.show(browse.state, width: 400)
            draw(table, scroll)
        }
        show()
        let across = lines(400, browse.state.size, scroll).columns
        func tile(_ item: Int) throws -> NSView {
            let line = try XCTUnwrap(table.view(atColumn: 0, row: item / across, makeIfNecessary: true))
            line.layoutSubtreeIfNeeded()
            return line.subviews[item % across]
        }
        XCTAssertFalse(outlined(try tile(1)))
        browse.click(1)
        wait("in the viewer") { inViewer() == ["Black beach.jpg"] }
        show()
        XCTAssertFalse(outlined(try tile(1)), "the selection says it")

        browse.click(0)
        wait("at the folder") { browse.state.focus == 0 }
        show()
        XCTAssertEqual(inViewer(), ["Black beach.jpg"])
        XCTAssertTrue(outlined(try tile(1)))
        XCTAssertFalse(outlined(try tile(0)))
        XCTAssertFalse(outlined(try tile(2)))

        browse.click(1)
        wait("back at it") { browse.state.focus == 1 }
        XCTAssertTrue(core.browse_check(browse.state.version, 2, false))
        browse.refresh()
        show()
        XCTAssertFalse(outlined(try tile(1)), "a check doesn't matter for it")
        XCTAssertEqual(try tile(1).accessibilityLabel(), "Black beach.jpg, in the viewer")
        // With the folder selected as well, the selection alone doesn't say which is in the viewer.
        browse.toggle(BrowseAt(row: 0, version: browse.state.version))
        show()
        XCTAssertTrue(outlined(try tile(1)))
        // Around the picture, and inside the tile: it takes no room from its neighbours.
        let it = try tile(1)
        it.layoutSubtreeIfNeeded()
        let ring = try XCTUnwrap(it.subviews.first { $0.identifier?.rawValue == "BrowseInViewer" })
        XCTAssertTrue(it.bounds.contains(ring.frame), "\(ring.frame) in \(it.bounds)")
    }

    /// Pictures of the signs on a row and a tile: selected, checked and in the viewer, each way round, at the smallest and
    /// the largest size, light and dark. For somebody to look at.
    func testPicturesOfTheMarks() throws {
        BrowseMark.now = .outline
        // Its own switch: forty pictures take a while, and whoever wants the pane's pictures doesn't want to wait for these.
        guard let to = ProcessInfo.processInfo.environment["BLAZE_BROWSE_MARKS"] else {
            throw XCTSkip("only on request")
        }
        let long = "A photograph with a very long name of a waterfall in the north of Iceland in the rain.jpg"
        try picture(2).write(to: root.appending(path: "Iceland/\(long)"))
        open("Iceland")
        let check = { [unowned self] (row: UInt) in
            _ = core.browse_check(browse.state.version, row, false)
            browse.refresh()
        }
        let at = { [unowned self] (row: Int) in BrowseAt(row: row, version: browse.state.version) }
        let states: [(String, () -> Void)] = [
            ("1-only-it", { self.browse.click(2) }),
            ("2-it-and-two-more", { self.browse.toggle(at(4)); self.browse.toggle(at(5)); check(2); check(4) }),
            ("3-the-same-without-the-keys", { self.core.browse_take_keys(false) }),
            ("4-others-selected", { self.browse.toggle(at(2)) }),
            ("5-at-a-folder", { self.browse.click(0) }),
        ]
        let layouts: [(String, Bool, CGFloat)] = [("list16", false, 16), ("list64", false, 64), ("grid48", true, 48), ("grid160", true, 160)]
        for (state, prepare) in states {
            prepare()
            wait(state) { true }
            for (layout, inGrid, size) in layouts {
                browse.setGrid(inGrid, columns: 3)
                browse.setSize(size)
                for dark in [false, true] {
                    let (grid, list) = (BrowseGrid.Coordinator(browse), BrowseList.Coordinator(browse))
                    let scroll = inGrid ? grid.make() : list.make()
                    let window = NSWindow(
                        contentRect: NSRect(x: 0, y: 0, width: 420, height: inGrid ? 330 : 250), styleMask: [.borderless],
                        backing: .buffered, defer: false)
                    window.isReleasedWhenClosed = false
                    window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
                    window.backgroundColor = .windowBackgroundColor
                    window.contentView = scroll
                    let table = try XCTUnwrap(scroll.documentView as? NSTableView)
                    for _ in 0..<12 {
                        work()
                        browse.refresh()
                        if inGrid { grid.show(browse.state, width: 420) } else { list.show(browse.state, width: 420) }
                        draw(table, scroll)
                        RunLoop.main.run(until: Date().addingTimeInterval(0.01))
                    }
                    let rep = try XCTUnwrap(scroll.bitmapImageRepForCachingDisplay(in: scroll.bounds))
                    scroll.cacheDisplay(in: scroll.bounds, to: rep)
                    let png = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
                    try png.write(
                        to: URL(fileURLWithPath: to).appending(path: "marks-\(state)-\(layout)-\(dark ? "dark" : "light").png"))
                }
            }
        }
        browse.setGrid(false)
    }

    /// When somebody presses List, the grid is shown once more before it goes, with the state of a list. That state has the
    /// list's own size. The grid counted other columns for it, told the core how many, and by that turned itself on again:
    /// the button did nothing (2026-12-29). A view that's leaving says nothing and lays nothing out.
    func testTheViewThatsLeavingSaysNothing() throws {
        open("Iceland")
        browse.setGrid(false)
        browse.setSize(16)
        browse.setGrid(true, columns: 1)
        browse.setSize(160)
        let grid = BrowseGrid.Coordinator(browse)
        let around = grid.make()
        around.frame = NSRect(x: 0, y: 0, width: 400, height: 300)
        grid.show(browse.state, width: 400)
        XCTAssertEqual([browse.state.grid ? 1 : 0, Int(browse.state.size)], [1, 160])
        let tiles = try XCTUnwrap(around.documentView as? NSTableView)
        let high = tiles.rowHeight

        browse.setGrid(false)
        XCTAssertEqual([browse.state.grid ? 1 : 0, Int(browse.state.size)], [0, 16], "the list, with its own size")
        grid.show(browse.state, width: 400)
        XCTAssertFalse(browse.state.grid, "the list it is")
        XCTAssertEqual(tiles.rowHeight, high, "nothing is laid out for a size that isn't the grid's")

        // The other way round: the list that's leaving doesn't lay its rows out as high as the grid's pictures.
        let list = BrowseList.Coordinator(browse)
        let scroll = list.make()
        scroll.frame = NSRect(x: 0, y: 0, width: 400, height: 300)
        let table = try XCTUnwrap(scroll.documentView as? NSTableView)
        list.show(browse.state, width: 400)
        XCTAssertEqual(table.rowHeight, 20)
        browse.setGrid(true)
        XCTAssertEqual([browse.state.grid ? 1 : 0, Int(browse.state.size)], [1, 160])
        list.show(browse.state, width: 400)
        XCTAssertEqual(table.rowHeight, 20)
        XCTAssertTrue(browse.state.grid)
        browse.setGrid(false)
    }

    /// Counts the reads of Favorites and drives, from whichever thread, and can hold them up as a drive that's asleep does.
    private final class Reads: @unchecked Sendable {
        private let lock = NSCondition()
        private var (done, held) = (0, false)
        var count: Int {
            lock.lock()
            defer { lock.unlock() }
            return done
        }
        func one() -> [BrowsePlace] {
            lock.lock()
            done += 1
            while held { lock.wait() }
            lock.unlock()
            return []
        }
        func hold(_ on: Bool) {
            lock.lock()
            held = on
            lock.broadcast()
            lock.unlock()
        }
    }

    /// Closed, Browse asks the Mac nothing: not for Finder's Favorites and not for the drives, however often Blaze comes to the
    /// front. And while a read is on its way, however often somebody asks again, one more follows and no more: a drive that's
    /// asleep doesn't get a queue of questions.
    func testClosedBrowseReadsNoPlaces() throws {
        let reads = Reads()
        let places = BrowsePlaces(reading: { reads.one() }, { reads.one() })
        let model = BrowseModel(core: core, on: true, places: places) { [weak self] in self?.work() }
        func settle(_ seconds: TimeInterval = 0.15) {
            let end = Date().addingTimeInterval(seconds)
            while Date() < end {
                work()
                model.refresh()
                RunLoop.main.run(until: Date().addingTimeInterval(0.005))
            }
        }
        func until(_ count: Int, _ what: String) {
            let end = Date().addingTimeInterval(5)
            while Date() < end, reads.count != count { settle(0.02) }
            settle()
            XCTAssertEqual(reads.count, count, what)
        }
        let front = {
            NotificationCenter.default.post(name: NSApplication.didBecomeActiveNotification, object: nil)
            settle(0.03)
        }
        defer { reads.hold(false) }
        core.browse_show(true)
        model.refresh()
        until(2, "Browse opens: Favorites and drives, once each")
        front()
        until(4, "Blaze is in front again while Browse is open")

        core.browse_show(false)
        model.refresh()
        for _ in 0..<5 { front() }
        until(4, "closed, nobody is asked")

        core.browse_show(true)
        model.refresh()
        until(6, "opened again")

        reads.hold(true)
        front()
        until(8, "a read that's held up")
        for _ in 0..<5 { front() }
        until(8, "one at a time")
        reads.hold(false)
        until(10, "and one more after it, for all who asked meanwhile")
        core.browse_show(false)
        model.refresh()
    }

    /// A picture that arrives in the list changes nothing in the sidebar, so the sidebar makes nothing for it: not its rows,
    /// and not its table again, also while the folder that's listed has no row in the tree yet.
    func testTheSidebarMakesNothingForAPicture() throws {
        let far = root.appending(path: "Far/Deeper/Deepest")
        try FileManager.default.createDirectory(at: far, withIntermediateDirectories: true)
        open("Iceland")
        let side = BrowseSidebar.Coordinator(browse)
        let scroll = side.make()
        scroll.frame = NSRect(x: 0, y: 0, width: 200, height: 400)
        let table = try XCTUnwrap(scroll.documentView as? NSTableView)
        side.show(browse.state)
        XCTAssertGreaterThan(table.numberOfRows, 3)
        let here = table.selectedRowIndexes
        XCTAssertFalse(here.isEmpty, "Iceland is marked")

        // Pictures come: the state is another one, with the same tree, pins, places and folder.
        var state = browse.state
        /// The view of the first row, once the table has laid itself out: another one after the table was made again.
        func top() -> NSView? {
            scroll.layoutSubtreeIfNeeded()
            return table.rowView(atRow: 0, makeIfNecessary: true)
        }
        var (made, first) = (BrowseSideRow.made, top())
        for _ in 0..<5 {
            state.tiles += 1
            side.show(state)
        }
        XCTAssertEqual(BrowseSideRow.made, made, "rows made for a picture")
        XCTAssertTrue(top() === first, "the table made again for a picture")

        // A folder far away is listed. Its row in the tree comes later, because the folders above it are read first, and
        // until the core has gone on there's none. Meanwhile pictures come.
        browse.goTo(far.path)
        XCTAssertFalse((0..<browse.treeCount).contains { browse.treeRow($0).here }, "the tree has its row already")
        side.show(browse.state)
        state = browse.state
        (made, first) = (BrowseSideRow.made, top())
        for _ in 0..<5 {
            state.tiles += 1
            side.show(state)
        }
        XCTAssertEqual(BrowseSideRow.made, made, "rows made while the folder's row is awaited")
        XCTAssertTrue(top() === first, "the table made again while it's awaited")

        // The tree has it: the rows are others, the folder is marked, and it's in sight.
        wait("the tree has it") { (0..<browse.treeCount).contains { browse.treeRow($0).here } }
        side.show(browse.state)
        XCTAssertGreaterThan(BrowseSideRow.made, made)
        let marked = table.selectedRowIndexes.filter { if case .folder = side.rows[$0] { true } else { false } }
        XCTAssertEqual(marked.map { row -> String in
            if case .folder(let i) = side.rows[row] { browse.treeRow(i).name } else { "" }
        }, ["Deepest"])
        scroll.layoutSubtreeIfNeeded()
        XCTAssertTrue(NSLocationInRange(marked.first ?? -1, table.rows(in: table.visibleRect)), "it's scrolled to")
    }

    /// VoiceOver hears what's painted on a tile: where somebody is, and what's checked. And it can open: a press only shows or
    /// selects, as a click does, so a folder couldn't be gone into.
    func testVoiceOverHearsATilesMarksAndCanOpen() throws {
        open("Iceland")
        browse.setGrid(true, columns: 3)
        let grid = BrowseGrid.Coordinator(browse)
        let scroll = grid.make()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scroll
        let table = try XCTUnwrap(scroll.documentView as? NSTableView)
        func show() {
            grid.show(browse.state, width: 400)
            draw(table, scroll)
        }
        show()
        let across = lines(400, browse.state.size, scroll).columns
        func tile(_ item: Int) throws -> NSView {
            let line = try XCTUnwrap(table.view(atColumn: 0, row: item / across, makeIfNecessary: true))
            return line.subviews[item % across]
        }
        XCTAssertEqual(try tile(0).accessibilityRole(), .button)
        XCTAssertFalse(try tile(1).isAccessibilitySelected())

        browse.click(1)
        wait("in the viewer") { inViewer() == ["Black beach.jpg"] }
        XCTAssertTrue(core.browse_check(browse.state.version, 2, false))
        browse.refresh()
        show()
        XCTAssertEqual(try tile(1).accessibilityLabel(), "Black beach.jpg, in the viewer")
        XCTAssertTrue(try tile(1).isAccessibilitySelected(), "where somebody is")
        XCTAssertFalse(try tile(2).isAccessibilitySelected())
        XCTAssertEqual(try tile(2).accessibilityValue() as? String, "Checked")
        XCTAssertNil(try tile(1).accessibilityValue())

        let open = try XCTUnwrap(try tile(0).accessibilityCustomActions()?.first { $0.name == "Open" })
        XCTAssertEqual(open.handler?(), true)
        wait("in the folder") { BrowsePane.title(browse.state) == "Day 2" }
    }

    // MARK: Several selected rows (task #361)

    /// The list in a window that's never shown, drawn from the model as it is.
    private func aList() throws -> (BrowseList.Coordinator, NSTableView, () -> Void) {
        let list = BrowseList.Coordinator(browse)
        let scroll = list.make()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scroll
        let table = try XCTUnwrap(scroll.documentView as? NSTableView)
        let show = { [unowned self] in
            list.show(browse.state, width: 400)
            scroll.layoutSubtreeIfNeeded()
        }
        show()
        return (list, table, show)
    }

    /// The headings have lines between the columns and none at the outer ends, whichever column the list is sorted by and whatever its scroll bar is like (the owner, 2026-12-31).
    func testTheHeadingsHaveNoLineAtTheOuterEnds() throws {
        open("Iceland")
        let (_, table, show) = try aList()
        defer { browse.setSort(0, reversed: false) }
        let scroll = try XCTUnwrap(table.enclosingScrollView)
        let header = try XCTUnwrap(table.headerView)
        // Drawn like this, in dark the headings have no background, other than in a window. So it's light only.
        scroll.window?.appearance = NSAppearance(named: .aqua)
        for style in [NSScroller.Style.legacy, .overlay] {
            scroll.autohidesScrollers = false
            scroll.scrollerStyle = style
            for c in table.tableColumns where !c.isHidden {
                table.sortDescriptors = [try XCTUnwrap(c.sortDescriptorPrototype)]
                show()
                scroll.layoutSubtreeIfNeeded()
                // With what's behind them: the headings have no background of their own.
                let rep = try XCTUnwrap(scroll.bitmapImageRepForCachingDisplay(in: scroll.bounds))
                scroll.cacheDisplay(in: scroll.bounds, to: rep)
                let scale = CGFloat(rep.pixelsWide) / scroll.bounds.width
                // How much somewhere within a point before `x` differs from what's beside it.
                func line(before x: CGFloat) throws -> CGFloat {
                    func at(_ x: CGFloat) throws -> CGFloat {
                        let c = try XCTUnwrap(rep.colorAt(x: Int(x * scale), y: Int(6 * scale))?.usingColorSpace(.sRGB))
                        return c.brightnessComponent
                    }
                    return try stride(from: x - 1.4, through: x + 0.4, by: 0.2).map { abs(try at($0) - (try at(x - 3))) }.max() ?? 0
                }
                let columns = table.tableColumns.indices.filter { !table.tableColumns[$0].isHidden }.map { scroll.convert(header.headerRect(ofColumn: $0), from: header) }
                let what = "\(c.title), \(style == .legacy ? "a bar" : "no bar")"
                XCTAssertLessThan(try line(before: columns[0].minX), 0.02, "before the first column, by \(what)")
                XCTAssertLessThan(try line(before: columns[columns.count - 1].maxX), 0.02, "after the last column, by \(what)")
                XCTAssertGreaterThan(try line(before: columns[0].maxX), 0.05, "between two, by \(what)")
            }
        }
    }

    /// The blue rows are the core's selection: the table shows them and never knows by itself.
    func testTheListShowsWhatsSelected() throws {
        open("Iceland")
        let (_, table, show) = try aList()
        let at = { BrowseAt(row: $0, version: self.browse.state.version) }
        XCTAssertTrue(table.allowsMultipleSelection)
        browse.click(at(1))
        wait("in the viewer") { inViewer() == ["Black beach.jpg"] }
        browse.pickThrough(at(3))
        show()
        XCTAssertEqual(table.selectedRowIndexes, IndexSet(1...3))
        browse.toggle(at(2))
        show()
        XCTAssertEqual(table.selectedRowIndexes, [1, 3])
        browse.pickNone()
        show()
        XCTAssertEqual(table.selectedRowIndexes, [])
        XCTAssertEqual(inViewer(), ["Black beach.jpg"], "none of it changes the photo")
    }

    /// Command adds a row to the selection or takes it out, Shift selects through to it, and neither changes the photo. A
    /// click beside the rows selects nothing. After each of them the table shows what the core has.
    func testClicksWithCommandAndShift() throws {
        open("Iceland")
        let (list, table, _) = try aList()
        list.click(row: 1)
        wait("in the viewer") { inViewer() == ["Black beach.jpg"] }
        XCTAssertEqual(browse.selectedRows, [1])
        list.click(row: 3, with: .shift)
        XCTAssertEqual(browse.selectedRows, IndexSet(1...3))
        XCTAssertEqual(table.selectedRowIndexes, IndexSet(1...3))
        list.click(row: 2, with: .command)
        XCTAssertEqual(browse.selectedRows, [1, 3])
        list.click(row: 5, with: .command)
        XCTAssertEqual(browse.selectedRows, [1, 3, 5])
        XCTAssertEqual(table.selectedRowIndexes, [1, 3, 5])
        settle()
        XCTAssertEqual(inViewer(), ["Black beach.jpg"], "the photo stays")
        list.click(row: -1)
        XCTAssertEqual(browse.selectedRows, [])
        XCTAssertEqual(table.selectedRowIndexes, [])
        XCTAssertTrue(browse.state.hasKeys, "the keys are the list's all the same")
        // A late one with Command is refused like any other.
        list.click(row: 1)
        turnTheOrder()
        list.click(row: 2, with: .command)
        XCTAssertEqual(browse.state.selected, 1)
    }

    /// A drag that begins on a selected row takes all of them. On another row it's about that one, which is then the selection.
    func testADragTakesTheSelection() throws {
        open("Iceland")
        let (list, table, show) = try aList()
        list.click(row: 1)
        list.click(row: 3, with: .shift)
        show()
        // As the table tells whoever listens to it when a drag begins.
        let session = { (rows: IndexSet) in
            table.dataSource?.tableView?(table, draggingSession: NSDraggingSession(), willBeginAt: .zero, forRowIndexes: rows)
        }
        session(IndexSet(1...3))
        XCTAssertEqual(browse.selectedRows, IndexSet(1...3))
        let names = (1...3).map { (list.tableView(table, pasteboardWriterForRow: $0) as? NSURL)?.lastPathComponent }
        XCTAssertEqual(names, ["Black beach.jpg", "Geyser.jpg", "Glacier walk.jpg"])
        settle()
        let photo = inViewer()
        session([5])
        XCTAssertEqual(browse.selectedRows, [5], "the row that was dragged is the selection")
        XCTAssertEqual(table.selectedRowIndexes, [5])
        settle()
        XCTAssertEqual(inViewer(), photo, "a drag doesn't show another photo")
    }

    /// The outline's rule with several rows: none while the photo's row is the only one selected, otherwise there is one.
    func testTheOutlineWithSeveralSelected() throws {
        BrowseMark.now = .outline
        open("Iceland")
        let (list, table, show) = try aList()
        func line(_ row: Int) -> NSView? { table.rowView(atRow: row, makeIfNecessary: true) }
        list.click(row: 1)
        wait("in the viewer") { inViewer() == ["Black beach.jpg"] }
        show()
        XCTAssertFalse(outlined(line(1)), "the only one selected: the selection says it")
        list.click(row: 3, with: .command)
        show()
        XCTAssertTrue(outlined(line(1)), "one of two selected: which of them is in the viewer?")
        XCTAssertFalse(outlined(line(3)))
        list.click(row: 1, with: .command)
        show()
        XCTAssertEqual(browse.selectedRows, [3])
        XCTAssertTrue(outlined(line(1)), "not selected any more, and still in the viewer")
        list.click(row: -1)
        show()
        XCTAssertTrue(outlined(line(1)), "nothing selected")
    }

    /// The grid's tiles show the same selection, and take the same clicks.
    func testTheGridShowsWhatsSelected() throws {
        BrowseMark.now = .outline
        open("Iceland")
        browse.setGrid(true, columns: 3)
        let grid = BrowseGrid.Coordinator(browse)
        let scroll = grid.make()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scroll
        let table = try XCTUnwrap(scroll.documentView as? NSTableView)
        func show() {
            grid.show(browse.state, width: 400)
            draw(table, scroll)
        }
        show()
        let across = lines(400, browse.state.size, scroll).columns
        func tile(_ item: Int) throws -> NSView {
            let line = try XCTUnwrap(table.view(atColumn: 0, row: item / across, makeIfNecessary: true))
            line.layoutSubtreeIfNeeded()
            return line.subviews[item % across]
        }
        func click(_ item: Int, _ keys: NSEvent.ModifierFlags = []) throws {
            let view = try tile(item)
            let at = view.convert(NSPoint(x: view.bounds.midX, y: view.bounds.midY), to: nil)
            for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
                let event = try XCTUnwrap(
                    NSEvent.mouseEvent(
                        with: type, location: at, modifierFlags: keys, timestamp: 0, windowNumber: window.windowNumber,
                        context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
                if type == .leftMouseDown { view.mouseDown(with: event) } else { view.mouseUp(with: event) }
            }
            show()
        }
        try click(1)
        wait("in the viewer") { inViewer() == ["Black beach.jpg"] }
        try click(3, .shift)
        XCTAssertEqual(browse.selectedRows, IndexSet(1...3))
        try click(2, .command)
        XCTAssertEqual(browse.selectedRows, [1, 3])
        XCTAssertEqual(try (0...4).map { try tile($0).isAccessibilitySelected() }, [false, true, false, true, false])
        XCTAssertTrue(outlined(try tile(1)), "one of two selected")
        settle()
        XCTAssertEqual(inViewer(), ["Black beach.jpg"], "the photo stays")
    }

    /// A box in the list, drawn from below the rows: the rows it touches are selected, with what was selected before when
    /// Command is held, and fewer again when the box gets smaller. A click on the empty place selects nothing.
    func testABoxInTheList() throws {
        open("Iceland")
        let (list, table, _) = try aList()
        let box = try XCTUnwrap((table as? BrowseNSTable)?.box)
        let rows = { (first: Int, last: Int) in table.rect(ofRow: first).union(table.rect(ofRow: last)).insetBy(dx: 30, dy: 3) }
        let below = NSPoint(x: 50, y: table.rect(ofRow: 5).maxY + 20)
        XCTAssertTrue(box.isEmpty(below))
        XCTAssertFalse(box.isEmpty(NSPoint(x: 50, y: table.rect(ofRow: 2).midY)), "a press on a row is a click or a drag")
        XCTAssertEqual(box.touches(rows(2, 4)), IndexSet(2...4))
        XCTAssertEqual(box.touches(NSRect(x: 10, y: below.y, width: 100, height: 30)), [])

        list.click(row: 1)
        wait("in the viewer") { inViewer() == ["Black beach.jpg"] }
        box.began()
        box.picked(box.touches(rows(4, 5)), false)
        XCTAssertEqual(browse.selectedRows, [4, 5])
        XCTAssertEqual(table.selectedRowIndexes, [4, 5])
        box.picked(box.touches(rows(3, 5)), false)
        XCTAssertEqual(browse.selectedRows, IndexSet(3...5))

        // With Command, on top of what there was.
        list.click(row: 1)
        box.began()
        box.picked(box.touches(rows(3, 5)), true)
        XCTAssertEqual(browse.selectedRows, [1, 3, 4, 5])
        box.picked(box.touches(rows(5, 5)), true)
        XCTAssertEqual(browse.selectedRows, [1, 5], "the box got smaller")
        XCTAssertEqual(table.selectedRowIndexes, [1, 5])
        settle()
        XCTAssertEqual(inViewer(), ["Black beach.jpg"], "a box doesn't change the photo")

        box.clicked()
        XCTAssertEqual(browse.selectedRows, [])
        XCTAssertEqual(table.selectedRowIndexes, [])
    }

    /// A box in the grid: the tiles it touches, across lines, and none for one that lies between two tiles.
    func testABoxInTheGrid() throws {
        open("Iceland")
        browse.setGrid(true, columns: 3)
        let grid = BrowseGrid.Coordinator(browse)
        let scroll = grid.make()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scroll
        let table = try XCTUnwrap(scroll.documentView as? BrowseNSTable)
        grid.show(browse.state, width: 400)
        draw(table, scroll)
        let l = lines(400, browse.state.size, scroll)
        XCTAssertEqual(l.columns, 3)
        /// Where this item's tile is in the table.
        func tile(_ item: Int) -> NSRect {
            NSRect(x: l.x(item % 3), y: table.rect(ofRow: item / 3).minY, width: l.tile.width, height: l.tile.height)
        }
        XCTAssertEqual(grid.touched(by: tile(1).insetBy(dx: 20, dy: 20)), [1])
        XCTAssertEqual(grid.touched(by: tile(1).union(tile(2)).insetBy(dx: 20, dy: 20)), [1, 2])
        XCTAssertEqual(grid.touched(by: tile(0).union(tile(4)).insetBy(dx: 20, dy: 20)), [0, 1, 3, 4], "two lines")
        let between = NSRect(x: tile(0).maxX + 1, y: tile(0).minY + 10, width: max(1, tile(1).minX - tile(0).maxX - 2), height: 20)
        XCTAssertEqual(grid.touched(by: between), [], "between two tiles")
        XCTAssertEqual(grid.touched(by: tile(5).insetBy(dx: 20, dy: 20).offsetBy(dx: 0, dy: 400)), [], "below the last line")

        let box = try XCTUnwrap(table.box)
        XCTAssertTrue(box.isEmpty(NSPoint(x: between.midX, y: between.midY)))
        box.began()
        box.picked(box.touches(tile(1).union(tile(5)).insetBy(dx: 20, dy: 20)), false)
        XCTAssertEqual(browse.selectedRows, [1, 2, 4, 5])
        grid.show(browse.state, width: 400)
        draw(table, scroll)
        let first = try XCTUnwrap(table.view(atColumn: 0, row: 0, makeIfNecessary: true))
        XCTAssertEqual(first.subviews.map { $0.isAccessibilitySelected() }, [false, true, true])
        box.clicked()
        XCTAssertEqual(browse.selectedRows, [])
    }

    // MARK: Following while a key is held

    /// Forty photos beside the fountain, for a list that has to scroll.
    private func aLongFolder() throws {
        for i in 1...40 { try picture(i % 5).write(to: root.appending(path: "Rome/p\(String(format: "%02d", i)).jpg")) }
    }

    /// The photo moves on by a key by the photo, and nobody refreshes Browse: as while a key is held, when no refresh
    /// comes until it's let go. Only the pump's call tells the list or the grid.
    private func step(_ key: String, _ times: Int = 1, _ meanwhile: () -> Void = {}) {
        for _ in 0..<times {
            meanwhile()
            let before = browse.follow
            core.key_down(key, false, false, false, false, false)
            core.key_up(key)
            let end = Date().addingTimeInterval(2)
            repeat {
                work()
                browse.followTick()
                RunLoop.main.run(until: Date().addingTimeInterval(0.003))
            } while browse.follow == before && Date() < end
        }
    }

    /// While a key is held the list goes along by three numbers: the eye is on the photo's row, that row is the blue one
    /// and it's in sight, a row at a time. Nothing is refreshed for it. After a far jump the row is in the middle. Numbers
    /// for other rows than the ones drawn are left alone, and when the key is let go and the refresh comes, nothing moves.
    func testTheListFollowsThePhotoWhileAKeyIsHeld() throws {
        try aLongFolder()
        open("Rome")
        let (list, table, show) = try aList()
        let scroll = try XCTUnwrap(table.enclosingScrollView)
        list.click(row: 0)
        wait("in the viewer") { inViewer() == ["Fountain.jpg"] }
        core.browse_take_keys(false)
        browse.refresh()
        show()
        func eyes() -> [Int] {
            let rows = table.rows(in: table.visibleRect)
            return (rows.location..<rows.location + rows.length).filter {
                eye(in: table.view(atColumn: 0, row: $0, makeIfNecessary: false)) != nil
            }
        }
        func sight() -> NSRect { BrowseHold.sight(scroll) }
        let stale = browse.state
        XCTAssertEqual(browse.follow, .init(version: stale.version, here: 0, focus: 0))
        XCTAssertEqual(eyes(), [0])
        // The list tells a held key from single steps by the time between them.
        var time: TimeInterval = 100
        list.clock = { time }

        // Step by step, slowly: a row at a time.
        step("Right", 12) { time += 1 }
        XCTAssertEqual(browse.state, stale, "nothing was refreshed")
        XCTAssertEqual(browse.follow.here, 12)
        XCTAssertEqual(eyes(), [12], "the eye goes with the photo")
        XCTAssertEqual(table.selectedRowIndexes, [12], "and so does the blue row")
        XCTAssertTrue(sight().contains(table.rect(ofRow: 12)))
        XCTAssertEqual(table.rect(ofRow: 12).maxY, sight().maxY, accuracy: 1, "a row at a time: it's the last one in sight")

        // Under a held key the list turns pages: the row that left the sight is the first of the next page, and it runs
        // through that page with nothing scrolling.
        step("Right", 1) { time += 0.02 }
        XCTAssertEqual(table.rect(ofRow: 13).minY, sight().minY, accuracy: 1, "the first row of the next page")
        let page = table.visibleRect
        step("Right", 5) { time += 0.02 }
        XCTAssertEqual(table.visibleRect, page, "nothing scrolls while it's in sight")
        XCTAssertEqual(eyes(), [18])
        XCTAssertEqual(table.selectedRowIndexes, [18])
        step("Right", 12) { time += 0.02 }
        XCTAssertEqual(eyes(), [30])
        XCTAssertTrue(sight().contains(table.rect(ofRow: 30)))
        // And back up the same way: the row that left at the top is the last of the page before.
        step("Left", 12) { time += 0.02 }
        XCTAssertEqual(eyes(), [18])
        XCTAssertTrue(sight().contains(table.rect(ofRow: 18)))

        // Far away in one jump: back to the first.
        step("Home") { time += 1 }
        XCTAssertEqual(browse.follow.here, 0)
        XCTAssertEqual(eyes(), [0])
        XCTAssertTrue(sight().contains(table.rect(ofRow: 0)))
        // A far jump to somewhere that isn't an end lands in the middle. (The numbers alone: no key goes there.)
        time += 1
        list.follow(.init(version: stale.version, here: 20, focus: 20))
        XCTAssertEqual(table.rect(ofRow: 20).midY, sight().midY, accuracy: table.rowHeight, "in the middle after a far jump")

        // Numbers of other rows than the ones that are drawn.
        let before = table.visibleRect
        list.follow(.init(version: stale.version + 1, here: 3, focus: 3))
        XCTAssertEqual(table.visibleRect, before)

        // The key is let go: the refresh comes, and finds the list where the hold has left it.
        step("Right", 15) { time += 1 }
        XCTAssertEqual(browse.follow.here, 15)
        XCTAssertEqual(eyes(), [15])
        let left = table.visibleRect
        browse.refresh()
        XCTAssertNotEqual(browse.state, stale)
        show()
        XCTAssertEqual(table.visibleRect, left, "nothing moves when the key is let go")
        XCTAssertEqual(eyes(), [15])
        XCTAssertEqual(table.selectedRowIndexes, [15])
        XCTAssertEqual(inViewer(), ["p15.jpg"])
    }

    /// A page turn uses the row views again that the page before had, as it does the cells. Every row view used to be made
    /// new, which was a good part of what a page turn cost under a held key.
    func testAPageTurnUsesTheRowViewsAgain() throws {
        try aLongFolder()
        open("Rome")
        let (list, table, show) = try aList()
        show()
        /// Which row each row view in sight is for.
        func inSight() -> [ObjectIdentifier: Int] {
            table.layoutSubtreeIfNeeded()
            let rows = table.rows(in: table.visibleRect)
            var views: [ObjectIdentifier: Int] = [:]
            for row in rows.location..<rows.location + rows.length {
                if let view = table.rowView(atRow: row, makeIfNecessary: false) { views[ObjectIdentifier(view)] = row }
            }
            return views
        }
        list.click(row: 0)
        wait("in the viewer") { inViewer() == ["Fountain.jpg"] }
        core.browse_take_keys(false)
        browse.refresh()
        show()
        var seen = inSight()
        XCTAssertGreaterThan(seen.count, 5)
        var (time, again): (TimeInterval, Int) = (100, 0)
        list.clock = { time }
        // Four pages on, as a held key turns them. Used again: a row view that was another row's before.
        for _ in 0..<4 {
            step("Right", 9) { time += 0.02 }
            let now = inSight()
            again += now.filter { view, row in seen[view].map { $0 != row } ?? false }.count
            seen.merge(now) { $1 }
        }
        XCTAssertEqual(browse.follow.here, 36)
        XCTAssertGreaterThan(again, 4, "row views of earlier pages are in sight again")
        // And a row view that's used again says what its new row has: the eye is on the photo's row alone.
        let rows = table.rows(in: table.visibleRect)
        let eyes = (rows.location..<rows.location + rows.length).filter {
            eye(in: table.view(atColumn: 0, row: $0, makeIfNecessary: false)) != nil
        }
        XCTAssertEqual(eyes, [36])
        XCTAssertEqual(table.selectedRowIndexes, [36])
    }

    /// A row's triangle and eye are given their pictures only while they're in sight, since giving one again has it
    /// measured and drawn again, for every row of a page. So an eye that comes into sight under a held key, on a row
    /// that was filled without it, gets its picture then.
    func testAnEyeThatComesUnderAHeldKeyHasItsPicture() throws {
        open("Iceland")
        let cell = BrowseNameCell()
        let file = browse.row(2)
        XCTAssertFalse(file.isFolder || file.here)
        cell.show(file, nil, size: 24)
        func all(_ view: NSView) -> [NSView] { [view] + view.subviews.flatMap(all) }
        let eye = try XCTUnwrap(all(cell).first { $0.identifier == BrowseMark.eyeID } as? NSImageView)
        let triangle = try XCTUnwrap(all(cell).compactMap { $0 as? NSButton }.first)
        XCTAssertTrue(eye.isHidden && triangle.isHidden)
        XCTAssertNil(eye.image, "nobody sees it")
        cell.mark(here: true)
        XCTAssertFalse(eye.isHidden)
        XCTAssertNotNil(eye.image, "the eye that came has its picture")
        // And the same cell for a folder: its triangle is there, with its picture.
        let folder = browse.row(0)
        XCTAssertTrue(folder.isFolder)
        cell.show(folder, nil, size: 24)
        XCTAssertFalse(triangle.isHidden)
        XCTAssertNotNil(triangle.image)
        XCTAssertTrue(eye.isHidden)
    }

    /// What's kept in sight goes by who has the keys (the owner, 2026-12-29: "the item we're viewing doesn't scroll into
    /// view; in my opinion, it should"). While the photo has them it's the photo's row, whatever is selected, and what's
    /// selected stays selected. While Browse has them it's the selected row, and the photo may go where it likes: a
    /// slideshow mustn't take the list away from somebody who is working in it. Nothing scrolls because the keys changed
    /// sides, and nothing pulls the list back from where somebody scrolled it until the next photo comes.
    func testWhatsKeptInSightGoesByWhoHasTheKeys() throws {
        try aLongFolder()
        open("Rome")
        let (list, table, show) = try aList()
        let scroll = try XCTUnwrap(table.enclosingScrollView)
        func sight() -> NSRect { BrowseHold.sight(scroll) }
        func eyes() -> [Int] {
            let rows = table.rows(in: table.visibleRect)
            return (rows.location..<rows.location + rows.length).filter {
                eye(in: table.view(atColumn: 0, row: $0, makeIfNecessary: false)) != nil
            }
        }
        var time: TimeInterval = 100
        list.clock = { time }
        list.click(row: 0)
        wait("in the viewer") { inViewer() == ["Fountain.jpg"] }
        // Three far down are selected, and then somebody clicks the photo.
        browse.pickRows(browse.state.version, [30, 31, 32], keep: false)
        core.browse_take_keys(false)
        browse.refresh()
        show()
        table.scrollRowToVisible(32)
        XCTAssertFalse(sight().intersects(table.rect(ofRow: 1)))
        let version = browse.state.version

        step("Right") { time += 1 }
        XCTAssertEqual(browse.follow.here, 1)
        XCTAssertTrue(sight().contains(table.rect(ofRow: 1)), "the photo's row comes into sight")
        XCTAssertEqual(eyes(), [1])
        XCTAssertEqual(browse.selectedRows, [30, 31, 32], "the three stay selected")
        step("Right", 9) { time += 1 }
        XCTAssertTrue(sight().contains(table.rect(ofRow: 10)), "with every step")
        step("Right", 20) { time += 0.02 }
        XCTAssertTrue(sight().contains(table.rect(ofRow: 30)), "and under a held key")
        XCTAssertEqual(eyes(), [30])
        XCTAssertEqual(table.selectedRowIndexes, [30, 31, 32])

        // Somebody scrolls away with the wheel. Nothing pulls the list back until the next photo comes.
        table.scrollRowToVisible(0)
        let wheel = table.visibleRect
        browse.followTick()
        list.follow(browse.follow)
        XCTAssertEqual(table.visibleRect, wheel)
        step("Right") { time += 1 }
        XCTAssertTrue(sight().contains(table.rect(ofRow: 31)), "the next photo")

        // The keys change sides: nothing scrolls for that.
        table.scrollRowToVisible(0)
        let mine = table.visibleRect
        core.browse_take_keys(true)
        browse.refresh()
        show()
        XCTAssertTrue(browse.state.hasKeys)
        XCTAssertEqual(table.visibleRect, mine)
        // Browse has them, and the photo goes on by itself, as in a slideshow: the list stays where its owner is.
        time += 1
        list.follow(.init(version: version, here: 35, focus: browse.follow.focus))
        XCTAssertEqual(table.visibleRect, mine, "the list stays with whoever works in it")
        // The photo isn't listed: nothing scrolls.
        core.browse_take_keys(false)
        browse.refresh()
        show()
        time += 1
        list.follow(.init(version: version, here: nil, focus: browse.follow.focus))
        XCTAssertEqual(table.visibleRect, mine)
    }

    /// The grid goes along the same way: the badge and the selected tile, and the line with them in sight.
    func testTheGridFollowsThePhotoWhileAKeyIsHeld() throws {
        try aLongFolder()
        open("Rome")
        browse.setGrid(true, columns: 3)
        browse.setSize(124)
        let grid = BrowseGrid.Coordinator(browse)
        let scroll = grid.make()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 470, height: 300), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scroll
        let table = try XCTUnwrap(scroll.documentView as? NSTableView)
        func show() {
            grid.show(browse.state, width: 470)
            draw(table, scroll)
        }
        show()
        let across = lines(470, browse.state.size, scroll).columns
        XCTAssertEqual(across, 3)
        /// The items in sight whose tiles show the badge, and those that are painted as selected.
        func marks() -> (eyes: [Int], selected: [Int]) {
            let lines = table.rows(in: table.visibleRect)
            var (eyes, selected): ([Int], [Int]) = ([], [])
            for line in lines.location..<lines.location + lines.length {
                guard let cell = table.view(atColumn: 0, row: line, makeIfNecessary: false) else { continue }
                for (i, tile) in cell.subviews.enumerated() where line * across + i < browse.state.rows {
                    if eye(in: tile) != nil { eyes.append(line * across + i) }
                    if tile.isAccessibilitySelected() { selected.append(line * across + i) }
                }
            }
            return (eyes, selected)
        }
        browse.click(0)
        wait("in the viewer") { inViewer() == ["Fountain.jpg"] }
        core.browse_take_keys(false)
        browse.refresh()
        show()
        let stale = browse.state
        XCTAssertEqual(marks().eyes, [0])
        var time: TimeInterval = 100
        grid.clock = { time }

        step("Right", 16) { time += 1 }
        XCTAssertEqual(browse.state, stale, "nothing was refreshed")
        XCTAssertEqual(browse.follow.here, 16)
        XCTAssertEqual(marks().eyes, [16])
        XCTAssertEqual(marks().selected, [16])
        XCTAssertTrue(BrowseHold.sight(scroll).contains(table.rect(ofRow: 16 / across)), "its line is in sight")

        let left = table.visibleRect
        browse.refresh()
        show()
        XCTAssertEqual(table.visibleRect, left, "nothing moves when the key is let go")
        XCTAssertEqual(marks().eyes, [16])
        XCTAssertEqual(marks().selected, [16])
    }

    /// Esc in the filter's field with something typed: the filter is cleared and the list has the keys. (With nothing
    /// typed it quits, which the core's own tests have.)
    func testEscapeInTheFilterClearsIt() throws {
        open("Iceland")
        browse.setFilter("gla")
        wait("found") { names() == ["Glacier walk.jpg"] }
        core.browse_take_keys(false)
        browse.refresh()
        browse.escape()
        wait("everything again") { names().count > 3 }
        XCTAssertEqual(browse.state.filter, "")
        XCTAssertTrue(browse.state.hasKeys)
    }

    /// View > Show Sidebar brings the sidebar back where it was left, and not scrolled to the folder that's listed, as a
    /// new one is: that looked broken, with Favorites gone off the top.
    func testTheSidebarComesBackWhereItWasLeft() throws {
        for i in 1...30 {
            try FileManager.default.createDirectory(
                at: root.appending(path: "Iceland/Day 2/Hour \(String(format: "%02d", i))"), withIntermediateDirectories: true)
        }
        open("Iceland/Day 2")
        func sidebar() throws -> (BrowseSidebar.Coordinator, NSScrollView, NSTableView) {
            let side = BrowseSidebar.Coordinator(browse)
            let scroll = side.make()
            let window = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: 200, height: 160), styleMask: [.borderless], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentView = scroll
            return (side, scroll, try XCTUnwrap(scroll.documentView as? NSTableView))
        }
        let (side, scroll, table) = try sidebar()
        wait("the folders below it") {
            side.show(browse.state)
            return table.numberOfRows > 30
        }
        scroll.layoutSubtreeIfNeeded()
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 130))
        scroll.reflectScrolledClipView(scroll.contentView)
        XCTAssertEqual(scroll.contentView.bounds.minY, 130)
        side.leave()
        XCTAssertEqual(browse.sidebarLeft?.y, 130)

        let (again, back, _) = try sidebar()
        again.show(browse.state)
        XCTAssertEqual(back.contentView.bounds.minY, 130, accuracy: 0.5, "where it was left")
        XCTAssertNil(browse.sidebarLeft, "once")

        // With another folder listed by then, it's a new sidebar's way: the folder is scrolled to.
        again.leave()
        browse.goTo(root.appending(path: "Iceland/Day 2/Hour 25").path)
        wait("the other folder") { (0..<browse.treeCount).contains { browse.treeRow($0).here && browse.treeRow($0).name == "Hour 25" } }
        let (third, there, rows) = try sidebar()
        third.show(browse.state)
        there.layoutSubtreeIfNeeded()
        let marked = try XCTUnwrap(rows.selectedRowIndexes.last)
        XCTAssertTrue(rows.visibleRect.intersects(rows.rect(ofRow: marked)), "the folder that's listed is in sight")
    }

    // MARK: Files dropped on folders (task #360)

    private func file(_ name: String) -> URL { URL(fileURLWithPath: root.appending(path: name).path, isDirectory: false) }
    private func folder(_ name: String) -> URL { URL(fileURLWithPath: root.appending(path: name).path, isDirectory: true) }
    private func exists(_ name: String) -> Bool { FileManager.default.fileExists(atPath: root.appending(path: name).path) }

    /// A drag of these over this point of a table, as the table would be told. No key is held unless a test says so.
    private func drag(
        _ what: [URL], at point: NSPoint, in table: NSTableView, allowed: NSDragOperation = .every, from source: Any? = nil
    ) -> FakeDrag {
        let drag = FakeDrag(what, at: point, in: table, allowed: allowed, from: source)
        let board = drag.draggingPasteboard
        addTeardownBlock { @MainActor in
            board.releaseGlobally()
            BrowseDrop.keys = { NSEvent.modifierFlags }
        }
        return drag
    }

    /// The sign at the pointer, and letting go.
    private func over(_ table: NSTableView, _ drag: FakeDrag, _ operation: NSTableView.DropOperation = .on) -> NSDragOperation {
        let row = max(table.row(at: table.convert(drag.draggingLocation, from: nil)), 0)
        return table.dataSource?.tableView?(table, validateDrop: drag, proposedRow: row, proposedDropOperation: operation) ?? []
    }
    private func letGo(_ table: NSTableView, _ drag: FakeDrag, _ operation: NSTableView.DropOperation = .on) -> Bool {
        let row = max(table.row(at: table.convert(drag.draggingLocation, from: nil)), 0)
        return table.dataSource?.tableView?(table, acceptDrop: drag, row: row, dropOperation: operation) ?? false
    }

    /// A drag that has begun, as the list and the grid are asked about it: all there is to it here is what it carries, and which drag it is.
    private final class Dragging: NSDraggingSession {
        private static var drags = 1_000_000
        private let board: NSPasteboard
        private let number: Int
        init(_ board: NSPasteboard) {
            self.board = board
            Self.drags += 1
            number = Self.drags
            super.init()
        }
        override var draggingPasteboard: NSPasteboard { board }
        override var draggingSequenceNumber: Int { number }
    }

    /// Nothing leaves a photo library by a drag to Finder: its app would lose track of a photo that Finder moves away, and Blaze itself moves nothing out of one (task #256). A folder in
    /// one is listed like any other, so its rows can be dragged, and they're copied.
    func testADragOutOfAPhotoLibraryOnlyCopies() throws {
        let inside = root.appending(path: "Old.photoslibrary/originals")
        try FileManager.default.createDirectory(at: inside, withIntermediateDirectories: true)
        for (i, name) in ["p.jpg", "q.jpg"].enumerated() { try picture(i).write(to: inside.appending(path: name)) }
        let (photo, fountain) = (inside.appending(path: "p.jpg").path, file("Rome/Fountain.jpg").path)

        // By the paths alone: none of the made-up ones is there.
        XCTAssertEqual(BrowseDrop.offers([fountain]), [.copy, .move, .generic])
        XCTAssertEqual(BrowseDrop.offers([photo]), .copy)
        XCTAssertEqual(BrowseDrop.offers([fountain, photo]), .copy, "one of them is enough")
        XCTAssertEqual(BrowseDrop.offers(["/made up/iPhoto Library.photolibrary/Masters/2009"]), .copy, "a folder in an older one")
        XCTAssertEqual(BrowseDrop.offers(["/made up/Aperture Library.aplibrary/Masters/a.jpg"]), .copy)

        // As the list answers a drag of its rows: by what it has written for them.
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        func offered(by table: NSTableView, _ list: BrowseList.Coordinator, rows: [Int]) throws -> [NSDragOperation] {
            board.clearContents()
            XCTAssertTrue(board.writeObjects(try rows.map { try XCTUnwrap(list.tableView(table, pasteboardWriterForRow: $0)) }))
            return [.outsideApplication, .withinApplication].map { table.draggingSession(Dragging(board), sourceOperationMaskFor: $0) }
        }
        core.browse_show(true)
        core.browse_to(inside.path)
        wait("the folder in the library is listed") { names() == ["p.jpg", "q.jpg"] }
        XCTAssertEqual(browse.url(BrowseAt(row: 0, version: browse.state.version), isFolder: false)?.path, photo, "a file on the disk")
        var (list, table, _) = try aList()
        XCTAssertEqual(BrowseDrop.paths(on: { board.clearContents(); board.writeObjects([URL(fileURLWithPath: photo) as NSURL]); return board }()), [photo])
        XCTAssertEqual(try offered(by: table, list, rows: [0, 1]), [.copy, .copy], "to Finder, and within Blaze")
        XCTAssertEqual(try offered(by: table, list, rows: [1]), [.copy, .copy])
        XCTAssertEqual(BrowseDrop.offers(Dragging(board)), .copy, "as the grid's tiles ask")
        // Into another folder of Browse they don't go at all, as before.
        XCTAssertNil(BrowseDrop.plan(browse, [photo], into: root.appending(path: "Rome").path, allowed: .every, keys: []))
        XCTAssertFalse(browse.put([photo], into: root.appending(path: "Rome").path, .copy))

        // Any other folder's files may be moved by whoever takes them.
        open("Iceland")
        (list, table, _) = try aList()
        XCTAssertEqual(try offered(by: table, list, rows: [1, 2]), [[.copy, .move, .generic], [.copy, .move, .generic]])
        XCTAssertEqual(BrowseDrop.offers(Dragging(board)), [.copy, .move, .generic])
        // It's read once for a drag, and asked again while that goes on.
        let drag = Dragging(board)
        XCTAssertEqual(BrowseDrop.offers(drag), [.copy, .move, .generic])
        board.clearContents()
        XCTAssertEqual(BrowseDrop.offers(drag), [.copy, .move, .generic], "the same drag")
        // A drag that carries nothing readable moves nothing.
        let early = Dragging(board)
        XCTAssertEqual(BrowseDrop.offers(early), .copy)
        // Asked before the files were there, it's asked again.
        board.writeObjects([URL(fileURLWithPath: fountain) as NSURL])
        XCTAssertEqual(BrowseDrop.offers(early), [.copy, .move, .generic], "the same drag, with its files")
        XCTAssertTrue(FileManager.default.fileExists(atPath: photo))
    }

    /// What a drop does goes by the keys and by what the drag's source allows: moved on the same drive, Option copies,
    /// Command moves, and a source that lets its files be copied only gets a copy. Nothing for what's there already and
    /// for a folder into itself. A drag out of Browse may move within Blaze and only copies to another program.
    func testWhatADropDoesGoesByTheKeysAndTheSource() throws {
        open("Iceland")
        let (fountain, day2) = (file("Rome/Fountain.jpg").path, root.appending(path: "Iceland/Day 2").path)
        func plan(_ allowed: NSDragOperation, _ keys: NSEvent.ModifierFlags = []) -> BrowseDrop.Plan? {
            BrowseDrop.plan(browse, [fountain], into: day2, allowed: allowed, keys: keys)
        }
        XCTAssertEqual(plan(.every), .init(sign: .move, how: .usual))
        XCTAssertEqual(plan(.copy, .option), .init(sign: .copy, how: .copy), "Option, as AppKit hands it on")
        XCTAssertEqual(plan(.generic, .command), .init(sign: .generic, how: .move), "Command, as AppKit hands it on")
        XCTAssertEqual(plan([.copy, .move, .generic], .command), .init(sign: .move, how: .move))
        XCTAssertEqual(plan(.copy), .init(sign: .copy, how: .copy), "a source that lets its files be copied only")
        XCTAssertNil(plan(.link))
        XCTAssertNil(plan(.move, .option), "a copy is asked for and the source allows none")
        let none: (String, String) -> BrowseDrop.Plan? = { [browse] what, into in
            BrowseDrop.plan(browse!, [what], into: into, allowed: .every, keys: [])
        }
        XCTAssertNil(none(fountain, root.appending(path: "Rome").path), "it's there already")
        XCTAssertNil(none(root.appending(path: "Iceland").path + "/", day2), "a folder into one of its own")
        XCTAssertNil(none(day2 + "/", day2), "a folder into itself")
        XCTAssertNil(BrowseDrop.plan(browse, [], into: day2, allowed: .every, keys: []))

        // Finder gets the same as Browse itself, and moves them on the same drive (the owner, 2026-12-31). Nobody is told that they may be deleted.
        XCTAssertEqual(BrowseDrop.offers([fountain]), [.move, .copy, .generic])

        // What a drag carries: a folder has a slash at its end, also when Finder names it by a number.
        let (_, table, _) = try aList()
        let numbered = try XCTUnwrap((folder("Iceland/Day 2") as NSURL).fileReferenceURL())
        let carried = BrowseDrop.dragged(drag([file("Rome/Fountain.jpg"), folder("Rome"), numbered], at: .zero, in: table))
        XCTAssertEqual(carried.paths.prefix(2), [fountain, root.appending(path: "Rome").path + "/"])
        XCTAssertEqual(carried.folders.first, root.appending(path: "Rome").path)
        // The drive spells the numbered one its own way: a temporary folder is in /private there.
        XCTAssertEqual(carried.paths.count, 3)
        XCTAssertTrue(carried.paths[2].hasSuffix("/Pictures/Iceland/Day 2/"), carried.paths[2])
        XCTAssertTrue(carried.folders[1].hasSuffix("/Pictures/Iceland/Day 2"), carried.folders[1])
    }

    /// In the list: onto a folder's row the files go into that folder, and onto a file's row or beside the rows into the
    /// folder that's listed. Its own files are there already, so the sign says no and nothing happens.
    func testFilesDroppedInTheListGoIntoTheFolderAtThePointer() throws {
        open("Iceland")
        let (list, table, show) = try aList()
        BrowseDrop.keys = { [] }
        func middle(_ row: Int) -> NSPoint { NSPoint(x: 60, y: table.rect(ofRow: row).midY) }
        func below() -> NSPoint { NSPoint(x: 60, y: table.rect(ofRow: table.numberOfRows - 1).maxY + 12) }
        XCTAssertEqual(list.dropPlace(at: middle(0))?.row, 0)
        XCTAssertEqual(list.dropPlace(at: middle(0))?.folder, root.appending(path: "Iceland/Day 2").path)
        XCTAssertEqual(list.dropPlace(at: middle(2))?.row, -1, "a file's row: the folder that's listed")
        XCTAssertEqual(list.dropPlace(at: below())?.folder, root.appending(path: "Iceland").path)

        // A file of the list onto the folder's row. It's the same drive, so it's moved.
        var d = drag([file("Iceland/Waterfall.jpg")], at: middle(0), in: table)
        XCTAssertEqual(over(table, d), .move)
        XCTAssertTrue(letGo(table, d))
        wait("moved into Day 2") { exists("Iceland/Day 2/Waterfall.jpg") && !exists("Iceland/Waterfall.jpg") }
        wait("gone from the list") { !names().contains("Waterfall.jpg") }
        show()

        // Onto the folder that the files are in already: no sign, and nothing happens.
        for point in [middle(2), below()] {
            d = drag([file("Iceland/Geyser.jpg")], at: point, in: table)
            XCTAssertEqual(over(table, d), [])
            XCTAssertFalse(letGo(table, d))
        }
        settle()
        XCTAssertTrue(exists("Iceland/Geyser.jpg"))

        // From another folder, as from Finder, beside the rows: into the folder that's listed. With Option it's a copy.
        // A ring around what's in sight shows it, as in the grid, and a folder's row has the table's own sign.
        let ringed = { (table as? BrowseNSTable)?.ringed }
        d = drag([file("Rome/Fountain.jpg")], at: below(), in: table)
        XCTAssertEqual(over(table, d), .move)
        XCTAssertEqual(ringed(), true)
        d.draggingLocation = table.convert(middle(0), to: nil)
        XCTAssertEqual(over(table, d), .move)
        XCTAssertEqual(ringed(), false, "over a folder's row")
        d.draggingLocation = table.convert(below(), to: nil)
        XCTAssertEqual(over(table, d), .move)
        XCTAssertEqual(ringed(), true)
        table.draggingEnded(d)
        XCTAssertEqual(ringed(), false, "the drag is over")
        BrowseDrop.keys = { .option }
        d = drag([file("Rome/Fountain.jpg")], at: below(), in: table, allowed: .copy)
        XCTAssertEqual(over(table, d), .copy)
        XCTAssertEqual(ringed(), true)
        XCTAssertTrue(letGo(table, d))
        XCTAssertEqual(ringed(), false, "let go")
        wait("copied") { exists("Iceland/Fountain.jpg") && names().contains("Fountain.jpg") }
        XCTAssertTrue(exists("Rome/Fountain.jpg"), "the one it was copied from")
        BrowseDrop.keys = { [] }

        // A whole folder goes the same way, with everything in it. Not into itself.
        show()
        d = drag([folder("Rome")], at: middle(0), in: table)
        XCTAssertEqual(over(table, d), .move)
        XCTAssertTrue(letGo(table, d))
        wait("the folder moved") { exists("Iceland/Day 2/Rome/Fountain.jpg") && !exists("Rome") }
        d = drag([folder("Iceland/Day 2")], at: middle(0), in: table)
        XCTAssertEqual(over(table, d), [], "a folder onto itself")
    }

    /// A file that's listed inside an open folder is in that folder, so a drop on it goes there, as in Finder.
    func testADropOnAFileInsideAnOpenFolderGoesIntoThatFolder() throws {
        try picture(4).write(to: root.appending(path: "Iceland/Day 2/Ice cave.jpg"))
        open("Iceland")
        let (list, table, show) = try aList()
        BrowseDrop.keys = { [] }
        browse.setOpen(BrowseAt(row: 0, version: browse.state.version), true)
        wait("Day 2 is open") { names().starts(with: ["Day 2", "Ice cave.jpg"]) }
        show()
        let inside = NSPoint(x: 60, y: table.rect(ofRow: 1).midY)
        XCTAssertEqual(list.dropPlace(at: inside)?.folder, root.appending(path: "Iceland/Day 2").path)
        XCTAssertEqual(list.dropPlace(at: inside)?.row, 0, "the folder's row shows it")
        let d = drag([file("Iceland/Geyser.jpg")], at: inside, in: table)
        XCTAssertEqual(over(table, d), .move)
        XCTAssertTrue(letGo(table, d))
        wait("moved into Day 2") { exists("Iceland/Day 2/Geyser.jpg") && !exists("Iceland/Geyser.jpg") }
        // And what's in Day 2 already stays where it is.
        show()
        XCTAssertEqual(over(table, drag([file("Iceland/Day 2/Ice cave.jpg")], at: inside, in: table)), [])
    }

    /// In the grid: onto a folder's tile, which shows it, or anywhere else for the folder that's listed, which a ring
    /// around everything shows. Both are gone when the drag leaves.
    func testFilesDroppedInTheGridGoIntoTheFolderWhoseTileIsThere() throws {
        open("Iceland")
        browse.setGrid(true, columns: 3)
        browse.setSize(124)
        let grid = BrowseGrid.Coordinator(browse)
        let scroll = grid.make()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 470, height: 400), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scroll
        let table = try XCTUnwrap(scroll.documentView as? BrowseNSTable)
        func show() {
            grid.show(browse.state, width: 470)
            draw(table, scroll)
        }
        show()
        BrowseDrop.keys = { [] }
        let lines = lines(470, browse.state.size, scroll)
        func middle(_ item: Int) -> NSPoint {
            NSPoint(
                x: lines.x(item % lines.columns) + lines.tile.width / 2,
                y: table.rect(ofRow: item / lines.columns).minY + lines.tile.height / 2)
        }
        /// The items whose tiles show that a drop would go into them.
        func marked() -> [Int] {
            var items: [Int] = []
            table.enumerateAvailableRowViews { view, _ in
                for tile in (view.view(atColumn: 0) as? NSView)?.subviews.compactMap({ $0 as? BrowseTile }) ?? []
                where tile.dropping { items.append(tile.item) }
            }
            return items.sorted()
        }
        XCTAssertEqual(grid.item(at: middle(0)), 0)
        XCTAssertEqual(grid.item(at: middle(4)), 4)
        XCTAssertNil(grid.item(at: NSPoint(x: 1, y: table.rect(ofRow: 0).minY + 1)), "between the tiles")

        // A file of the grid over the folder's tile, and on over a file's: that's the folder it's in already.
        let d = drag([file("Iceland/Geyser.jpg")], at: middle(0), in: table)
        XCTAssertEqual(over(table, d), .move)
        XCTAssertEqual(grid.aim, .tile(0))
        XCTAssertEqual(marked(), [0])
        XCTAssertFalse(table.ringed)
        d.draggingLocation = table.convert(middle(3), to: nil)
        XCTAssertEqual(over(table, d), [])
        XCTAssertNil(grid.aim)
        XCTAssertEqual(marked(), [])

        // From another folder over a file's tile: everything, for the folder that's listed.
        let other = drag([file("Rome/Fountain.jpg")], at: middle(3), in: table)
        XCTAssertEqual(over(table, other), .move)
        XCTAssertEqual(grid.aim, .all)
        XCTAssertTrue(table.ringed)
        XCTAssertEqual(marked(), [])
        // It leaves.
        table.draggingExited(other)
        XCTAssertNil(grid.aim)
        XCTAssertFalse(table.ringed)
        // Or it ends, which AppKit tells the table after every drag. (The table has no method of its own for that, and
        // calling it raised.)
        XCTAssertEqual(over(table, other), .move)
        XCTAssertTrue(table.ringed)
        table.draggingEnded(other)
        XCTAssertNil(grid.aim)
        XCTAssertFalse(table.ringed)

        // And it's let go on the folder's tile.
        other.draggingLocation = table.convert(middle(0), to: nil)
        XCTAssertEqual(over(table, other), .move)
        XCTAssertEqual(marked(), [0])
        XCTAssertTrue(letGo(table, other))
        XCTAssertEqual(marked(), [], "nothing is shown after the drop")
        wait("moved into Day 2") { exists("Iceland/Day 2/Fountain.jpg") && !exists("Rome/Fountain.jpg") }
    }

    /// In the sidebar: on a folder of the tree or a favorite, files go into it. A folder between two rows above the tree
    /// is still pinned, and the sidebar's own rows only ever pin.
    func testFilesDroppedOnAFolderInTheSidebarGoIntoIt() throws {
        open("Iceland")
        let side = BrowseSidebar.Coordinator(browse)
        let scroll = side.make()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 200, height: 500), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scroll
        let table = try XCTUnwrap(scroll.documentView as? NSTableView)
        side.show(browse.state)
        scroll.layoutSubtreeIfNeeded()
        BrowseDrop.keys = { [] }
        func middle(_ row: Int) -> NSPoint { NSPoint(x: 60, y: table.rect(ofRow: row).midY) }
        let inTree = { [browse] (name: String) in
            side.rows.firstIndex { if case .folder(let i) = $0 { browse!.treeRow(i).name == name } else { false } }
        }
        let favorite = { (name: String) in
            side.rows.firstIndex { if case .place(let place, _) = $0 { place.name == name } else { false } }
        }
        let (rome, day2) = (try XCTUnwrap(inTree("Rome")), try XCTUnwrap(inTree("Day 2")))
        let favoriteRome = try XCTUnwrap(favorite("Rome"))
        let pins = try XCTUnwrap(side.rows.firstIndex(of: .pins))

        // A file onto a folder of the tree.
        var d = drag([file("Iceland/Geyser.jpg")], at: middle(day2), in: table)
        XCTAssertEqual(over(table, d), .move)
        XCTAssertEqual(
            side.drop(d, proposed: day2, .on),
            .put(folder: root.appending(path: "Iceland/Day 2").path, row: day2, plan: .init(sign: .move, how: .usual)))
        XCTAssertTrue(letGo(table, d))
        wait("moved into Day 2") { exists("Iceland/Day 2/Geyser.jpg") && !exists("Iceland/Geyser.jpg") }

        // Onto a favorite, with Command held.
        BrowseDrop.keys = { .command }
        d = drag([file("Iceland/Waterfall.jpg")], at: middle(favoriteRome), in: table, allowed: .generic)
        XCTAssertEqual(over(table, d), .generic)
        XCTAssertTrue(letGo(table, d))
        wait("moved to Rome") { exists("Rome/Waterfall.jpg") && !exists("Iceland/Waterfall.jpg") }
        BrowseDrop.keys = { [] }

        // Onto the folder it's in already: nothing, and a file can't be pinned.
        d = drag([file("Rome/Fountain.jpg")], at: middle(rome), in: table)
        XCTAssertEqual(over(table, d), [])
        XCTAssertFalse(letGo(table, d))
        // A row that's no folder: the heading.
        d = drag([file("Rome/Fountain.jpg")], at: middle(0), in: table)
        XCTAssertEqual(over(table, d), [])

        // A folder between two rows above the tree is pinned, as before, and nothing is moved.
        d = drag([folder("Iceland/Day 2")], at: middle(pins), in: table)
        XCTAssertEqual(side.drop(d, proposed: pins + 1, .above), .pin(0))
        XCTAssertEqual(over(table, d, .above), .copy)
        // On a folder's row it goes into that folder.
        d = drag([folder("Iceland/Day 2")], at: middle(favoriteRome), in: table)
        XCTAssertEqual(over(table, d), .move)
        // The sidebar's own rows only ever pin.
        d = drag([folder("Iceland/Day 2")], at: middle(rome), in: table, from: table)
        XCTAssertNil(side.drop(d, proposed: rome, .on), "in the tree: nothing")
        d = drag([folder("Iceland/Day 2")], at: middle(favoriteRome), in: table, from: table)
        XCTAssertEqual(side.drop(d, proposed: favoriteRome, .on), .pin(0))
        settle()
        XCTAssertTrue(exists("Iceland/Day 2/Geyser.jpg"), "nothing was moved by those")
        XCTAssertFalse(exists("Rome/Day 2"))
    }

    // MARK: Buttons beside the photo

    /// The sign in the photo's corner, and the buttons below the thumbnails: they do what they say while Browse's list has the keys, too. The same commands from a key or the menu are about the
    /// rows then. The X did nothing, and the circle would have checked the blue rows (the owner, 2026-12-31).
    func testTheButtonsBesideThePhotoDoWhatTheySay() throws {
        open("Iceland")
        let at = { BrowseAt(row: $0, version: self.browse.state.version) }
        browse.click(at(1))
        wait("in the viewer") { inViewer() == ["Black beach.jpg"] }
        XCTAssertTrue(core.browse_check(browse.state.version, 3, false))
        browse.pickThrough(at(2))
        browse.takeKeys()
        wait("one is checked, and the list has the keys") { browse.checkedFiles.count == 1 && browse.state.hasKeys }
        // The circle is about the photo on screen, and not about the two blue rows.
        core.panel_action("toggle_selected")
        wait("the photo as well") { browse.checkedFiles.count == 2 }
        XCTAssertEqual(browse.state.selected, 2, "the rows stay blue")
        XCTAssertTrue(browse.state.hasKeys)
        // From the menu it's about the rows.
        core.menu_action("deselect_all")
        wait("no blue row") { browse.state.selected == 0 }
        XCTAssertEqual(browse.checkedFiles.count, 2)
        core.panel_action("deselect_all")
        wait("nothing is checked") { browse.checkedFiles.count == 0 }
    }

    /// And that's the way those buttons go.
    func testThePanelsButtonsDontGoThroughTheMenu() throws {
        let sources = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../../Sources/BlazeViewerMac")
        for file in ["SelectionViews.swift", "InspectorPanel.swift", "FolderTreePanel.swift"] {
            let text = try String(contentsOf: sources.appending(path: file), encoding: .utf8)
            let menu = text.components(separatedBy: "menuAction(").dropFirst().filter { !$0.hasPrefix("CoreModel.configureSlots") }
            XCTAssertEqual(menu.count, 0, file)
            XCTAssertTrue(text.contains("model.panelAction("), file)
        }
    }

    /// What a drag to Finder does on the same drive: another program takes files and a folder out of the listed one. They go from the list, also the one on screen and a checked one, and are back
    /// after its Undo.
    func testFilesThatFinderTakesAwayAndBringsBack() throws {
        open("Iceland")
        browse.click(BrowseAt(row: 1, version: browse.state.version))
        wait("in the viewer") { inViewer() == ["Black beach.jpg"] }
        XCTAssertTrue(core.browse_check(browse.state.version, 3, false))
        wait("checked") { browse.checkedFiles.count == 1 }
        func names() -> [String] { (0..<browse.state.rows).compactMap { browse.row(BrowseAt(row: $0, version: browse.state.version))?.name } }
        let before = names()
        let went = [before[0], before[1], before[3]]
        let there = root.appending(path: "Taken")
        try FileManager.default.createDirectory(at: there, withIntermediateDirectories: false)
        for name in went { try FileManager.default.moveItem(at: root.appending(path: "Iceland/" + name), to: there.appending(path: name)) }
        core.browse_folder_changed(root.appending(path: "Iceland").path) // as the Mac tells it
        wait("gone from the list") { names() == before.filter { !went.contains($0) } }
        for name in went { try FileManager.default.moveItem(at: there.appending(path: name), to: root.appending(path: "Iceland/" + name)) }
        core.browse_folder_changed(root.appending(path: "Iceland").path) // as the Mac tells it
        wait("back in the list") { names() == before }
    }

    // MARK: View > Hide Sidebar

    /// The core remembers whether the sidebar is there. The menu item says which way it goes, and is only there to
    /// choose while Browse is on screen. The Mac's favorites and drives aren't asked for while nobody sees them.
    func testTheSidebarCanBeHidden() throws {
        let reads = Reads()
        let places = BrowsePlaces(reading: { reads.one() }, { reads.one() })
        let model = BrowseModel(core: core, on: true, places: places) { [weak self] in self?.work() }
        func settle(_ seconds: TimeInterval = 0.15) {
            let end = Date().addingTimeInterval(seconds)
            while Date() < end {
                work()
                model.refresh()
                RunLoop.main.run(until: Date().addingTimeInterval(0.005))
            }
        }
        func until(_ count: Int, _ what: String) {
            let end = Date().addingTimeInterval(5)
            while Date() < end, reads.count != count { settle(0.02) }
            settle()
            XCTAssertEqual(reads.count, count, what)
        }
        let front = {
            NotificationCenter.default.post(name: NSApplication.didBecomeActiveNotification, object: nil)
            settle(0.03)
        }
        // Whoever runs this has settings of their own: the sidebar is there again afterwards.
        defer {
            reads.hold(false)
            core.browse_set_sidebar(true)
            core.browse_show(false)
        }
        let item = NSMenuItem(title: "", action: nil, keyEquivalent: "")
        model.sidebarItem = item
        core.browse_set_sidebar(true)
        model.refresh()
        XCTAssertFalse(item.isEnabled, "no Browse on screen, no sidebar to hide")

        core.browse_show(true)
        model.refresh()
        XCTAssertTrue(model.sidebar)
        XCTAssertEqual(item.title, "Hide Sidebar")
        XCTAssertTrue(item.isEnabled)
        until(2, "Browse opens with its sidebar: Favorites and drives, once each")

        model.toggleSidebar()
        XCTAssertFalse(model.sidebar)
        XCTAssertFalse(core.browse_sidebar(), "the core has it, to remember")
        XCTAssertEqual(item.title, "Show Sidebar")
        XCTAssertTrue(item.isEnabled)
        for _ in 0..<3 { front() }
        until(2, "hidden, nobody is asked")

        model.toggleSidebar()
        XCTAssertTrue(model.sidebar)
        XCTAssertEqual(item.title, "Hide Sidebar")
        until(4, "there again: asked again")

        // The same with a sidebar that went by the edge.
        model.chooseList(20, past: false)
        XCTAssertEqual(item.title, "Show Sidebar")
        for _ in 0..<3 { front() }
        until(4, "nobody is asked for a strip")
        model.chooseList(200, past: false)
        XCTAssertEqual(item.title, "Hide Sidebar")
        until(6, "and back")

        core.browse_show(false)
        model.refresh()
        XCTAssertFalse(item.isEnabled)
    }

    /// Hidden, the sidebar leaves its room to the list, as in Finder: the pane stays as wide as it was. That room isn't
    /// the list's own width, which is kept for when the sidebar is back.
    func testTheListGetsTheHiddenSidebarsRoom() {
        let widths = { (room: CGFloat, something: Bool, sidebar: Bool) in
            BrowsePane.widths(room: room, treeWidth: 160, listWidth: 340, something: something, sidebar: sidebar)
        }
        let shown = widths(800, true, true)
        XCTAssertEqual(shown.tree, 160)
        XCTAssertEqual(shown.list, 340)
        XCTAssertEqual(shown.extra, 0)
        let hidden = widths(800, true, false)
        XCTAssertNil(hidden.tree)
        XCTAssertEqual(hidden.list, 160 + 1 + 340, "as wide as both were, with the line between them")
        XCTAssertEqual(hidden.list - hidden.extra, 340, "the list's own width")
        // Where there's no room for a sidebar anyway, hiding it changes nothing.
        let narrow = widths(300, true, false)
        XCTAssertNil(narrow.tree)
        XCTAssertEqual(narrow.list, 300)
        XCTAssertEqual(widths(300, true, true).list, 300)
        // Nothing to put in one.
        XCTAssertNil(widths(800, false, true).tree)
        XCTAssertEqual(widths(800, false, false).list, 340)
        // Not more than there's room for.
        XCTAssertEqual(widths(450, true, false).list, 450)
    }

    /// In a small window the usual width would end in the middle of the toolbar's arrows. Until somebody drags the edge, it ends in the gap before them.
    func testTheEdgeStaysClearOfTheToolbarsButtons() {
        let pane = { (window: CGFloat, sidebar: Bool) -> CGFloat in
            let w = BrowsePane.widths(
                room: window - 360, treeWidth: 160, listWidth: 340, something: true, sidebar: sidebar, endsBy: window - 632)
            return w.list + (w.tree.map { $0 + 1 } ?? 0)
        }
        XCTAssertEqual(pane(1097, true), 465)
        XCTAssertEqual(pane(1097, false), 465, "the same without the sidebar")
        XCTAssertEqual(pane(1133, true), 501)
        XCTAssertEqual(pane(1600, true), 501, "not wider than usual")
        XCTAssertEqual(pane(980, true), 160 + 1 + 230, "names and sizes still fit")
        // It never jumps while the window gets smaller.
        for window in stride(from: CGFloat(1400), to: 900, by: -1) {
            XCTAssertLessThanOrEqual(abs(pane(window, true) - pane(window - 1, true)), 1, "\(window)")
        }
        // Dragged from elsewhere, it catches in the gap.
        XCTAssertEqual(BrowsePane.dragged(310, from: 400, tree: 161, gap: 465), 304)
        XCTAssertEqual(BrowsePane.dragged(298, from: 250, tree: 161, gap: 465), 304)
        XCTAssertEqual(BrowsePane.dragged(320, from: 400, tree: 161, gap: 465), 320)
        XCTAssertEqual(BrowsePane.dragged(310, from: 400, tree: 161, gap: nil), 310)
    }

    /// The first drag of all, in a small window, begins in the gap. The edge follows the pointer from the first point on, both ways. One that comes from
    /// elsewhere catches there.
    func testADragThatBeginsInTheGapFollowsThePointer() throws {
        open("Iceland")
        let model = CoreModel(testPlaces: BrowsePlaces(favorites: [], drives: []))
        let (window, room) = (CGFloat(1097), CGFloat(1097 - 360))
        let pane = BrowsePane(model: model, browse: browse, room: room, gap: window - 632)
        // As wide as the room there is, or the window would shrink to the pane and leave the edge nowhere to go.
        let view = NSHostingView(rootView: pane.frame(width: room, height: 400, alignment: .leading))
        let host = NSWindow(contentRect: NSRect(x: 0, y: 0, width: room, height: 400), styleMask: [.borderless], backing: .buffered, defer: false)
        host.isReleasedWhenClosed = false
        host.contentView = view
        func settle() { RunLoop.main.run(until: Date().addingTimeInterval(0.02)); view.layoutSubtreeIfNeeded() }
        settle()
        func all(_ v: NSView) -> [ResizeEdge] { (v as? ResizeEdge).map { [$0] } ?? v.subviews.flatMap(all) }
        func edge() throws -> ResizeEdge { try XCTUnwrap(all(view).max { $0.convert($0.bounds, to: nil).minX < $1.convert($1.bounds, to: nil).minX }) }
        func line() throws -> CGFloat { try edge().convert(edge().bounds, to: nil).minX + ResizeEdge.inside }
        func press(_ type: NSEvent.EventType, _ x: CGFloat) throws {
            let event = NSEvent.mouseEvent(
                with: type, location: NSPoint(x: x, y: 100), modifierFlags: [], timestamp: 0, windowNumber: host.windowNumber, context: nil, eventNumber: 0,
                clickCount: 1, pressure: 1)
            XCTAssertTrue(try edge().takes(try XCTUnwrap(event)))
            settle()
        }
        XCTAssertFalse(browse.listIsChosen)
        let began = try line()
        XCTAssertEqual(began, 465, accuracy: 1, "in the gap")
        try press(.leftMouseDown, began)
        for by in Array(1...14) + Array((-14)...13).reversed() {
            try press(.leftMouseDragged, began + CGFloat(by))
            XCTAssertEqual(try line(), began + CGFloat(by), accuracy: 0.6, "\(by) points from where it began")
        }
        try press(.leftMouseDragged, began + 60)
        try press(.leftMouseUp, began + 60)
        XCTAssertTrue(browse.listIsChosen)
        XCTAssertTrue(browse.listIsPast)
        XCTAssertEqual(try line(), began + 60, accuracy: 0.6)
        // Back from there.
        try press(.leftMouseDown, began + 60)
        try press(.leftMouseDragged, began + 9)
        XCTAssertEqual(try line(), began + 9, accuracy: 0.6)
        try press(.leftMouseDragged, began + 5)
        XCTAssertEqual(try line(), 465, accuracy: 0.6, "it catches")
        XCTAssertFalse(browse.listIsPast, "and gives way from now on")
        try press(.leftMouseUp, began + 5)
    }

    /// Browse in a window of its own, with the mouse at its edge. `line`: where the edge is. `press`: the mouse there. `edges`: how many there are to drag, 2 with the sidebar.
    private func draggedPane(_ browse: BrowseModel? = nil, room: CGFloat, gap: CGFloat?) -> (
        line: () throws -> CGFloat, press: (NSEvent.EventType, CGFloat) throws -> Void, edges: () -> Int
    ) {
        let model = CoreModel(testPlaces: BrowsePlaces(favorites: [], drives: []))
        let browse = browse ?? self.browse!
        browse.refresh()
        let pane = BrowsePane(model: model, browse: browse, room: room, gap: gap)
        // With the sidebar, the line between the two comes on top of the room there is.
        let view = NSHostingView(rootView: pane.frame(width: room + 1, height: 400, alignment: .leading))
        let host = NSWindow(contentRect: NSRect(x: 0, y: 0, width: room + 1, height: 400), styleMask: [.borderless], backing: .buffered, defer: false)
        host.isReleasedWhenClosed = false
        host.contentView = view
        func settle() { RunLoop.main.run(until: Date().addingTimeInterval(0.02)); view.layoutSubtreeIfNeeded() }
        settle()
        func all(_ v: NSView) -> [ResizeEdge] { (v as? ResizeEdge).map { [$0] } ?? v.subviews.flatMap(all) }
        func edge() throws -> ResizeEdge { try XCTUnwrap(all(view).max { $0.convert($0.bounds, to: nil).minX < $1.convert($1.bounds, to: nil).minX }) }
        func line() throws -> CGFloat { settle(); return try edge().convert(edge().bounds, to: nil).minX + ResizeEdge.inside }
        func press(_ type: NSEvent.EventType, _ x: CGFloat) throws {
            let event = NSEvent.mouseEvent(
                with: type, location: NSPoint(x: x, y: 100), modifierFlags: [], timestamp: 0, windowNumber: host.windowNumber, context: nil, eventNumber: 0,
                clickCount: 1, pressure: 1)
            XCTAssertTrue(try edge().takes(try XCTUnwrap(event)))
            settle()
        }
        return (line, press, { settle(); return all(view).count })
    }

    /// Dragged on to the left, past where the list is as narrow as it gets, the sidebar goes, just as in a window that gets narrower. What's left is a strip, and the edge stays with
    /// the pointer all the way. It's back as soon as there's room for it again, in the same drag or in another one. Whether there is to be a sidebar at all isn't touched by that (the
    /// owner, 2026-12-31: "when you give the browser enough space, the sidebar reappears unless sidebar is actually off").
    func testDraggingTakesTheSidebarAndBringsItBack() throws {
        open("Iceland")
        browse.treeWidth = 160
        browse.chooseList(300, past: false)
        let item = NSMenuItem(title: "", action: nil, keyEquivalent: "")
        browse.sidebarItem = item
        browse.refresh()
        let (line, press, edges) = draggedPane(room: 740, gap: 640)
        func drag(_ from: CGFloat, _ to: CGFloat) throws {
            try press(.leftMouseDown, from)
            try press(.leftMouseDragged, to)
            try press(.leftMouseUp, to)
            XCTAssertEqual(try line(), to, accuracy: 0.6)
            XCTAssertEqual(item.title, edges() == 2 ? "Hide Sidebar" : "Show Sidebar")
            XCTAssertTrue(item.isEnabled)
        }
        XCTAssertEqual(try line(), 461, accuracy: 0.6)
        try press(.leftMouseDown, 461)
        // To and fro in one drag, as often as somebody likes.
        for round in 1...3 {
            for (pointer, edge, sidebar) in [
                (400, 400, true), (352, 352, true), // both at their narrowest
                (349, 349, false), (268, 268, false), (200, 200, false), (120, 190, false), (262, 262, false), (349, 349, false), // it's gone
                (352, 352, true), (400, 400, true),
            ] as [(CGFloat, CGFloat, Bool)] {
                try press(.leftMouseDragged, pointer)
                XCTAssertEqual(try line(), edge, accuracy: 0.6, "round \(round), pointer at \(pointer)")
                XCTAssertEqual(edges(), sidebar ? 2 : 1, "round \(round), pointer at \(pointer)")
            }
        }
        try press(.leftMouseUp, 400)
        // Let go as a strip, and out again in another drag.
        for _ in 1...2 {
            try drag(try line(), 200)
            XCTAssertEqual(edges(), 1)
            XCTAssertTrue(browse.sidebar && core.browse_sidebar(), "it's still on")
            try drag(200, 340)
            XCTAssertEqual(edges(), 1, "not enough for both yet")
            try drag(340, 420)
            XCTAssertEqual(edges(), 2)
        }
        // A strip has no sidebar to hide. The menu brings it back beside the narrowest list.
        try drag(420, 200)
        browse.toggleSidebar()
        XCTAssertTrue(browse.sidebar && core.browse_sidebar())
        XCTAssertEqual(try line(), 351, accuracy: 0.6)
        XCTAssertEqual(edges(), 2)
        XCTAssertEqual(item.title, "Hide Sidebar")
        // Hidden from the menu, it stays away, however wide the pane gets.
        browse.toggleSidebar()
        defer { core.browse_set_sidebar(true) }
        XCTAssertEqual(try line(), 351, accuracy: 0.6)
        XCTAssertEqual(edges(), 1)
        for (from, to) in [(351, 600), (600, 200), (200, 500)] as [(CGFloat, CGFloat)] {
            try drag(from, to)
            XCTAssertEqual(edges(), 1)
            XCTAssertFalse(browse.sidebar || core.browse_sidebar())
        }
        browse.toggleSidebar()
        XCTAssertEqual(try line(), 500, accuracy: 0.6, "as wide as it was")
        XCTAssertEqual(edges(), 2)
    }

    /// The strip that somebody has dragged Browse to is there again after the next start, and the sidebar still comes back with room for it.
    func testAStripIsAStripAfterTheNextStart() throws {
        let suite = "BrowseStrip-\(UUID().uuidString)"
        let kept = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { kept.removePersistentDomain(forName: suite) }
        open("Iceland")
        for tree in [140.62, 160, 250] as [CGFloat] {
            let first = BrowseModel(core: core, on: true, kept: kept) {}
            first.treeWidth = tree
            first.chooseList(340, past: false)
            let (line, press, edges) = draggedPane(first, room: 740, gap: nil)
            try press(.leftMouseDown, try line())
            try press(.leftMouseDragged, 215)
            try press(.leftMouseUp, 215)
            XCTAssertEqual(edges(), 1)
            let next = BrowseModel(core: core, on: true, kept: kept) {}
            let (line2, press2, edges2) = draggedPane(next, room: 740, gap: nil)
            XCTAssertEqual(try line2(), 215, accuracy: 0.6, "sidebar \(tree)")
            XCTAssertEqual(edges2(), 1)
            // The menu may be made when all of it is there already.
            let item = NSMenuItem(title: "Hide Sidebar", action: nil, keyEquivalent: "")
            item.isEnabled = false
            next.sidebarItem = item
            XCTAssertEqual(item.title, "Show Sidebar")
            XCTAssertTrue(item.isEnabled)
            try press2(.leftMouseDown, 215)
            try press2(.leftMouseDragged, tree + 1 + 190 - 2)
            XCTAssertEqual(edges2(), 1)
            try press2(.leftMouseDragged, tree + 1 + 190 + 1)
            XCTAssertEqual(edges2(), 2)
            XCTAssertEqual(next.treeWidth, tree, "as wide as before")
            try press2(.leftMouseUp, tree + 1 + 190 + 1)
        }
    }

    /// A strip stays as wide as it is in a window of any width, and a window that gives and takes room doesn't bring the sidebar back. What the window has taken, it gives back.
    func testAStripStaysAStripInAnyWindow() {
        for tree in [140, 160, 250] as [CGFloat] {
            let at = { (room: CGFloat, list: CGFloat) in
                BrowsePane.widths(room: room, treeWidth: tree, listWidth: list, something: true, sidebar: true, endsBy: room + 360 - 632)
            }
            for room in stride(from: CGFloat(1000), through: 190, by: -1) {
                let strip = at(room, 260 - tree - 1)
                XCTAssertNil(strip.tree)
                XCTAssertEqual(strip.list, min(260, room), "\(room)")
                XCTAssertEqual(at(room, 190).tree != nil, room >= 330, "\(room)")
            }
        }
    }

    /// Where the window has squeezed the sidebar, the edge still follows the pointer from the first point on, and the sidebar is as wide as before in a wider window.
    func testAStripOutOfASqueezedSidebar() throws {
        open("Iceland")
        browse.treeWidth = 250
        browse.chooseList(300, past: false)
        let (line, press, edges) = draggedPane(room: 400, gap: nil)
        XCTAssertEqual(try line(), 401, accuracy: 0.6, "as wide as there's room")
        XCTAssertEqual(edges(), 2)
        try press(.leftMouseDown, 401)
        for (pointer, sidebar) in [(399, false), (300, false), (399, false), (401, true), (350, false)] as [(CGFloat, Bool)] {
            try press(.leftMouseDragged, pointer)
            XCTAssertEqual(try line(), pointer, accuracy: 0.6)
            XCTAssertEqual(edges(), sidebar ? 2 : 1, "\(pointer)")
        }
        try press(.leftMouseUp, 350)
        XCTAssertEqual(browse.treeWidth, 250)
    }

    /// It goes at the same point, whether the edge is dragged or the window gets narrower (the owner: "if it matches up with how it collapses when you make the window narrow").
    func testTheSidebarGoesAtTheSamePointEitherWay() {
        let tree = BrowsePane.leastTree
        let narrower = { (room: CGFloat) in
            BrowsePane.widths(room: room, treeWidth: tree, listWidth: 190, something: true, sidebar: true).tree != nil
        }
        let least = tree + BrowsePane.leastList
        XCTAssertTrue(narrower(least) && !narrower(least - 1))
        // The edge counts the line between the two as well.
        let dragged = { (whole: CGFloat) in
            let list = BrowsePane.pulled(to: whole, room: 800, treeWidth: tree, sidebar: true)
            return BrowsePane.widths(room: 800, treeWidth: tree, listWidth: list, something: true, sidebar: true)
        }
        XCTAssertNotNil(dragged(least + 1).tree)
        XCTAssertNil(dragged(least).tree)
        XCTAssertEqual(dragged(least).list, least, "and the edge stays where the pointer is")
    }

    /// In a narrow window the sidebar is gone by itself. A drag there doesn't take it from a wide one. The menu can't bring it back there, and says so.
    func testADragInANarrowWindowLeavesTheSidebarOn() throws {
        open("Iceland")
        browse.treeWidth = 160
        browse.chooseList(300, past: false)
        let item = NSMenuItem(title: "", action: nil, keyEquivalent: "")
        browse.sidebarItem = item
        browse.refresh()
        XCTAssertTrue(item.isEnabled)
        let (line, press, _) = draggedPane(room: 320, gap: nil)
        XCTAssertEqual(try line(), 300, accuracy: 0.6)
        XCTAssertEqual(item.title, "Show Sidebar")
        XCTAssertFalse(item.isEnabled)
        try press(.leftMouseDown, 300)
        try press(.leftMouseDragged, 100)
        XCTAssertEqual(try line(), 190, accuracy: 0.6)
        try press(.leftMouseUp, 100)
        XCTAssertTrue(browse.sidebar && core.browse_sidebar())
        let (_, _, edges) = draggedPane(room: 740, gap: nil)
        XCTAssertEqual(edges(), 2, "there again in a wider window")
        XCTAssertEqual(item.title, "Hide Sidebar")
        XCTAssertTrue(item.isEnabled)
    }

    /// Dragged once, a width stays what it is, also the next time.
    func testAChosenWidthIsKept() throws {
        let suite = "BrowseWidth-\(UUID().uuidString)"
        let kept = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { kept.removePersistentDomain(forName: suite) }
        let first = BrowseModel(core: core, on: true, kept: kept) {}
        XCTAssertFalse(first.listIsChosen)
        first.listWidth = 340.5
        XCTAssertTrue(first.listIsChosen)
        XCTAssertTrue(BrowseModel(core: core, on: true, kept: kept) {}.listIsChosen)
        // So is whether it's beyond the toolbar's gap.
        XCTAssertFalse(BrowseModel(core: core, on: true, kept: kept) {}.listIsPast)
        first.chooseList(400, past: true)
        XCTAssertTrue(BrowseModel(core: core, on: true, kept: kept) {}.listIsPast)
        first.chooseList(300, past: false)
        XCTAssertFalse(BrowseModel(core: core, on: true, kept: kept) {}.listIsPast)
        XCTAssertEqual(BrowseModel(core: core, on: true, kept: kept) {}.listWidth, 300)
    }

    /// A chosen width gives way when the window gets narrower and is back when it gets wider, so that the toolbar's buttons don't go across the edge (the owner,
    /// 2026-12-31). One that somebody dragged among the buttons stays where it is.
    func testAChosenEdgeGivesWayToo() {
        let ends = { (window: CGFloat, list: CGFloat, past: Bool) -> CGFloat in
            let w = BrowsePane.widths(
                room: window - 360, treeWidth: 160, listWidth: list, something: true, sidebar: true, endsBy: past ? nil : window - 632)
            return w.list + (w.tree ?? 0) + 1
        }
        XCTAssertEqual([1400, 1100, 1080, 1060, 1100, 1400].map { ends($0, 304, false) }, [465, 465, 448, 428, 465, 465])
        XCTAssertEqual([1400, 1100, 1060].map { ends($0, 360, true) }, [521, 521, 521])
        XCTAssertEqual(ends(1600, 304, false), 465, "it never grows by itself")
        XCTAssertEqual(ends(1100, 200, false), 361, "a narrow one stays narrow")
    }

    // MARK: The eye for the photo in the viewer (a try, 2026-12-29)

    /// The eye of a row or a tile, if it shows one.
    private func eye(in view: NSView?) -> NSView? {
        guard let view else { return nil }
        if view.identifier == BrowseMark.eyeID { return view.isHiddenOrHasHiddenAncestor ? nil : view }
        return view.subviews.lazy.compactMap { self.eye(in: $0) }.first
    }

    /// The picture of a row or a tile: the widest of its images.
    private func picture(in view: NSView) throws -> NSImageView {
        try XCTUnwrap(view.subviews.compactMap { $0 as? NSImageView }.max { $0.frame.width < $1.frame.width })
    }

    /// The photo in the viewer has an eye in front of its picture, in the room where a folder has its triangle. It's there
    /// whatever is selected, also when its row is the only one, so there's no rule to explain. No name moves for it, at
    /// any depth, and there's no outline.
    func testAnEyeMarksThePhotoInTheViewerInTheList() throws {
        try picture(4).write(to: root.appending(path: "Iceland/Day 2/Ice cave.jpg"))
        open("Iceland")
        let (list, table, show) = try aList()
        func cell(_ row: Int) throws -> NSTableCellView {
            let cell = try XCTUnwrap(table.view(atColumn: 0, row: row, makeIfNecessary: true) as? NSTableCellView)
            cell.layoutSubtreeIfNeeded()
            return cell
        }
        func line(_ row: Int) -> NSView? { table.rowView(atRow: row, makeIfNecessary: true) }
        func name(_ row: Int) throws -> CGFloat { try XCTUnwrap(try cell(row).textField).frame.minX }
        show()
        XCTAssertNil(eye(in: try cell(1)), "nothing is in the viewer yet")
        let before = try name(1)

        list.click(row: 1)
        wait("in the viewer") { inViewer() == ["Black beach.jpg"] }
        show()
        XCTAssertEqual(browse.selectedRows, [1])
        let its = try XCTUnwrap(eye(in: try cell(1)), "also while it's the only row that's selected")
        XCTAssertNil(eye(in: try cell(0)))
        XCTAssertNil(eye(in: try cell(2)))
        XCTAssertFalse(outlined(line(1)))
        let room = try picture(in: try cell(1)).frame.minX - its.frame.maxX
        XCTAssertGreaterThanOrEqual(room, 1, "it doesn't touch the picture")
        XCTAssertGreaterThan(its.frame.width, 6)
        XCTAssertEqual(try name(1), before, "no name moves")
        XCTAssertEqual(try name(1), try name(2))

        // Others selected and not this one: the same eye, and no outline.
        browse.pickRows(browse.state.version, [3, 4], keep: false)
        show()
        XCTAssertNotNil(eye(in: try cell(1)))
        XCTAssertFalse(outlined(line(1)))
        // Among several selected.
        browse.toggle(BrowseAt(row: 1, version: browse.state.version))
        show()
        XCTAssertNotNil(eye(in: try cell(1)))
        XCTAssertFalse(outlined(line(1)))

        // It goes with the photo.
        list.click(row: 3)
        wait("another one") { inViewer() == ["Glacier walk.jpg"] }
        show()
        XCTAssertNil(eye(in: try cell(1)))
        XCTAssertNotNil(eye(in: try cell(3)))

        // A file of a folder that's opened in place is further in. Its eye is in front of its own picture.
        let outer = try XCTUnwrap(eye(in: try cell(3))).frame.minX
        browse.setOpen(BrowseAt(row: 0, version: browse.state.version), true)
        wait("opened in place") { names().contains("Ice cave.jpg") }
        show()
        let inner = try XCTUnwrap(names().firstIndex(of: "Ice cave.jpg"))
        XCTAssertEqual(browse.row(inner).depth, 1)
        list.click(row: inner)
        wait("the one inside") { inViewer() == ["Ice cave.jpg"] }
        show()
        let deep = try XCTUnwrap(eye(in: try cell(inner)))
        XCTAssertEqual(deep.frame.minX, outer + 16, accuracy: 0.5, "as far in as its row")
        XCTAssertLessThanOrEqual(deep.frame.maxX, try picture(in: try cell(inner)).frame.minX + 0.5)
        XCTAssertNil(eye(in: try cell(0)), "the photo has it, and not the folder around it")

        // Closed again, the folder says where the photo is: after its name, since the triangle has the eye's place.
        browse.setOpen(BrowseAt(row: 0, version: browse.state.version), false)
        wait("closed") { !names().contains("Ice cave.jpg") }
        wait("its folder") { browse.row(0).here }
        show()
        let folder = try cell(0)
        let after = try XCTUnwrap(eye(in: folder))
        XCTAssertGreaterThanOrEqual(after.frame.minX, try XCTUnwrap(folder.textField).frame.maxX)
        XCTAssertLessThanOrEqual(after.frame.maxX, folder.bounds.maxX)
        XCTAssertEqual(try name(0), try name(1), "no name moves")
    }

    /// In the grid the eye is a badge on the picture's lower left corner, opposite the check, and smaller on a small
    /// picture. No outline there either.
    func testAnEyeMarksThePhotoInTheViewerInTheGrid() throws {
        open("Iceland")
        browse.setGrid(true, columns: 3)
        browse.setSize(124)
        let grid = BrowseGrid.Coordinator(browse)
        let scroll = grid.make()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 470, height: 400), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scroll
        let table = try XCTUnwrap(scroll.documentView as? NSTableView)
        func show() {
            grid.show(browse.state, width: 470)
            draw(table, scroll)
        }
        func tile(_ item: Int) throws -> NSView {
            let across = lines(470, browse.state.size, scroll).columns
            let line = try XCTUnwrap(table.view(atColumn: 0, row: item / across, makeIfNecessary: true))
            line.layoutSubtreeIfNeeded()
            let tile = line.subviews[item % across]
            tile.layoutSubtreeIfNeeded()
            return tile
        }
        show()
        XCTAssertNil(eye(in: try tile(1)))
        browse.click(1)
        wait("in the viewer") { inViewer() == ["Black beach.jpg"] }
        _ = core.browse_check(browse.state.version, 1, false)
        browse.refresh()
        show()
        let badge = try XCTUnwrap(eye(in: try tile(1)), "also while it's the only one selected")
        XCTAssertNil(eye(in: try tile(0)))
        XCTAssertNil(eye(in: try tile(2)))
        XCTAssertFalse(outlined(try tile(1)))
        let photo = try picture(in: try tile(1)).frame
        XCTAssertEqual(badge.frame.size, NSSize(width: 20, height: 20))
        XCTAssertEqual(badge.frame.minX, photo.minX + 3, accuracy: 0.5)
        XCTAssertEqual(badge.frame.maxY, photo.maxY - 3, accuracy: 0.5, "the lower left: a tile counts from the top")
        let mark = try XCTUnwrap(check(in: try tile(1)))
        XCTAssertFalse(mark.frame.intersects(badge.frame), "the check is in the corner opposite")

        browse.setSize(48)
        show()
        let small = try XCTUnwrap(eye(in: try tile(1)))
        let low = try picture(in: try tile(1)).frame
        XCTAssertLessThan(low.height, 48)
        XCTAssertEqual(small.frame.size, NSSize(width: 14, height: 14), "or it would cover a good part of the picture")
        XCTAssertTrue(low.contains(small.frame))
    }

    // MARK: The field for a new name (task #360)

    /// As somebody types: the field has the text, and hears of it.
    private func type(_ text: String, into rename: BrowseRename) {
        rename.field.stringValue = text
        rename.controlTextDidChange(Notification(name: NSControl.textDidChangeNotification, object: rename.field))
    }

    private func isThere(_ file: String) -> Bool { FileManager.default.fileExists(atPath: root.appending(path: file).path) }

    /// Finder's way: the field lies over the name with the part before the ending selected, the row is the selection and
    /// the photo stays. Return takes the name, and the row is selected under it.
    func testTheFieldForANewName() throws {
        open("Iceland")
        let (list, table, show) = try aList()
        let at = { BrowseAt(row: $0, version: self.browse.state.version) }
        list.click(row: 1)
        wait("in the viewer") { inViewer() == ["Black beach.jpg"] }
        show()
        browse.beginName(at(2))
        let (rename, field) = (list.renaming, list.renaming.field)
        XCTAssertTrue(rename.isOpen)
        XCTAssertTrue(field.superview === table, "over the table, and no part of a row")
        XCTAssertEqual(field.stringValue, "Geyser.jpg")
        XCTAssertEqual(field.currentEditor()?.selectedRange, NSRange(location: 0, length: 6), "without the ending")
        XCTAssertEqual(browse.selectedRows, [2])
        settle()
        XCTAssertEqual(inViewer(), ["Black beach.jpg"], "the photo stays")

        // In the row, and beginning where the name does, less the field's own edge.
        show()
        XCTAssertEqual(field.frame.midY, table.rect(ofRow: 2).midY, accuracy: 1)
        let cell = try XCTUnwrap(table.view(atColumn: 0, row: 2, makeIfNecessary: true) as? NSTableCellView)
        cell.layoutSubtreeIfNeeded()
        let name = try XCTUnwrap(cell.textField)
        XCTAssertEqual(field.frame.minX, table.convert(name.bounds, from: name).minX - 6, accuracy: 2)
        XCTAssertLessThanOrEqual(field.frame.maxX, table.frameOfCell(atColumn: 0, row: 2).maxX + 0.5)
        XCTAssertGreaterThan(field.frame.width, 100)

        type("Hot spring.jpg", into: rename)
        XCTAssertEqual(rename.note.words, "")
        rename.take()
        XCTAssertFalse(rename.isOpen)
        XCTAssertNil(field.superview)
        wait("it has its name") { names().contains("Hot spring.jpg") }
        XCTAssertTrue(isThere("Iceland/Hot spring.jpg"))
        XCTAssertFalse(isThere("Iceland/Geyser.jpg"))
        let focus = try XCTUnwrap(browse.state.focus)
        XCTAssertEqual(browse.row(focus).name, "Hot spring.jpg")
        XCTAssertTrue(browse.row(focus).selected, "selected under its new name")
        XCTAssertEqual(inViewer(), ["Black beach.jpg"])
    }

    /// Escape leaves the old name, and so does a name that hasn't changed.
    func testEscapeAndAnUnchangedNameDoNothing() throws {
        open("Iceland")
        let (list, _, show) = try aList()
        let rename = list.renaming
        let before = names()
        browse.beginName(BrowseAt(row: 2, version: browse.state.version))
        type("Something else.jpg", into: rename)
        rename.leave()
        XCTAssertFalse(rename.isOpen)
        XCTAssertNil(rename.field.superview)
        settle()
        show()
        browse.beginName(BrowseAt(row: 2, version: browse.state.version))
        XCTAssertEqual(rename.field.stringValue, "Geyser.jpg", "what was typed before is gone")
        rename.take()
        XCTAssertFalse(rename.isOpen)
        settle()
        XCTAssertEqual(names(), before)
        XCTAssertTrue(isThere("Iceland/Geyser.jpg"))
        // A late one, drawn before the rows changed, opens nothing.
        let old = BrowseAt(row: 2, version: browse.state.version)
        turnTheOrder()
        browse.beginName(old)
        XCTAssertFalse(rename.isOpen)
    }

    /// Blaze is closed while a name is half typed: nobody has confirmed it, so the file keeps its old one.
    func testClosingTheWindowGivesNoName() throws {
        open("Iceland")
        let (list, table, _) = try aList()
        let rename = list.renaming
        browse.beginName(BrowseAt(row: 2, version: browse.state.version))
        type("Hal", into: rename)
        let window = try XCTUnwrap(table.window)
        window.close()
        XCTAssertFalse(rename.isOpen)
        window.contentView = nil
        settle()
        XCTAssertTrue(isThere("Iceland/Geyser.jpg"))
        XCTAssertFalse(isThere("Iceland/Hal.jpg") || isThere("Iceland/Hal"))
    }

    /// The click on the red button comes first, and a click elsewhere takes the name (Fabio, 2026-12-30). One beside the button still does.
    func testTheRedButtonGivesNoName() throws {
        open("Iceland")
        let (list, table, _) = try aList()
        let rename = list.renaming
        let window = try XCTUnwrap(table.window)
        window.styleMask = [.titled, .closable]
        browse.beginName(BrowseAt(row: 2, version: browse.state.version))
        type("Hal", into: rename)
        let button = try XCTUnwrap(window.standardWindowButton(.closeButton))
        let click = { (at: NSPoint, window: NSWindow) in
            try XCTUnwrap(
                NSEvent.mouseEvent(
                    with: .leftMouseDown, location: at, modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber, context: nil,
                    eventNumber: 0, clickCount: 1, pressure: 1))
        }
        // Quit in the question that comes first when files are checked.
        final class Question: NSWindow {
            weak var over: NSWindow?
            override var sheetParent: NSWindow? { over }
        }
        let question = Question(contentRect: NSRect(x: 0, y: 0, width: 200, height: 100), styleMask: [.titled], backing: .buffered, defer: false)
        question.isReleasedWhenClosed = false
        question.over = window
        let quit = try click(NSPoint(x: 100, y: 20), question)
        XCTAssertTrue(quit.window === question)
        rename.clicked(quit)
        XCTAssertTrue(rename.isOpen, "an answer to another question")

        let middle = button.convert(NSPoint(x: button.bounds.midX, y: button.bounds.midY), to: nil)
        let press = try click(middle, window)
        XCTAssertTrue(press.window === window)
        rename.clicked(press)
        XCTAssertTrue(rename.isOpen, "until the window closes")
        XCTAssertEqual(rename.field.stringValue, "Hal")
        rename.clicked(try click(NSPoint(x: window.frame.width - 5, y: middle.y), window))
        XCTAssertFalse(rename.isOpen)
        wait("a click elsewhere takes it") { isThere("Iceland/Hal.jpg") }
    }

    /// Why a name can't be is said under the field while it's typed, in the core's words. Return then keeps the field
    /// open. After a click elsewhere the old name stays.
    func testANameThatCantBe() throws {
        open("Iceland")
        let (list, _, _) = try aList()
        let rename = list.renaming
        browse.beginName(BrowseAt(row: 2, version: browse.state.version))
        XCTAssertEqual(rename.note.words, "")
        type("a/b.jpg", into: rename)
        let why = try XCTUnwrap(browse.trouble(with: "a/b.jpg"))
        XCTAssertEqual(rename.note.words, why)
        XCTAssertFalse(rename.note.isHidden)
        XCTAssertTrue(rename.note.superview === rename.field.superview)
        XCTAssertGreaterThanOrEqual(rename.note.frame.minY, rename.field.frame.maxY, "under the field")
        rename.take()
        XCTAssertTrue(rename.isOpen, "somebody can put it right")
        XCTAssertEqual(rename.note.words, why)
        type("", into: rename)
        XCTAssertEqual(rename.note.words, browse.trouble(with: ""))
        rename.take()
        XCTAssertTrue(rename.isOpen)
        type("Geyser.jpg", into: rename)
        XCTAssertEqual(rename.note.words, "", "the old name is no trouble")
        type("a:b.jpg", into: rename)
        rename.close()
        XCTAssertFalse(rename.isOpen)
        settle()
        XCTAssertTrue(isThere("Iceland/Geyser.jpg"))
        XCTAssertEqual(names().filter { $0.contains("b.jpg") }, [])
    }

    /// The rows are made anew under the field, as they are when Blaze comes to the front and the folder is read again.
    /// What's typed stays, the field goes where its file is now, and the name goes to that file and not to the one
    /// that has its row now. If the file is gone, so is the field.
    func testTheFieldStaysWithItsFile() throws {
        open("Iceland")
        let (list, table, show) = try aList()
        let rename = list.renaming
        browse.beginName(BrowseAt(row: 2, version: browse.state.version))
        type("Hot", into: rename)
        let version = browse.state.version
        try picture(1).write(to: root.appending(path: "Iceland/Aurora.jpg"))
        browse.readAgain()
        wait("read again") { names().contains("Aurora.jpg") }
        XCTAssertNotEqual(browse.state.version, version)
        XCTAssertEqual(names().firstIndex(of: "Geyser.jpg"), 3, "a row further down")
        show()
        XCTAssertTrue(rename.isOpen)
        XCTAssertTrue(rename.field.superview === table)
        XCTAssertEqual(rename.field.stringValue, "Hot")
        XCTAssertEqual(rename.row, 3)
        XCTAssertEqual(rename.field.frame.midY, table.rect(ofRow: 3).midY, accuracy: 1)
        type("Hot spring.jpg", into: rename)
        rename.take()
        wait("it has its name") { names().contains("Hot spring.jpg") }
        XCTAssertFalse(isThere("Iceland/Geyser.jpg"))
        XCTAssertTrue(isThere("Iceland/Black beach.jpg"), "the file that has its old row")
        XCTAssertTrue(isThere("Iceland/Aurora.jpg"))

        show()
        let row = try XCTUnwrap(names().firstIndex(of: "Waterfall.jpg"))
        browse.beginName(BrowseAt(row: row, version: browse.state.version))
        type("Falls", into: rename)
        try FileManager.default.removeItem(at: root.appending(path: "Iceland/Waterfall.jpg"))
        browse.readAgain()
        wait("read again") { !names().contains("Waterfall.jpg") }
        show()
        XCTAssertFalse(rename.isOpen, "its file is gone")
        XCTAssertNil(rename.field.superview)
        settle()
        XCTAssertEqual(names().filter { $0.hasPrefix("Falls") }, [])
    }

    /// Only somebody gives a name: with Return, or by going elsewhere. On Windows the list ended the field by itself when so many files came in that its scroll
    /// bar appeared, and handed over what was typed so far (Armin, 2026-12-30).
    func testNobodyGivesANameButThePerson() throws {
        open("Iceland")
        let (list, table, show) = try aList()
        let rename = list.renaming
        let scroll = try XCTUnwrap(table.enclosingScrollView)
        scroll.scrollerStyle = .legacy // one that takes room, as with a mouse
        show()
        let before = names()
        browse.beginName(BrowseAt(row: 2, version: browse.state.version))
        type("Hot", into: rename)
        let asItWas = { (when: String) in
            show()
            self.settle()
            XCTAssertTrue(rename.isOpen && rename.field.superview === table, when)
            XCTAssertEqual(rename.field.stringValue, "Hot", when)
            XCTAssertNotNil(rename.field.currentEditor(), "it has the keyboard: " + when)
            XCTAssertTrue(self.isThere("Iceland/Geyser.jpg") && !self.isThere("Iceland/Hot"), when)
            XCTAssertEqual(self.browse.path(BrowseAt(row: rename.row ?? -1, version: self.browse.state.version)).map { ($0 as NSString).lastPathComponent }, "Geyser.jpg", when)
        }
        let many = (0..<80).map { root.appending(path: "Iceland/A \($0).jpg") }
        for file in many { try Data("x".utf8).write(to: file) }
        browse.readAgain()
        wait("they're there") { names().count == before.count + 80 }
        asItWas("80 files came in")
        XCTAssertLessThan(scroll.contentView.frame.width, scroll.frame.width - 5, "the scroll bar is there")
        let window = try XCTUnwrap(table.window)
        window.setContentSize(NSSize(width: window.frame.width + 90, height: window.frame.height - 40))
        asItWas("another size")
        window.appearance = NSAppearance(named: .darkAqua)
        asItWas("dark")
        table.scrollRowToVisible(0)
        asItWas("scrolled away from it")
        for file in many { try FileManager.default.removeItem(at: file) }
        browse.readAgain()
        wait("they've gone") { names().count == before.count }
        asItWas("and went")
        type("Hot spring.jpg", into: rename)
        rename.take()
        wait("it has its name") { names().contains("Hot spring.jpg") }
        XCTAssertFalse(isThere("Iceland/Geyser.jpg"))
    }

    /// A click elsewhere gives the name, but not a press that only scrolls or changes a size: on Windows, dragging the pane's edge gave a half-typed one
    /// (Armin, 2026-12-30).
    func testAScrollBarAndAnEdgeAreNoAnswer() throws {
        open("Iceland")
        for n in 0..<80 { try Data("x".utf8).write(to: root.appending(path: "Iceland/A \(n).jpg")) }
        browse.readAgain()
        wait("they're there") { names().count > 80 }
        let (list, table, show) = try aList()
        let (rename, scroll) = (list.renaming, try XCTUnwrap(table.enclosingScrollView))
        scroll.scrollerStyle = .legacy
        show()
        let row = try XCTUnwrap(names().firstIndex(of: "Geyser.jpg"))
        browse.beginName(BrowseAt(row: row, version: browse.state.version))
        type("Hot spring.jpg", into: rename)
        let window = try XCTUnwrap(table.window)
        let press = { (view: NSView, at: NSPoint) in
            let event = NSEvent.mouseEvent(
                with: .leftMouseDown, location: view.convert(at, to: nil), modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber, context: nil, eventNumber: 0,
                clickCount: 1, pressure: 1)
            rename.clicked(try XCTUnwrap(event))
        }
        let bar = try XCTUnwrap(scroll.verticalScroller)
        try press(bar, NSPoint(x: bar.bounds.midX, y: bar.bounds.midY))
        XCTAssertTrue(rename.isOpen, "the scroll bar")
        let header = try XCTUnwrap(table.headerView)
        let name = header.headerRect(ofColumn: 0)
        try press(header, NSPoint(x: name.maxX, y: name.midY))
        XCTAssertTrue(rename.isOpen, "the edge of a column")
        browse.pointerIsAtAnEdge = true
        try press(table, NSPoint(x: 5, y: table.visibleRect.midY))
        XCTAssertTrue(rename.isOpen, "the edge of the pane")
        XCTAssertEqual(rename.field.stringValue, "Hot spring.jpg")
        settle()
        XCTAssertTrue(isThere("Iceland/Geyser.jpg"))
        browse.pointerIsAtAnEdge = false
        try press(header, NSPoint(x: name.midX, y: name.midY))
        XCTAssertFalse(rename.isOpen, "a heading sorts, and that's a click elsewhere")
        wait("it has its name") { isThere("Iceland/Hot spring.jpg") }
    }

    /// What's selected when the field opens: the name without its ending. All of a folder's, and all of a name that's
    /// nothing but an ending.
    func testThePartOfTheNameThatsSelected() {
        let part = { (name: String, folder: Bool) in BrowseRename.stem(of: name, isFolder: folder).length }
        XCTAssertEqual(part("Geyser.jpg", false), 6)
        XCTAssertEqual(part("Back up.tar.gz", false), 11)
        XCTAssertEqual(part("Notes", false), 5)
        XCTAssertEqual(part(".gitignore", false), 10)
        XCTAssertEqual(part("Day 2.5", true), 7)
        XCTAssertEqual(part("Füße 🌋.heic", false), ("Füße 🌋" as NSString).length, "as the text counts")
    }

    /// The right-click menu has Rename, and it opens the field: for a folder with all of its name selected. A new folder
    /// gets its field the same way, when the core says its row has come.
    func testRenameInTheMenuAndANewFolder() throws {
        _ = NSApplication.shared
        open("Iceland")
        let (list, _, show) = try aList()
        let rename = list.renaming
        let menu = NSMenu()
        list.rowMenu(menu, row: 0)
        let item = try XCTUnwrap(menu.items.first { $0.title == "Rename" })
        XCTAssertTrue(NSApp.sendAction(try XCTUnwrap(item.action), to: item.target, from: item))
        XCTAssertTrue(rename.isOpen)
        XCTAssertEqual(rename.field.stringValue, "Day 2")
        XCTAssertEqual(rename.field.currentEditor()?.selectedRange, NSRange(location: 0, length: 5))
        rename.leave()

        browse.makeFolder()
        wait("the new folder is selected") { browse.state.focus.map { browse.row($0).name } == "untitled folder" }
        show()
        // The core asks for its name, and the field opens as soon as the row is drawn.
        wait("the field") { rename.isOpen }
        XCTAssertFalse(browse.waitsForAName)
        XCTAssertEqual(rename.field.stringValue, "untitled folder")
        XCTAssertEqual(rename.field.currentEditor()?.selectedRange, NSRange(location: 0, length: 15))
        type("Day 3", into: rename)
        rename.take()
        wait("it has its name") { names().contains("Day 3") }
        var folder: ObjCBool = false
        XCTAssertTrue(FileManager.default.fileExists(atPath: root.appending(path: "Iceland/Day 3").path, isDirectory: &folder))
        XCTAssertTrue(folder.boolValue)
        XCTAssertFalse(isThere("Iceland/untitled folder"))

        // F2 on a row that's drawn: nothing else changes, and the field opens all the same.
        settle()
        show()
        XCTAssertFalse(rename.isOpen)
        browse.namePicked()
        wait("the field again") { rename.isOpen }
        XCTAssertEqual(rename.field.stringValue, "Day 3")
        rename.leave()
    }

    /// A menu may be open for seconds, and the rows may be read again under it. Rename is then about the file the menu
    /// was opened on: not about nothing, and not about the file that has its row by now. That row is the selection, as it
    /// is after a right-click in Finder, and the photo stays.
    func testRenameFromAMenuThatWasOpenWhileTheRowsChanged() throws {
        _ = NSApplication.shared
        open("Iceland")
        let (list, _, show) = try aList()
        let rename = list.renaming
        list.click(row: 1)
        wait("in the viewer") { inViewer() == ["Black beach.jpg"] }
        show()
        let menu = NSMenu()
        list.rowMenu(menu, row: 2)
        let item = try XCTUnwrap(menu.items.first { $0.title == "Rename" })
        // Meanwhile a file comes that's listed above it.
        try picture(1).write(to: root.appending(path: "Iceland/Aurora.jpg"))
        browse.readAgain()
        wait("read again") { names().contains("Aurora.jpg") }
        show()
        XCTAssertEqual(names()[2], "Black beach.jpg", "its old row is another file's")
        XCTAssertTrue(NSApp.sendAction(try XCTUnwrap(item.action), to: item.target, from: item))
        wait("the field") { rename.isOpen }
        XCTAssertEqual(rename.field.stringValue, "Geyser.jpg")
        XCTAssertEqual(rename.row, 3)
        XCTAssertEqual(browse.selectedRows, [3])
        XCTAssertEqual(inViewer(), ["Black beach.jpg"], "the photo stays")
        rename.leave()

        // And if the file is gone by then, nothing.
        let other = NSMenu()
        show()
        list.rowMenu(other, row: 3)
        let again = try XCTUnwrap(other.items.first { $0.title == "Rename" })
        try FileManager.default.removeItem(at: root.appending(path: "Iceland/Geyser.jpg"))
        browse.readAgain()
        wait("read again") { !names().contains("Geyser.jpg") }
        show()
        XCTAssertTrue(NSApp.sendAction(try XCTUnwrap(again.action), to: again.target, from: again))
        settle()
        XCTAssertFalse(rename.isOpen)
    }

    /// The menu said "Rename 10000 Files…" and "Move 10000 Items to Trash" over a list that said "10,000 items" (the test Mac,
    /// 2026-12-29). A large number is written there as the list under it writes it.
    func testTheMenuWritesALargeNumberAsTheListDoes() {
        let many = 12_000.formatted()
        XCTAssertNotEqual(many, "12000", "this Mac puts something between the thousands")
        XCTAssertEqual(BrowseMenu.renameTitle(12_000, onlyFiles: true), "Rename \(many) Files…")
        XCTAssertEqual(BrowseMenu.renameTitle(12_000, onlyFiles: false), "Rename \(many) Items…")
        XCTAssertEqual(BrowseMenu.trashTitle(12_000), "Move \(many) Items to Trash")
        XCTAssertEqual(BrowseMenu.renameTitle(3, onlyFiles: true), "Rename 3 Files…")
        XCTAssertEqual(BrowseMenu.trashTitle(3), "Move 3 Items to Trash")
        XCTAssertEqual(BrowseMenu.trashTitle(1), "Move to Trash")
    }

    /// The bar takes its room from the end of the list, and the file that brought it is often the last one there (Fabio, 2026-12-30). It stays in sight, and its check goes
    /// away with it when it's unchecked, also while it's just out of sight.
    func testTheBarDoesntCoverWhatWasJustChecked() throws {
        let many = root.appending(path: "Many")
        try FileManager.default.createDirectory(at: many, withIntermediateDirectories: true)
        for i in 10..<50 { try Data().write(to: many.appending(path: "\(i).jpg")) }
        open("Many")
        let (list, table, show) = try aList()
        let window = try XCTUnwrap(table.window)
        let scroll = try XCTUnwrap(table.enclosingScrollView)
        let check = { [unowned self] (row: Int) in
            _ = core.browse_check(browse.state.version, UInt(row), false)
            browse.refresh()
            show()
        }
        let bar = { (there: Bool) in window.setContentSize(NSSize(width: 400, height: there ? 230 : 300)) }
        let last = browse.state.rows - 1
        XCTAssertEqual(last, 39)
        list.click(row: last)
        browse.refresh()
        show()
        XCTAssertTrue(table.visibleRect.contains(table.rect(ofRow: last)))
        check(last)
        XCTAssertNotNil(browse.checkedActions)
        bar(true)
        settle()
        XCTAssertTrue(BrowseHold.sight(scroll).contains(table.rect(ofRow: last)), "the one that was checked")
        let cell = { (row: Int) in table.view(atColumn: 0, row: row, makeIfNecessary: false) as? BrowseNameCell }
        XCTAssertEqual(cell(last)?.showsCheck, true)

        // Just below what's in sight.
        let clip = scroll.contentView
        clip.scroll(to: NSPoint(x: 0, y: clip.bounds.minY - table.rowHeight * 2))
        scroll.reflectScrolledClipView(clip)
        table.layoutSubtreeIfNeeded()
        XCTAssertFalse(table.visibleRect.intersects(table.rect(ofRow: last)))
        XCTAssertNotNil(cell(last), "the table keeps it")
        check(last)
        XCTAssertNil(browse.checkedActions)
        XCTAssertEqual(cell(last)?.showsCheck, false)

        // A row at the top is checked, and nothing moves.
        bar(false)
        list.click(row: 0)
        browse.refresh()
        show()
        table.scrollRowToVisible(0)
        let top = clip.bounds.minY
        check(0)
        bar(true)
        settle()
        XCTAssertEqual(clip.bounds.minY, top, accuracy: 0.5)
    }

    /// The bar for the checked files (task #396): there while something is checked, in whichever folder that is. With `BLAZE_BROWSE_SHOTS` there are pictures of it.
    func testTheBarForCheckedFiles() throws {
        try FileManager.default.createDirectory(at: root.appending(path: "Best of"), withIntermediateDirectories: true)
        for i in 0..<2 { try picture(i).write(to: root.appending(path: "Best of/Sunset \(i + 1).jpg")) }
        open("Iceland")
        XCTAssertNil(browse.checkedActions)
        for i in [1, 3, 5] { _ = core.browse_check(browse.state.version, UInt(i), false) }
        browse.refresh()
        let all = try XCTUnwrap(browse.checkedActions)
        XCTAssertEqual(all.says, "3 checked")
        XCTAssertEqual([all.here, all.can], [true, false], "they're all in here")
        XCTAssertEqual(all.moves, "They're all in this folder already")
        open("Best of")
        let there = try XCTUnwrap(browse.checkedActions)
        XCTAssertTrue(there.can)
        XCTAssertEqual(there.moves, "Move 3 Checked Files to “Best of”")
        XCTAssertEqual(there.copies, "Copy 3 Checked Files to “Best of”")
        XCTAssertEqual(there.trash, "Move 3 Checked Files to Trash")

        BrowseGlass.isDrawn = false
        defer { BrowseGlass.isDrawn = true }
        let model = CoreModel(testPlaces: BrowsePlaces(favorites: [], drives: []))
        func pane(_ room: CGFloat, _ list: CGFloat, _ look: NSAppearance.Name) -> NSHostingView<AnyView> {
            browse.listWidth = list
            let view = NSHostingView(rootView: AnyView(BrowsePane(model: model, browse: browse, room: room, gap: nil).frame(height: 300)))
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: room, height: 300), styleMask: [.borderless], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.appearance = NSAppearance(named: look)
            window.contentView = view
            view.frame.size = view.fittingSize
            for _ in 0..<30 { core.tick(); browse.refresh(); RunLoop.main.run(until: Date().addingTimeInterval(0.01)) }
            view.layoutSubtreeIfNeeded()
            return view
        }
        if let to = ProcessInfo.processInfo.environment["BLAZE_BROWSE_SHOTS"] {
            for (name, room, list) in [("wide", 760, 540), ("middle", 330, 330), ("narrow", 240, 240), ("least", 190, 190)] as [(String, CGFloat, CGFloat)] {
                for (look, called) in [(NSAppearance.Name.aqua, "light"), (.darkAqua, "dark")] {
                    let view = pane(room, list, look)
                    let rep = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
                    view.cacheDisplay(in: view.bounds, to: rep)
                    try XCTUnwrap(rep.representation(using: .png, properties: [:]))
                        .write(to: URL(fileURLWithPath: to).appending(path: "checked-\(name)-\(called).png"))
                }
            }
        }

        browse.putCheckedHere(moving: false)
        wait("the copies") { browse.state.rows == 5 }
        XCTAssertEqual(browse.checkedActions?.says, "3 checked", "copies leave the checks alone")
        browse.uncheckAll()
        browse.refresh()
        XCTAssertNil(browse.checkedActions)
    }

    /// Move to Trash is in a row's right-click menu after Rename, as in Finder (Dom, 2026-12-29). On one of several
    /// selected rows it's all of them, the menu says how many, and the core asks first, as after Command-Delete. On a
    /// row outside the selection it's that row alone. (Nothing is moved here: the Trash is the real one.)
    func testTheMenuMovesToTheTrash() throws {
        _ = NSApplication.shared
        open("Iceland")
        let (list, _, show) = try aList()
        func menu(_ row: Int) -> NSMenu {
            let menu = NSMenu()
            list.rowMenu(menu, row: row)
            menu.update()
            return menu
        }
        func titles(_ menu: NSMenu) -> [String] { menu.items.map { $0.isSeparatorItem ? "-" : $0.title } }
        // One row, with nothing else selected: after Rename, with a line above it and one below.
        let one = titles(menu(5))
        let rename = try XCTUnwrap(one.firstIndex(of: "Rename"))
        XCTAssertEqual(Array(one[rename...].prefix(5)), ["Rename", "Advanced Rename…", "-", "Move to Trash", "-"])
        XCTAssertFalse(one.contains { $0.contains("Immediately") })

        list.click(row: 1)
        list.click(row: 3, with: .shift)
        show()
        XCTAssertEqual(browse.selectedRows, IndexSet(1...3))
        XCTAssertTrue(titles(menu(2)).contains("Move 3 Items to Trash"), "one of the three")
        XCTAssertFalse(titles(menu(2)).contains("Move to Trash"))
        XCTAssertTrue(titles(menu(5)).contains("Move to Trash"), "a row outside means that row alone")

        // Chosen on one of the three: the core asks, about all three, and nothing has gone anywhere.
        let among = try XCTUnwrap(menu(2).items.first { $0.title == "Move 3 Items to Trash" })
        XCTAssertTrue(among.isEnabled)
        XCTAssertTrue(NSApp.sendAction(try XCTUnwrap(among.action), to: among.target, from: among))
        wait("the question") { core.dialog_confirm_to_trash() }
        XCTAssertTrue(core.dialog_message().toString().contains("3"), core.dialog_message().toString())
        XCTAssertEqual(browse.selectedRows, IndexSet(1...3), "still the three")
        core.dialog_confirm_answered(false)
        browse.refresh()
        show()
        XCTAssertEqual(browse.state.rows, 6, "nothing has gone")

        // The number is the core's, the one its question has: a folder and a file inside it are one, with a third file two.
        try picture(1).write(to: root.appending(path: "Iceland/Day 2/Ferry.jpg"))
        browse.setOpen(BrowseAt(row: 0, version: browse.state.version), true)
        wait("the folder is open") { names().prefix(3) == ["Day 2", "Ferry.jpg", "Black beach.jpg"] }
        show()
        list.click(row: 0)
        list.click(row: 2, with: .shift)
        show()
        XCTAssertEqual(browse.selectedRows, IndexSet(0...2))
        XCTAssertTrue(titles(menu(1)).contains("Move 2 Items to Trash"), "\(titles(menu(1)))")
        browse.setOpen(BrowseAt(row: 0, version: browse.state.version), false)
        wait("closed again") { browse.state.rows == 6 }
        show()

        // Chosen on a row outside: that row alone, and no question about the Trash. A test's core leaves the real Trash
        // alone, so the file doesn't go. Blaze then asks what it asks when a Trash refuses: whether to delete for good.
        let waterfall = root.appending(path: "Iceland/Waterfall.jpg")
        let selected = browse.selectedRows
        XCTAssertFalse(selected.contains(5))
        let outside = try XCTUnwrap(menu(5).items.first { $0.title == "Move to Trash" })
        // Something else is selected while the menu is open. It's still about the row it was opened on.
        list.click(row: 1)
        XCTAssertTrue(NSApp.sendAction(try XCTUnwrap(outside.action), to: outside.target, from: outside))
        XCTAssertEqual(browse.selectedRows, [1], "the selection is left alone")
        wait("the Trash refused") { !core.dialog_confirm_to_trash() && core.dialog_message().toString().contains("Waterfall.jpg") }
        XCTAssertTrue(FileManager.default.fileExists(atPath: waterfall.path))
        core.dialog_confirm_answered(false)
        work()
        XCTAssertTrue(FileManager.default.fileExists(atPath: waterfall.path))
    }

    /// On one of several selected rows Rename opens the dialog for all of them (task #369). On a row outside the selection it means that row alone,
    /// with the field in the list, and Advanced Rename has the dialog for it.
    func testRenameIsAboutAllThatAreSelected() throws {
        _ = NSApplication.shared
        open("Iceland")
        let (list, _, show) = try aList()
        list.click(row: 1)
        list.click(row: 3, with: .shift)
        show()
        XCTAssertEqual(browse.selectedRows, IndexSet(1...3))
        func rename(_ row: Int, _ title: String = "Rename") throws -> NSMenuItem {
            let menu = NSMenu()
            list.rowMenu(menu, row: row)
            menu.update()
            return try XCTUnwrap(menu.items.first { $0.title == title }, "\(menu.items.map(\.title))")
        }
        func dialog(_ title: String, _ from: NSMenuItem) throws {
            XCTAssertTrue(NSApp.sendAction(try XCTUnwrap(from.action), to: from.target, from: from))
            wait("the dialog") { core.rename_view().shown }
            XCTAssertEqual(core.rename_view().title.toString(), title)
            core.rename_cancel()
            work()
            XCTAssertFalse(core.rename_view().shown)
        }
        try dialog("Rename 3 Files", try rename(2, "Rename 3 Files…"))
        XCTAssertFalse(list.renaming.isOpen)
        XCTAssertEqual(browse.selectedRows, IndexSet(1...3), "still the three")
        try dialog("Rename 1 File", try rename(5, "Advanced Rename…"))
        XCTAssertEqual(browse.selectedRows, [5], "that row alone")

        let outside = try rename(5)
        XCTAssertTrue(outside.isEnabled)
        XCTAssertTrue(NSApp.sendAction(try XCTUnwrap(outside.action), to: outside.target, from: outside))
        wait("the field") { list.renaming.isOpen }
        XCTAssertEqual(list.renaming.field.stringValue, "Waterfall.jpg")
        XCTAssertEqual(browse.selectedRows, [5], "that row alone")
        list.renaming.leave()

        // And with one row selected it's that row's.
        show()
        XCTAssertTrue(try rename(5).isEnabled)
    }

    /// In the grid the field is under the picture where the name is, as wide as the tile, with its letters in the middle.
    func testTheFieldInTheGrid() throws {
        open("Iceland")
        browse.setGrid(true, columns: 3)
        let grid = BrowseGrid.Coordinator(browse)
        let scroll = grid.make()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scroll
        let table = try XCTUnwrap(scroll.documentView as? NSTableView)
        func show() {
            grid.show(browse.state, width: 400)
            draw(table, scroll)
        }
        show()
        let l = lines(400, browse.state.size, scroll)
        browse.beginName(BrowseAt(row: 2, version: browse.state.version))
        let (rename, field) = (grid.renaming, grid.renaming.field)
        XCTAssertTrue(rename.isOpen)
        XCTAssertTrue(field.superview === table)
        XCTAssertEqual(field.stringValue, "Geyser.jpg")
        XCTAssertEqual(field.alignment, .center)
        show()
        let tile = NSRect(x: l.x(2 % l.columns), y: table.rect(ofRow: 2 / l.columns).minY, width: l.tile.width, height: l.tile.height)
        XCTAssertEqual(field.frame.midX, tile.midX, accuracy: 1)
        XCTAssertEqual(field.frame.width, tile.width - 4, accuracy: 1)
        XCTAssertEqual(field.frame.minY, tile.maxY - BrowseTile.name, accuracy: 1, "where the name begins")
        XCTAssertLessThanOrEqual(field.frame.maxY, tile.maxY)
        type("Hot spring.jpg", into: rename)
        rename.take()
        wait("it has its name") { names().contains("Hot spring.jpg") }
        XCTAssertFalse(isThere("Iceland/Geyser.jpg"))
        // The list comes instead: a field that's open goes with the grid.
        show()
        browse.beginName(BrowseAt(row: 1, version: browse.state.version))
        XCTAssertTrue(rename.isOpen)
        browse.setGrid(false)
        grid.show(browse.state, width: 400)
        XCTAssertFalse(rename.isOpen)
        XCTAssertNil(field.superview)
    }

    /// In the tree: a click lists the folder, the arrow opens it, and going up gives the tree another top.
    func testTheTreeLeadsAround() throws {
        open("Iceland")
        func row(_ name: String) throws -> BrowseTreeRow {
            try XCTUnwrap((0..<browse.treeCount).map { browse.treeRow($0) }.first { $0.name == name })
        }
        browse.clickTree(try row("Rome"))
        wait("Rome") { BrowsePane.title(browse.state) == "Rome" }
        XCTAssertEqual(names(), ["Fountain.jpg"])
        browse.toggleTree(try row("Iceland"))
        wait("opened") { (0..<browse.treeCount).contains { browse.treeRow($0).name == "Day 2" } }
        XCTAssertEqual(BrowsePane.title(browse.state), "Rome", "only the tree")
        let above = browse.state.above
        browse.clickTree(browse.treeRow(0))
        XCTAssertNotEqual(browse.state.above, above)
        XCTAssertEqual(BrowsePane.title(browse.state), "Rome")
        browse.back()
        wait("back") { BrowsePane.title(browse.state) == "Iceland" }
    }

    /// A file that another program saves in the listed folder is there a moment later, and one it takes away is gone (task #362).
    func testWhatOthersPutThereShowsUp() throws {
        open("Iceland")
        wait("it's watched") { browse.watch.paths.contains { $0.hasSuffix("/Iceland") } }
        RunLoop.main.run(until: Date().addingTimeInterval(0.1)) // the folder is opened on a queue
        let new = root.appending(path: "Iceland/A new one.jpg")
        try picture(2).write(to: new)
        wait("the new file") { names().contains("A new one.jpg") }
        let renamed = root.appending(path: "Iceland/Another name.jpg")
        try FileManager.default.moveItem(at: new, to: renamed)
        wait("the new name") { names().contains("Another name.jpg") && !names().contains("A new one.jpg") }
        try FileManager.default.moveItem(at: renamed, to: root.appending(path: "Rome/A new one.jpg"))
        wait("it's gone") { !names().contains("Another name.jpg") }
        let brief = root.appending(path: "Iceland/A brief one.jpg")
        try picture(2).write(to: brief)
        wait("one more") { names().contains("A brief one.jpg") }
        try FileManager.default.removeItem(at: brief)
        wait("deleted") { !names().contains("A brief one.jpg") }
        open("Rome")
        wait("the other folder instead") { browse.watch.paths.allSatisfy { $0.hasSuffix("/Rome") } }
        core.browse_show(false)
        browse.refresh()
        XCTAssertTrue(browse.watch.paths.isEmpty, "nobody sees it")
    }

    /// Pictures of the pane, for looking at it without a screen: BLAZE_BROWSE_SHOTS=a folder.
    func testPictures() throws {
        guard let to = ProcessInfo.processInfo.environment["BLAZE_BROWSE_SHOTS"] else {
            throw XCTSkip("only on request")
        }
        open("Rome")
        browse.click(0)
        open("Iceland")
        let model = CoreModel()
        let views: [(String, CGFloat, () -> Void)] = [
            ("wide", 560, { self.browse.click(2) }), ("checked", 700, { _ = self.core.browse_check(self.browse.state.version, 3, false); self.browse.listWidth = 480 }), ("least", 180, {}),
            ("grid", 560, { self.browse.setGrid(true) }), ("gridleast", 180, {}),
            ("address", 700, { self.browse.setGrid(false) }),
            ("addressnarrow", 330, {}),
            ("addresstyping", 501, {
                self.browse.openAddress()
                self.browse.addressTyped(self.root.path + "/")
                self.wait("offers") { !self.browse.address.offers.isEmpty }
                self.browse.addressMove(back: false)
            }),
            ("addressnowhere", 501, {
                self.browse.addressTyped("/nowhere")
                self.browse.addressGo()
                self.wait("trouble") { !self.browse.address.trouble.isEmpty }
            }),
            ("viewing", 700, {
                self.browse.closeAddress()
                self.browse.listWidth = 480
                let files = (0..<self.browse.state.rows).filter { !self.browse.row($0).isFolder }
                self.browse.pickRows(self.browse.state.version, [files[0], files[2]], keep: false)
                self.browse.viewPicked()
                self.wait("those two") { self.browse.viewing?.here == true && self.browse.state.rows == 2 }
            }),
            ("checkedlist", 700, {
                self.browse.closeViewing()
                self.wait("the folder") { self.browse.viewing == nil && self.browse.state.rows > 2 }
                self.browse.setGrid(false)
                self.browse.listWidth = 480
                for i in [2, 5] { _ = self.core.browse_check(self.browse.state.version, UInt(i), false) }
                self.open("Rome")
                _ = self.core.browse_check(self.browse.state.version, 0, false)
                self.browse.showChecked()
                self.wait("checked") { self.browse.checkedFiles.here && self.browse.state.rows == 4 }
                self.browse.click(1)
            }),
            ("checkedandviewing", 700, {
                self.open("Iceland")
                let files = (0..<self.browse.state.rows).filter { !self.browse.row($0).isFolder }
                self.browse.pickRows(self.browse.state.version, [files[0], files[2]], keep: false)
                self.browse.viewPicked()
                self.wait("those two") { self.browse.viewing?.here == true && self.browse.state.rows == 2 }
            }),
            ("checkedagain", 700, { self.browse.showChecked(); self.wait("checked") { self.browse.checkedFiles.here } }),
            ("checkedpicked", 700, { self.browse.pickRows(self.browse.state.version, [0, 1, 2, 3], keep: false) }),
            ("checkedempty", 700, {
                self.browse.uncheckAll()
                self.wait("none") { self.browse.checkedFiles.count == 0 }
            }),
            ("nothing", 560, { self.open("Iceland"); self.browse.setGrid(false); self.browse.listWidth = 340; self.browse.setFilter("xyz") }),
            ("nothingtoshow", 560, { self.browse.setFilter(""); self.browse.setAllFiles(false); self.open("Tax 2026") }),
            ("allfiles", 700, {
                self.browse.setAllFiles(true)
                self.browse.listWidth = 480
                self.open("Rome")
                self.browse.click(3)
            }),
            ("allfilesgrid", 560, { self.browse.setGrid(true) }),
        ]
        for name in ["Receipts.xlsx", "Notes.txt", "Letter.docx"] {
            for folder in ["Rome", "Tax 2026"] {
                let folder = root.appending(path: folder)
                try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
                try Data(repeating: 65, count: 12_345).write(to: folder.appending(path: name))
            }
        }
        for dark in [true, false] {
            browse.setFilter("")
            browse.setAllFiles(false)
            browse.setGrid(false)
            open("Iceland")
            for (name, room, prepare) in views {
                prepare()
                wait(name) { true }
                let view = NSHostingView(rootView: BrowsePane(model: model, browse: browse, room: room, gap: nil).frame(height: 420))
                let window = NSWindow(
                    contentRect: NSRect(x: 0, y: 0, width: room, height: 420), styleMask: [.borderless], backing: .buffered,
                    defer: false)
                window.isReleasedWhenClosed = false
                window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
                window.contentView = view
                view.frame.size = view.fittingSize
                for _ in 0..<60 {
                    core.tick()
                    browse.refresh()
                    RunLoop.main.run(until: Date().addingTimeInterval(0.01))
                }
                view.layoutSubtreeIfNeeded()
                let rep = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
                view.cacheDisplay(in: view.bounds, to: rep)
                let png = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
                try png.write(to: URL(fileURLWithPath: to).appending(path: "\(name)-\(dark ? "dark" : "light").png"))
                XCTAssertEqual(table(in: view).count, room >= 330 ? 2 : 1)
            }
        }
    }
}

/// A drag as a table is told about it, with what's dragged on a pasteboard of its own.
@MainActor
private final class FakeDrag: NSObject, @preconcurrency NSDraggingInfo {
    private static var count = 900_000
    let draggingPasteboard = NSPasteboard.withUniqueName()
    let draggingSourceOperationMask: NSDragOperation
    var draggingLocation: NSPoint
    let draggingSource: Any?
    let draggingSequenceNumber: Int
    let draggingDestinationWindow: NSWindow?
    var draggedImageLocation: NSPoint { draggingLocation }
    var draggedImage: NSImage? { nil }
    var draggingFormation: NSDraggingFormation = .default
    var animatesToDestination = false
    var numberOfValidItemsForDrop = 0
    var springLoadingHighlight: NSSpringLoadingHighlight { .none }

    init(_ what: [URL], at point: NSPoint, in table: NSTableView, allowed: NSDragOperation, from source: Any?) {
        Self.count += 1
        draggingSequenceNumber = Self.count
        draggingSourceOperationMask = allowed
        draggingLocation = table.convert(point, to: nil)
        draggingSource = source
        draggingDestinationWindow = table.window
        super.init()
        draggingPasteboard.clearContents()
        draggingPasteboard.writeObjects(what.map { $0 as NSURL })
    }

    func slideDraggedImage(to screenPoint: NSPoint) {}
    // NSObject has one of this name already, from the days when a drag's source was asked.
    override func namesOfPromisedFilesDropped(atDestination dropDestination: URL) -> [String]? { nil }
    func enumerateDraggingItems(
        options enumOpts: NSDraggingItemEnumerationOptions = [], for view: NSView?, classes classArray: [AnyClass],
        searchOptions: [NSPasteboard.ReadingOptionKey: Any] = [:],
        using block: @escaping (NSDraggingItem, Int, UnsafeMutablePointer<ObjCBool>) -> Void
    ) {}
    func resetSpringLoading() {}
}
