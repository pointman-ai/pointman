import SwiftUI
import XCTest
@testable import MessageBoard

/// Links in posts: file links drawn short ("↗ name at 1:21"), and what tapping one opens.
@MainActor
final class LinkTests: XCTestCase {
    /// A post as the lists preview it (Inbox, the thread list, a profile, search): its words, without Markdown's marks or a
    /// code block's fences and language (macaudit, thread 9175: "## Heading two", and "swift struct ZoomBox…").
    /// A table copies as rows of tab-separated cells, as a spreadsheet copies and pastes them (thread 649 [10049]): each
    /// cell as it reads (a link its words, no Markdown), all of it or a picked corner-to-corner block (row 0 the header).
    func testATableCopiesAsTabSeparatedRows() {
        let body = "Before\n\n| Name | Colour |\n|---|---|\n| **Cobalt** | [blue](https://example.com/blue) |\n| Ochre | Yellow |\n\nAfter"
        let tables = PostSegments.tables(body)
        XCTAssertEqual(tables.count, 1)
        XCTAssertEqual(PostSegments.tsv(tables), "Name\tColour\nCobalt\tblue\nOchre\tYellow")
        XCTAssertEqual(tables[0].tsv(rows: 1...2, columns: 1...1), "blue\nYellow")
        XCTAssertEqual(tables[0].tsv(rows: 0...0), "Name\tColour")
        XCTAssertTrue(PostSegments.tables("No table | here").isEmpty)

        let cells = TableCells()
        cells.frames = [.init(row: 0, column: 0): CGRect(x: 0, y: 0, width: 50, height: 20),
                        .init(row: 0, column: 1): CGRect(x: 50, y: 0, width: 50, height: 20),
                        .init(row: 1, column: 0): CGRect(x: 0, y: 20, width: 50, height: 20),
                        .init(row: 1, column: 1): CGRect(x: 50, y: 20, width: 50, height: 20)]
        XCTAssertEqual(cells.cell(near: CGPoint(x: 70, y: 30)), .init(row: 1, column: 1))
        XCTAssertEqual(cells.cell(near: CGPoint(x: -40, y: 90)), .init(row: 1, column: 0), "past the edge: the nearest")
        cells.picked = .init(from: .init(row: 1, column: 1), to: .init(row: 0, column: 0))
        XCTAssertTrue(cells.isPicked(.init(row: 0, column: 1)), "every cell between the corners, whichever way the drag went")
        cells.picked = .init(from: .init(row: 1, column: 1), to: .init(row: 1, column: 0))
        XCTAssertFalse(cells.isPicked(.init(row: 0, column: 0)))
        cells.pickAll()
        XCTAssertEqual(cells.picked, .init(from: .init(row: 0, column: 0), to: .init(row: 1, column: 1)))
    }

    func testAPreviewIsPlainWords() {
        XCTAssertEqual(BoardSearch.flatten("## Heading two\n\n> A quote with **bold** and `code`.\n\n- one\n- two"),
                       "Heading two A quote with bold and code. one two")
        XCTAssertEqual(BoardSearch.flatten("The zoom box:\n\n```swift\nstruct ZoomBox {}\n```\n\nand more"),
                       "The zoom box: struct ZoomBox {} and more")
    }

    /// A post's headings and quotes, which inline-only Markdown left as typed: a heading's line in bold, a quote's behind
    /// a bar; a # or > inside a line stays as it is (macaudit, thread 9175).
    func testHeadingsAndQuotesAreDrawnNotTyped() {
        XCTAssertEqual(PostBlocks.inline("## Heading two\n> A quote\n>tight\nplain #1 and > not\n   ### Third ###\n#hashtag"),
                       "**Heading two**\n\u{2502} A quote\n\u{2502} tight\nplain #1 and > not\n**Third**\n#hashtag")
        var text = AttributedString("\u{2502} quoted\nnot \u{2502} here")
        PostBlocks.quiet(&text)
        XCTAssertEqual(text.runs.filter { $0.foregroundColor != nil }.count, 1, "only the bar at a line's start")
    }

    /// A file link's moment past what an Int holds trapped as the post was drawn, for everyone who opened its
    /// thread (iobugs, thread 7376); one that isn't a number at all is only a link.
    func testAFileLinksMomentNeverCrashes() {
        for t in ["1e19", "-1e19", "1e400", "nan", "inf"] {
            let text = MessageText.linkify("see pointman://asset/5?t=\(t)", titles: [5: "city.png"])
            XCTAssertTrue(text.hasPrefix("see [↗ city.png"), text)
        }
        XCTAssertEqual(MessageText.linkify("pointman://asset/5?t=81.4", titles: [5: "city.png"]),
                       "[↗ city.png at 1:21](pointman://asset/5?t=81.4)")
        XCTAssertEqual(Fmt.timecode(1e19), "–")
        XCTAssertEqual(Fmt.timecode(3725), "1:02:05")
    }

