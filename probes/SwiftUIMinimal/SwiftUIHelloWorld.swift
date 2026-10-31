import SwiftUI
import Foundation

@main
struct SwiftUIHelloWorldApp: App {
    var body: some Scene {
        WindowGroup {
            Color.red
                .onAppear {
                    fputs("HarmoniosSwiftUI Color.red onAppear\n", stderr)
                }
        }
    }
}
