// Markdown as a page (task #173). The core reads the file into blocks, and a text view of the system's sets them, which brings selecting, right-to-left
// writing and VoiceOver. Nothing is fetched: a picture on a server is its name, and a link leads somewhere only when somebody clicks it.

import AppKit
import BlazeMacFfi
import SwiftUI

/// `text_file::markdown::Page`, as JSON.
struct MarkdownBlocks: Decodable {
    struct Run: Decodable {
        var text: String
        var bold, italic, struck, code: Bool?
        var link, picture: String?
        var colours: [UInt32]?
    }

    struct Block: Decodable {
        var kind: String
        var level, indent, quotes: Int
        var marker, anchor: String
        var words: [Run]
        var rows: [[[Run]]]
        var sides: [Int]
        /// Only at the end of a book's page.
        var ways: BookWays.What?
        /// In the middle of its column.
        var centered: Bool?
    }

    var blocks: [Block]
}

struct MarkdownPage: NSViewRepresentable {
    let model: CoreModel
    /// Another page has another number.
    let number: UInt64

    func makeNSView(context: Context) -> MarkdownView { model.markdown }
    func updateNSView(_ view: MarkdownView, context: Context) {
        view.top = model.textTop
        view.follow()
    }
}

@MainActor final class MarkdownView: NSView, NSTextViewDelegate {
    private let source: TextFileCore
    private let scroll = NSScrollView()
    let text: MarkdownText
    /// Room for the toolbar.
    var top: CGFloat = 0 { didSet { if top != oldValue { needsLayout = true } } }

    private var number: UInt64 = 0
    private(set) var look: MarkdownLook?
    private var blocks: [MarkdownBlocks.Block] = []
    private var anchors: [String: Int] = [:]
    private var starts: [Int] = []
    /// Where somebody was in each file, as a letter of its page. For as long as Blaze runs.
    private var places: [String: Int] = [:]
    private var key = ""
    /// The letter on top. Somebody has scrolled there, and it stays there when the window gets another size or a picture comes in above it.
    private var onTop = 0
    private var settles = false
    private var found: [NSRange] = []
    private var at: Int?
    private(set) var looksFor = ""
    private(set) var pictures: [MarkdownPicture] = []
    private var folder = ""
    private var loading: Task<Void, Never>?
    /// Another number for each page, and each time that somebody leaves it.
    private var round = 0
    /// The arrows at the end of a book's page, and the letter whose room they have.
    private(set) var ways: BookWays?
    private(set) var glide: CADisplayLink?
    private var glideRest: CGFloat = 0
    private var waysAt: Int?
    /// The page isn't on the screen.
    private var away = false
    private var setting: Task<Void, Never>?

