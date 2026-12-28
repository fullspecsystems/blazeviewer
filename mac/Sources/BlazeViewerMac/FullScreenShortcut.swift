import AppKit

/// The shortcut for the Mac's own full screen, as the View menu shows it. AppKit changes our ⌃⌘F
/// to Globe-F on a Mac whose keyboard has a Globe key, and people can set their own in System
/// Settings, so ask the menu instead of assuming.
@MainActor
enum FullScreenShortcut {
    static func current(in menu: NSMenu?) -> String {
        guard let menu else { return "" }
        for item in menu.items {
            // AppKit adds hidden twins that keep the other shortcut working.
            if item.action == #selector(NSWindow.toggleFullScreen(_:)), !item.isHidden {
                return label(key: item.keyEquivalent, modifiers: item.keyEquivalentModifierMask)
            }
            let inside = current(in: item.submenu)
            if !inside.isEmpty { return inside }
        }
        return ""
    }

    /// Whether a key press is the menu's shortcut for the Mac's own full screen, the one it shows or a hidden twin. Then
    /// the press is the Mac's and not Blaze's F (#342). `key` is the letter the press types, as AppKit matches menus.
    static func isPressed(key: String, modifiers: NSEvent.ModifierFlags, in menu: NSMenu?) -> Bool {
        guard let menu, !key.isEmpty else { return false }
        let held = modifiers.intersection(counted)
        for item in menu.items {
            if item.action == #selector(NSWindow.toggleFullScreen(_:)),
                item.keyEquivalent.caseInsensitiveCompare(key) == .orderedSame,
                item.keyEquivalentModifierMask.intersection(counted) == held
            {
                return true
            }
            if isPressed(key: key, modifiers: modifiers, in: item.submenu) { return true }
        }
        return false
    }

    /// Names the items for the Mac's own full screen for what they'd do now, the hidden twins with them. AppKit does that
    /// only in menus that validate their items. Ours don't, so the item said "Enter Full Screen" in full screen.
    static func name(in menu: NSMenu?, inFullScreen: Bool) {
        guard let menu else { return }
        for item in menu.items {
            if item.action == #selector(NSWindow.toggleFullScreen(_:)) {
                item.title = inFullScreen ? "Exit Full Screen" : "Enter Full Screen"
            }
            name(in: item.submenu, inFullScreen: inFullScreen)
        }
    }

    /// Whether a press without ⌘ is worth asking the menu about. A plain key or an arrow never is, and those are the keys
    /// held to blaze. The arrows, Home, End and the page keys carry the Globe key's flag on every press, so the flag alone
    /// says nothing: they type a character from AppKit's own range instead of a letter.
    static func mayBe(key: String, modifiers: NSEvent.ModifierFlags) -> Bool {
        guard let first = key.unicodeScalars.first, !(0xF700...0xF8FF).contains(first.value) else { return false }
        return !modifiers.intersection([.function, .control, .option]).isEmpty
    }

    private static let counted: NSEvent.ModifierFlags = [.function, .control, .option, .shift, .command]

    /// In the order menus use. The mark after the globe asks for the plain one, not the emoji.
    static func label(key: String, modifiers: NSEvent.ModifierFlags) -> String {
        guard !key.isEmpty else { return "" }
        let marks: [(NSEvent.ModifierFlags, String)] = [
            (.function, "\u{1F310}\u{FE0E}"), (.control, "⌃"), (.option, "⌥"), (.shift, "⇧"),
            (.command, "⌘"),
        ]
        return marks.filter { modifiers.contains($0.0) }.map(\.1).joined() + key.uppercased()
    }
}
