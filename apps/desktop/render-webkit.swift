import AppKit
import Darwin
import WebKit

private let protocolVersion = "spider.webkit.v1"

private struct RenderRequest: Decodable {
    let version: String
    let url: URL
    let userAgent: String
    let html: String
    let headers: [String: String]
}

private struct RenderResult: Encodable {
    let version = protocolVersion
    let engineVersion: String
    var html: String? = nil
    var error: String? = nil
}

@MainActor
private final class Renderer: NSObject, WKNavigationDelegate {
    private let webView: WKWebView
    private let request: RenderRequest
    private var navigation: WKNavigation?
    private var allowedInitialNavigation = false

    init(request: RenderRequest) {
        self.request = request
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        webView = WKWebView(frame: CGRect(x: 0, y: 0, width: 1280, height: 800), configuration: configuration)
        super.init()
        webView.navigationDelegate = self
        webView.customUserAgent = request.userAgent
    }

    func start() {
        var headers = request.headers
        let mime = headers["content-type"]?.split(separator: ";").first?.trimmingCharacters(in: .whitespaces).lowercased()
        headers["content-type"] = mime == "application/xhtml+xml" ? "application/xhtml+xml; charset=utf-8" : "text/html; charset=utf-8"
        guard let response = HTTPURLResponse(url: request.url, statusCode: 200, httpVersion: nil, headerFields: headers) else {
            finish(error: "Could not prepare the original HTTP response.")
        }
        navigation = webView.loadSimulatedRequest(URLRequest(url: request.url), response: response, responseData: Data(request.html.utf8))
        Task {
            try? await Task.sleep(for: .seconds(12))
            finish(error: "WebKit rendering timed out.")
        }
    }

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
        guard let frame = action.targetFrame else { return .cancel }
        if !frame.isMainFrame {
            return ["http", "https", "about"].contains(action.request.url?.scheme) ? .allow : .cancel
        }
        // The crawler has already validated and fetched the main response.
        guard !allowedInitialNavigation, action.request.url == request.url else { return .cancel }
        allowedInitialNavigation = true
        return .allow
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        guard self.navigation == navigation else { return }
        Task {
            do {
                // A fixed post-load wait gives initial asynchronous requests time to update the DOM.
                try await Task.sleep(for: .milliseconds(500))
                let result = try await webView.evaluateJavaScript("""
                    (() => {
                        const html = document.documentElement.outerHTML;
                        return new TextEncoder().encode(html).length <= 4194304 ? html : null;
                    })()
                    """, in: nil, contentWorld: .defaultClient)
                guard let html = result as? String else {
                    finish(error: "Rendered HTML exceeds 4 MiB.")
                }
                finish(html: html)
            } catch {
                finish(error: "WebKit could not capture the rendered HTML.")
            }
        }
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: any Error) {
        if self.navigation == navigation { finish(error: "WebKit navigation failed.") }
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: any Error) {
        if self.navigation == navigation { finish(error: "WebKit could not load the page.") }
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        finish(error: "The WebKit content process stopped.")
    }
}

private func finish(html: String? = nil, error: String? = nil) -> Never {
    let version = Bundle(identifier: "com.apple.WebKit")?.infoDictionary?["CFBundleVersion"] as? String ?? "Unknown"
    let result = RenderResult(engineVersion: version, html: html, error: error)
    do {
        try FileHandle.standardOutput.write(contentsOf: JSONEncoder().encode(result))
        exit(0)
    } catch {
        exit(1)
    }
}

@main
private struct RenderTool {
    @MainActor static func main() {
        // Bound the lifetime even if WebKit or the main run loop stops responding.
        alarm(18)
        do {
            let data = try FileHandle.standardInput.readToEnd() ?? Data()
            let request = try JSONDecoder().decode(RenderRequest.self, from: data)
            guard request.version == protocolVersion,
                  ["http", "https"].contains(request.url.scheme), request.url.host != nil else {
                finish(error: "Invalid WebKit rendering request.")
            }
            NSApplication.shared.setActivationPolicy(.prohibited)
            let renderer = Renderer(request: request)
            renderer.start()
            withExtendedLifetime(renderer) { RunLoop.main.run() }
        } catch {
            finish(error: "Could not read the WebKit rendering request.")
        }
    }
}
