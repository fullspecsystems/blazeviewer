// Apple's speech engine (SpeechAnalyzer, macOS 26 and later) for transcribing what plays (task #305).
//
// It runs on this Mac, and macOS keeps its language models. Nothing here downloads one unless `fetch` is
// called, which is for a person's click. Sound comes in pieces, cut by whoever calls.
import AVFoundation
import Speech

/// A word, with its place in the piece it was heard in, in seconds.
public struct HeardWord: Equatable, Sendable {
    public var start: Double
    public var end: Double
    /// As it's written, with the space before it in a language that has them, so a line is only these put
    /// together.
    public var text: String

    public init(start: Double, end: Double, text: String) {
        (self.start, self.end, self.text) = (start, end, text)
    }
}

/// What macOS has for a language.
public enum SpeechLanguage: Int, Sendable {
    /// This Mac, or its macOS, can't do it.
    case unsupported = 0
    /// macOS would have to download it.
    case missing = 1
    case coming = 2
    case ready = 3
}

@available(macOS 26, *)
public enum AppleSpeech {
    /// What it takes: one channel, 16,000 samples a second.
    public static let rate = 16_000.0

    /// Whether this Mac can do it at all.
    public static var isAvailable: Bool { SpeechTranscriber.isAvailable }

    /// As BCP 47 tags: `en-US`, `zh-TW`.
    public static func languages() async -> [String] {
        let all = await SpeechTranscriber.supportedLocales
        return Set(all.map { $0.identifier(.bcp47) }).sorted()
    }

    /// Its own name for a language, such as `en-US` for `en`. `nil` if it doesn't know it.
    public static func closest(to language: String) async -> String? {
        await SpeechTranscriber.supportedLocale(equivalentTo: Locale(identifier: language))?.identifier(.bcp47)
    }

    public static func state(of language: String) async -> SpeechLanguage {
        guard isAvailable, let locale = await SpeechTranscriber.supportedLocale(equivalentTo: Locale(identifier: language))
        else { return .unsupported }
        // A language that another app or macOS itself has fetched is there for all of them, though this app's
        // status only says that it could be.
        if await SpeechTranscriber.installedLocales.contains(where: { $0.identifier(.bcp47) == locale.identifier(.bcp47) }) {
            return .ready
        }
        return switch await AssetInventory.status(forModules: [transcriber(locale)]) {
        case .installed: .ready
        case .downloading: .coming
        case .supported: .missing
        default: .unsupported
        }
    }

    /// Have macOS download a language. `progress` goes from 0 to 1.
    public static func fetch(_ language: String, progress: @escaping @Sendable (Double) -> Void) async throws {
        guard let locale = await SpeechTranscriber.supportedLocale(equivalentTo: Locale(identifier: language)) else {
            throw SpeechTrouble.unknownLanguage
        }
        guard let request = try await AssetInventory.assetInstallationRequest(supporting: [transcriber(locale)])
        else { return progress(1) }
        let watch = request.progress.observe(\.fractionCompleted) { now, _ in progress(now.fractionCompleted) }
        defer { watch.invalidate() }
        try await request.downloadAndInstall()
        progress(1)
    }

    /// The words in a piece of sound. Doesn't fetch anything: a language that isn't there throws.
    public static func words(in sound: [Float], language: String) async throws -> [HeardWord] {
        guard let locale = await SpeechTranscriber.supportedLocale(equivalentTo: Locale(identifier: language)) else {
            throw SpeechTrouble.unknownLanguage
        }
        guard await state(of: language) == .ready else { throw SpeechTrouble.notHere }
        guard let buffer = buffer(of: sound) else { return [] }
        let transcriber = transcriber(locale)
        // Below what plays. The model stays for a moment, for the piece that comes next.
        let options = SpeechAnalyzer.Options(priority: .utility, modelRetention: .lingering)
        let analyzer = SpeechAnalyzer(modules: [transcriber], options: options)
        let heard = Task {
            var words: [HeardWord] = []
            for try await result in transcriber.results where result.isFinal {
                words += Self.words(of: result.text)
            }
            return words
        }
        do {
            let (input, feed) = AsyncStream.makeStream(of: AnalyzerInput.self)
            feed.yield(AnalyzerInput(buffer: buffer))
            feed.finish()
            _ = try await analyzer.analyzeSequence(input)
            try await analyzer.finalizeAndFinishThroughEndOfInput()
        } catch {
            heard.cancel()
            await analyzer.cancelAndFinishNow()
            throw error
        }
        return try await heard.value
    }

    /// Let macOS have the model's memory back.
    public static func rest() async { await SpeechModels.endRetention() }

    private static func transcriber(_ locale: Locale) -> SpeechTranscriber {
        SpeechTranscriber(
            locale: locale, transcriptionOptions: [], reportingOptions: [], attributeOptions: [.audioTimeRange])
    }

    /// Each run of the text with a time is a word.
    static func words(of text: AttributedString) -> [HeardWord] {
        var words: [HeardWord] = []
        for run in text.runs {
            let part = String(text[run.range].characters)
            if let time = run.audioTimeRange {
                words.append(HeardWord(start: time.start.seconds, end: time.end.seconds, text: part))
            } else if words.isEmpty == false {
                words[words.count - 1].text += part  // a mark after it
            }
        }
        return words
    }

    private static func buffer(of sound: [Float]) -> AVAudioPCMBuffer? {
        guard !sound.isEmpty,
            let format = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: rate, channels: 1, interleaved: true),
            let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(sound.count)),
            let out = buffer.int16ChannelData?[0]
        else { return nil }
        buffer.frameLength = AVAudioFrameCount(sound.count)
        for (i, sample) in sound.enumerated() { out[i] = Int16(max(-1, min(1, sample)) * 32_767) }
        return buffer
    }
}

public enum SpeechTrouble: Error, Equatable {
    case unknownLanguage
    /// macOS hasn't downloaded it.
    case notHere
}