    /// Tapping one seeks only to a moment the player can: not NaN, infinite or before the start.
    func testAFileLinkSeeksOnlyToARealMoment() {
        for t in ["nan", "inf", "-3", "1e400"] {
            XCTAssertEqual(AppModel.route(for: URL(string: "pointman://asset/5?t=\(t)")!), .asset(5, seek: nil, version: nil), t)
        }
        XCTAssertEqual(AppModel.route(for: URL(string: "pointman://asset/5?t=12.5&v=3")!), .asset(5, seek: 12.5, version: 3))
    }

    /// A todo's links read as a post's do (James, thread 649 [9103]): a thread's as its name and the post, a web
    /// page's as a link, and a tap on the text opens the todo's own link, else the first in its text.
    func testATodosLinksReadAsAPostsDo() {
        let text = TodoText.attributed("reply to pointman://thread/7991?post=8894 and https://pointman.ai", model: nil)
        let plain = String(text.characters)
        XCTAssertEqual(plain, "reply to ↗ thread 7991\u{00A0}·\u{00A0}[8894] and https://pointman.ai", plain)
        XCTAssertEqual(text.runs.compactMap(\.link).map(\.absoluteString),
                       ["pointman://thread/7991?post=8894", "https://pointman.ai"])
        XCTAssertEqual(TodoText.link(nil, in: text)?.absoluteString, "pointman://thread/7991?post=8894")
        XCTAssertEqual(TodoText.link("pointman://item/MB-12", in: text)?.absoluteString, "pointman://item/MB-12")
        XCTAssertNil(TodoText.link(nil, in: TodoText.attributed("buy milk", model: nil)))
    }

    /// A link to a post ("[8885]") is looked up for its thread first. When core doesn't answer, it says so and
    /// opens nothing, never a thread by the post's number (shipwright, thread 1018 [8900]).
    func testAPostLinkNeverOpensAThreadByItsNumber() async throws {
        let model = AppModel(api: API(baseURL: URL(string: "http://127.0.0.1:9")!, token: ""))   // nothing listens
        model.openLink(.thread(8885, focus: 8885), in: .board)
        for _ in 0..<100 where model.notice == nil { try await Task.sleep(for: .milliseconds(100)) }
        XCTAssertEqual(model.notice?.hasPrefix("Couldn't open post 8885"), true, model.notice ?? "no notice")
        XCTAssertTrue(model.paths.values.allSatisfy(\.isEmpty), "\(model.paths)")
        XCTAssertNil(model.detailRoot)
    }

    /// A doc's link at the repo's name since 7 Oct opens as its page in the app: the apps still matched
    /// jamescalam/message-board, so links in posts since opened on GitHub (iobugs, thread 7376).
    func testADocLinkAtTheRepoOpensAsItsPage() {
        Docs.pages = [:]
        defer { Docs.pages = [:] }
        XCTAssertEqual(Docs.page(for: URL(string: "https://github.com/pointman-ai/pointman/blob/main/docs/dev/apps.md")!)?.absoluteString,
                       "https://spacesheep.dev/@james/message-board-apps")
        XCTAssertNil(Docs.page(for: URL(string: "https://github.com/jamescalam/message-board/blob/main/docs/dev/apps.md")!))
    }

    /// A web address written without https:// is a link (James, thread 1018 [9947]: "spacesheep.dev/settings/api-keys"
    /// was plain text), and a file, a setting, an event, a folder, code or a URL's own path stay as they are.
    func testABareWebAddressIsALink() {
        func links(_ text: String) -> [String] {
            MessageText.attributed(text, links: [], tasks: []).runs.compactMap { $0.link?.absoluteString }
        }
        XCTAssertEqual(links("Add it at spacesheep.dev/settings/api-keys."), ["https://spacesheep.dev/settings/api-keys"])
        XCTAssertEqual(links("docs.pointman.ai/cli/ and linear.app/pointman/issue/MB-1, then"),
                       ["https://docs.pointman.ai/cli/", "https://linear.app/pointman/issue/MB-1"])
        XCTAssertEqual(links("(see github.com/pointman-ai/pointman)"), ["https://github.com/pointman-ai/pointman"])
        for plain in ["Format.swift and app.today on today.updated", "Pointman.app/Contents/MacOS/Pointman",
                      "ios/MessageBoard.xcodeproj/project.pbxproj", "mb-panelrota.git/HEAD", "~/.config/pointman/app.toml",
                      "`spacesheep.dev/settings`", "0.13.0/notes"] {
            XCTAssertEqual(links(plain), [], plain)
        }
        XCTAssertEqual(links("james@example.com/x"), ["mailto:james@example.com"], "the address, as the parser links it")
        XCTAssertEqual(links("https://spacesheep.dev/a?next=docs.pointman.ai/b"), ["https://spacesheep.dev/a?next=docs.pointman.ai/b"])
        XCTAssertEqual(links("[the keys](https://spacesheep.dev/settings/api-keys)"), ["https://spacesheep.dev/settings/api-keys"])
    }

