import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Your sidebar's folds and groups (James, channel 649 [11146]): read from `app.sidebar.folded` and
/// `app.sidebar.groups`, laid over the channels there are, and changed as the Mac's sidebar changes it.
final class SidebarLayoutTests: XCTestCase {
    private typealias Layout = SidebarLayout

    private func group(_ name: String, _ ids: [Int], folded: Bool? = nil) -> JSONValue {
        var t: [String: JSONValue] = ["name": .string(name), "channels": .array(ids.map { .number(Double($0)) })]
        if let folded { t["folded"] = .bool(folded) }
        return .object(t)
    }

    private func layout(folded: [String] = [], groups: [JSONValue]) -> Layout {
        Layout(AppConfig(values: [Layout.foldedKey: .array(folded.map(JSONValue.string)), Layout.groupsKey: .array(groups)]))
    }

    func testReadsWhatItCanAndLeavesOutTheRest() {
        let l = layout(folded: ["board", "channels", "dms", "projects"], groups: [
            group("Spark", [12, 40], folded: true),
            group("  Ops ", [3, 12, 7]),                       // 12 is Spark's already
            group("spark", [9]),                              // a name used already, in any case
            .object(["channels": .array([.number(5)])]),      // no name
            .object(["name": .string("Odd"), "channels": .array([.number(-1), .number(2.5), .string("8"), .number(8)])]),
        ])
        XCTAssertEqual(l.folded, [.projects, .board], "channels (Board's old name) and dms aren't sections that fold")
        XCTAssertEqual(l.groups, [Layout.Group(name: "Spark", oldChannels: [12, 40], folded: true),
                                  Layout.Group(name: "Ops", oldChannels: [3, 7]),
                                  Layout.Group(name: "Odd", oldChannels: [8])])
        XCTAssertEqual(Layout(nil), Layout(), "nothing set: nothing folded, no groups")
        XCTAssertEqual(Layout(AppConfig(values: [Layout.groupsKey: .string("Spark")])).groups, [], "not a list")
    }

    /// Unknown ids are dropped, each group's in its order, then the rest in the board's, new channels among them.
    func oldTestLaidOverTheChannelsThereAre() {
        let l = layout(groups: [group("Spark", [40, 99, 12]), group("Empty", [98])])
        let a = l.arrange([3, 12, 40, 41], id: { $0 })
        XCTAssertEqual(a.groups.map(\.group.name), ["Spark", "Empty"])
        XCTAssertEqual(a.groups.map(\.oldChannels), [[40, 12], []], "99 and 98 aren't there now")
        XCTAssertEqual(a.rest, [3, 41], "in no group: as the board lists them, 41 new")
        XCTAssertEqual(l.ordered([3, 12, 40, 41], id: { $0 }), [40, 12, 3, 41], "⌘1–9 go groups first")
    }

    func testSentAsItReadsAndNullWhenTheresNothing() throws {
        var l = Layout(folded: [.board], groups: [Layout.Group(name: "Spark", oldChannels: [12, 40], folded: true)])
        XCTAssertEqual(Layout(AppConfig(values: l.values)), l)
        XCTAssertEqual(l.values[Layout.foldedKey], .array([.string("board")]))
        XCTAssertEqual(l.values[Layout.groupsKey], .array([group("Spark", [12, 40], folded: true)]))
        let data = try JSONEncoder().encode(l.values[Layout.groupsKey])
        XCTAssertEqual(String(decoding: data, as: UTF8.self).contains("12.0"), false, "ids go as whole numbers")
        l = Layout()
        XCTAssertEqual(l.values, [Layout.foldedKey: .null, Layout.groupsKey: .null], "back to the defaults")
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
        l.groups = [Layout.Group(name: "Spark", oldChannels: [])]
        l.toggleGroup("SPARK")
        XCTAssertTrue(l.groups[0].folded, "a group by its name in any case")
    }

