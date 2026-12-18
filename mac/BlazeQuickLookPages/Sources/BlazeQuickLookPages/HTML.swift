// The one HTML escaper for the extension's pages (task #172). It works on Unicode scalars, not
// Swift Characters: "<" followed by a combining mark is a single Character that compares unequal
// to "<", so a Character-wise escaper lets the delimiter through. Every text a page shows is the
// file's own (source code, track titles), so every delimiter is escaped wherever it stands.
enum HTML {
    static func escape(_ s: String) -> String {
        escape(s.unicodeScalars)
    }

    static func escape(_ scalars: some Sequence<Unicode.Scalar>) -> String {
        var r = String.UnicodeScalarView()
        for c in scalars {
            switch c {
            case "&": r.append(contentsOf: "&amp;".unicodeScalars)
            case "<": r.append(contentsOf: "&lt;".unicodeScalars)
            case ">": r.append(contentsOf: "&gt;".unicodeScalars)
            case "\"": r.append(contentsOf: "&quot;".unicodeScalars)
            case "'": r.append(contentsOf: "&#39;".unicodeScalars)
            default: r.append(c)
            }
        }
        return String(r)
    }
}