    init(source: TextFileCore) {
        self.source = source
        text = MarkdownText(usingTextLayoutManager: false)
        super.init(frame: .zero)
        wantsLayer = true
        source.markdown = self
        text.source = source
        text.isEditable = false
        text.isRichText = true
        text.drawsBackground = false
        text.isVerticallyResizable = true
        text.isHorizontallyResizable = false
        text.autoresizingMask = [.width]
        text.textContainer?.widthTracksTextView = true
        text.layoutManager?.allowsNonContiguousLayout = true
        text.delegate = self
        // None of these may say a word of the file to anybody.
        text.isAutomaticDataDetectionEnabled = false
        text.isAutomaticLinkDetectionEnabled = false
        text.isGrammarCheckingEnabled = false
        text.isContinuousSpellCheckingEnabled = false
        scroll.documentView = text
        scroll.hasVerticalScroller = true
        scroll.automaticallyAdjustsContentInsets = false
        scroll.borderType = .noBorder
        addSubview(scroll)
        scroll.contentView.postsBoundsChangedNotifications = true
        NotificationCenter.default.addObserver(self, selector: #selector(scrolled), name: NSView.boundsDidChangeNotification, object: scroll.contentView)
    }

    @objc private func scrolled() {
        if !settles { onTop = scroll.contentView.bounds.minY <= 0 ? 0 : topLetter }
        loadNext()
    }

    /// Do something that moves the letters, and leave the one on top where it is.
    private func keepingPlace(_ act: () -> Void) {
        let was = settles
        settles = true
        act()
        show(letter: onTop, atTop: true)
        settles = was
    }

    @available(*, unavailable) required init?(coder: NSCoder) { fatalError() }

    override var isFlipped: Bool { true }

    override func layout() {
        super.layout()
        let (frame, side) = place()
        guard frame != scroll.frame || side != text.textContainerInset.width else { return }
        keepingPlace {
            scroll.frame = frame
            text.textContainerInset = NSSize(width: side, height: 20)
            fitPictures()
        }
        placeWays()
        setTheRest()
    }

    /// Below the part that's laid out the page's height is only a guess, and it's too small: two fingers would bounce off an end that isn't the real one (the owner,
    /// 2027-01-01). So all of it is laid out, from its first draw on and a few milliseconds at a time. This goes on while somebody scrolls.
    private func setTheRest() {
        guard setting == nil else { return }
        setting = Task { [weak self] in
            repeat { try? await Task.sleep(for: .milliseconds(4)) } while self?.setMore() == true
            self?.setting = nil
        }
    }

    /// Whether there's more to do.
    private func setMore() -> Bool {
        guard !away, let manager = text.layoutManager, let count = text.textStorage?.length else { return false }
        let first = manager.firstUnlaidCharacterIndex()
        let until = CACurrentMediaTime() + 0.004
        var next = first
        while next < count, CACurrentMediaTime() < until {
            manager.ensureLayout(forCharacterRange: NSRange(location: next, length: min(2000, count - next)))
            let now = manager.firstUnlaidCharacterIndex()
            guard now > next else { return false }
            next = now
        }
        // What's above the screen has another height now.
        if first < min(next, onTop) { keepingPlace {} }
        if next >= count { placeWays() }
        return next < count
    }

    private func place() -> (CGRect, CGFloat) {
        // Below the toolbar, as the plain text is. Words that run under it would be in the way of its buttons and the file's name.
        let frame = CGRect(x: 0, y: top, width: bounds.width, height: max(bounds.height - top, 0))
        // A column in the middle, as wide as somebody reads well.
        let wide = look.map { $0.size * 48 } ?? 720
        return (frame, max((bounds.width - wide) / 2, 28))
    }

    /// Something has changed: the page, the size of its letters, the colours, or a key was pressed.
    func follow() {
        let core = source.core
        let now = core.text_page_number()
        guard now != 0 else { return leave() }
        let look = MarkdownLook(core.text_take(), family: source.textFont)
        if now != number || look != self.look {
            let same = now == number
            if !same {
                if !key.isEmpty { places[key] = onTop }
                key = core.text_page_key().toString()
                blocks = (try? JSONDecoder().decode(MarkdownBlocks.self, from: Data(core.text_page_json().toString().utf8)))?.blocks ?? []
            }
            if !same { onTop = places[key] ?? 0 }
            (number, self.look) = (now, look)
            let page = MarkdownSetter(look).set(blocks)
            (anchors, starts) = (page.anchors, page.starts)
            settles = true
            // The old page's pictures go before its text does: their places mean nothing in the new one, and laying it out looks them up.
            // What was found in it, too.
            stopLoading()
            (pictures, found, at) = ([], [], nil)
            text.textStorage?.setAttributedString(page.text)
            settles = false
            text.selectedTextAttributes = [.backgroundColor: look.selection]
            scroll.backgroundColor = look.background
            layer?.backgroundColor = look.background.cgColor // behind the toolbar
            scroll.verticalScroller?.knobStyle = look.background.brightnessComponent < 0.5 ? .light : .dark
            needsLayout = true
            layoutSubtreeIfNeeded()
            showWays(page)
            keepingPlace {}
            // In a book somebody comes to a page from another one.
            if !same {
                switch core.page_begins() {
                case -1: break
                case -2: (onTop, _) = (0, scroll(to: 0))
                case -3: scroll(to: .greatestFiniteMagnitude)
                case let block: show(letter: starts.indices.contains(Int(block)) ? starts[Int(block)] : 0, atTop: true)
                }
            }
            if !looksFor.isEmpty { find(looksFor) }
            loadPictures(page.pictures)
        }
        if away {
            away = false
            loadNext()
        }
        setTheRest()
        if glide == nil, core.page_glides() {
            glide = displayLink(target: self, selector: #selector(glides))
            glide?.add(to: .main, forMode: .common)
            glides()
        }
        let moves = core.text_page_moves()
        for i in stride(from: 0, to: moves.count - 1, by: 2) { move(moves[i], CGFloat(moves[i + 1])) }
    }

    // MARK: The end of a book's page

    private func showWays(_ page: MarkdownSetter.Page) {
        waysAt = page.ways?.at
        guard let what = page.ways?.what, let look else {
            ways?.removeFromSuperview()
            ways = nil
            return
        }
        let ways = self.ways ?? BookWays()
        if self.ways == nil {
            ways.turn = { [weak self] on in
                _ = self?.source.core.book_turn(on)
                self?.source.kick()
            }
            ways.go = { [weak self] part in
                self?.source.core.book_go_to(UInt32(part))
                self?.source.kick()
            }
            ways.says = { [weak self] in self?.source.core.book_part_says(UInt32($0)).toString() ?? "" }
            text.addSubview(ways)
            self.ways = ways
        }
        ways.show(what, ink: look.foreground)
        placeWays()
    }

    /// Where its letter is. That's known once everything above it is laid out, and until then it isn't there.
    private func placeWays() {
        guard let ways, let waysAt, let manager = text.layoutManager, let count = text.textStorage?.length, waysAt < count else { return }
        let done = manager.firstUnlaidCharacterIndex() >= count
        if ways.isHidden == done { ways.isHidden = !done }
        guard done else { return }
        let glyphs = manager.glyphRange(forCharacterRange: NSRange(location: waysAt, length: 1), actualCharacterRange: nil)
        let line = manager.lineFragmentRect(forGlyphAt: glyphs.location, effectiveRange: nil)
        let wide = min(520, text.bounds.width - 2 * text.textContainerInset.width)
        let place = CGRect(
            x: ((text.bounds.width - wide) / 2).rounded(), y: (line.maxY + text.textContainerInset.height - BookWays.height).rounded(), width: wide, height: BookWays.height)
        if ways.frame != place { ways.frame = place }
    }

    // MARK: Moving

    /// The next picture while an arrow key is down. On whole pixels, or the letters would be soft, and what's left goes to the one after it.
    @objc func glides() {
        let core = source.core
        let pixel = 1 / (window?.backingScaleFactor ?? 2)
        glideRest += CGFloat(core.page_glide()) * (look?.size ?? 15) * 1.5
        let now = (glideRest / pixel).rounded(.towardZero) * pixel
        if now != 0 { scroll(by: now) }
        glideRest -= now
        if away || !core.page_glides() {
            glide?.invalidate()
            (glide, glideRest) = (nil, 0)
        }
    }

    private func move(_ kind: Int32, _ n: CGFloat) {
        let line = (look?.size ?? 15) * 1.5
        switch kind {
        case 0: scroll(by: 3 * n * line)
        case 1:
            // At the end of a page, a book goes on with the next one.
            let was = scroll.contentView.bounds.minY
            scroll(by: n * (scroll.frame.height - 2 * line))
            if abs(scroll.contentView.bounds.minY - was) < 1 { _ = source.core.book_turn(n > 0) }
        case 2: scroll(to: 0)
        case 3: scroll(to: .greatestFiniteMagnitude)
        case 4: text.selectAll(nil)
        case 5: copy(to: .general)
        default: break
        }
    }

    /// The words as they are in a mail, and as plain text without the signs that only set the page.
    func copy(to board: NSPasteboard) {
        guard let storage = text.textStorage, text.selectedRange().length > 0 else { return }
        let part = storage.attributedSubstring(from: text.selectedRange())
        board.clearContents()
        board.setString(part.string.replacingOccurrences(of: "\u{2028}", with: "\n").replacingOccurrences(of: "\u{FFFC}", with: ""), forType: .string)
        if let rich = part.rtf(from: NSRange(location: 0, length: part.length)) { board.setData(rich, forType: .rtf) }
    }

    private func scroll(by y: CGFloat) { scroll(to: scroll.contentView.bounds.minY + y) }

    private func scroll(to y: CGFloat) {
        // Below the part that's set, its height is a guess. The end has to be known for the End key.
        if y > text.frame.height - 2 * scroll.frame.height, let box = text.textContainer {
            text.layoutManager?.ensureLayout(for: box)
            placeWays()
        }
        let last = max(text.frame.height - scroll.frame.height, 0)
        scroll.contentView.scroll(to: NSPoint(x: 0, y: min(max(y, 0), last)))
        scroll.reflectScrolledClipView(scroll.contentView)
    }

    /// The first letter on the screen.
    private var topLetter: Int {
        text.characterIndexForInsertion(at: NSPoint(x: text.textContainerInset.width, y: scroll.contentView.bounds.minY + 4))
    }

    /// `atTop`: with this letter on top, or else only so that it can be seen.
    private func show(letter: Int, atTop: Bool) {
        guard let manager = text.layoutManager, let box = text.textContainer, let count = text.textStorage?.length, count > 0 else { return }
        if letter <= 0, atTop { return scroll(to: 0) }
        let glyphs = manager.glyphRange(forCharacterRange: NSRange(location: min(letter, count - 1), length: 1), actualCharacterRange: nil)
        let line = manager.boundingRect(forGlyphRange: glyphs, in: box).offsetBy(dx: 0, dy: text.textContainerInset.height)
        let sight = scroll.contentView.bounds
        if atTop {
            scroll(to: line.minY - 4)
        } else if line.minY < sight.minY + 50 || line.maxY > sight.maxY - 20 {
            scroll(to: line.midY - scroll.frame.height / 3)
        }
    }

    // MARK: Links, and what's selected

    func textView(_ view: NSTextView, clickedOnLink link: Any, at index: Int) -> Bool {
        guard let link = link as? String else { return true }
        let to = source.core.text_follow_link(link).toString()
        if to.hasPrefix("#¶"), let block = Int(to.dropFirst(2)), starts.indices.contains(block) {
            show(letter: starts[block], atTop: true)
        } else if let heading = anchors[String(to.dropFirst())], to.hasPrefix("#") {
            show(letter: heading, atTop: true)
        } else if !to.isEmpty, !to.hasPrefix("#"), let url = URL(string: to) ?? URL(string: to.addingPercentEncoding(withAllowedCharacters: .urlFragmentAllowed) ?? "") {
            NSWorkspace.shared.open(url)
        }
        source.moved()
        return true
    }

    func textViewDidChangeSelection(_ notification: Notification) {
        source.core.text_page_selected(text.selectedRange().length > 0)
    }

    // MARK: Looking for something. It stays off the pasteboard that programs share for it.

    func find(_ words: String) {
        // Somebody is still typing an expression, and what was found before stays meanwhile.
        guard source.findWrong(words).isEmpty else { return }
        looksFor = words
        guard let manager = text.layoutManager, let all = text.textStorage?.string as NSString? else { return }
        for key in [NSAttributedString.Key.backgroundColor, .foregroundColor] { manager.removeTemporaryAttribute(key, forCharacterRange: NSRange(location: 0, length: all.length)) }
        (found, at) = ([], nil)
        guard !words.isEmpty, let look else { return }
        if source.findHow != 0 {
            let places = Array(source.core.text_places(all as String, words, 10_000))
            found = stride(from: 0, to: places.count - 1, by: 2).map { NSRange(location: Int(places[$0]), length: Int(places[$0 + 1] - places[$0])) }
        }
        var from = source.findHow == 0 ? 0 : all.length
        while from < all.length, found.count < 10_000 {
            let next = all.range(of: words, options: .caseInsensitive, range: NSRange(location: from, length: all.length - from))
            if next.length == 0 { break }
            found.append(next)
            from = NSMaxRange(next)
        }
        for range in found { manager.addTemporaryAttribute(.backgroundColor, value: look.found.withAlphaComponent(0.35), forCharacterRange: range) }
        let here = topLetter
        if let first = found.firstIndex(where: { $0.location >= here }) ?? found.indices.first { go(to: first) }
    }

    func findNext(back: Bool) {
        guard !found.isEmpty else { return }
        go(to: at.map { ($0 + (back ? found.count - 1 : 1)) % found.count } ?? 0)
    }

    private func go(to n: Int) {
        guard let manager = text.layoutManager, let look else { return }
        if let at {
            manager.addTemporaryAttribute(.backgroundColor, value: look.found.withAlphaComponent(0.35), forCharacterRange: found[at])
            manager.removeTemporaryAttribute(.foregroundColor, forCharacterRange: found[at])
        }
        at = n
        manager.addTemporaryAttributes([.backgroundColor: look.found, .foregroundColor: look.onFound], forCharacterRange: found[n])
        show(letter: found[n].location, atTop: false)
    }

    var search: TextFileCore.Search? {
        looksFor.isEmpty ? nil : .init(at: at.map { $0 + 1 } ?? 0, count: found.count, more: found.count == 10_000)
    }

    // MARK: Pictures beside the file

    /// What's being loaded is for nobody any more, whoever still holds it.
    private func stopLoading() {
        loading?.cancel()
        loading = nil
        round += 1
    }

    private func loadPictures(_ all: [(range: NSRange, link: String)]) {
        stopLoading()
        folder = source.core.text_page_folder().toString()
        // Most links to pictures lead to a server, and there's nothing to load for those.
        pictures = all.lazy.filter { !$0.link.contains("://") }.prefix(5000).compactMap {
            let path = self.source.core.text_page_picture($0.link).toString()
            return path.isEmpty ? nil : MarkdownPicture(range: $0.range, path: path)
        }
        loadNext()
    }

    /// Another file is on the screen, or this one's source. Nothing more is read for the page, and its pictures go. They come back with it.
    private func leave() {
        stopLoading()
        for n in pictures.indices { drop(n) }
        away = true
    }

    /// One after the other, from the nearest one on. A page can have hundreds, and only those near the screen are kept.
    private func loadNext() {
        guard loading == nil, !pictures.isEmpty, let count = text.textStorage?.length, count > 0 else { return }
        let sight = scroll.contentView.bounds
        let bottom = text.characterIndexForInsertion(at: NSPoint(x: bounds.width, y: sight.maxY))
        let screen = topLetter..<max(bottom, topLetter + 1)
        // Asking where a letter is can lay out the text, which scrolls, which comes here: one is loading by now then.
        guard loading == nil, let n = MarkdownPicture.next(pictures, screen) else { return }
        let was = pictures[n].state
        pictures[n].state = .asked
        let path = pictures[n].path
        let file = URL(filePath: path, directoryHint: .notDirectory)
        loading = Task { [weak self, folder, round] in
            var image: CGImage?
            if path.hasPrefix("book:") {
                // The core takes it out of the book on a worker.
                while !Task.isCancelled, self?.source.core.book_has_picture(path) == 0 {
                    self?.source.kick()
                    try? await Task.sleep(for: .milliseconds(8))
                }
                let bytes = Task.isCancelled ? Data() : Data(self?.source.core.book_picture(path).map { $0 } ?? [UInt8]())
                image = await Task.detached(priority: .utility) { Self.picture(bytes, 1600) }.value
            } else {
                image = await Task.detached(priority: .utility) { Self.picture(file, folder, 1600) }.value
            }
            guard let self else { return }
            // Somebody has left the page meanwhile.
            if Task.isCancelled || round != self.round { return putBack(n, path, was) }
            loading = nil
            if let image { put(image, n) }
            MarkdownPicture.tooMany(pictures, screen).forEach(drop)
            loadNext()
        }
    }

    private func putBack(_ n: Int, _ path: String, _ was: MarkdownPicture.State) {
        if pictures.indices.contains(n), pictures[n].path == path, pictures[n].state == .asked { pictures[n].state = was }
    }

    /// A file of a few megabytes can say that it has a billion pixels, and they'd all be made for the small picture.
    nonisolated static func isOfUsualSize(_ source: CGImageSource) -> Bool {
        let about = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any]
        guard let width = about?[kCGImagePropertyPixelWidth] as? Int, let height = about?[kCGImagePropertyPixelHeight] as? Int else { return false }
        return width > 0 && height > 0 && width <= 120_000_000 / height
    }

    private nonisolated static func picture(_ file: URL, _ folder: String, _ most: Int) -> CGImage? {
        guard page_picture_is_inside(folder, file.path), let size = try? file.resourceValues(forKeys: [.fileSizeKey, .isRegularFileKey, .ubiquitousItemDownloadingStatusKey]),
            size.isRegularFile == true, size.fileSize ?? 0 < 50 << 20, size.ubiquitousItemDownloadingStatus != .notDownloaded,
            let source = CGImageSourceCreateWithURL(file as CFURL, nil)
        else { return nil }
        return small(source, most)
    }

    /// One of a book, which is in memory and never on the disk.
    nonisolated static func picture(_ bytes: Data, _ most: Int) -> CGImage? {
        CGImageSourceCreateWithData(bytes as CFData, nil).flatMap { small($0, most) }
    }

    private nonisolated static func small(_ source: CGImageSource, _ most: Int) -> CGImage? {
        guard isOfUsualSize(source) else { return nil }
        let options = [
            kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: most, kCGImageSourceShouldCacheImmediately: true,
        ] as CFDictionary
        return CGImageSourceCreateThumbnailAtIndex(source, 0, options)
    }

    /// In place of the sign before its name.
    private func put(_ image: CGImage, _ n: Int) {
        let range = pictures[n].range
        guard let storage = text.textStorage, NSMaxRange(range) <= storage.length else { return }
        pictures[n].state = .here(image.bytesPerRow * image.height)
        let scale = window?.backingScaleFactor ?? 2
        let size = CGSize(width: CGFloat(image.width) / scale, height: CGFloat(image.height) / scale)
        pictures[n].size = size
        let shown = NSTextAttachment()
        shown.image = NSImage(cgImage: image, size: size)
        shown.bounds = fitted(size)
        settles = true
        storage.beginEditing()
        storage.addAttribute(.attachment, value: shown, range: NSRange(location: range.location, length: 1))
        // Its name isn't needed any more, but nothing may move.
        storage.addAttributes([.font: NSFont.systemFont(ofSize: 0.1), .foregroundColor: NSColor.clear], range: NSRange(location: range.location + 1, length: range.length - 1))
        storage.endEditing()
        settles = false
        if onTop > range.location { keepingPlace {} }
        setTheRest()
    }

    /// As wide as the column at most.
    private func fitted(_ size: CGSize) -> CGRect {
        let room = max(text.frame.width - 2 * text.textContainerInset.width - 10, 100)
        let fit = min(1, room / max(size.width, 1))
        return CGRect(x: 0, y: 0, width: size.width * fit, height: size.height * fit)
    }

    private func attachment(_ n: Int) -> NSTextAttachment? {
        let at = pictures[n].range.location
        // Asked for a place past the end, this raises an exception and ends Blaze.
        guard let storage = text.textStorage, at < storage.length else { return nil }
        return storage.attribute(.attachment, at: at, effectiveRange: nil) as? NSTextAttachment
    }

    /// The column has another width.
    private func fitPictures() {
        for n in pictures.indices {
            guard let size = pictures[n].size, let shown = attachment(n), shown.bounds != fitted(size) else { continue }
            shown.bounds = fitted(size)
            text.layoutManager?.invalidateLayout(forCharacterRange: pictures[n].range, actualCharacterRange: nil)
        }
    }

    /// Far from the screen, a picture leaves only its room.
    private func drop(_ n: Int) {
        guard case .here(let bytes) = pictures[n].state else { return }
        pictures[n].state = .gone(bytes)
        attachment(n)?.image = NSImage(size: pictures[n].size ?? .zero)
    }
}

/// A picture of a page, and how far it has come.
struct MarkdownPicture {
    enum State: Equatable {
        case new, asked
        /// With so many bytes.
        case here(Int)
        /// It had so many, and had to make room.
        case gone(Int)
    }

