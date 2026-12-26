// The sound of a video in Apple Photos, for transcription (task #305): the Swift half of `library_sound.rs`, which
// calls this **by class name through the Objective-C runtime**, on the job's own thread. ⚠ Keep the names in step.
//
// Apple's own reader, apart from the one that plays. Photos hands out its videos as AVFoundation objects, and some
// are put together from pieces, such as one in slow motion, so there's no file for FFmpeg to open. Only what's on
// this Mac is read. Nothing is downloaded for a transcript.
import AVFoundation
import Photos

@objc(BlazeLibrarySound)
final class LibrarySound: NSObject {
    /// What the engine hears: `transcription::RATE`, one channel.
    static let rate = 16_000

    private let asset: AVAsset
    private let tracks: [AVAssetTrack]
    @objc let seconds: Double

    init(_ asset: AVAsset) throws {
        let read = Handed(value: asset)
        let found = SpeechShim.wait { () -> Handed<([AVAssetTrack], CMTime)?> in
            let tracks = try? await read.value.loadTracks(withMediaType: .audio)
            let length = try? await read.value.load(.duration)
            return Handed(value: tracks.flatMap { t in length.map { (t, $0) } })
        }
        guard let (tracks, length) = found.value, !tracks.isEmpty else {
            throw Self.trouble("This video has no sound")
        }
        self.asset = asset
        self.tracks = tracks
        seconds = length.isNumeric ? length.seconds : 0
    }

    /// The video of this photo, as edited, if it's on this Mac.
    @objc(openPhoto:error:) static func open(_ id: String) throws -> LibrarySound {
        guard let photo = PHAsset.fetchAssets(withLocalIdentifiers: [id], options: nil).firstObject else {
            throw trouble("This video isn't in the library anymore")
        }
        let options = PHVideoRequestOptions()
        options.version = .current
        options.isNetworkAccessAllowed = false
        let (box, done) = (Box(), DispatchSemaphore(value: 0))
        let request = PHImageManager.default().requestAVAsset(forVideo: photo, options: options) { asset, _, info in
            box.asset = asset
            box.why = asset == nil ? reason(info) : nil
            done.signal()
        }
        guard done.wait(timeout: .now() + 30) == .success else {
            PHImageManager.default().cancelImageRequest(request)
            throw trouble("Photos didn't hand over this video")
        }
        guard let asset = box.asset else {
            throw trouble(box.why ?? "Photos didn't hand over this video")
        }
        return try LibrarySound(asset)
    }

    /// Why there's no video. It's only blamed on iCloud when Photos says so.
    static func reason(_ info: [AnyHashable: Any]?) -> String {
        let error = info?[PHImageErrorKey] as? NSError
        let needsNetwork =
            error?.domain == PHPhotosErrorDomain && error?.code == PHPhotosError.networkAccessRequired.rawValue
        if needsNetwork || info?[PHImageResultIsInCloudKey] as? Bool == true { return "This video is only in iCloud" }
        guard let error else { return "Photos didn't hand over this video" }
        return "Photos didn't hand over this video: \(error.localizedDescription)"
    }

    /// One from the pretend library, which has files.
    @objc(openFile:error:) static func open(file: String) throws -> LibrarySound {
        try LibrarySound(AVURLAsset(url: URL(fileURLWithPath: file)))
    }

    /// 32-bit samples from `start` on, `length` seconds of them, or as many as there are.
    @objc(readFrom:length:error:) func read(from start: Double, length: Double) throws -> Data {
        guard start < seconds, length > 0 else { return Data() }
        let reader = try AVAssetReader(asset: asset)
        let output = AVAssetReaderAudioMixOutput(
            audioTracks: tracks,
            audioSettings: [
                AVFormatIDKey: kAudioFormatLinearPCM, AVLinearPCMBitDepthKey: 32, AVLinearPCMIsFloatKey: true,
                AVLinearPCMIsBigEndianKey: false, AVLinearPCMIsNonInterleaved: false,
                AVSampleRateKey: Self.rate, AVNumberOfChannelsKey: 1,
            ])
        output.alwaysCopiesSampleData = false
        reader.add(output)
        let from = CMTime(seconds: start, preferredTimescale: CMTimeScale(Self.rate))
        reader.timeRange = CMTimeRange(
            start: from, duration: CMTime(seconds: length, preferredTimescale: CMTimeScale(Self.rate)))
        guard reader.startReading() else { throw reader.error ?? Self.trouble("The sound can't be read") }
        let wanted = Int((length * Double(Self.rate)).rounded()) * 4
        var sound = Data(capacity: wanted)
        while sound.count < wanted, let part = output.copyNextSampleBuffer() {
            // Each says where it belongs: there may be none for a while, and the first may begin a little early.
            let at = CMSampleBufferGetPresentationTimeStamp(part)
            let place = at.isNumeric ? Int(((at - from).seconds * Double(Self.rate)).rounded()) * 4 : sound.count
            guard let block = CMSampleBufferGetDataBuffer(part) else { continue }
            let count = CMBlockBufferGetDataLength(block)
            let skip = min(max(sound.count - place, 0), count)
            if place > sound.count { sound.append(Data(count: min(place, wanted) - sound.count)) }
            var bytes = Data(count: count)
            let copied = bytes.withUnsafeMutableBytes {
                CMBlockBufferCopyDataBytes(block, atOffset: 0, dataLength: count, destination: $0.baseAddress!)
            }
            guard copied == kCMBlockBufferNoErr else { break }
            sound.append(bytes[skip..<min(count, skip + max(wanted - sound.count, 0))])
        }
        if reader.status == .failed { throw reader.error ?? Self.trouble("The sound can't be read") }
        reader.cancelReading()
        return sound
    }

    private static func trouble(_ why: String) -> NSError {
        NSError(domain: "BlazeLibrarySound", code: 1, userInfo: [NSLocalizedDescriptionKey: why])
    }

    private final class Box: @unchecked Sendable {
        var asset: AVAsset?
        var why: String?
    }

    /// Between this thread and the one that loads. Only one of them has it at a time.
    private struct Handed<T>: @unchecked Sendable { let value: T }
}
