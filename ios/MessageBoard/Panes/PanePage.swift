import SwiftUI
import WebKit

// A `page` pane (docs/dev/panes.md, "On the node" and "Safety"): HTML its node serves, for what
// blocks can't do yet (a Spacesheep page, a Blender preview). The web view only ever loads
// `pointman-pane://<pane>/…`, which this app answers with the pane's own frames: `pane_ctl get` out,
// the node's `pane file` back (in parts for a big one; shipwright, channel 5179 [5267]/[5271]). So the
// page never sees a token and has no network at all beyond its pane: every answer carries a CSP naming
// that origin alone, and a navigation anywhere else is stopped (a link the person taps opens in the
// browser instead). The only way out is `window.postMessage({kind, block, value})`, which becomes
// the pane's `input`; the way in is the node's `message` frames, each handed to the page as data (never script) in a
// `pointman` event (EXT-220). Nothing is kept: each page view has its own non-persistent data store.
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

    /// the file a page URL asks for, under its pane (nil for anything else); `..` and `.` go
    static func path(_ url: URL, pane: String) -> String? {
        guard url.scheme == scheme, url.host == pane else { return nil }
        let parts = url.path.split(separator: "/").filter { $0 != ".." && $0 != "." }
        return parts.isEmpty ? "index.html" : parts.joined(separator: "/")
    }

    /// Only the pane's own origin, for everything; inline script and style, since pages are built that way.
    /// `'self'`, not `pointman-pane://pane_12`: a CSP host can't hold `_`, so WebKit dropped that source and every script.
    static let policy = "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; "
        + "img-src 'self' data: blob:; media-src 'self' blob:; font-src 'self' data:; connect-src 'self'; "
        + "frame-src 'none'; form-action 'none'; base-uri 'none'"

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

/// A page's `message`s (EXT-220), in the order they came: held while its page loads (at most `most`, the oldest going
/// past that), then handed to it, and straight on after.
struct PanePageInbox {
    static let most = 64
    private(set) var waiting: [Any] = []
    private var deliver: ((Any) -> Void)?

    mutating func take(_ data: Any) {
        if let deliver { return deliver(data) }
        waiting.append(data)
        if waiting.count > Self.most { waiting.removeFirst() }
    }

    /// the page has loaded: what waited goes now, in order, and the rest as it comes
    mutating func loaded(_ deliver: @escaping (Any) -> Void) {
        self.deliver = deliver
        let held = waiting
        waiting = []
        held.forEach(deliver)
    }

    /// it's loading again, or gone: messages wait
    mutating func unloaded() { deliver = nil }

    /// A message's data as the page gets it, `e.detail`: an argument WebKit passes as data, never run as script.
    static let dispatch = #"window.dispatchEvent(new CustomEvent("pointman", {detail: detail}));"#
}

/// Answers the web view's `pointman-pane://` loads with the pane's own frames, and the pane's CSP.
final class PanePageLoader: NSObject, WKURLSchemeHandler {
    let pane: PaneSession
    private var running: [ObjectIdentifier: Task<Void, Never>] = [:]

    init(pane: PaneSession) { self.pane = pane }

