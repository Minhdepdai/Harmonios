import SwiftUI
import Foundation

@main
struct SwiftUIHelloWorldApp: App {
    @State private var showsBlue = false

    var body: some Scene {
        WindowGroup {
            (showsBlue ? Color.blue : Color.red)
                .onAppear {
                    showsBlue = true
                    fputs("HarmoniosSwiftUI immediate blue onAppear\n", stderr)
                }
        }
    }
}
