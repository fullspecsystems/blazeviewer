// The core's songs (crates/blaze-mac-ffi/src/preview_song.rs), each handle owned by an object that frees it.
import BlazeSong
import CoreGraphics
import Foundation
import RustXcframework

/// What's shown. Made on a worker, then used on the main thread only.
final class Song: @unchecked Sendable {
    private let handle: OpaquePointer
    let words: Words
    let cover: CGImage?
    /// What plays it, or `nil` if nothing can.
    let sound: Sound?

    /// Reads the file, so not on the main thread.
    init?(_ url: URL) {
        let opened = url.withUnsafeFileSystemRepresentation { blaze_song_open($0, 640) }
        guard let opened else { return nil }
        handle = opened
        words = Words(take(blaze_song_text(opened)))
        cover = blaze_song_cover(opened).flatMap(image)
        sound = blaze_song_sound(opened).map(Sound.init)
    }

    deinit { blaze_song_free(handle) }

    /// In seconds, 0 if it isn't known. Counting can correct it.
    var length: Double { blaze_song_length(handle) }

    /// Go on with the waveform: whether there's more to draw, and whether to ask again.
    func readOn(played: Bool) -> (news: Bool, more: Bool) {
        let said = blaze_song_read_on(handle, played)
        return (said & 1 != 0, said & 2 != 0)
    }

    /// How high each column's peak and its loudness are, from 0 to 1.
    func waveform(_ count: Int) -> (peaks: [Float], levels: [Float])? {
        var all = [Float](repeating: 0, count: count * 2)
        guard count > 0, blaze_song_waveform(handle, &all, count) == count else { return nil }
        return (stride(from: 0, to: all.count, by: 2).map { all[$0] }, stride(from: 1, to: all.count, by: 2).map { all[$0] })
    }

    /// The notes at a time, for an area of that size.
    func notes(at time: Double, _ size: CGSize) -> (BlazeNotes, levels: [Float])? {
        var levels = [Float](repeating: 0, count: 64)
        let notes = blaze_song_notes(handle, time, Float(size.width), Float(size.height), &levels, levels.count)
        return notes.rows == 0 ? nil : (notes, Array(levels.prefix(Int(notes.channels))))
    }

    /// The channels' numbers and the rows, as `notes` found them.
    func rows() -> (channels: [String], rows: [NoteRow]) {
        var lines = take(blaze_song_rows(handle)).components(separatedBy: "\n")
        let channels = lines.removeFirst().split(separator: "\t").map(String.init)
        return (channels, lines.map { line in
            let parts = line.split(separator: "\t", maxSplits: 1, omittingEmptySubsequences: false)
            return NoteRow(number: Int(parts[0]), text: parts.count > 1 ? String(parts[1]) : "")
        })
    }
}

/// What a song says about itself.
struct Words: Equatable {
    var title = ""
    var artist = ""
    var format = ""
    var facts: [(label: String, value: String)] = []
    var message: [String] = []
    var instruments: [String] = []
    var samples: [String] = []

    init(_ said: String) {
        for line in said.split(separator: "\n") {
            let parts = line.split(separator: "\t", maxSplits: 2, omittingEmptySubsequences: false).map(String.init)
            guard parts.count > 1 else { continue }
            switch parts[0] {
            case "T": title = parts[1]
            case "A": artist = parts[1]
            case "F": format = parts[1]
            case "P": facts.append((parts[1], parts.count > 2 ? parts[2] : ""))
            case "M": message.append(parts[1])
            case "I": instruments.append(parts[1])
            case "S": samples.append(parts[1])
            default: break
            }
        }
    }

    func fact(_ label: String) -> String? { facts.first { $0.label == label }?.value }

    static func == (a: Self, b: Self) -> Bool {
        a.title == b.title && a.artist == b.artist && a.format == b.format && a.message == b.message
            && a.instruments == b.instruments && a.samples == b.samples
            && a.facts.elementsEqual(b.facts, by: ==)
    }
}

/// What plays a song. For one thread at a time, which is the player's own.
final class Sound: @unchecked Sendable {
    private let handle: OpaquePointer
    let rate: Double
    let channels: Int

    init(_ handle: OpaquePointer) {
        self.handle = handle
        rate = Double(blaze_sound_rate(handle))
        channels = Int(blaze_sound_channels(handle))
    }

    deinit { blaze_sound_free(handle) }

    /// How many frames were written: 0 at the end, less if it can't go on.
    func read(_ out: UnsafeMutablePointer<Float>, frames: Int) -> Int { blaze_sound_read(handle, out, frames) }

    func seek(to time: Double) -> Double { blaze_sound_seek(handle, time) }
}

private func take(_ text: UnsafeMutablePointer<CChar>?) -> String {
    guard let text else { return "" }
    defer { blaze_preview_text_free(text) }
    return String(cString: text)
}

/// A copy, so nothing has to be kept for it.
private func image(_ cover: OpaquePointer) -> CGImage? {
    defer { blaze_preview_free(cover) }
    var count = 0
    guard let pixels = blaze_preview_pixels(cover, &count),
        let data = CFDataCreate(nil, pixels, count), let provider = CGDataProvider(data: data),
        let space = CGColorSpace(name: CGColorSpace.sRGB)
    else { return nil }
    let (width, height) = (Int(blaze_preview_width(cover)), Int(blaze_preview_height(cover)))
    return CGImage(
        width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4, space: space,
        bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue), provider: provider,
        decode: nil, shouldInterpolate: true, intent: .defaultIntent)
}
