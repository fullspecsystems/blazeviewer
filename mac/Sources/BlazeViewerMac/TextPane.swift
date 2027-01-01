// The Text tab of the settings (task #173): how text files look.

import AppKit
import SwiftUI

/// What somebody has chosen for texts. 0 is automatic, 1 always and 2 never.
struct TextLook: Equatable {
    /// Nothing: the system's own.
    var font = ""
    var size = 13.0
    var lineNumbers = 0
    var wrap = 0
    var ligatures = true
    /// Code and data in folders: by what most of them is, always or never.
    var code = 0
}

struct TextPane: View {
    let text: TextFileCore
    @State private var look = TextLook()
    @State private var loaded = false
    /// How ANSI art is drawn (task #173): 0 automatic, 1 a DOS screen, 2 square pixels. It's about pictures, so it goes its own way to the core.
    @State private var ansiLook = 0
    @State private var fonts: [String] = []

    var body: some View {
        Form {
            Section("Font") {
                Picker("Font", selection: $look.font) {
                    Text("System monospace").tag("")
                    Divider()
                    // One that's gone stays chosen, and is there again when somebody installs it.
                    ForEach(fonts.contains(look.font) || look.font.isEmpty ? fonts : [look.font] + fonts, id: \.self) { Text($0).tag($0) }
                }
                LabeledContent("Size") {
                    HStack(spacing: 8) {
                        Slider(value: Binding(get: { look.size }, set: { look.size = $0.rounded() }), in: 8...40)
                        Text("\(Int(look.size)) pt").monospacedDigit().frame(width: 42, alignment: .trailing)
                    }
                }
                Toggle(isOn: $look.ligatures) {
                    Text("Ligatures")
                    Text("Draw pairs such as -> as one sign, if the font has them.")
                }
                sample
            }
            Section {
                fits("Line numbers", "Automatic leaves them out for documents of fewer than 100 lines.", $look.lineNumbers)
                fits("Wrap lines", "Automatic wraps documents, and not code or data.", $look.wrap)
            } header: {
                Text("Lines")
            } footer: {
                // The owner asked how the two go together (2027-01-01).
                Text("View > Text has both as well, and changes them only until you quit Blaze.")
            }
            Section("Folders") {
                fits(
                    "Show code and data", "Automatic shows them in folders that are mostly text, and not among photos.",
                    $look.code)
            }
            Section("ANSI Art") {
                Picker(selection: $ansiLook) {
                    Text("Automatic").tag(0)
                    Text("DOS screen").tag(1)
                    Text("Square pixels").tag(2)
                } label: {
                    Text("Look")
                    Text("Automatic goes by what the file says, and by its year if it says nothing. A DOS screen has wider letters and taller pixels.")
                }
                .pickerStyle(.menu)
            }
        }
        .formStyle(.grouped)
        .onAppear {
            look = text.look
            ansiLook = Int(text.core.ansi_art_look())
            loaded = true
        }
        // ⌘+ and ⌘− change the size as well, in the viewer behind this window.
        .onReceive(NotificationCenter.default.publisher(for: NSWindow.didBecomeKeyNotification)) { _ in look = text.look }
        .onChange(of: look) { _, new in if loaded, new != text.look { text.look = new } }
        // The pieces in the viewer behind this window are drawn anew at once.
        .onChange(of: ansiLook) { _, new in
            guard loaded, new != Int(text.core.ansi_art_look()) else { return }
            text.core.set_ansi_art_look(UInt8(new))
            text.moved()
        }
        .task { fonts = await TextFonts.all() }
    }

    private func fits(_ title: String, _ note: String, _ choice: Binding<Int>) -> some View {
        Picker(selection: choice) {
            Text("Automatic").tag(0)
            Text("Always").tag(1)
            Text("Never").tag(2)
        } label: {
            Text(title)
            Text(note)
        }
        .pickerStyle(.menu)
    }

    private var sample: some View {
        Text(verbatim: "if size != 0 { a -> b } // 0O 1lI")
            .font(Font(TextStyle.font(look.font, size: look.size, ligatures: look.ligatures)))
            .lineLimit(1)
            .frame(maxWidth: .infinity, minHeight: 52, maxHeight: 52)
            .accessibilityHidden(true)
    }
}

/// The installed fonts whose letters are all equally wide.
enum TextFonts {
    @MainActor private static var found: [String]?

    /// Looks at every font, so that's done beside the app, and once.
    @MainActor static func all() async -> [String] {
        if let found { return found }
        let all = await Task.detached(priority: .userInitiated) { look() }.value
        found = all
        return all
    }

    nonisolated static func look() -> [String] {
        let names = CTFontManagerCopyAvailableFontFamilyNames() as? [String] ?? []
        return names.filter { !$0.hasPrefix(".") && isEven($0) }.sorted { $0.localizedStandardCompare($1) == .orderedAscending }
    }

    /// Not every one says so about itself. A narrow letter and a wide one, with a sign, tell.
    nonisolated static func isEven(_ family: String) -> Bool {
        let font = CTFontCreateWithName(family as CFString, 20, nil)
        var letters = Array("iWm.0".utf16), glyphs = [CGGlyph](repeating: 0, count: 5)
        guard CTFontGetGlyphsForCharacters(font, &letters, &glyphs, 5) else { return false }
        var widths = [CGSize](repeating: .zero, count: 5)
        CTFontGetAdvancesForGlyphs(font, .horizontal, glyphs, &widths, 5)
        return widths.allSatisfy { $0.width > 0 && abs($0.width - widths[0].width) < 0.01 }
    }
}
