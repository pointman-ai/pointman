import SwiftUI
import WebKit

// Our docs inside the apps (James, 868 [1922]): a link to a Spacesheep page, or to one of our docs on
// GitHub that has a page, opens in the app as the rendered page instead of in the browser. Which
// docs have pages, and where, comes from core (GET /v1/workspaces/{ws}/docs, refreshed by
// AppModel.refreshDocs); before core has said, the pages published by hand are the fallback. The pages are private, so the first one asks for a Spacesheep sign-in, kept from then on:
// the iPhone shows them in Safari's in-app view (where Google's sign-in works too), the Mac in a web
// view in the thread's column. A doc with no page yet still opens on GitHub. Shared with the Mac.

enum Docs {
    /// docs/dev pages published on Spacesheep by hand (docs/dev/tools/spaces.json); README is the index.
    static let published: Set<String> = ["agents-mcp", "api", "apps", "arch-prd", "architecture", "cli",
                                         "mac-agent", "operations", "overview", "server"]
    static let repo = "jamescalam/message-board"
    static let index = "docs/dev/README.md"

    /// Core's pages, by the doc's path in the repo (docs/dev/extensions.md); empty until core has said.
    nonisolated(unsafe) static var pages: [String: URL] = [:]

    /// Takes core's list of docs (`source` nil is the index).
    static func learn(_ docs: [(source: String?, page: String)]) {
        var known: [String: URL] = [:]
        for doc in docs {
            if let url = URL(string: doc.page), url.scheme == "https" { known[doc.source ?? index] = url }
        }
        pages = known
    }

    /// The page to show in the app for a link, or nil to open it as before.
    static func page(for url: URL) -> URL? {
        guard let host = url.host?.lowercased(), url.scheme == "https" else { return nil }
        if host == "spacesheep.dev" || host.hasSuffix(".spacesheep.dev") { return url }
        guard host == "github.com" || host == "www.github.com" else { return nil }
        // /jamescalam/message-board/blob/<any branch or commit>/<path>
        let parts = url.path.split(separator: "/").map(String.init)
        guard parts.count >= 5, "\(parts[0])/\(parts[1])" == repo, parts[2] == "blob" else { return nil }
        let path = parts[4...].joined(separator: "/")
        var page: URLComponents?
        if let known = pages[path] {
            page = URLComponents(url: known, resolvingAgainstBaseURL: false)
        } else if parts.count == 7, parts[4] == "docs", parts[5] == "dev", parts[6].hasSuffix(".md") {
            let name = String(parts[6].dropLast(3))
            if let space = name == "README" ? "docs" : published.contains(name) ? name : nil {
                page = URLComponents(string: "https://spacesheep.dev/@james/message-board-\(space)")
            }
        }
        guard var page else { return nil }
        if let fragment = url.fragment, !fragment.hasPrefix("L") { page.fragment = fragment }   // a heading, not a line
        return page.url
    }
}

#if os(macOS)
/// A doc page in the Mac's detail column: the page, with Back, Reload and Open in Browser.
struct DocPageView: View {
    let url: URL
    @State private var page = WebPageModel()

    var body: some View {
        DocWebView(url: url, page: page)
            .navigationTitle(page.title.isEmpty ? (url.host ?? "Doc") : page.title)
            .toolbar {
                ToolbarItemGroup {
                    Button { page.web?.goBack() } label: { Image(systemName: "chevron.backward") }
                        .disabled(!page.canGoBack).help("Back")
                    Button { page.web?.reload() } label: { Image(systemName: "arrow.clockwise") }.help("Reload")
                    Button { NSWorkspace.shared.open(page.web?.url ?? url) } label: { Image(systemName: "safari") }
                        .help("Open in Browser")
                }
            }
            .overlay(alignment: .top) {
                if page.loading { ProgressView().controlSize(.small).padding(Space.s) }
            }
    }
}

@Observable final class WebPageModel {
    var title = ""
    var loading = false
    var canGoBack = false
    @ObservationIgnored weak var web: WKWebView?
}

/// WKWebView with the default (persistent) website data, so a sign-in lasts.
struct DocWebView: NSViewRepresentable {
    let url: URL
    let page: WebPageModel

    func makeNSView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .default()
        let web = WKWebView(frame: .zero, configuration: config)
        web.navigationDelegate = context.coordinator
        web.allowsBackForwardNavigationGestures = true
        page.web = web
        web.load(URLRequest(url: url))
        return web
    }

    func updateNSView(_ web: WKWebView, context: Context) {}

    func makeCoordinator() -> Coordinator { Coordinator(page) }

    final class Coordinator: NSObject, WKNavigationDelegate {
        let page: WebPageModel
        init(_ page: WebPageModel) { self.page = page }
        func webView(_ web: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) { update(web, loading: true) }
        func webView(_ web: WKWebView, didFinish navigation: WKNavigation!) { update(web, loading: false) }
        func webView(_ web: WKWebView, didFail navigation: WKNavigation!, withError error: Error) { update(web, loading: false) }
        private func update(_ web: WKWebView, loading: Bool) {
            page.loading = loading
            page.title = web.title ?? ""
            page.canGoBack = web.canGoBack
        }
    }
}
#endif
