import AppKit

/// What a press of the mouse is about, for a field that somebody is typing in.
@MainActor
enum Press {
    /// It only scrolls or changes a size: on a scroll bar, a slider, or the edge of a panel or a column. The field stays as it is then. Any other one, outside
    /// the field, is a click elsewhere.
    static func onlyMoves(_ event: NSEvent, _ browse: BrowseModel) -> Bool {
        if browse.pointerIsAtAnEdge { return true }
        guard let content = event.window?.contentView else { return false }
        let point = (content.superview ?? content).convert(event.locationInWindow, from: nil)
        var view = content.hitTest(point)
        while let now = view {
            if now is NSScroller || now is NSSlider { return true }
            if let header = now as? NSTableHeaderView { return isAtAColumnsEdge(header.convert(event.locationInWindow, from: nil), header) }
            view = now.superview
        }
        return false
    }

    private static func isAtAColumnsEdge(_ point: NSPoint, _ header: NSTableHeaderView) -> Bool {
        let columns = 0..<(header.tableView?.numberOfColumns ?? 0)
        return columns.contains { abs(header.headerRect(ofColumn: $0).maxX - point.x) <= 4 }
    }
}
