// The words of a Markdown page with their letters, sizes and places (task #173).

import AppKit

/// Sets the blocks of a page as one text.
struct MarkdownSetter {
    /// Where a heading begins, by the name that links use. And each picture, with the letters that stand for it.
    struct Page {
        var text = NSMutableAttributedString()
        var anchors: [String: Int] = [:]
        /// The letter where each block begins.
        var starts: [Int] = []
        var pictures: [(range: NSRange, link: String)] = []
        /// The end of a book's page, and the letter that keeps its room.
        var ways: (at: Int, what: BookWays.What)?
    }

    let look: MarkdownLook

    init(_ look: MarkdownLook) { self.look = look }

    private var size: CGFloat { look.size }
    private static let headings: [CGFloat] = [1.9, 1.5, 1.25, 1.1, 1, 0.95]

    func set(_ blocks: [MarkdownBlocks.Block]) -> Page {
        var page = Page()
        for (i, block) in blocks.enumerated() {
            let around = (0..<block.quotes).map { _ in quote() }
            let last = i + 1 == blocks.count
            page.starts.append(page.text.length)
            switch block.kind {
            case "heading":
                let level = min(max(block.level, 1), 6) - 1
                page.anchors[block.anchor] = page.text.length
                let style = paragraph(block, around)
                style.paragraphSpacingBefore = i == 0 ? 0 : size * (level < 2 ? 1.1 : 0.7)
                add(block.words, to: &page, style, NSFont.systemFont(ofSize: (size * Self.headings[level]).rounded(), weight: .semibold))
            case "code", "raw":
                let box = wide()
                box.backgroundColor = look.foreground.withAlphaComponent(look.dark ? 0.09 : 0.055)
                box.setWidth(size * 0.7, type: .absoluteValueType, for: .padding)
                box.setWidth(size * 1.7 * CGFloat(block.indent), type: .absoluteValueType, for: .margin, edge: .minX)
                let style = NSMutableParagraphStyle()
                style.textBlocks = around + [box]
                style.lineSpacing = size * 0.2
                add(block.words, to: &page, style, look.mono, faint: block.kind == "raw", lines: true)
                gap(size * 0.55, &page)
            case "table": add(table: block, to: &page, around)
            case "ways":
                guard let what = block.ways else { break }
                // A sign that only keeps the room, like that of a picture. The arrows lie over it.
                let room = NSTextAttachment()
                room.image = NSImage(size: NSSize(width: 1, height: 1))
                room.bounds = CGRect(x: 0, y: 0, width: 1, height: BookWays.height + size * 1.2)
                let sign = NSMutableAttributedString(attachment: room)
                sign.addAttribute(.font, value: NSFont.systemFont(ofSize: size), range: NSRange(location: 0, length: 1))
                page.ways = (page.text.length, what)
                page.text.append(sign)
            case "rule":
                let box = wide()
                box.setWidth(1, type: .absoluteValueType, for: .border, edge: .maxY)
                box.setBorderColor(look.foreground.withAlphaComponent(0.25))
                let style = NSMutableParagraphStyle()
                style.textBlocks = around + [box]
                page.text.append(NSAttributedString(string: "\u{A0}\n", attributes: [.font: NSFont.systemFont(ofSize: 3), .paragraphStyle: style]))
                gap(size * 0.55, &page)
            default:
                let style = paragraph(block, around)
                // A list's last item is as far from what follows as any paragraph.
                if !last, blocks[i + 1].indent == 0 { style.paragraphSpacing = size * 0.75 }
                add(block.words, to: &page, style, .systemFont(ofSize: size), marker: block.marker)
            }
            if last, page.text.string.hasSuffix("\n") { page.text.deleteCharacters(in: NSRange(location: page.text.length - 1, length: 1)) }
        }
        return page
    }

    /// As wide as its page. Without that, a block is as narrow as a letter.
    private func wide() -> NSTextBlock {
        let box = NSTextBlock()
        box.setContentWidth(100, type: .percentageValueType)
        return box
    }

    private func quote() -> NSTextBlock {
        let box = wide()
        box.setWidth(3, type: .absoluteValueType, for: .border, edge: .minX)
        box.setBorderColor(look.foreground.withAlphaComponent(0.28))
        box.setWidth(size * 0.9, type: .absoluteValueType, for: .padding, edge: .minX)
        return box
    }

    private func paragraph(_ block: MarkdownBlocks.Block, _ around: [NSTextBlock]) -> NSMutableParagraphStyle {
        let style = NSMutableParagraphStyle()
        let step = size * 1.7
        let inner = step * CGFloat(block.indent)
        style.textBlocks = around
        style.lineSpacing = size * 0.32
        style.paragraphSpacing = size * (block.indent > 0 ? 0.35 : 0.75)
        // The dot has its place before the words, and the words begin under each other.
        style.headIndent = inner
        style.firstLineHeadIndent = block.marker.isEmpty ? inner : max(inner - step, 0)
        style.tabStops = block.marker.isEmpty ? [] : [NSTextTab(textAlignment: .right, location: inner - size * 0.45), NSTextTab(textAlignment: .natural, location: inner)]
        style.defaultTabInterval = step
        if block.centered == true { style.alignment = .center }
        // A note at the foot of a page has its number in front of it, without a list.
        if block.indent == 0, !block.marker.isEmpty {
            (style.headIndent, style.tabStops) = (step, [NSTextTab(textAlignment: .natural, location: step)])
        }
        return style
    }