    func webView(_ webView: WKWebView, start task: any WKURLSchemeTask) {
        guard let url = task.request.url, let path = PanePageSandbox.path(url, pane: pane.id) else {
            task.didFailWithError(URLError(.unsupportedURL))
            return
        }
        let key = ObjectIdentifier(task)
        running[key] = Task { @MainActor [weak self, pane] in
            defer { self?.running[key] = nil }
            do {
                let file = try await pane.get(path)
                guard !Task.isCancelled else { return }
                let headers = ["Content-Security-Policy": PanePageSandbox.policy, "Content-Type": file.type,
                               "Content-Length": String(file.data.count)]
                let answer = HTTPURLResponse(url: url, statusCode: file.status, httpVersion: "HTTP/1.1", headerFields: headers)
                    ?? URLResponse(url: url, mimeType: file.type, expectedContentLength: file.data.count, textEncodingName: nil)
                task.didReceive(answer)
                task.didReceive(file.data)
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
    let pane: PaneSession
    let path: String
    #if os(macOS)
    /// loaded by itself, unless the last launch stopped responding while pages loaded (PageLoads)
    @State private var asked = PageLoads.automatic
    @Environment(\.panelFocused) private var panelFocused
    #endif

    /// the page takes the keys while its panel has the focus (MB-619); a phone's page takes a tap
    private var takesKeys: Bool {
        #if os(macOS)
        panelFocused && pane.phase.takesInput
        #else
        false
        #endif
    }

    var body: some View {
        if let start = PanePageSandbox.url(pane: pane.id, path: path) {
            #if os(macOS)
            if asked {
                page(start)
            } else {
                HeldPage(name: pane.title ?? "\(pane.ext)'s page") { asked = true }
            }
            #else
            page(start)
            #endif
        } else {
            ContentUnavailableView("Can't show this page", systemImage: "doc.questionmark")
        }
    }

    private func page(_ start: URL) -> some View {
        PaneWebView(pane: pane, start: start, keys: takesKeys) { pane.send($0) }
            .disabled(!pane.phase.takesInput)
            .accessibilityIdentifier("pane-page")
    }
}

#if os(macOS)
typealias PaneWebRepresentable = NSViewRepresentable
#else
typealias PaneWebRepresentable = UIViewRepresentable
#endif

struct PaneWebView: PaneWebRepresentable {
    let pane: PaneSession
    let start: URL
    /// its panel has the focus: the page takes the keys as it gets it (MB-619), not the panel left
    var keys = false
    let send: (PaneInput) -> Void

    func makeCoordinator() -> Coordinator { Coordinator(pane: pane.id, session: pane, send: send) }

    private func make(_ context: Context) -> WKWebView {
        let config = WKWebViewConfiguration.board()
        config.websiteDataStore = .nonPersistent()
        config.setURLSchemeHandler(PanePageLoader(pane: pane), forURLScheme: PanePageSandbox.scheme)
        config.userContentController.addUserScript(WKUserScript(source: PanePageSandbox.bridge, injectionTime: .atDocumentStart,
                                                                forMainFrameOnly: true))
        config.userContentController.add(context.coordinator, name: "pointman")
        let web = WKWebView(frame: .zero, configuration: config)
        web.navigationDelegate = context.coordinator
        web.uiDelegate = context.coordinator
        #if os(macOS)
        PageLoads.starting()                            // marked until the app shows it got through
        #endif
        web.load(URLRequest(url: start))
        return web
    }

    #if os(macOS)
    func makeNSView(context: Context) -> WKWebView { make(context) }
    func updateNSView(_ web: WKWebView, context: Context) {
        context.coordinator.send = send
        defer { context.coordinator.keys = keys }
        guard keys, !context.coordinator.keys else { return }
        DispatchQueue.main.async { web.window?.makeFirstResponder(web) }     // drawn by then
    }
    static func dismantleNSView(_ web: WKWebView, coordinator: Coordinator) {
        coordinator.session?.pageInbox.unloaded()
        web.configuration.userContentController.removeScriptMessageHandler(forName: "pointman")
    }
    #else
    func makeUIView(context: Context) -> WKWebView { make(context) }
    func updateUIView(_ web: WKWebView, context: Context) { context.coordinator.send = send }
    static func dismantleUIView(_ web: WKWebView, coordinator: Coordinator) {
        coordinator.session?.pageInbox.unloaded()
        web.configuration.userContentController.removeScriptMessageHandler(forName: "pointman")
    }
    #endif

    final class Coordinator: NSObject, WKNavigationDelegate, WKUIDelegate, WKScriptMessageHandler {
        let pane: String
        /// where the node's `message`s for the page wait (EXT-220)
        weak var session: PaneSession?
        var send: (PaneInput) -> Void
        /// whether its panel had the focus at the last update: the page takes the keys as it gets it
        var keys = false

        init(pane: String, session: PaneSession? = nil, send: @escaping (PaneInput) -> Void) {
            self.pane = pane
            self.session = session
            self.send = send
        }

        @MainActor func webView(_ web: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
            session?.pageInbox.unloaded()
        }

        @MainActor func webView(_ web: WKWebView, didFinish navigation: WKNavigation!) {
            session?.pageInbox.loaded { [weak web] data in
                web?.callAsyncJavaScript(PanePageInbox.dispatch, arguments: ["detail": data], in: nil, in: .page)
            }
        }

        func webView(_ web: WKWebView, decidePolicyFor action: WKNavigationAction,
                     decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void) {
            if PanePageSandbox.allows(action.request.url, pane: pane) {
                guard action.targetFrame == nil else { return decisionHandler(.allow) }
                decisionHandler(.cancel)                    // a new tab's link: here, never WebKit's new window (PageLinks)
                web.load(action.request)
                return
            }
            // a link the person tapped opens in their browser, or the board's own (a channel, a task, a machine) in the app,
            // as a docs page's do (PageLinks, MB-660); nothing else leaves the pane
            if action.navigationType == .linkActivated, let url = action.request.url,
               ["http", "https"].contains(url.scheme) || AppModel.schemes.contains(url.scheme ?? "") {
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

extension WKWebViewConfiguration {
    /// A web view's settings with WebKit's single sign-on check off. WebKit asks the system's SSO
    /// (AppSSO, through AuthKit) about each page it opens, on the main thread; on 9 Oct, from 16:25 UTC,
    /// that ask never came back, and the Mac app froze at launch as its page panels loaded: three
    /// launches in a row, an older build too (optimisation sprint, channel 6216). The board's pages
    /// never sign in through an SSO extension. It's a private WebKit setting, so the Mac's only (not in an app
    /// for review), and skipped where it isn't there.
    static func board() -> WKWebViewConfiguration {
        let config = WKWebViewConfiguration()
        #if os(macOS)                                   // the freeze was the Mac's; no private API in the iOS app
        let set = Selector(("_setExtensibleSSOEnabled:"))
        if config.preferences.responds(to: set) {
            typealias Setter = @convention(c) (AnyObject, Selector, Bool) -> Void
            unsafeBitCast(config.preferences.method(for: set), to: Setter.self)(config.preferences, set, false)
        }
        #endif
        return config
    }
}

/// Where a page's link goes, decided before WebKit's own new-window path: that path runs the single sign-on
/// check board() turns off, and stops the app when it finds it off (EXC_BREAKPOINT in trySOAuthorization).
/// That was James's crash, opening his workspace from the console in a page panel: a `target=_blank` link
/// (Mac build 202610150020; shipwright, channel 9793 [10687]). A link meant for a new tab or window opens in
/// the same view instead, and one for an app (pointman://, mailto:), tapped, goes to that app.
@MainActor enum PageLinks {
    static func decide(_ action: WKNavigationAction, in web: WKWebView,
                       _ decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void) {
        if let url = action.request.url, let scheme = url.scheme, !WKWebView.handlesURLScheme(scheme) {
            decisionHandler(.cancel)
            if action.navigationType == .linkActivated { open(url) }
        } else if action.targetFrame == nil {
            decisionHandler(.cancel)
            web.load(action.request)
        } else {
            decisionHandler(.allow)
        }
    }

    static func open(_ url: URL) {
        #if os(macOS)
        NSWorkspace.shared.open(url)
        #else
        UIApplication.shared.open(url)
        #endif
    }
}
