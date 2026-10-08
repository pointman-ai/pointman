import SwiftUI
import WebKit

// A `page` pane (docs/dev/panes.md, "On the node" and "Safety"): HTML its node serves, for what
// blocks can't do yet (a Spacesheep page, a Blender preview). The web view only ever loads
// `pointman-pane://<pane>/…`, which this app answers from core's `/v1/panes/<pane>/page/…` with its own
// token, so the page never sees the token and has no network beyond its own pane: every answer carries
// a CSP naming that origin alone, and a navigation anywhere else is stopped (a link the person taps opens
// in the browser instead). The only way out is `window.postMessage({kind, block, value})`, which
// becomes the pane's `input`. Nothing is kept: each page view has its own non-persistent data store.
// Shared with the Mac.

enum PanePageSandbox {
    static let scheme = "pointman-pane"

    /// where the web view starts: the page's path under the pane's own origin
    static func url(pane: String, path: String) -> URL? {
        var parts = URLComponents()
        parts.scheme = scheme
        parts.host = pane
        parts.path = "/" + path.drop(while: { $0 == "/" })
        return parts.url
    }

    /// core's address for a page URL, or nil for anything not under this pane
    static func coreURL(_ url: URL, pane: String, api: API) -> URL? {
        guard url.scheme == scheme, url.host == pane else { return nil }
        let path = url.path.split(separator: "/").filter { $0 != ".." && $0 != "." }.joined(separator: "/")
        var parts = URLComponents(url: api.baseURL.appending(path: "v1/panes/\(pane)/page/\(path)"), resolvingAgainstBaseURL: false)
        parts?.percentEncodedQuery = URLComponents(url: url, resolvingAgainstBaseURL: false)?.percentEncodedQuery
        return parts?.url
    }

    /// Only the pane's own origin, for everything; inline script and style, since pages are built that way.
    static func policy(pane: String) -> String {
        let me = "\(scheme)://\(pane)"
        return "default-src \(me); script-src \(me) 'unsafe-inline'; style-src \(me) 'unsafe-inline'; "
            + "img-src \(me) data: blob:; media-src \(me) blob:; font-src \(me) data:; connect-src \(me); "
            + "frame-src 'none'; form-action 'none'; base-uri 'none'"
    }

    /// May the web view go there? Its own pane only.
    static func allows(_ url: URL?, pane: String) -> Bool {
        guard let url else { return false }
        if url.absoluteString == "about:blank" { return true }
        return url.scheme == scheme && url.host == pane
    }

    /// `postMessage`'s data as an input, or nil if it isn't one.
    static func input(_ body: Any) -> PaneInput? {
        guard let m = body as? [String: Any], let kind = m["kind"] as? String,
              let block = m["block"] as? String, !block.isEmpty else { return nil }
        let value = m["value"].flatMap { $0 is NSNull ? nil : PaneJSON.value($0) }
        switch kind {
        case "tap": return .tap(block: block, value: value)
        case "submit":
            guard case .object(let values)? = value else { return nil }
            return .submit(block: block, values: values)
        case "select":
            guard let v = value?.string else { return nil }
            return .select(block: block, value: v)
        case "scroll_end": return .scrollEnd(block: block)
        default: return nil
        }
    }

    /// in the page before its own scripts: `window.postMessage({kind, block, value})` reaches the app
    static let bridge = """
    (function () {
      var post = function (m) { try { window.webkit.messageHandlers.pointman.postMessage(m); } catch (e) {} };
      window.addEventListener('message', function (e) { if (e.source === window && e.data && e.data.kind) post(e.data); });
    })();
    """
}

/// Answers the web view's `pointman-pane://` loads from core, with the app's token and the pane's CSP.
final class PanePageLoader: NSObject, WKURLSchemeHandler {
    let pane: String
    let api: API
    private var running: [ObjectIdentifier: Task<Void, Never>] = [:]

    init(pane: String, api: API) {
        self.pane = pane
        self.api = api
    }

