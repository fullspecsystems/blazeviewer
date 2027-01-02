import CoreGraphics
import Foundation
import FoundationModels
import ImageIO

/// Apple's on-device Foundation Model for AI descriptions and Ask (task #44.5) — the Swift
/// half of `blaze-mac-ffi`'s `on_device::AppleOnDevice`, the core's `HostDescriber`.
///
/// Foundation Models is Swift-only, so this `@objc` shim is what the Rust describe worker
/// calls, **by class name through the Objective-C runtime** (the way the core's OCR calls
/// Vision). ⚠ Keep the class name and the selectors in step with
/// `crates/blaze-mac-ffi/src/on_device.rs`: `unavailableReason`, `modelComing`,
/// `describeJPEG:prompt:maxTokens:error:` and `summarize:instructions:maxTokens:error:`.
///
/// The core hands over the same prepared image the LM Studio path gets (the frame on screen,
/// rotated, HDR tone-mapped, ≤1024 px, JPEG), so stills, video and animation frames and
/// photos inside archives all work alike.
///
/// Privacy (ADR-018): `SystemLanguageModel.default` runs **on this Mac**. Apple's Private
/// Cloud Compute model is deliberately not used here — if it is ever offered, it must be its
/// own opt-in backend behind a warning, never a fallback.
@objc(BlazeOnDeviceDescriber)
final class OnDeviceDescriber: NSObject {
    /// `nil` when the on-device model can describe images right now; otherwise why not, as
    /// one user-facing sentence. Cheap — the core asks each time a describe starts, so turning
    /// Apple Intelligence on (or a model download finishing) takes effect without a relaunch.
    @objc static func unavailableReason() -> String? {
        guard #available(macOS 27, *) else {
            return "Apple's on-device model needs macOS 27 or later."
        }
        let model = SystemLanguageModel.default
        switch model.availability {
        case .available:
            return model.capabilities.contains(.vision)
                ? nil : "Apple's on-device model on this Mac can't read images."
        case .unavailable(.deviceNotEligible):
            return "This Mac can't run Apple Intelligence."
        case .unavailable(.appleIntelligenceNotEnabled):
            return "Turn on Apple Intelligence in \(OnDeviceReadiness.page) to use Apple's on-device "
                + "model."
        case .unavailable(.modelNotReady):
            return readiness(model).message
        case .unavailable:
            return "Apple's on-device model isn't available right now."
        }
    }

    @available(macOS 27, *)
    private static func readiness(_ model: SystemLanguageModel) -> OnDeviceReadiness {
        var why = OnDeviceReadiness.now()
        if let language = why.macLanguage {
            why.languageIsSupported = model.supportsLocale(Locale(identifier: language))
        }
        return why
    }

    /// `OnDeviceReadiness.Coming` for a model that isn't available: 0 = no, 1 = once a setting is
    /// changed, 2 = by itself.
    @objc static func modelComing() -> Int {
        guard #available(macOS 27, *) else { return 0 }
        let model = SystemLanguageModel.default
        switch model.availability {
        case .unavailable(.appleIntelligenceNotEnabled):
            return OnDeviceReadiness.Coming.afterASetting.rawValue
        case .unavailable(.modelNotReady): return readiness(model).coming.rawValue
        default: return OnDeviceReadiness.Coming.no.rawValue
        }
    }

    /// Describe a JPEG per `prompt`, answering in at most `maxTokens`. Called on a Rust
    /// describe worker thread — never the main thread — and blocks it until the model answers
    /// (typically 2–3 s). A superseded describe just finishes and is dropped by the core.
    @objc static func describeJPEG(_ jpeg: Data, prompt: String, maxTokens: Int) throws -> String {
        guard #available(macOS 27, *) else {
            throw failure(unavailableReason() ?? "Apple's on-device model needs macOS 27 or later.")
        }
        guard let source = CGImageSourceCreateWithData(jpeg as CFData, nil),
            let image = CGImageSourceCreateImageAtIndex(source, 0, nil)
        else {
            throw failure("Couldn't prepare the image for Apple's on-device model.")
        }
        return try wait("this image") {
            // A fresh session per request: each describe stands alone (no chat history to
            // carry between photos), and sessions don't serialize against each other.
            let session = LanguageModelSession(model: SystemLanguageModel.default)
            let options = GenerationOptions(maximumResponseTokens: maxTokens)
            return try await session.respond(options: options) {
                prompt
                Attachment(image)
            }.content
        }
    }

    /// Sum up the words of a text file (task #450), as `describeJPEG` does with a picture. They come from a stranger's file, so they're never part of the
    /// instructions, which the model follows more than what somebody says to it.
    @objc static func summarize(_ text: String, instructions: String, maxTokens: Int) throws -> String {
        guard #available(macOS 27, *) else {
            throw failure(unavailableReason() ?? "Apple's on-device model needs macOS 27 or later.")
        }
        return try wait("this text") {
            let session = LanguageModelSession(model: SystemLanguageModel.default, instructions: instructions)
            return try await session.respond(to: text, options: GenerationOptions(maximumResponseTokens: maxTokens)).content
        }
    }

    /// Ask, and hold this thread until there's an answer. `what` it's about, for a message.
    @available(macOS 27, *)
    private static func wait(_ what: String, _ ask: @escaping @Sendable () async throws -> String) throws -> String {
        let box = ResultBox()
        let done = DispatchSemaphore(value: 0)
        Task.detached(priority: .userInitiated) {
            do {
                let text = try await ask().trimmingCharacters(in: .whitespacesAndNewlines)
                box.result = text.isEmpty ? .failure(failure("Apple's on-device model returned an empty answer.")) : .success(text)
            } catch {
                box.result = .failure(failure(message(for: error, what)))
            }
            done.signal()
        }
        done.wait()
        return try box.result.get()
    }

    /// One user-facing sentence for a model error — the panel shows it verbatim.
    @available(macOS 27, *)
    private static func message(for error: Error, _ what: String) -> String {
        if let error = error as? LanguageModelError {
            switch error {
            case .guardrailViolation, .refusal:
                return "Apple's on-device model declined to describe \(what)."
            case .contextSizeExceeded:
                return what == "this text"
                    ? "This text is too long for Apple's on-device model."
                    : "The prompt is too long for Apple's on-device model. Shorten the custom prompt in Settings ▸ AI."
            case .rateLimited:
                return "Apple's on-device model is busy. Try again in a moment."
            case .unsupportedLanguageOrLocale:
                return "Apple's on-device model doesn't support this language yet."
            case .timeout:
                return "Apple's on-device model took too long to answer."
            default:
                break
            }
        }
        return "Apple's on-device model couldn't describe \(what) (\(error.localizedDescription))."
    }

    private static func failure(_ message: String) -> NSError {
        NSError(
            domain: "ca.fullspec.BlazeViewer.OnDeviceDescriber", code: 1,
            userInfo: [NSLocalizedDescriptionKey: message])
    }
}

/// Carries the async answer back to the blocked worker thread. The semaphore orders the
/// write before the read, so the unchecked `Sendable` is sound.
private final class ResultBox: @unchecked Sendable {
    var result: Result<String, Error> = .failure(
        NSError(domain: "ca.fullspec.BlazeViewer.OnDeviceDescriber", code: 0))
}
