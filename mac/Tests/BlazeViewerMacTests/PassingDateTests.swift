import XCTest

@testable import BlazeViewerMac

final class PassingDateTests: XCTestCase {
    private func written(_ date: String, _ time: String = "h:mm a") -> String? {
        PassingDateFormat(.system, date: date, time: time).write("2019-08-04 14:05")?.text
    }

    /// The system's short dates of many regions, as macOS 27 gives them.
    func testTheSystemsOrderAndMarksWithFixedWidths() {
        for (pattern, text) in [
            ("M/d/yy", "08/04/2019"), ("y-MM-dd", "2019-08-04"), ("dd/MM/y", "04/08/2019"),
            ("dd.MM.yy", "04.08.2019"), ("y. M. d.", "2019. 08. 04."), ("d.M.y", "04.08.2019"),
            ("d\u{200F}/M\u{200F}/y", "04/08/2019"), ("dd.MM.y.", "04.08.2019."),
            ("d.MM.yy 'г'.", "04.08.2019"), ("d MMM y", "04 Aug 2019"), ("EEE d/M/y", "04/08/2019"),
            // Not a whole date.
            ("", "2019-08-04"), ("M/yy", "2019-08-04"), ("d/M/y d", "2019-08-04"),
        ] {
            XCTAssertEqual(written(pattern), text, pattern)
        }
    }

    func testTheTimeFollowsTheClockOfTheMac() {
        let time = { (stamp: String, pattern: String) -> [String]? in
            let date = PassingDateFormat(.iso, date: "", time: pattern).write("2019-08-24 " + stamp)
            return date.map { [$0.time, $0.half] }
        }
        XCTAssertEqual(time("14:05", "HH:mm"), ["14:05", ""])
        XCTAssertEqual(time("04:05", "H:mm"), ["04:05", ""])
        XCTAssertEqual(time("14:05", "h:mm a"), ["\u{2007}2:05", "PM"])
        XCTAssertEqual(time("00:30", "a h:mm"), ["12:30", "AM"])
        XCTAssertEqual(time("12:30", "h:mm a"), ["12:30", "PM"])
        XCTAssertNil(PassingDateFormat(.iso).write("yesterday"))
        XCTAssertNil(PassingDateFormat(.iso).write("-"), "what the core says for a photo without a date")
    }

    func testTheListInSettings() {
        let examples = [PassingDateFormat.Style.iso, .monthFirst, .dayFirst].map {
            PassingDateFormat($0).example
        }
        XCTAssertEqual(examples, ["2019-08-24", "Aug 24, 2019", "24 Aug 2019"])
        XCTAssertEqual(PassingDateFormat.Style.system.rawValue, 1)
    }

    /// The point of it all: no part of a date moves when another one changes.
    func testEverythingStaysWhereItIs() throws {
        for style in PassingDateFormat.Style.allCases {
            for (date, time) in [("M/d/yy", "h:mm a"), ("d.M.y", "HH:mm")] {
                let format = PassingDateFormat(style, date: date, time: time)
                var widths = Set<[Int]>()
                for month in 1...12 {
                    for day in [1, 9, 10, 28] {
                        for hour in [0, 9, 10, 11, 12, 13, 23] {
                            let stamp = String(format: "%d-%02d-%02d %02d:11", 1999 + month, month, day, hour)
                            let now = try XCTUnwrap(format.write(stamp))
                            let width = { (text: String, font: NSFont) in
                                Int((DatePassingView.width(text, font) * 100).rounded())
                            }
                            widths.insert([
                                width(now.before, DatePassingView.dateFont),
                                width(now.after, DatePassingView.dateFont),
                                width(now.time, DatePassingView.timeFont),
                            ])
                        }
                    }
                }
                XCTAssertEqual(widths.count, 1, "\(style) \(date) \(widths)")
            }
        }
    }
}
