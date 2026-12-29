import Carbon.HIToolbox
import XCTest

@testable import BlazeViewerMac

/// What keys print on Apple's own keyboard layouts (task #343). The layouts come with macOS and are read by their
/// names, so no test changes the keyboard in use.
@MainActor
final class KeyPrintTests: XCTestCase {
    /// An ANSI keyboard, as Apple numbers them. On an ISO one two keys of some layouts change places.
    private let ansi: UInt32 = 40

    private func print(_ id: String, _ keyCode: Int, command: Bool = false) throws -> String {
        let layout = try XCTUnwrap(KeyPrint.layout("com.apple.keylayout." + id), "macOS has no \(id) layout")
        return KeyPrint.printed(keyCode: UInt16(keyCode), command: command, layout: layout, keyboardType: ansi)
    }

    /// What a key is called for people on a layout (task #353), if it's called by what's on it.
    private func shown(_ id: String, _ keyCode: Int) throws -> String {
        let layout = try XCTUnwrap(KeyPrint.layout("com.apple.keylayout." + id), "macOS has no \(id) layout")
        return KeyPrint.shown(keyCode: UInt16(keyCode), layout: layout, keyboardType: ansi)
    }

    /// What a key goes by for a press without ⌘.
    private func goesBy(_ id: String, _ keyCode: Int) throws -> String {
        let layout = try XCTUnwrap(KeyPrint.layout("com.apple.keylayout." + id), "macOS has no \(id) layout")
        return KeyPrint.goesBy(keyCode: UInt16(keyCode), layout: layout, keyboardType: ansi)
    }

    /// The keys that count as what they print: the letters and the punctuation.
    func testTheNamedKeysAreTheLettersAndThePunctuation() {
        XCTAssertEqual(KeyPrint.named.count, 37)
        XCTAssertTrue(KeyPrint.named.contains(UInt16(kVK_ANSI_Z)))
        XCTAssertTrue(KeyPrint.named.contains(UInt16(kVK_ANSI_LeftBracket)))
        XCTAssertTrue(KeyPrint.named.contains(UInt16(kVK_ANSI_Grave)))
        XCTAssertFalse(KeyPrint.named.contains(UInt16(kVK_ANSI_6)))
        XCTAssertFalse(KeyPrint.named.contains(UInt16(kVK_Space)))
    }

    /// On a US keyboard every key goes by its own letter or sign, and is called that.
    func testOnAUSKeyboardEveryKeyGoesByItsOwnName() throws {
        let layout = try XCTUnwrap(KeyPrint.layout("com.apple.keylayout.US"))
        let lines = KeyPrint.table(layout: layout, keyboardType: ansi).split(separator: "\n")
        XCTAssertEqual(lines.count, 37)
        for line in lines {
            let parts = line.split(separator: "\t").map(String.init)
            XCTAssertEqual(parts.count, 3, String(line))
            let us = [
                "Equal": "=", "Minus": "-", "Comma": ",", "Period": ".", "Slash": "/", "Backslash": "\\",
                "Semicolon": ";", "Quote": "'",
            ]
            XCTAssertEqual(parts[2], us[parts[0]] ?? parts[0], String(line))
            XCTAssertEqual(parts[1], parts[2].lowercased(), String(line))
        }
    }

    /// Most of Blaze's keys are initials. On a French keyboard M has to be the key that says M, which is where US
    /// has the semicolon, and = and - the keys that say so.
    func testOnAppleFrenchAKeyGoesByWhatItPrints() throws {
        XCTAssertEqual(try goesBy("French", kVK_ANSI_Semicolon), "m")
        XCTAssertEqual(try goesBy("French", kVK_ANSI_M), ",")
        XCTAssertEqual(try goesBy("French", kVK_ANSI_Q), "a")
        XCTAssertEqual(try goesBy("French", kVK_ANSI_Z), "w")
        XCTAssertEqual(try goesBy("French", kVK_ANSI_Slash), "=")
        XCTAssertEqual(try goesBy("French", kVK_ANSI_Equal), "-")
        XCTAssertEqual(try goesBy("French", kVK_ANSI_LeftBracket), "", "an accent key goes by its place")
        // And what its keys are called, for those that go by their place.
        XCTAssertEqual(try shown("French", kVK_ANSI_LeftBracket), "^", "the key that starts a circumflex")
        XCTAssertEqual(try shown("French", kVK_ANSI_RightBracket), "$")
        XCTAssertEqual(try shown("French", kVK_ANSI_Z), "W")
    }

    func testOnGermanTheUmlautsAreCapitals() throws {
        XCTAssertEqual(try goesBy("German", kVK_ANSI_Y), "z")
        XCTAssertEqual(try goesBy("German", kVK_ANSI_RightBracket), "+", "which zooms in")
        XCTAssertEqual(try shown("German", kVK_ANSI_Semicolon), "Ö")
        XCTAssertEqual(try shown("German", kVK_ANSI_Quote), "Ä")
        XCTAssertEqual(try shown("German", kVK_ANSI_LeftBracket), "Ü")
        XCTAssertEqual(try shown("German", kVK_ANSI_Minus), "ß", "which has no capital of one letter")
    }

    /// Dvorak prints other letters, and a key goes by those. Also with QWERTY for ⌘: this is without ⌘.
    func testOnDvorakAKeyGoesByWhatItTypes() throws {
        XCTAssertEqual(try goesBy("Dvorak", kVK_ANSI_Z), ";")
        XCTAssertEqual(try goesBy("Dvorak", kVK_ANSI_X), "q")
        XCTAssertEqual(try goesBy("DVORAK-QWERTYCMD", kVK_ANSI_X), "q")
    }

