// The placeholder preview provider. What it does depends on the file's first bytes, so the spike
// can drive it from inside the sandbox with nothing but test files:
//
//   QLSPIKE:ALLOC  allocate and touch 64 MB blocks until killed or cancelled (the memory ceiling)
//   QLSPIKE:SLEEP  sleep a second at a time until cancelled (the request timeout)
//   QLSPIKE:CORE   dlopen the real Rust core from the container app's Frameworks and time it
//   anything else  draw a magenta/green checkerboard, so a screenshot shows it was us
//
// Logs durations and counts only (subsystem ca.fullspec.qlspike): never a file name or path.
import CoreGraphics
import Foundation
import QuickLookUI
import os

private let log = Logger(subsystem: "ca.fullspec.qlspike", category: "preview")

/// Seconds since this process started, by the kernel's clock, so dyld and Swift start-up count.
func secondsSinceProcessStart() -> Double {
    var info = kinfo_proc()
    var size = MemoryLayout<kinfo_proc>.stride
    var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
    guard sysctl(&mib, 4, &info, &size, nil, 0) == 0 else { return -1 }
    let start = info.kp_proc.p_un.__p_starttime
    let started = Double(start.tv_sec) + Double(start.tv_usec) / 1e6
    return Date().timeIntervalSince1970 - started
}

private var served = 0

@objc(QLSpikePreviewProvider)
final class PreviewProvider: QLPreviewProvider, QLPreviewingController {
    func providePreview(for request: QLFilePreviewRequest) async throws -> QLPreviewReply {
        served += 1
        let n = served
        log.notice("request \(n, privacy: .public): \(secondsSinceProcessStart(), format: .fixed(precision: 3), privacy: .public) s after process start, pid \(getpid(), privacy: .public)")
        let head: Data
        do {
            let handle = try FileHandle(forReadingFrom: request.fileURL)
            head = try handle.read(upToCount: 16) ?? Data()
            try? handle.close()
        } catch {
            let ns = error as NSError
            log.error("request \(n, privacy: .public): read failed, \(ns.domain, privacy: .public) \(ns.code, privacy: .public)")
            throw error
        }
        log.notice("request \(n, privacy: .public): read \(head.count, privacy: .public) bytes")
        let tag = String(decoding: head, as: UTF8.self)
        if tag.hasPrefix("QLSPIKE:ALLOC") { await allocateUntilStopped(n) }
        if tag.hasPrefix("QLSPIKE:SLEEP") { await sleepUntilCancelled(n) }
        if tag.hasPrefix("QLSPIKE:CORE") { loadCore(n) }

        // OpenSCAD source: its code, highlighted. Never run, never sent to the core.
        if !tag.hasPrefix("QLSPIKE:"), ScadHTML.isScad(request.fileURL) {
            let t0 = DispatchTime.now().uptimeNanoseconds
            let handle = try FileHandle(forReadingFrom: request.fileURL)
            let source = try handle.read(upToCount: ScadHTML.maxBytes + 1) ?? Data()
            try? handle.close()
            let (html, size) = ScadHTML.page(source)
            let ms = Double(DispatchTime.now().uptimeNanoseconds - t0) / 1e6
            log.notice("request \(n, privacy: .public): scad source, \(source.count, privacy: .public) bytes, page \(html.count, privacy: .public) bytes in \(ms, format: .fixed(precision: 1), privacy: .public) ms")
            return QLPreviewReply(dataOfContentType: .html, contentSize: size) { reply in
                reply.stringEncoding = .utf8
                return html
            }
        }

        // A real file, and the core is bundled: draw it with Blaze's readers (Phase 2's ABI).
        if !tag.hasPrefix("QLSPIKE:"), let core = Core.shared,
           let format = Core.formatID(for: request.fileURL) {
            let (image, owned) = try await core.preview(request.fileURL, format: format, maxWidth: 2560, maxHeight: 1600, n: n)
            // Retina: the bitmap's pixels at 2 per point.
            let points = CGSize(width: CGFloat(image.width) / 2, height: CGFloat(image.height) / 2)
            return QLPreviewReply(contextSize: points, isBitmap: true) { context, _ in
                _ = owned  // the pixels live as long as this reply might draw
                context.draw(image, in: CGRect(origin: .zero, size: points))
                log.notice("request \(n, privacy: .public): drawn, \(secondsSinceProcessStart(), format: .fixed(precision: 3), privacy: .public) s after process start")
            }
        }

        let size = CGSize(width: 1280, height: 800)
        return QLPreviewReply(contextSize: size, isBitmap: true) { context, _ in
            drawPattern(context, size)
            log.notice("request \(n, privacy: .public): drawn, \(secondsSinceProcessStart(), format: .fixed(precision: 3), privacy: .public) s after process start")
        }
    }
}

