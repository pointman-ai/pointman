import SwiftUI
import XCTest
@testable import MessageBoard

/// Links in posts: file links drawn short ("↗ name at 1:21"), and what tapping one opens.
@MainActor
final class LinkTests: XCTestCase {
    /// A post as the lists preview it (Inbox, the channel list, a profile, search): its words, without Markdown's marks or a
    /// code block's fences and language (macaudit, channel 9175: "## Heading two", and "swift struct ZoomBox…").
    /// A table copies as rows of tab-separated cells, as a spreadsheet copies and pastes them (channel 649 [10049]): each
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
    /// a bar; a # or > inside a line stays as it is (macaudit, channel 9175).
    func testHeadingsAndQuotesAreDrawnNotTyped() {
        XCTAssertEqual(PostBlocks.inline("## Heading two\n> A quote\n>tight\nplain #1 and > not\n   ### Third ###\n#hashtag"),
                       "**Heading two**\n\u{2502} A quote\n\u{2502} tight\nplain #1 and > not\n**Third**\n#hashtag")
        var text = AttributedString("\u{2502} quoted\nnot \u{2502} here")
        PostBlocks.quiet(&text)
        XCTAssertEqual(text.runs.filter { $0.foregroundColor != nil }.count, 1, "only the bar at a line's start")
    }

    /// A file link's moment past what an Int holds trapped as the post was drawn, for everyone who opened its
    /// channel (iobugs, channel 7376); one that isn't a number at all is only a link.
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

    /// A todo's links read as a post's do (James, channel 649 [9103]): a channel's as its name and the post, a web
    /// page's as a link, and a tap on the text opens the todo's own link, else the first in its text.
    func testATodosLinksReadAsAPostsDo() {
        let text = TodoText.attributed("reply to pointman://channel/7991?post=8894 and https://pointman.ai", model: nil)
        let plain = String(text.characters)
        XCTAssertEqual(plain, "reply to ↗ channel 7991\u{00A0}·\u{00A0}[8894] and https://pointman.ai", plain)
        XCTAssertEqual(text.runs.compactMap(\.link).map(\.absoluteString),
                       ["pointman://channel/7991?post=8894", "https://pointman.ai"])
        XCTAssertEqual(TodoText.link(nil, in: text)?.absoluteString, "pointman://channel/7991?post=8894")
        XCTAssertEqual(TodoText.link("pointman://item/MB-12", in: text)?.absoluteString, "pointman://item/MB-12")
        XCTAssertNil(TodoText.link(nil, in: TodoText.attributed("buy milk", model: nil)))
    }

    /// A link to a post ("[8885]") is looked up for its channel first. When core doesn't answer, it says so and
    /// opens nothing, never a channel by the post's number (shipwright, channel 1018 [8900]).
    func testAPostLinkNeverOpensAChannelByItsNumber() async throws {
        let model = AppModel(api: API(baseURL: URL(string: "http://127.0.0.1:9")!, token: ""))   // nothing listens
        model.openLink(.channel(8885, focus: 8885), in: .board)
        for _ in 0..<100 where model.notice == nil { try await Task.sleep(for: .milliseconds(100)) }
        XCTAssertEqual(model.notice?.hasPrefix("Couldn't open post 8885"), true, model.notice ?? "no notice")
        XCTAssertTrue(model.paths.values.allSatisfy(\.isEmpty), "\(model.paths)")
        XCTAssertNil(model.detailRoot)
    }

    /// A doc's link at the repo's name since 7 Oct opens as its page in the app: the apps still matched
    /// jamescalam/message-board, so links in posts since opened on GitHub (iobugs, channel 7376).
    func testADocLinkAtTheRepoOpensAsItsPage() {
        Docs.pages = [:]
        defer { Docs.pages = [:] }
        XCTAssertEqual(Docs.page(for: URL(string: "https://github.com/pointman-ai/pointman/blob/main/docs/dev/apps.md")!)?.absoluteString,
                       "https://spacesheep.dev/@james/message-board-apps")
        XCTAssertNil(Docs.page(for: URL(string: "https://github.com/jamescalam/message-board/blob/main/docs/dev/apps.md")!))
    }

    /// A web address written without https:// is a link (James, channel 1018 [9947]: "spacesheep.dev/settings/api-keys"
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

    // MARK: links from before the flat board (MB-822)

    /// Core rewrites an old link once, in what it stores (board_links.py), and the apps open what it makes of it: a thread's
    /// its channel, at its post; a reply's and a side pin's, the post's thread; an old DM thread's, the DM with that thread.
    /// These are the rewrite's own answers (tests/test_board_links.py).
    func testAnOldLinkAsCoreRewritesItOpens() throws {
        for (link, route) in [
            ("pointman://channel/2800", Route.channel(2800)),                               // thread/2800
            ("messageboard://channel/2800?post=33052", .channel(2800, focus: 33052)),       // thread/2800?post=33052
            ("pointman://channel/2800?thread=32206", .thread(2800, root: 32206)),           // thread/2800?post=32206&side=1
            ("pointman://channel/2800?thread=32206&post=32233", .thread(2800, root: 32206, focus: 32233)),   // thread/2800?post=32233
            ("pointman://channel/30210?thread=31000", .thread(30210, root: 31000)),         // thread/31000, in a DM merged into 30210
            ("pointman://channel/30210?thread=30210", .thread(30210, root: 30210)),         // thread/30210, the DM's oldest
        ] {
            XCTAssertEqual(AppModel.route(for: try XCTUnwrap(URL(string: link))), route, link)
        }
    }

    /// The apps know only the new forms, with no alias: an old one core never rewrote opens nothing, rather than a channel
    /// that only shares its number.
    func testAnOldLinkNobodyRewroteOpensNothing() throws {
        for old in ["pointman://thread/2800", "messageboard://thread/2800?post=33052", "pointman://thread/2800?post=32206&side=1",
                    "pointman://channel/ch_2800"] {
            XCTAssertNil(AppModel.route(for: try XCTUnwrap(URL(string: old))), old)
        }
    }

    /// An old thread's link opens its channel on the iPhone, at the post it names.
    func testAnOldThreadsLinkOpensItsChannel() async throws {
        let model = try JumpBoard.model()
        model.columns = false
        model.tab = .board
        model.channelCache[5000] = nil
        XCTAssertNil(model.handle(url: try XCTUnwrap(URL(string: "pointman://channel/5000"))))      // thread/5000
        XCTAssertEqual(model.paths[.board], [.channel(5000)])
        model.paths[.board] = []
        _ = model.handle(url: try XCTUnwrap(URL(string: "pointman://channel/5000?post=5262")))      // thread/5000?post=5262
        for _ in 0..<40 where model.paths[.board]?.isEmpty != false { try await Task.sleep(for: .milliseconds(50)) }
        XCTAssertEqual(model.paths[.board], [.channel(5000, focus: 5262)])
    }

