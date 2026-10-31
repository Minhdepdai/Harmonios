# SwiftUI Content Matrix sources

Build exactly one variant source per executable. Every variant has its own `@main`; do not compile A, B, and C into the same target.

| Variant | Executable / module | Bundle identifier | Source inputs |
| --- | --- | --- | --- |
| A | `ContentMatrixA` | `org.harmonios.contentmatrix.a` | `Sources/A.swift`, `Shared/ContentDiagnostics.swift`, `Shared/ProbeViewController.swift` |
| B | `ContentMatrixB` | `org.harmonios.contentmatrix.b` | `Sources/B.swift`, `Shared/ContentDiagnostics.swift`, `Shared/ProbeViewController.swift` |
| C | `ContentMatrixC` | `org.harmonios.contentmatrix.c` | `Sources/C.swift`, `Shared/ContentDiagnostics.swift` |

Use `swiftc -parse-as-library`. The intended targets are `arm64-apple-ios27.0-simulator` with the iOS 27 Simulator SDK and `arm64-apple-ios27.0` with the iOS 27 device SDK. Link UIKit for A and UIKit + SwiftUI for B/C. No storyboard, custom main function, manual appearance forwarding, or nested run loop is needed.

## Info.plist scene configuration

A and B export their scene delegates with explicit Objective-C names, so the Info.plist strings must be exactly `ContentMatrixASceneDelegate` and `ContentMatrixBSceneDelegate`, respectively. Do not substitute a module-qualified Swift name such as `ContentMatrixA.SceneDelegate`.

C must leave scene ownership to SwiftUI. Its scene delegate class string must be exactly `SwiftUI.AppSceneDelegate`; there is deliberately no custom C scene delegate and no source-created SwiftUI window.

Each variant's Info.plist should contain the following scene manifest, replacing `SCENE_DELEGATE_CLASS` with the exact string above:

```xml
<key>UIApplicationSceneManifest</key>
<dict>
    <key>UIApplicationSupportsMultipleScenes</key>
    <false/>
    <key>UISceneConfigurations</key>
    <dict>
        <key>UIWindowSceneSessionRoleApplication</key>
        <array>
            <dict>
                <key>UISceneConfigurationName</key>
                <string>Default Configuration</string>
                <key>UISceneDelegateClassName</key>
                <string>SCENE_DELEGATE_CLASS</string>
            </dict>
        </array>
    </dict>
</dict>
```

`ContentMatrixAAppDelegate` and `ContentMatrixBAppDelegate` are also explicit Objective-C names, but no Info.plist delegate-class key is required: their `@main` UIKit entry points install the app delegates. C uses `@UIApplicationDelegateAdaptor(AppDelegate.self)` with its native `@main` SwiftUI app.

## Lifecycle and diagnostic ownership

- A configures variant `A`, mounts a normal UIKit window, and lets `ProbeViewController` add the fixed 320×480 plain red view. The shared controller/view record layout, appearance, and draw callbacks and start diagnostics after actual `viewDidAppear`.
- B configures variant `B`, creates `UIHostingController` with red SwiftUI content, and passes it to `ProbeViewController` for standard `addChild`/`addSubview`/`didMove` containment in the same fixed region. No SwiftUI hosting view is subclassed or intercepted.
- C configures variant `C` in `App.init`, retains plain `Color.red` as the `WindowGroup` content, and after its real `onAppear` asynchronously finds the existing key window through `UIApplication.connectedScenes`. It starts diagnostics with that window as both window and full-window content view; it never creates, makes key, or makes visible a scene/window.
