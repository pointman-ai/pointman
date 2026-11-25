import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Your sidebar's folds and items (James, channel 649 [11146]): read from `app.sidebar.folded` and `app.sidebar.items`,
/// and changed as the sidebar changes them. Your groups are core's rows, not settings (MB-822).
final class SidebarLayoutTests: XCTestCase {
    private typealias Layout = SidebarLayout

    private func layout(folded: [String] = []) -> Layout {
        Layout(AppConfig(values: [Layout.foldedKey: .array(folded.map(JSONValue.string))]))
    }

    func testReadsWhatItCanAndLeavesOutTheRest() {
        XCTAssertEqual(layout(folded: ["board", "channels", "dms", "projects"]).folded, [.projects, .board],
                       "channels (Board's old name) and dms aren't sections that fold")
        XCTAssertEqual(Layout(nil), Layout(), "nothing set: nothing folded")
        XCTAssertEqual(Layout(AppConfig(values: [Layout.foldedKey: .string("board")])).folded, [], "not a list")
    }

    /// `app.sidebar.groups` went with the flat board: one a device still has is left alone, neither read nor sent back.
    func testOldGroupsSettingsAreNotReadOrSent() {
        let l = Layout(AppConfig(values: ["app.sidebar.groups": .array([.object(["name": .string("Spark"), "channels": .array([.number(5)])])]),
                                          Layout.foldedKey: .array([.string("board")])]))
        XCTAssertEqual(l, Layout(folded: [.board]))
        XCTAssertEqual(Array(l.values.keys), [Layout.foldedKey])
    }

    func testSentAsItReadsAndNullWhenTheresNothing() {
        let l = Layout(folded: [.board])
        XCTAssertEqual(Layout(AppConfig(values: l.values)), l)
        XCTAssertEqual(l.values[Layout.foldedKey], .array([.string("board")]))
        XCTAssertEqual(Layout().values, [Layout.foldedKey: .null], "back to the default")
    }

    /// The items in your order, each once, the ones it doesn't know left out; none: Today alone; unset: Today,
    /// Needs you, Extensions, Pinned, Workflows and Board (James, channel 9921 [12920], [12928]; Pinned: MB-624; Workflows:
    /// FLOW-6, "a default sidebar item … before board", 21252 [21273]).
    func testItemsInYourOrder() {
        func items(_ list: JSONValue?) -> [Layout.Item] {
            Layout(AppConfig(values: list.map { [Layout.itemsKey: $0] } ?? [:])).items
        }
        XCTAssertEqual(items(nil), [.today, .needsYou, .extensions, .pinned, .workflows, .board])
        XCTAssertEqual(Layout.defaultItems, [.today, .needsYou, .extensions, .pinned, .workflows, .board])
        XCTAssertEqual(items(.array(["board", "needs_you", "channels", "board", "machines"].map(JSONValue.string))),
                       [.board, .needsYou, .machines], "channels isn't an item now: Board is")
        XCTAssertEqual(items(.array([])), [], "none set reads as none")
        XCTAssertEqual(Layout(items: []).shown, [.today], "and the sidebar draws Today alone, so there's somewhere to be")
        XCTAssertTrue(Layout(items: []).shows(.today))
        XCTAssertEqual(items(.string("today")), Layout.defaultItems, "not a list: the default")
        let l = Layout(items: [.inbox, .board])
        XCTAssertEqual(l.itemsList, [.string("inbox"), .string("board")])
        XCTAssertTrue(l.shows(.board))
        XCTAssertFalse(l.shows(.extensions))
        XCTAssertEqual(Layout.Item.allCases.map(\.rawValue),
                       ["today", "needs_you", "inbox", "extensions", "board", "projects", "usage", "machines", "workflows", "pinned"],
                       "settings/app.toml's values, in its order")
    }

