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
