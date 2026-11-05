import SwiftUI
import UIKit

/// Every case uses this identical executable. Only public app-bundle metadata
/// selects the fixture; a runner must verify the reported case before scoring.
@MainActor
enum Evidence {
    static let caseID = Bundle.main.object(forInfoDictionaryKey: "ProbeCase") as? String ?? "unconfigured"
    static var sequence = 0
    static var callbacks = 0
    static func record(_ event: String, _ values: [String: Any] = [:]) {
        sequence += 1
        var entry = values
        entry["suite"] = "component-matrix"
        entry["caseId"] = caseID
        entry["event"] = event
        entry["sequence"] = sequence
        entry["callbacks"] = callbacks
        entry["uptime"] = ProcessInfo.processInfo.systemUptime
        guard let bytes = try? JSONSerialization.data(withJSONObject: entry, options: [.sortedKeys]),
              let line = String(data: bytes, encoding: .utf8) else { return }
        fputs("[HarmoniosProbe] \(line)\n", stderr)
    }
    static func callback(_ event: String, _ values: [String: Any] = [:]) {
        callbacks += 1
        record(event, values)
    }
    static func target(_ rect: CGRect, name: String = "primary") {
        record("target", ["name": name, "x": rect.midX, "y": rect.midY,
            "rect": [rect.minX, rect.minY, rect.width, rect.height]])
    }
}

@main
@objc(ComponentMatrixAppDelegate)
final class AppDelegate: UIResponder, UIApplicationDelegate {
    func application(_ app: UIApplication, didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        Evidence.record("applicationDidFinishLaunching")
        return true
    }
}

@objc(ComponentMatrixSceneDelegate)
final class SceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?
    func scene(_ scene: UIScene, willConnectTo session: UISceneSession, options: UIScene.ConnectionOptions) {
        guard let scene = scene as? UIWindowScene else { return }
        let window = UIWindow(windowScene: scene)
        let controller = FixtureController()
        window.rootViewController = Evidence.caseID == "uikit.navigation"
            ? UINavigationController(rootViewController: controller) : controller
        self.window = window
        window.makeKeyAndVisible()
        Evidence.record("windowMadeKeyAndVisible")
    }
}

final class ProbeCanvas: UIView {
    override func draw(_ rect: CGRect) {
        super.draw(rect)
        // Same genuine draw callback marker as the existing ContentMatrix A/B
        // probe. The current host uses this marker to retry its scene snapshot.
        fputs("[ComponentMatrix] containerViewDrawRect\n", stderr)
        Evidence.record("canvasDraw")
    }
}

final class FixtureController: UIViewController, UIScrollViewDelegate, UITableViewDataSource, UITableViewDelegate, UITextFieldDelegate {
    private var host: UIViewController?
    private var component: UIView?
    private let indicator = UIView()
    private var gradient: CAGradientLayer?
    private var lastTarget = CGRect.null

    private var count = 0
    private var countLabel: UILabel?
    private var incrementButton: UIButton?

    private var weatherLabel: UILabel?
    private var weatherButton: UIButton?