    private func add(
        _ words: [MarkdownBlocks.Run], to page: inout Page, _ style: NSParagraphStyle, _ font: NSFont, marker: String = "", faint: Bool = false, lines: Bool = false
    ) {
        let plain: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: faint ? look.faint : look.foreground, .paragraphStyle: style]
        if !marker.isEmpty {
            var of = plain
            of[.foregroundColor] = look.faint
            let listed = style.tabStops.count > 1
            page.text.append(NSAttributedString(string: listed ? "\t\(marker)\t" : "\(marker)\t", attributes: of))
        }
        for run in words { add(run, to: &page, plain, font, lines) }
        page.text.append(NSAttributedString(string: "\n", attributes: plain))
    }

    private func add(_ run: MarkdownBlocks.Run, to page: inout Page, _ plain: [NSAttributedString.Key: Any], _ font: NSFont, _ lines: Bool) {
        var of = plain
        var traits: NSFontTraitMask = []
        if run.bold == true { traits.insert(.boldFontMask) }
        if run.italic == true { traits.insert(.italicFontMask) }
        var own = font
        if run.code == true {
            own = NSFontManager.shared.convert(look.mono, toSize: (font.pointSize * 0.92).rounded())
            of[.backgroundColor] = look.foreground.withAlphaComponent(look.dark ? 0.12 : 0.07)
        }
        of[.font] = traits.isEmpty ? own : NSFontManager.shared.convert(own, toHaveTrait: traits)
        if run.struck == true { of[.strikethroughStyle] = NSUnderlineStyle.single.rawValue }
        if let colours = run.colours, colours.count == 2 { of[.foregroundColor] = NSColor(rgba: colours[look.dark ? 1 : 0]) }
        if let link = run.link {
            of[.link] = link
            // Where in a book it leads says nothing to anybody.
            if !link.hasPrefix("book:") { of[.toolTip] = link }
        }
        guard let picture = run.picture else {
            // A line that ends within a paragraph isn't the paragraph's end.
            let text = lines ? run.text : run.text.replacingOccurrences(of: "\n", with: "\u{2028}")
            return page.text.append(NSAttributedString(string: text, attributes: of))
        }
        let sign = NSTextAttachment()
        let symbol = NSImage.SymbolConfiguration(pointSize: size * 0.85, weight: .regular).applying(.init(paletteColors: [look.faint]))
        sign.image = NSImage(systemSymbolName: "photo", accessibilityDescription: "Picture")?.withSymbolConfiguration(symbol)
        let from = page.text.length
        of[.foregroundColor] = look.faint
        let words = NSMutableAttributedString(attachment: sign)
        words.append(NSAttributedString(string: " " + run.text))
        words.addAttributes(of, range: NSRange(location: 0, length: words.length))
        page.text.append(words)
        page.pictures.append((NSRange(location: from, length: words.length), picture))
    }

    private func add(table block: MarkdownBlocks.Block, to page: inout Page, _ around: [NSTextBlock]) {
        let table = NSTextTable()
        table.numberOfColumns = max(block.rows.map(\.count).max() ?? 1, 1)
        table.collapsesBorders = true
        table.hidesEmptyCells = false
        for (r, row) in block.rows.enumerated() {
            for (c, cell) in row.enumerated() {
                let box = NSTextTableBlock(table: table, startingRow: r, rowSpan: 1, startingColumn: c, columnSpan: 1)
                box.setBorderColor(look.foreground.withAlphaComponent(0.2))
                box.setWidth(1, type: .absoluteValueType, for: .border)
                box.setWidth(size * 0.45, type: .absoluteValueType, for: .padding)
                if r == 0 { box.backgroundColor = look.foreground.withAlphaComponent(0.05) }
                let style = NSMutableParagraphStyle()
                style.textBlocks = around + [box]
                style.alignment = [-1: .natural, 0: .center, 1: .right][block.sides.indices.contains(c) ? block.sides[c] : -1] ?? .natural
                add(cell, to: &page, style, .systemFont(ofSize: size * 0.95, weight: r == 0 ? .semibold : .regular))
            }
        }
        gap(size * 0.55, &page)
    }

    /// A box leaves no room below itself, and its margin would have its colour.
    private func gap(_ size: CGFloat, _ page: inout Page) {
        page.text.append(NSAttributedString(string: "\n", attributes: [.font: NSFont.systemFont(ofSize: size)]))
    }
}
