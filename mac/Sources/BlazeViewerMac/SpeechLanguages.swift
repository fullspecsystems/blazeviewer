// The languages that macOS's speech engine knows (task #305): which ones this Mac has, and getting another one,
// which only ever happens on a click.

import BlazeSpeech
import Foundation
import Observation

@Observable @MainActor
final class SpeechLanguages {
    struct Language: Identifiable, Equatable {
        let tag: String
        let name: String
        var isHere: Bool
        var id: String { tag }
    }

    struct Download: Equatable {
        let name: String
        var done: Double
    }

    private(set) var list: [Language] = []
    private(set) var download: Download?
    /// Why the last download didn't work.
    private(set) var trouble: String?

    func load() async {
        guard #available(macOS 26, *), AppleSpeech.isAvailable else { return }
        var list: [Language] = []
        for tag in await AppleSpeech.languages() {
            let state = await AppleSpeech.state(of: tag)
            guard state != .unsupported else { continue }
            list.append(Language(tag: tag, name: Self.name(of: tag), isHere: state == .ready))
        }
        self.list = Self.sorted(list)
    }

    /// Whether it's here now.
    func fetch(_ language: Language) async -> Bool {
        guard #available(macOS 26, *), download == nil else { return false }
        download = Download(name: language.name, done: 0)
        trouble = nil
        do {
            try await AppleSpeech.fetch(language.tag) { done in
                Task { @MainActor [weak self] in self?.download?.done = done }
            }
        } catch {
            trouble = "\(language.name) couldn't be downloaded"
        }
        download = nil
        await load()
        return trouble == nil
    }

    /// The one for a tag from a file, such as "fr".
    func language(for tag: String) -> Language? {
        if let same = list.first(where: { $0.tag == tag }) { return same }
        let code = Self.code(of: tag)
        let alike = list.filter { Self.code(of: $0.tag) == code }
        return alike.first(where: \.isHere) ?? alike.first { $0.tag.uppercased().hasSuffix("-" + code.uppercased()) } ?? alike.first
    }

    nonisolated static func sorted(_ list: [Language]) -> [Language] {
        list.sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
    }

    /// In English, as the rest of the app.
    nonisolated static func name(of tag: String) -> String {
        Locale(identifier: "en_US").localizedString(forIdentifier: tag) ?? tag
    }

    nonisolated static func code(of tag: String) -> String {
        Locale.Language(identifier: tag).languageCode?.identifier(.alpha2) ?? tag
    }
}