    func testFolds() {
        var l = Layout()
        l.toggle(.projects)
        XCTAssertTrue(l.isFolded(.projects))
        l.toggle(.projects)
        XCTAssertFalse(l.isFolded(.projects))
    }
}

#if os(iOS)
/// The iPad's sidebar from `app.sidebar.items`, and its tabs while it's narrow (James, channel 9921 [12920], [12928], [12929]):
/// your items in your order, less Telemetry, which it hasn't. The iPhone's tabs are its own (`app.phone.tabs`, MB-972:
/// ThreadsAndTabsTests); on either, a list that isn't a tab opens in its sheet (loupe, [12943]).
@MainActor
final class TouchSidebarTests: XCTestCase {
    private typealias Tab = MessageBoard.Tab           // not SwiftUI's

    private func config(_ items: [String]?) -> AppConfig {
        AppConfig(values: items.map { [SidebarLayout.itemsKey: .array($0.map(JSONValue.string))] } ?? [:])
    }

    /// Your tabs set to `items` by the setting this device reads: the iPhone's own, the iPad's sidebar. The other isn't set.
    private func tabsConfig(_ items: [String]) -> AppConfig {
        let key = UIDevice.current.userInterfaceIdiom == .pad ? SidebarLayout.itemsKey : PhoneTabs.key
        return AppConfig(values: [key: .array(items.map(JSONValue.string))])
    }

    /// Six tabs, so More holds the last two, Home among them.
    private static let six = ["today", "needs_you", "extensions", "pinned", "workflows", "board"]

    private func layout(_ items: [String]?) -> SidebarLayout { SidebarLayout(config(items)) }

    /// Tiles of their own, empty: not the tests' shared panels.touch.tests, which other tests leave tiles in.
    private func freshTiles() throws -> TouchTiles {
        let kept = try XCTUnwrap(UserDefaults(suiteName: "touch-sidebar"))
        kept.removePersistentDomain(forName: "touch-sidebar")
        return TouchTiles(defaults: kept, key: "tiles")
    }

    /// The iPad sidebar's rows, in their order (the Board is one of them: your channels are its list's), and its tabs while it's narrow.
    private func check(_ items: [String]?, rows: [SidebarLayout.Item], tabs: [Tab], _ why: String,
                       file: StaticString = #filePath, line: UInt = #line) {
        let l = layout(items)
        XCTAssertEqual(l.touchItems, rows, "iPad: " + why, file: file, line: line)
        XCTAssertEqual(l.tabs, tabs, "its tabs: " + why, file: file, line: line)
    }

    func testTheDefault() {
        check(nil, rows: [.today, .needsYou, .extensions, .pinned, .workflows, .board],
              tabs: [.today, .needsYou, .extensions, .pinned, .workflows, .board],
              "nothing set: Today, Needs you, Extensions, Pinned, Workflows and Home: six tabs, iOS's More holding the last two")
        XCTAssertEqual(layout(nil).touchItems, SidebarLayout.defaultItems)
    }

    func testOneSetInItsOrder() {
        check(["machines", "board", "inbox", "today", "projects"], rows: [.machines, .board, .inbox, .today, .projects],
              tabs: [.mac, .board, .inbox, .today, .projects], "in the order written")
        check(["board", "needs_you"], rows: [.board, .needsYou], tabs: [.board, .needsYou], "no Today")
    }

    func testNoneIsTodayAlone() {
        check([], rows: [.today], tabs: [.today], "none set")
    }

    func testTelemetryIsLeftOut() {
        check(["today", "usage", "board"], rows: [.today, .board], tabs: [.today, .board], "Telemetry isn't on the iPad")
        check(["usage"], rows: [.today], tabs: [.today], "Telemetry alone: nothing left, so Today")
        let every = SidebarLayout.Item.allCases.map(\.rawValue)
        XCTAssertEqual(layout(every).tabs, [.today, .needsYou, .inbox, .extensions, .board, .projects, .mac, .workflows, .pinned],
                       "every one: nine tabs, iOS's More holding those past five")
    }

