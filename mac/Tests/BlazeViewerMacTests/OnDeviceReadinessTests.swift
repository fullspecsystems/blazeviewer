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

    /// This only reads, and must never fail, whatever this Mac is set to.
    func testReadingItFromThisMac() {
        XCTAssertFalse(OnDeviceReadiness.now().message.isEmpty)
    }
}
