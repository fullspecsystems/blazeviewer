import UniformTypeIdentifiers
import XCTest

/// The Quick Look extension for music claims what macOS doesn't preview, and nothing else.
final class TypesTests: XCTestCase {
    private func plist(_ name: String) throws -> [String: Any] {
        let mac = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
        let file = mac.deletingLastPathComponent().appendingPathComponent("packaging/macos/\(name)")
        let read = try PropertyListSerialization.propertyList(from: Data(contentsOf: file), format: nil)
        return try XCTUnwrap(read as? [String: Any])
    }

    private func claimed() throws -> [String] {
        let info = try plist("Info-quicklook-music.plist")
        let attributes = (info["NSExtension"] as? [String: Any])?["NSExtensionAttributes"] as? [String: Any]
        return try XCTUnwrap(attributes?["QLSupportedContentTypes"] as? [String])
    }

    func testEverySoundThatBlazeDeclaresIsClaimed() throws {
        let app = try XCTUnwrap(plist("Info-swift-host.plist")["UTImportedTypeDeclarations"] as? [[String: Any]])
        let sounds = app.filter { type in
            let above = type["UTTypeConformsTo"]
            return (above as? [String] ?? [above as? String ?? ""]).contains("public.audio")
        }
        XCTAssertGreaterThan(sounds.count, 20)
        let types = try Set(claimed())
        for type in sounds.compactMap({ $0["UTTypeIdentifier"] as? String }) {
            XCTAssertTrue(types.contains(type), type)
        }
    }

    /// As audio, macOS would open MOD files itself, and can't play them.
    func testMODIsNotDeclaredAsAudio() throws {
        let app = try XCTUnwrap(plist("Info-swift-host.plist")["UTImportedTypeDeclarations"] as? [[String: Any]])
        let mod = try XCTUnwrap(app.first { $0["UTTypeIdentifier"] as? String == "org.openmpt.mod" })
        let above = try XCTUnwrap(mod["UTTypeConformsTo"] as? [String])
        XCTAssertEqual(above.filter { $0.contains("audio") || $0.contains("movie") }, [])
        XCTAssertTrue(try claimed().contains("org.openmpt.mod"))
    }

    func testWhatMacOSPlaysIsLeftAlone() throws {
        let types = try claimed()
        XCTAssertEqual(Set(types).count, types.count, "one is there twice")
        for one in ["mp3", "mp2", "m4a", "m4b", "aac", "flac", "wav", "aiff", "caf", "au", "wma", "ac3", "eac3", "amr"] {
            let type = try XCTUnwrap(UTType(filenameExtension: one))
            XCTAssertFalse(types.contains(type.identifier), one)
        }
    }

    /// The names that macOS makes up for an extension that no app declares. Another app may declare one on this
    /// Mac, and then there's nothing to compare.
    func testRarerModules() throws {
        let types = try claimed()
        for one in ["mtm", "669", "med", "okt", "ult", "stm", "far", "ams", "dbm", "digi", "dmf", "dsm", "gdm", "imf",
            "j2b", "mdl", "mt2", "psm", "ptm", "umx"]
        {
            let type = try XCTUnwrap(UTType(filenameExtension: one))
            XCTAssertTrue(type.isDeclared || types.contains(type.identifier), one)
        }
    }
}
