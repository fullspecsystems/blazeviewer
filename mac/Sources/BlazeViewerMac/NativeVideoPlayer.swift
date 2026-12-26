import AVFoundation
import AppKit
import BlazeMacFfi
import BlazeSeek
import MediaAccessibility

/// The native macOS video player (task 79.9). On macOS the whole media pipeline is
/// `AVPlayer` + `AVPlayerLayer` — system decode, color, HDR, audio, timing, buffering,
/// and seeking — the single media authority. The Rust core keeps only a passive proxy,
/// commands this via `PlayVideo`/`PauseVideo`/`ResumeVideo`/`StopVideo`, and is fed the
/// player's authoritative state back through the `nativeVideo*` callbacks on `CoreModel`
/// so its play/pause/replay dispatch + policy see real state. See
/// `.taskmaster/plans/79.9-macos-video-playback.md`.
///
/// It attaches its `AVPlayerLayer` as a sublayer of the Metal canvas (hidden), reveals it
/// on the **first displayable frame** and only then starts playback (poster holds until
/// then — no black flash, no audio-before-picture), parks the last frame at end-of-stream,
/// and tears down fully — player paused, every observer removed, layer detached — on stop.
@MainActor
final class NativeVideoPlayer {
    /// Identity from the core; a command/callback for a different session is ignored.
    let sessionId: UInt64

    private let player: AVPlayer
    private let item: AVPlayerItem
    private let playerLayer: AVPlayerLayer
    /// Retained for an archive clip: the `AVAssetResourceLoader` only weakly holds its
    /// delegate, so the player must keep the bytes-serving loader alive for the session.
    private let resourceLoader: ArchiveVideoLoader?
    /// From iCloud. The item goes on downloading for as long as anyone holds it.
    private let streamed: Bool
    private weak var canvas: MetalCanvasNSView?
    private weak var model: CoreModel?

    private var chapterTask: Task<Void, Never>?
    private var readyObs: NSKeyValueObservation?
    private var statusObs: NSKeyValueObservation?
    private var timeControlObs: NSKeyValueObservation?
    private var endObs: NSObjectProtocol?
    /// Periodic time observer driving the info-line scrubber's position (~5 Hz; SwiftUI
    /// animates the knob between updates). Removed on stop/deinit (it retains the player).
    private var timeObserver: Any?
    private var revealed = false
    /// The first picture is up, and it plays.
    private var started = false
    /// Watches for a stream that never gets there.
    private var firstPicture: Task<Void, Never>?
    private var reportedOpened = false
    /// Torn down: whatever still comes back about this clip isn't about the one on screen.
    private var stopped = false
    private var ended = false
    /// `PB_TRACE=1 PB_VIDEO_DIAG=1` (task #139): trace the playhead on every progress tick
    /// (~20 Hz), so wall time can be read against media time — the way to tell a clip whose
    /// start is genuinely skipped from one that merely plays fast. Off by default.
    private static let playheadDiag = ProcessInfo.processInfo.environment["PB_VIDEO_DIAG"] == "1"
    /// Session-only resume position (task #94.2): seek here before the first reveal so
    /// returning to a video lands where you left off, with no frame-0 flash (the poster
    /// holds until the seek lands). `0` = play from the start.
    private let startSecs: Double
    /// Paused before its first picture: that one is shown, and nothing plays (task #179).
    private var holds = false
    /// The core's scale mode (0 Fit / 1 Fill / 2 Original), mirrored onto the layer so
    /// video honors 8/9/0 like a still. Zoom/pan/rotation parity is a later increment.
    private var scaleMode: UInt8

    /// What to say about a playback failure. The system's words for one of iCloud's, such as "The
    /// request timed out.", don't say what it was about.
    nonisolated static func failure(_ error: Error?, streamed: Bool) -> String {
        guard streamed else { return error?.localizedDescription ?? "Video playback failed" }
        let what = "Couldn’t play this video"
        return error.map { "\(what): \($0.localizedDescription)" } ?? what
    }

