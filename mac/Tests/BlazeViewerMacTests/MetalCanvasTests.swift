import AppKit
import XCTest
@testable import BlazeViewerMac

final class MetalCanvasTests: XCTestCase {
    /// A frame that isn't as large as the canvas is in the middle, and beside Browse it's at the right. The rest has the
    /// colour that's around photos.
    @MainActor
    func testAFrameOfAnotherSizeStaysWhereItBelongs() {
        let canvas = MetalCanvasNSView(frame: NSRect(x: 0, y: 0, width: 900, height: 600))
        XCTAssertEqual(canvas.layer?.contentsGravity, .center)
        canvas.staysAtTheRight = true
        canvas.setFrameSize(NSSize(width: 400, height: 600))
        canvas.layoutSubtreeIfNeeded()
        XCTAssertEqual(canvas.layer?.contentsGravity, .right)
        XCTAssertEqual(canvas.layerContentsPlacement, .right)
        canvas.setFrameSize(NSSize(width: 900, height: 600))
        canvas.staysAtTheRight = false
        XCTAssertEqual(canvas.layer?.contentsGravity, .center)
        canvas.setLetterbox(CGColor(srgbRed: 0, green: 0.5, blue: 1, alpha: 1))
        XCTAssertEqual(canvas.layer?.backgroundColor?.components, [0, 0.5, 1, 1])
    }

    /// Beside Browse nothing of an old frame reaches over the canvas's edge: it was a black strip along it while the window got narrower (the owner, 2026-12-31).
    /// And while a border of the window is dragged, the frame is in the middle, where the photo is.
    @MainActor
    func testAnOldFrameNeverLiesOverBrowse() {
        let canvas = MetalCanvasNSView(frame: NSRect(x: 0, y: 0, width: 900, height: 600))
        let isCut = {
            canvas.layoutSubtreeIfNeeded()
            return canvas.clipsToBounds && canvas.layer?.masksToBounds == true
        }
        XCTAssertFalse(isCut(), "alone it has nothing beside it")
        canvas.staysAtTheRight = true
        XCTAssertTrue(isCut())
        XCTAssertEqual(canvas.layer?.contentsGravity, .right)
        canvas.viewWillStartLiveResize()
        XCTAssertTrue(isCut())
        XCTAssertEqual(canvas.layer?.contentsGravity, .center)
        XCTAssertEqual(canvas.layerContentsPlacement, .center)
        canvas.setFrameSize(NSSize(width: 700, height: 600))
        XCTAssertTrue(isCut())
        XCTAssertEqual(canvas.layer?.contentsGravity, .center)
        canvas.viewDidEndLiveResize()
        XCTAssertEqual(canvas.layer?.contentsGravity, .right, "for Browse's own edge again")
        canvas.staysAtTheRight = false
        XCTAssertFalse(isCut())
        XCTAssertEqual(canvas.layer?.contentsGravity, .center)
    }

    @MainActor
    func testScreenChangeBurstCoalescesWithoutReapplyingUnchangedHeadroom() {
        var edr = CanvasEDR()
        let layer = CAMetalLayer()
        XCTAssertFalse(edr.invalidate(), "no active HDR surface")
        XCTAssertEqual(edr.configure(layer, potential: 16, surfaceReset: true), 16)
        XCTAssertFalse(edr.pending)
        XCTAssertTrue(edr.invalidate())
        for _ in 0..<100 {
            XCTAssertFalse(edr.invalidate(), "only the first notice wakes the pump")
        }
        XCTAssertTrue(edr.pending)
        XCTAssertNil(edr.configure(layer, potential: 16))
        XCTAssertFalse(edr.pending)
        XCTAssertTrue(edr.invalidate())
        XCTAssertEqual(edr.configure(layer, potential: 2), 2, "XDR to another screen")
        XCTAssertTrue(edr.invalidate())
        XCTAssertEqual(edr.configure(layer, potential: 0), 1, "SDR floor")
    }

    @MainActor
    func testScreenRefreshRepairsLayerAndReappliesAfterSurfaceReset() {
        var edr = CanvasEDR()
        let layer = CAMetalLayer()
        XCTAssertEqual(edr.configure(layer, potential: 2, surfaceReset: true), 2)
        layer.colorspace = nil
        layer.wantsExtendedDynamicRangeContent = false
        XCTAssertTrue(edr.invalidate())
        XCTAssertEqual(edr.configure(layer, potential: 2), 2)
        XCTAssertTrue(layer.wantsExtendedDynamicRangeContent)
        XCTAssertEqual(layer.colorspace?.name, CGColorSpace.extendedLinearSRGB)
        XCTAssertTrue(edr.invalidate())
        XCTAssertEqual(edr.configure(layer, potential: 2, surfaceReset: true), 2)
        XCTAssertFalse(edr.pending, "resize already handled the pending notification")
        XCTAssertNil(edr.configure(layer, potential: 2))
    }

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

    /// Notes whether it was shown without Core Animation's own fade.
    private final class ShownLayer: CALayer {
        var shownAtOnce: Bool?
        override var isHidden: Bool {
            didSet { if !isHidden { shownAtOnce = CATransaction.disableActions() } }
        }
    }

    /// Owner report (task #261): the backing was there at once and the video faded in over it, so a
    /// Live Photo flashed black.
    @MainActor
    func testAVideoAppearsTogetherWithItsBacking() {
        let canvas = MetalCanvasNSView(frame: NSRect(x: 0, y: 0, width: 320, height: 200))
        let video = ShownLayer()
        canvas.attachVideoSublayer(video)
        let backing = video.superlayer
        XCTAssertEqual(backing?.isHidden, true, "the photo stays until there's a frame")
        XCTAssertTrue(video.isHidden)
        video.shownAtOnce = nil
        canvas.revealVideoLayer()
        XCTAssertEqual(backing?.isHidden, false)
        XCTAssertFalse(video.isHidden)
        XCTAssertEqual(video.shownAtOnce, true)
        canvas.detachVideoLayer()
        XCTAssertNil(backing?.superlayer)
    }

    /// It hears of every move of the pointer, also where a text lies over it. There the pointer is the text's.
    @MainActor
    func testWhatLiesOnTopHasThePointer() {
        let all = NSRect(x: 0, y: 0, width: 200, height: 100)
        let window = NSWindow(contentRect: all, styleMask: [.borderless], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        let content = NSView(frame: all)
        let canvas = MetalCanvasNSView(frame: all)
        window.contentView = content
        content.addSubview(canvas)
        XCTAssertFalse(canvas.isCovered(at: NSPoint(x: 20, y: 50)))
        content.addSubview(NSView(frame: NSRect(x: 0, y: 0, width: 100, height: 100)))
        XCTAssertTrue(canvas.isCovered(at: NSPoint(x: 20, y: 50)))
        XCTAssertFalse(canvas.isCovered(at: NSPoint(x: 150, y: 50)))
    }
}
