// Apple's speech engine for the core's transcription (task #305): the Swift half of `apple_speech.rs`, which calls
// this **by class name through the Objective-C runtime**, on the job's own thread. ⚠ Keep the names in step.
import BlazeSpeech
import Foundation

@objc(BlazeSpeechShim)
final class SpeechShim: NSObject {
    @objc static func isAvailable() -> Bool {
        guard #available(macOS 26, *) else { return false }
        return AppleSpeech.isAvailable
    }

    /// One tag a line.
    @objc static func languages() -> String {
        guard #available(macOS 26, *) else { return "" }
        return wait { await AppleSpeech.languages() }.joined(separator: "\n")
    }

    /// The language that's spoken, a tab, and how sure that is. Nothing for silence. The Mac's own language is
    /// what it's heard in first.
    @objc static func languageOf(_ sound: Data) -> String {
        guard #available(macOS 26, *) else { return "" }
        let samples = samples(of: sound)
        let mine = Locale.preferredLanguages.first ?? "en-US"
        let said = wait { try? await AppleSpeech.language(of: samples, guess: mine) }
        return said.map { "\($0.language)\t\($0.sure)" } ?? ""
    }

    /// A line for each word: when it begins and ends, in seconds, and the word with the space before it.
    @objc static func words(in sound: Data, language: String) throws -> String {
        guard #available(macOS 26, *) else { throw trouble(1, "This needs macOS 26 or later.") }
        let samples = samples(of: sound)
        let said = wait { () -> Result<[HeardWord], Error> in
            do { return .success(try await AppleSpeech.words(in: samples, language: language)) } catch { return .failure(error) }
        }
        do {
            let words = try said.get()
            return words.map { "\($0.start)\t\($0.end)\t\($0.text.replacingOccurrences(of: "\n", with: " "))" }
                .joined(separator: "\n")
        } catch let error as SpeechTrouble {
            let name = Locale.current.localizedString(forIdentifier: language) ?? language
            throw trouble(
                1,
                error == .notHere
                    ? "macOS hasn't downloaded \(name) for speech yet." : "Apple's speech engine doesn't know \(name).")
        } catch { throw trouble(2, error.localizedDescription) }
    }

    private static func trouble(_ code: Int, _ why: String) -> NSError {
        NSError(domain: "BlazeSpeech", code: code, userInfo: [NSLocalizedDescriptionKey: why])
    }

    private static func samples(of sound: Data) -> [Float] {
        sound.withUnsafeBytes { Array($0.bindMemory(to: Float.self)) }
    }

    private final class Box<T>: @unchecked Sendable { var value: T? }

    /// The caller's thread has nothing else to do.
    private static func wait<T: Sendable>(_ work: @escaping @Sendable () async -> T) -> T {
        let (box, done) = (Box<T>(), DispatchSemaphore(value: 0))
        Task.detached(priority: .utility) {
            box.value = await work()
            done.signal()
        }
        done.wait()
        return box.value!
    }
}
