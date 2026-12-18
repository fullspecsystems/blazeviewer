// Blaze Viewer's Quick Look previews (task #172; plan .taskmaster/docs/quicklook-plan.md): the
// formats macOS shows nothing for, drawn by Blaze's own readers. Which files and how is
// `PreviewKind` (BlazeQuickLookPages); this is the shell that reads the file, asks the core and
// answers Quick Look. It writes nothing. It logs durations and result codes, never a name, and
// only at debug level, which macOS doesn't keep unless someone turns it on. Every error it throws
// is content-free (a result code, or cancellation).
import AVFoundation
import CoreGraphics
import Foundation
import ImageIO
import BlazeQuickLookPages
import QuickLookUI
import UniformTypeIdentifiers

@objc(BlazeQuickLookPreviewProvider)
final class PreviewProvider: QLPreviewProvider, QLPreviewingController {
    /// The box a picture is rendered to fit, in pixels: 1280 x 800 points at 2x.
    static let maxPixels = (width: UInt32(2560), height: UInt32(1600))

    func providePreview(for request: QLFilePreviewRequest) async throws -> QLPreviewReply {
        do {
            return try await reply(for: request.fileURL)
        } catch is CancellationError {
            throw CancellationError()
        } catch let failure as PreviewFailure {
            throw failure
        } catch {
            // A Foundation or Quick Look error names the file: hand back only a code.
            throw PreviewFailure.unreadable
        }
    }

    private func reply(for url: URL) async throws -> QLPreviewReply {
        _ = Core.setUp
        guard let type = try url.resourceValues(forKeys: [.contentTypeKey]).contentType,
              let kind = PreviewKind(type: type)
        else {
            throw PreviewFailure.unsupported
        }
        switch kind {
        case .bytes(let format):
            return try await picture(url, format: format, byPath: false)
        case .path(let format):
            return try await picture(url, format: format, byPath: true)
        case .video:
            return try await video(url)
        case .scadSource:
            return try scad(url)
        }
    }

    /// A drawing, model or raster, drawn by the core.
    private func picture(_ url: URL, format: UInt32, byPath: Bool) async throws -> QLPreviewReply {
        let (image, owned) = try await Core.render(
            url, format: format, byPath: byPath,
            maxWidth: Self.maxPixels.width, maxHeight: Self.maxPixels.height)
        let size = Self.pointSize(width: image.width, height: image.height)
        return QLPreviewReply(contextSize: size, isBitmap: true) { context, _ in
            _ = owned  // the pixels live as long as this reply might draw
            context.draw(image, in: CGRect(origin: .zero, size: size))
        }
    }

    /// Fit within 1280 x 800 points without enlarging: a full-size render is shown at 2x (sharp
    /// on Retina), a small raster at one pixel per point, as Quick Look shows a small PNG.
    static func pointSize(width: Int, height: Int) -> CGSize {
        let w = CGFloat(max(width, 1)), h = CGFloat(max(height, 1))
        let s = min(1, 1280 / w, 800 / h)
        return CGSize(width: (w * s).rounded(), height: (h * s).rounded())
    }

    /// A video macOS can't play: its poster above its facts. If Apple's player can play this one
    /// after all (an MJPEG AVI, say), hand the file back so Quick Look plays it as usual.
    private func video(_ url: URL) async throws -> QLPreviewReply {
        if await Self.applePlays(url) {
            return QLPreviewReply(fileURL: url)
        }
        async let posterTry = Core.render(
            url, format: 10, byPath: true, maxWidth: 1600, maxHeight: 1600)
        // Either half may fail and the page still shows the other; a cancellation ends it.
        let facts: String
        do { facts = try await Core.videoFacts(url) } catch is CancellationError { throw CancellationError() } catch { facts = "" }
        let poster: (CGImage, OwnedPreview)?
        do { poster = try await posterTry } catch is CancellationError { throw CancellationError() } catch { poster = nil }
        try Task.checkCancellation()
        let rows = VideoPage.rows(facts)
        let jpeg = poster.flatMap { Self.jpeg($0.0) }
        guard jpeg != nil || !rows.isEmpty else {
            throw PreviewFailure.unreadable
        }
        let posterSize = poster.map { CGSize(width: $0.0.width, height: $0.0.height) } ?? .zero
        let html = VideoPage.html(rows: rows, hasPoster: jpeg != nil, posterSize: posterSize)
        let size = VideoPage.contentSize(posterSize: posterSize, rowCount: rows.count)
        return QLPreviewReply(dataOfContentType: .html, contentSize: size) { reply in
            reply.stringEncoding = .utf8
            if let jpeg {
                reply.attachments = ["poster": QLPreviewReplyAttachment(data: jpeg, contentType: .jpeg)]
            }
            return html
        }
    }

    /// Whether AVFoundation plays the file: playable, with every video track decodable.
    static func applePlays(_ url: URL) async -> Bool {
        let asset = AVURLAsset(url: url)
        guard (try? await asset.load(.isPlayable)) == true,
              let tracks = try? await asset.loadTracks(withMediaType: .video), !tracks.isEmpty
        else { return false }
        for t in tracks where (try? await t.load(.isDecodable)) != true {
            return false
        }
        return true
    }

    /// The poster as JPEG bytes, in memory.
    static func jpeg(_ image: CGImage) -> Data? {
        let data = NSMutableData()
        guard let dest = CGImageDestinationCreateWithData(data, UTType.jpeg.identifier as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(dest, image, [kCGImageDestinationLossyCompressionQuality: 0.85] as CFDictionary)
        return CGImageDestinationFinalize(dest) ? data as Data : nil
    }

    /// OpenSCAD source, highlighted. Read, never built.
    private func scad(_ url: URL) throws -> QLPreviewReply {
        // The start of the file, one byte past the cap so the page can say it goes on. A read
        // error leaves as `unreadable` (providePreview).
        let handle = try FileHandle(forReadingFrom: url)
        defer { try? handle.close() }
        let source = try handle.read(upToCount: ScadPage.maxBytes + 1) ?? Data()
        let (html, size) = ScadPage.page(source)
        return QLPreviewReply(dataOfContentType: .html, contentSize: size) { reply in
            reply.stringEncoding = .utf8
            return html
        }
    }
}
