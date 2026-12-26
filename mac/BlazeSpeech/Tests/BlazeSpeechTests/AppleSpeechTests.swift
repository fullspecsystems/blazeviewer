import AVFoundation
import XCTest

@testable import BlazeSpeech

/// With a voice that macOS makes itself, written to a file, so nothing is heard. Skipped on a Mac without the
/// engine or without its English.
@available(macOS 26, *)
final class AppleSpeechTests: XCTestCase {
    private static let text =
        "Alice was beginning to get very tired of sitting by her sister on the bank. "
        + "Suddenly a white rabbit with pink eyes ran close by her."

    override func setUp() async throws {
        guard await AppleSpeech.state(of: "en-US") == .ready else { throw XCTSkip("no English on this Mac") }
    }

    /// How fast it is in pieces, as while something plays. `BLAZE_SPEECH=<a 16 kHz mono wav> swift test --package-path
    /// mac/BlazeSpeech -c release --filter testInPieces`. The words go to `<wav>.pieces.txt`, for `wer.py`.
    func testInPieces() async throws {
        guard let path = ProcessInfo.processInfo.environment["BLAZE_SPEECH"] else { throw XCTSkip("no BLAZE_SPEECH") }
        let sound = try samples(of: URL(fileURLWithPath: path))
        var (from, all, slowest) = (0, "", 0.0)
        let began = Date()
        while from < sound.count {
            // A short one first, so there's something to show soon. Then to the quietest moment before 30 s.
            var to = min(from + Int((from == 0 ? 8 : 30) * AppleSpeech.rate), sound.count)
            if to < sound.count {
                let step = 1600
                let quiet = stride(from: max(from + step, to - 80_000), to: to, by: step).min { a, b in
                    let loud = { (i: Int) in sound[i..<min(i + step, sound.count)].reduce(0) { $0 + abs($1) } }
                    return loud(a) < loud(b)
                }
                to = (quiet ?? to) + step / 2
            }
            let start = Date()
            let words = try await AppleSpeech.words(in: Array(sound[from..<to]), language: "en-US")
            let took = Date().timeIntervalSince(start)
            let length = Double(to - from) / AppleSpeech.rate
            if from == 0 { print(String(format: "FIRST %.1f s of sound in %.2f s", length, took)) }
            slowest = max(slowest, took)
            all += words.map(\.text).joined() + " "
            from = to
        }
        let (took, length) = (Date().timeIntervalSince(began), Double(sound.count) / AppleSpeech.rate)
        print(String(format: "ALL %.0f s in %.2f s: %.0f times, slowest piece %.2f s", length, took, length / took, slowest))
        try all.write(toFile: path + ".pieces.txt", atomically: true, encoding: .utf8)
    }

    private func samples(of file: URL) throws -> [Float] {
        let sound = try AVAudioFile(forReading: file)
        let buffer = try XCTUnwrap(
            AVAudioPCMBuffer(pcmFormat: sound.processingFormat, frameCapacity: AVAudioFrameCount(sound.length)))
        try sound.read(into: buffer)
        return Array(UnsafeBufferPointer(start: buffer.floatChannelData?[0], count: Int(buffer.frameLength)))
    }

    private func spoken(_ text: String, by voice: String = "Samantha") throws -> [Float] {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("blaze-speech-\(UUID()).wav")
        defer { try? FileManager.default.removeItem(at: file) }
        let say = Process()
        say.executableURL = URL(fileURLWithPath: "/usr/bin/say")
        say.arguments = ["-v", voice, "-o", file.path, "--data-format=LEI16@16000", text]
        try say.run()
        say.waitUntilExit()
        return try samples(of: file)
    }

