// Do videos that are only in iCloud start playing (task #88)? And if one doesn't within 5 seconds,
// which wins: waiting longer, or asking Photos for a second item? Run it with photos-video-check.sh.
//
// It plays random videos muted and without a window, and stops each at its first picture. It prints
// numbers only, no names and no ids, and changes nothing. Without --play N it downloads nothing.
import AVFoundation
import AppKit
import Photos

setvbuf(stdout, nil, _IOLBF, 0)
let started = ContinuousClock.now
func ms(_ d: Duration) -> Int { Int(d.components.seconds * 1000 + d.components.attoseconds / 1_000_000_000_000_000) }
let args = CommandLine.arguments
let plays = args.firstIndex(of: "--play").flatMap { Int(args[$0 + 1]) } ?? 0

@MainActor final class Try {
    let label: String
    let asked = ContinuousClock.now
    var arrived: Int?, first: Int?, failed: String?
    private var player: AVPlayer?
    private var output: AVPlayerItemVideoOutput?
    private var request: PHImageRequestID = 0

    init(_ label: String, _ asset: PHAsset) {
        self.label = label
        let o = PHVideoRequestOptions()
        o.isNetworkAccessAllowed = true
        o.deliveryMode = .automatic
        request = PHImageManager.default().requestPlayerItem(forVideo: asset, options: o) { item, info in
            let error = (info?[PHImageErrorKey] as? NSError).map { "\($0.domain) \($0.code)" }
            DispatchQueue.main.async { MainActor.assumeIsolated { self.got(item, error) } }
        }
    }
    private func got(_ item: AVPlayerItem?, _ error: String?) {
        arrived = ms(.now - asked)
        guard let item else { failed = error ?? "no item"; return }
        let out = AVPlayerItemVideoOutput(pixelBufferAttributes: nil)
        item.add(out)
        output = out
        let p = AVPlayer(playerItem: item)
        p.isMuted = true
        player = p
        p.play()
    }
    /// Look for a picture.
    func look() {
        guard first == nil, failed == nil, let p = player, let item = p.currentItem else { return }
        if item.status == .failed {
            let e = item.error as NSError?
            failed = e.map { "\($0.domain) \($0.code)" } ?? "failed"
        }
        let t = item.currentTime()
        if let out = output, out.hasNewPixelBuffer(forItemTime: t),
            out.copyPixelBuffer(forItemTime: t, itemTimeForDisplay: nil) != nil { first = ms(.now - asked) }
    }
    var state: String {
        guard let item = player?.currentItem else { return "no item yet" }
        let loaded = item.loadedTimeRanges.map { $0.timeRangeValue.duration.seconds }.reduce(0, +)
        return "status \(item.status.rawValue), \(String(format: "%.1f", loaded)) s loaded"
    }
    func stop() {
        PHImageManager.default().cancelImageRequest(request)
        player?.pause(); player?.replaceCurrentItem(with: nil); player = nil; output = nil
    }
}

func isHere(_ asset: PHAsset) async -> Bool {
    let o = PHVideoRequestOptions()
    o.isNetworkAccessAllowed = false
    o.deliveryMode = .highQualityFormat
    return await withCheckedContinuation { c in
        PHImageManager.default().requestAVAsset(forVideo: asset, options: o) { found, _, _ in
            c.resume(returning: found != nil)
        }
    }
}

@MainActor func run() async {
    let status = await PHPhotoLibrary.requestAuthorization(for: .readWrite)
    print("access: \(status.rawValue) (3 = yes)")
    guard status == .authorized else { return }
    let all = PHAsset.fetchAssets(with: .video, options: nil)
    var order = Array(0..<all.count).shuffled().makeIterator()
    var away: [PHAsset] = [], looked = 0
    let want = max(plays, 1)
    while looked < 400, away.count < want, let i = order.next() {
        let asset = all.object(at: i)
        looked += 1
        if !(await isHere(asset)), asset.duration > 3 { away.append(asset) }
    }
    print("looked at \(looked) videos: \(away.count) only in iCloud")
    for (n, asset) in away.prefix(plays).enumerated() {
        let a = Try("first", asset)
        var b: Try?
        let from = ContinuousClock.now
        while ContinuousClock.now - from < .seconds(30) {
            try? await Task.sleep(for: .milliseconds(20))
            a.look(); b?.look()
            if a.first != nil || b?.first != nil { break }
            if b == nil, ContinuousClock.now - from > .seconds(5) {
                print("  video \(n + 1): nothing after 5 s (\(a.state)); asking for a second item, keeping the first")
                b = Try("second", asset)
            }
            if a.failed != nil, b == nil || b?.failed != nil { break }
        }
        let say = { (t: Try) in
            "\(t.label): item \(t.arrived.map(String.init) ?? "-") ms, picture \(t.first.map(String.init) ?? "-") ms"
                + (t.failed.map { ", \($0)" } ?? "") + (t.first == nil ? ", \(t.state)" : "") }
        print("video \(n + 1) (\(Int(asset.duration)) s, \(asset.pixelWidth)x\(asset.pixelHeight)): \(say(a))"
            + (b.map { " | \(say($0)), asked 5 s later" } ?? ""))
        a.stop(); b?.stop()
        try? await Task.sleep(for: .milliseconds(500))
    }
    print("done in \(ms(.now - started) / 1000) s")
}
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
Task { @MainActor in await run(); exit(0) }
app.run()