    func testRowsAndTabsMatch() {
        for item in SidebarLayout.Item.allCases {
            guard let tab = Tab(item) else { XCTAssertEqual(item, .usage); continue }
            if let pick = SidebarPick(tab) {
                XCTAssertEqual(pick.tab, tab, "\(item)'s row is its tab")
                XCTAssertEqual(BoardSidebar.item(for: pick), item)
            } else {
                XCTAssertTrue([.needsYou, .inbox, .extensions, .mac, .pinned, .workflows].contains(tab),
                              "\(item): a tile")
            }
        }
    }

    /// On the iPhone a ring's or a link's place goes by the phone's own tabs, never the sidebar's (loupe, channel 2800
    /// [77633]): a tab, to it; a row of Home's, Home with it pushed, as tapping the row does; anything else, You with it
    /// pushed. A sheet only where neither Home nor You has it.
    func testAPlaceThatIsntATabOpensWhereItsRowIs() throws {
        guard UIDevice.current.userInterfaceIdiom == .phone else { throw XCTSkip("the iPhone's tabs") }
        func opened(_ tabs: [String], _ place: TodayPlace) -> AppModel {
            let model = AppModel()
            model.useColumns(false)
            model.config = tabsConfig(tabs)
            model.go(to: place)
            return model
        }
        let four = PhoneTabs.standard
        let asked = opened(four, .asked)                // Today's Asked ring (MB-849): the Inbox, at Asked of you
        XCTAssertEqual(asked.tab, .inbox, "a tab")
        XCTAssertTrue(asked.showAsked, "the Inbox goes to Asked of you, then sets it back")
        XCTAssertNil(asked.listSheet)

        let needs = opened(four, .needsYou)
        XCTAssertEqual(needs.tab, .board, "Home's row, never the Inbox")
        XCTAssertEqual(needs.paths[.board], [.list(.needsYou)], "pushed, as its row does")
        XCTAssertNil(needs.listSheet, "never a sheet")

        let machines = opened(four, .machines)
        XCTAssertEqual(machines.tab, .you)
        XCTAssertEqual(machines.paths[.you], [.list(.mac)])
        XCTAssertNil(machines.listSheet)

        XCTAssertEqual(opened(["needs_you", "machines"], .needsYou).tab, .needsYou, "a tab of yours")
        XCTAssertEqual(opened(["needs_you", "machines"], .machines).tab, .mac)
        let noHome = opened(["inbox", "you"], .needsYou)
        XCTAssertEqual(noHome.tab, .you, "no Home: You has it (PhoneTabs.places)")
        XCTAssertEqual(noHome.paths[.you], [.list(.needsYou)])

        let neither = opened(["today", "board"], .machines)
        XCTAssertEqual(neither.listSheet, .mac, "no You, and not Home's: its sheet")
        XCTAssertNotEqual(neither.tab, .mac)
        neither.open(.channel(40))                      // a row in it
        XCTAssertEqual(neither.paths[.mac], [.channel(40)], "in the sheet's own stack")
        neither.open(.channel(3), in: .board)           // a push: Home is a tab
        XCTAssertNil(neither.listSheet, "a tab's route closes the sheet")
        XCTAssertEqual(neither.paths[.board], [.channel(3)])
    }

