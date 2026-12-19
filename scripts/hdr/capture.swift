// Standalone QA helper. Never link ScreenCaptureKit into the viewer.
import AppKit
import ScreenCaptureKit

struct Failure: LocalizedError {
    let errorDescription: String?
    init(_ reason: String) { errorDescription = reason }
}

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(2)
}

@main
struct Capture {
    @MainActor static func main() async {
        guard #available(macOS 15.0, *) else { fail("Requires macOS 15 or later") }
        let args = CommandLine.arguments
        guard args.count >= 3 else { fail("Expected a PID and capture mode") }
        if args[1] == "preview" {
            do { try await preview(args) } catch { fail(error.localizedDescription) }
            return
        }
        guard let pid = pid_t(args[1]), pid > 0 else { fail("Invalid PID") }
        if args[2] == "toggle" {
            togglePlayback(pid)
            return
        }
        if args[2] == "seek-left" || args[2] == "seek-right" {
            // The Session player seeks while the arrow is held. Target only the test PID.
            let code: CGKeyCode = args[2] == "seek-left" ? 123 : 124
            for down in [true, false] {
                guard let key = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: down)
                else { fail("Could not create test key") }
                key.flags = []
                key.postToPid(pid)
                usleep(30_000)
            }
            return
        }
        guard CGPreflightScreenCaptureAccess() else {
            fail("Screen recording permission unavailable for this terminal")
        }
        do {
            try await capture(pid, canonical: args[2] == "canonical")
        } catch {
            fail(error.localizedDescription)
        }
    }

    // A background window does not always receive a synthetic key event.
    // Press its own menu item without taking focus or posting global keys.
    static func togglePlayback(_ pid: pid_t) {
        guard AXIsProcessTrusted() else { fail("Accessibility permission required for playback") }
        func value(_ element: AXUIElement, _ key: String) -> CFTypeRef? {
            var result: CFTypeRef?
            AXUIElementCopyAttributeValue(element, key as CFString, &result)
            return result
        }
        func children(_ element: AXUIElement) -> [AXUIElement] {
            value(element, kAXChildrenAttribute) as? [AXUIElement] ?? []
        }
        let app = AXUIElementCreateApplication(pid)
        guard let bar = value(app, kAXMenuBarAttribute) else { fail("No test menu bar") }
        let playback = children(bar as! AXUIElement).first {
            value($0, kAXTitleAttribute) as? String == "Playback"
        }
        guard let playback, let menu = children(playback).first,
              let button = children(menu).first(where: { (value($0, kAXTitleAttribute) as? String)?.hasPrefix("Play/Pause") == true }),
              AXUIElementPerformAction(button, kAXPressAction as CFString) == .success
        else { fail("Could not press Playback > Play/Pause") }
    }

    @available(macOS 15.0, *)
    @MainActor static func preview(_ args: [String]) async throws {
        guard args.count == 5, let delay = UInt64(args[4]) else { fail("Invalid Preview arguments") }
        let config = NSWorkspace.OpenConfiguration()
        config.activates = false
        config.createsNewApplicationInstance = true
        config.addsToRecentItems = false
        config.arguments = ["-ApplePersistenceIgnoreState", "YES"]
        let before = NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.Preview")
        let file = URL(fileURLWithPath: args[3])
        let app = try await NSWorkspace.shared.open([file],
            withApplicationAt: URL(fileURLWithPath: "/System/Applications/Preview.app"), configuration: config)
        guard !before.contains(app) else { fail("Preview reused an existing process") }
        defer { app.terminate() }
        try await Task.sleep(for: .milliseconds(delay))
        try await capture(app.processIdentifier, canonical: args[2] == "canonical", title: file.deletingPathExtension().lastPathComponent)
    }

    @available(macOS 15.0, *)
    @MainActor static func capture(_ pid: pid_t, canonical: Bool, title: String? = nil) async throws {
        let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true)
        func area(_ r: CGRect) -> CGFloat { r.width * r.height }
        guard let window = content.windows.filter({ window in
            guard window.owningApplication?.processID == pid, window.windowLayer == 0 else { return false }
            if let title { return window.title?.contains(title) == true }
            return true
        }).max(by: { area($0.frame) < area($1.frame) }) else {
            throw Failure("No visible window for PID \(pid)")
        }
        let display = content.displays.max {
            area($0.frame.intersection(window.frame)) < area($1.frame.intersection(window.frame))
        }
        guard let id = display?.displayID, let screen = NSScreen.screens.first(where: {
            ($0.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)?.uint32Value == id
        }) else { throw Failure("Cannot identify window display") }

        let filter = SCContentFilter(desktopIndependentWindow: window)
        let config = SCStreamConfiguration(preset: canonical
            ? .captureHDRScreenshotCanonicalDisplay : .captureHDRScreenshotLocalDisplay)
        let current = screen.maximumExtendedDynamicRangeColorComponentValue
        let potential = screen.maximumPotentialExtendedDynamicRangeColorComponentValue
        config.showsCursor = false
        config.ignoreShadowsSingleWindow = true
        config.includeChildWindows = false
        config.width = Int(filter.contentRect.width * CGFloat(filter.pointPixelScale))
        config.height = Int(filter.contentRect.height * CGFloat(filter.pointPixelScale))
        let image = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: config)
        guard image.bitsPerComponent >= 10 else { throw Failure("Expected a high bit depth screenshot") }
        let w = image.width, h = image.height
        let info = CGBitmapInfo.floatComponents.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
            | CGImageAlphaInfo.premultipliedLast.rawValue
        guard w > 0, h > 0, w <= 48_000_000 / h,
              let space = CGColorSpace(name: CGColorSpace.extendedLinearSRGB),
              let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 32,
                  bytesPerRow: w * 16, space: space, bitmapInfo: info),
              let pixels = ctx.data else { throw Failure("Cannot allocate linear RGB capture") }
        ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
        let output = FileHandle.standardOutput
        output.write(Data("BH1 \(w) \(h) \(id) \(current) \(potential)\n".utf8))
        withExtendedLifetime(ctx) {
            output.write(Data(bytesNoCopy: pixels, count: w * h * 16, deallocator: .none))
        }
    }
}