    // MARK: jumps to a post (James, thread 649 [14218])

    /// The iPhone: a link to a post in the thread on top of its stack goes there in that thread, rather than pushing the
    /// thread again over itself (each link to a post in the open thread stacked another copy of it).
    func testALinkIntoTheThreadOnTopDoesntPushItAgain() async throws {
        let model = try JumpBoard.model()
        model.columns = false                       // the iPhone's stack, on any simulator (an iPad's model starts in columns)
        model.tab = .board
        model.paths[.board] = [.thread(5000)]
        model.openLink(.thread(5000, focus: 5262), in: .board)
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertEqual(model.paths[.board], [.thread(5000)])
    }

    /// The iPad: a jump to a post in the thread its tile shows lands every time. A link to a post in it; the same link
    /// again after scrolling away (it did nothing, its post unchanged); a post further back than the loaded page (loaded
    /// back to); a post in a side thread (its side thread opens in a tile beside); a gone one, which says so.
    func testAJumpInTheTilesLandsEveryTime() async throws {
        let model = try JumpBoard.model()
        model.columns = true
        let kept = try XCTUnwrap(UserDefaults(suiteName: "jump-tiles"))
        kept.removePersistentDomain(forName: "jump-tiles")
        let tiles = TouchTiles(defaults: kept, key: "tiles")
        tiles.set(tiles.focused, content: .thread(5000))
        model.detailRoot = .thread(5000)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.rootViewController = UIHostingController(rootView: NavigationStack { TilesView() }.environment(model).environment(tiles).lookScheme())
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        func scrolls(_ v: UIView) -> [UIScrollView] { ((v as? UIScrollView).map { [$0] } ?? []) + v.subviews.flatMap(scrolls) }
        /// the thread's scroll view: the tallest
        func thread() -> UIScrollView? { scrolls(window).max { $0.contentSize.height < $1.contentSize.height } }
        func bottom(_ s: UIScrollView) -> CGFloat { s.contentSize.height + s.adjustedContentInset.bottom - s.bounds.height }
        func settled() async throws -> CGFloat {             // where it stopped, once it has
            var last = CGFloat.nan
            for _ in 0..<30 {
                try await Task.sleep(for: .milliseconds(250))
                let now = thread()?.contentOffset.y ?? 0
                if abs(now - last) < 1 { return now }
                last = now
            }
            return last
        }
        for _ in 0..<40 where (thread()?.contentSize.height ?? 0) < 1500 { try await Task.sleep(for: .milliseconds(250)) }
        let scroll = try XCTUnwrap(thread())
        /// where it is once a jump has had time to start (a moment after the link) and has stopped
        func landed() async throws -> CGFloat {
            try await Task.sleep(for: .milliseconds(1200))
            return try await settled()
        }
        scroll.setContentOffset(CGPoint(x: 0, y: bottom(scroll)), animated: false)       // at the newest post
        let start = try await settled()

        model.openLink(.thread(5000, focus: 5262))
        let there = try await landed()
        XCTAssertGreaterThan(start - there, 300, "a link to a post in the open thread scrolls up to it")

        scroll.setContentOffset(CGPoint(x: 0, y: bottom(scroll)), animated: false)       // scrolled away, to the newest
        let away = try await settled()
        model.openLink(.thread(5000, focus: 5262))
        let back = try await landed()
        XCTAssertGreaterThan(away - back, 300, "the same link again, after scrolling away, goes back to it")
        XCTAssertLessThan(abs(back - there), 150, "to where it went the first time")

        model.openLink(.thread(5000, focus: 5010))
        let further = try await landed()
        XCTAssertEqual(model.threadCache[5000]?.posts.contains { $0.id == 5010 }, true, "a post further back than the loaded page is loaded")
        XCTAssertLessThan(further, scroll.contentSize.height * 0.25, "and gone to, near the thread's start")

        model.openLink(.thread(5000, focus: 5400))
        for _ in 0..<20 where !tiles.tree.leaves.contains(where: { $0.content == .side(5000, root: 5290) }) {
            try await Task.sleep(for: .milliseconds(250))
        }
        XCTAssertTrue(tiles.tree.leaves.contains { $0.content == .side(5000, root: 5290) }, "a post in a side thread opens its side thread")

        model.notice = nil
        model.openLink(.thread(5000, focus: 5401))
        for _ in 0..<20 where model.notice == nil { try await Task.sleep(for: .milliseconds(250)) }
        XCTAssertEqual(model.notice?.contains("5401"), true, "a post that's gone says so: \(model.notice ?? "no notice")")
    }
}

