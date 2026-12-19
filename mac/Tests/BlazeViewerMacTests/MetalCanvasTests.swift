import AppKit
import XCTest
@testable import BlazeViewerMac

final class MetalCanvasTests: XCTestCase {
    private final class FlippedHost: NSView {
        override var isFlipped: Bool { true }
    }

    @MainActor
    private func mouse(_ type: NSEvent.EventType, in window: NSWindow, y: CGFloat) throws -> NSEvent {
        try XCTUnwrap(NSEvent.mouseEvent(
            with: type, location: NSPoint(x: 300, y: y), modifierFlags: [],
            timestamp: 0, windowNumber: window.windowNumber, context: nil,
            eventNumber: 1, clickCount: 1, pressure: 1
        ))
    }

    @MainActor
    private func glassWindow() throws -> (NSWindow, MetalCanvasNSView) {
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
        return (window, canvas)
    }

    @MainActor
    func testGlassToolbarPreservesNativeWindowDragHitTesting() throws {
        let (window, canvas) = try glassWindow()
        let host = try XCTUnwrap(canvas.superview)
        let top = window.contentLayoutRect.maxY
        let above = host.convert(NSPoint(x: 300, y: top + 1), from: nil)
        let below = host.convert(NSPoint(x: 300, y: top - 1), from: nil)
        XCTAssertTrue(canvas.frame.contains(above), "Canvas must extend under the toolbar")
        // Returning nil here makes AppKit reposition the whole window as a
        // toolbar drag crosses screens. Ignore the gesture after hit testing.
        XCTAssertTrue(canvas.hitTest(above) === canvas, "Keep the full-size view in the hit path")
        XCTAssertTrue(canvas.hitTest(below) === canvas)
    }

    @MainActor
    func testPressChoosesDragOwnerEvenWhenCrossingToolbar() throws {
        let (window, canvas) = try glassWindow()
        let top = window.contentLayoutRect.maxY
        for y in [top, top + 1] {
            canvas.mouseDown(with: try mouse(.leftMouseDown, in: window, y: y))
            XCTAssertFalse(canvas.canvasPressActive)
            canvas.mouseDragged(with: try mouse(.leftMouseDragged, in: window, y: top - 20))
            XCTAssertFalse(canvas.canvasPressActive)
            canvas.mouseUp(with: try mouse(.leftMouseUp, in: window, y: top - 20))
        }

        canvas.mouseDown(with: try mouse(.leftMouseDown, in: window, y: top - 1))
        XCTAssertTrue(canvas.canvasPressActive)
        canvas.mouseDragged(with: try mouse(.leftMouseDragged, in: window, y: top + 10))
        XCTAssertTrue(canvas.canvasPressActive)
        canvas.mouseUp(with: try mouse(.leftMouseUp, in: window, y: top + 10))
        XCTAssertFalse(canvas.canvasPressActive)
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
        canvas.mouseDown(with: try mouse(.leftMouseDown, in: window, y: window.frame.height - 1))
        XCTAssertTrue(canvas.canvasPressActive)
    }
}