    let range: NSRange
    let path: String
    /// Its own, once it has been here.
    var size: CGSize?
    var state = State.new

    static let most = 256 << 20

    /// How many letters are between it and the screen.
    func far(_ screen: Range<Int>) -> Int { max(0, screen.lowerBound - NSMaxRange(range), range.location - screen.upperBound) }

    private var bytes: Int { if case .here(let bytes) = state { bytes } else { 0 } }

    /// The one to load now: near the screen, the nearest first. One that had to go comes back only when there's room for it beside the nearer ones.
    /// `all` is in the order of the page, and only the part around the screen is looked at.
    static func next(_ all: [MarkdownPicture], _ screen: Range<Int>, most: Int = most) -> Int? {
        let near = 3 * screen.count + 2000
        var (low, high) = (0, all.count)
        while low < high {
            let middle = (low + high) / 2
            if NSMaxRange(all[middle].range) < screen.lowerBound - near { low = middle + 1 } else { high = middle }
        }
        let around = all.indices[low...].prefix { all[$0].range.location <= screen.upperBound + near }
        var sum = 0
        for n in around.sorted(by: { all[$0].far(screen) < all[$1].far(screen) }) {
            switch all[n].state {
            case .new: return n
            case .gone(let bytes) where sum + bytes <= most: return n
            case .asked, .gone: break
            case .here(let bytes): sum += bytes
            }
        }
        return nil
    }

