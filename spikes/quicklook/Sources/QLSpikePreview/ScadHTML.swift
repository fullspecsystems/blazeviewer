// OpenSCAD source as a highlighted HTML page for Quick Look (owner, 2026-12-10: the code is a
// big improvement over the generic card). The extension shows a design's code and never runs it;
// nothing here reaches the Rust core. Light and dark follow the system; the page loads nothing
// (a CSP of default-src 'none'), and every byte of the file is escaped.
import CoreGraphics
import Foundation
import UniformTypeIdentifiers

enum ScadHTML {
    /// Source past this is cut, with a note: designs are small, and the cap bounds the page.
    static let maxBytes = 512 << 10

    /// Whether the file is typed as `.scad` source. OpenSCAD declares no UTI, so this is the
    /// dynamic type LaunchServices derives from the extension (or a real one, if it ever ships).
    static func isScad(_ url: URL) -> Bool {
        guard let type = (try? url.resourceValues(forKeys: [.contentTypeKey]))?.contentType,
              let scad = UTType(filenameExtension: "scad")
        else { return false }
        return type.conforms(to: scad)
    }

    static let keywords: Set<String> = [
        "module", "function", "if", "else", "for", "let", "each", "include", "use",
        "intersection_for", "assert", "echo", "true", "false", "undef",
    ]
    static let builtins: Set<String> = [
        // modules
        "cube", "sphere", "cylinder", "polyhedron", "square", "circle", "polygon", "text", "import",
        "surface", "translate", "rotate", "scale", "resize", "mirror", "multmatrix", "color",
        "offset", "hull", "minkowski", "union", "difference", "intersection", "linear_extrude",
        "rotate_extrude", "projection", "render", "children", "roof",
        // functions
        "abs", "sign", "sin", "cos", "tan", "acos", "asin", "atan", "atan2", "floor", "round",
        "ceil", "ln", "len", "log", "pow", "sqrt", "exp", "min", "max", "norm", "cross", "concat",
        "lookup", "str", "chr", "ord", "search", "version", "version_num", "parent_module",
        "is_undef", "is_bool", "is_num", "is_string", "is_list", "is_function", "rands",
    ]

    /// The page and the size Quick Look should open it at, in points.
    static func page(_ source: Data) -> (html: Data, size: CGSize) {
        var text = String(decoding: source.prefix(maxBytes), as: UTF8.self)
            .replacingOccurrences(of: "\r\n", with: "\n")
        if text.hasSuffix("\n") { text.removeLast() }  // the file's final newline isn't a line
        let truncated = source.count > maxBytes
        var body = highlight(text)
        if truncated {
            text += "\n\n"
            body += "\n\n<span class=c>// Preview cut at \(maxBytes >> 10) KB. Open the file to see the rest.</span>"
        }
        let lines = body.components(separatedBy: "\n")
        let numbered = lines.map { "<span class=n></span>" + $0 }.joined(separator: "\n")
        let digits = max(2, String(lines.count).count)
        let longest = text.split(separator: "\n", omittingEmptySubsequences: false)
            .reduce(0) { max($0, $1.count) }
        let size = CGSize(
            width: min(max(Double(longest + digits) * 7.9 + 90, 520), 1100),
            height: min(max(Double(lines.count) * 18.9 + 36, 240), 900))
        let html = """
            <!doctype html><html><head><meta charset="utf-8">
            <meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'">
            <style>
            :root{color-scheme:light dark}
            html,body{margin:0;background:#fff;color:#1d1d1f}
            pre{margin:0;padding:14px 18px;font:13px/1.45 ui-monospace,"SF Mono",Menlo,monospace;tab-size:4;white-space:pre;counter-reset:l}
            .n::before{counter-increment:l;content:counter(l);display:inline-block;width:\(digits)ch;margin-right:1.6em;text-align:right;color:#a3a3a8;font-style:normal;font-weight:normal}
            .c{color:#5d6c79;font-style:italic}.s{color:#c41a16}.m{color:#1c00cf}.k{color:#9b2393;font-weight:600}.b{color:#326d74}.v{color:#9c5a00}
            @media (prefers-color-scheme:dark){html,body{background:#1e1e1e;color:#e2e2e6}.n::before{color:#5f5f66}.c{color:#7f8c98}.s{color:#fc6a5d}.m{color:#d0bf69}.k{color:#fc5fa3}.b{color:#67b7a4}.v{color:#fd8f3f}}
            </style></head><body><pre>\(numbered)</pre></body></html>
            """
        return (Data(html.utf8), size)
    }

