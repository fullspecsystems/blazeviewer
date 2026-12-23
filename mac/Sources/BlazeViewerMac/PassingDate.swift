import AppKit
import SwiftUI

/// How the dates going by are written (Settings, tasks #268 and #273). Every part of a date has the
/// same place and width in all of them, so only what changes seems to move.
struct PassingDateFormat: Equatable {
    /// The numbers are the ones in the settings form.
    enum Style: Int, CaseIterable {
        case off, system, iso, monthFirst, dayFirst
    }

    /// A date in up to three pieces. Only the name of a month is wider or narrower than the next.
    struct Written: Equatable {
        var before = ""
        var month = ""
        var after = ""
        /// "14:05", or "\u{2007}2:05" with AM or PM.
        var time = ""
        var half = ""
        /// Otherwise it's the last photo's, which only holds the place.
        var isKnown = true

        var text: String { before + month + after }
    }

    private enum Part: Equatable {
        case year, month, name, day, dayWithoutZero
        case mark(String)
    }

    static let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    static let halves = ["AM", "PM"]

    private let parts: [Part]
    private let wholeDay: Bool

    /// `date` and `time` are the system's own short patterns, such as "M/d/yy" and "h:mm a".
    init(_ style: Style, date: String, time: String) {
        let iso: [Part] = [.year, .mark("-"), .month, .mark("-"), .day]
        parts =
            switch style {
            case .off, .iso: iso
            case .system: Self.read(date) ?? iso
            case .monthFirst: [.name, .mark(" "), .dayWithoutZero, .mark(", "), .year]
            case .dayFirst: [.dayWithoutZero, .mark(" "), .name, .mark(" "), .year]
            }
        wholeDay = !time.contains("a") && !time.contains("h")
    }

    /// As this Mac is set right now, including a format someone made up in System Settings.
    init(_ style: Style) {
        let formatter = DateFormatter()
        formatter.dateStyle = .short
        formatter.timeStyle = .none
        let date = formatter.dateFormat ?? ""
        formatter.dateStyle = .none
        formatter.timeStyle = .short
        self.init(style, date: date, time: formatter.dateFormat ?? "")
    }

    /// The order and the marks of a pattern. Years always have four digits here, and months and days
    /// two, or they'd take less room now and then. `nil` when it isn't one year, month and day.
    private static func read(_ pattern: String) -> [Part]? {
        var parts: [Part] = []
        var mark = ""
        var quoted = false
        var last: Character?
        for c in pattern {
            defer { last = c }
            if c == "'" { quoted.toggle() }
            if quoted || c == "'" { continue }
            guard c.isASCII, c.isLetter else {
                // Arabic patterns have invisible marks for the direction.
                if c != "\u{200E}" && c != "\u{200F}" { mark.append(c) }
                continue
            }
            if c == last {
                // Three letters are a name.
                if c == "M" || c == "L", pattern.contains(String(repeating: c, count: 3)) {
                    parts[parts.count - 1] = .name
                }
                continue
            }
            let part: Part
            switch c {
            case "y", "u": part = .year
            case "M", "L": part = .month
            case "d": part = .day
            default: continue
            }
            if !parts.isEmpty { parts.append(.mark(mark)) }
            mark = ""
            parts.append(part)
        }
        // "04.08.2019.", but not what goes with a word that was left out.
        let end = String(mark.prefix { !$0.isWhitespace })
        if !end.isEmpty { parts.append(.mark(end)) }
        let count = { (wanted: [Part]) in parts.filter(wanted.contains).count }
        guard count([.year]) == 1, count([.month, .name]) == 1, count([.day]) == 1 else {
            return nil
        }
        return parts
    }

    /// `stamp` is what the core says: "2019-08-24 14:05".
    func write(_ stamp: String) -> Written? {
        let numbers = stamp.split { !$0.isNumber }.map(String.init)
        guard numbers.count == 5, let month = Int(numbers[1]), let hour = Int(numbers[3]),
            Self.months.indices.contains(month - 1)
        else { return nil }
        var written = Written()
        var text = ""
        for part in parts {
            switch part {
            case .year: text += numbers[0]
            case .month: text += numbers[1]
            case .day: text += numbers[2]
            case .dayWithoutZero: text += Self.padded(numbers[2])
            case .mark(let mark): text += mark
            case .name:
                written.before = text
                written.month = Self.months[month - 1]
                text = ""
            }
        }
        if written.month.isEmpty { written.before = text } else { written.after = text }
        if wholeDay {
            written.time = "\(numbers[3]):\(numbers[4])"
        } else {
            let twelve = String((hour + 11) % 12 + 1)
            written.time = "\(Self.padded("0\(twelve)".suffix(2).description)):\(numbers[4])"
            written.half = Self.halves[hour / 12]
        }
        return written
    }

    /// A space as wide as a digit in place of a zero in front.
    private static func padded(_ two: String) -> String {
        two.hasPrefix("0") ? "\u{2007}" + two.dropFirst() : two
    }

    /// For the list in Settings.
    var example: String { write("2019-08-24 14:05")?.text ?? "" }
}

/// The date of the photo going by, and the time under it. It's a view of its own because it changes
/// with every photo, and nothing else in the window should be laid out again for that.
struct DatePassingView: View {
    let model: CoreModel

    static let dateFont = font(.title2, .medium)
    static let timeFont = font(.callout, .regular)
    private static let monthWidth = widest(PassingDateFormat.months, dateFont)
    private static let halfWidth = widest(PassingDateFormat.halves, timeFont)

    private static func font(_ style: NSFont.TextStyle, _ weight: NSFont.Weight) -> NSFont {
        let size = NSFont.preferredFont(forTextStyle: style).pointSize
        return .monospacedDigitSystemFont(ofSize: size, weight: weight)
    }

    static func width(_ text: String, _ font: NSFont) -> CGFloat {
        (text as NSString).size(withAttributes: [.font: font]).width
    }

    private static func widest(_ texts: [String], _ font: NSFont) -> CGFloat {
        texts.map { width($0, font) }.max()?.rounded(.up) ?? 0
    }

    var body: some View {
        let date = model.datePassing
        VStack(spacing: 0) {
            HStack(spacing: 0) {
                if !date.before.isEmpty { Text(date.before) }
                if !date.month.isEmpty {
                    Text(date.month)
                        .frame(width: Self.monthWidth, alignment: date.before.isEmpty ? .trailing : .center)
                }
                if !date.after.isEmpty { Text(date.after) }
            }
            .font(Font(Self.dateFont))
            .foregroundStyle(.primary)
            HStack(spacing: 3) {
                Text(date.time)
                if !date.half.isEmpty {
                    Text(date.half).frame(width: Self.halfWidth, alignment: .leading)
                }
            }
            .font(Font(Self.timeFont))
            .foregroundStyle(.secondary)
        }
        .opacity(date.isKnown ? 1 : 0)
        .lineLimit(1)
        .fixedSize()
        .padding(.horizontal, 14)
        .padding(.vertical, 6)
        .panelBackground(cornerRadius: PanelMetrics.cornerRadius, opacity: model.panelOpacity)
        // Far too fast to be read out.
        .accessibilityHidden(true)
    }
}