    func testGroupsMadeRenamedAndDeleted() throws {
        var l = Layout()
        XCTAssertEqual(try l.addGroup(with: 12), "New Group")
        XCTAssertEqual(try l.addGroup(), "New Group 2")
        XCTAssertEqual(l.group(of: 12), "New Group")
        try l.renameGroup("New Group", to: "  Spark ")
        XCTAssertEqual(l.groups.map(\.name), ["Spark", "New Group 2"])
        try l.renameGroup("Spark", to: "SPARK")
        XCTAssertEqual(l.groups[0].name, "SPARK", "its own name in another case")
        XCTAssertThrowsError(try l.renameGroup("SPARK", to: "new group 2"), "another group's")
        XCTAssertThrowsError(try l.renameGroup("SPARK", to: "   "), "no name")
        XCTAssertThrowsError(try l.renameGroup("SPARK", to: String(repeating: "x", count: 65)), "too long")
        XCTAssertThrowsError(try l.addGroup("spark"))
        l.deleteGroup("spark")
        XCTAssertEqual(l.groups.map(\.name), ["New Group 2"])
        XCTAssertNil(l.group(of: 12), "its channels go back to the plain list")
        XCTAssertEqual(l.arrange([12], id: { $0 }).rest, [12])
    }

    func testMovedIntoAndOutOfGroups() throws {
        var l = layout(groups: [group("Spark", [12, 40]), group("Ops", [3])])
        try l.move(40, to: "Ops", before: 3)
        XCTAssertEqual(l.groups.map(\.oldChannels), [[12], [40, 3]], "out of Spark, before 3")
        try l.move(12, to: "ops")
        XCTAssertEqual(l.groups.map(\.oldChannels), [[], [40, 3, 12]], "at the end")
        try l.move(3, to: nil)
        XCTAssertEqual(l.groups.map(\.oldChannels), [[], [40, 12]], "the plain list")
        try l.move(40, to: "Ops", before: 12)
        XCTAssertEqual(l.groups[1].oldChannels, [40, 12], "in its own group, before the one after it: where it was")
        l.groups[0].oldChannels = Array(100..<164)
        XCTAssertThrowsError(try l.move(40, to: "Spark"), "a group holds 64")
        XCTAssertEqual(l.groups[1].oldChannels, [40, 12], "and nothing moved")
    }

    /// Up and down go past a group's edges into the next, ones that aren't there now skipped.
    func testSteppedUpAndDown() throws {
        var l = layout(groups: [group("Spark", [12, 99, 40]), group("Ops", [98, 3])])
        let here: Set<Int> = [3, 12, 40, 41]
        XCTAssertTrue(try l.step(40, by: -1, present: here))
        XCTAssertEqual(l.groups[0].oldChannels, [40, 99, 12], "past 99, which isn't there")
        XCTAssertFalse(try l.step(40, by: -1, present: here), "the top of the first group")
        XCTAssertTrue(try l.step(12, by: 1, present: here))
        XCTAssertEqual(l.groups.map(\.oldChannels), [[40, 99], [98, 12, 3]], "into Ops, at the top of what shows")
        XCTAssertTrue(try l.step(12, by: -1, present: here))
        XCTAssertEqual(l.groups.map(\.oldChannels), [[40, 99, 12], [98, 3]], "back to the end of Spark")
        XCTAssertTrue(try l.step(3, by: 1, present: here))
        XCTAssertEqual(l.groups[1].oldChannels, [98], "down from the last group's last: the plain list")
        XCTAssertFalse(try l.step(3, by: 1, present: here), "the plain list keeps the board's order")
        XCTAssertTrue(try l.step(41, by: -1, present: here))
        XCTAssertEqual(l.groups[1].oldChannels, [98, 41], "up from the plain list: the end of the last group")
        var none = Layout()
        XCTAssertFalse(try none.step(41, by: -1, present: here), "no groups")

        XCTAssertTrue(l.stepGroup("Ops", by: -1))
        XCTAssertEqual(l.groups.map(\.name), ["Ops", "Spark"])
        XCTAssertFalse(l.stepGroup("Ops", by: -1))
    }
}

#if os(iOS)
/// The iPad's sidebar and the iPhone's tabs from `app.sidebar.items` (James, channel 9921 [12920], [12928], [12929]): your
/// items in your order, less Telemetry, which they haven't; a list that isn't a tab opens in its sheet (loupe, [12943]).
@MainActor
final class TouchSidebarTests: XCTestCase {
    private typealias Tab = MessageBoard.Tab           // not SwiftUI's

    private func config(_ items: [String]?) -> AppConfig {
        AppConfig(values: items.map { [SidebarLayout.itemsKey: .array($0.map(JSONValue.string))] } ?? [:])
    }

    private func layout(_ items: [String]?) -> SidebarLayout { SidebarLayout(config(items)) }

