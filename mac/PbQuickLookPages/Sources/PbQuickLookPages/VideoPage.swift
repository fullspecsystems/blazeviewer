// A video's Quick Look page (task #172): its poster frame above the facts Blaze's Details panel
// shows (duration, size, codec, frame rate, the audio and subtitle tracks), for the containers
// macOS can't play (MKV, WebM, most AVI, WMV). The poster is a reply attachment (`cid:poster`),
// never a file; the facts come from the core as `pb_preview_video_facts` lines. Every value is
// escaped, and the page may load nothing but its attachment.
import CoreGraphics
import Foundation

public enum VideoPage {
    public enum Row: Equatable, Sendable {
        case heading(String)
        case pair(String, String)
    }

    /// Parse the core's facts: `H\t<heading>` or `P\t<label>\t<value>` per line. Anything else is
    /// dropped.
    public static func rows(_ facts: String) -> [Row] {
        facts.split(separator: "\n", omittingEmptySubsequences: true).compactMap { line in
            let parts = line.split(separator: "\t", omittingEmptySubsequences: false).map(String.init)
            switch (parts.first, parts.count) {
            case ("H", 2): return .heading(parts[1])
            case ("P", 3): return .pair(parts[1], parts[2])
            default: return nil
            }
        }
    }

    /// How wide the page opens: the poster's width, at most this many points.
    static let width: CGFloat = 800

    /// The size Quick Look should open the page at, in points.
    public static func contentSize(posterSize: CGSize, rowCount: Int) -> CGSize {
        let tableHeight = CGFloat(rowCount) * 22 + 32
        guard posterSize.width > 0, posterSize.height > 0 else {
            return CGSize(width: 560, height: min(max(tableHeight, 160), 900))
        }
        let posterHeight = width * posterSize.height / posterSize.width
        return CGSize(width: width, height: min(posterHeight + tableHeight, 900))
    }

    public static func html(rows: [Row], hasPoster: Bool, posterSize: CGSize) -> Data {
        var body = ""
        if hasPoster {
            body += "<img src=\"cid:poster\" alt=\"\">"
        }
        if !rows.isEmpty {
            body += "<table>"
            for row in rows {
                switch row {
                case .heading(let h):
                    body += "<tr><th colspan=2>\(escape(h))</th></tr>"
                case .pair(let l, let v):
                    body += "<tr><td class=l>\(escape(l))</td><td>\(escape(v))</td></tr>"
                }
            }
            body += "</table>"
        }
        let html = """
            <!doctype html><html><head><meta charset="utf-8">
            <meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src cid:; style-src 'unsafe-inline'">
            <style>
            :root{color-scheme:light dark}
            html,body{margin:0;background:#fff;color:#1d1d1f;font:13px/1.4 -apple-system,system-ui,sans-serif}
            img{display:block;width:100%;height:auto;background:#000}
            table{border-collapse:collapse;margin:10px 16px 14px;width:calc(100% - 32px)}
            td,th{padding:2px 8px 2px 0;vertical-align:top;text-align:left}
            th{padding-top:10px;font-weight:600}
            td.l{color:#6e6e73;white-space:nowrap;width:1%}
            @media (prefers-color-scheme:dark){html,body{background:#1e1e1e;color:#e2e2e6}td.l{color:#98989d}}
            </style></head><body>\(body)</body></html>
            """
        return Data(html.utf8)
    }

    static func escape(_ s: String) -> String {
        var r = ""
        r.reserveCapacity(s.count)
        for c in s {
            switch c {
            case "&": r += "&amp;"
            case "<": r += "&lt;"
            case ">": r += "&gt;"
            case "\"": r += "&quot;"
            default: r.append(c)
            }
        }
        return r
    }
}