    /// On an iPad narrowed to its tabs, a ring's or a link's list that isn't one of them opens in its sheet, its own stack,
    /// and a channel opened from it opens there; one that is a tab goes to it, closing the sheet.
    func testAHiddenListsLinkOpensItsSheet() throws {
        guard UIDevice.current.userInterfaceIdiom == .pad else { throw XCTSkip("the iPad's; the iPhone's is testAPlaceThatIsntATabOpensWhereItsRowIs") }
        let model = AppModel()
        model.useColumns(false)
        model.config = tabsConfig(["today", "board"])
        XCTAssertEqual(model.tabs, [.today, .board])

        model.go(to: .machines)                      // Today's Machines ring, or its pointman://machines link
        XCTAssertEqual(model.listSheet, .mac, "Machines isn't a tab: its sheet")
        XCTAssertEqual(model.tab, .today, "the tabs stay as they were")
        model.open(.channel(40))                      // a row in it
        XCTAssertEqual(model.paths[.mac], [.channel(40)], "in the sheet's own stack")
        XCTAssertEqual(model.paths[.today], [])

        model.go(to: .needsYou)
        XCTAssertEqual(model.listSheet, .needsYou, "Needs you's ring: its sheet, with neither it nor the Inbox a tab")
        XCTAssertEqual(model.paths[.needsYou], [], "afresh")
        model.open(.channel(41), in: .needsYou)
        XCTAssertEqual(model.paths[.needsYou], [.channel(41)])

        model.open(.channel(3), in: .board)             // a push: the Board is a tab
        XCTAssertNil(model.listSheet, "a tab's route closes the sheet")
        XCTAssertEqual(model.tab, .board)
        XCTAssertEqual(model.paths[.board], [.channel(3)])

        model.open(.channel(42), in: .inbox)          // a route for a list that isn't a tab: where you are
        XCTAssertEqual(model.tab, .board)
        XCTAssertEqual(model.paths[.board], [.channel(3), .channel(42)])

        model.go(.mac)                               // ⌘3
        XCTAssertEqual(model.listSheet, .mac)
        model.config = tabsConfig(["today", "inbox", "machines"])
        model.listSheet = nil
        model.go(to: .needsYou)
        XCTAssertNil(model.listSheet, "with only the Inbox shown, Needs you's ring goes to the Inbox's tab")
        XCTAssertEqual(model.tab, .inbox)
        model.go(to: .machines)
        XCTAssertEqual(model.tab, .mac)
        model.go(to: .asked)                         // Today's Asked ring (MB-849): the Inbox, at Asked of you
        XCTAssertEqual(model.tab, .inbox)
        XCTAssertTrue(model.showAsked, "the Inbox goes to Asked of you, then sets it back")
        model.config = tabsConfig(["today", "board"])
        model.go(to: .asked)
        XCTAssertEqual(model.listSheet, .inbox, "the Inbox isn't a tab: its sheet")
    }

    /// On the iPad, Needs you, Inbox, Machines and Extensions open as tiles from the sidebar, a ring or a key, or bring
    /// forward the one showing them (James, channel 5179 [12954]); the middle column keeps what it had. Narrowed to the
    /// tabs a list's sheet carries back as its tile.
    func testTheIPadOpensListsAsTiles() throws {
        let model = AppModel()
        let tiles = try freshTiles()
        tiles.connect(model)
        model.config = tabsConfig(["today", "board"])
        model.useColumns(true)
        model.sidebarPick = .board
        model.show(.channel(3))

        model.go(to: .machines)                      // Today's Machines ring
        XCTAssertEqual(tiles.focusedPanel?.content?.shownList, .machines, "a Machines tile, in front")
        XCTAssertEqual(model.sidebarPick, .board, "the middle column keeps your channels")
        let one = tiles.count
        model.go(.inbox)                             // ⌘1
        XCTAssertEqual(tiles.focusedPanel?.content?.shownList, .inbox)
        XCTAssertEqual(tiles.count, one + 1, "an Inbox tile beside it")
        model.go(.mac)                               // ⌘3
        XCTAssertEqual(tiles.focusedPanel?.content?.shownList, .machines)
        XCTAssertEqual(tiles.count, one + 1, "the Machines tile there is, brought forward: no new one")
        model.openTile?(.extensions)                 // the sidebar's Extensions
        XCTAssertEqual(tiles.focusedPanel?.content?.kind, .extensions)
        model.go(to: .needsYou)
        XCTAssertEqual(tiles.focusedPanel?.content?.shownList, .needsYou)
        XCTAssertEqual(tiles.focusedPanel?.content?.label, "Needs you", "its tile's title")
        XCTAssertNil(model.listSheet, "no sheets over the iPad's columns")

        model.useColumns(false)                      // narrowed: the channel goes to the Board's tab
        XCTAssertEqual(model.tab, .board)
        XCTAssertEqual(model.paths[.board], [.channel(3)])
        guard UIDevice.current.userInterfaceIdiom == .pad else { return }      // an iPhone's lists go by its own tabs
        tiles.close(tiles.focused)                   // Needs you's tile gone
        model.go(to: .needsYou)
        XCTAssertEqual(model.listSheet, .needsYou, "narrowed, its sheet")
        let before = tiles.count
        model.useColumns(true)                       // widened: the sheet's list as a tile
        XCTAssertNil(model.listSheet)
        XCTAssertEqual(tiles.focusedPanel?.content?.shownList, .needsYou)
        XCTAssertEqual(tiles.count, before + 1)
        XCTAssertEqual(model.sidebarPick, .board)
    }

