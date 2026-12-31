import SwiftUI

/// What's about to be deleted for good, in the question about it (task #412): with Blaze open for days, somebody may have forgotten what they threw away first.
struct TrashedLine: Identifiable, Equatable {
    let id: Int
    let name: String, folder: String, size: String
    let when: Date

    /// The core's text: a line for each, with its parts between these.
    static func all(_ text: String) -> [TrashedLine] {
        text.split(separator: "\u{1e}").enumerated().compactMap { n, line in
            let part = line.split(separator: "\u{1f}", omittingEmptySubsequences: false).map(String.init)
            guard part.count == 4, let seconds = Double(part[3]) else { return nil }
            return TrashedLine(id: n, name: part[0], folder: part[1], size: part[2], when: Date(timeIntervalSince1970: seconds))
        }
    }

    /// The time for today, and the day as well for the days before.
    static func words(_ when: Date, now: Date = .now, calendar: Calendar = .current) -> String {
        let time = when.formatted(date: .omitted, time: .shortened)
        let days = calendar.dateComponents([.day], from: calendar.startOfDay(for: when), to: calendar.startOfDay(for: now)).day ?? 0
        switch days {
        case ...0: return time
        case 1: return "Yesterday, \(time)"
        case 2...6: return "\(when.formatted(.dateTime.weekday(.wide))), \(time)"
        default: return "\(when.formatted(.dateTime.month(.abbreviated).day())), \(time)"
        }
    }
}

struct TrashedList: View {
    let lines: [TrashedLine]
    static let width: CGFloat = 388
    private static let row: CGFloat = 36

    /// Up to six and a half of them: half a row says that there are more.
    static func height(_ count: Int) -> CGFloat { min(CGFloat(count), 6.5) * row + 2 }

    var body: some View {
        ScrollView {
            LazyVStack(spacing: 0) {
                ForEach(lines) { line in
                    HStack(spacing: 12) {
                        VStack(alignment: .leading, spacing: 1) {
                            Text(line.name).truncationMode(.middle)
                            Text(line.folder).font(.caption).foregroundStyle(.secondary).truncationMode(.middle)
                        }
                        Spacer(minLength: 0)
                        VStack(alignment: .trailing, spacing: 1) {
                            Text(TrashedLine.words(line.when))
                            Text(line.size).font(.caption)
                        }
                        .foregroundStyle(.secondary)
                        .layoutPriority(1)
                    }
                    .lineLimit(1)
                    .font(.callout)
                    .padding(.horizontal, 10)
                    .frame(height: Self.row)
                    .background(line.id.isMultiple(of: 2) ? AnyShapeStyle(.clear) : AnyShapeStyle(.quaternary.opacity(0.5)))
                    .accessibilityElement(children: .combine)
                }
            }
        }
        .frame(width: Self.width, height: Self.height(lines.count))
        .background(.background.opacity(0.5))
        .clipShape(.rect(cornerRadius: 8))
        .overlay { RoundedRectangle(cornerRadius: 8).strokeBorder(.separator) }
    }
}
