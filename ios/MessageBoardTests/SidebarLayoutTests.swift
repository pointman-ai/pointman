import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Your sidebar's folds and groups (James, thread 649 [11146]): read from `app.sidebar.folded` and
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
        XCTAssertEqual(l.groups, [Layout.Group(name: "Spark", channels: [12, 40], folded: true),
                                  Layout.Group(name: "Ops", channels: [3, 7]),
                                  Layout.Group(name: "Odd", channels: [8])])
        XCTAssertEqual(Layout(nil), Layout(), "nothing set: nothing folded, no groups")
        XCTAssertEqual(Layout(AppConfig(values: [Layout.groupsKey: .string("Spark")])).groups, [], "not a list")
    }

    /// Unknown ids are dropped, each group's in its order, then the rest in the board's, new channels among them.
    func testLaidOverTheChannelsThereAre() {
        let l = layout(groups: [group("Spark", [40, 99, 12]), group("Empty", [98])])
        let a = l.arrange([3, 12, 40, 41], id: { $0 })
        XCTAssertEqual(a.groups.map(\.group.name), ["Spark", "Empty"])
        XCTAssertEqual(a.groups.map(\.channels), [[40, 12], []], "99 and 98 aren't there now")
        XCTAssertEqual(a.rest, [3, 41], "in no group: as the board lists them, 41 new")
        XCTAssertEqual(l.ordered([3, 12, 40, 41], id: { $0 }), [40, 12, 3, 41], "⌘1–9 go groups first")
    }

    func testSentAsItReadsAndNullWhenTheresNothing() throws {
        var l = Layout(folded: [.board], groups: [Layout.Group(name: "Spark", channels: [12, 40], folded: true)])
        XCTAssertEqual(Layout(AppConfig(values: l.values)), l)
        XCTAssertEqual(l.values[Layout.foldedKey], .array([.string("board")]))
        XCTAssertEqual(l.values[Layout.groupsKey], .array([group("Spark", [12, 40], folded: true)]))
        let data = try JSONEncoder().encode(l.values[Layout.groupsKey])
        XCTAssertEqual(String(decoding: data, as: UTF8.self).contains("12.0"), false, "ids go as whole numbers")
        l = Layout()
        XCTAssertEqual(l.values, [Layout.foldedKey: .null, Layout.groupsKey: .null], "back to the defaults")
    }

    /// The items in your order, each once, the ones it doesn't know left out; none: Today alone; unset: Today,
    /// Needs you, Extensions and Board (James, thread 9921 [12920], [12928]).
    func testItemsInYourOrder() {
        func items(_ list: JSONValue?) -> [Layout.Item] {
            Layout(AppConfig(values: list.map { [Layout.itemsKey: $0] } ?? [:])).items
        }
        XCTAssertEqual(items(nil), [.today, .needsYou, .extensions, .board])
        XCTAssertEqual(Layout.defaultItems, [.today, .needsYou, .extensions, .board])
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
                       ["today", "needs_you", "inbox", "extensions", "board", "projects", "usage", "machines"],
                       "settings/app.toml's values, in its order")
    }

    func testFolds() {
        var l = Layout()
        l.toggle(.projects)
        XCTAssertTrue(l.isFolded(.projects))
        l.toggle(.projects)
        XCTAssertFalse(l.isFolded(.projects))
        l.groups = [Layout.Group(name: "Spark", channels: [])]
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
        XCTAssertEqual(l.groups.map(\.channels), [[12], [40, 3]], "out of Spark, before 3")
        try l.move(12, to: "ops")
        XCTAssertEqual(l.groups.map(\.channels), [[], [40, 3, 12]], "at the end")
        try l.move(3, to: nil)
        XCTAssertEqual(l.groups.map(\.channels), [[], [40, 12]], "the plain list")
        try l.move(40, to: "Ops", before: 12)
        XCTAssertEqual(l.groups[1].channels, [40, 12], "in its own group, before the one after it: where it was")
        l.groups[0].channels = Array(100..<164)
        XCTAssertThrowsError(try l.move(40, to: "Spark"), "a group holds 64")
        XCTAssertEqual(l.groups[1].channels, [40, 12], "and nothing moved")
    }

    /// Up and down go past a group's edges into the next, ones that aren't there now skipped.
    func testSteppedUpAndDown() throws {
        var l = layout(groups: [group("Spark", [12, 99, 40]), group("Ops", [98, 3])])
        let here: Set<Int> = [3, 12, 40, 41]
        XCTAssertTrue(try l.step(40, by: -1, present: here))
        XCTAssertEqual(l.groups[0].channels, [40, 99, 12], "past 99, which isn't there")
        XCTAssertFalse(try l.step(40, by: -1, present: here), "the top of the first group")
        XCTAssertTrue(try l.step(12, by: 1, present: here))
        XCTAssertEqual(l.groups.map(\.channels), [[40, 99], [98, 12, 3]], "into Ops, at the top of what shows")
        XCTAssertTrue(try l.step(12, by: -1, present: here))
        XCTAssertEqual(l.groups.map(\.channels), [[40, 99, 12], [98, 3]], "back to the end of Spark")
        XCTAssertTrue(try l.step(3, by: 1, present: here))
        XCTAssertEqual(l.groups[1].channels, [98], "down from the last group's last: the plain list")
        XCTAssertFalse(try l.step(3, by: 1, present: here), "the plain list keeps the board's order")
        XCTAssertTrue(try l.step(41, by: -1, present: here))
        XCTAssertEqual(l.groups[1].channels, [98, 41], "up from the plain list: the end of the last group")
        var none = Layout()
        XCTAssertFalse(try none.step(41, by: -1, present: here), "no groups")

        XCTAssertTrue(l.stepGroup("Ops", by: -1))
        XCTAssertEqual(l.groups.map(\.name), ["Ops", "Spark"])
        XCTAssertFalse(l.stepGroup("Ops", by: -1))
    }
}