    /// "What goes here?", Show Here and the + menu offer Needs you, Machines, Pinned and Workflows beside the Inbox (James,
    /// channel 5179 [12954]; MB-624; FLOW-6), not Telemetry, which is the Mac's.
    func testThePickersOfferTheLists() {
        let lists = TileChooser.contents.compactMap(\.shownList)
        XCTAssertEqual(lists, [.inbox, .needsYou, .machines, .pinned, .workflows], "after one another, where the Inbox was")
        XCTAssertEqual(Set(TileChooser.contents.map(TileChooser.id)).count, TileChooser.contents.count, "each its own row")
        XCTAssertEqual(TileChooser.contents.map(\.label), ["Channel", "Project", "Inbox", "Needs you", "Machines", "Pinned", "Workflows",
                                                         "Terminal", PanelKind.accounts.title, "Extensions"])
    }

    // MARK: renders (TEST_RUNNER_SIDEBAR_PROOF_DIR=<dir>): the real MainTabs in a window, light and dark

    private let now = Date().timeIntervalSince1970

    private func decode<T: Decodable>(_ type: T.Type, _ json: [String: Any]) throws -> T {
        try API.decoder.decode(T.self, from: JSONSerialization.data(withJSONObject: json))
    }

    private func proofModel(_ items: [String]?) throws -> AppModel {
        let model = AppModel()
        let james: [String: Any] = ["id": 9, "handle": "james", "name": "James", "kind": "human"]
        let loupe: [String: Any] = ["id": 4, "handle": "loupe", "name": "Loupe", "kind": "agent"]
        let patchbay: [String: Any] = ["id": 5, "handle": "patchbay", "name": "Patchbay", "kind": "agent"]
        model.me = try decode(Member.self, james)
        model.members = try [james, loupe, patchbay].map { try decode(Member.self, $0) }
        func channel(_ id: Int, _ title: String, unread: Int = 0, mentions: Int = 0, dm: [String: Any]? = nil) throws -> Channel {
            Channel(id: id, kind: dm == nil ? "channel" : "dm", title: title, members: try dm.map { try [james, $0].map { try decode(Member.self, $0) } },
                    createdAt: now - 86400, lastPostAt: now - Double(id) * 900, unread: unread, mentions: mentions, joined: true)
        }
        model.channels = try [channel(1, "General"), channel(2, "Ext Pages", unread: 4, mentions: 1), channel(3, "Planning"),
                              channel(4, "Scene", unread: 2), channel(20, "Loupe", unread: 1, dm: loupe),
                              channel(21, "Patchbay", dm: patchbay)]
        func message(_ id: Int, by author: [String: Any], _ body: String, ago: Double, decision: [String: Any]? = nil) -> [String: Any] {
            var m: [String: Any] = ["id": id, "channel_id": 9921, "author": author, "body": body,
                                    "kind": "message", "meta": [:], "created_at": now - ago, "deleted": false,
                                    "attachments": [], "attachment_count": 0, "reactions": [], "mentions": []]
            if let decision { m["decision"] = decision }
            return m
        }
        let decision: [String: Any] = ["options": ["1: nowhere", "2: a sheet"], "pick": 2, "for": [9], "asker": "loupe", "status": "open"]
        let needs = try [
            decode(NeedsYouItem.self, ["kind": "decision", "message": message(12942, by: loupe, "@james a list with no tab: where should its ring go?",
                                                                             ago: 600, decision: decision),
                                       "channel": ["id": 9921, "title": "Ext Pages", "kind": "channel"]]),
            decode(NeedsYouItem.self, ["kind": "question", "message": message(12950, by: patchbay, "@james should the 4 repos go public now?", ago: 3600),
                                       "channel": ["id": 9921, "title": "Ext Pages", "kind": "channel"]]),
        ]
        model.needsYouCache = needs
        model.needsYou = 2
        model.inboxUnread = 5
        model.config = items.map(tabsConfig) ?? AppConfig(values: [:])
        return model
    }

