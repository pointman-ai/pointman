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
    /// back to); a post in a side thread (its side thread opens beside the thread inside its tile); a gone one, which says so.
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
        let side = SideRef(thread: 5000, root: 5290)
        for _ in 0..<20 where tiles.sides.side(in: tiles.focused) != side { try await Task.sleep(for: .milliseconds(250)) }
        XCTAssertEqual(tiles.sides.side(in: tiles.focused), side, "a post in a side thread opens its side thread in the thread's tile")
        XCTAssertEqual(tiles.count, 1, "beside the thread, inside its tile (James, thread 649 [18017])")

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

/// Posts linked to tasks (MB-526, MB-527): a post's task chip, what it opens, the card's Posts and a project's Auto mode,
/// from a stand-in core answering autoproj/core's shape (thread 14876 [14903], [14908], [14916]).
@MainActor
final class TaskLinkTests: XCTestCase {
    private let task = #"{"id": "item_12", "ref": "PFE-12", "title": "Ship the relay", "state": "In progress", "category": "active"}"#

    nonisolated private func post(_ id: Int, thread: Int = 700, text: String = "On it", extra: String = "") -> String {
        #"{"id": "post_\#(id)", "thread": "thr_\#(thread)", "channel": "ch_3", "author": {"id": "mem_2", "handle": "loupe", "name": "Loupe", "kind": "agent"}, "text": "\#(text)", "created_at": "2026-10-19T14:\#(String(format: "%02d", id % 60)):00Z"\#(extra)}"#
    }

    private func decoded<T: Decodable>(_ type: T.Type, _ json: String) throws -> T {
        try JSONDecoder().decode(T.self, from: Data(json.utf8))
    }