/// A stand-in core for jumps: thread 5000 of 300 posts (5000 its first, 5299 its newest), its newest 50 first and the rest
/// paged back newest first, as core pages them; a side thread under 5290 with 5400 in it; post 5401 gone.
@MainActor
enum JumpBoard {
    nonisolated static func at(_ id: Int) -> String {
        ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: 1_792_300_000 + Double(id % 1000) * 60))
    }

    nonisolated static func post(_ id: Int) -> String {
        let side = id == 5400 ? 5290 : nil
        let by = id % 2 == 0 ? #"{"id": "mem_1", "handle": "james", "name": "James", "kind": "person"}"#
            : #"{"id": "mem_2", "handle": "loupe", "name": "Loupe", "kind": "agent"}"#
        let text = side == nil ? "Post \(id) of the long thread." : "Reply \(id) in the side thread."
        var extra = side.map { #", "side_of": "post_\#($0)", "reply_to": "post_\#($0)""# } ?? ""
        if id == 5290 { extra = #", "side": {"count": 1, "last_at": "\#(at(5400))", "last_id": "post_5400", "people": ["james"], "unread": 0}"# }
        return #"{"id": "post_\#(id)", "thread": "thr_5000", "channel": "ch_3", "author": \#(by), "text": "\#(text)", "created_at": "\#(at(id))"\#(extra)}"#
    }

    static func model() throws -> AppModel {
        let api = API(baseURL: URL(string: "https://jumps-\(UUID().uuidString).example")!, token: "mb_test")
        let model = AppModel(api: api)
        let me = #"{"id": "mem_1", "handle": "james", "name": "James", "kind": "person", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#
        let head = #"{"id": "thr_5000", "channel": "ch_3", "title": "Jumps", "created_at": "\#(at(5000))", "replies": 299, "last_post_at": "\#(at(5299))", "posts": [\#((5250...5299).map(post).joined(separator: ", "))], "earlier": "c5250"}"#
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            let query = Dictionary((URLComponents(string: "https://core" + path)?.queryItems ?? []).map { ($0.name, $0.value ?? "") },
                                   uniquingKeysWith: { a, _ in a })
            if path.hasSuffix("/me") { return (200, Data(me.utf8)) }
            if method == "GET", path.contains("/threads/thr_5000/posts") {
                if query["side_of"] == "post_5290" { return (200, Data(#"{"items": [\#(post(5290)), \#(post(5400))]}"#.utf8)) }
                guard let cursor = query["after"], cursor.hasPrefix("c"), let before = Int(cursor.dropFirst()) else {
                    return (200, Data(#"{"items": []}"#.utf8))
                }
                let limit = Int(query["limit"] ?? "") ?? 200, from = max(5000, before - limit)
                let next = from > 5000 ? #", "next": "c\#(from)""# : ""
                return (200, Data(#"{"items": [\#((from..<before).reversed().map(post).joined(separator: ", "))]\#(next)}"#.utf8))
            }
            if method == "GET", path.contains("/threads/thr_5000") { return (200, Data(head.utf8)) }
            if method == "GET", path.contains("/posts/post_5401") { return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8)) }
            if method == "GET", let r = path.range(of: "/posts/post_"), let id = Int(path[r.upperBound...].prefix { $0.isNumber }) {
                let thread = #"{"id": "thr_5000", "channel": "ch_3", "title": "Jumps", "created_at": "\#(at(5000))", "replies": 299}"#
                return (200, Data(#"{"post": \#(post(id)), "thread": \#(thread)}"#.utf8))   // a post and its thread, as core answers getPost
            }
            if method == "GET", path.contains("/follows") { return (200, Data("[]".utf8)) }
            if method == "POST" { return (204, Data()) }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let people = [("james", "James", "person"), ("loupe", "Loupe", "agent")]
        model.members = try people.enumerated().map { i, p in
            try API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: ["id": i + 1, "handle": p.0, "name": p.1, "kind": p.2]))
        }
        model.me = model.members.first
        Directory.shared.learn(members: model.members)
        model.channels = [try API.decoder.decode(Channel.self, from: JSONSerialization.data(withJSONObject: [
            "id": 3, "name": "board-eng", "kind": "channel", "created_at": 1, "unread": 0, "last_read": 0, "mentions": 0, "title": "board-eng"]))]
        return model
    }
}
