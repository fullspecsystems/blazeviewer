import AppKit
import BlazeMacFfi
import Carbon.HIToolbox

/// What a key prints, for the shortcuts (task #343). Keys are named by their place, so that Z and X sit side by side
/// on every keyboard. With ⌘ or ⌃ held, people go by the letter on the key: on a French keyboard ⌘Q is where US has A,
/// and Blaze took it for ⌘A. The rule itself is the core's and the same on Windows (`shortcut_key.rs`); this finds out
/// what the key prints.
///
/// macOS's own answer for an event, `characters(byApplyingModifiers:)`, goes by the keyboard in use and can't be asked
/// about another, so a test would have to change the person's keyboard. This reads the layout's own table, as that
/// call does, and the tests read Apple's French, German, Dvorak and Russian ones the same way.
@MainActor
enum KeyPrint {
    /// What the key prints without Shift or Option on `layout`: one character, or nothing for a key that starts an
    /// accent and for one that prints nothing. With `command`, what it prints while ⌘ is held, which is what a ⌘
    /// shortcut goes by: "Dvorak - QWERTY ⌘" prints QWERTY then, and a Russian keyboard Latin letters.
    static func printed(keyCode: UInt16, command: Bool, layout: TISInputSource, keyboardType: UInt32) -> String {
        guard let raw = TISGetInputSourceProperty(layout, kTISPropertyUnicodeKeyLayoutData) else { return "" }
        let data = Unmanaged<CFData>.fromOpaque(raw).takeUnretainedValue()
        guard let bytes = CFDataGetBytePtr(data) else { return "" }
        var accent: UInt32 = 0
        var length = 0
        var typed = [UniChar](repeating: 0, count: 4)
        let held = UInt32(command ? (cmdKey >> 8) & 0xFF : 0)
        let status = bytes.withMemoryRebound(to: UCKeyboardLayout.self, capacity: 1) { table in
            UCKeyTranslate(
                table, keyCode, UInt16(kUCKeyActionDown), held, keyboardType, 0, &accent, typed.count, &length, &typed)
        }
        guard status == noErr, accent == 0, length == 1 else { return "" }
        return String(utf16CodeUnits: typed, count: 1)
    }

    /// The same on the keyboard in use.
    static func printed(keyCode: UInt16, command: Bool) -> String {
        guard let layout = TISCopyCurrentKeyboardLayoutInputSource()?.takeRetainedValue() else { return "" }
        return printed(keyCode: keyCode, command: command, layout: layout, keyboardType: UInt32(LMGetKbdType()))
    }

    /// What the key rule wants to know about a press: what the key prints, and whether ⌘ or ⌃ is held. Without
    /// either, the key's place counts and nobody asks the keyboard, which keeps the keys held to blaze free of it.
    static func printed(for event: NSEvent) -> (printed: String, command: Bool) {
        let held = event.modifierFlags
        guard held.contains(.command) || held.contains(.control) else { return ("", false) }
        return (printed(keyCode: event.keyCode, command: held.contains(.command)), true)
    }

    /// The key a press counts as: `position` is the key's place as `KeyMap` names it.
    static func name(_ position: String, printing printed: String, command: Bool) -> String {
        shortcut_key_name(position, printed, command).toString()
    }

    /// One of the keyboard layouts that come with macOS, by its name there, whether it's in use or not.
    static func layout(_ id: String) -> TISInputSource? {
        let wanted = [kTISPropertyInputSourceID: id] as CFDictionary
        let found = TISCreateInputSourceList(wanted, true)?.takeRetainedValue() as? [TISInputSource]
        return found?.first
    }
}