    /// Escaped HTML with a span per token: c comment, s string or include path, m number,
    /// k keyword, b built-in module or function, v special variable ($fn…).
    static func highlight(_ text: String) -> String {
        let s = Array(text.unicodeScalars)
        let n = s.count
        var out = ""
        out.reserveCapacity(text.utf8.count * 2)
        var plain = String.UnicodeScalarView()

        func escaped(_ chars: some Sequence<Unicode.Scalar>) -> String {
            var r = ""
            for c in chars {
                switch c {
                case "&": r += "&amp;"
                case "<": r += "&lt;"
                case ">": r += "&gt;"
                default: r.unicodeScalars.append(c)
                }
            }
            return r
        }
        func flush() {
            if !plain.isEmpty { out += escaped(plain); plain.removeAll() }
        }
        func emit(_ cls: String?, _ range: Range<Int>) {
            guard let cls else { plain.append(contentsOf: s[range]); return }
            flush()
            out += "<span class=\(cls)>" + escaped(s[range]) + "</span>"
        }
        func digit(_ c: Unicode.Scalar) -> Bool { c.value >= 48 && c.value <= 57 }
        func identStart(_ c: Unicode.Scalar) -> Bool {
            (c.value >= 65 && c.value <= 90) || (c.value >= 97 && c.value <= 122) || c == "_" || c == "$"
        }

        var i = 0
        var expectPath = false  // after `include` / `use`, `<…>` is a path, not an operator
        while i < n {
            let c = s[i]
            var j = i + 1
            if c == "/", j < n, s[j] == "/" {
                while j < n, s[j] != "\n" { j += 1 }
                emit("c", i..<j)
            } else if c == "/", j < n, s[j] == "*" {
                j += 1
                while j + 1 < n, !(s[j] == "*" && s[j + 1] == "/") { j += 1 }
                j = min(j + 2, n)
                emit("c", i..<j)
            } else if c == "\"" {
                while j < n, s[j] != "\"" { j += s[j] == "\\" ? 2 : 1 }
                j = min(j + 1, n)
                emit("s", i..<j)
            } else if c == "<", expectPath {
                while j < n, s[j] != ">", s[j] != "\n" { j += 1 }
                if j < n, s[j] == ">" { j += 1 }
                emit("s", i..<j)
                expectPath = false
            } else if digit(c) || (c == "." && j < n && digit(s[j])) {
                while j < n, digit(s[j]) || s[j] == "." { j += 1 }
                if j < n, s[j] == "e" || s[j] == "E" {
                    var k = j + 1
                    if k < n, s[k] == "+" || s[k] == "-" { k += 1 }
                    if k < n, digit(s[k]) {
                        j = k
                        while j < n, digit(s[j]) { j += 1 }
                    }
                }
                emit("m", i..<j)
            } else if identStart(c) {
                while j < n, identStart(s[j]) || digit(s[j]) { j += 1 }
                var word = ""
                word.unicodeScalars.append(contentsOf: s[i..<j])
                expectPath = word == "include" || word == "use"
                let cls = c == "$" ? "v" : keywords.contains(word) ? "k" : builtins.contains(word) ? "b" : nil
                emit(cls, i..<j)
            } else {
                if !c.properties.isWhitespace { expectPath = false }
                emit(nil, i..<j)
            }
            i = j
        }
        flush()
        return out
    }
}
