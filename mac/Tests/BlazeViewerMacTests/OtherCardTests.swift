import AppKit
import SwiftUI
import XCTest

@testable import BlazeViewerMac

/// The card of a selected file that Blaze can't show (task #452).
@MainActor final class OtherCardTests: XCTestCase {
    private static let budget = OtherCard(
        name: "Household budget 2019.numbers", kind: "Numbers Spreadsheet", about: "412 KB · March 3, 2019",
        rows: [["Title", "Household budget"], ["Sheets", "Months, Savings, Cottage"]],
        note: "Blaze Viewer can’t show this file. LibreOffice may remember that you opened it.", open: "Open in LibreOffice")
    private static let setup = OtherCard(
        name: "SETUP.EXE", kind: "Windows Program", about: "1.4 MB · August 24, 1995",
        note: "It could start something on this computer. If you trust it, open it from Finder.")

    private func sheet() -> CGImage {
        let c = CGContext(
            data: nil, width: 400, height: 280, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpace(name: CGColorSpace.sRGB)!,
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
        c.setFillColor(.white)
        c.fill(CGRect(x: 0, y: 0, width: 400, height: 280))
        c.setFillColor(CGColor(srgbRed: 0.2, green: 0.55, blue: 0.4, alpha: 1))
        for (i, h) in [60, 110, 90, 170, 140, 200].enumerated() { c.fill(CGRect(x: 30 + i * 58, y: 20, width: 40, height: h)) }
        return c.makeImage()!
    }

    func testThePixelsOfThePictureInAFile() throws {
        let two = try XCTUnwrap(OtherCard.picture(width: 2, rgba: Data([255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 9, 9, 9, 0, 1, 1, 1, 1, 2, 2, 2, 2])))
        XCTAssertEqual([two.width, two.height], [2, 3])
        XCTAssertNil(OtherCard.picture(width: 0, rgba: Data()))
        XCTAssertNil(OtherCard.picture(width: 7, rgba: Data([1, 2, 3, 4])), "that isn't a whole row")
    }

    /// In a low window, what the file is and the button are still there.
    func testItFitsALowWindow() {
        for height in [900, 420, 260] as [CGFloat] {
            let view = OtherCardView(card: Self.budget, picture: sheet(), opacity: 1, available: CGSize(width: 600, height: height)) {}
            let host = NSHostingView(rootView: view.frame(width: 600, height: height))
            host.frame = NSRect(x: 0, y: 0, width: 600, height: height)
            host.layoutSubtreeIfNeeded()
            XCTAssertLessThanOrEqual(host.fittingSize.height, height)
        }
    }

    /// A whole window with the file browser: the card comes with the row, a click on it leaves the list its keys, and a click beside it brings the photo back.
    func testItComesWithItsRow() throws {
        let root = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        try Data([0, 1, 2, 0, 255, 0]).write(to: root.appending(path: "b thing.qzx"))
        let png = try XCTUnwrap(NSBitmapImageRep(cgImage: sheet()).representation(using: .png, properties: [:]))
        try png.write(to: root.appending(path: "a photo.png"))
        let model = CoreModel(testPlaces: BrowsePlaces(favorites: [], drives: []))
        model.browse.toggle()
        model.browse.goTo(root.path)
        model.browse.setAllFiles(true)
        func wait(_ what: String, _ done: () -> Bool) {
            let end = Date(timeIntervalSinceNow: 20)
            while !done(), Date() < end {
                model.pump()
                RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.01))
            }
            // It failed after a test that had switched texts off for all that came later (2027-01-02), so this says what the list knows.
            let b = model.browse.state
            XCTAssertTrue(done(), "\(what): row \(b.focus ?? -1) of \(b.rows), all \(b.allFiles ?? false), keys \(b.hasKeys), reading \(b.reading), pending \(b.pending), \(b.trouble)")
        }
        wait("both are listed") { model.browse.state.rows == 2 }
        // A click goes by the list that was drawn. One that has changed since then is drawn first, and somebody clicks again.
        func click(_ row: Int) {
            wait("row \(row) is selected") {
                model.browse.click(row)
                return model.browse.state.focus == row
            }
        }
        click(1)
        wait("its card") { model.otherCard?.about.isEmpty == false }
        XCTAssertEqual(model.otherCard?.kind, "QZX File")
        XCTAssertEqual(model.otherCard?.name, "b thing.qzx")
        XCTAssertNil(model.otherCard?.open)
        click(0)
        wait("the photo is back") { model.otherCard == nil }
    }

    /// To look at: `BLAZE_TEXT_SHOTS=folder`.
    func testItToLookAt() throws {
        guard let out = ProcessInfo.processInfo.environment["BLAZE_TEXT_SHOTS"] else { throw XCTSkip("no folder") }
        for (name, card, picture) in [("budget", Self.budget, sheet() as CGImage?), ("setup", Self.setup, nil)] {
            for dark in [true, false] {
                let view = OtherCardView(card: card, picture: picture, opacity: 1, available: CGSize(width: 420, height: 620)) {}
                    .frame(width: 420, height: 620)
                    .background(dark ? Color(white: 0.11) : Color(white: 0.93))
                let host = NSHostingView(rootView: view)
                host.frame = NSRect(x: 0, y: 0, width: 420, height: 620)
                let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
                window.isReleasedWhenClosed = false
                window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
                window.contentView = host
                RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.3))
                let bits = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
                host.cacheDisplay(in: host.bounds, to: bits)
                try XCTUnwrap(bits.representation(using: .png, properties: [:])).write(to: URL(filePath: out).appending(path: "other-\(name)-\(dark ? "dark" : "light").png"))
            }
        }
    }
}
