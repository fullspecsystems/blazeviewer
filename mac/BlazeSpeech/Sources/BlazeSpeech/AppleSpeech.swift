// Apple's speech engine (SpeechAnalyzer, macOS 26 and later) for transcribing what plays (task #305).
//
// It runs on this Mac, and macOS keeps its language models. Nothing here downloads one unless `fetch` is
// called, which is for a person's click. Sound comes in pieces, cut by whoever calls.
import AVFoundation
import NaturalLanguage
import Speech

/// A word, with its place in the piece it was heard in, in seconds.
public struct HeardWord: Equatable, Sendable {
    public var start: Double
    public var end: Double
    /// As it's written, with the space before it in a language that has them, so a line is only these put
    /// together.
    public var text: String
    /// How sure the engine is of it, from 0 to 1.
    public var sure: Double

    public init(start: Double, end: Double, text: String, sure: Double = 1) {
        (self.start, self.end, self.text, self.sure) = (start, end, text, sure)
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
        return Self.spaced(try await heard.value)
    }

    /// The language that's spoken, and how sure that is, from 0 to 1. `nil` for silence.
    ///
    /// The engine has to be told a language. In the right one it's sure of nearly every word (0.93 and more
    /// with clear voices), and in a wrong one of less than half. What it writes then still looks like the language that was
    /// spoken ("El primer dia nos dimos cuenta"), and macOS can tell the language of a text. So it's heard in
    /// `guess` first, and again in what the text looks like. Only languages that macOS has already are tried.
    public static func language(of sound: [Float], guess: String) async throws -> (language: String, sure: Double)? {
        let known = await closest(to: guess) ?? "en-US"
        let first = try await words(in: sound, language: known)
        guard !first.isEmpty else { return nil }
        let sure = first.map(\.sure).reduce(0, +) / Double(first.count)
        if sure >= 0.8 { return (known, sure) }
        let reader = NLLanguageRecognizer()
        reader.processString(first.map(\.text).joined())
        let looks = reader.languageHypotheses(withMaximum: 1).first
        guard let looks, looks.value >= 0.5, let other = await closest(to: looks.key.rawValue), other != known,
            await state(of: other) == .ready
        else { return (known, sure) }
        let second = try await words(in: sound, language: other)
        let surer = second.isEmpty ? 0 : second.map(\.sure).reduce(0, +) / Double(second.count)
        return surer > sure ? (other, surer) : (known, sure)
    }

    /// Let macOS have the model's memory back.
    public static func rest() async { await SpeechModels.endRetention() }

    private static func transcriber(_ locale: Locale) -> SpeechTranscriber {
        SpeechTranscriber(
            locale: locale, transcriptionOptions: [], reportingOptions: [], attributeOptions: [.audioTimeRange, .transcriptionConfidence])
    }

    /// Each run of the text with a time is a word.
    static func words(of text: AttributedString) -> [HeardWord] {
        var words: [HeardWord] = []
        for run in text.runs {
            let part = String(text[run.range].characters)
            if let time = run.audioTimeRange {
                words.append(
                    HeardWord(
                        start: time.start.seconds, end: time.end.seconds, text: part, sure: run.transcriptionConfidence ?? 1))
            } else if words.isEmpty == false {
                words[words.count - 1].text += part  // a mark after it
            }
        }
        return words
    }

    /// Every space goes before a word. Apple puts it there in American English, but mostly after the word in
    /// Canadian and British English (macOS 27.2.1, found by Giz).
    static func spaced(_ words: [HeardWord]) -> [HeardWord] {
        var space = false
        return words.compactMap { word in
            let bare = word.text.trimmingCharacters(in: .whitespacesAndNewlines)
            let before = space || word.text.first?.isWhitespace == true
            space = bare.isEmpty ? before || space : word.text.last?.isWhitespace == true
            guard !bare.isEmpty else { return nil }
            var word = word
            word.text = (before ? " " : "") + bare
            return word
        }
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
