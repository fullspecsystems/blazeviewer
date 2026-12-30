import AppKit
import SwiftUI

/// Rename for the file on screen (task #369): its name, with the part before the ending selected, as in a row of Browse. For when Browse is closed, or the
/// photo has the keys (the owner, 2026-12-29).
struct FileNameSheetView: View {
    let model: CoreModel
    @State private var name: String
    @State private var refused = ""

    init(model: CoreModel) {
        self.model = model
        _name = State(initialValue: model.fileToName)
    }

    /// Why it can't be this name: while it's typed, and what the core said when it was asked for.
    private var trouble: String { refused.isEmpty ? model.browse.trouble(with: name) ?? "" : refused }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Rename").font(.headline)
            FileNameField(name: $name, submit: rename)
            // It keeps its place while there's nothing to say.
            Text(trouble.isEmpty ? " " : trouble)
                .font(.callout)
                .foregroundStyle(.orange)
                .lineLimit(2)
                .fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer()
                Button("Cancel") { model.userDismissedSheet() }.keyboardShortcut(.cancelAction)
                Button("Rename", action: rename)
                    .keyboardShortcut(.defaultAction)
                    .disabled(!trouble.isEmpty)
            }
        }
        .padding(20)
        .frame(width: 420)
        .onChange(of: name) { refused = "" }
    }

    private func rename() {
        guard trouble.isEmpty else { return }
        refused = model.nameFile(name) ?? ""
    }
}

/// SwiftUI's own field can't have only the name without its ending selected on macOS 14.
private struct FileNameField: NSViewRepresentable {
    @Binding var name: String
    let submit: () -> Void

    func makeNSView(context: Context) -> NSTextField {
        let field = Field(string: name)
        field.delegate = context.coordinator
        field.usesSingleLineMode = true
        field.cell?.isScrollable = true
        field.setAccessibilityLabel("Name")
        field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        return field
    }

    func updateNSView(_ field: NSTextField, context: Context) {
        context.coordinator.parent = self
        if field.stringValue != name { field.stringValue = name }
    }

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    /// It has the keys as soon as it's there.
    private final class Field: NSTextField {
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window else { return }
            window.initialFirstResponder = self
            DispatchQueue.main.async { [weak self] in
                guard let self, let window = self.window, self.currentEditor() == nil, window.makeFirstResponder(self) else { return }
                self.currentEditor()?.selectedRange = BrowseRename.stem(of: self.stringValue, isFolder: false)
            }
        }
    }

    final class Coordinator: NSObject, NSTextFieldDelegate {
        var parent: FileNameField
        init(_ parent: FileNameField) { self.parent = parent }

        func controlTextDidChange(_ note: Notification) {
            if let field = note.object as? NSTextField { parent.name = field.stringValue }
        }

        func control(_ control: NSControl, textView: NSTextView, doCommandBy command: Selector) -> Bool {
            guard command == #selector(NSResponder.insertNewline(_:)) else { return false }
            if NSApp.currentEvent?.isARepeat != true { parent.submit() }
            return true
        }
    }
}
