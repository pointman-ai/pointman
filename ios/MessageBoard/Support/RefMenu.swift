import SwiftUI

// A row that opens one thing as a whole (a post, a thread, a run) names others too: who wrote it, its channel,
// the tasks, people and links in its text. James: "every place in the ui that references an object, including in
// chat messages, should be clickable to go to that thing" (thread 22216 [22626], MB-660). A face or a name drawn
// as its own view is a RefLink, which takes its own tap inside the row. Links inside a run of text can't: the
// row's button takes the tap. So the row's menu (a long press, a right click) opens each thing it names.

/// One thing a row names, as its menu offers it: "Open @loupe", "Open #board-eng", "Open MB-12".
struct RefTarget: Hashable {
    let title: String
    let url: URL
    let symbol: String

    init(_ title: String, _ url: URL, symbol: String = "arrow.up.forward.square") {
        self.title = title
        self.url = url
        self.symbol = symbol
    }

    /// someone's profile, by handle
    static func member(_ handle: String, name: String? = nil) -> RefTarget {
        let at = handle.hasPrefix("@") ? handle : "@" + handle
        return RefTarget(name.map { $0.isEmpty ? at : $0 } ?? at, Ref.member(handle), symbol: "person.crop.circle")
    }

    /// a channel's threads; a DM by its people's names
    static func channel(_ id: Int, name: String) -> RefTarget {
        RefTarget(name.isEmpty ? "channel \(id)" : name, URL(string: "pointman://channel/\(id)")!, symbol: "number")
    }

    /// a machine and its node, by name, with its state when the app knows it (Ref.machine once refchip's is in)
    static func machine(_ name: String) -> RefTarget {
        RefTarget(name, URL(string: "pointman://machine/\(name.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? name)")!,
                  symbol: "desktopcomputer")
    }

    /// a run, by its id (Ref.run once refchip's is in)
    static func run(_ id: Int) -> RefTarget {
        RefTarget("run_\(id)", URL(string: "pointman://run/run_\(id)")!, symbol: "figure.walk.motion")
    }

    /// an extension, by its id (Ref.ext once refchip's is in); a publisher's "jamescalam/youtube" by its own part
    static func ext(_ id: String) -> RefTarget {
        let own = id.split(separator: "/").last.map(String.init) ?? id
        return RefTarget(own, URL(string: "pointman://extension/\(own.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? own)")!,
                         symbol: "puzzlepiece.extension")
    }

    /// a thread, by its title
    static func thread(_ id: Int, title: String?) -> RefTarget {
        RefTarget(title.map { $0.isEmpty ? "thread \(id)" : "“\($0)”" } ?? "thread \(id)", Ref.thread(id),
                  symbol: "bubble.left.and.bubble.right")
    }
}

enum RefTargets {
    /// how many of a text's links a menu offers
    static let limit = 8

    /// Every link in a text as the app draws it (TextMemo), once each, in order: tasks, people, threads, posts,
    /// files and web pages. A link's words are its title ("MB-12", "@loupe", "↗ cut.mp4"); a web link's, its host.
    static func links(in text: AttributedString, limit: Int = limit) -> [RefTarget] {
        var out: [RefTarget] = []
        var seen = Set<URL>()
        for run in text.runs {
            guard let url = run.link, !seen.contains(url) else { continue }
            seen.insert(url)
            var words = String(text[run.range].characters).trimmingCharacters(in: .whitespacesAndNewlines)
            if words.hasPrefix("↗") { words = String(words.dropFirst()).trimmingCharacters(in: .whitespaces) }
            if words.count > 40 { words = String(words.prefix(39)) + "…" }
            let web = url.scheme == "http" || url.scheme == "https"
            if words.isEmpty || (web && words.hasPrefix("http")) { words = url.host() ?? url.absoluteString }
            out.append(RefTarget(words, url, symbol: symbol(url)))
            if out.count == limit { break }
        }
        return out
    }

    /// A post's text, as a list's preview of it draws it (TextMemo.attributed).
    @MainActor
    static func links(inPost body: String, limit: Int = limit) -> [RefTarget] {
        body.isEmpty ? [] : links(in: TextMemo.attributed(body), limit: limit)
    }

    /// the menu's glyph for a link, by what it opens
    static func symbol(_ url: URL) -> String {
        guard AppModel.schemes.contains(url.scheme ?? "") else { return "safari" }
        switch url.host() {
        case "item": return "checklist"
        case "member": return "person.crop.circle"
        case "thread", "message": return "bubble.left.and.bubble.right"
        case "channel": return "number"
        case "asset": return "doc"
        case "machine", "node": return "desktopcomputer"
        case "run": return "figure.walk.motion"
        case "terminal": return "terminal"
        case "call": return "phone"
        case "workflow": return "point.3.connected.trianglepath.dotted"
        case "project": return "folder"
        case "extension": return "puzzlepiece.extension"
        default: return "arrow.up.forward.square"
        }
    }
}

/// The menu items that open each thing a row names, after the row's own: one "Open …" each, the first `limit`.
struct RefMenuItems: View {
    @Environment(\.openURL) private var openURL
    /// in a card's sheet on iOS (CardSheet): it goes first, so what's opened isn't behind it
    @Environment(\.closeCardSheet) private var closeCardSheet
    let targets: [RefTarget]

    init(_ targets: [RefTarget]) {
        var seen = Set<URL>()
        self.targets = targets.filter { seen.insert($0.url).inserted }
    }

    var body: some View {
        ForEach(targets, id: \.url) { target in
            Button {
                closeCardSheet?()
                openURL(target.url)
            } label: { Label("Open \(target.title)", systemImage: target.symbol) }
        }
    }
}

/// Links in a sheet or a popover go where they say with it out of the way first, rather than opening behind it: a
/// post's links (openURL) and RefLinks (closeCardSheet) alike (MB-660).
struct LinksLeaveSheet: ViewModifier {
    @Environment(\.openURL) private var openURL
    @Environment(\.dismiss) private var dismiss

    func body(content: Content) -> some View {
        content
            .environment(\.openURL, OpenURLAction { url in
                dismiss()
                openURL(url)
                return .handled
            })
            .environment(\.closeCardSheet) { dismiss() }
    }
}

extension View {
    /// its links leave the sheet or popover it's in (LinksLeaveSheet)
    func linksLeaveSheet() -> some View { modifier(LinksLeaveSheet()) }
}
