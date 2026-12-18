// The real preview path for the spike (task #172 Phase 2 → 3): the Rust core's C ABI
// (crates/blaze-mac-ffi/include/blaze_preview.h), from the container app's Contents/Frameworks. It is
// weakly linked and its symbols are looked up by name, so the spike still builds and runs without
// the core (the placeholder pattern); the shipping extension links it the ordinary way.
import CoreGraphics
import Foundation
import UniformTypeIdentifiers
import os

private let log = Logger(subsystem: "ca.fullspec.qlspike", category: "core")

private typealias InitFn = @convention(c) () -> Void
private typealias RenderFn = @convention(c) (
    UInt32, UnsafePointer<UInt8>?, Int, UInt32, UInt32, UnsafeMutablePointer<OpaquePointer?>?
) -> Int32
private typealias PixelsFn = @convention(c) (OpaquePointer?, UnsafeMutablePointer<Int>?) -> UnsafePointer<UInt8>?
private typealias SizeFn = @convention(c) (OpaquePointer?) -> UInt32
private typealias FreeFn = @convention(c) (OpaquePointer?) -> Void

struct PreviewFailure: Error { let code: Int32 }

/// dlfcn.h's RTLD_DEFAULT, `((void *)-2)`: a cast macro, so Swift doesn't import it.
let rtldDefault = UnsafeMutableRawPointer(bitPattern: -2)

/// One rendered preview, owning the Rust allocation until CoreGraphics lets go of it.
final class OwnedPreview {
    let handle: OpaquePointer
    private let free: FreeFn
    fileprivate init(handle: OpaquePointer, free: FreeFn) {
        self.handle = handle
        self.free = free
    }
    deinit { free(handle) }
}

final class Core {
    static let shared: Core? = Core()

    private let render: RenderFn
    private let pixels: PixelsFn
    private let width: SizeFn
    private let height: SizeFn
    private let free: FreeFn
    /// One render at a time, off Swift's cooperative pool (the Rust work blocks).
    private let worker = DispatchQueue(label: "ca.fullspec.qlspike.render")

    private init?() {
        // The core is linked at launch, weakly (build.sh --frameworks): dyld maps it before the
        // App Sandbox starts. A dlopen from here is too late wherever the sandbox can't read the
        // container app: in ~/Applications on macOS 27 dyld reported "file system sandbox blocked
        // open()" (2026-12-10), while /Applications happened to be readable.
        let t0 = DispatchTime.now().uptimeNanoseconds
        func sym<T>(_ name: String, _: T.Type) -> T? {
            dlsym(rtldDefault, name).map { unsafeBitCast($0, to: T.self) }
        }
        guard sym("blaze_preview_render", RenderFn.self) != nil else {
            log.error("core not linked: this build has no Contents/Frameworks/libblaze_mac_ffi.dylib")
            return nil
        }
        // Before any reader runs: stray diagnostics (a reader's eprintln!) go nowhere.
        let devnull = open("/dev/null", O_WRONLY)
        if devnull >= 0 { dup2(devnull, STDERR_FILENO); close(devnull) }
        guard let initFn = sym("blaze_preview_init", InitFn.self),
              let render = sym("blaze_preview_render", RenderFn.self),
              let pixels = sym("blaze_preview_pixels", PixelsFn.self),
              let width = sym("blaze_preview_width", SizeFn.self),
              let height = sym("blaze_preview_height", SizeFn.self),
              let free = sym("blaze_preview_free", FreeFn.self)
        else {
            log.error("core is missing the preview ABI")
            return nil
        }
        initFn()
        (self.render, self.pixels, self.width, self.height, self.free) = (render, pixels, width, height, free)
        let ms = Double(DispatchTime.now().uptimeNanoseconds - t0) / 1e6
        log.notice("core linked at launch; bound and initialized in \(ms, format: .fixed(precision: 1), privacy: .public) ms")
    }

    /// The ABI's format id for a file's type, or nil if it isn't on the list.
    static func formatID(for url: URL) -> UInt32? {
        let type = (try? url.resourceValues(forKeys: [.contentTypeKey]))?.contentType
        let table: [(String, UInt32)] = [
            ("com.autodesk.dxf", 1), ("org.libreoffice.dxf-document", 1),
            ("com.autodesk.dwg", 2),
            ("io.3mf.3mf", 3), ("com.bambulab.3mf", 3),
            ("org.iso.step", 4), ("com.bambulab.step", 4),
        ]
        if let type {
            for (id, format) in table where UTType(id).map({ type.conforms(to: $0) }) == true {
                return format
            }
        }
        return nil
    }

    /// Read and render `url` on the worker queue. Durations are logged; names never are.
    func preview(_ url: URL, format: UInt32, maxWidth: UInt32, maxHeight: UInt32, n: Int) async throws -> (CGImage, OwnedPreview) {
        try await withCheckedThrowingContinuation { cont in
            worker.async {
                do {
                    let t0 = DispatchTime.now().uptimeNanoseconds
                    let size = (try url.resourceValues(forKeys: [.fileSizeKey])).fileSize ?? 0
                    guard size <= 64 << 20 else { throw PreviewFailure(code: 2) }
                    let data = try Data(contentsOf: url, options: .mappedIfSafe)
                    let t1 = DispatchTime.now().uptimeNanoseconds
                    var out: OpaquePointer?
                    let code = data.withUnsafeBytes { raw in
                        self.render(format, raw.bindMemory(to: UInt8.self).baseAddress, raw.count, maxWidth, maxHeight, &out)
                    }
                    let t2 = DispatchTime.now().uptimeNanoseconds
                    log.notice("request \(n, privacy: .public): format \(format, privacy: .public), \(data.count, privacy: .public) bytes, read \(Double(t1 - t0) / 1e6, format: .fixed(precision: 1), privacy: .public) ms, render \(Double(t2 - t1) / 1e6, format: .fixed(precision: 1), privacy: .public) ms, code \(code, privacy: .public)")
                    guard code == 0, let handle = out else { throw PreviewFailure(code: code) }
                    let owned = OwnedPreview(handle: handle, free: self.free)
                    cont.resume(returning: (try self.makeImage(owned), owned))
                } catch {
                    cont.resume(throwing: error)
                }
            }
        }
    }

    /// A CGImage over the Rust pixels, no copy: the data provider keeps `owned` alive until
    /// CoreGraphics releases it, however late Quick Look draws.
    private func makeImage(_ owned: OwnedPreview) throws -> CGImage {
        var len = 0
        guard let px = pixels(owned.handle, &len) else { throw PreviewFailure(code: 3) }
        let w = Int(width(owned.handle)), h = Int(height(owned.handle))
        let info = Unmanaged.passRetained(owned).toOpaque()
        guard let provider = CGDataProvider(dataInfo: info, data: px, size: len, releaseData: { info, _, _ in
            if let info { Unmanaged<OwnedPreview>.fromOpaque(info).release() }
        }), let image = CGImage(
            width: w, height: h, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: w * 4,
            space: CGColorSpace(name: CGColorSpace.sRGB)!,
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
            provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
        else {
            Unmanaged<OwnedPreview>.fromOpaque(info).release()
            throw PreviewFailure(code: 3)
        }
        return image
    }
}
