import PDFKit

/// One page's text and glyph positions. PDFKit stays on the worker. The view
/// receives only values in unit coordinates, origin at the rendered top left.
public struct PageText: Sendable {
    public let text: String
    private let boxes: [CGRect]
    private let rows: [[Int]]
    private static let bands = 64

    public init?(document: PDFDocument, page index: Int) {
        guard !document.isLocked, document.allowsCopying, index >= 0, index < document.pageCount,
              let page = document.page(at: index) else { return nil }
        let count = page.numberOfCharacters
        // Pathological text layers mustn't monopolize the worker or fill the UI.
        guard (1...65536).contains(count), let text = page.string,
              text.utf16.count == count else { return nil }
        let transform = page.transform(for: .cropBox)
        let crop = page.bounds(for: .cropBox).applying(transform)
        guard !crop.isEmpty, !crop.isInfinite else { return nil }
        var boxes = [CGRect](repeating: .null, count: count)
        var rows = [[Int]](repeating: [], count: Self.bands)
        for i in 0..<count {
            let r = page.characterBounds(at: i).applying(transform).intersection(crop)
            guard !r.isEmpty, r.width.isFinite, r.height.isFinite else { continue }
            let box = CGRect(x: (r.minX - crop.minX) / crop.width, y: (crop.maxY - r.maxY) / crop.height,
                             width: r.width / crop.width, height: r.height / crop.height)
            guard box.minX.isFinite, box.minY.isFinite else { continue }
            boxes[i] = box
            for band in Self.band(box.minY)...Self.band(box.maxY) { rows[band].append(i) }
        }
        guard rows.contains(where: { !$0.isEmpty }) else { return nil }
        self.text = text
        self.boxes = boxes
        self.rows = rows
    }

    private static func band(_ y: CGFloat) -> Int {
        Int(min(CGFloat(bands - 1), max(0, y * CGFloat(bands))))
    }

    /// Exact hit in normalized page coordinates.
    public func hit(_ point: CGPoint) -> Int? {
        rows[Self.band(point.y)].first { boxes[$0].contains(point) }
    }

    /// Both hover and mouse-down use physical canvas coordinates.
    public func hit(_ point: CGPoint, in placement: PagePlacement, backingScale: CGFloat) -> Int? {
        let p = placement.pagePoint(point)
        if let exact = hit(p) { return exact }

        // Match blaze_app_core::pdf_text::PRESS_REACH. Keep the radius in screen
        // points as the page zooms, and only visit bands within that radius.
        let radius = 8 * max(1, backingScale)
        let size = placement.pageSize
        let dy = radius / size.height
        guard p.y >= -dy, p.y <= 1 + dy, p.x >= -radius / size.width, p.x <= 1 + radius / size.width
        else { return nil }
        var best = CGFloat.infinity
        var nearest: Int?
        for band in Self.band(p.y - dy)...Self.band(p.y + dy) {
            for i in rows[band] {
                let distance = distanceSquared(p, to: boxes[i], size: size)
                if distance <= radius * radius && distance < best {
                    best = distance
                    nearest = i
                }
            }
        }
        return nearest
    }

    // Measure both ends of a selection in canvas pixels. Unit coordinates alone
    // make vertical gaps on a tall page look smaller than they are.
    private func distanceSquared(_ p: CGPoint, to r: CGRect, size: CGSize) -> CGFloat {
        let dx = max(0, r.minX - p.x, p.x - r.maxX) * size.width
        let dy = max(0, r.minY - p.y, p.y - r.maxY) * size.height
        return dx * dx + dy * dy
    }

    /// During a drag, allow the end to fall between lines or beyond the page.
    public func nearest(_ point: CGPoint, in placement: PagePlacement) -> Int {
        let p = placement.pagePoint(point)
        if let i = hit(p) { return i }
        let size = placement.pageSize
        var best = CGFloat.infinity
        var index = 0
        for (i, r) in boxes.enumerated() where !r.isNull {
            let distance = distanceSquared(p, to: r, size: size)
            if distance < best {
                best = distance
                index = i
            }
        }
        return index
    }

    public func selection(_ a: Int, _ b: Int) -> String {
        let string = text as NSString
        let range = NSRange(location: min(a, b), length: abs(b - a) + 1)
        return string.substring(with: string.rangeOfComposedCharacterSequences(for: range))
    }

    public func highlights(_ a: Int, _ b: Int) -> [CGRect] {
        var result: [CGRect] = []
        for box in boxes[min(a, b)...max(a, b)] where !box.isNull {
            if let last = result.last,
               abs(last.midY - box.midY) < max(last.height, box.height) * 0.3,
               max(box.minX - last.maxX, last.minX - box.maxX) < max(box.width, box.height) {
                result[result.count - 1] = last.union(box)
            } else {
                result.append(box)
            }
        }
        return result
    }
}

/// The viewer's additional clockwise rotation, zoom and pan. Both the cursor
/// and highlight use this transform so they agree even when the page overflows.
public struct PagePlacement: Equatable, Sendable {
    public let transform: CGAffineTransform

    public init(rect: CGRect, turns: Int) {
        let rotation: CGAffineTransform
        switch turns {
        case 1: rotation = .init(a: 0, b: 1, c: -1, d: 0, tx: 1, ty: 0)
        case 2: rotation = .init(a: -1, b: 0, c: 0, d: -1, tx: 1, ty: 1)
        case 3: rotation = .init(a: 0, b: -1, c: 1, d: 0, tx: 0, ty: 1)
        default: rotation = .identity
        }
        transform = rotation.concatenating(.init(a: rect.width, b: 0, c: 0, d: rect.height,
                                                tx: rect.minX, ty: rect.minY))
    }

    public func pagePoint(_ point: CGPoint) -> CGPoint { point.applying(transform.inverted()) }

    fileprivate var pageSize: CGSize {
        CGSize(width: hypot(transform.a, transform.b), height: hypot(transform.c, transform.d))
    }
}

/// Page changes normally wait for navigation to settle. Only opening the Text
/// tab or revealing it after a preview should bypass that delay.
public struct PageTextVisibility {
    public enum Update { case none, refresh, immediate }

    private var covered = false
    private var textTab = false

    public init() {}

    public mutating func update(covered: Bool, textTab: Bool) -> Update {
        let changed = self.covered != covered
        let opened = !self.textTab && textTab
        self.covered = covered
        self.textTab = textTab
        if !covered && textTab && (opened || changed) { return .immediate }
        return changed ? .refresh : .none
    }
}
