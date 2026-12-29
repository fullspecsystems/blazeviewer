// The places in Browse's sidebar that the Mac knows (task #260): Finder's Favorites and the drives. Read when Browse opens
// and when Blaze comes to the front again, never written down, and nothing in these folders is looked at.
//
// **Finder's Favorites** come from `LSSharedFileList`. That's Apple's documented way, marked as deprecated in 2015 and never
// replaced. It answers on macOS 27 without asking anybody for a permission (tried 2026-12-29). Should it stop one day, the
// folders everybody has take their place.

import AppKit
import CoreServices

struct BrowsePlace: Equatable, Sendable {
    let name: String
    let path: String
    /// An SF Symbol, as in Finder's sidebar.
    let symbol: String
}

@MainActor @Observable
final class BrowsePlaces {
    private(set) var favorites: [BrowsePlace] = []
    private(set) var drives: [BrowsePlace] = []

    @ObservationIgnored private var watches = false
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var fixed = false

    init() {}

    /// For tests: these, and nobody asks the Mac for its own.
    init(favorites: [BrowsePlace], drives: [BrowsePlace]) {
        (self.favorites, self.drives, fixed) = (favorites, drives, true)
    }

    /// Both can wait for a drive that's asleep, so nobody waits for them here.
    func read() {
        guard !fixed else { return }
        watch()
        asked += 1
        let number = asked
        Task.detached(priority: .userInitiated) {
            let favorites = Self.finders() ?? Self.usual()
            await MainActor.run { if self.asked == number, self.favorites != favorites { self.favorites = favorites } }
        }
        Task.detached(priority: .userInitiated) {
            let drives = Self.mounted()
            await MainActor.run { if self.asked == number, self.drives != drives { self.drives = drives } }
        }
    }

    /// Blaze in front again, after somebody was in Finder, and a drive that comes or goes.
    private func watch() {
        guard !watches else { return }
        watches = true
        let again: @Sendable (Notification) -> Void = { [weak self] _ in MainActor.assumeIsolated { self?.read() } }
        NotificationCenter.default.addObserver(
            forName: NSApplication.didBecomeActiveNotification, object: nil, queue: .main, using: again)
        for name in [
            NSWorkspace.didMountNotification, NSWorkspace.didUnmountNotification, NSWorkspace.didRenameVolumeNotification,
        ] {
            NSWorkspace.shared.notificationCenter.addObserver(forName: name, object: nil, queue: .main, using: again)
        }
    }

    // MARK: - Finder's

    /// `nil` when macOS doesn't say. A place on a drive that isn't there is left out: nothing is mounted for this list.
    nonisolated private static func finders() -> [BrowsePlace]? {
        guard let list = LSSharedFileListCreate(nil, kLSSharedFileListFavoriteItems.takeUnretainedValue(), nil)?.takeRetainedValue(),
            let items = LSSharedFileListCopySnapshot(list, nil)?.takeRetainedValue() as? [LSSharedFileListItem]
        else { return nil }
        let quietly = LSSharedFileListResolutionFlags(kLSSharedFileListNoUserInteraction | kLSSharedFileListDoNotMountVolumes)
        let places = items.compactMap { item -> BrowsePlace? in
            guard let url = LSSharedFileListItemCopyResolvedURL(item, quietly, nil)?.takeRetainedValue() as URL?, shows(url)
            else { return nil }
            let name = LSSharedFileListItemCopyDisplayName(item).takeRetainedValue() as String
            return BrowsePlace(name: name.isEmpty ? url.lastPathComponent : name, path: url.path, symbol: symbol(url))
        }
        return places.isEmpty ? nil : places
    }

    /// Folders only, going by the address, since asking the drive could take long. No photos live among the apps, and a
    /// saved search isn't a folder.
    nonisolated static func shows(_ url: URL) -> Bool {
        url.isFileURL && url.hasDirectoryPath && url.pathExtension.isEmpty
            && !["/Applications", "/System/Applications"].contains(url.path)
    }

    nonisolated private static let known: [(FileManager.SearchPathDirectory, String)] = [
        (.desktopDirectory, "menubar.dock.rectangle"), (.documentDirectory, "doc"), (.downloadsDirectory, "arrow.down.circle"),
        (.picturesDirectory, "photo"), (.moviesDirectory, "film"), (.musicDirectory, "music.note"),
    ]

    /// What everybody has, if Finder's list can't be had.
    nonisolated static func usual() -> [BrowsePlace] {
        known.compactMap { which, symbol in
            let url = FileManager.default.urls(for: which, in: .userDomainMask).first
            return url.map { BrowsePlace(name: $0.lastPathComponent, path: $0.path, symbol: symbol) }
        }
    }

    nonisolated static func symbol(_ url: URL) -> String {
        for (which, symbol) in known where FileManager.default.urls(for: which, in: .userDomainMask).first?.path == url.path {
            return symbol
        }
        if url.path == NSHomeDirectory() { return "house" }
        return url.path.contains("/Library/Mobile Documents") ? "icloud" : "folder"
    }

    // MARK: - Drives

    nonisolated private static func mounted() -> [BrowsePlace] {
        let keys: [URLResourceKey] = [.volumeLocalizedNameKey, .volumeIsLocalKey, .volumeIsInternalKey]
        let urls = FileManager.default.mountedVolumeURLs(includingResourceValuesForKeys: keys, options: .skipHiddenVolumes) ?? []
        return urls.map { url in
            let v = try? url.resourceValues(forKeys: Set(keys))
            let away = v?.volumeIsLocal == false
            // An internal drive says so. A disk image and a card reader don't.
            let symbol = away ? "externaldrive.connected.to.line.below" : v?.volumeIsInternal == true ? "internaldrive" : "externaldrive"
            return BrowsePlace(name: v?.volumeLocalizedName ?? url.lastPathComponent, path: url.path, symbol: symbol)
        }
    }
}
