import AVFoundation
import BlazeMacFfi
import UniformTypeIdentifiers

extension VideoBytes {
    /// The core's own bytes, not a copy: a film can be gigabytes. They stay for as long as the `Data` does.
    var shared: Data {
        let bytes = video_bytes()
        guard let start = bytes.baseAddress, !bytes.isEmpty else { return Data() }
        return Data(
            bytesNoCopy: UnsafeMutableRawPointer(mutating: start), count: bytes.count,
            deallocator: .custom { [self] _, _ in withExtendedLifetime(self) {} })
    }
}

/// Serves an in-RAM archive (ZIP/7z) video's bytes to `AVPlayer` through a custom-scheme
/// `AVURLAsset`, so an entry plays **without ever being written to disk** (privacy #2). The
/// whole container is resident (the archive layer inflated it into RAM), so every loading
/// request — content-info and arbitrary byte ranges from a seek — is answered synchronously
/// from the `Data`. `AVAssetResourceLoader` holds its delegate weakly, so `NativeVideoPlayer`
/// retains this for the session's lifetime.
final class ArchiveVideoLoader: NSObject, AVAssetResourceLoaderDelegate {
    /// The custom-scheme URL `AVPlayer` opens. A non-file, non-http scheme is exactly what
    /// routes every read through this delegate instead of the file/network loaders.
    let url: URL
    /// The delegate callbacks run here (off the main thread), reading the immutable `Data`.
    let queue = DispatchQueue(label: "ca.fullspec.blazeviewer.archive-video-loader")

    private let data: Data
    private let contentType: String?  // UTI, e.g. "public.mpeg-4"

    init(data: Data, name: String) {
        self.data = data
        let ext = (name as NSString).pathExtension
        self.contentType = UTType(filenameExtension: ext)?.identifier
        var comps = URLComponents()
        comps.scheme = "pbarchive"
        comps.host = UUID().uuidString
        // The system only needs the type. Never put an archive member name
        // into an AVFoundation URL, even one backed entirely by memory.
        comps.path = ext.isEmpty ? "/clip" : "/clip." + ext
        self.url = comps.url ?? URL(string: "pbarchive://entry/clip")!
        super.init()
    }

    /// AVFoundation keeps its delegate weakly. The caller owns this loader
    /// for as long as the asset can issue requests.
    func makeAsset() -> AVURLAsset {
        let asset = AVURLAsset(url: url)
        asset.resourceLoader.setDelegate(self, queue: queue)
        return asset
    }

    func resourceLoader(
        _ resourceLoader: AVAssetResourceLoader,
        shouldWaitForLoadingOfRequestedResource loadingRequest: AVAssetResourceLoadingRequest
    ) -> Bool {
        // Content-information: AVPlayer needs the type + total length + range support up
        // front, or it won't issue byte-range reads (and stalls/fails).
        if let info = loadingRequest.contentInformationRequest {
            info.contentType = contentType
            info.contentLength = Int64(data.count)
            info.isByteRangeAccessSupported = true
        }
        // Data: serve the requested range straight from RAM. `currentOffset` advances as we
        // respond; everything is resident, so one respond + finish satisfies each request.
        if let dr = loadingRequest.dataRequest {
            let offset = Int(dr.currentOffset)
            if offset < data.count {
                let length =
                    dr.requestsAllDataToEndOfResource
                    ? data.count - offset
                    : min(dr.requestedLength, data.count - offset)
                // A slice, not `subdata`: that copies, and the player asks for hundreds of megabytes at a time.
                dr.respond(with: data[offset..<(offset + length)])
            }
        }
        loadingRequest.finishLoading()
        return true
    }
}
