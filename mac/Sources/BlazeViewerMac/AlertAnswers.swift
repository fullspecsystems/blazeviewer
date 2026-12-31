import AppKit

/// A key that's still down from before never answers a question (task #414). Return chooses the command in the menu bar, and held a moment longer it moved three files to the
/// Trash before anybody could read what was asked (Armin on Windows, Fabio on the Mac, 2026-12-31).
///
/// The key monitor drops such presses, too, but that alone isn't enough: AppKit asks its monitors in no fixed order, and in one build the question still got the key. So the
/// buttons themselves look at the press that comes to them. A click, and a key that's pressed anew, answer as always.
@MainActor
final class AlertAnswers: NSObject {
    private var actions: [(button: NSButton, target: AnyObject?, action: Selector?)] = []

    init(_ alert: NSAlert) {
        super.init()
        alert.layout() // before that the buttons have no action
        for button in alert.buttons {
            actions.append((button, button.target, button.action))
            (button.target, button.action) = (self, #selector(press(_:)))
        }
    }

    @objc private func press(_ sender: NSButton) {
        if let event = NSApp.currentEvent, Self.isHeld(event) { return }
        guard let its = actions.first(where: { $0.button === sender }), let action = its.action else { return }
        NSApp.sendAction(action, to: its.target, from: sender)
    }

    /// Return or Space that repeats. Esc only ever cancels.
    static func isHeld(_ event: NSEvent) -> Bool {
        let (enter, numpadEnter, space): (UInt16, UInt16, UInt16) = (0x24, 0x4C, 0x31)
        guard event.type == .keyDown, event.isARepeat else { return false }
        return [enter, numpadEnter, space].contains(event.keyCode)
    }
}
