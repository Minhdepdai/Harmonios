import SwiftUI

// Scheduling diagnostic only. Never use this variant for first-frame or
// continuous-update acceptance: it deliberately stops the main RunLoop.
@main
struct SwiftUIHelloWorldApp: App {
    init() {
        DispatchQueue.main.asyncAfter(deadline: .now() + 2.0) {
            CFRunLoopStop(CFRunLoopGetMain())
        }
    }

    var body: some Scene {
        WindowGroup {
            Color.red
        }
    }
}
