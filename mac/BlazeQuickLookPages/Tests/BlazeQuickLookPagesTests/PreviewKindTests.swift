import Foundation
import UniformTypeIdentifiers
import XCTest

@testable import BlazeQuickLookPages

final class PreviewKindTests: XCTestCase {
    func testEachClaimedTypeHasAKind() {
        for id in PreviewKind.claimedTypeIdentifiers {
            XCTAssertNotNil(PreviewKind(typeIdentifier: id), id)
        }
    }

    func testTheFormatIdsMatchTheCABI() {
        XCTAssertEqual(PreviewKind(typeIdentifier: "com.autodesk.dxf"), .bytes(1))
        XCTAssertEqual(PreviewKind(typeIdentifier: "com.autodesk.dwg"), .bytes(2))
        XCTAssertEqual(PreviewKind(typeIdentifier: "com.bambulab.3mf"), .bytes(3))
        XCTAssertEqual(PreviewKind(typeIdentifier: "org.iso.step"), .bytes(4))
        XCTAssertEqual(PreviewKind(typeIdentifier: "dyn.ah62d4rv4ge81c55m"), .bytes(5), "qoi")
        XCTAssertEqual(PreviewKind(typeIdentifier: "dyn.ah62d4rv4ge81a5xr"), .bytes(6), "pnm")
        XCTAssertEqual(PreviewKind(typeIdentifier: "dyn.ah62d4rv4ge81a2pr"), .bytes(6), "pam")
        XCTAssertEqual(PreviewKind(typeIdentifier: "dyn.ah62d4rv4ge80q3u"), .bytes(7), "ff")
        XCTAssertEqual(PreviewKind(typeIdentifier: "dyn.ah62d4rv4ge80g2x4"), .path(8), "cbz")
        XCTAssertEqual(PreviewKind(typeIdentifier: "dyn.ah62d4rv4ge80g2xw"), .path(9), "cbr")
        XCTAssertEqual(PreviewKind(typeIdentifier: "io.iina.mkv"), .video)
        XCTAssertEqual(PreviewKind(typeIdentifier: "org.webmproject.webm"), .video)
        XCTAssertEqual(PreviewKind(typeIdentifier: "public.avi"), .video)
        XCTAssertEqual(PreviewKind(typeIdentifier: "dyn.ah62d4rv4ge81g25bqu"), .scadSource)
        XCTAssertEqual(PreviewKind(typeIdentifier: "com.brother.document.lbx"), .bytes(11))
    }

    func testTheDynamicTypesAreTheOnesThisMacDerives() throws {
        // Valid wherever no app declares a type for these extensions (true on a stock Mac).
        for (ext, kind) in [("qoi", PreviewKind.bytes(5)), ("pam", .bytes(6)), ("cbz", .path(8)), ("scad", .scadSource)] {
            let type = try XCTUnwrap(UTType(filenameExtension: ext))
            guard type.identifier.hasPrefix("dyn.") else { continue }  // some app declared one
            XCTAssertEqual(PreviewKind(type: type), kind, ext)
        }
    }

    func testWhatMacOSShowsItselfIsNotClaimed() {
        for id in ["public.mpeg-4", "com.apple.quicktime-movie", "public.jpeg", "public.png",
                   "public.pbm", "public.zip-archive", "public.standard-tesselated-geometry-format",
                   "public.geometry-definition-format", "public.movie", "public.data"] {
            XCTAssertNil(PreviewKind(typeIdentifier: id), id)
        }
    }

    func testTheExtensionPlistClaimsExactlyTheseTypes() throws {
        // packaging/macos/Info-quicklook.plist, four levels above this file's package root.
        let here = URL(fileURLWithPath: #filePath)
        let repo = here.deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let plist = repo.appendingPathComponent("packaging/macos/Info-quicklook.plist")
        let data = try Data(contentsOf: plist)
        let root = try XCTUnwrap(try PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any])
        let ext = try XCTUnwrap(root["NSExtension"] as? [String: Any])
        let attrs = try XCTUnwrap(ext["NSExtensionAttributes"] as? [String: Any])
        let types = try XCTUnwrap(attrs["QLSupportedContentTypes"] as? [String])
        XCTAssertEqual(Set(types), Set(PreviewKind.claimedTypeIdentifiers))
        XCTAssertEqual(types.count, Set(types).count, "no duplicates")
        XCTAssertEqual(attrs["QLIsDataBasedPreview"] as? Bool, true)
        XCTAssertEqual(attrs["QLSupportsSearchableItems"] as? Bool, false)
    }
}
