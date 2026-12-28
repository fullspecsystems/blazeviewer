// The sound of a video in Apple Photos, for transcription (task #305): the Swift half of `library_sound.rs`, which
// calls this **by class name through the Objective-C runtime**, on the job's own thread. ⚠ Keep the names in step.
//
// Apple's own reader, apart from the one that plays. Photos hands out its videos as AVFoundation objects, and some
// are put together from pieces, such as one in slow motion, so there's no file for FFmpeg to open. One that's only in
// iCloud is streamed in the smallest size, in the pieces the transcript needs, and only once it plays.
import AVFoundation
import Photos

@objc(BlazeLibrarySound)
final class LibrarySound: NSObject {
    /// What the engine hears: `transcription::RATE`, one channel.
    static let rate = 16_000

    private let asset: AVAsset
    private let tracks: [AVAssetTrack]
    @objc let seconds: Double
    /// An asset doesn't hold on to who loads it.
    private var loader: ArchiveVideoLoader?

    init(_ whole: AVAsset) throws {
        let asset = try Self.readable(whole)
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

    /// Apple's reader wants a file or something that somebody else loads, and Photos' streams are that. It doesn't take
    /// a plain address, except as a piece of something put together.
    private static func readable(_ asset: AVAsset) throws -> AVAsset {
        guard let url = (asset as? AVURLAsset)?.url, ["http", "https"].contains(url.scheme) else { return asset }
        let read = Handed(value: asset)
        let made = SpeechShim.wait { () -> Handed<AVAsset?> in
            let whole = AVMutableComposition()
            guard let length = try? await read.value.load(.duration),
                let tracks = try? await read.value.loadTracks(withMediaType: .audio)
            else { return Handed(value: nil) }
            for track in tracks {
                let own = whole.addMutableTrack(
                    withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid)
                try? own?.insertTimeRange(CMTimeRange(start: .zero, duration: length), of: track, at: .zero)
            }
            return Handed(value: whole)
        }
        guard let made = made.value else { throw trouble("The sound can't be read") }
        return made
    }

    /// The video of this photo, as edited. Without `network` only if it's on this Mac.
    @objc(openPhoto:network:) static func open(_ id: String, network: Bool) -> LibraryWork {
        LibraryWork { try open(id, network: network, for: $0) }
    }

    private static func open(_ id: String, network: Bool, for work: LibraryWork) throws -> LibrarySound {
        guard let photo = PHAsset.fetchAssets(withLocalIdentifiers: [id], options: nil).firstObject else {
            throw trouble("This video isn't in the library anymore")
        }
        let options = PHVideoRequestOptions()
        options.version = .current
        options.isNetworkAccessAllowed = network
        // About 360p, and it only counts for one that streams. The sound is what matters.
        if network { options.deliveryMode = .fastFormat }
        options.progressHandler = { part, _, _, _ in work.heard(part) }
        let (box, done) = (Box(), DispatchSemaphore(value: 0))
        let request = PHImageManager.default().requestAVAsset(forVideo: photo, options: options) { asset, _, info in
            box.put(asset, asset == nil ? reason(info, asked: network) : nil)
            done.signal()
        }
        work.whenLeft {
            PHImageManager.default().cancelImageRequest(request)
            done.signal()
        }
        done.wait()
        let (found, why) = box.take()
        guard let asset = found else { throw why ?? trouble("Photos didn't hand over this video") }
        if network {
            let kind = (asset as? AVURLAsset)?.url.scheme ?? "\(type(of: asset))"
            blazeTrace("transcript: a video from iCloud comes as \(kind)")
        }
        return try LibrarySound(asset)
    }

    /// `library_sound.rs` knows it by this number.
    static let inCloud = 2

    /// Why there's no video. It's only blamed on iCloud when Photos says so. `asked`: iCloud was asked too.
    static func reason(_ info: [AnyHashable: Any]?, asked: Bool) -> NSError {
        let error = info?[PHImageErrorKey] as? NSError
        let needsNetwork =
            error?.domain == PHPhotosErrorDomain && error?.code == PHPhotosError.networkAccessRequired.rawValue
        if !asked, needsNetwork || info?[PHImageResultIsInCloudKey] as? Bool == true {
            return trouble("This video is only in iCloud", inCloud)
        }
        guard let error else { return trouble("Photos didn't hand over this video") }
        return trouble("Photos didn't hand over this video: \(error.localizedDescription)")
    }

    /// One from the pretend library, which has files. One named "cloud" is only in iCloud, and streams from an
    /// address of its own as Photos' videos do.
    @objc(openFile:network:) static func open(file: String, network: Bool) -> LibraryWork {
        LibraryWork { _ in
            let url = URL(fileURLWithPath: file)
            guard url.lastPathComponent.contains("cloud") else { return try LibrarySound(AVURLAsset(url: url)) }
            guard network else { throw reason([PHImageResultIsInCloudKey: true], asked: false) }
            let loader = ArchiveVideoLoader(data: try Data(contentsOf: url), name: url.lastPathComponent)
            let sound = try LibrarySound(loader.makeAsset())
            sound.loader = loader
            return sound
        }
    }

    /// 32-bit samples from `start` on, `length` seconds of them, or as many as there are: an `NSData`.
    @objc(readFrom:length:) func read(from start: Double, length: Double) -> LibraryWork {
        let sound = Handed(value: self)
        return LibraryWork { try sound.value.read(from: start, length: length, for: $0) as NSData }
    }

    func read(from start: Double, length: Double, for work: LibraryWork? = nil) throws -> Data {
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
            work?.heard(Double(sound.count))
            if work?.isLeft == true { break }
        }
        if reader.status == .failed { throw reader.error ?? Self.trouble("The sound can't be read") }
        reader.cancelReading()
        return sound
    }