    /// Classify a playback failure for the FFmpeg-fallback decision (task #84
    /// §8a level 2): demux/codec-shaped failures are worth retrying through the
    /// FFmpeg session; missing-file / permission / network / DRM failures are
    /// not — no other backend can fix those, so the error should surface now.
    /// Unknown errors default to eligible (worst case: one extra failed open
    /// before the same error surfaces from the session).
    static func isFallbackEligible(_ error: Error?) -> Bool {
        guard let e = error as NSError? else { return true }
        switch e.domain {
        case NSURLErrorDomain:
            return false // network/file-URL resolution — not a codec problem
        case NSCocoaErrorDomain:
            return ![
                NSFileReadNoSuchFileError, NSFileNoSuchFileError, NSFileReadNoPermissionError,
            ].contains(e.code)
        case AVFoundationErrorDomain:
            return ![
                AVError.contentIsProtected.rawValue,
                AVError.contentIsNotAuthorized.rawValue,
                AVError.applicationIsNotAuthorized.rawValue,
            ].contains(e.code)
        case NSPOSIXErrorDomain:
            return ![Int(ENOENT), Int(EACCES), Int(EPERM)].contains(e.code)
        default:
            return true
        }
    }

    /// Play a loose file by URL.
    convenience init(
        url: URL, muted: Bool, sessionId: UInt64, scaleMode: UInt8, canvas: MetalCanvasNSView,
        model: CoreModel, startSecs: Double = 0
    ) {
        self.init(
            item: AVPlayerItem(url: url), loader: nil, muted: muted, sessionId: sessionId,
            scaleMode: scaleMode, canvas: canvas, model: model, startSecs: startSecs)
    }

    /// Play an archive (ZIP/7z) entry from in-RAM `data` — no file URL, so an
    /// `AVAssetResourceLoaderDelegate` serves the bytes to a custom-scheme `AVURLAsset`
    /// on demand (never written to disk; privacy #2). `name` gives the real extension so
    /// the loader can resolve the content type AVPlayer needs.
    convenience init(
        data: Data, name: String, muted: Bool, sessionId: UInt64, scaleMode: UInt8,
        canvas: MetalCanvasNSView, model: CoreModel, startSecs: Double = 0
    ) {
        let loader = ArchiveVideoLoader(data: data, name: name)
        let asset = loader.makeAsset()
        self.init(
            item: AVPlayerItem(asset: asset), loader: loader, muted: muted, sessionId: sessionId,
            scaleMode: scaleMode, canvas: canvas, model: model, startSecs: startSecs)
    }

    /// What it takes to read a frame of this video while the player goes on.
    struct FrameSource {
        fileprivate let asset: AVAsset
        fileprivate let composition: AVVideoComposition?
        fileprivate let loader: ArchiveVideoLoader?
        /// While it plays: right now. The core knows that only from the last report.
        fileprivate let now: CMTime?
    }

    var frameSource: FrameSource {
        FrameSource(
            asset: item.asset, composition: item.videoComposition, loader: resourceLoader,
            now: player.rate != 0 ? player.currentTime() : nil)
    }

    /// The frame at `time`, or right now if it plays, upright and in standard range. The one before when
    /// there's none, such as past the end.
    nonisolated static func frame(
        of source: FrameSource, at time: CMTime, maxEdge: Int
    ) async -> CGImage? {
        for before in [0, 1.0] {
            let frames = AVAssetImageGenerator(asset: source.asset)
            frames.appliesPreferredTrackTransform = true
            frames.maximumSize = CGSize(width: maxEdge, height: maxEdge)
            frames.videoComposition = source.composition
            frames.requestedTimeToleranceBefore = CMTime(seconds: before, preferredTimescale: 600)
            frames.requestedTimeToleranceAfter = .zero
            if let image = try? await frames.image(at: source.now ?? time).image { return image }
        }
        return nil
    }

