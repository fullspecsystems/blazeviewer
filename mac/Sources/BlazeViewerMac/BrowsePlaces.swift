// The places in Browse's sidebar that the Mac knows (task #260): Finder's Favorites and the drives. Read when Browse opens
// and, while it's open, when Blaze comes to the front again. Never written down, and nothing in these folders is looked at.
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
    /// A pinned folder on a network drive that isn't connected.
    var away = false
}

@MainActor @Observable
final class BrowsePlaces {
    private(set) var favorites: [BrowsePlace] = []
    private(set) var drives: [BrowsePlace] = []

    @ObservationIgnored private var watches = false
    @ObservationIgnored private var fixed = false
    /// Whether Browse is open. Closed, nobody is asked anything.
    @ObservationIgnored private var open = false
    /// How many of the two reads are on their way, and whether somebody has asked again meanwhile.
    @ObservationIgnored private var flying = 0
    @ObservationIgnored private var again = false

    /// What reads them. A test gives its own, so that nobody asks the Mac and the reads can be counted.
    @ObservationIgnored private let readFavorites: @Sendable () -> [BrowsePlace]
    @ObservationIgnored private let readDrives: @Sendable () -> [BrowsePlace]
    /// The network drives that are connected, and where each comes from, in turns. For the folders on them that are pinned (task #432).
    @ObservationIgnored private let readShares: @Sendable () -> [String]
    @ObservationIgnored var sharesAre: ([String]) -> Void = { _ in }

    init() {
        readFavorites = { Self.finders() ?? Self.usual() }
        readDrives = { Self.mounted() }
        readShares = { Self.shares() }
    }

    /// For tests: these, and nobody asks the Mac for its own.
    init(favorites: [BrowsePlace], drives: [BrowsePlace]) {
        (readFavorites, readDrives, readShares) = ({ [] }, { [] }, { [] })
        (self.favorites, self.drives, fixed) = (favorites, drives, true)
    }

    /// For tests of the reading itself: with these in place of the Mac's own.
    init(
        reading favorites: @escaping @Sendable () -> [BrowsePlace], _ drives: @escaping @Sendable () -> [BrowsePlace],
        shares: @escaping @Sendable () -> [String] = { [] }
    ) {
        (readFavorites, readDrives, readShares) = (favorites, drives, shares)
    }

    /// Browse has opened. Both reads can wait for a drive that's asleep, so nobody waits for them here.
    func read() {
        guard !fixed else { return }
        open = true
        watch()
        // One read at a time. Behind one that a sleeping drive holds up, more of them would only wait, and each would
        // ask the drive again. Whoever asks meanwhile gets one more when it's back.
        guard flying == 0 else { return again = true }
        (flying, again) = (2, false)
        let (readFavorites, readDrives, readShares) = (readFavorites, readDrives, readShares)
        Task.detached(priority: .userInitiated) {
            let favorites = readFavorites()
            await MainActor.run {
                if self.favorites != favorites { self.favorites = favorites }
                self.landed()
            }
        }
        Task.detached(priority: .userInitiated) {
            let (drives, shares) = (readDrives(), readShares())
            await MainActor.run {
                if self.drives != drives { self.drives = drives }
                self.sharesAre(shares)
                self.landed()
            }
        }
    }

    private func landed() {
        flying -= 1
        if flying == 0, again, open { read() }
    }

    /// Browse is closed. From now on Blaze coming to the front and a drive that comes or goes are heard and let go:
    /// closed, Browse costs nothing and asks no drive.
    func rest() { open = false }

    /// Blaze in front again, after somebody was in Finder, and a drive that comes or goes.
    private func watch() {
        guard !watches else { return }
        watches = true
        let again: @Sendable (Notification) -> Void = { [weak self] _ in
            MainActor.assumeIsolated { if self?.open == true { self?.read() } }
        }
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

    /// Where those are for this user. Asked once: every pin is compared with all of them.
    nonisolated private static let knownPaths: [(path: String, symbol: String)] = known.compactMap { which, symbol in
        FileManager.default.urls(for: which, in: .userDomainMask).first.map { ($0.path, symbol) }
    }

    nonisolated static func symbol(_ url: URL) -> String {
        if let known = knownPaths.first(where: { $0.path == url.path }) { return known.symbol }
        if url.path == NSHomeDirectory() { return "house" }
        return url.path.contains("/Library/Mobile Documents") ? "icloud" : "folder"
    }

    // MARK: - Drives

    /// From the system's own list, as it was when it last looked. So no server is asked, and one that's asleep holds nobody up.
    nonisolated static func shares() -> [String] {
        var list: UnsafeMutablePointer<statfs>?
        let count = Int(getmntinfo_r_np(&list, MNT_NOWAIT))
        defer { free(list) }
        guard let list, count > 0 else { return [] }
        func text<T>(_ field: T) -> String {
            withUnsafeBytes(of: field) { String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self) }
        }
        return UnsafeBufferPointer(start: list, count: count).filter { text($0.f_fstypename) == "smbfs" }
            .flatMap { [text($0.f_mntonname), text($0.f_mntfromname)] }
    }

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
