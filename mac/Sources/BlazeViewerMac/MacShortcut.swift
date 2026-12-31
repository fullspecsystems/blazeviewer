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

/// ⌘ chords and the menu bar. The key monitor gives the core every press first, and then AppKit gets the ones the menu
/// bar may have a shortcut for.
@MainActor
enum MenuChord {
    /// The menu's commands that go on while their key is held, by their ids in `MenuBar`: they step from one folder or
    /// month to the next, and change no file.
    static let stepping: Set<String> = ["prev_folder", "next_folder", "prev_month", "next_month"]

    /// Whether AppKit gets this press of a ⌘ chord, once the core has had it. Not one that the keymap binds or that
    /// Browse has just used: the command would be done twice.
    ///
    /// And not a key that's still held from the press before, unless its command is one that steps. The core does
    /// nothing with a repeated press, but a chord that's in the menu bar and not in the keymap gets its command from
    /// AppKit, which does a menu item for every repeat it's given. So a held ⌘⌫ moved a photo to the Trash with each
    /// of them, by the photo and in Browse, and so did Backspace held to go back through the photos once ⌘ came down.
    static func passesOn(_ event: NSEvent, bound: Bool, usedByBrowse: Bool, menu: NSMenu?) -> Bool {
        if bound || usedByBrowse { return false }
        guard event.type == .keyDown, event.isARepeat else { return true }
        return steps(event, in: menu)
    }

    /// Whether a press is the shortcut of one of the stepping commands, as the menu bar has them. An arrow carries the
    /// Globe key's flag and the number pad's on every press, so those two don't count.
    static func steps(_ event: NSEvent, in menu: NSMenu?) -> Bool {
        guard let menu, let typed = event.charactersIgnoringModifiers, !typed.isEmpty else { return false }
        let held = event.modifierFlags.intersection(counted)
        return menu.items.contains { item in
            if let id = item.representedObject as? String, stepping.contains(id), item.keyEquivalent == typed,
                item.keyEquivalentModifierMask.intersection(counted) == held
            {
                return true
            }
            return steps(event, in: item.submenu)
        }
    }

    /// Whether a press is this item's shortcut.
    static func isFor(_ item: NSMenuItem, _ event: NSEvent) -> Bool {
        // The key above Return sends another character than the one a menu draws it with, and with Shift a letter is a capital one.
        let same = { (key: String) in key == "\u{7f}" ? "\u{8}" : key.lowercased() }
        guard let typed = event.charactersIgnoringModifiers, !typed.isEmpty, same(item.keyEquivalent) == same(typed) else { return false }
        return item.keyEquivalentModifierMask.intersection(counted) == event.modifierFlags.intersection(counted)
    }

    private static let counted: NSEvent.ModifierFlags = [.control, .option, .shift, .command]
}
