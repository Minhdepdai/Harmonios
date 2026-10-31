import SwiftUI
import Foundation

@main
struct SwiftUIHelloWorldApp: App {
    @State private var showsBlue = false

    var body: some Scene {
        WindowGroup {
            (showsBlue ? Color.blue : Color.red)
                .onAppear {
                    fputs("HarmoniosSwiftUI update onAppear\n", stderr)
                    DispatchQueue.main.asyncAfter(deadline: .now() + 2.0) {
                        showsBlue = true
                    }
                }
        }
    }
}
