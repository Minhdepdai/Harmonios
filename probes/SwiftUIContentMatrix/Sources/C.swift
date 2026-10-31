import SwiftUI
import UIKit

@main
struct ContentMatrixCApp: App {
    @UIApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate

    init() {
        ContentDiagnostics.shared.configure(variant: "C")
    }

    var body: some Scene {
        WindowGroup {
            Color.red
                .onAppear {
                    ContentDiagnostics.shared.recordSwiftUIOnAppear()
                    DispatchQueue.main.async {
                        startDiagnosticsAfterAppearance()
                    }
                }
        }
    }
}

final class AppDelegate: NSObject, UIApplicationDelegate {
    func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil
    ) -> Bool {
        ContentDiagnostics.shared.configure(variant: "C")
        ContentDiagnostics.shared.recordLifecycle("applicationDidFinishLaunching")
        return true
    }
}

@MainActor
private func startDiagnosticsAfterAppearance() {
    let window = UIApplication.shared.connectedScenes
        .compactMap { $0 as? UIWindowScene }
        .flatMap { $0.windows }
        .first { $0.isKeyWindow }

    guard let window else {
        ContentDiagnostics.shared.recordLifecycle("swiftUIOnAppearWithoutKeyWindow")
        return
    }
    ContentDiagnostics.shared.recordLifecycle("swiftUIRealWindowFoundAfterAppearance")
    ContentDiagnostics.shared.start(
        window: window,
        contentView: window,
        trigger: "Color.red.onAppear"
    )
}