    /// Those that have to go, from the farthest one on. What's on the screen stays.
    static func tooMany(_ all: [MarkdownPicture], _ screen: Range<Int>, most: Int = most) -> [Int] {
        var (sum, go) = (all.reduce(0) { $0 + $1.bytes }, [Int]())
        let away = all.indices.filter { all[$0].bytes > 0 && all[$0].far(screen) > 0 }
        for n in away.sorted(by: { all[$0].far(screen) > all[$1].far(screen) }) where sum > most {
            go.append(n)
            sum -= all[n].bytes
        }
        return go
    }
}

/// The text view itself. The keys stay with the viewer: Space is the next file, here too.
final class MarkdownText: NSTextView {
    weak var source: TextFileCore?

    override var acceptsFirstResponder: Bool { false }

    /// The cursor over what lies on the page and isn't text. A text view sets its own with every movement, over its subviews as well, and the arrows of a book had the one
    /// for text (the owner, 2027-01-02).
    func cursor(at place: NSPoint) -> NSCursor? {
        let ways = subviews.lazy.compactMap { $0 as? BookWays }.first { !$0.isHidden && $0.frame.contains(place) }
        return ways.map { $0.cursor(at: convert(place, to: $0)) }
    }

    override func mouseMoved(with event: NSEvent) {
        guard let cursor = cursor(at: convert(event.locationInWindow, from: nil)) else { return super.mouseMoved(with: event) }
        cursor.set()
    }

