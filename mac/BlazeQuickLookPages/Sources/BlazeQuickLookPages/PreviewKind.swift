// Which files the Quick Look extension takes, and how (task #172). The format numbers are the C
// ABI's (crates/blaze-mac-ffi/include/blaze_preview.h). The list is only what macOS shows nothing for:
// claiming a type Apple previews (MP4, JPEG, PBM/PGM/PPM, ZIP, STL…) would replace its preview.
import UniformTypeIdentifiers

public enum PreviewKind: Equatable, Sendable {
    /// Drawn by the core from the whole file's bytes: `blaze_preview_render(format, …)`.
    case bytes(UInt32)
    /// Drawn by the core from the file's path, reading only what it needs (a comic's first
    /// page): `blaze_preview_render_file(format, …)`.
    case path(UInt32)
    /// A video macOS can't play: its poster frame and facts as a page, or, if Apple's player can
    /// play this one after all (an MJPEG AVI), the file handed back to Quick Look as a movie.
    case video
    /// OpenSCAD source, shown highlighted. Never built.
    case scadSource

    /// Every type in Info-quicklook.plist's `QLSupportedContentTypes`, each with its kind. The
    /// `dyn.` ones are the types macOS derives for an extension no app declares (a stock Mac has
    /// none for these); the rest are declared by Blaze (imported), by apps such as Bambu Studio
    /// and IINA, or by macOS.
    static let table: [(String, PreviewKind)] = [
        ("com.autodesk.dxf", .bytes(1)),
        ("org.libreoffice.dxf-document", .bytes(1)),
        ("com.autodesk.dwg", .bytes(2)),
        ("io.3mf.3mf", .bytes(3)),
        ("com.bambulab.3mf", .bytes(3)),
        ("org.iso.step", .bytes(4)),
        ("com.bambulab.step", .bytes(4)),
        ("dyn.ah62d4rv4ge81c55m", .bytes(5)),  // .qoi
        ("dyn.ah62d4rv4ge81a5xr", .bytes(6)),  // .pnm
        ("dyn.ah62d4rv4ge81a2pr", .bytes(6)),  // .pam
        ("dyn.ah62d4rv4ge80q3u", .bytes(7)),  // .ff (farbfeld)
        ("dyn.ah62d4rv4ge80g2x4", .path(8)),  // .cbz
        ("dyn.ah62d4rv4ge80g2xw", .path(9)),  // .cbr
        ("org.matroska.mkv", .video),
        ("io.iina.mkv", .video),
        ("dyn.ah62d4rv4ge804450", .video),  // .mkv
        ("org.webmproject.webm", .video),
        ("public.avi", .video),
        ("com.microsoft.windows-media-wmv", .video),
        ("com.microsoft.advanced-systems-format", .video),
        ("dyn.ah62d4rv4ge81g25bqu", .scadSource),  // .scad
        ("com.brother.document.lbx", .bytes(11)),  // P-touch Editor's, or our imported one
    ]

    public static var claimedTypeIdentifiers: [String] { table.map(\.0) }

    /// The kind for a type identifier on the list, or `nil`.
    public init?(typeIdentifier: String) {
        guard let kind = Self.table.first(where: { $0.0 == typeIdentifier })?.1 else { return nil }
        self = kind
    }

    /// The kind for a file's type: an exact match first, then a declared type the file's type
    /// conforms to (a subtype someone declared under one of ours). Dynamic types match exactly.
    public init?(type: UTType) {
        if let k = PreviewKind(typeIdentifier: type.identifier) {
            self = k
            return
        }
        for (id, kind) in Self.table where !id.hasPrefix("dyn.") {
            if let t = UTType(id), type.conforms(to: t) {
                self = kind
                return
            }
        }
        return nil
    }
}