    /// Tiles of their own, empty: not the tests' shared panels.touch.tests, which other tests leave tiles in.
    private func freshTiles() throws -> TouchTiles {
        let kept = try XCTUnwrap(UserDefaults(suiteName: "touch-sidebar"))
        kept.removePersistentDomain(forName: "touch-sidebar")
        return TouchTiles(defaults: kept, key: "tiles")
    }

    /// iPad rows, as the sidebar lays them out (the Board's sections on their own), and the iPhone's tabs.
    private func check(_ items: [String]?, rows: [[SidebarLayout.Item]], tabs: [Tab], _ why: String,
                       file: StaticString = #filePath, line: UInt = #line) {
        let l = layout(items)
        XCTAssertEqual(BoardSidebar.runs(l.touchItems), rows, "iPad: " + why, file: file, line: line)
        XCTAssertEqual(l.tabs, tabs, "iPhone: " + why, file: file, line: line)
    }

    func testTheDefault() {
        check(nil, rows: [[.today, .needsYou, .extensions, .pinned, .workflows], [.board]],
              tabs: [.today, .needsYou, .extensions, .pinned, .workflows, .board],
              "nothing set: Today, Needs you, Extensions, Pinned, Workflows and the Board: six tabs, iOS's More holding the last two")
        XCTAssertEqual(layout(nil).touchItems, SidebarLayout.defaultItems)
    }

    func testOneSetInItsOrder() {
        check(["machines", "board", "inbox", "today", "projects"], rows: [[.machines], [.board], [.inbox, .today, .projects]],
              tabs: [.mac, .board, .inbox, .today, .projects], "in the order written, the rows after the Board in a section of their own")
        check(["board", "needs_you"], rows: [[.board], [.needsYou]], tabs: [.board, .needsYou], "no Today")
    }

    func testNoneIsTodayAlone() {
        check([], rows: [[.today]], tabs: [.today], "none set")
    }

