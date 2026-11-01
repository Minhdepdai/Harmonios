import CoreGraphics
import Foundation
import QuartzCore
import UIKit

/// Public-API-only evidence collection. This type does not drive a nested run loop,
/// intercept UIKit/SwiftUI methods, or infer on-screen pixels from layer contents.
@MainActor
final class ContentDiagnostics: NSObject {
    static let shared = ContentDiagnostics()

    private let targetDisplayLinkFrames = 24
    private var variant = "unconfigured"
    private var configured = false
    private var started = false
    private var completed = false
    private var sequence = 0
    private var events: [[String: Any]] = []
    private var eventCounts: [String: Int] = [:]
    private var errors: [String] = []
    private var displayLink: CADisplayLink?
    private var displayLinkTimestamps: [Double] = []
    private var displayLinkTargetTimestamps: [Double] = []
    private weak var probeWindow: UIWindow?
    private weak var probeContentView: UIView?
    private var trigger = "not-started"
    private var captureReason = "not-captured"
    private var startUptime: Double?

    private override init() {
        super.init()
    }

    func configure(variant: String) {
        guard !configured else { return }
        self.variant = variant
        configured = true
        let center = NotificationCenter.default
        let names = [
            UIApplication.didBecomeActiveNotification,
            UIApplication.willResignActiveNotification,
            UIWindow.didBecomeKeyNotification,
            UIWindow.didResignKeyNotification,
            UIWindow.didBecomeVisibleNotification,
            UIWindow.didBecomeHiddenNotification,
            UIScene.didActivateNotification,
            UIScene.willDeactivateNotification
        ]
        for name in names {
            center.addObserver(self, selector: #selector(handleNotification(_:)), name: name, object: nil)
        }
        record("diagnosticsConfigured")
    }

    func recordLifecycle(_ name: String) {
        record(name)
    }

    func recordSwiftUIOnAppear() {
        record("swiftUIOnAppear")
    }

    func start(window: UIWindow, contentView: UIView, trigger: String) {
        guard !started else {
            record("duplicateStartIgnored")
            return
        }
        guard configured else {
            errors.append("start called before configure")
            return
        }
        started = true
        self.trigger = trigger
        self.probeWindow = window
        self.probeContentView = contentView
        self.startUptime = ProcessInfo.processInfo.systemUptime
        record("diagnosticsStarted")

        // A bounded main-queue fallback preserves early lifecycle evidence when
        // no display-link callbacks arrive. It does not spin a nested run loop.
        DispatchQueue.main.asyncAfter(deadline: .now() + 3.0) {
            guard !self.completed else { return }
            self.record("fallbackCaptureDeadlineReached")
            self.capture(reason: "main-queue-fallback")
        }

        // Let the real appearance/layout pass finish. No appearance callbacks are
        // manually forwarded and no run loop is spun by this probe.
        DispatchQueue.main.async { [self] in
            window.layoutIfNeeded()
            contentView.layoutIfNeeded()
            self.record("layoutIfNeededReturned")

            CATransaction.begin()
            CATransaction.setCompletionBlock { [weak self] in
                // Callback entry and a subsequently queued main.async entry are
                // different evidence gates; do not conflate their absence.
                self?.record("caTransactionCompletion")
                DispatchQueue.main.async {
                    self?.record("caTransactionCompletionAsync")
                }
            }
            CATransaction.commit()

            let link = CADisplayLink(target: self, selector: #selector(self.displayLinkFired(_:)))
            link.preferredFramesPerSecond = 0
            self.displayLink = link
            link.add(to: .main, forMode: .common)
        }
    }

    @objc private func handleNotification(_ notification: Notification) {
        record("notification:\(notification.name.rawValue)")
    }

    @objc private func displayLinkFired(_ link: CADisplayLink) {
        displayLinkTimestamps.append(link.timestamp)
        displayLinkTargetTimestamps.append(link.targetTimestamp)
        if displayLinkTimestamps.count == 1 {
            record("firstDisplayLinkFrame")
        }
        if displayLinkTimestamps.count >= targetDisplayLinkFrames {
            link.invalidate()
            displayLink = nil
            record("targetDisplayLinkFrameCountReached")
            // One extra main-queue turn separates the display-link evidence from
            // the capture. The app continues using its normal main run loop.
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) {
                self.capture(reason: "display-link-complete")
            }
        }
    }

    private func record(_ name: String) {
        sequence += 1
        let uptime = ProcessInfo.processInfo.systemUptime
        eventCounts[name, default: 0] += 1
        events.append([
            "sequence": sequence,
            "name": name,
            "systemUptime": uptime
        ])
        fputs("[ContentMatrix \(variant)] event=\(name) sequence=\(sequence) uptime=\(uptime)\n", stderr)
    }

    private func capture(reason: String) {
        guard !completed else { return }
        completed = true
        captureReason = reason
        record("captureStarted:\(reason)")

        guard let window = probeWindow, let contentView = probeContentView else {
            errors.append("window or content view missing at capture")
            writeDiagnosticDocument([:])
            return
        }

        window.layoutIfNeeded()
        contentView.layoutIfNeeded()
        let directory = outputDirectory()
        let fullWindowLayer = render(source: window, directory: directory, filename: "window-layer.png", method: "CALayer.render(in:)", hierarchy: false)
        let fullWindowHierarchy = render(source: window, directory: directory, filename: "window-hierarchy.png", method: "UIView.drawHierarchy(in:afterScreenUpdates:true)", hierarchy: true)
        let contentLayer = render(source: contentView, directory: directory, filename: "content-layer.png", method: "CALayer.render(in:)", hierarchy: false)
        let contentHierarchy = render(source: contentView, directory: directory, filename: "content-hierarchy.png", method: "UIView.drawHierarchy(in:afterScreenUpdates:true)", hierarchy: true)

        let contentRectInWindow = contentView.convert(contentView.bounds, to: window)
        let contentRectInScreen = window.convert(contentRectInWindow, to: nil)
        let rootView = window.rootViewController?.view
        let requestedSize: [String: Any] = variant == "A" || variant == "B"
            ? ["width": 320.0, "height": 480.0]
            : ["policy": "plain Color.red fills the WindowGroup; no fixed size or safe-area modifier"]

        let document: [String: Any] = [
            "schemaVersion": 1,
            "runComplete": true,
            "evidenceNotice": [
                "offscreenVsScreen": "Offscreen CALayer/UIView renders are not evidence of on-screen pixels. Use device-screenshot.png and screenshot-analysis.json for physical-screen evidence.",
                "renderServer": "A native Simulator's use of Render Server is not, by itself, evidence that local content generation requires it.",
                "callbacks": "Callbacks are explicit UIViewController/UIView overrides, public notifications, SwiftUI onAppear, CADisplayLink, and CATransaction completion; no swizzling or private API."
            ],
            "variant": variant,
            "bundleIdentifier": Bundle.main.bundleIdentifier ?? NSNull(),
            "executable": Bundle.main.executableURL?.lastPathComponent ?? NSNull(),
            "capture": [
                "trigger": trigger,
                "reason": captureReason,
                "displayLinkComplete": captureReason == "display-link-complete",
                "fallbackUsed": captureReason == "main-queue-fallback",
                "startSystemUptime": startUptime ?? NSNull(),
                "captureSystemUptime": ProcessInfo.processInfo.systemUptime,
                "targetDisplayLinkFrames": targetDisplayLinkFrames
            ],
            "device": [
                "model": UIDevice.current.model,
                "systemName": UIDevice.current.systemName,
                "systemVersion": UIDevice.current.systemVersion,
                "processSystemUptime": ProcessInfo.processInfo.systemUptime
            ],
            "scene": sceneDictionary(window: window),
            "window": windowDictionary(window: window),
            "content": [
                "class": String(describing: type(of: contentView)),
                "requestedGeometry": requestedSize,
                "bounds": rectDictionary(contentView.bounds),
                "frameInSuperview": rectDictionary(contentView.frame),
                "rectInWindow": rectDictionary(contentRectInWindow),
                "rectInScreen": rectDictionary(contentRectInScreen),
                "safeAreaInsets": edgeInsetsDictionary(contentView.safeAreaInsets),
                "isHidden": contentView.isHidden,
                "alpha": Double(contentView.alpha),
                "backgroundRGBA": colorDictionary(contentView.backgroundColor?.cgColor)
            ],
            "rootView": rootView.map { view in
                [
                    "class": String(describing: type(of: view)),
                    "frame": rectDictionary(view.frame),
                    "bounds": rectDictionary(view.bounds),
                    "safeAreaInsets": edgeInsetsDictionary(view.safeAreaInsets),
                    "windowIsIdentical": view.window === window
                ] as [String: Any]
            } ?? NSNull(),
            "viewControllerTree": window.rootViewController.map { viewControllerDictionary($0) } ?? NSNull(),
            "eventCounts": eventCounts,
            "events": events,
            "displayLink": [
                "frameCount": displayLinkTimestamps.count,
                "timestamps": displayLinkTimestamps,
                "targetTimestamps": displayLinkTargetTimestamps,
                "firstTimestamp": nullable(displayLinkTimestamps.first),
                "lastTimestamp": nullable(displayLinkTimestamps.last)
            ],
            "transactionCompletionCount": eventCounts["caTransactionCompletion", default: 0],
            "layerTree": layerDictionary(window.layer),
            "presentationLayerTree": window.layer.presentation().map { layerDictionary($0) } ?? NSNull(),
            "renders": [fullWindowLayer, fullWindowHierarchy, contentLayer, contentHierarchy],
            "errors": errors
        ]
        writeDiagnosticDocument(document)
    }

    private func outputDirectory() -> URL {
        let base = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first!
        let directory = base.appendingPathComponent("diagnostics", isDirectory: true)
        do {
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        } catch {
            errors.append("create diagnostics directory: \(error.localizedDescription)")
        }
        return directory
    }

    private func writeDiagnosticDocument(_ extra: [String: Any]) {
        var document = extra
        if document.isEmpty {
            document = [
                "schemaVersion": 1,
                "runComplete": true,
                "variant": variant,
                "eventCounts": eventCounts,
                "events": events,
                "errors": errors
            ]
        }
        do {
            let data = try JSONSerialization.data(withJSONObject: document, options: [.prettyPrinted, .sortedKeys])
            let url = outputDirectory().appendingPathComponent("diagnostics.json")
            try data.write(to: url, options: .atomic)
            fputs("[ContentMatrix \(variant)] diagnostics ready: \(url.path)\n", stderr)
        } catch {
            fputs("[ContentMatrix \(variant)] failed to write diagnostics: \(error.localizedDescription)\n", stderr)
        }
    }

    private func render(source: UIView, directory: URL, filename: String, method: String, hierarchy: Bool) -> [String: Any] {
        let size = source.bounds.size
        guard size.width > 0, size.height > 0 else {
            errors.append("\(filename): zero-sized source")
            return ["file": filename, "method": method, "error": "zero-sized source"]
        }
        let scale = source.window?.screen.scale ?? UIScreen.main.scale
        let format = UIGraphicsImageRendererFormat()
        format.scale = scale
        format.opaque = false
        let renderer = UIGraphicsImageRenderer(size: size, format: format)
        var hierarchyAccepted = false
        let image = renderer.image { context in
            if hierarchy {
                hierarchyAccepted = source.drawHierarchy(in: CGRect(origin: .zero, size: size), afterScreenUpdates: true)
            } else {
                source.layer.render(in: context.cgContext)
            }
        }
        do {
            guard let data = image.pngData() else {
                errors.append("\(filename): PNG encoding failed")
                return ["file": filename, "method": method, "error": "PNG encoding failed"]
            }
            try data.write(to: directory.appendingPathComponent(filename), options: .atomic)
            var result: [String: Any] = [
                "file": filename,
                "method": method,
                "sourceClass": String(describing: type(of: source)),
                "sourceBoundsPoints": rectDictionary(source.bounds),
                "rendererScale": scale,
                "pixelSize": ["width": image.cgImage?.width ?? 0, "height": image.cgImage?.height ?? 0],
                "pixelCounts": pixelCounts(image.cgImage)
            ]
            if hierarchy { result["drawHierarchyReturned"] = hierarchyAccepted }
            return result
        } catch {
            errors.append("\(filename): \(error.localizedDescription)")
            return ["file": filename, "method": method, "error": error.localizedDescription]
        }
    }

    private func pixelCounts(_ image: CGImage?) -> [String: Any] {
        guard let image else { return ["error": "missing CGImage"] }
        let width = image.width
        let height = image.height
        var bytes = [UInt8](repeating: 0, count: width * height * 4)
        let bitmapInfo = CGImageAlphaInfo.premultipliedLast.rawValue | CGBitmapInfo.byteOrder32Big.rawValue
        guard let context = CGContext(
            data: &bytes,
            width: width,
            height: height,
            bitsPerComponent: 8,
            bytesPerRow: width * 4,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: bitmapInfo
        ) else {
            return ["error": "could not create RGBA8 context"]
        }
        context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        var red = 0
        var blue = 0
        var white = 0
        var other = 0
        for index in stride(from: 0, to: bytes.count, by: 4) {
            let r = bytes[index]
            let g = bytes[index + 1]
            let b = bytes[index + 2]
            let a = bytes[index + 3]
            if a >= 240, r >= 240, g <= 15, b <= 15 {
                red += 1
            } else if a >= 240, r <= 15, g <= 15, b >= 240 {
                blue += 1
            } else if a >= 240, r >= 240, g >= 240, b >= 240 {
                white += 1
            } else {
                other += 1
            }
        }
        return [
            "definition": "RGBA8; red=(a>=240,r>=240,g<=15,b<=15), blue=(a>=240,r<=15,g<=15,b>=240), white=(a>=240,r/g/b>=240), other=remaining",
            "red": red,
            "blue": blue,
            "white": white,
            "other": other,
            "total": width * height
        ]
    }

    private func sceneDictionary(window: UIWindow) -> [String: Any] {
        guard let scene = window.windowScene else { return ["windowScene": NSNull()] }
        let activation: String
        switch scene.activationState {
        case .foregroundActive: activation = "foregroundActive"
        case .foregroundInactive: activation = "foregroundInactive"
        case .background: activation = "background"
        case .unattached: activation = "unattached"
        @unknown default: activation = "unknown(\(scene.activationState.rawValue))"
        }
        return [
            "activationState": activation,
            "activationStateRawValue": scene.activationState.rawValue,
            "sessionIdentifier": scene.session.persistentIdentifier,
            "screenBounds": rectDictionary(scene.screen.bounds),
            "screenScale": scene.screen.scale,
            "screenNativeBounds": rectDictionary(scene.screen.nativeBounds),
            "screenNativeScale": scene.screen.nativeScale,
            "interfaceOrientationRawValue": scene.interfaceOrientation.rawValue
        ]
    }

    private func windowDictionary(window: UIWindow) -> [String: Any] {
        [
            "class": String(describing: type(of: window)),
            "isKeyWindow": window.isKeyWindow,
            "isHidden": window.isHidden,
            "alpha": Double(window.alpha),
            "windowLevel": Double(window.windowLevel.rawValue),
            "frame": rectDictionary(window.frame),
            "bounds": rectDictionary(window.bounds),
            "safeAreaInsets": edgeInsetsDictionary(window.safeAreaInsets),
            "rootViewControllerClass": window.rootViewController.map { String(describing: type(of: $0)) } ?? NSNull()
        ]
    }

    private func viewControllerDictionary(_ controller: UIViewController) -> [String: Any] {
        var result: [String: Any] = [
            "class": String(describing: type(of: controller)),
            "parentClass": controller.parent.map { String(describing: type(of: $0)) } ?? NSNull(),
            "isViewLoaded": controller.isViewLoaded,
            "children": controller.children.map { viewControllerDictionary($0) }
        ]
        if controller.isViewLoaded, let view = controller.viewIfLoaded {
            result["view"] = [
                "class": String(describing: type(of: view)),
                "windowClass": view.window.map { String(describing: type(of: $0)) } ?? NSNull(),
                "windowIsProbeWindow": view.window === probeWindow,
                "superviewClass": view.superview.map { String(describing: type(of: $0)) } ?? NSNull(),
                "frame": rectDictionary(view.frame),
                "bounds": rectDictionary(view.bounds),
                "subviews": view.subviews.map { subview in
                    [
                        "class": String(describing: type(of: subview)),
                        "frame": rectDictionary(subview.frame),
                        "bounds": rectDictionary(subview.bounds),
                        "windowIsProbeWindow": subview.window === probeWindow
                    ] as [String: Any]
                }
            ]
        }
        return result
    }

    private func layerDictionary(_ layer: CALayer) -> [String: Any] {
        var contents: [String: Any] = ["present": layer.contents != nil]
        if let value = layer.contents {
            contents["type"] = String(describing: Swift.type(of: value))
            if CFGetTypeID(value as CFTypeRef) == CGImage.typeID {
                let image = value as! CGImage
                contents["pixelSize"] = ["width": image.width, "height": image.height]
            }
        }
        return [
            "class": String(describing: type(of: layer)),
            "frame": rectDictionary(layer.frame),
            "bounds": rectDictionary(layer.bounds),
            "position": pointDictionary(layer.position),
            "anchorPoint": pointDictionary(layer.anchorPoint),
            "zPosition": layer.zPosition,
            "backgroundRGBA": colorDictionary(layer.backgroundColor),
            "contents": contents,
            "contentsScale": layer.contentsScale,
            "contentsGravity": layer.contentsGravity.rawValue,
            "opaque": layer.isOpaque,
            "hidden": layer.isHidden,
            "opacity": layer.opacity,
            "masksToBounds": layer.masksToBounds,
            "cornerRadius": layer.cornerRadius,
            "delegateClass": layer.delegate.map { String(describing: type(of: $0)) } ?? NSNull(),
            "sublayers": (layer.sublayers ?? []).map { layerDictionary($0) }
        ]
    }

    private func rectDictionary(_ rect: CGRect) -> [String: Double] {
        ["x": rect.origin.x, "y": rect.origin.y, "width": rect.size.width, "height": rect.size.height]
    }

    private func pointDictionary(_ point: CGPoint) -> [String: Double] {
        ["x": point.x, "y": point.y]
    }

    private func edgeInsetsDictionary(_ insets: UIEdgeInsets) -> [String: Double] {
        ["top": insets.top, "left": insets.left, "bottom": insets.bottom, "right": insets.right]
    }

    private func nullable(_ value: Any?) -> Any {
        value ?? NSNull()
    }

    private func colorDictionary(_ color: CGColor?) -> Any {
        guard let color else { return NSNull() }
        var red: CGFloat = 0
        var green: CGFloat = 0
        var blue: CGFloat = 0
        var alpha: CGFloat = 0
        if UIColor(cgColor: color).getRed(&red, green: &green, blue: &blue, alpha: &alpha) {
            return ["red": red, "green": green, "blue": blue, "alpha": alpha]
        }
        return [
            "components": color.components ?? [],
            "colorSpace": color.colorSpace?.name.map { String($0) } ?? NSNull(),
            "alpha": color.alpha
        ]
    }
}
