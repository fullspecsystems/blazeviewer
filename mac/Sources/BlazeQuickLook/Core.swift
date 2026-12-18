// The Rust core's preview ABI (crates/blaze-mac-ffi/include/blaze_preview.h), linked at launch from the
// container app's Contents/Frameworks/libblaze_mac_ffi.dylib. Never dlopen it: after launch the App
// Sandbox blocks reading the app bundle outside this .appex wherever the app lives somewhere the
// sandbox can't read, such as ~/Applications (measured on macOS 27.2, plan § Handoff).
import CoreGraphics
import Foundation
import RustXcframework
import os

let log = Logger(subsystem: "ca.fullspec.BlazeViewer.QuickLook", category: "preview")

/// A preview that failed, as a core result code (`BLAZE_PREVIEW_*`) and nothing else. Apart from
/// cancellation, it is the only error that leaves the extension (`PreviewProvider`): Foundation's
/// file errors carry the file's path, and Quick Look may log what it is handed.
struct PreviewFailure: Error, CustomStringConvertible {
    let code: Int32
    var description: String { "preview failed (\(code))" }

    static let unsupported = PreviewFailure(code: Int32(BLAZE_PREVIEW_UNSUPPORTED))
    static let tooLarge = PreviewFailure(code: Int32(BLAZE_PREVIEW_TOO_LARGE))
    static let unreadable = PreviewFailure(code: Int32(BLAZE_PREVIEW_UNREADABLE))
}

/// One rendered preview, owning the Rust allocation until CoreGraphics lets go of it.
final class OwnedPreview: @unchecked Sendable {
    let handle: OpaquePointer
    init(_ handle: OpaquePointer) { self.handle = handle }
    deinit { blaze_preview_free(handle) }
}

/// Set when a request's task is cancelled; the worker reads it before it starts, after it reads
/// the file and before it hands back a result.
final class CancelFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var value = false
    var isSet: Bool { lock.withLock { value } }
    func set() { lock.withLock { value = true } }
}

enum Core {
    /// The largest file read whole for a bytes format; a larger one is refused unread past this.
    static let maxInputBytes = 64 << 20

    /// One render at a time, off Swift's cooperative pool (the Rust work blocks). A request
    /// cancelled while it waits is dropped before it reads anything; one cancelled while it
    /// reads is dropped before the core starts. The core's own budgets bound a render that has
    /// started (posters 3 s, video facts 1 s, opening the file included).
    private static let worker = DispatchQueue(label: "ca.fullspec.BlazeViewer.QuickLook.render", qos: .userInitiated)

    /// Process set-up, once, before any reader runs: stray diagnostics (a reader's `eprintln!`)
    /// go to /dev/null, and a panic prints nothing.
    static let setUp: Void = {
        let devnull = open("/dev/null", O_WRONLY)
        if devnull >= 0 {
            dup2(devnull, STDERR_FILENO)
            close(devnull)
        }
        blaze_preview_init()
    }()

    /// Render `url` as `format` on the worker, from its bytes or from its path.
    static func render(_ url: URL, format: UInt32, byPath: Bool, maxWidth: UInt32, maxHeight: UInt32) async throws -> (CGImage, OwnedPreview) {
        let owned = try await onWorker { flag throws -> OwnedPreview in
            let t0 = DispatchTime.now().uptimeNanoseconds
            var out: OpaquePointer?
            let code: Int32
            if byPath {
                code = url.withUnsafeFileSystemRepresentation { path in
                    blaze_preview_render_file(format, path, maxWidth, maxHeight, &out)
                }
            } else {
                let data = try read(url, atMost: maxInputBytes)
                if flag.isSet { throw CancellationError() }
                code = data.withUnsafeBytes { raw in
                    blaze_preview_render(format, raw.bindMemory(to: UInt8.self).baseAddress, raw.count, maxWidth, maxHeight, &out)
                }
            }
            let ms = Double(DispatchTime.now().uptimeNanoseconds - t0) / 1e6
            // Debug level: macOS keeps none of it unless debug logging is turned on for this
            // subsystem (the privacy gate does, in its VM). A persisted line per preview would
            // be a dated record of viewing, which Blaze never keeps.
            log.debug("format \(format, privacy: .public): render \(ms, format: .fixed(precision: 1), privacy: .public) ms, code \(code, privacy: .public)")
            guard code == Int32(BLAZE_PREVIEW_OK), let handle = out else { throw PreviewFailure(code: code) }
            let owned = OwnedPreview(handle)
            if flag.isSet { throw CancellationError() }  // `owned` frees the pixels
            return owned
        }
        return (try makeImage(owned), owned)
    }

    /// The video's facts as the core's `H`/`P` lines, read on the worker.
    static func videoFacts(_ url: URL) async throws -> String {
        try await onWorker { _ in
            url.withUnsafeFileSystemRepresentation { path -> String in
                guard let text = blaze_preview_video_facts(path) else { return "" }
                defer { blaze_preview_text_free(text) }
                return String(cString: text)
            }
        }
    }

    /// At most `max` bytes of `url`, from one open file (a file that grows after a size check
    /// can't slip past it): `tooLarge` if there are more, `unreadable` if it can't be read.
    static func read(_ url: URL, atMost max: Int) throws -> Data {
        guard let handle = try? FileHandle(forReadingFrom: url) else { throw PreviewFailure.unreadable }
        defer { try? handle.close() }
        let data: Data
        do {
            data = try handle.read(upToCount: max + 1) ?? Data()
        } catch {
            throw PreviewFailure.unreadable
        }
        guard data.count <= max else { throw PreviewFailure.tooLarge }
        return data
    }

    private static func onWorker<T: Sendable>(_ work: @escaping @Sendable (CancelFlag) throws -> T) async throws -> T {
        let flag = CancelFlag()
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (cont: CheckedContinuation<T, Error>) in
                worker.async {
                    if flag.isSet {
                        cont.resume(throwing: CancellationError())
                        return
                    }
                    cont.resume(with: Result { try work(flag) })
                }
            }
        } onCancel: {
            flag.set()
        }
    }

    /// A CGImage over the Rust pixels, no copy: the data provider keeps `owned` alive until
    /// CoreGraphics releases it, however late Quick Look draws.
    private static func makeImage(_ owned: OwnedPreview) throws -> CGImage {
        var len = 0
        guard let px = blaze_preview_pixels(owned.handle, &len) else { throw PreviewFailure(code: Int32(BLAZE_PREVIEW_UNREADABLE)) }
        let w = Int(blaze_preview_width(owned.handle)), h = Int(blaze_preview_height(owned.handle))
        let info = Unmanaged.passRetained(owned).toOpaque()
        guard let provider = CGDataProvider(dataInfo: info, data: px, size: len, releaseData: { info, _, _ in
            if let info { Unmanaged<OwnedPreview>.fromOpaque(info).release() }
        }) else {
            // No provider took the retain, so give it back here.
            Unmanaged<OwnedPreview>.fromOpaque(info).release()
            throw PreviewFailure(code: Int32(BLAZE_PREVIEW_UNREADABLE))
        }
        // From here the provider owns the retain: if the image fails, dropping the provider
        // releases it, exactly once.
        guard let space = CGColorSpace(name: CGColorSpace.sRGB), let image = CGImage(
            width: w, height: h, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: w * 4,
            space: space,
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
            provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
        else {
            throw PreviewFailure(code: Int32(BLAZE_PREVIEW_UNREADABLE))
        }
        return image
    }
}
