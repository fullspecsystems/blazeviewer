import AppKit
import XCTest

@testable import BlazeViewerMac

@MainActor
final class WindowFrameSwapTests: XCTestCase {
    /// Takes the title bar off its own window while it's being laid out, as the canvas did at a start into full screen.
    private final class Swapper: NSView {
        var swap: ((NSWindow) -> Void)?
        private(set) weak var oldFrameView: NSView?
        private(set) var swapped = false
        /// Whether the frame view from before the swap was still there right after it.
        private(set) var kept = false

        override func layout() {
            super.layout()
            guard let window, let swap else { return }
            self.swap = nil
            // SwiftUI has such a pool around the views it lays out. It's what frees the frame view in time to crash.
            autoreleasepool {
                oldFrameView = WindowFrameSwap.frameView(of: window)
                swap(window)
            }
            swapped = true
            kept = oldFrameView != nil
        }
    }

    /// In a pool of its own: whatever making a window leaves behind would keep its frame view alive for the whole test.
    private func window(_ mask: NSWindow.StyleMask = [.borderless, .fullSizeContentView]) -> (NSWindow, Swapper) {
        autoreleasepool {
            let window = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: 400, height: 300),
                styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: true)
            window.isReleasedWhenClosed = false
            let swapper = Swapper(frame: NSRect(x: 0, y: 0, width: 400, height: 300))
            swapper.autoresizingMask = [.width, .height]
            window.contentView?.addSubview(swapper)
            swapper.swap = { WindowFrameSwap.set(mask, on: $0) }
            return (window, swapper)
        }
    }

    /// Blaze crashed on every start into full screen (0.10.0 to 0.11.0): the title bar went while AppKit laid the window
    /// out, the window's frame view was freed, and AppKit went on laying it out.
    func testTheOldFrameViewOutlivesALayoutItMayBeIn() {
        // First without AppKit's layout around it, so that a frame view that isn't kept fails here and doesn't crash below.
        let (first, direct) = window()
        direct.layout()
        XCTAssertTrue(direct.swapped)
        XCTAssertFalse(first.styleMask.contains(.titled))
        XCTAssertTrue(direct.kept, "the frame view went with the title bar")
        guard direct.kept else { return }

        // And as it happened: from inside the layout of that very view.
        let (second, inLayout) = window()
        inLayout.needsLayout = true
        autoreleasepool { second.layoutIfNeeded() }
        XCTAssertTrue(inLayout.swapped, "the layout never came by")
        XCTAssertTrue(inLayout.kept)
        XCTAssertFalse(second.styleMask.contains(.titled))

        // It isn't kept for good.
        autoreleasepool { RunLoop.main.run(until: Date(timeIntervalSinceNow: WindowFrameSwap.keeps + 0.5)) }
        XCTAssertNil(direct.oldFrameView)
        XCTAssertNil(inLayout.oldFrameView)
    }

    /// The way back gets a new frame view as well.
    func testPuttingTheTitleBarBackKeepsTheOldFrameViewToo() {
        let (window, _) = window()
        autoreleasepool { WindowFrameSwap.set([.borderless, .fullSizeContentView], on: window) }
        weak var borderless: NSView?
        autoreleasepool {
            borderless = WindowFrameSwap.frameView(of: window)
            WindowFrameSwap.set([.titled, .closable, .resizable], on: window)
        }
        XCTAssertTrue(window.styleMask.contains(.titled))
        XCTAssertNotNil(borderless)
    }
}
