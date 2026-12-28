import AppKit

/// Key presses that are the Mac's although they have no ⌘, so that Blaze's key of the same position must not take them.
///
/// The Globe key with a letter is one: Globe-F for the Mac's own full screen (#342), Globe-D for dictation, Globe-E for
/// Emoji & Symbols, Globe-Control-F and Globe-Control-C for the Window menu's Fill and Center. Blaze's keymap has no
/// Globe key, so such a press was taken for the plain letter: Describe, Export mode, Copy. The menus can't be asked which
/// of them exist: macOS puts Fill and Center into the Window menu only when it's opened, and anew each time the menu bar
/// has been rebuilt. So every letter with the Globe key is left to the Mac.
///
/// The other is the shortcut of the item for the Mac's full screen where it isn't Globe-F, because someone chose their
/// own in System Settings. That item is ours, so the menu is asked.
///
/// The Window menu's halves (Globe-Control with an arrow) aren't told apart from Control with an arrow, which Blaze may
/// have a use for: an arrow carries the Globe key's flag on every press.
@MainActor
enum MacShortcut {
    /// Whether a key press is the Mac's. The key monitor then leaves it to AppKit, and the Shortcuts editor doesn't
    /// take it for the plain key.
    static func owns(_ event: NSEvent, in menu: NSMenu?) -> Bool {
        guard event.type == .keyDown, let typed = event.charactersIgnoringModifiers else { return false }
        let held = event.modifierFlags
        guard !held.contains(.command) else { return false }  // the menus get those anyway
        return isGlobeWithLetter(key: typed, modifiers: held)
            || (mayBeFullScreen(key: typed, modifiers: held) && isFullScreen(key: typed, modifiers: held, in: menu))
    }

    /// The Globe key with a key that types a letter, in any script. Not with Space, Return, a digit or a sign, which
    /// the Mac has no use for and which stay what they are in Blaze. And not an arrow, Home, End, a page key or an F key:
    /// those carry the Globe key's flag on every press and type a character from AppKit's own range, not a letter.
    static func isGlobeWithLetter(key: String, modifiers: NSEvent.ModifierFlags) -> Bool {
        guard modifiers.contains(.function), let first = key.unicodeScalars.first else { return false }
        return CharacterSet.letters.contains(first)
    }

    /// Whether a press is worth a look at the menu for the full screen item's shortcut. A plain key or an arrow never
    /// is, and those are the keys held to blaze.
    static func mayBeFullScreen(key: String, modifiers: NSEvent.ModifierFlags) -> Bool {
        guard let first = key.unicodeScalars.first, !(0xF700...0xF8FF).contains(first.value) else { return false }
        return !modifiers.intersection([.function, .control, .option]).isEmpty
    }

    /// Whether the press is the shortcut of an item for the Mac's own full screen, the one the menu shows or a hidden
    /// twin. `key` is the letter the press types, as AppKit matches menus.
    static func isFullScreen(key: String, modifiers: NSEvent.ModifierFlags, in menu: NSMenu?) -> Bool {
        guard let menu, !key.isEmpty else { return false }
        let held = modifiers.intersection(counted)
        for item in menu.items {
            if item.action == #selector(NSWindow.toggleFullScreen(_:)),
                item.keyEquivalent.caseInsensitiveCompare(key) == .orderedSame,
                item.keyEquivalentModifierMask.intersection(counted) == held
            {
                return true
            }
            if isFullScreen(key: key, modifiers: modifiers, in: item.submenu) { return true }
        }
        return false
    }

    private static let counted: NSEvent.ModifierFlags = [.function, .control, .option, .shift, .command]
}