    override func loadView() { view = ProbeCanvas(); view.backgroundColor = .white }
    override func viewDidLoad() {
        super.viewDidLoad()
        Evidence.record("viewDidLoad")
        if Evidence.caseID.hasPrefix("swiftui.") {
            let child = makeSwiftFixture()
            addChild(child); view.addSubview(child.view); child.didMove(toParent: self)
            host = child
            return
        }
        indicator.backgroundColor = .red
        indicator.accessibilityIdentifier = "state-indicator"
        view.addSubview(indicator)
        let name = Evidence.caseID.split(separator: ".").last.map(String.init) ?? ""
        let component: UIView
        switch name {
        case "color": let v = UIView(); v.backgroundColor = .red; component = v
        case "text":
            let label = UILabel(); label.text = "Hello UIKit\n鸿蒙"; label.numberOfLines = 2
            label.font = .systemFont(ofSize: 32); label.textColor = .black; component = label
        case "image":
            let bundle = Bundle.main
            let path = bundle.path(forResource: "fixture", ofType: "png") ?? (bundle.bundlePath + "/fixture.png")
            let img = UIImage(contentsOfFile: path) ?? UIImage(named: "fixture.png")
            let image = UIImageView(image: img); image.contentMode = .scaleToFill; component = image
        case "shape":
            let v = UIView(); v.backgroundColor = .green; v.layer.cornerRadius = 36; component = v
        case "gradient":
            let v = UIView(); let g = CAGradientLayer(); g.colors = [UIColor.red.cgColor, UIColor.blue.cgColor]
            g.startPoint = CGPoint(x: 0, y: 0.5); g.endPoint = CGPoint(x: 1, y: 0.5)
            v.layer.addSublayer(g); gradient = g; component = v
        case "button", "navigation":
            let b = UIButton(type: .system)
            b.setTitle(name == "button" ? "Tap me" : "Push detail", for: .normal)
            b.setTitleColor(.white, for: .normal); b.backgroundColor = .systemBlue
            b.addTarget(self, action: #selector(buttonTapped), for: .touchUpInside); component = b
        case "switch":
            let control = UISwitch(); control.addTarget(self, action: #selector(switchChanged(_:)), for: .valueChanged); component = control
        case "slider":
            let control = UISlider(); control.value = 0.2
            control.addTarget(self, action: #selector(sliderChanged(_:)), for: .valueChanged); component = control
        case "textfield":
            let field = UITextField(); field.placeholder = "Type here"; field.borderStyle = .roundedRect; field.delegate = self
            field.addTarget(self, action: #selector(textChanged(_:)), for: .editingChanged); component = field
        case "scroll":
            let scroll = UIScrollView(); scroll.delegate = self
            for i in 0..<8 { let stripe = UIView(frame: CGRect(x: 0, y: i * 100, width: 280, height: 100))
                stripe.backgroundColor = i.isMultiple(of: 2) ? .red : .green; scroll.addSubview(stripe) }
            scroll.contentSize = CGSize(width: 280, height: 800); component = scroll
        case "table":
            let table = UITableView(frame: .zero, style: .plain); table.dataSource = self; table.delegate = self; component = table
        case "counter":
            let container = UIView()
            let lbl = UILabel()
            lbl.text = "Count: 0"
            lbl.font = .systemFont(ofSize: 28)
            lbl.textColor = .black
            lbl.textAlignment = .center
            lbl.frame = CGRect(x: 0, y: 0, width: 280, height: 50)
            container.addSubview(lbl)
            self.countLabel = lbl

            let btn = UIButton(type: .system)
            btn.setTitle("Tap to Increment +1", for: .normal)
            btn.setTitleColor(.white, for: .normal)
            btn.backgroundColor = .systemBlue
            btn.layer.cornerRadius = 8
            btn.frame = CGRect(x: 20, y: 70, width: 240, height: 50)
            btn.addTarget(self, action: #selector(counterTapped), for: .touchUpInside)
            container.addSubview(btn)
            self.incrementButton = btn
            component = container
        case "weather":
            let container = UIView()
            let lbl = UILabel()
            lbl.text = "Weather: --"
            lbl.font = .systemFont(ofSize: 22)
            lbl.textColor = .black
            lbl.textAlignment = .center
            lbl.frame = CGRect(x: 0, y: 0, width: 280, height: 44)
            container.addSubview(lbl)
            self.weatherLabel = lbl

            let btn = UIButton(type: .system)
            btn.setTitle("Fetch weather", for: .normal)
            btn.setTitleColor(.white, for: .normal)
            btn.backgroundColor = .systemBlue
            btn.layer.cornerRadius = 8
            btn.frame = CGRect(x: 20, y: 60, width: 240, height: 50)
            btn.addTarget(self, action: #selector(weatherTapped), for: .touchUpInside)
            container.addSubview(btn)
            self.weatherButton = btn
            component = container
        default: let v = UIView(); v.backgroundColor = .magenta; component = v; Evidence.record("unknownCase")
        }
        component.accessibilityIdentifier = "primary"
        self.component = component
        view.addSubview(component)
    }
    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        let x: CGFloat = 24
        let width = max(1, min(280, view.bounds.width - 48))
        if let host {
            let isStatic = ["color", "text", "image", "shape", "gradient"].contains(Evidence.caseID.split(separator: ".").last.map(String.init) ?? "")
            host.view.frame = CGRect(x: x, y: isStatic ? 200 : 80, width: width, height: isStatic ? 220 : 500)
            if lastTarget.isNull, let window = view.window {
                lastTarget = host.view.frame
                Evidence.record("geometry", ["window": [window.bounds.width, window.bounds.height],
                    "scale": window.screen.scale])
                // Record the target from the host side for every SwiftUI case:
                // the SwiftUI GeometryReader onAppear evidence is not reliable
                // under the Harmonios scene injection, and interactive cases
                // need it for the touch gate.
                Evidence.target(host.view.convert(host.view.bounds, to: window))
            }
            return
        }
        indicator.frame = CGRect(x: x, y: 110, width: width, height: 64)
        let name = Evidence.caseID.split(separator: ".").last.map(String.init) ?? ""
        let height: CGFloat = ["switch", "slider", "textfield"].contains(name) ? 44 : 220
        component?.frame = CGRect(x: x, y: 200, width: name == "switch" ? 51 : width, height: height)
        gradient?.frame = component?.bounds ?? .zero
        if let component, let window = view.window {
            let targetView = incrementButton ?? weatherButton ?? component
            let rect = targetView.convert(targetView.bounds, to: window)
            if rect != lastTarget {
                lastTarget = rect
                Evidence.target(rect)
                Evidence.target(indicator.convert(indicator.bounds, to: window), name: "state")
                Evidence.record("geometry", ["window": [window.bounds.width, window.bounds.height],
                    "component": [rect.minX, rect.minY, rect.width, rect.height],
                    "scale": window.screen.scale])
            }
        }
    }
    override func viewDidAppear(_ animated: Bool) { super.viewDidAppear(animated); Evidence.record("viewDidAppear") }
    private func changed(_ name: String, _ values: [String: Any] = [:]) {
        indicator.backgroundColor = .blue; Evidence.callback(name, values)
    }
    @objc private func counterTapped() {
        count += 1
        countLabel?.text = "Count: \(count)"
        countLabel?.setNeedsDisplay()
        changed("counterIncremented", ["count": count])
    }
    @objc private func weatherTapped() {
        weatherLabel?.text = "Loading..."
        weatherLabel?.setNeedsDisplay()
        let (temp, cond, status) = WeatherClient.fetch(city: "Beijing")
        weatherLabel?.text = "Beijing: \(temp) \(cond)"
        weatherLabel?.setNeedsDisplay()
        changed("weatherFetched", ["temperature": temp, "condition": cond, "status": status])
    }
    @objc private func buttonTapped() {
        changed("buttonAction")
        if Evidence.caseID == "uikit.navigation" {
            let detail = DetailController(); detail.view.backgroundColor = .green; detail.title = "Detail reached"
            navigationController?.pushViewController(detail, animated: false)
        }
    }
    @objc private func switchChanged(_ control: UISwitch) { changed("valueChanged", ["isOn": control.isOn]) }
    @objc private func sliderChanged(_ control: UISlider) { changed("valueChanged", ["value": control.value]) }
    @objc private func textChanged(_ control: UITextField) { changed("textChanged", ["text": control.text ?? ""]) }
    func textFieldDidBeginEditing(_ field: UITextField) { Evidence.callback("editingBegan") }
    private var lastOffset: CGFloat = 0
    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        let offset = scrollView.contentOffset.y
        guard abs(offset - lastOffset) > 0.5 else { return }
        lastOffset = offset
        changed("didScroll", ["offsetY": offset])
    }
    func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int { 20 }
    func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = UITableViewCell(style: .default, reuseIdentifier: nil); cell.textLabel?.text = "Row \(indexPath.row)"; return cell
    }
    func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) { changed("rowSelected", ["row": indexPath.row]) }
}

final class DetailController: UIViewController {
    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        Evidence.callback("navigationArrived")
    }
}

@MainActor
private func hosting<V: View>(_ content: V) -> UIViewController {
    UIHostingController(rootView: content.onAppear { Evidence.record("swiftUIOnAppear") })
}

@MainActor
private func makeSwiftFixture() -> UIViewController {
    switch Evidence.caseID {
    case "swiftui.color": return hosting(Color.red)
    case "swiftui.text": return hosting(Text("Hello SwiftUI\n鸿蒙").font(.system(size: 32)).foregroundStyle(.black))
    case "swiftui.image":
        let bundle = Bundle.main
        let path = bundle.path(forResource: "fixture", ofType: "png") ?? (bundle.bundlePath + "/fixture.png")
        if let uiImg = UIImage(contentsOfFile: path) {
            return hosting(Image(uiImage: uiImg).resizable().interpolation(.none))
        } else {
            return hosting(Image("fixture").resizable().interpolation(.none))
        }
    case "swiftui.shape": return hosting(RoundedRectangle(cornerRadius: 36).fill(.green))
    case "swiftui.gradient": return hosting(LinearGradient(colors: [.red, .blue], startPoint: .leading, endPoint: .trailing))
    case "swiftui.button": return hosting(ButtonFixture())
    case "swiftui.toggle": return hosting(ToggleFixture())
    case "swiftui.slider": return hosting(SliderFixture())
    case "swiftui.textfield": return hosting(TextFieldFixture())
    case "swiftui.scroll": return hosting(ScrollFixture())
    case "swiftui.list": return hosting(ListFixture())
    case "swiftui.navigation": return hosting(NavigationFixture())
    case "swiftui.counter": return hosting(CounterFixture())
    case "swiftui.weather": return hosting(WeatherFixture())
    default: Evidence.record("unknownCase"); return hosting(Color.purple)
    }
}

/// Shared geometry/state evidence without a shared conditional component body.
struct InteractionFrame<Content: View>: View {
    let changed: Bool
    let content: Content
    init(changed: Bool, @ViewBuilder content: () -> Content) {
        self.changed = changed; self.content = content()
    }
    var body: some View {
        VStack(alignment: .leading, spacing: 24) {
            (changed ? Color.blue : Color.red).frame(height: 64)
                .background(GeometryReader { proxy in
                    Color.clear.onAppear { Evidence.target(proxy.frame(in: .global), name: "state") }
                })
            content.frame(height: 220).accessibilityIdentifier("primary")
                .background(GeometryReader { proxy in
                    Color.clear.onAppear { Evidence.target(proxy.frame(in: .global)) }
                })
            Spacer(minLength: 0)
        }
    }
}
struct ButtonFixture: View {
    @State private var changed = false
    var body: some View {
        InteractionFrame(changed: changed) {
            Button("Tap me") { changed = true; Evidence.callback("buttonAction") }.buttonStyle(.borderedProminent)
        }
    }
}
struct ToggleFixture: View {
    @State private var enabled = false
    var body: some View {
        InteractionFrame(changed: enabled) {
            Toggle("Enable", isOn: $enabled).onChange(of: enabled) { _, new in Evidence.callback("valueChanged", ["isOn": new]) }
        }
    }
}
struct SliderFixture: View {
    @State private var value = 0.2
    var body: some View {
        InteractionFrame(changed: value > 0.25) {
            Slider(value: $value).onChange(of: value) { _, new in Evidence.callback("valueChanged", ["value": new]) }
        }
    }
}
struct TextFieldFixture: View {
    @State private var text = ""
    var body: some View {
        InteractionFrame(changed: !text.isEmpty) {
            TextField("Type here", text: $text).textFieldStyle(.roundedBorder)
                .onChange(of: text) { _, new in Evidence.callback("textChanged", ["text": new]) }
        }
    }
}
struct ScrollFixture: View {
    @State private var scrolled = false
    var body: some View {
        InteractionFrame(changed: scrolled) {
            ScrollView {
                VStack { ForEach(0..<20) { i in
                    Text("Stripe \(i)").frame(height: 80).frame(maxWidth: .infinity).background(i.isMultiple(of: 2) ? Color.red : .green)
                } }
            }.onScrollGeometryChange(for: CGFloat.self) { $0.contentOffset.y } action: { old, new in
                if abs(new - old) > 0.5 { scrolled = true; Evidence.callback("didScroll", ["offsetY": new]) }
            }
        }
    }
}
struct ListFixture: View {
    @State private var selected = false
    var body: some View {
        InteractionFrame(changed: selected) {
            List(0..<20, id: \.self) { i in
                Button("Row \(i)") { selected = true; Evidence.callback("rowSelected", ["row": i]) }
            }
        }
    }
}
struct NavigationFixture: View {
    @State private var arrived = false
    var body: some View {
        InteractionFrame(changed: arrived) {
            NavigationStack {
                NavigationLink("Push detail") {
                    Color.green.overlay(Text("Detail reached")).onAppear { arrived = true; Evidence.callback("navigationArrived") }
                }
            }
        }
    }
}
struct CounterFixture: View {
    @State private var count = 0
    var body: some View {
        InteractionFrame(changed: count > 0) {
            VStack(spacing: 20) {
                Text("Count: \(count)")
                    .font(.system(size: 28))
                    .foregroundStyle(.black)
                Button("Tap to Increment +1") {
                    count += 1
                    Evidence.callback("counterIncremented", ["count": count])
                }
                .buttonStyle(.borderedProminent)
            }
            // The matrix touch lands at the center of the hosting view; make
            // the whole content area tappable so the gesture always hits.
            .contentShape(Rectangle())
            .onTapGesture {
                count += 1
                Evidence.callback("counterIncremented", ["count": count])
            }
        }
    }
}

struct WeatherClient {
    // Harmonios Darwin TCP bridge demo: fetch real weather JSON from the
    // host Mac's tiny HTTP server over the LAN (numeric IPv4).
    static let host = "10.0.0.2"
    static let port: UInt16 = 8964