    /// An old DM thread's link opens the DM, with that thread open in it.
    func testAnOldDMThreadsLinkOpensTheDM() throws {
        let model = try JumpBoard.model()
        model.columns = false
        model.tab = .board
        _ = model.handle(url: try XCTUnwrap(URL(string: "pointman://channel/30210?thread=31000")))
        XCTAssertEqual(model.paths[.board]?.last, .thread(30210, root: 31000))
        let jump = try XCTUnwrap(PostJumps.shared.latest)
        XCTAssertEqual([jump.channel, jump.post, jump.root], [30210, 31000, 31000])
    }

    /// A link to a reply (`?thread=…&post=…`, flatter-board.md's Links) opens its thread at that reply, not at its top.
    func testALinkToAReplyOpensItsThreadAtIt() async throws {
        let model = try JumpBoard.model()
        model.columns = false
        model.tab = .board
        _ = model.handle(url: try XCTUnwrap(URL(string: "pointman://channel/5000?thread=5290&post=5400")))
        for _ in 0..<40 where PostJumps.shared.latest?.post != 5400 { try await Task.sleep(for: .milliseconds(50)) }
        XCTAssertEqual(model.paths[.board]?.last, .thread(5000, root: 5290))
        let jump = try XCTUnwrap(PostJumps.shared.latest)
        XCTAssertEqual([jump.channel, jump.post, jump.root], [5000, 5400, 5290])
    }

    // MARK: where a post goes (CreatePost)

