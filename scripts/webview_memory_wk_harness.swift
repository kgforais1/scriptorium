// Minimal WKWebView host for the Phase 3 webview memory measurement.
// Usage: wk-harness <url> <stub-js> <result-json> <timeout> <width> <height>
//        <expected-indicator> <expected-loaded> <require-worker:1|0> <quiet-ms>
//        <expected-worker-pages>

import AppKit
import Foundation
import WebKit

func errorJSON(_ key: String, _ message: String) -> String {
    guard let data = try? JSONSerialization.data(withJSONObject: [key: message]),
          let text = String(data: data, encoding: .utf8) else {
        return "{\"serialization_error\":true}"
    }
    return text
}

final class Harness: NSObject, WKScriptMessageHandler, WKNavigationDelegate {
    let resultPath: String
    let webView: WKWebView
    let window: NSWindow
    let expectedIndicator: String
    let expectedLoaded: Int
    let requireWorker: Bool
    let expectedWorkerPages: Int
    let quietMs: Double
    let timeout: Double
    var wrote = false
    var timeoutPayload: String?
    var polling = false
    var lastActivity: Int?
    var stableSince: Date?
    var lastStatus = ""

    init(
        url: URL,
        stubSource: String,
        resultPath: String,
        timeout: Double,
        width: Int,
        height: Int,
        expectedIndicator: String,
        expectedLoaded: Int,
        requireWorker: Bool,
        quietMs: Double,
        expectedWorkerPages: Int
    ) {
        self.resultPath = resultPath
        self.expectedIndicator = expectedIndicator
        self.expectedLoaded = expectedLoaded
        self.requireWorker = requireWorker
        self.quietMs = quietMs
        self.timeout = timeout
        self.expectedWorkerPages = expectedWorkerPages

        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.userContentController.addUserScript(
            WKUserScript(source: stubSource, injectionTime: .atDocumentStart, forMainFrameOnly: true)
        )
        let frame = NSRect(x: 0, y: 0, width: width, height: height)
        self.webView = WKWebView(frame: frame, configuration: config)
        self.window = NSWindow(
            contentRect: frame,
            styleMask: [.titled, .closable],
            backing: .buffered,
            defer: false
        )
        super.init()
        config.userContentController.add(self, name: "phase3")
        self.webView.navigationDelegate = self
        self.window.title = "Webview memory measurement"
        self.window.contentView = self.webView
        self.window.center()
        self.window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        self.webView.load(URLRequest(url: url))

        Timer.scheduledTimer(withTimeInterval: 0.1, repeats: true) { [weak self] _ in
            self?.poll()
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + timeout) { [weak self] in
            guard let self = self, !self.wrote else { return }
            if self.timeoutPayload == nil {
                let status = self.lastStatus.isEmpty ? "null" : self.lastStatus
                self.timeoutPayload = "{\"timeout\":true,\"status\":\(status)}"
            }
            if let payload = self.timeoutPayload {
                _ = self.publish(payload)
            }
            print("PHASE3_TIMEOUT")
            fflush(stdout)
        }
    }

