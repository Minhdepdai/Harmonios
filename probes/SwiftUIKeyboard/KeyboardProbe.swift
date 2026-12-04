import SwiftUI

@main
struct KeyboardProbe: App {
    var body: some Scene {
        WindowGroup { KeyboardProbeView() }
    }
}

struct KeyboardProbeView: View {
    @State private var text = ""
    @State private var otherText = ""
    @State private var submits = 0

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            Text("Keyboard Probe").font(.largeTitle)
            Text("Mirror: \(text)")
            Text("Other: \(otherText)")
            Text("Submits: \(submits)")
            Spacer()
            TextField("Type here", text: $text)
                .onSubmit { submits += 1 }
                .textFieldStyle(.roundedBorder)
            TextField("Second field", text: $otherText)
                .textFieldStyle(.roundedBorder)
            HStack {
                Button("Set sample") { text = "sample" }
                Button("Clear") { text = "" }
            }
        }
        .onChange(of: text) { _, value in NSLog("KeyboardProbe state changed length=%d", value.utf16.count) }
        .padding(24)
    }
}
