import SwiftUI
import Foundation

@main
struct SwiftUIBlueApp: App {
    var body: some Scene {
        WindowGroup {
            Color.blue
                .onAppear {
                    fputs("HarmoniosSwiftUI Color.blue onAppear\n", stderr)
                }
        }
    }
}