    func poll() {
        if wrote { return }
        if let payload = timeoutPayload {
            _ = publish(payload)
            return
        }
        if polling { return }
        polling = true
        webView.evaluateJavaScript("window.__phase3Status ? window.__phase3Status() : ''") { [weak self] value, _ in
            guard let self = self else { return }
            self.polling = false
            if self.wrote || self.timeoutPayload != nil { return }
            guard let text = value as? String, !text.isEmpty,
                  let data = text.data(using: .utf8),
                  let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
                return
            }
            self.lastStatus = text
            let ready = (obj["ready"] as? String) == "true"
            let turning = (obj["turning"] as? String) == "false"
            let indicator = obj["indicator"] as? String
            let loaded = (obj["loaded"] as? Int) ?? 0
            let inflight = (obj["inflight"] as? Int) ?? 0
            let workerReady = (obj["workerReady"] as? Bool) ?? false
            let workerPages = (obj["workerPages"] as? Int) ?? 0
            let activity = (obj["activity"] as? Int) ?? 0
            let condition =
                ready && turning && indicator == self.expectedIndicator &&
                loaded >= self.expectedLoaded && inflight == 0 &&
                workerPages >= self.expectedWorkerPages &&
                (!self.requireWorker || workerReady)
            if condition {
                if self.lastActivity != activity || self.stableSince == nil {
                    self.lastActivity = activity
                    self.stableSince = Date()
                } else if let since = self.stableSince,
                          Date().timeIntervalSince(since) >= self.quietMs / 1000.0 {
                    self.finish()
                }
            } else {
                self.lastActivity = activity
                self.stableSince = nil
            }
        }
    }

    func finish() {
        if wrote || timeoutPayload != nil { return }
        webView.evaluateJavaScript("window.__phase3Snapshot ? window.__phase3Snapshot() : ''") { [weak self] value, error in
            guard let self = self, !self.wrote, self.timeoutPayload == nil else { return }
            if let text = value as? String, !text.isEmpty {
                self.writeResult(text)
                if self.wrote {
                    print("PHASE3_DONE")
                    fflush(stdout)
                }
            } else {
                let msg = error.map { String(describing: $0) } ?? "empty snapshot"
                self.writeResult(errorJSON("snapshot_error", msg))
                print("PHASE3_SNAPSHOT_ERROR:\(msg)")
                fflush(stdout)
            }
        }
    }

    @discardableResult
    func publish(_ text: String) -> Bool {
        if wrote { return true }
        do {
            try text.write(toFile: resultPath, atomically: true, encoding: .utf8)
            wrote = true
            fflush(stdout)
            return true
        } catch {
            fputs("write failed: \(error)\n", stderr)
            fflush(stdout)
            return false
        }
    }

    func writeResult(_ text: String) {
        if wrote || timeoutPayload != nil { return }
        _ = publish(text)
    }

    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        if let body = message.body as? String {
            print("PHASE3_LOG:\(body)")
            fflush(stdout)
        }
    }

    func webView(
        _ webView: WKWebView,
        decidePolicyFor navigationAction: WKNavigationAction,
        decisionHandler: @escaping (WKNavigationActionPolicy) -> Void
    ) {
        guard let url = navigationAction.request.url,
              url.scheme == "http",
              url.host == "127.0.0.1" else {
            decisionHandler(.cancel)
            return
        }
        decisionHandler(.allow)
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        writeResult(errorJSON("navigation_error", error.localizedDescription))
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        writeResult(errorJSON("provisional_navigation_error", error.localizedDescription))
    }
}

let args = CommandLine.arguments
guard args.count >= 12 else {
    fputs(
        "usage: wk-harness <url> <stub-js> <result-json> <timeout> <width> <height> "
            + "<expected-indicator> <expected-loaded> <require-worker:1|0> <quiet-ms> "
            + "<expected-worker-pages>\n",
        stderr
    )
    exit(2)
}
guard let url = URL(string: args[1]) else {
    fputs("bad url: \(args[1])\n", stderr)
    exit(2)
}
let stubSource: String
do {
    stubSource = try String(contentsOfFile: args[2], encoding: .utf8)
} catch {
    fputs("cannot read stub: \(error)\n", stderr)
    exit(2)
}
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let harness = Harness(
    url: url,
    stubSource: stubSource,
    resultPath: args[3],
    timeout: Double(args[4]) ?? 120,
    width: Int(args[5]) ?? 1280,
    height: Int(args[6]) ?? 820,
    expectedIndicator: args[7],
    expectedLoaded: Int(args[8]) ?? 1,
    requireWorker: args[9] == "1",
    quietMs: Double(args[10]) ?? 1000,
    expectedWorkerPages: Int(args[11]) ?? 0
)
withExtendedLifetime(harness) {
    app.run()
}