    init(
        item: AVPlayerItem, loader: ArchiveVideoLoader?, muted: Bool, sessionId: UInt64,
        scaleMode: UInt8, canvas: MetalCanvasNSView, model: CoreModel, startSecs: Double = 0,
        streamed: Bool = false, warm: AVPlayer? = nil
    ) {
        self.sessionId = sessionId
        self.streamed = streamed
        self.scaleMode = scaleMode
        self.canvas = canvas
        self.model = model
        self.resourceLoader = loader
        self.item = item
        self.startSecs = startSecs
        player = warm ?? AVPlayer(playerItem: item)
        // For another playback speed. It's better for voices than the other one (task #201).
        item.audioTimePitchAlgorithm = .timeDomain
        player.volume = model.movieGain
        player.isMuted = muted
        // Hold the last frame at EOS (parity: end-of-stream parks; `P` replays).
        player.actionAtItemEnd = .pause
        playerLayer = AVPlayerLayer(player: player)
        // If the poster already supplied the catalog, the core has the
        // chapter list. A quick Play or an archive can use this asset instead.
        if loader != nil || !model.trackCatalogReady {
            chapterTask = Task { [weak self, asset = item.asset] in
                let chapters = await MovieChapters.load(asset)
                guard !Task.isCancelled else { return }
                self?.model?.setNativeChapters(sessionId, chapters)
            }
        }
        canvas.attachVideoLayer(playerLayer) // hidden until the first frame
        relayout() // apply the initial scale mode (Fit/Fill now; Original once ready)

        // Reveal on the first displayable frame, then start playback — the poster
        // (drawn by wgpu into the Metal layer) shows until this fires.
        readyObs = playerLayer.observe(\.isReadyForDisplay, options: [.initial, .new]) {
            [weak self] layer, _ in
            MainActor.assumeIsolated {
                guard let self, layer.isReadyForDisplay, !self.revealed else { return }
                self.revealed = true
                let readyAt = CMTimeGetSeconds(self.player.currentTime())
                let action = OpenStartPolicy.action(
                    startSecs: self.startSecs, readyAt: readyAt,
                    chapter: self.model?.chapterLaunchSession == self.sessionId)
                blazeTrace("native video \(self.sessionId): first frame ready at "
                    + String(format: "%.3f", readyAt) + " startSecs=\(self.startSecs) -> \(action)")
                // Any seek happens FIRST, with reveal + play on its completion, so the layer
                // shows the right frame — the wgpu poster holds until then, so there's no
                // jump. A remembered position may use a nearby keyframe. Both
                // chapter choices and correcting a late first frame need exact seeks.
                switch action {
                case .revealNow:
                    self.revealAndPlay()
                case .seekExactlyToStart:
                    self.player.seek(to: .zero, toleranceBefore: .zero, toleranceAfter: .zero) {
                        [weak self] _ in
                        MainActor.assumeIsolated {
                            guard let self else { return }
                            self.revealAndPlay()
                        }
                    }
                case .seekToResume(let secs), .seekToChapter(let secs):
                    let tolerance: CMTime = action == .seekToChapter(secs)
                        ? .zero : CMTime(seconds: 0.25, preferredTimescale: 600)
                    self.player.seek(
                        to: CMTime(seconds: secs, preferredTimescale: 600),
                        toleranceBefore: tolerance, toleranceAfter: tolerance
                    ) { [weak self] _ in
                        MainActor.assumeIsolated {
                            guard let self else { return }
                            self.revealAndPlay()
                        }
                    }
                }
            }
        }
        // Report opened facts once ready; surface a decode/open failure.
        statusObs = item.observe(\.status, options: [.new]) { [weak self] item, _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                switch item.status {
                case .readyToPlay:
                    Task { await self.openOrHandOver() }
                case .failed:
                    let msg = Self.failure(item.error, streamed: self.streamed)
                    blazeTrace("native video \(self.sessionId): FAILED \(msg)")
                    self.model?.nativeVideoFailed(
                        self.sessionId, error: msg,
                        recoverable: Self.isFallbackEligible(item.error))
                default:
                    break
                }
            }
        }
        // One that was asked for ahead may have been ready for a while.
        if item.status == .readyToPlay { Task { await openOrHandOver() } }
        // Playback state → the core proxy (only once revealed, so the pre-roll paused
        // state doesn't masquerade as a user pause).
        timeControlObs = player.observe(\.timeControlStatus, options: [.new]) {
            [weak self] player, _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                blazeTrace("native video \(self.sessionId): timeControl=\(player.timeControlStatus.rawValue) "
                    + "at=\(String(format: "%.3f", CMTimeGetSeconds(player.currentTime()))) revealed=\(self.revealed)")
                guard let state = Self.stateCode(
                    player.timeControlStatus, revealed: self.revealed, ended: self.ended
                ) else { return }
                self.model?.nativeVideoStateChanged(self.sessionId, state: state)
            }
        }
        endObs = NotificationCenter.default.addObserver(
            forName: .AVPlayerItemDidPlayToEndTime, object: item, queue: .main
        ) { [weak self] _ in
            // Delivered on `.main` (per `queue:`), so assume main-actor isolation — the
            // same bridge the KVO observers above use to touch `self`'s @MainActor state.
            MainActor.assumeIsolated {
                guard let self else { return }
                self.ended = true
                blazeTrace("native video \(self.sessionId): EOS — parking last frame")
                self.model?.nativeVideoEnded(self.sessionId)
                self.publishProgress()
            }
        }
        // Drive the info-line scrubber's position (the core keeps no video clock, so the
        // player is the source). ~20 Hz so the knob tracks the true playhead directly — no
        // animation glide (which would lag a sample behind and snap forward on pause).
        timeObserver = player.addPeriodicTimeObserver(
            forInterval: CMTime(seconds: 0.05, preferredTimescale: 600), queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.publishProgress() }
        }
        let src = resourceLoader == nil ? "file" : "archive-bytes"
        blazeTrace("native video \(sessionId): opening (\(src)) muted=\(muted) startSecs=\(startSecs) "
            + "itemAt=\(String(format: "%.3f", CMTimeGetSeconds(item.currentTime())))")
    }

    /// Unhide the layer (poster → video, no black flash) and start playback. Called
    /// once, from the first-frame reveal — directly, or after the resume seek lands.
    private func revealAndPlay() {
        started = true
        firstPicture?.cancel()
        canvas?.revealVideoLayer()
        if holds {
            // The player was never told to play, so it says nothing about a pause.
            model?.nativeVideoStateChanged(sessionId, state: 3)
            publishProgress()
        } else {
            player.play()
        }
        blazeTrace("native video \(sessionId): revealed + \(holds ? "waiting at" : "playing from") "
            + String(format: "%.3f", CMTimeGetSeconds(player.currentTime())))
    }

    /// Call `otherwise` when nothing comes of this item (see `FirstPictureWait`).
    func expectFirstPicture(
        again: Bool, hurried: Bool, otherwise: @escaping (FirstPictureWait.Next) -> Void
    ) {
        firstPicture = Task { [weak self] in
            var wait = FirstPictureWait(again: again, hurried: hurried)
            while true {
                try? await Task.sleep(for: .seconds(1))
                guard !Task.isCancelled, let self, !self.stopped, !self.started else { return }
                let sign = FirstPictureWait.Sign(of: self.item)
                let visible = self.canvas?.window?.occlusionState.contains(.visible) ?? false
                let next = wait.next(sign, visible: visible, at: .now)
                guard next != .wait else { continue }
                blazeTrace("native video \(self.sessionId): no picture, \(sign) -> \(next)")
                return otherwise(next)
            }
        }
    }

    /// Push the current position/duration/playing to the model for the scrubber row.
    private func publishProgress() {
        let dur = item.duration
        let total = dur.isNumeric ? max(0, CMTimeGetSeconds(dur)) : 0
        let pos = max(0, CMTimeGetSeconds(player.currentTime()))
        if Self.playheadDiag {
            blazeTrace("native video \(sessionId): playhead=\(String(format: "%.3f", pos)) "
                + "status=\(player.timeControlStatus.rawValue) rate=\(player.rate)")
        }
        model?.updateVideoProgress(
            sessionId,
            elapsed: pos.isFinite ? pos : 0,
            total: total.isFinite ? total : 0,
            playing: !ended && player.timeControlStatus == .playing)
    }

    /// Scrubbing back from the parked frame leaves AVPlayer paused. Since its
    /// rate doesn't change, there may be no KVO notification to tell the core.
    private func leaveEndForSeek() {
        guard ended else { return }
        ended = false
        model?.nativeVideoStateChanged(sessionId, state: 3)
    }

    /// Seek to `fraction` (0…1) of the duration — the info-line scrubber. Precise enough
    /// for scrubbing; AVPlayer coalesces a rapid series (a new seek supersedes a pending).
    func seek(toFraction fraction: Double) {
        blazeTrace("native video \(sessionId): seek(toFraction: \(fraction)) at \(String(format: "%.3f", CMTimeGetSeconds(player.currentTime())))")
        let dur = item.duration
        guard dur.isNumeric, CMTimeGetSeconds(dur) > 0 else { return }
        let secs = max(0.0, min(1.0, fraction)) * CMTimeGetSeconds(dur)
        if fraction < 1 { leaveEndForSeek() }
        player.seek(
            to: CMTime(seconds: secs, preferredTimescale: 600),
            toleranceBefore: CMTime(seconds: 0.25, preferredTimescale: 600),
            toleranceAfter: CMTime(seconds: 0.25, preferredTimescale: 600))
        publishProgress() // immediate feedback; the observer catches up
    }

    /// A chapter is a precise destination. A scrub tolerance here can land
    /// before its start, causing Next Chapter to jump to the same mark again.
    func seekChapter(seconds: Double, generation: UInt64) {
        leaveEndForSeek()
        player.seek(
            to: CMTime(seconds: seconds, preferredTimescale: 1_000_000_000),
            toleranceBefore: .zero, toleranceAfter: .zero
        ) { [weak self] finished in
            MainActor.assumeIsolated {
                guard let self else { return }
                if finished { self.publishProgress() }
                self.model?.nativeVideoSeekCompleted(
                    self.sessionId, generation: generation, finished: finished)
            }
        }
    }

    /// Seek by a signed millisecond delta from the current time — the ±2 s / Shift ±10 s
    /// arrow-seek (and hold-to-scrub). Clamps to `[0, duration]`. Reports completion tagged
    /// with the core's `generation` so a superseded seek (a newer press cancels this one:
    /// `finished == false`) is told apart from a clean landing, keeping the proxy's
    /// in-flight bookkeeping honest. A small tolerance keeps rapid held seeks responsive.
    func seek(byMilliseconds deltaMs: Int64, generation: UInt64) {
        blazeTrace("native video \(sessionId): seek(byMilliseconds: \(deltaMs)) at \(String(format: "%.3f", CMTimeGetSeconds(player.currentTime())))")
        let dur = item.duration
        guard dur.isNumeric else { return }
        let total = CMTimeGetSeconds(dur)
        let target = max(
            0.0, min(total, CMTimeGetSeconds(player.currentTime()) + Double(deltaMs) / 1000.0))
        if target < total { leaveEndForSeek() }
        player.seek(
            to: CMTime(seconds: target, preferredTimescale: 600),
            toleranceBefore: CMTime(seconds: 0.1, preferredTimescale: 600),
            toleranceAfter: CMTime(seconds: 0.1, preferredTimescale: 600)
        ) { [weak self] finished in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.model?.nativeVideoSeekCompleted(
                    self.sessionId, generation: generation, finished: finished)
            }
        }
        publishProgress()
    }

    /// Frame-step one frame (`,`/`.`). Stepping is scrubbing, not playback: pause first (the
    /// `AVPlayerItem` steps only while paused), then no-op when the item can't step that way.
    func step(forward: Bool) {
        blazeTrace("native video \(sessionId): step(forward: \(forward)) at \(String(format: "%.3f", CMTimeGetSeconds(player.currentTime())))")
        if player.timeControlStatus != .paused { player.pause() }
        guard forward ? item.canStepForward : item.canStepBackward else { return }
        if !forward { leaveEndForSeek() }
        item.step(byCount: forward ? 1 : -1)
        publishProgress()
    }

    /// Tell the core the clip opened (duration + audio presence), once.
    /// AVPlayer calls a file ready when it can play only the sound, and then never shows a
    /// picture. HEVC labelled `hev1` and VP9 in an MP4 do that. FFmpeg plays them.
    private func openOrHandOver() async {
        let tracks = item.tracks.compactMap(\.assetTrack)
        let pictures = tracks.filter { $0.mediaType == .video }
        for track in pictures where (try? await track.load(.isDecodable)) != false {
            return reportOpened()
        }
        guard !stopped else { return } // the answer came after the person moved on
        guard !tracks.isEmpty else { return reportOpened() }
        blazeTrace("native video \(sessionId): no picture AVPlayer can show of \(pictures.count)")
        model?.nativeVideoFailed(
            sessionId,
            error: pictures.isEmpty
                ? "This file has sound but no picture" : "This video can't be played",
            recoverable: !pictures.isEmpty)
    }

    private func reportOpened() {
        guard !reportedOpened, !stopped else { return }
        reportedOpened = true
        let d = item.duration
        let durationMs: Int64 = d.isNumeric ? Int64((CMTimeGetSeconds(d) * 1000).rounded()) : -1
        let hasAudio = item.tracks.contains { $0.assetTrack?.mediaType == .audio }
        model?.nativeVideoOpened(sessionId, durationMs: durationMs, hasAudio: hasAudio)
        relayout() // presentationSize is known now → Original can size 1:1
        reportActiveAudioTrack() // AVFoundation has made its automatic choice by now (#99)
        chooseSubtitles()
    }

    /// Whether Blaze draws subtitles for this film, its own or others.
    var blazeDrawsSubtitles = false {
        didSet {
            // Before it's open, asking for the options could block the window.
            if reportedOpened, blazeDrawsSubtitles != oldValue { chooseSubtitles() }
        }
    }

    private func chooseSubtitles() {
        guard let group = item.asset.mediaSelectionGroup(forMediaCharacteristic: .legible) else { return }
        if !blazeDrawsSubtitles, MACaptionAppearanceGetDisplayType(.user) == .alwaysOn {
            return item.selectMediaOptionAutomatically(in: group)
        }
        let audio = audibleGroup.flatMap { item.currentMediaSelection.selectedMediaOption(in: $0) }
        item.select(
            blazeDrawsSubtitles ? nil : Self.signs(in: group, for: audio?.extendedLanguageTag), in: group)
    }

    /// Left to itself, the player shows the subtitles inside a film on some Macs and not on others, whether or not
    /// they're switched on in Blaze. So Blaze decides. Without subtitles there are still the ones for signs and
    /// foreign words, in the language that's spoken. People who have captions always on in macOS keep them.
    nonisolated static func signs(
        in group: AVMediaSelectionGroup, for language: String?
    ) -> AVMediaSelectionOption? {
        guard let language else { return nil }
        let forced = AVMediaSelectionGroup.mediaSelectionOptions(
            from: group.options, withMediaCharacteristics: [.containsOnlyForcedSubtitles])
        let spoken = Locale.Language(identifier: language).languageCode
        return forced.first {
            $0.extendedLanguageTag.map { Locale.Language(identifier: $0).languageCode } == spoken
        }
    }

    // MARK: - Audio track selection (task #99)

    /// The asset's audible media-selection group — AVFoundation's own model of "the audio
    /// tracks you may choose between", and the only handle `select(_:in:)` accepts.
    private var audibleGroup: AVMediaSelectionGroup? {
        item.asset.mediaSelectionGroup(forMediaCharacteristic: .audible)
    }

    /// An option's identity as bytes, in the **same binary-plist encoding** the catalog
    /// stored (`option_identity` in blaze-decode). Comparing these is how a row is matched to a
    /// live option without trusting an ordinal — the phase-0 spike proved the round-trip.
    ///
    /// ⚠ **`propertyList()` is a METHOD, not a property.** Writing `option.propertyList`
    /// compiles happily and hands `PropertyListSerialization` a *function reference*, which
    /// it rejects ("property lists cannot contain objects of type 'CFType'") — and `try?`
    /// swallows that, so every identity silently came back `nil`. Nil compares equal to nil,
    /// so the failure even looked like a match. That killed the whole AVPlayer path: no
    /// locator resolved, no MP4 track could be selected, and no row could tick. Measured
    /// against a real two-track MP4: `propertyList` → serialize error; `propertyList()` →
    /// 208 bytes that round-trip back to an `isEqual:` option.
    private func identity(of option: AVMediaSelectionOption) -> Data? {
        do {
            return try PropertyListSerialization.data(
                fromPropertyList: option.propertyList(), format: .binary, options: 0)
        } catch {
            // Never silently: a nil identity disables audio selection on this whole route,
            // and nil-compares-equal-to-nil made the last failure look like a match. If this
            // ever fires, the locator contract with blaze-decode's `option_identity` has broken.
            blazeTrace("audio: option identity failed to serialize (#99): \(error)")
            return nil
        }
    }

    /// Which picker row AVFoundation is **actually playing** (`-1` = unknown), by matching
    /// its current selection against the rows' stored property lists.
    ///
    /// Synchronous, unlike the sample-buffer route's decoder: `currentMediaSelection` is
    /// readable on the spot, so this can be asked at menu-open — which is exactly when it
    /// must be asked. It reports what the player *selected*, including AVFoundation's own
    /// automatic choice, rather than predicting it.
    ///
    /// Requires the picker rows to be built already (it compares against them), so callers
    /// must refresh first — `CoreModel.audioTrackRows()` owns that order.
    func currentAudioRow() -> Int {
        guard let model, let group = audibleGroup,
            let current = item.currentMediaSelection.selectedMediaOption(in: group),
            let want = identity(of: current)
        else {
            return -1
        }
        return model.audioRowMatching(plist: want)
    }

    /// Push the current selection to the core (used right after a switch, where the tick
    /// must move without waiting for the next menu open).
    func reportActiveAudioTrack() {
        model?.reportActiveAudioRow(currentAudioRow())
    }

    /// Switch to the audio track at picker row `row`.
    ///
    /// Cheap next to the sample-buffer route: `select(_:in:)` swaps the track on a playing
    /// item with no reader rebuild, no format to re-describe, and no re-seek — AVPlayer
    /// re-primes internally and owns the clock throughout.
    func selectAudioTrack(row: Int) {
        blazeTrace("native video \(sessionId): selectAudioTrack(row: \(row)) at \(String(format: "%.3f", CMTimeGetSeconds(player.currentTime())))")
        guard let model else { return }
        guard let group = audibleGroup,
            let plist = model.audioRowAvPlist(row),
            let obj = try? PropertyListSerialization.propertyList(
                from: plist, options: [], format: nil),
            let option = group.mediaSelectionOption(withPropertyList: obj)
        else {
            model.audioTrackSwitched(row: row, ok: false)
            return
        }
        item.select(option, in: group)
        chooseSubtitles()
        // Confirm from the player rather than assuming the select took: re-read the current
        // selection and report THAT. A switch that silently didn't happen must not toast.
        reportActiveAudioTrack()
        let landed = item.currentMediaSelection.selectedMediaOption(in: group)
        let ok = landed.flatMap(identity(of:)) == plist
        model.audioTrackSwitched(row: row, ok: ok)
    }

    /// Mirror the core's scale mode (8/9/0) onto the layer. Re-lays-out on a real change.
    func setScaleMode(_ mode: UInt8) {
        guard mode != scaleMode else { return }
        scaleMode = mode
        relayout()
    }

    /// The last placement applied, to skip redundant CALayer writes when the pump ticks
    /// with no view change (steady playback). Raw px + rotation + scale + canvas size.
    private struct PlacementKey: Equatable {
        let x, y, w, h: Float
        let rot: UInt8
        let scale, cw, ch: CGFloat
    }
    private var lastPlacement: PlacementKey?

    /// Place the `AVPlayerLayer` to match the core's still geometry — Fit/Fill/Original,
    /// zoom, pan, and rotation, all in parity with a photo (task 79.9 phase 3). Pulls the
    /// core's computed placement (physical px, top-left) and converts it to the layer's
    /// point / bottom-left-origin space, applying rotation as a center transform. Before the
    /// renderer/fit exist (pre-first-frame) it falls back to a scale-mode-only placement.
    func relayout() {
        guard let canvas else { return }
        let bounds = canvas.bounds
        let scale = canvas.window?.backingScaleFactor ?? 2.0
        let p = model?.videoPlacement()
        if let p, p.valid, p.w > 0.5, p.h > 0.5 {
            applyPlacement(p, bounds: bounds, scale: scale)
        } else {
            lastPlacement = nil
            relayoutScaleMode(bounds: bounds, scale: scale)
        }
    }

    /// Apply the core's placement. `x/y/w/h` are physical px, top-left; `w/h` are the
    /// *rotated* footprint. We size the layer to the *unrotated* displayed size (so the
    /// video fills it at its true aspect with `.resize`), center it on the footprint, and
    /// rotate about that center. The core owns fit/zoom/pan, so the result matches the still.
    private func applyPlacement(_ p: VideoPlacementFfi, bounds: CGRect, scale: CGFloat) {
        let key = PlacementKey(
            x: p.x, y: p.y, w: p.w, h: p.h, rot: p.rotation,
            scale: scale, cw: bounds.width, ch: bounds.height)
        if lastPlacement == key { return } // unchanged — skip the CALayer writes
        lastPlacement = key

        let footW = CGFloat(p.w) / scale
        let footH = CGFloat(p.h) / scale
        // Footprint center: core top-left px → layer point, bottom-left origin (y-flip).
        let centerX = (CGFloat(p.x) + CGFloat(p.w) / 2) / scale
        let centerY = bounds.height - (CGFloat(p.y) + CGFloat(p.h) / 2) / scale
        // The footprint is the rotated size; un-swap for 90°/270° to get the layer's own
        // (unrotated) bounds, which then carry the video's native aspect.
        let swaps = p.rotation == 1 || p.rotation == 3
        let bw = swaps ? footH : footW
        let bh = swaps ? footW : footH
        // CW quadrants. The layer's geometry is y-up (bottom-left), where a positive
        // z-rotation is counter-clockwise, so negate to rotate clockwise like the still.
        let angle = -CGFloat(p.rotation) * .pi / 2

        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        playerLayer.contentsScale = scale
        playerLayer.videoGravity = .resize // bounds already carry the displayed aspect
        playerLayer.anchorPoint = CGPoint(x: 0.5, y: 0.5)
        playerLayer.bounds = CGRect(x: 0, y: 0, width: bw, height: bh)
        playerLayer.position = CGPoint(x: centerX, y: centerY)
        playerLayer.transform = CATransform3DMakeRotation(angle, 0, 0, 1)
    }

    /// Pre-first-frame fallback (no renderer/fit yet): scale-mode-only placement, no zoom/
    /// pan/rotation. Resets any prior rotation transform so `frame` is well-defined.
    private func relayoutScaleMode(bounds: CGRect, scale: CGFloat) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        playerLayer.transform = CATransform3DIdentity
        playerLayer.anchorPoint = CGPoint(x: 0.5, y: 0.5)
        playerLayer.position = CGPoint(x: bounds.midX, y: bounds.midY)
        playerLayer.bounds = CGRect(x: 0, y: 0, width: bounds.width, height: bounds.height)
        playerLayer.contentsScale = scale
        switch scaleMode {
        case 1: playerLayer.videoGravity = .resizeAspectFill // Fill
        case 2: playerLayer.videoGravity = .resizeAspect // Original (pre-size — refined once placed)
        default: playerLayer.videoGravity = .resizeAspect // Fit
        }
    }

    func setGain(_ gain: Float) { player.volume = gain }

    /// The playback speed (task #201), kept through pauses.
    func setSpeed(_ speed: Float) {
        player.defaultRate = speed
        if player.rate != 0 { player.rate = speed }
    }

    #if BLAZE_MOVIE_LAB
    var outputGain: Float { player.volume }
    #endif

    /// For something that goes on by itself. A video keeps the display awake, and this shouldn't.
    func letsDisplaySleep() { player.preventsDisplaySleepDuringVideoPlayback = false }

    func setMuted(_ muted: Bool) {
        player.isMuted = muted
    }

    func pause() {
        if !started { holds = true }
        player.pause()
        // Publish the paused playhead now: frame capture (Copy / Copy Text / Describe /
        // Export of the frame on screen, task #81) reads the core's mirror of it, which
        // must be exact once paused rather than up to one observer tick stale.
        publishProgress()
    }

    /// Resume — or replay when parked at EOS (seek to zero first, then play). The seek is
    /// EXACT: a default-tolerance `seek(to: .zero)` is free to snap to the nearest keyframe,
    /// and on a clip whose only early I-frame sits in the edit list's trimmed lead-in that
    /// is 0.933 s in — every replay skipped the start (task #139, see `OpenStartPolicy`).
    func resume() {
        holds = false
        guard started else { return }  // then it plays from its first picture on
        if ended {
            ended = false
            player.seek(to: .zero, toleranceBefore: .zero, toleranceAfter: .zero)
        }
        player.play()
    }

    /// Tear down fully: pause, drop every observer, detach the layer. Idempotent.
    func stop() {
        stopped = true
        firstPicture?.cancel()
        chapterTask?.cancel()
        chapterTask = nil
        player.pause()
        readyObs?.invalidate()
        readyObs = nil
        statusObs?.invalidate()
        statusObs = nil
        timeControlObs?.invalidate()
        timeControlObs = nil
        if let timeObserver {
            player.removeTimeObserver(timeObserver)
            self.timeObserver = nil
        }
        if let endObs {
            NotificationCenter.default.removeObserver(endObs)
            self.endObs = nil
        }
        canvas?.detachVideoLayer()
        if streamed { player.replaceCurrentItem(with: nil) }
        blazeTrace("native video \(sessionId): stopped + torn down")
    }

    deinit {
        // Safety net if `stop()` wasn't called; observer removal is thread-safe.
        readyObs?.invalidate()
        statusObs?.invalidate()
        timeControlObs?.invalidate()
        if let timeObserver {
            player.removeTimeObserver(timeObserver)
        }
        if let endObs {
            NotificationCenter.default.removeObserver(endObs)
        }
    }

    /// AVPlayer can report .paused after DidPlayToEndTime. Keep the core at
    /// Ended and release media keys until the user seeks back or replays.
    nonisolated static func stateCode(
        _ status: AVPlayer.TimeControlStatus, revealed: Bool, ended: Bool
    ) -> UInt8? {
        guard revealed, !ended else { return nil }
        switch status {
        case .playing: return 2
        case .waitingToPlayAtSpecifiedRate: return 1
        case .paused: return 3
        @unknown default: return 0
        }
    }
}
