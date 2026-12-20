import BlazeMacFfi
import SwiftUI

/// The app and both menus share the same fixed destinations. Resolve them
/// lazily so opening a photo never needs to load the guide.
enum Documentation {
    private static let links = documentation_links()
    static let pdf = URL(string: links.pdf.toString())!
    static let video = URL(string: links.video.toString())!
    static let bluRay = URL(string: links.blu_ray.toString())!
    enum Guide: UInt8 {
        case pdf = 1, video, bluRay

        @ViewBuilder var link: some View {
            switch self {
            case .pdf: Link("Read a PDF ↗", destination: Documentation.pdf)
            case .video: Link("Play a Video ↗", destination: Documentation.video)
            case .bluRay: Link("Play a Blu-ray Folder ↗", destination: Documentation.bluRay)
            }
        }
    }
    static let index = URL(string: links.index.toString())!
    static let exportMetadata = URL(string: links.export_metadata.toString())!
    static let filePicker = URL(string: links.file_picker.toString())!
    static let text = URL(string: links.text.toString())!
    static let subtitles = URL(string: links.subtitles.toString())!
}

/// A compact link for rows where the setting already names the subject.
struct GuideLink: View {
    let title: String
    let destination: URL

    var body: some View {
        Link(destination: destination) {
            Image(systemName: "questionmark.circle")
                .frame(width: 20, height: 20)
        }
        .buttonStyle(.plain)
        .foregroundStyle(.secondary)
        .accessibilityLabel(title)
        .help("\(title) (opens in browser)")
    }
}
