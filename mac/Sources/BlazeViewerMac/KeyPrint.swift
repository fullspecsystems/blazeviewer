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

    // MARK: - The names people see (task #353)

    /// The keys whose name follows what they print: the letters and the punctuation, 37 of them. The digit row, the
    /// number pad and the keys that print nothing keep their names, as they keep their place for a press
    /// (`shortcut_key.rs` has the same list).
    static let named: [UInt16] = (0...0x32).filter { code in
        guard let place = KeyMap.blazeKeyName(for: code) else { return false }
        let letter = place.count == 1 && place >= "A" && place <= "Z"
        // As `KeyMap` calls them.
        let punctuation = [
            "Equal", "Minus", "Comma", "Period", "Slash", "Backslash", "Semicolon", "Quote", "[", "]", "`",
        ]
        return letter || punctuation.contains(place)
    }

    /// The accent that a key starts, when it waits for a letter (a "dead key"): the French circumflex. Nothing for
    /// any other key.
    static func accent(keyCode: UInt16, layout: TISInputSource, keyboardType: UInt32) -> String {
        guard printed(keyCode: keyCode, command: false, layout: layout, keyboardType: keyboardType).isEmpty,
            let raw = TISGetInputSourceProperty(layout, kTISPropertyUnicodeKeyLayoutData)
        else { return "" }
        let data = Unmanaged<CFData>.fromOpaque(raw).takeUnretainedValue()
        guard let bytes = CFDataGetBytePtr(data) else { return "" }
        var state: UInt32 = 0
        var length = 0
        var typed = [UniChar](repeating: 0, count: 4)
        // Without waiting for the letter: the accent by itself.
        let alone = OptionBits(1 << kUCKeyTranslateNoDeadKeysBit)
        let status = bytes.withMemoryRebound(to: UCKeyboardLayout.self, capacity: 1) { table in
            UCKeyTranslate(
                table, keyCode, UInt16(kUCKeyActionDown), 0, keyboardType, alone, &state, typed.count, &length,
                &typed)
        }
        guard status == noErr, length == 1 else { return "" }
        return String(utf16CodeUnits: typed, count: 1)
    }

    /// What a key without ⌘ or ⌃ is called for people on `layout`, when it's one of `named`. Such a key goes by its
    /// place, so its name has to be what's on it there:
    /// - what it prints, a letter as a capital: W for the key that US calls Z, on a French keyboard
    /// - for a letter that isn't Latin, the Latin one the layout prints with ⌘, if it has one. That's what macOS
    ///   shows in its menus, and what such keyboards have printed beside their own letter.
    /// - for a key that starts an accent, the accent
    /// - nothing if it prints nothing. The core keeps the US name then.
    static func shown(keyCode: UInt16, layout: TISInputSource, keyboardType: UInt32) -> String {
        let capital = { (letter: String) in
            let upper = letter.uppercased()
            return upper.count == 1 ? upper : letter  // ß has no capital of one letter
        }
        let plain = printed(keyCode: keyCode, command: false, layout: layout, keyboardType: keyboardType)
        guard let first = plain.unicodeScalars.first else {
            return accent(keyCode: keyCode, layout: layout, keyboardType: keyboardType)
        }
        guard first.properties.isAlphabetic else { return plain }
        // Latin and its accented letters.
        if first.value < 0x250 || (0x1E00...0x1EFF).contains(first.value) { return capital(plain) }
        let withCommand = printed(keyCode: keyCode, command: true, layout: layout, keyboardType: keyboardType)
        if let latin = withCommand.unicodeScalars.first, latin.isASCII, latin.value > 0x20, latin.value < 0x7F {
            return capital(withCommand)
        }
        return capital(plain)
    }

    /// What the core is told (`set_printed_keys`): a line for each of `named`, its place, a tab and its name.
    static func table(layout: TISInputSource, keyboardType: UInt32) -> String {
        named.compactMap { code -> String? in
            guard let place = KeyMap.blazeKeyName(for: code) else { return nil }
            let name = shown(keyCode: code, layout: layout, keyboardType: keyboardType)
            return name.isEmpty ? nil : "\(place)\t\(name)"
        }.joined(separator: "\n")
    }

    /// The same for the keyboard in use.
    static func table() -> String {
        guard let layout = TISCopyCurrentKeyboardLayoutInputSource()?.takeRetainedValue() else { return "" }
        return table(layout: layout, keyboardType: UInt32(LMGetKbdType()))
    }

    /// One of the keyboard layouts that come with macOS, by its name there, whether it's in use or not.
    static func layout(_ id: String) -> TISInputSource? {
        let wanted = [kTISPropertyInputSourceID: id] as CFDictionary
        let found = TISCreateInputSourceList(wanted, true)?.takeRetainedValue() as? [TISInputSource]
        return found?.first
    }
}
