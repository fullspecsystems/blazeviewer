import AVFoundation
import Photos

/// How long to wait for the first picture of a video that streams from iCloud.
///
/// Photos can hand over an item that never gets anywhere and doesn't fail either: nothing loaded in 10
/// seconds, three times in 14 (macOS 27, 2026-12-23), where the others had a picture within 2. A
/// second item played for two of the three. So after a silence Photos is asked for a new one, once.
struct FirstPictureWait {
    enum Next { case wait, askAgain, giveUp }

    /// What shows that something is still coming.
    struct Sign: Equatable {
        var ready = false
        /// Seconds of the video that are here.
        var loaded = 0.0
    }

    /// This is the second item.
    let again: Bool
    private var last = Sign()
    private var lastWord: SuspendingClock.Instant

    init(again: Bool, at now: SuspendingClock.Instant = .now) {
        self.again = again
        lastWord = now
    }

    /// A window nobody can see may not get a picture at all, so that time doesn't count.
    mutating func next(_ sign: Sign, visible: Bool, at now: SuspendingClock.Instant) -> Next {
        if sign != last || !visible {
            last = sign
            lastWord = now
        }
        guard now - lastWord >= .seconds(again ? 20 : 10) else { return .wait }
        return again ? .giveUp : .askAgain
    }
}

/// The film of a photo that Photos repeats: a Live Photo set to Loop or Bounce (task #284). Photos has
/// made it, with the way back in it for a Bounce, so it only has to start over without a gap.
///
/// It's the film end to end, many times over. For the player that's one long film, and the picture comes
/// as evenly at the joins as anywhere else. `AVPlayerLooper` needed twice as long there (measured on
/// macOS 27: 65 to 70 ms where 33 is due).
enum RepeatedFilm {
    /// Then the photo is back. Nobody is watching any more.
    static let lasts = 3600.0

    static func make(of film: AVAsset) async throws -> AVAsset {
        guard let track = try await film.loadTracks(withMediaType: .video).first else {
            throw CocoaError(.fileReadCorruptFile)
        }
        let (once, turned) = try await track.load(.timeRange, .preferredTransform)
        let whole = AVMutableComposition()
        guard once.duration.seconds > 0.01,
            let end = whole.addMutableTrack(
                withMediaType: .video, preferredTrackID: kCMPersistentTrackID_Invalid)
        else { throw CocoaError(.fileReadCorruptFile) }
        end.preferredTransform = turned
        let times = Int((lasts / once.duration.seconds).rounded(.up))
        // Photos plays these without sound, and makes them without any.
        try end.insertTimeRanges(
            Array(repeating: NSValue(timeRange: once), count: times),
            of: Array(repeating: track, count: times), at: .zero)
        return whole
    }
}

/// A video of the open photo library, or a Live Photo's film, on its way from Photos (task #88).
///
/// Photos may have to fetch it from iCloud, may take its time, and sometimes never answers. So this
/// gives up after 20 seconds without a word, and lets go of the request when someone moves on. A
/// video streams into the player. A Live Photo's film is a few megabytes and comes whole, in memory:
/// nothing is ever written to disk.
@MainActor
final class LibraryFilm {
    enum Found {
        case video(AVPlayerItem)
        case film(Data)
        /// Reads from the loader for as long as it plays.
        case repeated(AVPlayerItem, ArchiveVideoLoader)
        /// `nil` = Photos didn't say why.
        case nothing(String?)
    }

    let sessionId: UInt64
    /// `false`: only what's on this Mac already. A slideshow may be running for an empty room.
    private let mayDownload: Bool
    private var answer: ((Found) -> Void)?
    private var lastWord = SuspendingClock.now
    private var furthest = -1.0
    private var lookup: Task<Void, Never>?
    private var patience: Task<Void, Never>?
    private var cancelRequest: (() -> Void)?

    private static let silence: Duration = .seconds(20)

