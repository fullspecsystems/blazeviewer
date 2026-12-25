import Foundation

/// Why Apple's on-device model isn't ready on a Mac that can run it.
///
/// The system only says "not ready". That can be a download, but also a setting that keeps the download
/// from ever starting: Apple Intelligence wants Siri and the Mac in the same language (seen by the
/// owner on 2026-12-24, English of Canada and of the United States). Blaze said "still downloading".
struct OnDeviceReadiness {
    /// As in "en-CA". `nil`: not known, and then nothing is said about it.
    var siriLanguage: String?
    var macLanguage: String?
    /// Whether Apple's model knows the Mac's language.
    var languageIsSupported = true

    /// US English.
    var message: String {
        if !languageIsSupported, let mac = macLanguage {
            return "Apple's on-device model doesn't support your Mac's language, \(Self.name(mac)), yet."
        }
        let can = "This Mac can run Apple's on-device model, but "
        if let siri = siriLanguage, let mac = macLanguage, Self.differ(siri, mac) {
            return can + "it isn't ready. Siri is set to \(Self.name(siri)) and your Mac to "
                + "\(Self.name(mac)), and Apple Intelligence needs them to match. Change Siri's "
                + "language in System Settings ▸ Siri."
        }
        return can + "it isn't ready yet. macOS may still be downloading it. "
            + "System Settings ▸ Siri shows if something's missing."
    }

    /// The same language spoken elsewhere counts as another one, but only when both say where.
    static func differ(_ a: String, _ b: String) -> Bool {
        let (a, b) = (Locale.Language(identifier: a), Locale.Language(identifier: b))
        guard a.languageCode == b.languageCode else { return true }
        guard let here = a.region, let there = b.region else { return false }
        return here != there
    }

    static func name(_ language: String) -> String {
        Locale(identifier: "en_US").localizedString(forIdentifier: language) ?? language
    }

    /// As it is now. Siri's language isn't in any public interface, so this may find nothing one day.
    static func now() -> OnDeviceReadiness {
        let siri = "com.apple.assistant.backedup" as CFString
        CFPreferencesAppSynchronize(siri)
        let session = CFPreferencesCopyAppValue("Session Language" as CFString, siri) as? String
        // Not the app's own list: someone can give Blaze a language of its own.
        let all = CFPreferencesCopyValue(
            "AppleLanguages" as CFString, kCFPreferencesAnyApplication, kCFPreferencesCurrentUser,
            kCFPreferencesAnyHost) as? [String]
        return OnDeviceReadiness(siriLanguage: session, macLanguage: all?.first)
    }
}