    override func cursorUpdate(with event: NSEvent) {
        guard let cursor = cursor(at: convert(event.locationInWindow, from: nil)) else { return super.cursorUpdate(with: event) }
        cursor.set()
    }

    /// Whoever clicks here means this file from now on, and not the rows that are selected in Browse. Delete and Copy go by that.
    override func mouseDown(with event: NSEvent) {
        source?.textTouched()
        TextFocus.leaveField(in: window)
        super.mouseDown(with: event)
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        source?.textMenu(at: event, in: self)
        return nil
    }
}

/// The sizes and colours of a page. They go with those of the plain text, so nothing flashes between the two.
struct MarkdownLook: Equatable {
    var size: CGFloat
    var background, foreground, selection, faint, found, onFound: NSColor
    var mono: NSFont
    var dark: Bool

    init(_ page: TextPageFfi, family: String) {
        size = (CGFloat(page.font_size) * 1.15).rounded()
        background = NSColor(rgba: page.background)
        foreground = NSColor(rgba: page.foreground)
        selection = NSColor(rgba: page.selection)
        // The line numbers' grey is too dark for a list's numbers.
        faint = NSColor(rgba: page.foreground).withAlphaComponent(0.6)
        found = NSColor(rgba: page.found)
        onFound = NSColor(rgba: page.on_found)
        mono = TextStyle.font(family, size: (size * 0.9).rounded(), ligatures: page.ligatures)
        dark = background.brightnessComponent < 0.5
    }
}