    /// What CreatePost is sent: a post in a channel names the channel and no thread; one in a thread names the thread, by
    /// its first post (`in_thread`), and no channel; and one shown in the channel too says so.
    func testAPostInAThreadCarriesInThread() async throws {
        let sent = Locked<[[String: Any]]>([])
        let api = API(baseURL: URL(string: "https://posting-\(UUID().uuidString).example")!, token: "mb_test")
        BoardV1.answer(api, with: Recorder { method, path, body in
            if path.hasSuffix("/me") { return (200, Typed.string(Typed.me())) }
            guard method == "POST", path == Typed.path("/posts") else { return (404, #"{"error": {"code": "not_found", "message": "no"}}"#) }
            sent.withLock { $0.append((try? JSONSerialization.jsonObject(with: Data(body.utf8))) as? [String: Any] ?? [:]) }
            return (201, Typed.string(["post": Typed.post(950, channel: 900), "linked": Typed.linked()]))
        })
        _ = try await api.post(in: 900, body: "in the channel")
        _ = try await api.post(in: 900, body: "in the thread", answer: PostAnswer(replyTo: 905, inThread: 901))
        _ = try await api.post(in: 900, body: "in both", answer: PostAnswer(replyTo: 901, inThread: 901, alsoInChannel: true))
        _ = try await api.post(in: 900, body: "a quote", answer: PostAnswer(replyTo: 901, inThread: nil))
        func id(_ body: [String: Any], _ key: String) -> String? { (body[key] as? [String: Any])?["id"] as? String }
        let bodies = sent.withLock { $0 }
        XCTAssertEqual(bodies.count, 4)
        XCTAssertEqual(bodies.map { id($0, "channel") }, ["ch_900", nil, nil, "ch_900"])
        XCTAssertEqual(bodies.map { id($0, "inThread") }, [nil, "post_901", "post_901", nil])
        XCTAssertEqual(bodies.map { id($0, "replyTo") }, [nil, "post_905", "post_901", "post_901"])
        XCTAssertEqual(bodies.map { $0["alsoInChannel"] as? Bool }, [nil, nil, true, nil])
        for body in bodies { XCTAssertNil(body["thread"]); XCTAssertNil(body["sideOf"]); XCTAssertNil(body["alsoInThread"]) }
    }

    // MARK: jumps to a post (James, channel 649 [14218])

    /// The iPhone: a link to a post in the channel on top of its stack goes there in that channel, rather than pushing the
    /// channel again over itself (each link to a post in the open channel stacked another copy of it).
    func testALinkIntoTheChannelOnTopDoesntPushItAgain() async throws {
        let model = try JumpBoard.model()
        model.columns = false                       // the iPhone's stack, on any simulator (an iPad's model starts in columns)
        model.tab = .board
        model.paths[.board] = [.channel(5000)]
        model.openLink(.channel(5000, focus: 5262), in: .board)
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertEqual(model.paths[.board], [.channel(5000)])
    }

    /// The iPhone's stack (MB-1165): a link followed in the pane in front of the tabs (a status line's post, a profile)
    /// opens in that pane, where you are, not on the tab hidden behind it; with the tabs in front, on the tab as before.
    func testALinkInThePaneInFrontOpensInThatPane() throws {
        let model = try JumpBoard.model()
        model.columns = false
        model.tab = .board
        let kept = try XCTUnwrap(UserDefaults(suiteName: "pane-links"))
        kept.removePersistentDomain(forName: "pane-links")
        let tiles = TouchTiles(defaults: kept, key: "tiles")
        tiles.set(tiles.focused, content: .channel(5000))
        tiles.connect(model)
        tiles.stacked = true
        tiles.stackShown = true
        _ = model.handle(url: try XCTUnwrap(URL(string: "pointman://channel/30210?thread=31000")))
        XCTAssertEqual(tiles.paths[tiles.focused] ?? [], [.channel(30210, focus: 31000), .thread(30210, root: 31000)], "in the pane in front")
        XCTAssertEqual(model.paths[.board] ?? [], [], "not on the tab behind it")
        _ = model.handle(url: try XCTUnwrap(URL(string: "pointman://member/scout")))
        XCTAssertEqual(tiles.paths[tiles.focused]?.last, .profile("scout"))
        XCTAssertEqual(model.paths[.board] ?? [], [])
        tiles.stackShown = false                    // the tabs in front: on the tab, as before
        _ = model.handle(url: try XCTUnwrap(URL(string: "pointman://member/bob")))
        XCTAssertEqual(model.paths[.board], [.profile("bob")])
        // a link that names another tab: the panes come down, as a tapped tab takes them, so you land on that tab
        let other = try XCTUnwrap(model.tabs.first { $0 != .board }, "another of your tabs")
        let pane = tiles.paths[tiles.focused]
        tiles.stackShown = true
        model.open(.profile("cairn"), in: other)
        XCTAssertFalse(tiles.stackShown, "the panes down")
        XCTAssertEqual(model.tab, other)
        XCTAssertEqual(model.paths[other]?.last, .profile("cairn"))
        XCTAssertEqual(tiles.paths[tiles.focused], pane, "the pane as it was")
        model.tab = .board                          // a jump to a post, the same
        tiles.stackShown = true
        model.open(.channel(30210, focus: 31000), in: other)
        XCTAssertFalse(tiles.stackShown, "the panes down")
        XCTAssertEqual(model.tab, other)
        XCTAssertEqual(model.paths[other]?.last, .channel(30210, focus: 31000))
        XCTAssertEqual(tiles.paths[tiles.focused], pane)
    }

    /// A link that names a tab you don't have (one taken out of your tabs), followed in the pane in front, opens in that
    /// pane, as a link naming none does: it went to the tab hidden behind the pane, so it seemed to do nothing (MB-1176).
    func testALinkToATabYouDontHaveOpensInThePaneInFront() throws {
        let model = try JumpBoard.model()
        model.columns = false
        model.tab = .board
        let kept = try XCTUnwrap(UserDefaults(suiteName: "pane-links-gone-tab"))
        kept.removePersistentDomain(forName: "pane-links-gone-tab")
        let tiles = TouchTiles(defaults: kept, key: "tiles")
        tiles.set(tiles.focused, content: .channel(5000))
        tiles.connect(model)
        tiles.stacked = true
        tiles.stackShown = true
        let all: [MessageBoard.Tab] = [.today, .needsYou, .extensions, .board, .inbox, .projects, .mac, .workflows, .pinned, .threads, .you]
        let gone = try XCTUnwrap(all.first { !model.tabs.contains($0) }, "a tab that isn't one of yours")
        model.open(.profile("scout"), in: gone)
        XCTAssertEqual(tiles.paths[tiles.focused]?.last, .profile("scout"), "in the pane in front")
        XCTAssertTrue(tiles.stackShown)
        XCTAssertEqual(model.tab, .board)
        XCTAssertEqual(model.paths[.board] ?? [], [], "not on the tab behind it")
        model.open(.channel(30210, focus: 31000), in: gone)      // a jump to a post, the same
        XCTAssertEqual(tiles.paths[tiles.focused]?.last, .channel(30210, focus: 31000))
        XCTAssertEqual(model.paths[.board] ?? [], [])
    }

    /// The iPad: a jump to a post in the channel its tile shows lands every time. A link to a post in it; the same link
    /// again after scrolling away (it did nothing, its post unchanged); a post further back than the loaded page (loaded
    /// back to); a post in a thread (its thread opens beside the channel inside its tile; on a phone, whose columns are the
    /// open Duo, on its left page: MB-1187); a gone one, which says so. CI runs it on an iPhone; an iPad run checks the tile.
    func testAJumpInTheTilesLandsEveryTime() async throws {
        let model = try JumpBoard.model()
        model.columns = true
        let kept = try XCTUnwrap(UserDefaults(suiteName: "jump-tiles"))
        kept.removePersistentDomain(forName: "jump-tiles")
        let tiles = TouchTiles(defaults: kept, key: "tiles")
        tiles.set(tiles.focused, content: .channel(5000))
        model.detailRoot = .channel(5000)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.rootViewController = UIHostingController(rootView: NavigationStack { TilesView() }.environment(model).environment(tiles).lookScheme())
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        func scrolls(_ v: UIView) -> [UIScrollView] { ((v as? UIScrollView).map { [$0] } ?? []) + v.subviews.flatMap(scrolls) }
        /// the channel's scroll view: the tallest
        func channel() -> UIScrollView? { scrolls(window).max { $0.contentSize.height < $1.contentSize.height } }
        func bottom(_ s: UIScrollView) -> CGFloat { s.contentSize.height + s.adjustedContentInset.bottom - s.bounds.height }
        func settled() async throws -> CGFloat {             // where it stopped, once it has
            var last = CGFloat.nan
            for _ in 0..<30 {
                try await Task.sleep(for: .milliseconds(250))
                let now = channel()?.contentOffset.y ?? 0
                if abs(now - last) < 1 { return now }
                last = now
            }
            return last
        }
        for _ in 0..<40 where (channel()?.contentSize.height ?? 0) < 1500 { try await Task.sleep(for: .milliseconds(250)) }
        let scroll = try XCTUnwrap(channel())
        /// where it is once a jump has had time to start (a moment after the link) and has stopped
        func landed() async throws -> CGFloat {
            try await Task.sleep(for: .milliseconds(1200))
            return try await settled()
        }
        scroll.setContentOffset(CGPoint(x: 0, y: bottom(scroll)), animated: false)       // at the newest post
        let start = try await settled()

        model.openLink(.channel(5000, focus: 5262))
        let there = try await landed()
        XCTAssertGreaterThan(start - there, 300, "a link to a post in the open channel scrolls up to it")

        scroll.setContentOffset(CGPoint(x: 0, y: bottom(scroll)), animated: false)       // scrolled away, to the newest
        let away = try await settled()
        model.openLink(.channel(5000, focus: 5262))
        let back = try await landed()
        XCTAssertGreaterThan(away - back, 300, "the same link again, after scrolling away, goes back to it")
        XCTAssertLessThan(abs(back - there), 150, "to where it went the first time")

        model.openLink(.channel(5000, focus: 5010))
        let further = try await landed()
        XCTAssertEqual(model.channelCache[5000]?.posts.contains { $0.id == 5010 }, true, "a post further back than the loaded page is loaded")
        XCTAssertLessThan(further, scroll.contentSize.height * 0.25, "and gone to, near the channel's start")

        model.openLink(.channel(5000, focus: 5400))
        let thread = ThreadRef(channel: 5000, root: 5290)
        if model.stacksLeft {        // a phone's columns are the open Duo, whose threads open on its left page (MB-1187)
            let pushed = Route.thread(5000, root: 5290)
            for _ in 0..<20 where model.paths[model.leftTab]?.last != pushed { try await Task.sleep(for: .milliseconds(250)) }
            XCTAssertEqual(model.paths[model.leftTab]?.last, pushed, "a post in a thread opens its thread on the open Duo's left page")
            XCTAssertNil(tiles.threads.thread(in: tiles.focused), "not in the channel's pane on the right")
        } else {
            for _ in 0..<20 where tiles.threads.thread(in: tiles.focused) != thread { try await Task.sleep(for: .milliseconds(250)) }
            XCTAssertEqual(tiles.threads.thread(in: tiles.focused), thread, "a post in a thread opens its thread in the channel's tile")
        }
        XCTAssertEqual(tiles.count, 1, "beside the channel, inside its tile (James, channel 649 [18017])")

        model.notice = nil
        model.openLink(.channel(5000, focus: 5401))
        for _ in 0..<20 where model.notice == nil { try await Task.sleep(for: .milliseconds(250)) }
        XCTAssertEqual(model.notice?.contains("5401"), true, "a post that's gone says so: \(model.notice ?? "no notice")")
    }
}

/// A stand-in core for jumps: channel 5000 of 300 posts (5000 its first, 5299 its newest), its newest 50 first and the rest
/// paged back newest first, as core pages them; a thread under 5290 with 5400 in it; post 5401 gone.
@MainActor
enum JumpBoard {
    nonisolated static func at(_ id: Int) -> String {
        ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: 1_792_300_000 + Double(id % 1000) * 60))
    }

