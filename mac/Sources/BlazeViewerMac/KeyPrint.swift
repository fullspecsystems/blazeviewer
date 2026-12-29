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

    /// What the key rule wants to know about a press: what the key prints, and whether ⌘ or ⌃ is held. A key counts
    /// as what it prints with them and without (task #353). With ⌘ that's what the layout prints while ⌘ is held.
    /// Otherwise it's what `read` noted when the keyboard layout last changed, so a press, and a key held to blaze,
    /// never asks the keyboard.
    static func printed(for event: NSEvent) -> (printed: String, command: Bool) {
        let held = event.modifierFlags
        if held.contains(.command) { return (printed(keyCode: event.keyCode, command: true), true) }
        if !wasRead { _ = read() }
        return (plain[event.keyCode] ?? "", held.contains(.control))
    }

    /// The key a press counts as: `position` is the key's place as `KeyMap` names it.
    static func name(_ position: String, printing printed: String, command: Bool) -> String {
        shortcut_key_name(position, printed, command).toString()
    }

    // MARK: - What the keys print, for presses and for the names people see (task #353)

    /// The keys that count as what they print: the letters and the punctuation, 37 of them. The digit row, the
    /// number pad and the keys that print nothing keep their place and their names (`shortcut_key.rs` has the
    /// same list).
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

    /// What a key goes by on `layout` for a press without ⌘: what it prints, and for a letter that isn't Latin the
    /// Latin one that the layout prints with ⌘, if it has one. So M still mutes on a Russian keyboard, where the
    /// key prints both. Nothing for a key that starts an accent.
    static func goesBy(keyCode: UInt16, layout: TISInputSource, keyboardType: UInt32) -> String {
        let plain = printed(keyCode: keyCode, command: false, layout: layout, keyboardType: keyboardType)
        guard let first = plain.unicodeScalars.first, first.properties.isAlphabetic else { return plain }
        // Latin and its accented letters.
        if first.value < 0x250 || (0x1E00...0x1EFF).contains(first.value) { return plain }
        let withCommand = printed(keyCode: keyCode, command: true, layout: layout, keyboardType: keyboardType)
        if let latin = withCommand.unicodeScalars.first, latin.isASCII, latin.value > 0x20, latin.value < 0x7F {
            return withCommand
        }
        return plain
    }

    /// What to call a key for people on `layout`, if it has to be called by what's on it: a key that the keyboard
    /// doesn't reach by a letter or sign of its own goes by its place (`shortcut_key.rs`, rule 4).
    /// - what it goes by, a letter as a capital: Ü for the key that US calls [, on a German keyboard
    /// - for a key that starts an accent, the accent: ^ for that key on a French one
    /// - nothing if it prints nothing
    static func shown(keyCode: UInt16, layout: TISInputSource, keyboardType: UInt32) -> String {
        let goes = goesBy(keyCode: keyCode, layout: layout, keyboardType: keyboardType)
        guard let first = goes.unicodeScalars.first else {
            return accent(keyCode: keyCode, layout: layout, keyboardType: keyboardType)
        }
        guard first.properties.isAlphabetic else { return goes }
        let upper = goes.uppercased()
        return upper.count == 1 ? upper : goes  // ß has no capital of one letter
    }

    /// What the core is told (`set_keyboard`): a line for each of `named`, with its place, what it goes by and what
    /// to call it, with tabs between.
    static func table(layout: TISInputSource, keyboardType: UInt32) -> String {
        named.compactMap { code -> String? in
            guard let place = KeyMap.blazeKeyName(for: code) else { return nil }
            let goes = goesBy(keyCode: code, layout: layout, keyboardType: keyboardType)
            let name = shown(keyCode: code, layout: layout, keyboardType: keyboardType)
            return "\(place)\t\(goes)\t\(name)"
        }.joined(separator: "\n")
    }

    /// What each of `named` goes by on the keyboard in use, from `read`.
    private static var plain: [UInt16: String] = [:]
    private static var wasRead = false

    /// Read the keyboard in use: what its keys go by, kept here for the presses, and the table for the core. Called
    /// when the keyboard layout changes.
    static func read() -> String {
        wasRead = true
        guard let layout = TISCopyCurrentKeyboardLayoutInputSource()?.takeRetainedValue() else {
            plain = [:]
            return ""
        }
        let type = UInt32(LMGetKbdType())
        plain = Dictionary(
            uniqueKeysWithValues: named.map { ($0, goesBy(keyCode: $0, layout: layout, keyboardType: type)) })
        return table(layout: layout, keyboardType: type)
    }

    /// One of the keyboard layouts that come with macOS, by its name there, whether it's in use or not.
    static func layout(_ id: String) -> TISInputSource? {
        let wanted = [kTISPropertyInputSourceID: id] as CFDictionary
        let found = TISCreateInputSourceList(wanted, true)?.takeRetainedValue() as? [TISInputSource]
        return found?.first
    }
}