    /// A Russian keyboard has both letters on its keys. A key goes by the Latin one, so M still mutes.
    func testOnRussianAKeyGoesByItsLatinLetter() throws {
        XCTAssertEqual(try goesBy("Russian", kVK_ANSI_M), "m")
        XCTAssertEqual(try goesBy("Russian", kVK_ANSI_Z), "z")
        XCTAssertEqual(try shown("Russian", kVK_ANSI_A), "A")
    }

    func testOnAUSKeyboardAKeyPrintsWhatItsPlaceIsCalled() throws {
        XCTAssertEqual(try print("US", kVK_ANSI_A), "a")
        XCTAssertEqual(try print("US", kVK_ANSI_Q, command: true), "q")
        XCTAssertEqual(try print("US", kVK_ANSI_Comma), ",")
        XCTAssertEqual(try print("US", kVK_ANSI_6), "6")
    }

    /// The French keyboard that started it: Q is where US has A, so ⌘Q was taken for ⌘A.
    func testOnAppleFrench() throws {
        XCTAssertEqual(try print("French", kVK_ANSI_A, command: true), "q")
        XCTAssertEqual(try print("French", kVK_ANSI_Q, command: true), "a")
        XCTAssertEqual(try print("French", kVK_ANSI_W, command: true), "z")
        XCTAssertEqual(try print("French", kVK_ANSI_Z, command: true), "w")
        XCTAssertEqual(try print("French", kVK_ANSI_M, command: true), ",", "the comma is right of N")
        XCTAssertEqual(try print("French", kVK_ANSI_Semicolon, command: true), "m")
        // Apple's differs from the French keyboard of Windows here: "-" is where US has "=", and "=" where US has "/".
        XCTAssertEqual(try print("French", kVK_ANSI_Equal), "-")
        XCTAssertEqual(try print("French", kVK_ANSI_Slash), "=")
        XCTAssertEqual(try print("French", kVK_ANSI_6), "§", "the digits need Shift")
        XCTAssertEqual(try print("French", kVK_ANSI_LeftBracket), "", "the circumflex waits for a letter")
    }

    func testOnGermanZAndYChangePlaces() throws {
        XCTAssertEqual(try print("German", kVK_ANSI_Y, command: true), "z")
        XCTAssertEqual(try print("German", kVK_ANSI_Z, command: true), "y")
        XCTAssertEqual(try print("German", kVK_ANSI_RightBracket), "+")
        XCTAssertEqual(try print("German", kVK_ANSI_Slash), "-")
    }

    /// "Dvorak - QWERTY ⌘" prints Dvorak, and QWERTY while ⌘ is held. Plain Dvorak prints Dvorak either way.
    func testDvorakWithQwertyForCommandPrintsQwertyOnlyWithCommand() throws {
        XCTAssertEqual(try print("DVORAK-QWERTYCMD", kVK_ANSI_Q), "'")
        XCTAssertEqual(try print("DVORAK-QWERTYCMD", kVK_ANSI_Q, command: true), "q")
        XCTAssertEqual(try print("DVORAK-QWERTYCMD", kVK_ANSI_X, command: true), "x")
        XCTAssertEqual(try print("Dvorak", kVK_ANSI_Q, command: true), "'")
        XCTAssertEqual(try print("Dvorak", kVK_ANSI_X, command: true), "q")
    }

    /// A Russian keyboard prints Latin letters while ⌘ is held, each at its US place, so the shortcuts stay where they
    /// are. Without it, it prints a "]" where US has "`", which mustn't be taken for the bracket's key.
    func testOnRussianCommandPrintsLatinLetters() throws {
        XCTAssertEqual(try print("Russian", kVK_ANSI_A), "ф")
        XCTAssertEqual(try print("Russian", kVK_ANSI_A, command: true), "a")
        XCTAssertEqual(try print("Russian", kVK_ANSI_Grave), "]")
        XCTAssertEqual(try print("Russian", kVK_ANSI_Grave, command: true), "`")
    }

    /// The whole way for the press that was wrong: the key code of US A on a French keyboard with ⌘ is the keymap's Q.
    func testCommandQOnAFrenchKeyboardIsQ() throws {
        let position = try XCTUnwrap(KeyMap.blazeKeyName(for: UInt16(kVK_ANSI_A)))
        XCTAssertEqual(position, "A")
        XCTAssertEqual(KeyPrint.name(position, printing: try print("French", kVK_ANSI_A, command: true), command: true), "Q")
        XCTAssertEqual(KeyPrint.name(position, printing: try print("US", kVK_ANSI_A, command: true), command: true), "A")
        XCTAssertEqual(KeyPrint.name(position, printing: "", command: false), "A", "without ⌘ the place counts")
        // ⌘, for Settings is right of N on a French keyboard, and ⌘Z is where US has W.
        let m = try XCTUnwrap(KeyMap.blazeKeyName(for: UInt16(kVK_ANSI_M)))
        XCTAssertEqual(KeyPrint.name(m, printing: try print("French", kVK_ANSI_M, command: true), command: true), ",")
        let w = try XCTUnwrap(KeyMap.blazeKeyName(for: UInt16(kVK_ANSI_W)))
        XCTAssertEqual(KeyPrint.name(w, printing: try print("French", kVK_ANSI_W, command: true), command: true), "Z")
    }

    func testTheKeyboardInUseHasALayout() {
        // Whatever it is on this Mac: a letter key prints one character or, on some layouts, starts an accent.
        XCTAssertLessThanOrEqual(KeyPrint.printed(keyCode: UInt16(kVK_ANSI_A), command: true).count, 1)
        XCTAssertNil(KeyPrint.layout("com.apple.keylayout.NoSuchLayout"))
    }
}