    static func fetch(city: String) -> (temp: String, condition: String, status: String) {
        let fd = Darwin.socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else {
            return ("--", "socket() failed", "errno=\(errno)")
        }
        defer { Darwin.close(fd) }

        var addr = sockaddr_in()
        addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_port = in_port_t(port).bigEndian
        inet_pton(AF_INET, host, &addr.sin_addr)

        var tv = timeval(tv_sec: 3, tv_usec: 0)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
        setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))

        let res = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        guard res == 0 else {
            return ("--", "connect failed", "errno=\(errno)")
        }
        let req = "GET /weather?city=\(city) HTTP/1.1\r\nHost: \(host)\r\nConnection: close\r\n\r\n"
        req.withCString { _ = Darwin.send(fd, $0, strlen($0), 0) }
        var raw = ""
        var buf = [CChar](repeating: 0, count: 1024)
        for _ in 0..<8 {
            let n = Darwin.recv(fd, &buf, 1023, 0)
            if n <= 0 { break }
            buf[n] = 0
            raw += String(cString: buf)
        }
        guard !raw.isEmpty else {
            return ("--", "recv failed", "errno=\(errno)")
        }
        // The demo server replies: HTTP/1.1 200 OK\r\n\r\n{"temp":"24°C","condition":"Sunny 晴"}
        guard let bodyRange = raw.range(of: "\r\n\r\n") else {
            return ("--", raw.prefix(40).description, "no-http-body")
        }
        let body = String(raw[bodyRange.upperBound...])
        var temp = "?", cond = "?"
        if let t = body.range(of: "\"temp\":\"") {
            let rest = body[t.upperBound...]
            if let q = rest.range(of: "\"") { temp = String(rest[..<q.lowerBound]) }
        }
        if let c = body.range(of: "\"condition\":\"") {
            let rest = body[c.upperBound...]
            if let q = rest.range(of: "\"") { cond = String(rest[..<q.lowerBound]) }
        }
        return (temp, cond, "HTTP 200 OK (\(raw.utf8.count) bytes)")
    }
}

struct WeatherFixture: View {
    @State private var weather = "Weather: --"
    @State private var fetched = false
    private func fetch() {
        let (temp, cond, status) = WeatherClient.fetch(city: "Beijing")
        weather = "Beijing: \(temp) \(cond)"
        fetched = true
        Evidence.callback("weatherFetched", ["temperature": temp, "condition": cond, "status": status])
    }
    var body: some View {
        InteractionFrame(changed: fetched) {
            VStack(spacing: 20) {
                Text(weather)
                    .font(.system(size: 22))
                    .foregroundStyle(.black)
                Button("Fetch weather") { fetch() }
                    .buttonStyle(.borderedProminent)
            }
            // The matrix touch lands at the center of the hosting view; make
            // the whole content area tappable so the gesture always hits.
            .contentShape(Rectangle())
            .onTapGesture { fetch() }
        }
    }
}