    func webView(_ webView: WKWebView, start task: any WKURLSchemeTask) {
        guard let url = task.request.url, let core = PanePageSandbox.coreURL(url, pane: pane, api: api) else {
            task.didFailWithError(URLError(.unsupportedURL))
            return
        }
        var req = URLRequest(url: core)
        req.httpMethod = task.request.httpMethod ?? "GET"
        req.httpBody = task.request.httpBody
        req.setValue("Bearer \(api.token)", forHTTPHeaderField: "Authorization")
        let key = ObjectIdentifier(task)
        running[key] = Task { @MainActor [weak self] in
            defer { self?.running[key] = nil }
            do {
                let (data, response) = try await URLSession.shared.data(for: req)
                guard !Task.isCancelled else { return }
                let status = (response as? HTTPURLResponse)?.statusCode ?? 200
                var headers = ["Content-Security-Policy": PanePageSandbox.policy(pane: self?.pane ?? "")]
                headers["Content-Type"] = (response as? HTTPURLResponse)?.value(forHTTPHeaderField: "Content-Type")
                    ?? "application/octet-stream"
                let answer = HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: headers)
                    ?? URLResponse(url: url, mimeType: nil, expectedContentLength: data.count, textEncodingName: nil)
                task.didReceive(answer)
                task.didReceive(data)
                task.didFinish()
            } catch {
                guard !Task.isCancelled else { return }
                task.didFailWithError(error)
            }
        }
    }

    func webView(_ webView: WKWebView, stop task: any WKURLSchemeTask) {
        running.removeValue(forKey: ObjectIdentifier(task))?.cancel()
    }
}

/// The page itself, greyed with inputs off while the node is away (pages keep nothing, so that's only
/// until it closes).
struct PanePageView: View {
    @Environment(AppModel.self) private var model
    let pane: PaneSession
    let path: String

    var body: some View {
        if let api = model.api, let start = PanePageSandbox.url(pane: pane.id, path: path) {
            PaneWebView(pane: pane.id, start: start, api: api) { pane.send($0) }
                .disabled(!pane.phase.takesInput)
                .accessibilityIdentifier("pane-page")
        } else {
            ContentUnavailableView("Can't show this page", systemImage: "doc.questionmark")
        }
    }
}

#if os(macOS)
typealias PaneWebRepresentable = NSViewRepresentable
#else
typealias PaneWebRepresentable = UIViewRepresentable
#endif

struct PaneWebView: PaneWebRepresentable {
    let pane: String
    let start: URL
    let api: API
    let send: (PaneInput) -> Void

    func makeCoordinator() -> Coordinator { Coordinator(pane: pane, send: send) }

    private func make(_ context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.setURLSchemeHandler(PanePageLoader(pane: pane, api: api), forURLScheme: PanePageSandbox.scheme)
        config.userContentController.addUserScript(WKUserScript(source: PanePageSandbox.bridge, injectionTime: .atDocumentStart,
                                                                forMainFrameOnly: true))
        config.userContentController.add(context.coordinator, name: "pointman")
        let web = WKWebView(frame: .zero, configuration: config)
        web.navigationDelegate = context.coordinator
        web.uiDelegate = context.coordinator
        web.load(URLRequest(url: start))
        return web
    }

    #if os(macOS)
    func makeNSView(context: Context) -> WKWebView { make(context) }
    func updateNSView(_ web: WKWebView, context: Context) { context.coordinator.send = send }
    static func dismantleNSView(_ web: WKWebView, coordinator: Coordinator) {
        web.configuration.userContentController.removeScriptMessageHandler(forName: "pointman")
    }
    #else
    func makeUIView(context: Context) -> WKWebView { make(context) }
    func updateUIView(_ web: WKWebView, context: Context) { context.coordinator.send = send }
    static func dismantleUIView(_ web: WKWebView, coordinator: Coordinator) {
        web.configuration.userContentController.removeScriptMessageHandler(forName: "pointman")
    }
    #endif

    final class Coordinator: NSObject, WKNavigationDelegate, WKUIDelegate, WKScriptMessageHandler {
        let pane: String
        var send: (PaneInput) -> Void

        init(pane: String, send: @escaping (PaneInput) -> Void) {
            self.pane = pane
            self.send = send
        }

        func webView(_ web: WKWebView, decidePolicyFor action: WKNavigationAction,
                     decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void) {
            if PanePageSandbox.allows(action.request.url, pane: pane) { return decisionHandler(.allow) }
            // a link the person tapped opens in their browser; nothing else leaves the pane
            if action.navigationType == .linkActivated, let url = action.request.url, ["http", "https"].contains(url.scheme) {
                #if os(macOS)
                NSWorkspace.shared.open(url)
                #else
                UIApplication.shared.open(url)
                #endif
            }
            decisionHandler(.cancel)
        }

        /// no new windows (target=_blank, window.open)
        func webView(_ web: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
                     for action: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? { nil }

        func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
            guard message.frameInfo.isMainFrame, PanePageSandbox.allows(message.frameInfo.request.url, pane: pane),
                  let input = PanePageSandbox.input(message.body) else { return }
            send(input)
        }
    }
}