    init(
        id: String, motion: Bool, mayDownload: Bool, sessionId: UInt64,
        answer: @escaping (Found) -> Void
    ) {
        self.sessionId = sessionId
        self.mayDownload = mayDownload
        self.answer = answer
        lookup = Task { [weak self] in
            // Asking Photos' database can stall, so not on the main thread.
            let found = await Task.detached { () -> Handed<(PHAsset?, PHAssetResource?)> in
                let asset = PHAsset.fetchAssets(withLocalIdentifiers: [id], options: nil).firstObject
                return Handed(value: (asset, motion ? asset.flatMap(Self.film) : nil))
            }.value
            guard let self, self.answer != nil else { return }
            switch found.value {
            case (let asset, let film?):
                self.requestFilm(film, repeats: asset?.playbackStyle == .videoLooping)
            case (let asset?, nil) where !motion: self.requestVideo(asset)
            default: self.finish(.nothing(nil))
            }
        }
        patience = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(1))
                guard let self, self.answer != nil else { return }
                if SuspendingClock.now - self.lastWord > Self.silence {
                    self.finish(.nothing("Photos didn’t answer"))
                    return
                }
            }
        }
    }

    /// Photos may report the same again and again. Only more is a sign of life.
    private func heard(_ part: Double) {
        guard part > furthest else { return }
        (furthest, lastWord) = (part, .now)
    }

    /// Nobody waits for it any more.
    func cancel() {
        answer = nil
        lookup?.cancel()
        patience?.cancel()
        cancelRequest?()
        cancelRequest = nil
    }

    private func finish(_ found: Found) {
        guard let answer else { return }
        if case .nothing = found {
            cancel()
        } else {
            self.answer = nil
            patience?.cancel()
            cancelRequest = nil
        }
        answer(found)
    }

    /// Carries what Photos hands over from its own thread to the main one. Nobody else has it.
    private struct Handed<T>: @unchecked Sendable {
        let value: T
    }

    private func requestVideo(_ asset: PHAsset) {
        let options = PHVideoRequestOptions()
        options.version = .current  // as edited, never the version from before
        options.isNetworkAccessAllowed = mayDownload
        options.deliveryMode = .automatic
        options.progressHandler = { [weak self] part, _, _, _ in
            Task { @MainActor in self?.heard(part) }
        }
        let request = PHImageManager.default().requestPlayerItem(forVideo: asset, options: options) {
            [weak self] item, info in
            let item = Handed(value: item)
            let why = (info?[PHImageErrorKey] as? Error)?.localizedDescription
            Task { @MainActor in
                self?.finish(item.value.map(Found.video) ?? .nothing(why))
            }
        }
        cancelRequest = { PHImageManager.default().cancelImageRequest(request) }
    }

    /// The film of a Live Photo, as edited if it was.
    nonisolated private static func film(of asset: PHAsset) -> PHAssetResource? {
        let all = PHAssetResource.assetResources(for: asset)
        return all.first { $0.type == .fullSizePairedVideo }
            ?? all.first { $0.type == .pairedVideo }
    }

    private func requestFilm(_ film: PHAssetResource, repeats: Bool) {
        let options = PHAssetResourceRequestOptions()
        options.isNetworkAccessAllowed = mayDownload
        options.progressHandler = { [weak self] part in
            Task { @MainActor in self?.heard(part) }
        }
        let parts = Parts()
        let request = PHAssetResourceManager.default().requestData(for: film, options: options) {
            parts.add($0)
        } completionHandler: { [weak self] error in
            let why = error?.localizedDescription
            Task { @MainActor in
                let data = parts.whole
                guard let self else { return }
                if why != nil || data.isEmpty { return self.finish(.nothing(why)) }
                guard repeats else { return self.finish(.film(data)) }
                let loader = ArchiveVideoLoader(data: data, name: "film.mov")
                let whole = try? await RepeatedFilm.make(of: loader.makeAsset())
                // Once is better than not at all.
                self.finish(whole.map { .repeated(AVPlayerItem(asset: $0), loader) } ?? .film(data))
            }
        }
        cancelRequest = { PHAssetResourceManager.default().cancelDataRequest(request) }
    }

    /// The film so far. Photos adds to it on a thread of its own.
    private final class Parts: @unchecked Sendable {
        private let lock = NSLock()
        private var data = Data()

        func add(_ part: Data) {
            lock.withLock { data.append(part) }
        }

        var whole: Data { lock.withLock { data } }
    }
}

/// A video of the folder that plays a library in test builds. One named "stuck" never gets anywhere,
/// and one named "stuck once" only plays when it's asked for again. A Live Photo named "loop" repeats.
enum PretendStream {
    private final class Silence: NSObject, AVAssetResourceLoaderDelegate {
        func resourceLoader(
            _ loader: AVAssetResourceLoader,
            shouldWaitForLoadingOfRequestedResource request: AVAssetResourceLoadingRequest
        ) -> Bool { true }
    }

    private static let silence = Silence()

    static func repeated(_ path: String) async -> LibraryFilm.Found? {
        guard let data = FileManager.default.contents(atPath: path) else { return nil }
        let loader = ArchiveVideoLoader(data: data, name: "film.mov")
        guard let whole = try? await RepeatedFilm.make(of: loader.makeAsset()) else { return nil }
        return await .repeated(AVPlayerItem(asset: whole), loader)
    }

    static func item(_ path: String, again: Bool) -> AVPlayerItem {
        let name = (path as NSString).lastPathComponent
        guard name.contains("stuck"), !(again && name.contains("once")) else {
            return AVPlayerItem(url: URL(fileURLWithPath: path))
        }
        let asset = AVURLAsset(url: URL(string: "blaze-silence://video.mov")!)
        asset.resourceLoader.setDelegate(silence, queue: .global())
        return AVPlayerItem(asset: asset)
    }
}