    private static func trouble(_ why: String, _ code: Int = 1) -> NSError {
        NSError(domain: "BlazeLibrarySound", code: code, userInfo: [NSLocalizedDescriptionKey: why])
    }

    /// Photos may still be putting something in while whoever waited has left and looks.
    private final class Box: @unchecked Sendable {
        private let lock = NSLock()
        private var (asset, why): (AVAsset?, NSError?)

        func put(_ asset: AVAsset?, _ why: NSError?) { lock.withLock { (self.asset, self.why) = (asset, why) } }
        func take() -> (AVAsset?, NSError?) { lock.withLock { (asset, why) } }
    }

    /// Between this thread and the one that loads. Only one of them has it at a time.
    private struct Handed<T>: @unchecked Sendable { let value: T }
}

/// Something that may take its time, or never end when it comes from iCloud. Whoever waits for it can leave. Apple's
/// reader can't be stopped while it waits for more, so then it's left to itself, until the network gives up.
@objc(BlazeLibraryWork)
final class LibraryWork: NSObject, @unchecked Sendable {
    private static let queue = DispatchQueue(
        label: "ca.fullspec.blazeviewer.library-sound", qos: .utility, attributes: .concurrent)

    private let lock = NSLock()
    private let done = DispatchSemaphore(value: 0)
    private var found: Result<NSObject, Error>?
    private var (left, furthest, count) = (false, -1.0, 0)
    private var leaving: (() -> Void)?

    init(_ work: @escaping @Sendable (LibraryWork) throws -> NSObject) {
        super.init()
        Self.queue.async { [self] in
            let found = Result { try work(self) }
            lock.withLock { self.found = found }
            done.signal()
        }
    }

    /// Whether it's over, at the latest after so many seconds. Not to be asked again after a yes.
    @objc(waitFor:) func wait(_ seconds: Double) -> Bool { done.wait(timeout: .now() + seconds) == .success }

    /// What came of it, once it's over.
    @objc(result:) func result() throws -> NSObject {
        guard let found = lock.withLock({ found }) else { throw CocoaError(.featureUnsupported) }
        return try found.get()
    }

    /// Goes up whenever something has come.
    @objc var signs: Int { lock.withLock { count } }

    /// Photos may report the same again and again. Only more is a sign of life.
    func heard(_ part: Double) {
        lock.withLock { if part > furthest { (furthest, count) = (part, count + 1) } }
    }

    /// Nobody waits any more.
    @objc func leave() {
        let last = lock.withLock { () -> (() -> Void)? in
            left = true
            defer { leaving = nil }
            return leaving
        }
        last?()
    }

    var isLeft: Bool { lock.withLock { left } }

    /// Done at once if they have left already.
    func whenLeft(_ do: @escaping () -> Void) {
        let late = lock.withLock { () -> Bool in
            if !left { leaving = `do` }
            return left
        }
        if late { `do`() }
    }
}
