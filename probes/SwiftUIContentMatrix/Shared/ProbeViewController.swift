import UIKit

/// The A/B container is instrumented, while the red A content remains a plain
/// UIView. B uses this container only for normal UIHostingController containment.
final class CallbackView: UIView {
    override func layoutSubviews() {
        super.layoutSubviews()
        ContentDiagnostics.shared.recordLifecycle("containerViewLayoutSubviews")
    }

    override func draw(_ rect: CGRect) {
        super.draw(rect)
        ContentDiagnostics.shared.recordLifecycle("containerViewDrawRect")
    }
}

final class ProbeViewController: UIViewController {
    static let fixedContentRect = CGRect(x: 0, y: 0, width: 320, height: 480)

    private let hostingController: UIViewController?
    private(set) var contentView: UIView!

    init(hostingController: UIViewController? = nil) {
        self.hostingController = hostingController
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("ProbeViewController is created programmatically")
    }

    override func loadView() {
        let view = CallbackView(frame: .zero)
        view.backgroundColor = .white
        self.view = view
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        ContentDiagnostics.shared.recordLifecycle("probeViewDidLoad")
        if let hostingController {
            addChild(hostingController)
            hostingController.view.frame = Self.fixedContentRect
            hostingController.view.autoresizingMask = []
            view.addSubview(hostingController.view)
            hostingController.didMove(toParent: self)
            contentView = hostingController.view
            ContentDiagnostics.shared.recordLifecycle("hostingControllerContainmentCompleted")
        } else {
            let redView = UIView(frame: Self.fixedContentRect)
            redView.backgroundColor = .red
            redView.autoresizingMask = []
            view.addSubview(redView)
            contentView = redView
            ContentDiagnostics.shared.recordLifecycle("plainRedViewAdded")
        }
    }

    override func viewWillLayoutSubviews() {
        super.viewWillLayoutSubviews()
        ContentDiagnostics.shared.recordLifecycle("probeViewWillLayoutSubviews")
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        contentView.frame = Self.fixedContentRect
        ContentDiagnostics.shared.recordLifecycle("probeViewDidLayoutSubviews")
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        ContentDiagnostics.shared.recordLifecycle("probeViewWillAppear")
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        ContentDiagnostics.shared.recordLifecycle("probeViewDidAppear")
        if let window = view.window {
            ContentDiagnostics.shared.start(window: window, contentView: contentView, trigger: "ProbeViewController.viewDidAppear")
        } else {
            ContentDiagnostics.shared.recordLifecycle("probeViewDidAppearWithoutWindow")
        }
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        ContentDiagnostics.shared.recordLifecycle("probeViewWillDisappear")
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        ContentDiagnostics.shared.recordLifecycle("probeViewDidDisappear")
    }
}
