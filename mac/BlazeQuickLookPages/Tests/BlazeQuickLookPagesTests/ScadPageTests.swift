import Foundation
import XCTest

@testable import BlazeQuickLookPages

final class ScadPageTests: XCTestCase {
    private func page(_ s: String) -> String {
        String(decoding: ScadPage.page(Data(s.utf8)).html, as: UTF8.self)
    }

    func testTokensGetTheirClasses() {
        let h = ScadPage.highlight("module m(r = 2) { cube(1.5e2); } // done\n$fn = \"x\";")
        XCTAssertTrue(h.contains("<span class=k>module</span>"))
        XCTAssertTrue(h.contains("<span class=b>cube</span>"))
        XCTAssertTrue(h.contains("<span class=m>1.5e2</span>"))
        XCTAssertTrue(h.contains("<span class=m>2</span>"))
        XCTAssertTrue(h.contains("<span class=c>// done</span>"))
        XCTAssertTrue(h.contains("<span class=v>$fn</span>"))
        XCTAssertTrue(h.contains("<span class=s>&quot;x&quot;</span>"))
    }

    func testAnIncludePathIsAStringButALessThanIsNot() {
        XCTAssertEqual(ScadPage.highlight("use <x.scad>").contains("<span class=s>&lt;x.scad&gt;</span>"), true)
        let cmp = ScadPage.highlight("if (a<b) x = a>b;")
        XCTAssertTrue(cmp.contains("a&lt;b"))
        XCTAssertFalse(cmp.contains("class=s"))
    }

    func testUnterminatedCommentsAndStringsRunToTheEnd() {
        XCTAssertEqual(ScadPage.highlight("a /* open\nb"), "a <span class=c>/* open\nb</span>")
        XCTAssertEqual(ScadPage.highlight("s = \"oops\\\" on\nx"), "s = <span class=s>&quot;oops\\&quot; on\nx</span>")
    }

    func testEveryByteIsEscaped() {
        let p = page("// </pre><script>alert(1)</script>\nx = \"<&>\";")
        XCTAssertFalse(p.contains("<script>"))
        XCTAssertTrue(p.contains("&lt;/pre&gt;&lt;script&gt;"))
        XCTAssertTrue(p.contains("&lt;&amp;&gt;"))
        XCTAssertTrue(p.contains("default-src 'none'"), "the page can load nothing")
    }

    func testOneLineNumberPerLineAndNoneForTheFinalNewline() {
        let p = page("a=1;\r\nb=2;\r\n")
        XCTAssertEqual(p.components(separatedBy: "<span class=n></span>").count - 1, 2)
        XCTAssertEqual(page("").components(separatedBy: "<span class=n></span>").count - 1, 1)
    }

    func testInvalidUTF8BecomesReplacementCharacters() {
        var d = Data("x = \"".utf8)
        d.append(0xFF)
        d.append(contentsOf: Array("\";".utf8))
        XCTAssertTrue(String(decoding: ScadPage.page(d).html, as: UTF8.self).contains("\u{FFFD}"))
    }

    func testOverTheCapIsCutWithANote() {
        let big = Data(repeating: UInt8(ascii: "a"), count: ScadPage.maxBytes + 10)
        let r = ScadPage.page(big)
        XCTAssertTrue(String(decoding: r.html, as: UTF8.self).contains("Preview cut at 512 KB"))
        XCTAssertLessThanOrEqual(r.size.width, 1100)
        XCTAssertLessThanOrEqual(r.size.height, 900)
    }
}
