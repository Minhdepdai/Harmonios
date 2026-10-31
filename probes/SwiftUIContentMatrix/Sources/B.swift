import SwiftUI
import UIKit

@main
@objc(ContentMatrixBAppDelegate)
final class AppDelegate: UIResponder, UIApplicationDelegate {
    func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil
    ) -> Bool {
        ContentDiagnostics.shared.configure(variant: "B")
        ContentDiagnostics.shared.recordLifecycle("applicationDidFinishLaunching")
        return true
    }
}

@objc(ContentMatrixBSceneDelegate)
final class SceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?

    func scene(
        _ scene: UIScene,
        willConnectTo session: UISceneSession,
        options connectionOptions: UIScene.ConnectionOptions
    ) {
        ContentDiagnostics.shared.configure(variant: "B")
        ContentDiagnostics.shared.recordLifecycle("sceneWillConnect")
        guard let windowScene = scene as? UIWindowScene else {
            ContentDiagnostics.shared.recordLifecycle("sceneWillConnectWithoutWindowScene")
            return
        }

        let rootView = Color.red.onAppear {
            ContentDiagnostics.shared.recordSwiftUIOnAppear()
        }
        let hostingController = UIHostingController(rootView: rootView)
        let window = UIWindow(windowScene: windowScene)
        window.rootViewController = ProbeViewController(hostingController: hostingController)
        self.window = window
        window.makeKeyAndVisible()
        ContentDiagnostics.shared.recordLifecycle("windowMadeKeyAndVisible")
    }

    func sceneDidActivate(_ scene: UIScene) {
        ContentDiagnostics.shared.recordLifecycle("sceneDidActivate")
    }

    func sceneWillResignActive(_ scene: UIScene) {
        ContentDiagnostics.shared.recordLifecycle("sceneWillResignActive")
    }

    func sceneWillEnterForeground(_ scene: UIScene) {
        ContentDiagnostics.shared.recordLifecycle("sceneWillEnterForeground")
    }

    func sceneDidEnterBackground(_ scene: UIScene) {
        ContentDiagnostics.shared.recordLifecycle("sceneDidEnterBackground")
    }
}
