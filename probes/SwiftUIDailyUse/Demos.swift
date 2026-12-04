import SwiftUI

@main
struct DemoApp: App {
    var body: some Scene {
        WindowGroup {
            #if CONTROLS
            ControlsDemo()
            #else
            NotesDemo()
            #endif
        }
    }
}

struct ControlsDemo: View {
    @Environment(\.colorScheme) private var colorScheme
    @State private var count = 0
    @State private var enabled = false

    var body: some View {
        VStack(alignment: .leading, spacing: 24) {
            Text("Controls Demo").font(.largeTitle)
            Text(colorScheme == .dark ? "Dark appearance" : "Light appearance")
            Text("Count: \(count)").font(.title2)
            Button("Add one") { count += 1 }
                .buttonStyle(.borderedProminent)
            Toggle("Highlight card", isOn: $enabled)
                .toggleStyle(.button)
            Text(enabled ? "Highlight on" : "Highlight off")
                .padding()
                .frame(maxWidth: .infinity)
                .background(enabled ? Color.green.opacity(0.25) : Color.gray.opacity(0.15),
                            in: RoundedRectangle(cornerRadius: 12))
            Spacer()
        }
        .padding(24)
    }
}

struct NotesDemo: View {
    @Environment(\.colorScheme) private var colorScheme
    @State private var draft = ""
    @State private var saved = ""
    @State private var errorMessage: String?
    @State private var canSave = false
    @FocusState private var editing: Bool

    private var noteURL: URL {
        URL.documentsDirectory.appending(path: "demo-note.txt")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            Text("Notes Demo").font(.largeTitle)
            Text(colorScheme == .dark ? "Dark appearance" : "Light appearance")
            TextField("Write a note", text: $draft)
                .textFieldStyle(.roundedBorder)
                .focused($editing)
            Button("Save note", action: save)
                .buttonStyle(.borderedProminent)
                .disabled(!canSave || draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            if let errorMessage {
                Text(errorMessage).foregroundStyle(.red)
            }
            Text(saved.isEmpty ? "No saved note" : saved)
            Spacer()
        }
        .padding(24)
        .task { load() }
    }

    private func load() {
        do {
            saved = try String(contentsOf: noteURL, encoding: .utf8)
            draft = saved
            canSave = true
        } catch let error as CocoaError where error.code == .fileReadNoSuchFile {
            canSave = true
        } catch {
            errorMessage = "Could not load the note: \(error.localizedDescription)"
        }
    }

    private func save() {
        let note = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard canSave, !note.isEmpty else { return }
        do {
            try note.write(to: noteURL, atomically: true, encoding: .utf8)
            saved = note
            errorMessage = nil
            editing = false
        } catch {
            errorMessage = "Could not save the note: \(error.localizedDescription)"
        }
    }
}

#Preview("Controls") { ControlsDemo() }
#Preview("Notes") { NotesDemo() }
