import AppKit
import XCTest
@testable import BlazeViewerMac

final class MetalCanvasTests: XCTestCase {
    private final class FlippedHost: NSView {
        override var isFlipped: Bool { true }
    }

    @MainActor
    func testGlassToolbarDoesNotStartACanvasDrag() throws {
        _ = NSApplication.shared
        let window = NSWindow(
            contentRect: NSRect(x: 100, y: 100, width: 800, height: 500),
            styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false
        )
        window.titlebarAppearsTransparent = true
        window.toolbar = NSToolbar(identifier: "test")
        let content = try XCTUnwrap(window.contentView)
        let host = FlippedHost(frame: content.bounds)
        content.addSubview(host)
        let canvas = MetalCanvasNSView(frame: host.bounds)
        host.addSubview(canvas)
        content.layoutSubtreeIfNeeded()

        let top = window.contentLayoutRect.maxY
        let above = host.convert(NSPoint(x: 300, y: top + 1), from: nil)
        let below = host.convert(NSPoint(x: 300, y: top - 1), from: nil)
        XCTAssertTrue(canvas.frame.contains(above), "Canvas must extend under the toolbar")
        XCTAssertNil(canvas.hitTest(above), "Empty toolbar space belongs to the window")
        XCTAssertTrue(canvas.hitTest(below) === canvas, "A drag just below the bar should orbit")
    }

    @MainActor
    func testBorderlessCanvasAcceptsDragsAtTheTopEdge() throws {
        _ = NSApplication.shared
        let window = NSWindow(
            contentRect: NSRect(x: 100, y: 100, width: 800, height: 500),
            styleMask: [.borderless, .fullSizeContentView], backing: .buffered, defer: false
        )
        let content = try XCTUnwrap(window.contentView)
        let canvas = MetalCanvasNSView(frame: content.bounds)
        content.addSubview(canvas)
        let point = content.convert(NSPoint(x: 300, y: window.frame.height - 1), from: nil)
        XCTAssertTrue(canvas.hitTest(point) === canvas)
    }
}
