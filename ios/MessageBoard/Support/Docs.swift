import SwiftUI
import WebKit

// Our docs inside the apps (James, 868 [1922]): a link to a Spacesheep page, or to one of our docs on
// GitHub that has a page, opens in the app as the rendered page instead of in the browser. Which
// docs have pages, and where, comes from core (GET /v1/workspaces/{ws}/docs, refreshed by
// AppModel.refreshDocs); before core has said, the pages published by hand are the fallback. The pages are private, so the first one asks for a Spacesheep sign-in, kept from then on:
// the iPhone shows them in Safari's in-app view (where Google's sign-in works too), the Mac above the
// channel, in its column, or filling the window (James, 1018 [2376]). A doc with no page yet still
// opens on GitHub. Shared with the Mac.

enum Docs {
    /// docs/dev pages published on Spacesheep by hand (docs/dev/tools/spaces.json); README is the index.
    static let published: Set<String> = ["agents-mcp", "api", "apps", "arch-prd", "architecture", "cli",
                                         "mac-agent", "operations", "overview", "server"]
    /// the repo the docs are in (it moved here from jamescalam/message-board on 7 Oct)
    static let repo = "pointman-ai/pointman"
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