    private func shoot(_ name: String, items: [String]?, _ setUp: (AppModel) -> Void) async throws {
        guard let dir = ProcessInfo.processInfo.environment["SIDEBAR_PROOF_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("SIDEBAR_PROOF_DIR not set")
        }
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        for (look, style) in [("light", UIUserInterfaceStyle.light), ("dark", .dark)] {
            let model = try proofModel(items)
            let tiles = try freshTiles()
            tiles.connect(model)
            setUp(model)
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            window.rootViewController = UIHostingController(rootView: MainTabs().environment(model).environment(tiles))
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(2))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
            let url = dir.appendingPathComponent("\(device)-\(name)-\(look).png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    /// A channel opened from a tab past the fifth has one navigation bar, so one back button (MB-743): iOS's own More put
    /// its navigation bar over the tab's own stack, and every page under it showed two ‹ stacked.
    func testATabPastTheFifthHasOneNavigationBar() async throws {
        guard UIDevice.current.userInterfaceIdiom == .phone else { throw XCTSkip("the iPhone's tabs") }
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        for path: [Route] in [[], [.channel(9921)]] {
            let model = try proofModel(Self.six)
            XCTAssertEqual(model.tabs.count, 6, "six tabs, Home sixth")
            let tiles = try freshTiles()
            tiles.connect(model)
            model.tab = .board
            model.paths[.board] = path
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.rootViewController = UIHostingController(rootView: MainTabs().environment(model).environment(tiles))
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(2))
            XCTAssertEqual(Self.navigationBars(in: window), 1, path.isEmpty ? "Home's list" : "a channel in it")
            window.isHidden = true
        }
    }

    /// More left at its list, another tab, then More again: its list, as iOS's More did; left on a tab, that tab (MB-743).
    /// Each step is what MainTabs calls: its tab bar's pick (tapped), the tab in front changing (shown), More's list and
    /// the button back to it (picked, back), a page opened (opened).
    func testMoreTappedAgainShowsWhatItShowedLast() {
        let more: [Tab] = [.workflows, .board]
        var nav = MoreNav()
        nav.shown(.today, more: more)                                    // launched on Today
        XCTAssertEqual(nav.tapped(from: .today, more: more), .workflows, "More the first time: its first tab")
        nav.shown(.workflows, more: more)
        XCTAssertTrue(nav.showsList(.workflows, more: more), "under its list")
        nav.picked()
        nav.shown(.board, more: more)
        XCTAssertFalse(nav.showsList(.board, more: more), "Home picked in it")
        nav.back(from: .board)
        XCTAssertTrue(nav.showsList(.board, more: more), "back to the list")

        nav.shown(.today, more: more)                                    // another tab, then More again
        XCTAssertEqual(nav.tapped(from: .today, more: more), .board)
        nav.shown(.board, more: more)
        XCTAssertTrue(nav.showsList(.board, more: more), "More left at its list shows its list")
        XCTAssertNil(nav.tapped(from: .board, more: more), "More in front already")

        nav.picked()                                                     // left on the Board: the Board
        nav.shown(.board, more: more)
        nav.shown(.pinned, more: more)
        XCTAssertEqual(nav.tapped(from: .pinned, more: more), .board)
        nav.shown(.board, more: more)
        XCTAssertFalse(nav.showsList(.board, more: more), "More left on Home shows Home")

        nav.back(from: .board)                                           // a link: a channel on the Board takes the list away
        nav.shown(.today, more: more)
        nav.shown(.board, more: more)
        nav.opened([.channel(9921)])
        XCTAssertFalse(nav.showsList(.board, more: more), "a channel opened there")
        nav.back(from: .board)                                           // or another of More's tabs
        nav.shown(.workflows, more: more)
        XCTAssertFalse(nav.showsList(.workflows, more: more), "Workflows opened by a link")

        var launched = MoreNav()                                         // launched on the Board: More goes back to it
        launched.shown(.board, more: more)
        launched.shown(.today, more: more)
        XCTAssertEqual(launched.tapped(from: .today, more: more), .board)
        launched.shown(.board, more: more)
        XCTAssertFalse(launched.showsList(.board, more: more))
    }

    /// The navigation bars on screen in `window`.
    private static func navigationBars(in window: UIWindow) -> Int {
        func shown(_ view: UIView) -> Bool {
            var at: UIView? = view
            while let v = at {
                if v.isHidden || v.alpha < 0.01 { return false }
                at = v.superview
            }
            return view.convert(view.bounds, to: window).intersects(window.bounds) && !view.bounds.isEmpty
        }
        func all(_ view: UIView) -> [UIView] { [view] + view.subviews.flatMap(all) }
        return all(window).filter { $0 is UINavigationBar && shown($0) }.count
    }

    /// The Board past the fifth tab (MB-743): its list under More, and a channel in it.
    func testRenderTheBoardUnderMore() async throws {
        try await shoot("more-board", items: Self.six) { model in model.tab = .board }
        try await shoot("more-channel", items: Self.six) { model in
            model.tab = .board
            model.paths[.board] = [.channel(9921)]
        }
    }

    /// The default, with Needs you open: the iPhone's four tabs (its sheet over them), the iPad's sidebar (its tile).
    func testRenderTheDefault() async throws {
        try await shoot("default", items: nil) { model in model.go(to: .needsYou) }
    }

    /// Every item, Telemetry left out: on the iPhone, More holds those past five; on the iPad, Extensions' tile.
    func testRenderEveryItem() async throws {
        try await shoot("every", items: SidebarLayout.Item.allCases.map(\.rawValue)) { model in
            if model.columns { model.openTile?(.extensions) }
        }
    }

    /// A list that isn't a tab, from its ring: Machines' sheet over the tabs (the iPad: its tile).
    func testRenderAHiddenList() async throws {
        try await shoot("hidden", items: ["today", "board"]) { model in model.go(to: .machines) }
    }

    /// Today's badge (MB-575): the two waiting on you on Today's tab and row, as on Needs you's, with Today open on its
    /// Waiting on you (core's page as TodayFake makes it from the same two).
    func testRenderTodaysBadge() async throws {
        try await shoot("today-badge", items: nil) { model in
            let core = FakeTodayCore(page: TodayFake.page(TodayStateBefore(needs: model.needsYouCache ?? [], machinesOnline: 2, machines: 3)))
            model.todayStore.core = { _ in core }
            model.todayStore.launch = { _ in nil }
            model.go(.today)
        }
    }
}
#endif
