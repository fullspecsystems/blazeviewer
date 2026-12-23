import SwiftUI

/// Settings > Quick Sort. Folders and a photo library are two kinds of places, and the same keys do
/// something else in each. Here someone sets up both. While browsing there's nothing to switch: the
/// keys follow what's open.
struct QuickSortTabs: View {
    let model: CoreModel
    @State private var library = false

    var body: some View {
        if model.libraryChangesOffered {
            VStack(spacing: 0) {
                Picker("Keys for", selection: $library) {
                    Text("Folders").tag(false)
                    Text("Photos Library").tag(true)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .fixedSize()
                .padding(.top, 14)
                if library { AlbumKeysPane(model: model) } else { QuickSortPane(model: model) }
            }
            .onAppear { library = model.canChangeLibrary }
        } else {
            QuickSortPane(model: model)
        }
    }
}

/// The album each number key adds to.
private struct AlbumKeysPane: View {
    let model: CoreModel
    @State private var slots: [CoreModel.AlbumSlotItem] = []
    @State private var choosing: CoreModel.AlbumSlotItem?
    @State private var confirmingClear = false
    /// The names of albums made here, until the library lists them.
    @State private var made: [Int: String] = [:]

    var body: some View {
        Form {
            Section {
                VStack(alignment: .leading, spacing: 3) {
                    Text("Press a key while viewing a photo in the Photos library to add it to that album.")
                    Text("The photo stays where it is, and Undo takes it out again.")
                }
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
                if !model.canChangeLibrary {
                    LabeledContent("Open the library to choose albums.") {
                        Button("Open Photos Library") { model.menuAction("open_library") }
                    }
                }
            }
            Section("Albums") {
                ForEach(slots) { row($0) }
            }
            Section {
                if confirmingClear {
                    HStack {
                        Text("Clear the albums of all keys?").foregroundStyle(.secondary)
                        Spacer()
                        Button("Cancel") { confirmingClear = false }
                        Button("Clear All", role: .destructive) {
                            model.clearAlbumSlots()
                            confirmingClear = false
                            reload()
                        }
                    }
                } else {
                    Button("Clear All Albums…") { confirmingClear = true }
                        .frame(maxWidth: .infinity, alignment: .center)
                        .disabled(!slots.contains { $0.taken })
                }
            } footer: {
                Text("This only clears the keys. Your albums stay as they are.")
                    .font(.caption)
                    .foregroundStyle(.tertiary)
            }
        }
        .formStyle(.grouped)
        .onAppear {
            model.watchesAlbumKeys = true
            reload()
        }
        .onDisappear { model.watchesAlbumKeys = false }
        .onChange(of: model.canChangeLibrary) { reload() }
        .onChange(of: model.albumKeyNews) { reload() }
        .sheet(item: $choosing) { slot in
            AlbumPicker(
                title: "Album for the Key", key: slot.chord, action: "Choose",
                choices: model.readAlbumChoices(),
                choose: { album in
                    model.setAlbumSlot(slot.index, album)
                    choosing = nil
                    reload()
                },
                create: { name in
                    made[slot.index] = name
                    model.newAlbum(forKey: slot.index, name)
                    choosing = nil
                },
                cancel: { choosing = nil })
        }
    }

    private func row(_ slot: CoreModel.AlbumSlotItem) -> some View {
        HStack(spacing: 10) {
            // As in the folders' tab.
            Text(slot.chord.isEmpty ? "—" : slot.chord)
                .font(.system(.body, design: .rounded).weight(.medium))
                .foregroundStyle(slot.chord.isEmpty ? .tertiary : .primary)
                .frame(width: 34, alignment: .leading)
            Text(name(slot))
                .foregroundStyle(slot.title.isEmpty ? .secondary : .primary)
                .lineLimit(1)
                .truncationMode(.middle)
            Spacer(minLength: 8)
            Button("Choose…") { choosing = slot }
                .controlSize(.small)
                .disabled(!model.canChangeLibrary)
                .accessibilityLabel("Choose the album for \(slot.chord)")
            Button {
                model.setAlbumSlot(slot.index, "")
                reload()
            } label: {
                Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary)
            }
            .buttonStyle(.plain)
            .opacity(slot.taken ? 1 : 0)
            .disabled(!slot.taken)
            .accessibilityLabel("Clear \(slot.chord)")
        }
    }

    private func name(_ slot: CoreModel.AlbumSlotItem) -> String {
        if !slot.title.isEmpty { return slot.title }
        guard slot.taken else { return "No album" }
        if let name = made[slot.index] { return name }
        // An id without a name: the library isn't open, or the album is gone.
        return model.canChangeLibrary ? "This album is gone" : "An album"
    }

    private func reload() {
        slots = model.albumSlots()
    }
}
