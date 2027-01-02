import AppKit

/// Text that has the keyboard: a field being typed in, or text selected in a panel. The editing
/// keys are its own then, and mustn't act on the photo behind it.
@MainActor
enum TextFocus {
    static var view: NSTextView? { NSApp.keyWindow?.firstResponder as? NSTextView }

    /// Let the text take the menu command `id` if it is one of the text's own. `event` is the key
    /// that chose it, or nil for a click. Returns whether the text took it.
    static func take(_ id: String, event: NSEvent?, in text: NSTextView) -> Bool {
        switch id {
        case "copy" where text.selectedRange().length > 0 || text.isEditable:
            text.copy(nil)
        case "select_all":
            text.selectAll(nil)
        case "undo" where text.isEditable:
            text.undoManager?.undo()
        default:
            // ⌘⌫, ⌥⌘⌫ and ⌘ with an arrow edit or move in a field. A click means the photo.
            guard text.isEditable, let event, isEditingKey(event.keyCode) else { return false }
            text.keyDown(with: event)
        }
        return true
    }

    /// ⌘A has a key in the menu because that's how text gets it. Over the photo it's the keymap's, so when
    /// it comes through here, someone has cleared it there.
    static func isLeftover(_ id: String, event: NSEvent?) -> Bool {
        guard id == "select_all", view == nil, let event, event.type == .keyDown else { return false }
        return event.modifierFlags.contains(.command)
    }

    /// Whether what has the keyboard keeps it when the viewer becomes the key window again. The canvas takes it
    /// back then, because AppKit gives it to the first toolbar button and leaves a ring there that can't be tabbed
    /// away. Text keeps it: a field being typed in, or words selected in a panel.
    static func keepsKeyboard(_ responder: NSResponder?) -> Bool {
        responder is NSText
    }

    /// Whether somebody can type there. Every key without Command is the text's then, and Esc and Return do what the field says.
    static func isTyped(_ responder: NSResponder?) -> Bool {
        (responder as? NSTextView)?.isEditable == true
    }

    /// Somebody clicks in a list, which never takes the keyboard from AppKit: its keys go through the app's monitor. A field that was being typed in would keep it,
    /// and a click on a photo's row left the keys in the filter (Fabio, 2026-12-30). Find's field is a text view of its own and no field editor, so a click beside it
    /// left the keys there as well (the owner, 2027-01-02).
    static func leaveField(in window: NSWindow?) {
        guard let window, isTyped(window.firstResponder) else { return }
        window.makeFirstResponder(nil)
    }

    /// Whether an input method is in the middle of a word there: Japanese, Chinese or Korean being typed, with the
    /// letters so far underlined. Return, Esc and the arrows are the input method's then.
    static func isComposing(_ responder: NSResponder?) -> Bool {
        (responder as? NSTextInputClient)?.hasMarkedText() ?? false
    }

    /// Backspace, Forward Delete and the arrows.
    nonisolated static func isEditingKey(_ code: UInt16) -> Bool {
        [0x33, 0x75, 0x7B, 0x7C, 0x7D, 0x7E].contains(code)
    }
}