    func testWordsHaveTheirTimes() async throws {
        let sound = try spoken(Self.text)
        let words = try await AppleSpeech.words(in: sound, language: "en")
        // It has its own mind about commas.
        let plain = { (text: String) in text.filter { !$0.isPunctuation } }
        XCTAssertEqual(plain(words.map(\.text).joined()), plain(Self.text))
        XCTAssertEqual(words.first?.text, "Alice")
        XCTAssertEqual(words.dropFirst().first?.text, " was", "with the space before it")
        let length = Double(sound.count) / AppleSpeech.rate
        for (a, b) in zip(words, words.dropFirst()) {
            XCTAssertLessThanOrEqual(a.start, a.end)
            XCTAssertLessThanOrEqual(a.end, b.start + 0.001, "\(a) \(b)")
        }
        XCTAssertGreaterThan(try XCTUnwrap(words.last).start, length / 2)
        XCTAssertLessThanOrEqual(try XCTUnwrap(words.last).end, length + 0.1)
    }

    /// In American English the space comes before a word, in Canadian and British English mostly after it. Everyone
    /// after this relies on it being before.
    func testTheSpaceIsBeforeTheWordInEveryEnglish() async throws {
        let sound = try spoken(Self.text)
        for language in ["en-US", "en-CA", "en-GB", "en-AU"] {
            guard await AppleSpeech.state(of: language) == .ready else { continue }
            let words = try await AppleSpeech.words(in: sound, language: language).map(\.text)
            XCTAssertGreaterThan(words.count, 5, language)
            let wrong = words.dropFirst().filter { !$0.hasPrefix(" ") || $0.hasSuffix(" ") || $0.dropFirst().hasPrefix(" ") }
            XCTAssertEqual(wrong, [], language)
        }
    }

    func testSpaces() {
        let spaced = { (words: [String]) in
            AppleSpeech.spaced(words.map { HeardWord(start: 0, end: 1, text: $0) }).map(\.text)
        }
        XCTAssertEqual(spaced(["There ", "was", " nothing ", " so", " very"]), ["There", " was", " nothing", " so", " very"])
        XCTAssertEqual(spaced(["今日", "は", "晴れ。"]), ["今日", "は", "晴れ。"])
        XCTAssertEqual(spaced([" a", " ", "b", "\n", "c"]), [" a", " b", " c"])
    }

    func testWhichLanguage() async throws {
        let english = try await AppleSpeech.language(of: try spoken(Self.text), guess: "en-US")
        XCTAssertEqual(english?.language, "en-US")
        XCTAssertGreaterThan(try XCTUnwrap(english).sure, 0.8)
        let french = try spoken("Le premier jour, personne n'avait vraiment lu le mode d'emploi.", by: "Thomas")
        try XCTSkipIf(french.count < 16_000, "no French voice on this Mac")
        let heard = try await AppleSpeech.language(of: french, guess: "en-US")
        let result = try XCTUnwrap(heard)
        // Without macOS's French it can't be heard again, but nobody takes it for English.
        let hasFrench = await AppleSpeech.state(of: "fr") == .ready
        if hasFrench {
            XCTAssertTrue(result.language.hasPrefix("fr") && result.sure > 0.8, "\(result)")
        } else {
            XCTAssertLessThan(result.sure, 0.6)
        }
        let nothing = try await AppleSpeech.language(of: [Float](repeating: 0, count: 48_000), guess: "en-US")
        XCTAssertNil(nothing)
    }

    func testNothingToHear() async throws {
        let empty = try await AppleSpeech.words(in: [], language: "en-US")
        XCTAssertEqual(empty, [])
        let silence = try await AppleSpeech.words(in: [Float](repeating: 0, count: 48_000), language: "en-US")
        XCTAssertEqual(silence, [])
    }

    func testLanguages() async throws {
        let all = await AppleSpeech.languages()
        XCTAssertTrue(all.contains("en-US") && all.contains("fr-CA"), "\(all)")
        let german = await AppleSpeech.closest(to: "de")
        XCTAssertEqual(german?.hasPrefix("de-"), true)
        let klingon = await AppleSpeech.state(of: "tlh")
        XCTAssertEqual(klingon, .unsupported)
        do {
            _ = try await AppleSpeech.words(in: [0.1], language: "tlh")
            XCTFail("it can't know that")
        } catch { XCTAssertEqual(error as? SpeechTrouble, .unknownLanguage) }
    }
}
