import XCTest

@testable import BlazeViewerMac

final class WebLinksTests: XCTestCase {
    /// The Text tab's addresses lead to the web, also after letters that take two units, and nothing else does.
    @MainActor func testAddressesAreLinks() {
        let text = WebLinks.linked("🎟 Tickets: www.example.com, or https://example.org/a. Call 555-1234.")
        let links = text.runs.compactMap { run in run.link.map { (String(text[run.range].characters), $0.absoluteString) } }
        XCTAssertEqual(links.map(\.0), ["www.example.com", "https://example.org/a"])
        XCTAssertEqual(links.map(\.1), ["https://www.example.com", "https://example.org/a"])
        XCTAssertEqual(String(WebLinks.linked("No address").characters), "No address")
    }
}
