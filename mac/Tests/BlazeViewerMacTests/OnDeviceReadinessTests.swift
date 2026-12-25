import XCTest
@testable import BlazeViewerMac

final class OnDeviceReadinessTests: XCTestCase {
    /// The owner's Mac: it would have said "still downloading" for good.
    func testSiriInAnotherLanguageIsNamed() {
        let why = OnDeviceReadiness(siriLanguage: "en-US", macLanguage: "en-CA").message
        XCTAssert(why.contains("Siri is set to English (United States) and your Mac to English (Canada)"), why)
        XCTAssert(why.hasPrefix("This Mac can run"), why)
        XCTAssertFalse(why.contains("download"), why)
    }

    func testWithoutAReasonItOnlySaysWhatMayBe() {
        let same = OnDeviceReadiness(siriLanguage: "en-US", macLanguage: "en-US")
        for state in [same, OnDeviceReadiness(), OnDeviceReadiness(siriLanguage: "en-US")] {
            XCTAssert(state.message.contains("may still be downloading"), state.message)
            XCTAssertFalse(state.message.contains("Siri is set"), state.message)
        }
    }

    func testALanguageTheModelDoesntKnowComesFirst() {
        let polish = OnDeviceReadiness(
            siriLanguage: "en-US", macLanguage: "pl-PL", languageIsSupported: false)
        XCTAssert(polish.message.contains("Polish"), polish.message)
        XCTAssertFalse(polish.message.contains("Siri"), polish.message)
    }

    /// Siri and the Mac write some languages differently.
    func testTheSameLanguageInTwoSpellings() {
        XCTAssertFalse(OnDeviceReadiness.differ("zh-CN", "zh-Hans-CN"))
        XCTAssertFalse(OnDeviceReadiness.differ("en-US", "en"))
        XCTAssertTrue(OnDeviceReadiness.differ("en-US", "en-CA"))
        XCTAssertTrue(OnDeviceReadiness.differ("en-US", "fr"))
        XCTAssertTrue(OnDeviceReadiness.differ("zh-HK", "zh-Hans-CN"))
    }

    func testThePageInSystemSettingsIsALink() throws {
        let messages = [
            OnDeviceReadiness(siriLanguage: "en-US", macLanguage: "en-CA").message,
            OnDeviceReadiness().message,
        ]
        for message in messages {
            let text = OnDeviceReadiness.linked(message)
            XCTAssertEqual(String(text.characters), message, "not a word is different")
            let links = text.runs.filter { $0.link != nil }
            XCTAssertEqual(links.count, 1)
            let link = try XCTUnwrap(links.first)
            XCTAssertEqual(String(text[link.range].characters), "System Settings ▸ Siri")
            XCTAssertEqual(link.link?.scheme, "x-apple.systempreferences")
        }
        XCTAssertNil(OnDeviceReadiness.linked("Describing…").runs.first { $0.link != nil })
    }

    /// This only reads, and must never fail, whatever this Mac is set to.
    func testReadingItFromThisMac() {
        XCTAssertFalse(OnDeviceReadiness.now().message.isEmpty)
    }
}
