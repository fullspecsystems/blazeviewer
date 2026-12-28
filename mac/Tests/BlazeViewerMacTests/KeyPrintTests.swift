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
