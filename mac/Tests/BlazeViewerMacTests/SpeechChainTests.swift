import AVFoundation
import BlazeMacFfi
import XCTest

@testable import BlazeViewerMac

/// The whole way from a file to the Transcript tab, with macOS's own engine: `BLAZE_SPEECH_FILE=<recording or
/// video>`, and a `HOME` of its own, since opening a file remembers its folder. With `BLAZE_PRETEND_LIBRARY=<folder>` as
/// well, it's a video in Apple Photos, and one named "cloud" is only in iCloud.
final class SpeechChainTests: XCTestCase {
    func testAFileIsTranscribedInTheTab() throws {
        let environment = ProcessInfo.processInfo.environment
        guard let file = environment["BLAZE_SPEECH_FILE"], environment["HOME"]?.contains("/scratchpad/") == true else {
            throw XCTSkip("no file, or the real home")
        }
        guard SpeechShim.isAvailable() else { throw XCTSkip("no speech engine on this Mac") }
        let core = AppCoreHandle(800, 600, 2)
        if environment["BLAZE_PRETEND_LIBRARY"] != nil {
            // The folder plays a photo library. Never the real one: this asks whether it's there first.
            guard !core.pretend_film("x", false).toString().isEmpty else { throw XCTSkip("no pretend library") }
            core.menu_action("open_library")
        } else {
            core.open_path(file)
        }
        let until = { (what: String, seconds: Double, done: () -> Bool) in
            let end = Date(timeIntervalSinceNow: seconds)
            while !done(), Date() < end {
                core.tick()
                while core.next_effect() != nil {}
                Thread.sleep(forTimeInterval: 0.01)
            }
            XCTAssertTrue(done(), what)
        }
        until("the tab", 10) { Array(core.inspector_tabs()).contains(3) }
        core.inspector_show_tab(3)
        // A video in an archive is only read from what plays, and nothing here plays it.
        let opened = Date()
        var film: Data?
        let waits = { core.transcript_status().toString().hasPrefix("Play this video") }
        until("words, or a reason", 20) { waits() || !core.transcript_paragraphs().isEmpty }
        let streams = waits()
        if streams {
            core.menu_action("play_pause")
            let end = Date(timeIntervalSinceNow: 20)
            while film == nil, waits(), Date() < end {
                core.tick()
                while let effect = core.next_effect() {
                    if case .PlayVideoBytes = effect { film = core.take_pending_video_bytes().shared }
                }
                Thread.sleep(forTimeInterval: 0.01)
            }
            print("CHAIN played: \(film?.count ?? 0) bytes in memory, \(core.transcript_status().toString())")
            XCTAssertFalse(film == nil && waits(), "it plays")
        }
        let start = film == nil && !streams ? opened : Date()
        until("words", 20) { !core.transcript_paragraphs().isEmpty }
        print("CHAIN first words after \(Date().timeIntervalSince(start))")
        until("a minute of it", 20) { core.transcript_status().toString() != "Listening…" && core.transcript_paragraphs().count > 3 }
        // The second is for a video that has its own.
        until("the rest", 3) { ["All transcribed", "From the video's subtitles"].contains(core.transcript_status().toString()) }
        print("CHAIN \(core.transcript_status().toString()) after \(Date().timeIntervalSince(start))")
        if let film {
            // The system's player reads the same bytes, for as long as it wants.
            core.open_path("/nowhere")
            let loader = ArchiveVideoLoader(data: film, name: "film.mp4")
            let frames = AVAssetImageGenerator(asset: loader.makeAsset())
            let frame = try frames.copyCGImage(at: CMTime(seconds: 5, preferredTimescale: 600), actualTime: nil)
            print("CHAIN a frame of \(frame.width) x \(frame.height)")
            let player = AVPlayer(playerItem: AVPlayerItem(asset: loader.makeAsset()))
            player.isMuted = true
            player.play()
            let end = Date(timeIntervalSinceNow: 10)
            while player.currentTime().seconds < 1, Date() < end {
                RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.02))
            }
            XCTAssertGreaterThan(player.currentTime().seconds, 1)
            player.pause()
            print("CHAIN played to \(player.currentTime().seconds)")
        }
        // With the models in place, who says it: `BLAZE_SPEAKERS=<where to write who speaks when>`.
        if let list = environment["BLAZE_SPEAKERS"] {
            until("the switch", 3) { core.speakers_offer() == 3 || core.speakers_offer() == 4 }
            let start = Date()
            if core.speakers_offer() == 3 { core.toggle_speakers() }
            let speakers = { core.transcript_speakers().map { $0.as_str().toString() } }
            until("the names", 60) { speakers().first?.isEmpty == false }
            print("CHAIN speakers after \(Date().timeIntervalSince(start))")
            until("the rest", 400) { core.transcript_status().toString() == "All transcribed" }
            let who = speakers()
            let times = core.transcript_headings().map { $0.as_str().toString() }
            let lines = stride(from: 0, to: who.count, by: 3).map { "\(times[$0 / 3 * 2 + 1])\t\(who[$0])\t\(who[$0 + 2])" }
            try lines.joined(separator: "\n").write(toFile: list, atomically: true, encoding: .utf8)
        }
        let headings = core.transcript_headings().map { $0.as_str().toString() }
        for (i, text) in core.transcript_paragraphs().enumerated() {
            print("CHAIN \(headings[i * 2]) | \(headings[i * 2 + 1]) | \(text.as_str().toString())")
        }
    }
}