    /// A post as the typed calls give it (TYPES-11): 5400 in 5290's thread.
    nonisolated static func post(_ id: Int) -> [String: Any] {
        let thread = id == 5400 ? 5290 : nil
        var extra: [String: Any] = [:]
        if let thread { extra = ["inThread": Typed.id("post", thread), "replyTo": Typed.id("post", thread)] }
        return Typed.post(id, channel: 5000, author: id % 2 == 0 ? 1 : 2,
                          text: thread == nil ? "Post \(id) of the long channel." : "Reply \(id) in the thread.", at: at(id), extra: extra)
    }

    /// what the channel's answers link: the two people, and channel 5000
    nonisolated static var linked: [String: Any] { Typed.linked(channels: [Typed.channelSummary(5000, name: "Jumps")]) }

    static func model() throws -> AppModel {
        let api = API(baseURL: URL(string: "https://jumps-\(UUID().uuidString).example")!, token: "mb_test")
        let model = AppModel(api: api)
        let me = #"{"me": {"id": "mem_1", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "example", "name": "Example", "role": "ROLE_OWNER"}]}}"#
        let head: [String: Any] = [
            "channel": Typed.channel(5000, name: "Jumps", posts: 300, extra: ["createdAt": at(5000), "lastPostAt": at(5299)]),
            "posts": (5250...5299).map(post), "earlier": "c5250", "linked": linked,
            "activity": [["post": Typed.id("post", 5290),
                          "thread": Typed.thread(of: 5290, channel: 5000, replies: 1, last: 5400, people: [1], at: at(5400))]]]
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            let query = Dictionary((URLComponents(string: "https://core" + path)?.queryItems ?? []).map { ($0.name, $0.value ?? "") },
                                   uniquingKeysWith: { a, _ in a })
            if path.hasSuffix("/me") { return (200, Data(me.utf8)) }
            if method == "GET", path.contains("/posts?"), query["in_thread"] == "post_5290" {
                return (200, Typed.json(["posts": [post(5290), post(5400)], "linked": linked]))
            }
            if method == "GET", path.contains("/posts?"), query["channel"] == "ch_5000" {
                guard let cursor = query["after"], cursor.hasPrefix("c"), let before = Int(cursor.dropFirst()) else {
                    return (200, Data("{}".utf8))
                }
                let limit = Int(query["limit"] ?? "") ?? 200, from = max(5000, before - limit)
                var page: [String: Any] = ["posts": (from..<before).reversed().map(post), "linked": linked]
                if from > 5000 { page["page"] = ["next": "c\(from)"] }
                return (200, Typed.json(page))
            }
            if method == "GET", path.contains("/channels/ch_5000") { return (200, Typed.json(head)) }
            if method == "GET", path.contains("/posts/post_5401") { return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8)) }
            if method == "GET", let r = path.range(of: "/posts/post_"), let id = Int(path[r.upperBound...].prefix { $0.isNumber }) {
                return (200, Typed.json(["post": post(id), "linked": linked]))   // GetPost: the post, its channel in Linked
            }
            if method == "GET", path.contains("/follows") { return (200, Data("{}".utf8)) }
            if method == "POST" || method == "PATCH" { return (200, Data("{}".utf8)) }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let people = [("james", "James", "person"), ("loupe", "Loupe", "agent")]
        model.members = try people.enumerated().map { i, p in
            try API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: ["id": i + 1, "handle": p.0, "name": p.1, "kind": p.2]))
        }
        model.me = model.members.first
        Directory.shared.learn(members: model.members)
        model.channels = [Channel(id: 5000, kind: "channel", title: "Jumps", createdAt: 1, lastPostAt: 1, joined: true)]
        return model
    }
}

