import SwiftUI
import Foundation

@main
struct SwiftUIYellowApp: App {
    var body: some Scene {
        WindowGroup {
            Color.yellow
                .onAppear {
                    fputs("HarmoniosSwiftUI Color.yellow onAppear\n", stderr)
                }
        }
    }
}