private func drawPattern(_ context: CGContext, _ size: CGSize) {
    let cell: CGFloat = 80
    let magenta = CGColor(red: 1, green: 0, blue: 1, alpha: 1)
    let green = CGColor(red: 0, green: 0.8, blue: 0.2, alpha: 1)
    var y: CGFloat = 0
    while y < size.height {
        var x: CGFloat = 0
        while x < size.width {
            let odd = (Int(x / cell) + Int(y / cell)) % 2 == 1
            context.setFillColor(odd ? magenta : green)
            context.fill(CGRect(x: x, y: y, width: cell, height: cell))
            x += cell
        }
        y += cell
    }
}

private func allocateUntilStopped(_ n: Int) async {
    let chunk = 64 << 20
    let cap = Int(Double(ProcessInfo.processInfo.physicalMemory) * 0.7)
    var blocks: [UnsafeMutableRawPointer] = []
    while blocks.count * chunk < cap {
        guard let p = malloc(chunk) else {
            log.notice("request \(n, privacy: .public): malloc refused at \(blocks.count * 64, privacy: .public) MB")
            break
        }
        memset(p, 0xA5, chunk)  // touch every page, so it is resident and counts
        blocks.append(p)
        log.notice("request \(n, privacy: .public): resident \(blocks.count * 64, privacy: .public) MB")
        try? await Task.sleep(nanoseconds: 20_000_000)
        if Task.isCancelled {
            log.notice("request \(n, privacy: .public): cancelled at \(blocks.count * 64, privacy: .public) MB")
            break
        }
    }
    if blocks.count * chunk >= cap {
        log.notice("request \(n, privacy: .public): reached the spike's own cap, \(blocks.count * 64, privacy: .public) MB, not killed")
    }
    blocks.forEach { free($0) }
}

private func sleepUntilCancelled(_ n: Int) async {
    for second in 1...180 {
        try? await Task.sleep(nanoseconds: 1_000_000_000)
        if Task.isCancelled {
            log.notice("request \(n, privacy: .public): cancelled after \(second, privacy: .public) s")
            return
        }
        log.notice("request \(n, privacy: .public): still waiting, \(second, privacy: .public) s")
    }
}

/// dlopen the core the way the shipping extension would load it (from the container app's
/// Contents/Frameworks), time it, and check one exported symbol resolves.
private func loadCore(_ n: Int) {
    // A --frameworks build links the core at launch, which is the only load the sandbox allows
    // everywhere (see Core.swift); the dlopen below is the Phase 0 measurement, for /Applications.
    if dlsym(rtldDefault, "blaze_preview_render") != nil {
        log.notice("request \(n, privacy: .public): core linked at launch")
        return
    }
    let frameworks = Bundle.main.bundleURL          // …/Contents/PlugIns/QLSpikePreview.appex
        .deletingLastPathComponent()                // …/Contents/PlugIns
        .deletingLastPathComponent()                // …/Contents
        .appendingPathComponent("Frameworks/libblaze_mac_ffi.dylib")
    let t0 = DispatchTime.now().uptimeNanoseconds
    let handle = dlopen(frameworks.path, RTLD_NOW | RTLD_LOCAL)
    let ms = Double(DispatchTime.now().uptimeNanoseconds - t0) / 1e6
    guard let handle else {
        let why = dlerror().map { String(cString: $0) } ?? "unknown"
        log.error("request \(n, privacy: .public): core dlopen FAILED after \(ms, format: .fixed(precision: 1), privacy: .public) ms: \(why, privacy: .public)")
        return
    }
    let symbol = ProcessInfo.processInfo.environment["QLSPIKE_SYMBOL"] ?? "__swift_bridge__$AppCoreHandle$_free"
    let found = dlsym(handle, symbol) != nil
    log.notice("request \(n, privacy: .public): core loaded in \(ms, format: .fixed(precision: 1), privacy: .public) ms; symbol \(symbol, privacy: .public) found: \(found, privacy: .public)")
}