/// Posts linked to tasks (MB-526, MB-527): a post's task chip, what it opens, the card's Posts and a project's Auto mode,
/// from a stand-in core answering autoproj/core's shape (channel 14876 [14903], [14908], [14916]).
@MainActor
final class TaskLinkTests: XCTestCase {
    /// A typed post as typed /v1 sends it, with what it links: the task (PFE-12) and the channel it's in.
    private func typed(_ p: [String: Any], tasks: [[String: Any]] = []) throws -> Message? {
        let post = try BoardV1.decode(V1Models.TypedPost.self, from: Typed.json(p))
        let l = try BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json(
            Typed.linked(channels: [Typed.channelSummary(700, name: "Relay work")], tasks: tasks)))
        return V1Models.message(post, activity: nil, linked: Linked(l))
    }

    private func summary(_ n: Int, _ ref: String, _ title: String, _ state: String, _ category: String) -> [String: Any] {
        ["id": "task_\(n)", "ref": ref, "title": title, "state": ["name": state, "category": "CATEGORY_\(category.uppercased())"]]
    }
    private var taskSummary: [String: Any] { summary(12, "PFE-12", "Ship the relay", "In progress", "active") }
    /// a post carrying PFE-12, as core sends it: its own task (`item`), first in what it's about
    private var about: [String: Any] { ["item": ["task": Typed.id("task", 12)], "tasks": [Typed.id("task", 12)]] }

    /// A post's and a channel's task (what they're about, with its summary in Linked); a post without one has none
    func testAPostsItemIsItsTask() throws {
        let linked = try XCTUnwrap(try typed(Typed.post(701, channel: 700, extra: about), tasks: [taskSummary]))
        XCTAssertEqual(linked.task, PostTask(id: "item_12", ref: "PFE-12", title: "Ship the relay", state: "In progress", category: "active"))
        XCTAssertNil(try typed(Typed.post(702, channel: 700))?.task)
        let channel = try BoardV1.decode(Components.Schemas.Channel.self, from: Typed.json(Typed.channel(
            700, name: "PFE-12 · Ship the relay", extra: ["item": ["task": Typed.id("task", 12)]])))
        let l = try BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json(Typed.linked(tasks: [taskSummary])))
        XCTAssertEqual(V1Models.channel(channel, linked: Linked(l))?.task?.ref, "PFE-12")
        // drawn from an event too (LivePosts), with the rest of what a post answers
        let e = try Typed.boardEvent(Typed.event("evt_1", "post.created", ["post": Typed.post(703, channel: 700, extra: about)], channel: 700),
                                     linked: Typed.linked(channels: [Typed.channelSummary(700, name: "Relay work")], tasks: [taskSummary]))
        XCTAssertEqual(LivePosts.message(e)?.message.task?.id, "item_12")
    }

    /// core's own answers, as typed /v1 gives them for what autoproj/core a7c53adc made on a local core (19 Oct: a post about
    /// PFE-1 in channel Relays, one in PFE-1's own channel, `auto` on): each decodes into what the apps draw.
    func testCoresOwnAnswersDecode() throws {
        let james = Typed.member(1, "james", name: "James Briggs", kind: "person")
        let tasks = [summary(2, "PFE-1", "Ship the Singapore relay", "Backlog", "backlog"),
                     summary(3, "PFE-2", "Relay costs on the dashboard", "Backlog", "backlog")]
        let linked = Typed.linkedItems(members: [james], tasks: tasks,
                                       projects: [Typed.projectSummary(1, key: "PFE", title: "Pointman for Editors")])
        let got = try BoardV1.decode(Components.Schemas.GetTaskResponse.self, from: Typed.json([
            "task": Typed.task(2, "Ship the Singapore relay", "Backlog", "backlog", ref: "PFE-1", rank: "r", revision: 2, work: [
                "slug": "ship-the-singapore-relay", "doneWhen": ["pr.merged"], "channel": Typed.id("ch", 5), "ready": true,
                "postCount": 1, "createdAt": "2026-10-19T15:26:11.009Z", "updatedAt": "2026-10-19T15:26:11.055Z"]),
            "linked": linked]))
        let item = try XCTUnwrap(got.task.flatMap { BoardV1.Item($0, linked: Linked(got.linked)) })
        XCTAssertEqual(item.ref, "PFE-1")
        XCTAssertEqual(item.postCount, 1, "its own channel's post isn't counted")
        XCTAssertEqual(item.projectKey, "PFE")
        XCTAssertEqual(item.channelKey, "ch_5")
        XCTAssertEqual(item.doneWhen, ["pr.merged"])
        // its posts elsewhere: one, in Relays
        let relays = Typed.linked(members: [james], channels: [Typed.channelSummary(1, name: "Relays")], tasks: tasks)
        let about = { (n: Int) -> [String: Any] in ["item": ["task": Typed.id("task", n)], "tasks": [Typed.id("task", n)]] }
        let page = try BoardV1.decode(Components.Schemas.ListPostsResponse.self, from: Typed.json([
            "posts": [Typed.post(2, channel: 1, author: 1, text: "The Singapore relay is up.", at: "2026-10-19T15:26:11.034Z", extra: about(2))],
            "linked": relays]))
        let entries = TaskPosts.entries(page)
        XCTAssertEqual(entries.map(\.id), [2])
        XCTAssertEqual(entries.first?.channelTitle, "Relays")
        XCTAssertEqual(entries.first?.message.task?.ref, "PFE-1")
        XCTAssertEqual(entries.first?.jump, PostJump(channel: 1, post: 2))
        XCTAssertNil(page.page?.next)
        // its own channel says what it's about
        let own = try BoardV1.decode(Components.Schemas.Channel.self, from: Typed.json(
            Typed.channel(5, name: "PFE-1 \u{00b7} Ship the Singapore relay", extra: ["item": ["task": Typed.id("task", 2)]])))
        let ownLinked = try BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json(linked))
        XCTAssertEqual(V1Models.channel(own, linked: Linked(ownLinked))?.task,
                       PostTask(id: "item_2", ref: "PFE-1", title: "Ship the Singapore relay", state: "Backlog", category: "backlog"))
        // its project: auto on, two in its backlog
        let project = try XCTUnwrap(BoardV1.Item(try BoardV1.decode(Components.Schemas.Project.self, from: Typed.json(
            Typed.project(1, key: "PFE", title: "Pointman for Editors", "Planned", "todo", rank: "i",
                          extra: ["auto": true, "progress": ["backlog": 2]]))), linked: .none))
        XCTAssertEqual(project.level, "project")
        XCTAssertEqual(project.auto, true)
        XCTAssertEqual(project.progress, ["backlog": 2])
        // Relays' posts, newest first, each with the task it's about
        let posts = try [Typed.post(4, channel: 1, author: 1, text: "Good."),
                         Typed.post(3, channel: 1, author: 1, text: "Next: the cost guard.", extra: about(3)),
                         Typed.post(2, channel: 1, author: 1, text: "The Singapore relay is up.", extra: about(2)),
                         Typed.post(1, channel: 1, author: 1, text: "Relays for the editors' Macs: where are we?")]
            .map { try BoardV1.decode(V1Models.TypedPost.self, from: Typed.json($0)) }
        let channelLinked = try BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json(relays))
        XCTAssertEqual(V1Models.messages(posts, activity: nil, linked: Linked(channelLinked)).map { $0.task?.ref }, [nil, "PFE-2", "PFE-1", nil])
    }

    /// The chip: on any post about a task, but not on one about the task its channel is for, which the channel itself says.
    func testTheChipLeavesPostsAboutTheChannelsTaskAlone() throws {
        let other = summary(13, "PFE-13", "Docs", "Todo", "todo")
        let first = try XCTUnwrap(try typed(Typed.post(700, channel: 700, extra: about), tasks: [taskSummary]))
        let post = try XCTUnwrap(try typed(Typed.post(705, channel: 700, extra: about), tasks: [taskSummary]))
        let elsewhere = try XCTUnwrap(try typed(Typed.post(706, channel: 700, extra: ["item": ["task": Typed.id("task", 13)], "tasks": [Typed.id("task", 13)]]), tasks: [other]))
        let none = try XCTUnwrap(try typed(Typed.post(707, channel: 700)))
        XCTAssertNil(PostTask.chip(on: first, channelTask: "item_12"), "a channel's first post is a post like any: its number is the channel's here")
        XCTAssertNil(PostTask.chip(on: post, channelTask: "item_12"), "a post about the channel's own task")
        XCTAssertEqual(PostTask.chip(on: elsewhere, channelTask: "item_12")?.ref, "PFE-13", "a post about another task")
        XCTAssertEqual(PostTask.chip(on: post, channelTask: nil)?.ref, "PFE-12", "a channel about no task")
        XCTAssertNil(PostTask.chip(on: none, channelTask: "item_12"))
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
        let item = try XCTUnwrap(BoardV1.Item(try BoardV1.decode(Components.Schemas.Task.self, from: Typed.json(
            Typed.task(12, "Ship the relay", "In progress", "active", ref: "PFE-12", revision: 3, work: ["postCount": 4]))), linked: .none))
        XCTAssertNil(model.projects.item("PFE-12"))
        model.projects.took(item)
        XCTAssertEqual(model.projects.item("PFE-12")?.id, "item_12")
        XCTAssertEqual(model.projects.item("item_12")?.ref, "PFE-12")
        XCTAssertEqual(model.projects.item("PFE-12")?.postCount, 4)
        XCTAssertNil(model.projects.item("PFE-1"))
    }

    /// The card's Posts: newest first, the task's own channel left out, a page at a time (`next` back as `after`); each a
    /// jump to its place (a thread's at its root, beside it); a refresh puts new ones on top and keeps the pages shown.
    func testTheCardsPostsComeAPageAtATime() async throws {
        let api = API(baseURL: URL(string: "https://tasks-\(UUID().uuidString).example")!, token: "mb_test")
        let asked = Locked<[String]>([])
        let newest = Locked(820)
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            asked.withLock { $0.append("\(method) \(path)") }
            let query = Dictionary((URLComponents(string: "https://core" + path)?.queryItems ?? []).map { ($0.name, $0.value ?? "") },
                                   uniquingKeysWith: { a, _ in a })
            guard path.hasPrefix(Typed.path("/posts") + "?"), query["task"] == "task_12" else {
                return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
            }
            let top = newest.withLock { $0 }
            let ids = query["after"] == "post_811" ? [810, 809] : Array(stride(from: top, to: top - 10, by: -1))
            var answer: [String: Any] = [
                "posts": ids.map { id in
                    Typed.post(id, channel: 700, author: 2, text: "On it", at: "2026-10-19T14:\(String(format: "%02d", id % 60)):00Z",
                               extra: id == 815 ? ["inThread": Typed.id("post", 814)] : [:])
                },
                "linked": Typed.linked(channels: [Typed.channelSummary(700, name: "Relay work")])]
            if query["after"] != "post_811" { answer["page"] = ["next": "post_\(top - 9)"] }
            return (200, Typed.json(answer))
        })
        let posts = TaskPosts()
        await posts.load(BoardV1(api), item: "item_12", ws: "ws_1")
        XCTAssertEqual(posts.entries.map(\.id), Array(stride(from: 820, to: 810, by: -1)))
        XCTAssertEqual(posts.next, "post_811")
        let first = try XCTUnwrap(asked.withLock { $0.first })
        XCTAssertTrue(first.hasPrefix("GET \(Typed.path("/posts"))?"), first)
        XCTAssertTrue(first.contains("task=task_12") && first.contains("elsewhere=true") && first.contains("limit=10")
                      && !first.contains("after="), first)
        XCTAssertEqual(posts.entries.first?.channelTitle, "Relay work")
        XCTAssertEqual(posts.entries.first?.jump, PostJump(channel: 700, post: 820))
        XCTAssertEqual(posts.entries.first { $0.id == 815 }?.jump, PostJump(channel: 700, post: 815, root: 814))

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
        // a project from a core without auto mode leaves it unset (every core with the typed calls has it, so its projects say false)
        let older = BoardV1.Item(id: "item_1", level: "project", kind: "project", title: "Pointman for Editors", state: "Active",
                                 category: "active", ref: "PFE")
        XCTAssertFalse(ProjectSettingsView.hasAutoMode(older))
        var newer = older
        newer.auto = false
        XCTAssertTrue(ProjectSettingsView.hasAutoMode(newer), "off, but core has it")
        XCTAssertFalse(ProjectSettingsView.hasAutoMode(nil))
        let typed = try XCTUnwrap(BoardV1.Item(try BoardV1.decode(Components.Schemas.Project.self, from: Typed.json(
            Typed.project(1, key: "PFE", title: "Pointman for Editors"))), linked: .none))
        XCTAssertTrue(ProjectSettingsView.hasAutoMode(typed), "standard JSON leaves auto's false out: still core's, off")
        XCTAssertEqual(typed.auto, false)
        XCTAssertEqual(ProjectSettingsView.olderCore, "This board's core doesn't have auto mode yet")
    }

    /// A card in a sheet (a Project panel's on the iPhone and iPad): a post opened from its Posts puts the sheet away, then
    /// shows the post at its place, never behind the sheet (loupe, 14876 [15015]). The card's own sheet (CardSheet), its row
    /// activated as VoiceOver would.
    func testAPostFromACardInASheetPutsTheSheetAway() async throws {
        let api = API(baseURL: URL(string: "https://tasks-\(UUID().uuidString).example")!, token: "mb_test")
        let model = AppModel(api: api)
        model.columns = false
        let me = #"{"me": {"id": "mem_1", "handle": "james", "name": "James Briggs", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "james", "name": "James", "role": "ROLE_OWNER"}]}}"#
        let card = Typed.string(["task": Typed.task(12, "Ship the relay", "In progress", "active", ref: "PFE-12", revision: 3,
                                                    work: ["postCount": 1])])
        let page = Typed.string(["posts": [Typed.post(705, channel: 700, author: 2, text: "On it", extra: about)],
                                 "linked": Typed.linked(channels: [Typed.channelSummary(700, name: "Relay work")], tasks: [taskSummary])])
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            if path.hasSuffix("/me") { return (200, Data(me.utf8)) }
            if method == "GET", path.hasPrefix(Typed.path("/posts") + "?") { return (200, Data(page.utf8)) }
            if method == "GET", path.hasPrefix(Typed.path("/moves") + "?") { return (200, Data("{}".utf8)) }
            if method == "GET", path == Typed.path("/tasks/PFE-12") { return (200, Data(card.utf8)) }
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
        XCTAssertEqual(model.paths[model.tab]?.last, .channel(700, focus: 705), "the post, at its place in its channel")
        XCTAssertEqual(PostJumps.shared.latest?.post, 705)
    }

    /// Auto mode: the switch sends the project's `auto`, named in the change's mask (standard JSON leaves a false out, so
    /// core would take it as nothing changed), and shows core's answer; if core says no, it goes back.
    func testTheAutoSwitchSetsTheProjectAndGoesBackIfRefused() async throws {
        let api = API(baseURL: URL(string: "https://tasks-\(UUID().uuidString).example")!, token: "mb_test")
        let model = AppModel(api: api)
        let refuse = Locked(false)
        let patches = Locked<[String]>([])
        let list = Typed.string(["projects": [Typed.project(1, key: "PFE", title: "Pointman for Editors")]])
        let saved = Typed.string(["project": Typed.project(1, key: "PFE", title: "Pointman for Editors", extra: ["auto": true])])
        BoardV1.answer(api, with: Recorder { method, path, body in
            if method == "GET", path == Typed.path("/projects") { return (200, list) }
            if method == "PATCH", path == Typed.path("/projects/project_1") {
                patches.withLock { $0.append(body) }
                if refuse.withLock({ $0 }) { return (403, #"{"error": {"code": "forbidden", "message": "Only the project's owner can change that."}}"#) }
                return (200, saved)
            }
            return (404, #"{"error": {"code": "not_found", "message": "Not Found"}}"#)
        })
        await model.projects.loadProjects(api, ws: "ws_1")
        XCTAssertEqual(model.projects.projects.first?.auto, false)
        try await model.projects.setAuto("PFE", true, api: api, ws: "ws_1")
        XCTAssertEqual(model.projects.projects.first?.auto, true)
        // only `auto` is sent: nothing else of the project changes
        XCTAssertEqual(patches.withLock { $0 }, [#"{"changes":{"auto":true},"project":{"id":"project_1"},"updateMask":"auto"}"#])

        refuse.withLock { $0 = true }
        do {
            try await model.projects.setAuto("PFE", false, api: api, ws: "ws_1")
            XCTFail("core refused it")
        } catch {
            XCTAssertTrue(LoadFailure(error).message.contains("owner"), LoadFailure(error).message)
        }
        XCTAssertEqual(patches.withLock { $0.last }, #"{"changes":{"auto":false},"project":{"id":"project_1"},"updateMask":"auto"}"#,
                       "a false goes named in the mask")
        XCTAssertEqual(model.projects.projects.first?.auto, true, "back as it was")
        XCTAssertFalse(ProjectSettingsView.autoLine.isEmpty)
    }

    /// A project an agent makes shows in the sidebars without a relaunch (MB-540; James, channel 6914 [16590]: EXT showed only
    /// after one). `project.updated` reads the projects again, and so does a project's own item event (made, renamed); a
    /// page of several reads them once, and a task's item event doesn't.
    func testANewProjectShowsWithoutARelaunch() async throws {
        let api = API(baseURL: URL(string: "https://tasks-\(UUID().uuidString).example")!, token: "mb_test")
        let model = AppModel(api: api)
        let made = Locked(false), renamed = Locked(false), lists = Locked(0)
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            if path.hasSuffix("/me") {
                return (200, Data(#"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "example", "name": "Example", "role": "ROLE_OWNER"}]}}"#.utf8))
            }
            if method == "GET", path == Typed.path("/projects") {
                lists.withLock { $0 += 1 }
                var projects = [Typed.project(1, key: "MB", title: "Message Board")]
                if made.withLock({ $0 }) {
                    projects.append(Typed.project(2, key: "EXT", title: renamed.withLock { $0 } ? "Extensions work" : "Extensions", rank: "b"))
                }
                return (200, Typed.json(["projects": projects]))
            }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        /// an event as ListEvents sends it; an item event carries its item under its level (`project`, `task`)
        func event(_ type: String, _ level: String? = nil, _ n: Int = 0, _ key: String = "", _ title: String = "") throws -> BoardEvent {
            var payload: [String: Any] = [:]
            if let level {
                payload[level] = level == "project" ? Typed.project(n, key: key, title: title)
                    : ["id": "\(level)_\(n)", "ref": key, "title": title]
            }
            return try Typed.boardEvent(Typed.event("evt_\(UUID().uuidString)", type, payload))
        }
        func titles() -> [String] { model.projects.projects.map(\.title) }
        func settle(until done: () -> Bool) async throws {
            for _ in 0..<50 where !done() { try await Task.sleep(for: .milliseconds(100)) }
        }

        await model.projects.loadProjects(api, ws: "ws_1")
        XCTAssertEqual(titles(), ["Message Board"])
        XCTAssertEqual(lists.withLock { $0 }, 1)

        made.withLock { $0 = true }                       // cairn makes EXT: core sends both, in one page
        model.apply([try event("project.updated"), try event("item.created", "project", 2, "EXT", "Extensions")])
        try await settle { titles() == ["Message Board", "Extensions"] }
        XCTAssertEqual(titles(), ["Message Board", "Extensions"], "there without a relaunch")
        try await Task.sleep(for: .milliseconds(300))
        // one read for the page by each list that shows projects: the sidebar's and the connected boards' (one call,
        // ListProjects, since the typed calls; /v1 had a route for each)
        XCTAssertEqual(lists.withLock { $0 }, 3, "one read for the page")

        model.apply([try event("item.updated", "task", 9, "EXT-1", "spacesheep 0.5.0")])
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(lists.withLock { $0 }, 3, "a task's change doesn't read the projects")

        renamed.withLock { $0 = true }                    // a project's own change does
        model.apply([try event("item.updated", "project", 2, "EXT", "Extensions work")])
        try await settle { titles().last == "Extensions work" }
        XCTAssertEqual(titles(), ["Message Board", "Extensions work"])
    }
}

/// Tasks in the board's search (James, channel 9495 [16508]: typing AGC-16 found the channels that talk about it, never the
/// task): core's `items` become search's tasks in core's order; an answer with none has none; a task found opens as its
/// ref does.
@MainActor
final class SearchTaskTests: XCTestCase {
    /// SearchPosts' answers as core gives them for two searches of the same board (two channels, posts naming
    /// AGC-16 and AGC-8): "AGC-16", a ref typed whole, is that task alone; "clientspec" is two, best first.
    private func found(posts: [Int], items: [(Int, String, String)]) -> [String: Any] {
        let texts = [1: "AGC-8 waits on AGC-16's ClientSpec", 2: "AGC-16 is in release 18, with AGC-21"]
        let titles = [1: "AGC-8 \u{00B7} talk", 2: "Release 18"]
        return ["posts": posts.map { Typed.post($0, channel: $0, author: 1, text: texts[$0]) },
                "channels": posts.map { Typed.channel($0, name: titles[$0] ?? "") },
                "items": items.map { Typed.id("task", $0.0) },
                "linked": Typed.linked(channels: posts.map { Typed.channelSummary($0, name: titles[$0] ?? "") },
                                       tasks: items.map { summary($0.0, $0.1, $0.2, "Backlog", "backlog") })]
    }
    private func summary(_ n: Int, _ ref: String, _ title: String, _ state: String, _ category: String) -> [String: Any] {
        ["id": "task_\(n)", "ref": ref, "title": title, "state": ["name": state, "category": "CATEGORY_\(category.uppercased())"]]
    }
    private var exact: [String: Any] { found(posts: [2, 1], items: [(17, "AGC-16", "Node: one ClientSpec per client")]) }
    private var words: [String: Any] {
        found(posts: [1], items: [(18, "AGC-17", "ClientSpec manifest v2 in core"), (17, "AGC-16", "Node: one ClientSpec per client")])
    }

    private func search(_ answer: [String: Any]) throws -> SearchResults {
        V1Models.search(try BoardV1.decode(Components.Schemas.SearchPostsResponse.self, from: Typed.json(answer)))
    }

    func testARefTypedWholeIsItsTask() throws {
        let results = try search(exact)
        XCTAssertEqual(results.tasks,
                       [PostTask(id: "item_17", ref: "AGC-16", title: "Node: one ClientSpec per client", state: "Backlog", category: "backlog")])
        XCTAssertEqual(results.channels?.map(\.title), ["Release 18", "AGC-8 \u{00B7} talk"], "the posts and channels as before")
        XCTAssertEqual(BoardSearch.hits(results).map(\.channel), [2, 1])
    }

    func testTasksByWordsKeepCoresOrder() throws {
        XCTAssertEqual(try search(words).tasks?.map(\.ref), ["AGC-17", "AGC-16"], "best first, as core sends them, not by ref")
    }

    func testAnAnswerWithoutItemsHasNoTasks() throws {
        var none = exact
        none["items"] = nil
        let results = try search(none)
        XCTAssertEqual(results.tasks, [])
        XCTAssertEqual(results.channels?.count, 2)
        XCTAssertEqual(try search([:]).tasks, [], "an empty answer: protobuf's JSON leaves empty lists out")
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

    // MARK: MB-690: times written in UTC read in yours

    /// A post's UTC times drawn where you are (James, 649 [24188]: boardsmith's "About 11:30 UTC", read on UTC+8):
    /// each form, the day rule, and what's left alone.
    @MainActor func testUTCTimesReadInYourZone() throws {
        let wita = try XCTUnwrap(TimeZone(identifier: "Asia/Makassar"))          // UTC+8, where James reads
        let gb = Locale(identifier: "en_GB")
        let posted = try XCTUnwrap(ISO8601DateFormatter().date(from: "2026-10-27T10:10:17Z"))
        func plain(_ s: String) -> String { LocalTimes.plain(s, posted: posted, zone: wita, locale: gb) }
        // The hour's padding and the space before AM/PM are the locale data's, and they differ between simulators
        // ("Wed 1:00" on the Air's, where this test expected "Wed 01:00"; a narrow no-break space before PM): compared
        // without them, so the test checks the zone, the day and the seconds rather than the platform (MB-769).
        func clock(_ s: String) -> String {
            s.replacing("\u{202F}", with: " ").replacing("\u{00A0}", with: " ").replacing(/(^|\s)0(\d:)/) { "\($0.1)\($0.2)" }
        }

        let text = "@james About 11:30 UTC for core and both nodes."
        XCTAssertEqual(LocalTimes.find(text, posted: posted).map(\.written), ["11:30 UTC"])
        let linked = LocalTimes.linkify(text, posted: posted, zone: wita, locale: gb)
        XCTAssertTrue(linked.hasPrefix("@james About [19:30](pointman://time?"), linked)
        let url = try XCTUnwrap(linked.firstMatch(of: /\((pointman:\/\/time\?[^)]+)\)/).flatMap { URL(string: String($0.1)) })
        XCTAssertEqual(LocalTimes.written(url), "Written as 11:30 UTC", "a tap says it as written")
        XCTAssertNil(LocalTimes.written(try XCTUnwrap(URL(string: "pointman://channel/12"))))

        // each form a post writes one in
        XCTAssertEqual(plain("11:30:05 UTC"), "19:30:05")
        XCTAssertEqual(plain("2026-10-27T11:30:00Z"), "19:30", ":00 seconds aren't drawn")
        XCTAssertEqual(plain("2026-10-27 11:30+00:00"), "19:30", "+00:00 is the zone, not seconds")
        XCTAssertEqual(LocalTimes.find("11:30:00 UTC, 2026-10-27 11:30+00:00 and 11:30:05 UTC", posted: posted).map(\.seconds),
                       [false, false, true])
        XCTAssertEqual(plain("2026-10-27T11:30:05.123Z"), "19:30:05")
        XCTAssertEqual(plain("27 Oct 11:30 UTC"), "19:30")
        XCTAssertEqual(plain("11:30 UTC 27 Oct"), "19:30")
        XCTAssertEqual(plain("by 11:30UTC, then"), "by 19:30, then")
        // its day: the post's, unless that's more than 12 hours away; another day where you are says which
        XCTAssertEqual(clock(plain("17:00 UTC")), "Wed 1:00", "the next day where you are")
        XCTAssertEqual(clock(plain("23:40 UTC")), "7:40", "13 hours after the post: last night's, this morning here")
        XCTAssertEqual(plain("3 Nov 11:30 UTC"), "3 Nov 19:30", "a week away says its date")
        // left alone: a bare time, one in another zone, code, a link, a time that isn't one, no post
        for same in ["10:30", "11:30 CET", "2026-10-27T11:30:00+05:00", "`11:30 UTC`", "[at 11:30 UTC](https://example.com)",
                     "25:00 UTC", "11:75 UTC", "UTC", "v2.11:30 UTC"] {
            XCTAssertEqual(plain(same), same, same)
        }
        XCTAssertEqual(LocalTimes.plain("11:30 UTC", posted: nil), "11:30 UTC", "no post, no day to read it on")
        XCTAssertEqual(clock(LocalTimes.shown(posted, posted: posted, zone: wita, locale: Locale(identifier: "en_US"))), "6:10 PM")

        // as a post's words draw it: a link, the words kept
        let drawn = MessageText.attributed("About 11:30 UTC", posted: posted)
        XCTAssertTrue(drawn.runs.contains { $0.link?.host == "time" }, "the time is its own link")
        XCTAssertEqual(String(MessageText.attributed("About 11:30 UTC").characters), "About 11:30 UTC", "no post: as written")
    }
}