    func testTelemetryIsLeftOut() {
        check(["today", "usage", "board"], rows: [[.today], [.board]], tabs: [.today, .board], "Telemetry isn't on the iPad or iPhone")
        check(["usage"], rows: [[.today]], tabs: [.today], "Telemetry alone: nothing left, so Today")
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
                XCTAssertTrue([.board, .needsYou, .inbox, .extensions, .mac, .pinned, .workflows].contains(tab),
                              "\(item): the Board's channels, or a tile")
            }
        }
        XCTAssertEqual(SidebarPick.oldChannel(3).tab, .board)
        XCTAssertEqual(BoardSidebar.item(for: .oldChannel(3)), .board)
    }

    /// On the iPhone, a ring's or a link's list that isn't one of your tabs opens in its sheet, its own stack, and a
    /// channel opened from it opens there; one that is a tab goes to it, closing the sheet.
    func testAHiddenListsLinkOpensItsSheet() {
        let model = AppModel()
        model.useColumns(false)
        model.config = config(["today", "board"])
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

        model.open(.oldChannel(3), in: .board)          // a push: the Board is a tab
        XCTAssertNil(model.listSheet, "a tab's route closes the sheet")
        XCTAssertEqual(model.tab, .board)
        XCTAssertEqual(model.paths[.board], [.oldChannel(3)])

        model.open(.channel(42), in: .inbox)          // a route for a list that isn't a tab: where you are
        XCTAssertEqual(model.tab, .board)
        XCTAssertEqual(model.paths[.board], [.oldChannel(3), .channel(42)])

        model.go(.mac)                               // ⌘3
        XCTAssertEqual(model.listSheet, .mac)
        model.config = config(["today", "inbox", "machines"])
        model.listSheet = nil
        model.go(to: .needsYou)
        XCTAssertNil(model.listSheet, "with only the Inbox shown, Needs you's ring goes to the Inbox's tab")
        XCTAssertEqual(model.tab, .inbox)
        model.go(to: .machines)
        XCTAssertEqual(model.tab, .mac)
        model.go(to: .asked)                         // Today's Asked ring (MB-849): the Inbox, at Asked of you
        XCTAssertEqual(model.tab, .inbox)
        XCTAssertTrue(model.showAsked, "the Inbox goes to Asked of you, then sets it back")
        model.config = config(["today", "board"])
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
        model.config = config(["today", "board"])
        model.useColumns(true)
        model.sidebarPick = .oldChannel(3)

        model.go(to: .machines)                      // Today's Machines ring
        XCTAssertEqual(tiles.focusedPanel?.content?.shownList, .machines, "a Machines tile, in front")
        XCTAssertEqual(model.sidebarPick, .oldChannel(3), "the middle column keeps the channel")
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
        XCTAssertEqual(model.paths[.board], [.oldChannel(3)])
        tiles.close(tiles.focused)                   // Needs you's tile gone
        model.go(to: .needsYou)
        XCTAssertEqual(model.listSheet, .needsYou, "on the iPhone, its sheet")
        let before = tiles.count
        model.useColumns(true)                       // widened: the sheet's list as a tile
        XCTAssertNil(model.listSheet)
        XCTAssertEqual(tiles.focusedPanel?.content?.shownList, .needsYou)
        XCTAssertEqual(tiles.count, before + 1)
        XCTAssertEqual(model.sidebarPick, .oldChannel(3))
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
        func oldChannel(_ id: Int, _ name: String, unread: Int = 0, mentions: Int = 0, dm: [String: Any]? = nil) throws -> oldChannel {
            var c: [String: Any] = ["id": id, "kind": dm == nil ? "channel" : "dm", "created_at": now - 86400,
                                    "last_message_at": now - Double(id) * 900, "unread": unread, "last_read": 0,
                                    "mentions": mentions, "title": dm == nil ? "#\(name)" : name, "thread_count": 12]
            if let dm { c["members"] = [james, dm] } else { c["name"] = name }
            return try decode(oldChannel.self, c)
        }
        model.oldChannels = try [oldChannel(1, "general"), oldChannel(2, "extensions", unread: 4, mentions: 1), oldChannel(3, "board-eng"),
                              oldChannel(4, "scene", unread: 2), oldChannel(20, "Loupe", unread: 1, dm: loupe),
                              oldChannel(21, "Patchbay", dm: patchbay)]
        func message(_ id: Int, by author: [String: Any], _ body: String, ago: Double, decision: [String: Any]? = nil) -> [String: Any] {
            var m: [String: Any] = ["id": id, "channel_id": 2, "thread_id": 9921, "author": author, "body": body,
                                    "kind": "message", "meta": [:], "created_at": now - ago, "deleted": false,
                                    "reply_count": 0, "attachments": [], "attachment_count": 0, "reactions": [], "mentions": []]
            if let decision { m["decision"] = decision }
            return m
        }
        let decision: [String: Any] = ["options": ["1: nowhere", "2: a sheet"], "pick": 2, "for": [9], "asker": "loupe", "status": "open"]
        let needs = try [
            decode(NeedsYouItem.self, ["kind": "decision", "message": message(12942, by: loupe, "@james a list with no tab: where should its ring go?",
                                                                             ago: 600, decision: decision),
                                       "channel": ["id": 9921, "title": "Ext Pages"], "channel": ["id": 2, "name": "extensions", "kind": "channel"]]),
            decode(NeedsYouItem.self, ["kind": "question", "message": message(12950, by: patchbay, "@james should the 4 repos go public now?", ago: 3600),
                                       "channel": ["id": 9921, "title": "Ext Pages"], "channel": ["id": 2, "name": "extensions", "kind": "channel"]]),
        ]
        model.needsYouCache = needs
        model.needsYou = 2
        model.inboxUnread = 5
        model.config = config(items)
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
            let model = try proofModel(nil)
            XCTAssertEqual(model.tabs.count, 6, "the default: six tabs, the Board sixth")
            let tiles = try freshTiles()
            tiles.connect(model)
            model.tab = .board
            model.paths[.board] = path
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.rootViewController = UIHostingController(rootView: MainTabs().environment(model).environment(tiles))
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(2))
            XCTAssertEqual(Self.navigationBars(in: window), 1, path.isEmpty ? "the Board's list" : "a channel in it")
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
        XCTAssertFalse(nav.showsList(.board, more: more), "the Board picked in it")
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
        XCTAssertFalse(nav.showsList(.board, more: more), "More left on the Board shows the Board")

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
        try await shoot("more-board", items: nil) { model in model.tab = .board }
        try await shoot("more-thread", items: nil) { model in
            model.tab = .board
            model.paths[.board] = [.channel(9921)]
        }
    }

    /// The default: Today, Needs you (open: its tab, or its tile on the iPad), Extensions and the Board.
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
