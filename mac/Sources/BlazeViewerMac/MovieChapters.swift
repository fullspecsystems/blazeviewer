import AVFoundation

/// Use the player's existing asset, including for an in-memory archive movie.
struct MovieChapter: Equatable, Sendable {
    let seconds: Double
    let title: String

    func label(index: Int) -> String {
        title.isEmpty ? "Chapter \(index + 1)" : title
    }
}

enum MovieChapters {
    /// Only merge ticks visually. The menu and hover lookup keep every mark.
    static func ticks(_ marks: [MovieChapter], duration: Double, width: CGFloat) -> [CGFloat] {
        guard duration > 0, width > 0 else { return [] }
        var positions: [CGFloat] = []
        for mark in marks {
            let x = width * (mark.seconds / duration)
            if x - (positions.last ?? 0) >= 4, x <= width - 4 { positions.append(x) }
        }
        return positions
    }

    static func previewX(pointer: CGFloat, width: CGFloat, track: CGFloat) -> CGFloat {
        max(0, min(pointer - width / 2, track - width))
    }

    static func load(_ asset: AVAsset) async -> [MovieChapter] {
        var groups = (try? await asset.loadChapterMetadataGroups(
            bestMatchingPreferredLanguages: Locale.preferredLanguages)) ?? []
        // FFmpeg and many cameras author MP4 chapter tracks in the "und" locale.
        if groups.isEmpty, !Task.isCancelled,
           let locale = try? await asset.load(.availableChapterLocales).first {
            groups = (try? await asset.loadChapterMetadataGroups(
                withTitleLocale: locale, containingItemsWithCommonKeys: [.commonKeyTitle])) ?? []
        }
        var result: [MovieChapter] = []
        for group in groups.prefix(1024) {
            if Task.isCancelled { return [] }
            let seconds = group.timeRange.start.seconds
            guard seconds.isFinite, seconds >= 0 else { continue }
            let item = group.items.first { $0.commonKey == .commonKeyTitle }
            let title = (try? await item?.load(.stringValue)) ?? ""
            result.append(MovieChapter(seconds: seconds, title: String(title.prefix(160))))
        }
        return result
    }
}
