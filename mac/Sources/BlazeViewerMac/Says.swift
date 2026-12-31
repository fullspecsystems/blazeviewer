import AppKit

/// What assistive programs are told about an AppKit control.
///
/// **A name set on the control itself never reaches them.** For a button, a text field, a search field or an image view the system asks the
/// control's cell, so `button.setAccessibilityLabel("Expand Trip")` left the cell saying what its symbol is called ("Forward"), or nothing
/// at all. Browse's triangles, its + and its filter field had their names on the control only, and its count was hidden on the control and
/// still read out (found 2026-12-31 by asking as the system does, with `NSApp.accessibilityHitTest`, task #427). So everything here goes to
/// the cell, and to the control too for whoever asks that. `said` reads it back the way the system would.
extension NSControl {
    /// Its name for a screen reader. `nil` takes it away again.
    func says(_ name: String?) {
        setAccessibilityLabel(name)
        cell?.setAccessibilityLabel(name)
    }

    /// Nothing for a screen reader: what stands beside it says it already.
    func saysNothing() {
        setAccessibilityElement(false)
        cell?.setAccessibilityElement(false)
    }

    /// The name a screen reader gets: the cell's, as that's the one the system asks.
    var said: String? { cell.map { $0.accessibilityLabel() } ?? accessibilityLabel() }

    /// Whether a screen reader finds it at all.
    var isSaid: Bool { cell.map { $0.isAccessibilityElement() } ?? isAccessibilityElement() }
}