    /// core's `item` on a post and on a thread becomes their task; a post without one has none
    func testAPostsItemIsItsTask() throws {
        let linked = try XCTUnwrap(V1Models.message(try decoded(BoardV1.Post.self, post(701, extra: #", "item": \#(task)"#))))
        XCTAssertEqual(linked.task, PostTask(id: "item_12", ref: "PFE-12", title: "Ship the relay", state: "In progress", category: "active"))
        XCTAssertNil(V1Models.message(try decoded(BoardV1.Post.self, post(702)))?.task)
        let thread = try decoded(BoardV1.Thread.self, #"{"id": "thr_700", "channel": "ch_3", "title": "PFE-12 · Ship the relay", "created_at": "2026-10-19T14:00:00Z", "replies": 2, "item": \#(task)}"#)
        XCTAssertEqual(V1Models.thread(thread)?.task?.ref, "PFE-12")
        // drawn from an event too (LivePosts), with the rest of what a post answers
        var live = try XCTUnwrap(V1Models.message(try decoded(BoardV1.Post.self, post(703))))
        V1Models.answers(try decoded(BoardV1.Post.self, post(703, extra: #", "item": \#(task)"#)), into: &live)
        XCTAssertEqual(live.task?.id, "item_12")
    }

    /// core's own answers (autoproj/core a7c53adc on a local core, 19 Oct: a post with `item` PFE-1 in thread Relays, one in
    /// PFE-1's own thread, `auto` on): each decodes into what the apps draw.
    func testCoresOwnAnswersDecode() throws {
        let item = try decoded(BoardV1.Item.self, #"{"id":"item_2","ref":"PFE-1","slug":"ship-the-singapore-relay","level":"task","kind":"task","title":"Ship the Singapore relay","body":null,"state":"Backlog","category":"backlog","outcome":null,"held":null,"owner":null,"lead":null,"team":null,"goal":null,"doers":[],"reviewers":[],"parent":"item_1","project":"PFE","sprint":null,"milestone":null,"needs":[],"relates":[],"duplicates":[],"links":[],"done_when":["pr.merged"],"priority":null,"estimate":null,"start":null,"target":null,"deadline":null,"why":null,"appetite":null,"hill":null,"labels":[],"rank":"r","x":{},"attention":[],"working":[],"progress":null,"thread":"thr_5","channel":null,"ready":true,"auto":false,"post_count":1,"revision":2,"created_at":"2026-10-19T15:26:11.009Z","updated_at":"2026-10-19T15:26:11.055Z","started_at":null,"closed_at":null}"#)
        XCTAssertEqual(item.ref, "PFE-1")
        XCTAssertEqual(item.postCount, 1, "its own thread's post isn't counted")
        let page = try decoded(OldComponents.Schemas.PagePostInThread.self, #"{"items":[{"post":{"id":"post_2","thread":"thr_1","channel":"ch_2","author":{"id":"mem_1","handle":"james","name":"James Briggs","kind":"human","avatar_url":null},"text":"The Singapore relay is up.","created_at":"2026-10-19T15:26:11.034Z","edited_at":null,"kind":"message","files":[],"reactions":[],"mentions":[],"decision":null,"secret_request":null,"chart":null,"machine":null,"extension":null,"blocks":null,"blocks_version":null,"question":null,"permission":null,"spawn":null,"reply_to":null,"side_of":null,"also_in_thread":false,"reply_quote":null,"side":null,"item":{"id":"item_2","ref":"PFE-1","title":"Ship the Singapore relay","state":"Backlog","category":"backlog"}},"thread":{"id":"thr_1","channel":"ch_2","title":"Relays","created_at":"2026-10-19T15:26:11.024Z","last_post_at":"2026-10-19T15:26:11.047Z","replies":3,"started_by":{"id":"mem_1","handle":"james","name":"James Briggs","kind":"human","avatar_url":null},"preview":"Relays for the editors' Macs: where are we?","unread":0,"mentions":0,"read_through":"post_4","last_post":{"author":{"id":"mem_1","handle":"james","name":"James Briggs","kind":"human","avatar_url":null},"text":"Good.","at":"2026-10-19T15:26:11.047Z"},"file_count":0,"first_file":null,"sync":null,"item":null,"present":null,"status":null,"posts":null,"earlier":null,"pins":null,"runs":null,"available":null}}],"next":null}"#)
        let entries = page.items.compactMap(TaskPosts.entry)
        XCTAssertEqual(entries.map(\.id), [2])
        XCTAssertEqual(entries.first?.threadTitle, "Relays")
        XCTAssertEqual(entries.first?.message.task?.ref, "PFE-1")
        XCTAssertEqual(entries.first?.jump, PostJump(thread: 1, post: 2))
        XCTAssertNil(page.next)
        let own = try XCTUnwrap(V1Models.thread(try decoded(BoardV1.Thread.self, #"{"id":"thr_5","channel":"ch_3","title":"PFE-1 \u00b7 Ship the Singapore relay","created_at":"2026-10-19T15:26:11.054Z","last_post_at":"2026-10-19T15:26:11.058Z","replies":1,"started_by":{"id":"mem_1","handle":"james","name":"James Briggs","kind":"human","avatar_url":null},"preview":"Talk about PFE-1 here.","unread":0,"mentions":0,"read_through":"post_6","last_post":{"author":{"id":"mem_1","handle":"james","name":"James Briggs","kind":"human","avatar_url":null},"text":"Comment on the task itself.","at":"2026-10-19T15:26:11.058Z"},"file_count":0,"first_file":null,"sync":null,"item":{"id":"item_2","ref":"PFE-1","title":"Ship the Singapore relay","state":"Backlog","category":"backlog"},"present":[],"status":[],"posts":null,"earlier":null,"pins":null,"runs":null,"available":null}"#)))
        XCTAssertEqual(own.task, PostTask(id: "item_2", ref: "PFE-1", title: "Ship the Singapore relay", state: "Backlog", category: "backlog"))
        let project = try decoded(BoardV1.Item.self, #"{"id":"item_1","ref":"PFE","slug":"pointman-for-editors","level":"project","kind":"project","title":"Pointman for Editors","body":null,"state":"Planned","category":"todo","outcome":null,"held":null,"owner":null,"lead":null,"team":null,"goal":null,"doers":[],"reviewers":[],"parent":null,"project":"PFE","sprint":null,"milestone":null,"needs":[],"relates":[],"duplicates":[],"links":[],"done_when":[],"priority":null,"estimate":null,"start":null,"target":null,"deadline":null,"why":null,"appetite":null,"hill":null,"labels":[],"rank":"i","x":{},"attention":[],"working":[],"progress":{"backlog":2},"thread":null,"channel":null,"ready":true,"auto":true,"post_count":0,"revision":2,"created_at":"2026-10-19T15:26:11.000Z","updated_at":"2026-10-19T15:26:11.088Z","started_at":null,"closed_at":null}"#)
        XCTAssertEqual(project.level, "project")
        XCTAssertEqual(project.auto, true)
        let posts = try decoded(OldComponents.Schemas.PagePostOut.self, #"{"items":[{"id":"post_4","thread":"thr_1","channel":"ch_2","author":{"id":"mem_1","handle":"james","name":"James Briggs","kind":"human","avatar_url":null},"text":"Good.","created_at":"2026-10-19T15:26:11.047Z","edited_at":null,"kind":"message","files":[],"reactions":[],"mentions":[],"decision":null,"secret_request":null,"chart":null,"machine":null,"extension":null,"blocks":null,"blocks_version":null,"question":null,"permission":null,"spawn":null,"reply_to":null,"side_of":null,"also_in_thread":false,"reply_quote":null,"side":null,"item":null},{"id":"post_3","thread":"thr_1","channel":"ch_2","author":{"id":"mem_1","handle":"james","name":"James Briggs","kind":"human","avatar_url":null},"text":"Next: the cost guard.","created_at":"2026-10-19T15:26:11.041Z","edited_at":null,"kind":"message","files":[],"reactions":[],"mentions":[],"decision":null,"secret_request":null,"chart":null,"machine":null,"extension":null,"blocks":null,"blocks_version":null,"question":null,"permission":null,"spawn":null,"reply_to":null,"side_of":null,"also_in_thread":false,"reply_quote":null,"side":null,"item":{"id":"item_3","ref":"PFE-2","title":"Relay costs on the dashboard","state":"Backlog","category":"backlog"}},{"id":"post_2","thread":"thr_1","channel":"ch_2","author":{"id":"mem_1","handle":"james","name":"James Briggs","kind":"human","avatar_url":null},"text":"The Singapore relay is up.","created_at":"2026-10-19T15:26:11.034Z","edited_at":null,"kind":"message","files":[],"reactions":[],"mentions":[],"decision":null,"secret_request":null,"chart":null,"machine":null,"extension":null,"blocks":null,"blocks_version":null,"question":null,"permission":null,"spawn":null,"reply_to":null,"side_of":null,"also_in_thread":false,"reply_quote":null,"side":null,"item":{"id":"item_2","ref":"PFE-1","title":"Ship the Singapore relay","state":"Backlog","category":"backlog"}},{"id":"post_1","thread":"thr_1","channel":"ch_2","author":{"id":"mem_1","handle":"james","name":"James Briggs","kind":"human","avatar_url":null},"text":"Relays for the editors' Macs: where are we?","created_at":"2026-10-19T15:26:11.024Z","edited_at":null,"kind":"message","files":[],"reactions":[],"mentions":[],"decision":null,"secret_request":null,"chart":null,"machine":null,"extension":null,"blocks":null,"blocks_version":null,"question":null,"permission":null,"spawn":null,"reply_to":null,"side_of":null,"also_in_thread":false,"reply_quote":null,"side":null,"item":null}],"next":null}"#)
        XCTAssertEqual(posts.items.compactMap { V1Models.message($0) }.map { $0.task?.ref }, [nil, "PFE-2", "PFE-1", nil])
    }

    /// The chip: on any post about a task, and on a thread's first post, but not on a reply about the task the thread is
    /// about (its own thread's posts all carry it).
    func testTheChipLeavesRepliesAboutTheThreadsTaskAlone() throws {
        let root = try XCTUnwrap(V1Models.message(try decoded(BoardV1.Post.self, post(700, extra: #", "item": \#(task)"#))))
        let reply = try XCTUnwrap(V1Models.message(try decoded(BoardV1.Post.self, post(705, extra: #", "item": \#(task)"#))))
        let other = #"{"id": "item_13", "ref": "PFE-13", "title": "Docs", "state": "Todo", "category": "todo"}"#
        let elsewhere = try XCTUnwrap(V1Models.message(try decoded(BoardV1.Post.self, post(706, extra: #", "item": \#(other)"#))))
        let none = try XCTUnwrap(V1Models.message(try decoded(BoardV1.Post.self, post(707))))
        XCTAssertNil(root.threadId)
        XCTAssertEqual(PostTask.chip(on: root, threadTask: "item_12")?.ref, "PFE-12", "a thread's first post says what it's about")
        XCTAssertNil(PostTask.chip(on: reply, threadTask: "item_12"), "a reply about the thread's own task")
        XCTAssertEqual(PostTask.chip(on: elsewhere, threadTask: "item_12")?.ref, "PFE-13", "a reply about another task")
        XCTAssertEqual(PostTask.chip(on: reply, threadTask: nil)?.ref, "PFE-12", "a thread about no task")
        XCTAssertNil(PostTask.chip(on: none, threadTask: "item_12"))
    }

    /// It opens the task as a ref typed in a post does: `pointman://item/PFE-12`, else by its id; and reads as a sentence.
    func testTheChipOpensTheTaskAsARefDoes() throws {
        let chip = PostTask(id: "item_12", ref: "PFE-12", title: "Ship the relay", state: "In progress", category: "active")
        let link = try XCTUnwrap(chip.link)
        XCTAssertEqual(link.absoluteString, "pointman://item/PFE-12")
        XCTAssertEqual(AppModel.route(for: link), .item("PFE-12"))
        XCTAssertEqual(PostTask(id: "item_9", ref: nil, title: "Loose", state: "Todo", category: "todo").link?.absoluteString,
                       "pointman://item/item_9")
        XCTAssertEqual(TaskChip.words(chip), "Task PFE-12, In progress: Ship the relay")
        XCTAssertEqual(TaskChip.words(PostTask(id: "item_9", ref: nil, title: "Loose", state: "Todo", category: "todo")), "Task, Todo: Loose")
    }

    /// The card opened by a ref (a chip, a link) finds its item once it's loaded: the store keeps items by id.
    func testACardOpenedByItsRefFindsItsItem() throws {
        let model = AppModel(api: API(baseURL: URL(string: "https://tasks-\(UUID().uuidString).example")!, token: "mb_test"))
        let item = try decoded(BoardV1.Item.self, #"{"id": "item_12", "ref": "PFE-12", "level": "task", "kind": "task", "title": "Ship the relay", "state": "In progress", "category": "active", "rank": "a", "ready": true, "revision": 3, "created_at": "2026-10-19T14:00:00Z", "updated_at": "2026-10-19T14:00:00Z", "post_count": 4}"#)
        XCTAssertNil(model.projects.item("PFE-12"))
        model.projects.took(item)
        XCTAssertEqual(model.projects.item("PFE-12")?.id, "item_12")
        XCTAssertEqual(model.projects.item("item_12")?.ref, "PFE-12")
        XCTAssertEqual(model.projects.item("PFE-12")?.postCount, 4)
        XCTAssertNil(model.projects.item("PFE-1"))
    }

    /// The card's Posts: newest first, the item's own thread left out, a page at a time (`next` back as `after`); each a
    /// jump to its place (a side thread's at its root, beside it); a refresh puts new ones on top and keeps the pages shown.
    func testTheCardsPostsComeAPageAtATime() async throws {
        let api = API(baseURL: URL(string: "https://tasks-\(UUID().uuidString).example")!, token: "mb_test")
        let asked = Locked<[String]>([])
        let newest = Locked(820)
        let thread = #"{"id": "thr_700", "channel": "ch_3", "title": "Relay work", "created_at": "2026-10-19T14:00:00Z", "replies": 9}"#
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            asked.withLock { $0.append("\(method) \(path)") }
            let query = Dictionary((URLComponents(string: "https://core" + path)?.queryItems ?? []).map { ($0.name, $0.value ?? "") },
                                   uniquingKeysWith: { a, _ in a })
            guard path.contains("/items/item_12/posts") else { return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8)) }
            let top = newest.withLock { $0 }
            let ids = query["after"] == "post_811" ? [810, 809] : Array(stride(from: top, to: top - 10, by: -1))
            let next = query["after"] == "post_811" ? "" : #", "next": "post_\#(top - 9)""#
            let items = ids.map { id in
                #"{"post": \#(self.post(id, extra: id == 815 ? #", "side_of": "post_814""# : "")), "thread": \#(thread)}"#
            }
            return (200, Data(#"{"items": [\#(items.joined(separator: ", "))]\#(next)}"#.utf8))
        })
        let posts = TaskPosts()
        await posts.load(BoardV1(api), item: "item_12", ws: "ws_1")
        XCTAssertEqual(posts.entries.map(\.id), Array(stride(from: 820, to: 810, by: -1)))
        XCTAssertEqual(posts.next, "post_811")
        let first = try XCTUnwrap(asked.withLock { $0.first })
        XCTAssertTrue(first.hasPrefix("GET /v1/workspaces/ws_1/items/item_12/posts?"), first)
        XCTAssertTrue(first.contains("elsewhere=true") && first.contains("limit=10") && !first.contains("after="), first)
        XCTAssertEqual(posts.entries.first?.threadTitle, "Relay work")
        XCTAssertEqual(posts.entries.first?.jump, PostJump(thread: 700, post: 820))
        XCTAssertEqual(posts.entries.first { $0.id == 815 }?.jump, PostJump(thread: 700, post: 815, root: 814))

        await posts.load(BoardV1(api), item: "item_12", ws: "ws_1", more: true)
        XCTAssertTrue(asked.withLock { $0.last ?? "" }.contains("after=post_811"))
        XCTAssertEqual(posts.entries.count, 12)
        XCTAssertNil(posts.next)
        let calls = asked.withLock { $0.count }
        await posts.load(BoardV1(api), item: "item_12", ws: "ws_1", more: true)        // the end: nothing more to ask
        XCTAssertEqual(asked.withLock { $0.count }, calls)

        newest.withLock { $0 = 822 }                                                  // two new ones, then a refresh
        await posts.load(BoardV1(api), item: "item_12", ws: "ws_1")
        XCTAssertEqual(posts.entries.map(\.id), Array(stride(from: 822, to: 808, by: -1)), "new ones on top, the pages shown kept")
        XCTAssertNil(posts.failed)
        XCTAssertEqual(TaskPosts.title(12), "Posts · 12")
        XCTAssertEqual(TaskPosts.title(0), "Posts")
    }

    /// A core without MB-528 (a cell not upgraded yet) answers the posts' route 404: the card leaves its Posts out, with no
    /// error line; and its projects don't say `auto`, so the switch is off and disabled, saying why (loupe, 14876 [15015]).
    func testAnOlderCoreHidesPostsAndAutoMode() async throws {
        let api = API(baseURL: URL(string: "https://tasks-\(UUID().uuidString).example")!, token: "mb_test")
        BoardV1.answer(api, with: StubTransport { _, _, _ in (404, Data(#"{"detail": "Not Found"}"#.utf8)) })
        let posts = TaskPosts()
        await posts.load(BoardV1(api), item: "item_12", ws: "ws_1")
        XCTAssertTrue(posts.missing)
        XCTAssertNil(posts.failed)
        XCTAssertTrue(posts.entries.isEmpty)
        let older = try decoded(BoardV1.Item.self, #"{"id": "item_1", "ref": "PFE", "level": "project", "kind": "project", "title": "Pointman for Editors", "state": "Active", "category": "active", "rank": "a", "ready": true, "revision": 1, "created_at": "2026-10-19T14:00:00Z", "updated_at": "2026-10-19T14:00:00Z"}"#)
        XCTAssertFalse(ProjectSettingsView.hasAutoMode(older))
        var newer = older
        newer.auto = false
        XCTAssertTrue(ProjectSettingsView.hasAutoMode(newer), "off, but core has it")
        XCTAssertFalse(ProjectSettingsView.hasAutoMode(nil))
        XCTAssertEqual(ProjectSettingsView.olderCore, "This board's core doesn't have auto mode yet")
    }

    /// A card in a sheet (a Project panel's on the iPhone and iPad): a post opened from its Posts puts the sheet away, then
    /// shows the post at its place, never behind the sheet (loupe, 14876 [15015]). The card's own sheet (CardSheet), its row
    /// activated as VoiceOver would.
    func testAPostFromACardInASheetPutsTheSheetAway() async throws {
        let api = API(baseURL: URL(string: "https://tasks-\(UUID().uuidString).example")!, token: "mb_test")
        let model = AppModel(api: api)
        model.columns = false
        let me = #"{"id": "mem_1", "handle": "james", "name": "James Briggs", "kind": "human", "workspaces": [{"id": "ws_1", "slug": "james", "name": "James", "role": "owner"}]}"#
        let card = #"{"id": "item_12", "ref": "PFE-12", "level": "task", "kind": "task", "title": "Ship the relay", "state": "In progress", "category": "active", "rank": "a", "ready": true, "revision": 3, "created_at": "2026-10-19T14:00:00Z", "updated_at": "2026-10-19T14:00:00Z", "post_count": 1}"#
        let thread = #"{"id": "thr_700", "channel": "ch_3", "title": "Relay work", "created_at": "2026-10-19T14:00:00Z", "replies": 9}"#
        let page = #"{"items": [{"post": \#(post(705, extra: #", "item": \#(task)"#)), "thread": \#(thread)}]}"#
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            if path.hasSuffix("/me") { return (200, Data(me.utf8)) }
            if method == "GET", path.contains("/items/item_12/posts") { return (200, Data(page.utf8)) }
            if method == "GET", path.contains("/evidence") { return (200, Data("[]".utf8)) }
            if method == "GET", path.contains("/items/PFE-12") { return (200, Data(card.utf8)) }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        struct Host: View {
            @State var card: String? = "PFE-12"
            var body: some View { Color.clear.modifier(CardSheet(card: $card)) }
        }
        // SwiftUI makes its accessibility elements only while something reads them: automation on, as XCUITest and
        // Cash App's AccessibilitySnapshot turn it on (the simulator's libAccessibility), off again after
        typealias SetFlag = @convention(c) (Int32) -> Void
        typealias GetFlag = @convention(c) () -> Int32
        let ax = dlopen("/usr/lib/libAccessibility.dylib", RTLD_NOW)
        let setAutomation = dlsym(ax, "_AXSSetAutomationEnabled").map { unsafeBitCast($0, to: SetFlag.self) }
        let was = dlsym(ax, "_AXSAutomationEnabled").map { unsafeBitCast($0, to: GetFlag.self)() } ?? 0
        setAutomation?(1)
        defer { setAutomation?(was) }
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        let host = UIHostingController(rootView: Host().environment(model))
        window.rootViewController = host
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        /// its accessibility identifier: SwiftUI's elements have one without saying they're UIAccessibilityIdentification
        func identifier(_ o: NSObject) -> String? {
            (o as? UIAccessibilityIdentification)?.accessibilityIdentifier
                ?? (o.responds(to: NSSelectorFromString("accessibilityIdentifier")) ? o.value(forKey: "accessibilityIdentifier") as? String : nil)
        }
        /// a view or accessibility element by its identifier, SwiftUI's included
        func element(_ id: String, in root: NSObject, depth: Int = 0) -> NSObject? {
            guard depth < 80 else { return nil }
            if identifier(root) == id { return root }
            var children = (root as? UIView)?.subviews ?? []
            var more: [NSObject] = (root.accessibilityElements as? [NSObject]) ?? []
            if more.isEmpty {
                let n = root.accessibilityElementCount()
                if n != NSNotFound, n > 0 { more = (0..<n).compactMap { root.accessibilityElement(at: $0) as? NSObject } }
            }
            children += more.compactMap { $0 as? UIView }
            for c in children as [NSObject] + more.filter({ !($0 is UIView) }) {
                if let found = element(id, in: c, depth: depth + 1) { return found }
            }
            return nil
        }
        var row: NSObject?
        for _ in 0..<40 where row == nil {
            try await Task.sleep(for: .milliseconds(250))
            if let sheet = host.presentedViewController { row = element("task-post-705", in: sheet.view) }
        }
        func ids(_ root: NSObject, depth: Int = 0) -> [String] {
            guard depth < 80 else { return [] }
            let own = identifier(root).map { [$0] } ?? []
            let kids: [NSObject] = ((root as? UIView)?.subviews ?? []) + ((root.accessibilityElements as? [NSObject]) ?? [])
            return own.filter { !$0.isEmpty } + kids.flatMap { ids($0, depth: depth + 1) }
        }
        let shown = try XCTUnwrap(row, "the card's Posts row, in the sheet: sheet \(String(describing: host.presentedViewController)), "
                                  + "ids \(host.presentedViewController.map { ids($0.view) } ?? [])")
        XCTAssertTrue(shown.accessibilityActivate())
        for _ in 0..<20 where host.presentedViewController != nil { try await Task.sleep(for: .milliseconds(250)) }
        XCTAssertNil(host.presentedViewController, "the sheet is put away")
        XCTAssertEqual(model.paths[model.tab]?.last, .thread(700, focus: 705), "the post, at its place in its thread")
        XCTAssertEqual(PostJumps.shared.latest?.post, 705)
    }

    /// Auto mode: the switch sends `{"auto": …}` to the project and shows core's answer; if core says no, it goes back.
    func testTheAutoSwitchSetsTheProjectAndGoesBackIfRefused() async throws {
        let api = API(baseURL: URL(string: "https://tasks-\(UUID().uuidString).example")!, token: "mb_test")
        let model = AppModel(api: api)
        let refuse = Locked(false)
        let patches = Locked<[String]>([])
        @Sendable func project(auto: Bool) -> String {
            #"{"id": "item_1", "ref": "PFE", "level": "project", "kind": "project", "title": "Pointman for Editors", "state": "Active", "category": "active", "rank": "a", "ready": true, "revision": 1, "created_at": "2026-10-19T14:00:00Z", "updated_at": "2026-10-19T14:00:00Z", "auto": \#(auto)}"#
        }
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            if method == "GET", path.contains("/items") { return (200, Data(#"{"items": [\#(project(auto: false))]}"#.utf8)) }
            if method == "PATCH", path.hasSuffix("/items/item_1") {
                patches.withLock { $0.append(path) }
                if refuse.withLock({ $0 }) { return (403, Data(#"{"error": {"code": "forbidden", "message": "Only the project's owner can change that."}}"#.utf8)) }
                return (200, Data(project(auto: true).utf8))
            }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        await model.projects.loadProjects(api, ws: "ws_1")
        XCTAssertEqual(model.projects.projects.first?.auto, false)
        try await model.projects.setAuto("PFE", true, api: api, ws: "ws_1")
        XCTAssertEqual(model.projects.projects.first?.auto, true)
        XCTAssertEqual(patches.withLock { $0 }, ["/v1/workspaces/ws_1/items/item_1"])
        // only `auto` is sent: nothing else of the project changes
        let body = try JSONSerialization.jsonObject(with: JSONEncoder().encode(OldComponents.Schemas.ItemChanges(auto: true))) as? [String: Bool]
        XCTAssertEqual(body, ["auto": true])

        refuse.withLock { $0 = true }
        do {
            try await model.projects.setAuto("PFE", false, api: api, ws: "ws_1")
            XCTFail("core refused it")
        } catch {
            XCTAssertTrue(LoadFailure(error).message.contains("owner"), LoadFailure(error).message)
        }
        XCTAssertEqual(model.projects.projects.first?.auto, true, "back as it was")
        XCTAssertFalse(ProjectSettingsView.autoLine.isEmpty)
    }

    /// A project an agent makes shows in the sidebars without a relaunch (MB-540; James, thread 6914 [16590]: EXT showed only
    /// after one). `project.updated` reads the projects again, and so does a project's own item event (made, renamed); a
    /// page of several reads them once, and a task's item event doesn't.
    func testANewProjectShowsWithoutARelaunch() async throws {
        let api = API(baseURL: URL(string: "https://tasks-\(UUID().uuidString).example")!, token: "mb_test")
        let model = AppModel(api: api)
        let made = Locked(false), renamed = Locked(false), lists = Locked(0)
        @Sendable func project(_ id: String, _ ref: String, _ title: String, level: String = "project") -> String {
            #"{"id": "\#(id)", "ref": "\#(ref)", "level": "\#(level)", "kind": "\#(level)", "title": "\#(title)", "state": "Active", "category": "active", "rank": "a", "ready": true, "revision": 1, "created_at": "2026-10-21T04:00:00Z", "updated_at": "2026-10-21T04:00:00Z"}"#
        }
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            if path.hasSuffix("/me") {
                return (200, Data(#"{"id": "mem_9", "handle": "james", "name": "James", "kind": "human", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#.utf8))
            }
            if method == "GET", path.contains("/items"), path.contains("level=project") {
                lists.withLock { $0 += 1 }
                var items = [project("item_1", "MB", "Message Board")]
                if made.withLock({ $0 }) { items.append(project("item_2", "EXT", renamed.withLock { $0 } ? "Extensions work" : "Extensions")) }
                return (200, Data(#"{"items": [\#(items.joined(separator: ", "))]}"#.utf8))
            }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        func event(_ type: String, item: String? = nil) throws -> BoardV1.Event {
            var json: [String: Any] = ["type": type, "at": "2026-10-21T04:08:00Z", "cursor": "ev_\(UUID().uuidString)", "workspace": "ws_1"]
            if let item { json["item"] = try JSONSerialization.jsonObject(with: Data(item.utf8)) }
            return try JSONDecoder().decode(BoardV1.Event.self, from: JSONSerialization.data(withJSONObject: json))
        }
        func titles() -> [String] { model.projects.projects.map(\.title) }
        func settle(until done: () -> Bool) async throws {
            for _ in 0..<50 where !done() { try await Task.sleep(for: .milliseconds(100)) }
        }

        await model.projects.loadProjects(api, ws: "ws_1")
        XCTAssertEqual(titles(), ["Message Board"])
        XCTAssertEqual(lists.withLock { $0 }, 1)

        made.withLock { $0 = true }                       // cairn makes EXT: core sends both, in one page
        model.apply([try event("project.updated"), try event("item.created", item: project("item_2", "EXT", "Extensions"))])
        try await settle { titles() == ["Message Board", "Extensions"] }
        XCTAssertEqual(titles(), ["Message Board", "Extensions"], "there without a relaunch")
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(lists.withLock { $0 }, 2, "one read for the page")

        model.apply([try event("item.updated", item: project("item_9", "EXT-1", "spacesheep 0.5.0", level: "task"))])
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(lists.withLock { $0 }, 2, "a task's change doesn't read the projects")

        renamed.withLock { $0 = true }                    // a project's own change does
        model.apply([try event("item.updated", item: project("item_2", "EXT", "Extensions work"))])
        try await settle { titles().last == "Extensions work" }
        XCTAssertEqual(titles(), ["Message Board", "Extensions work"])
    }
}

/// Tasks in the board's search (James, thread 9495 [16508]: typing AGC-16 found the threads that talk about it, never the
/// task): core's `items` become search's tasks in core's order; an older core sends none; a task found opens as its ref does.
@MainActor
final class SearchTaskTests: XCTestCase {
    // core's own answers (recsys/ref-search 9c8b402a on a local core, 21 Oct: a project AGC with tasks AGC-1 to AGC-21, two
    // threads whose posts name AGC-16): "AGC-16", a ref typed whole, is that task alone; "clientspec" is two, best first
    private let exact = #"{"posts":[{"id":"post_2","thread":"thr_2","channel":"ch_1","author":{"id":"mem_1","handle":"james","name":"James Briggs","kind":"human","avatar_url":null},"text":"AGC-16 is in release 18, with AGC-21","created_at":"2026-10-21T03:50:34.037Z","edited_at":null,"kind":"message","files":[],"reactions":[],"mentions":[],"decision":null,"secret_request":null,"chart":null,"machine":null,"extension":null,"blocks":null,"blocks_version":null,"question":null,"permission":null,"spawn":null,"reply_to":null,"side_of":null,"also_in_thread":false,"reply_quote":null,"side":null,"item":null},{"id":"post_1","thread":"thr_1","channel":"ch_1","author":{"id":"mem_1","handle":"james","name":"James Briggs","kind":"human","avatar_url":null},"text":"AGC-8 waits on AGC-16's ClientSpec","created_at":"2026-10-21T03:50:34.023Z","edited_at":null,"kind":"message","files":[],"reactions":[],"mentions":[],"decision":null,"secret_request":null,"chart":null,"machine":null,"extension":null,"blocks":null,"blocks_version":null,"question":null,"permission":null,"spawn":null,"reply_to":null,"side_of":null,"also_in_thread":false,"reply_quote":null,"side":null,"item":null}],"threads":[{"id":"thr_2","channel":"ch_1","title":"Release 18","created_at":"2026-10-21T03:50:34.037Z","last_post_at":"2026-10-21T03:50:34.037Z","replies":0,"started_by":{"id":"mem_1","handle":"james","name":"James Briggs","kind":"human","avatar_url":null},"preview":"AGC-16 is in release 18, with AGC-21","unread":0,"mentions":0,"read_through":"post_2","last_post":null,"file_count":0,"first_file":null,"sync":null,"item":null,"present":null,"status":null,"posts":null,"earlier":null,"pins":null,"runs":null,"available":null},{"id":"thr_1","channel":"ch_1","title":"AGC-8 \u00b7 talk","created_at":"2026-10-21T03:50:34.023Z","last_post_at":"2026-10-21T03:50:34.023Z","replies":0,"started_by":{"id":"mem_1","handle":"james","name":"James Briggs","kind":"human","avatar_url":null},"preview":"AGC-8 waits on AGC-16's ClientSpec","unread":0,"mentions":0,"read_through":"post_1","last_post":null,"file_count":0,"first_file":null,"sync":null,"item":null,"present":null,"status":null,"posts":null,"earlier":null,"pins":null,"runs":null,"available":null}],"files":[],"items":[{"id":"item_17","ref":"AGC-16","slug":"node-one-clientspec-per-client","level":"task","kind":"task","title":"Node: one ClientSpec per client","body":null,"state":"Backlog","category":"backlog","outcome":null,"held":null,"owner":null,"lead":null,"team":null,"goal":null,"doers":[],"reviewers":[],"parent":"item_1","project":"AGC","sprint":null,"milestone":null,"needs":[],"relates":[],"duplicates":[],"links":[],"done_when":["pr.merged"],"priority":null,"estimate":null,"start":null,"target":null,"deadline":null,"why":null,"appetite":null,"hill":null,"labels":[],"rank":"zzy","x":{},"attention":[],"working":[],"progress":null,"thread":null,"channel":null,"ready":true,"auto":false,"post_count":0,"revision":1,"created_at":"2026-10-21T03:50:33.981Z","updated_at":"2026-10-21T03:50:33.981Z","started_at":null,"closed_at":null}]}"#
    private let words = #"{"posts":[{"id":"post_1","thread":"thr_1","channel":"ch_1","author":{"id":"mem_1","handle":"james","name":"James Briggs","kind":"human","avatar_url":null},"text":"AGC-8 waits on AGC-16's ClientSpec","created_at":"2026-10-21T03:50:34.023Z","edited_at":null,"kind":"message","files":[],"reactions":[],"mentions":[],"decision":null,"secret_request":null,"chart":null,"machine":null,"extension":null,"blocks":null,"blocks_version":null,"question":null,"permission":null,"spawn":null,"reply_to":null,"side_of":null,"also_in_thread":false,"reply_quote":null,"side":null,"item":null}],"threads":[{"id":"thr_1","channel":"ch_1","title":"AGC-8 \u00b7 talk","created_at":"2026-10-21T03:50:34.023Z","last_post_at":"2026-10-21T03:50:34.023Z","replies":0,"started_by":{"id":"mem_1","handle":"james","name":"James Briggs","kind":"human","avatar_url":null},"preview":"AGC-8 waits on AGC-16's ClientSpec","unread":0,"mentions":0,"read_through":"post_1","last_post":null,"file_count":0,"first_file":null,"sync":null,"item":null,"present":null,"status":null,"posts":null,"earlier":null,"pins":null,"runs":null,"available":null}],"files":[],"items":[{"id":"item_18","ref":"AGC-17","slug":"clientspec-manifest-v2-in-core","level":"task","kind":"task","title":"ClientSpec manifest v2 in core","body":null,"state":"Backlog","category":"backlog","outcome":null,"held":null,"owner":null,"lead":null,"team":null,"goal":null,"doers":[],"reviewers":[],"parent":"item_1","project":"AGC","sprint":null,"milestone":null,"needs":[],"relates":[],"duplicates":[],"links":[],"done_when":["pr.merged"],"priority":null,"estimate":null,"start":null,"target":null,"deadline":null,"why":null,"appetite":null,"hill":null,"labels":[],"rank":"zzz","x":{},"attention":[],"working":[],"progress":null,"thread":null,"channel":null,"ready":true,"auto":false,"post_count":0,"revision":1,"created_at":"2026-10-21T03:50:33.985Z","updated_at":"2026-10-21T03:50:33.985Z","started_at":null,"closed_at":null},{"id":"item_17","ref":"AGC-16","slug":"node-one-clientspec-per-client","level":"task","kind":"task","title":"Node: one ClientSpec per client","body":null,"state":"Backlog","category":"backlog","outcome":null,"held":null,"owner":null,"lead":null,"team":null,"goal":null,"doers":[],"reviewers":[],"parent":"item_1","project":"AGC","sprint":null,"milestone":null,"needs":[],"relates":[],"duplicates":[],"links":[],"done_when":["pr.merged"],"priority":null,"estimate":null,"start":null,"target":null,"deadline":null,"why":null,"appetite":null,"hill":null,"labels":[],"rank":"zzy","x":{},"attention":[],"working":[],"progress":null,"thread":null,"channel":null,"ready":true,"auto":false,"post_count":0,"revision":1,"created_at":"2026-10-21T03:50:33.981Z","updated_at":"2026-10-21T03:50:33.981Z","started_at":null,"closed_at":null}]}"#

    private func search(_ json: String) throws -> SearchResults {
        V1Models.search(try JSONDecoder().decode(BoardV1.Found.self, from: Data(json.utf8)))
    }

    func testARefTypedWholeIsItsTask() throws {
        let results = try search(exact)
        XCTAssertEqual(results.tasks,
                       [PostTask(id: "item_17", ref: "AGC-16", title: "Node: one ClientSpec per client", state: "Backlog", category: "backlog")])
        XCTAssertEqual(results.threads?.map(\.title), ["Release 18", "AGC-8 \u{00B7} talk"], "the posts and threads as before")
        XCTAssertEqual(BoardSearch.hits(results).map(\.thread), [2, 1])
    }

    func testTasksByWordsKeepCoresOrder() throws {
        XCTAssertEqual(try search(words).tasks?.map(\.ref), ["AGC-17", "AGC-16"], "best first, as core sends them, not by ref")
    }

    func testAnOlderCoreWithoutItemsHasNoTasks() throws {
        var older = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(exact.utf8)) as? [String: Any])
        older["items"] = nil
        let results = try search(String(decoding: try JSONSerialization.data(withJSONObject: older), as: UTF8.self))
        XCTAssertEqual(results.tasks, [])
        XCTAssertEqual(results.threads?.count, 2)
        XCTAssertEqual(try search(#"{"posts": [], "threads": [], "files": [], "items": []}"#).tasks, [])
    }

    /// A task row opens its card as a tapped ref does (`pointman://item/AGC-16`), by its id when it has no ref.
    func testATaskFoundOpensAsItsRefDoes() throws {
        let task = PostTask(id: "item_17", ref: "AGC-16", title: "Node: one ClientSpec per client", state: "Backlog", category: "backlog")
        XCTAssertEqual(task.route, .item("AGC-16"))
        XCTAssertEqual(AppModel.route(for: try XCTUnwrap(task.link)), task.route)
        let loose = PostTask(id: "item_9", ref: nil, title: "Loose", state: "Todo", category: "todo")
        XCTAssertEqual(AppModel.route(for: try XCTUnwrap(loose.link)), loose.route)
        XCTAssertEqual(loose.route, .item("item_9"))
    }
}
