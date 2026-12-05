import SwiftUI
import WebKit
import JavaScriptCore

@main
struct WebKitProbeApp: App {
    var body: some Scene {
        WindowGroup {
            WebKitProbeView()
        }
    }
}

final class WebKitProbeModel: NSObject, ObservableObject, WKNavigationDelegate, WKScriptMessageHandler {
    @Published var status: String = "Init"
    @Published var jsResult: String = "Pending"
    @Published var jsvmResult: String = "Pending"
    @Published var loadCount: Int = 0
    weak var webView: WKWebView?

    static let sampleHTML = """
    <!doctype html>
    <html>
    <head>
      <meta name="viewport" content="width=device-width, initial-scale=1.0">
      <style>
        body {
          margin: 0; padding: 20px;
          font-family: -apple-system, sans-serif;
          background: #f2f6ff; color: #111827;
        }
        .card {
          background: #ffffff; border-radius: 16px; padding: 18px;
          box-shadow: 0 4px 16px rgba(0,0,0,0.08);
          border: 2px solid #2563eb;
        }
        h1 { margin: 0 0 8px 0; font-size: 24px; color: #1d4ed8; }
        .badge {
          display: inline-block; padding: 6px 12px; border-radius: 999px;
          background: #16a34a; color: white; font-weight: 700; font-size: 14px;
        }
        button {
          margin-top: 14px; padding: 10px 16px; border-radius: 10px;
          border: none; background: #2563eb; color: #fff; font-size: 16px;
        }
        #out { margin-top: 12px; font-weight: 600; color: #0f766e; }
      </style>
    </head>
    <body>
      <div class="card">
        <span class="badge">WEBKIT LIVE</span>
        <h1>Harmonios WKWebView</h1>
        <p id="desc">HTML + CSS + JavaScript engine probe.</p>
        <button id="btn" onclick="bump()">Tap JS Counter</button>
        <div id="out">Count: 0</div>
      </div>
      <script>
        var count = 0;
        function bump() {
          count += 1;
          document.getElementById('out').textContent = 'Count: ' + count;
          if (window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.probe) {
            window.webkit.messageHandlers.probe.postMessage('count=' + count);
          }
          return count;
        }
        document.getElementById('desc').textContent = 'JS Ready: ' + (21 * 2);
      </script>
    </body>
    </html>
    """

    func loadLocalHTML() {
        status = "Loading HTML..."
        NSLog("WebKitProbe: loadHTMLString begin")
        webView?.loadHTMLString(Self.sampleHTML, baseURL: URL(string: "https://harmonios.local/"))
    }

    func loadRemoteExample() {
        status = "Loading example.com..."
        NSLog("WebKitProbe: load https://example.com begin")
        if let url = URL(string: "https://example.com/") {
            webView?.load(URLRequest(url: url))
        }
    }

    func runJSVMTest() {
        NSLog("WebKitProbe: runJSVMTest begin")
        guard let ctx = JSContext() else {
            jsvmResult = "JSContext nil"
            return
        }
        let start = CFAbsoluteTimeGetCurrent()
        ctx.setObject(7, forKeyedSubscript: "factor" as NSString)
        let script = """
        function fib(n) { return n <= 1 ? n : fib(n - 1) + fib(n - 2); }
        var sum = 0;
        var lastPrime = 0;
        for (var n = 2; n <= 3000; n++) {
          var prime = true;
          for (var d = 2; d * d <= n; d++) {
            if (n % d === 0) { prime = false; break; }
          }
          if (prime) { sum += n; lastPrime = n; }
        }
        'fib24=' + fib(24) + ',pSum=' + sum + ',scaled=' + (lastPrime * factor);
        """
        let res = ctx.evaluateScript(script)?.toString() ?? "nil"
        let lp = ctx.objectForKeyedSubscript("lastPrime")?.toInt32() ?? -1
        let ms = Int((CFAbsoluteTimeGetCurrent() - start) * 1000.0)
        jsvmResult = "\(res) (lp=\(lp), \(ms)ms)"
        NSLog("WebKitProbe: JSVM result=%@", jsvmResult)
    }

    func runJS() {
        NSLog("WebKitProbe: evaluateJavaScript bump()")
        webView?.evaluateJavaScript("bump()") { [weak self] value, error in
            DispatchQueue.main.async {
                if let error {
                    self?.jsResult = "Err: \(error.localizedDescription)"
                    NSLog("WebKitProbe: JS error=%@", error.localizedDescription)
                } else {
                    self?.jsResult = "JS=\(String(describing: value ?? "nil"))"
                    NSLog("WebKitProbe: JS value=%@", String(describing: value ?? "nil"))
                }
            }
        }
    }

    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        NSLog("WebKitProbe: scriptMessage=%@", String(describing: message.body))
        DispatchQueue.main.async {
            self.jsResult = "Msg: \(message.body)"
        }
    }

    func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
        NSLog("WebKitProbe: didStartProvisionalNavigation")
        status = "Provisional..."
    }

    func webView(_ webView: WKWebView, didCommit navigation: WKNavigation!) {
        NSLog("WebKitProbe: didCommit")
        status = "Committed"
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        loadCount += 1
        status = "Loaded (#\(loadCount))"
        NSLog("WebKitProbe: didFinish count=%d title=%@", loadCount, webView.title ?? "<nil>")
        runJS()
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        status = "Fail: \(error.localizedDescription)"
        NSLog("WebKitProbe: didFail error=%@", error.localizedDescription)
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        status = "ProvFail: \(error.localizedDescription)"
        NSLog("WebKitProbe: didFailProvisional error=%@", error.localizedDescription)
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        status = "WebContent terminated"
        NSLog("WebKitProbe: webViewWebContentProcessDidTerminate")
    }
}

struct WebViewBox: UIViewRepresentable {
    let model: WebKitProbeModel

    func makeUIView(context: Context) -> WKWebView {
        NSLog("WebKitProbe: makeUIView start")
        let config = WKWebViewConfiguration()
        config.userContentController.add(model, name: "probe")
        let view = WKWebView(frame: .zero, configuration: config)
        view.navigationDelegate = model
        model.webView = view
        NSLog("WebKitProbe: WKWebView created=%@", String(describing: view))
        model.loadLocalHTML()
        return view
    }

    func updateUIView(_ uiView: WKWebView, context: Context) {}
}

struct WebKitProbeView: View {
    @StateObject private var model = WebKitProbeModel()

    var body: some View {
        VStack(spacing: 12) {
            Text("WebKit Probe").font(.title2).bold()
            Text("Status: \(model.status)").font(.subheadline)
            Text("JS: \(model.jsResult)").font(.subheadline).foregroundStyle(.blue)
            Text("JSVM: \(model.jsvmResult)").font(.caption).foregroundStyle(.purple)
            HStack(spacing: 8) {
                Button("HTML") { model.loadLocalHTML() }
                Button("Eval") { model.runJS() }
                Button("Web") { model.loadRemoteExample() }
                Button("JSVM") { model.runJSVMTest() }
            }
            .buttonStyle(.borderedProminent)
            WebViewBox(model: model)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .border(Color.gray.opacity(0.4), width: 1)
        }
        .padding(16)
        .onAppear {
            model.runJSVMTest()
        }
    }
}
