import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Board panes (MB-342; panes.md, "Boards"): a tracker's board read into core's cards, its columns
/// and order, and a move made here: shown early, settled by the node's answer, or sprung back.
@MainActor
final class PaneBoardTests: XCTestCase {
    final class Sent: PaneLink {
        var frames: [[String: Any]] = []
        func send(_ frame: [String: Any]) { frames.append(frame) }
        var events: [[String: Any]] { frames.compactMap { $0["event"] as? [String: Any] } }
    }

    /// A Linear team's board, as its extension sends it.
    nonisolated static func board(_ change: (inout [[String: Any]]) -> Void = { _ in }) -> [String: Any] {
        var items: [[String: Any]] = [
            ["id": "lin_1", "ref": "ALA-1", "level": "task", "kind": "bug", "title": "Login loops", "state": "Backlog",
             "category": "backlog", "rank": "a1"],
            ["id": "lin_2", "ref": "ALA-2", "level": "task", "kind": "task", "title": "Ship the importer", "state": "Todo",
             "category": "todo", "rank": "a2", "owner": "james"],
            ["id": "lin_3", "ref": "ALA-3", "level": "task", "kind": "feature", "title": "Dark mode", "state": "Todo",
             "category": "todo", "rank": "a1"],
            ["id": "lin_4", "ref": "ALA-4", "level": "task", "kind": "task", "title": "Retry uploads", "state": "In Progress",
             "category": "active", "rank": "a1"],
            ["id": "lin_9f2", "ref": "ALA-1893", "level": "task", "kind": "bug", "title": "Crash on resume", "state": "In QA",
             "category": "review", "owner": "james", "parent": "ALA-1767", "sprint": "Sprint 41", "target": "2026-10-10",
             "priority": "high", "rank": "a0V", "url": "https://linear.app/ala/issue/ALA-1893"],
            ["id": "lin_6", "ref": "ALA-6", "level": "task", "kind": "task", "title": "Old idea", "state": "Canceled",
             "category": "dropped", "rank": "a1"],
            ["id": "lin_7", "ref": "ALA-7", "level": "epic", "kind": "task", "title": "Importer", "state": "Todo",
             "category": "todo", "rank": "a0"],
            ["id": "lin_8", "ref": "ALA-8", "level": "task", "kind": "task", "title": "Docs", "state": "Done",
             "category": "done", "rank": "a1"],
        ]
        change(&items)
        return [
            "project": ["key": "ALA", "title": "Spark", "leading_tool": "linear"],
            "states": [
                ["name": "Backlog", "category": "backlog"], ["name": "Todo", "category": "todo"],
                ["name": "In Progress", "category": "active"], ["name": "In Review", "category": "review"],
                ["name": "In QA", "category": "review"], ["name": "Done", "category": "done"],
                ["name": "Canceled", "category": "dropped"],
            ],
            "items": items,
            "groups": ["sprints": [["name": "Sprint 41"]], "milestones": []],
        ]
    }

    /// A live board pane, its content the board.
    func live(_ link: Sent, board: [String: Any] = board()) -> (PaneSession, PaneBoardSource) {
        let pane = PaneSession(PaneOpened(id: "pane_14", extension: "linear", machine: "mac-m4"), link: link)
        pane.receive(["t": "pane_ctl", "id": "pane_14", "op": "opened", "format": "board", "title": "Spark"])
        pane.receive(["t": "pane", "id": "pane_14", "seq": 0, "op": "set", "board": board])
        return (pane, PaneBoardSource(pane))
    }

    private var seq: UInt64 = 1

    /// The node's answer: a patch by item id (panes.md, "Frames"). While PanePatch is still the
    /// stand-in that applies none (blocks2's lands over it), the node's next `set` carries the same.
    func answer(_ pane: PaneSession, _ ops: [[String: Any]], else board: [String: Any]) {
        pane.receive(["t": "pane", "id": "pane_14", "seq": seq, "op": "patch", "patch": ops])
        seq += 1
        if pane.stale {
            pane.receive(["t": "pane", "id": "pane_14", "seq": seq, "op": "set", "board": board])
            seq += 1
        }
    }

    func ids(_ source: PaneBoardSource, _ column: ProjectColumn) -> [String] { source.cards(in: column).map(\.id) }

    // MARK: decoding

    func testDecodesTheBoardIntoCards() throws {
        let board = try XCTUnwrap(PaneBoard(try XCTUnwrap(PaneJSON.value(Self.board()))))
        XCTAssertEqual(board.project, PaneBoard.Project(key: "ALA", title: "Spark", leadingTool: "linear"))
        XCTAssertEqual(board.states.map(\.name), ["Backlog", "Todo", "In Progress", "In Review", "In QA", "Done", "Canceled"])
        XCTAssertEqual(board.states[4], PaneBoard.State(name: "In QA", category: "review"))
        XCTAssertEqual(board.items.count, 8)
        let card = try XCTUnwrap(board.items.first { $0.id == "lin_9f2" })
        XCTAssertEqual(card.ref, "ALA-1893")
        XCTAssertEqual(card.level, "task")
        XCTAssertEqual(card.kind, "bug")
        XCTAssertEqual(card.title, "Crash on resume")
        XCTAssertEqual(card.state, "In QA")
        XCTAssertEqual(card.category, "review")
        XCTAssertEqual(card.ownerHandle, "james")
        XCTAssertEqual(card.parentKey, "ALA-1767")
        XCTAssertEqual(card.sprintName, "Sprint 41")
        XCTAssertEqual(card.target, "2026-10-10")
        XCTAssertEqual(card.priority, "high")
        XCTAssertEqual(card.rank, "a0V")
        XCTAssertEqual(card.linkStrings, ["https://linear.app/ala/issue/ALA-1893"])
        XCTAssertEqual(card.projectKey, "ALA")
        XCTAssertNotNil(board.groups)
    }

    func testDecodingForgivesWhatItCan() throws {
        let json = try XCTUnwrap(PaneJSON.value([
            "states": [["name": "Todo", "category": "todo"], ["name": "no category"]],
            "items": [
                ["id": "a", "title": "category from its state", "state": "Todo"],
                ["id": "a", "title": "the same id again", "state": "Todo"],
                ["id": "b", "title": "no state, no category"],
                ["title": "no id", "category": "todo"],
                ["id": "c", "title": "state from its category", "category": "active"],
            ],
        ] as [String: Any]))
        let board = try XCTUnwrap(PaneBoard(json))
        XCTAssertEqual(board.states, [PaneBoard.State(name: "Todo", category: "todo")])
        XCTAssertEqual(board.items.map(\.id), ["a", "c"])
        XCTAssertEqual(board.items[0].category, "todo")
        XCTAssertEqual(board.items[0].title, "category from its state")
        XCTAssertEqual(board.items[0].kind, "task")
        XCTAssertEqual(board.items[1].state, "In progress", "the column's name stands in")
        XCTAssertNil(PaneBoard(.array([])), "a board is an object")
    }

    /// A number past what an Int holds, where a board has ids (a sprint's), is left out rather than trapping
    /// the app (iobugs, thread 7376); a whole number still reads as one.
    func testANumberTooBigForAnIdIsLeftOut() throws {
        let json = try XCTUnwrap(PaneJSON.value([
            "groups": ["sprints": [["id": 1e19, "name": "too big"], ["id": 7, "name": "Seven"], ["id": "s8", "name": "Eight"]]],
            "items": [] as [Any],
        ] as [String: Any]))
        let board = try XCTUnwrap(PaneBoard(json))
        XCTAssertEqual(board.sprints.map(\.id), ["7", "s8"])
        XCTAssertNil(JSONValue.number(-1e19).int)
        XCTAssertEqual(JSONValue.number(3.7).int, 3)
    }

    // MARK: columns and order

    func testColumnsByCategoryAndCardsByRank() {
        let (_, source) = live(Sent())
        XCTAssertEqual(source.columns, [.backlog, .todo, .active, .review, .done], "no Triage while it's empty")
        XCTAssertEqual(ids(source, .todo), ["lin_3", "lin_2"], "by rank; the epic isn't a card")
        XCTAssertEqual(ids(source, .review), ["lin_9f2"])
        XCTAssertEqual(ProjectColumn.allCases.flatMap { ids(source, $0) }.contains("lin_6"), false, "dropped doesn't show")
        XCTAssertEqual(source.atWork, .active)
    }

    func testACardShowsItsOwnStateWhenItIsntTheColumns() throws {
        let (_, source) = live(Sent())
        let qa = try XCTUnwrap(source.cards(in: .review).first)
        XCTAssertEqual(source.state(of: qa), "In QA")
        XCTAssertNil(source.state(of: try XCTUnwrap(source.cards(in: .active).first)), "In Progress is In progress")
        XCTAssertNil(source.state(of: try XCTUnwrap(source.cards(in: .todo).first)))
        XCTAssertEqual(source.targets(for: qa).map(\.title), ["Backlog", "Todo", "In Progress", "In Review", "Done", "Canceled"],
                       "Move to lists the board's states by name")
        XCTAssertEqual(source.link(for: qa)?.title, "Open in Linear")
        XCTAssertEqual(source.link(for: qa)?.url.absoluteString, "https://linear.app/ala/issue/ALA-1893")
    }

    func testTriageAndUnmappedColumns() {
        let (_, source) = live(Sent(), board: [
            "states": [["name": "Todo", "category": "todo"], ["name": "Done", "category": "done"]],
            "items": [["id": "t", "title": "new", "state": "Triage", "category": "triage", "level": "task"],
                      ["id": "r", "title": "in review", "state": "Review", "category": "review", "level": "task"]],
        ])
        XCTAssertEqual(source.columns, [.triage, .todo, .review, .done], "a column a state maps onto, or with cards")
    }

    // MARK: a move

    func testADropOnAColumnMovesAtOnceToItsFirstState() throws {
        let link = Sent()
        let (_, source) = live(link)
        XCTAssertTrue(source.drop("lin_4", on: .review, before: nil))
        XCTAssertEqual(link.events.count, 1)
        XCTAssertEqual(link.events[0]["kind"] as? String, "move")
        XCTAssertEqual(link.events[0]["item"] as? String, "lin_4")
        XCTAssertEqual(link.events[0]["to"] as? String, "In Review", "the category's first state")
        XCTAssertEqual(ids(source, .active), [])
        XCTAssertEqual(Set(ids(source, .review)), ["lin_4", "lin_9f2"], "shown there before the node answers")
        XCTAssertEqual(source.cards(in: .review).first { $0.id == "lin_4" }?.state, "In Review")
        XCTAssertFalse(source.drop("lin_4", on: .review, before: nil), "dropped where it already is: nothing to send")
        XCTAssertEqual(link.events.count, 1)
    }

    func testAMoveSettlesWhereTheNodesPatchPutsIt() {
        let link = Sent()
        let (pane, source) = live(link)
        XCTAssertTrue(source.drop("lin_4", on: .review, before: nil))
        // the tool put it in In QA, after the card already there
        let after = Self.board { items in
            items[3]["state"] = "In QA"; items[3]["category"] = "review"; items[3]["rank"] = "a1"
        }
        answer(pane, [["op": "replace", "path": "/i/lin_4/state", "value": "In QA"],
                      ["op": "replace", "path": "/i/lin_4/category", "value": "review"],
                      ["op": "replace", "path": "/i/lin_4/rank", "value": "a1"]], else: after)
        XCTAssertTrue(source.shownEarly.isEmpty, "the node's answer settles it")
        XCTAssertEqual(ids(source, .review), ["lin_9f2", "lin_4"])
        XCTAssertEqual(source.cards(in: .review).last?.state, "In QA")
    }

    func testAnotherCardsPatchLeavesTheMoveShowing() {
        let link = Sent()
        let (pane, source) = live(link)
        XCTAssertTrue(source.drop("lin_4", on: .review, before: nil))
        let other = Self.board { items in items[0]["title"] = "Login loops forever" }
        answer(pane, [["op": "replace", "path": "/i/lin_1/title", "value": "Login loops forever"]], else: other)
        XCTAssertEqual(source.cards(in: .backlog).first?.title, "Login loops forever")
        XCTAssertEqual(Set(ids(source, .review)), ["lin_4", "lin_9f2"], "still waiting on its own answer")
        XCTAssertNotNil(source.shownEarly["lin_4"])
    }

    func testARefusedMoveSpringsBack() {
        let link = Sent()
        let (pane, source) = live(link)
        XCTAssertTrue(source.drop("lin_4", on: .done, before: nil))
        XCTAssertEqual(Set(ids(source, .done)), ["lin_4", "lin_8"])
        pane.receive(["t": "pane", "id": "pane_14", "seq": 1, "op": "refused", "input": 0, "reason": "Linear decides when parents close"])
        XCTAssertEqual(pane.refusal, "Linear decides when parents close")
        XCTAssertEqual(ids(source, .done), ["lin_8"])
        XCTAssertEqual(ids(source, .active), ["lin_4"], "back where it was")
        // the next move shows early again, the refusal behind it
        XCTAssertTrue(source.drop("lin_4", on: .review, before: nil))
        XCTAssertNil(pane.refusal)
        XCTAssertEqual(Set(ids(source, .review)), ["lin_4", "lin_9f2"])
    }

    func testARefusalSeenOnlyAtTheNextMoveStillTakesTheFirstBack() {
        let link = Sent()
        let (pane, source) = live(link)
        XCTAssertTrue(source.drop("lin_4", on: .done, before: nil))
        pane.receive(["t": "pane", "id": "pane_14", "seq": 1, "op": "refused", "input": 0, "reason": "no"])
        XCTAssertTrue(source.drop("lin_1", on: .todo, before: nil), "made before the board drew again")
        XCTAssertEqual(ids(source, .done), ["lin_8"], "the refused one went back")
        XCTAssertTrue(ids(source, .todo).contains("lin_1"))
    }

    func testADropOnACardRanksItBeforeThatOne() throws {
        let link = Sent()
        let (pane, source) = live(link)
        XCTAssertTrue(source.drop("lin_2", on: .todo, before: "lin_3"))
        XCTAssertEqual(link.events.count, 1, "same column: only its place")
        XCTAssertEqual(link.events[0]["kind"] as? String, "rank")
        XCTAssertEqual(link.events[0]["before"] as? String, "lin_3")
        XCTAssertEqual(ids(source, .todo), ["lin_2", "lin_3"], "at once")
        answer(pane, [["op": "replace", "path": "/i/lin_2/rank", "value": "a0"]],
               else: Self.board { items in items[1]["rank"] = "a0" })
        XCTAssertTrue(source.shownEarly.isEmpty)
        XCTAssertEqual(ids(source, .todo), ["lin_2", "lin_3"])
    }

    func testADropOnACardInAnotherColumnMovesAndRanks() {
        let link = Sent()
        let (_, source) = live(link)
        XCTAssertTrue(source.drop("lin_1", on: .todo, before: "lin_2"))
        XCTAssertEqual(link.events.map { $0["kind"] as? String }, ["move", "rank"])
        XCTAssertEqual(link.events[0]["to"] as? String, "Todo")
        XCTAssertEqual(ids(source, .todo), ["lin_3", "lin_1", "lin_2"])
        XCTAssertFalse(source.drop("lin_1", on: .todo, before: "lin_1"), "not on itself")
    }

    func testMoveToAStateByName() {
        let link = Sent()
        let (_, source) = live(link)
        source.move("lin_9f2", to: BoardTarget(title: "In Review", to: "In Review"))
        XCTAssertEqual(link.events.last?["to"] as? String, "In Review")
        XCTAssertEqual(source.cards(in: .review).first?.state, "In Review")
        XCTAssertNil(source.state(of: source.cards(in: .review)[0]), "the column's own name now")
        source.move("lin_9f2", to: BoardTarget(title: "Nope", to: "Nope"))
        XCTAssertEqual(link.events.count, 1, "not one of the board's states")
    }

    func testTapOpensOnTheNode() {
        let link = Sent()
        let (_, source) = live(link)
        source.open("lin_9f2")
        XCTAssertEqual(link.events.last?["kind"] as? String, "open")
        XCTAssertEqual(link.events.last?["item"] as? String, "lin_9f2")
    }

    func testAMoveTheNodeNeverAnswersGoesBack() async throws {
        let (_, source) = live(Sent())
        source.patience = .milliseconds(50)
        XCTAssertTrue(source.drop("lin_4", on: .review, before: nil))
        XCTAssertTrue(ids(source, .review).contains("lin_4"))
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(ids(source, .active), ["lin_4"])
    }

    // MARK: the node away

    func testAwayTakesNoMovesAndDropsWhatWasEarly() {
        let link = Sent()
        let (pane, source) = live(link)
        XCTAssertTrue(source.drop("lin_4", on: .review, before: nil))
        pane.receive(["t": "pane_ctl", "id": "pane_14", "op": "closed", "reason": "node_gone", "as_of": "2025-10-09T08:53:20Z"])
        XCTAssertFalse(source.takesInput)
        XCTAssertEqual(ids(source, .active), ["lin_4"], "what the node never took goes back")
        XCTAssertEqual(ids(source, .review), ["lin_9f2"], "the board stays, greyed")
        XCTAssertFalse(source.drop("lin_1", on: .todo, before: nil))
        source.open("lin_1")
        XCTAssertEqual(link.events.count, 1, "nothing goes out while it's away")
    }

    func testOpenedAwayDrawsTheSnapshotAtOnce() throws {
        let board = try XCTUnwrap(PaneJSON.value(Self.board()))
        let pane = PaneSession(PaneOpened(extension: "linear", machine: "mac-m4", state: "away",
                                          snapshot: .init(format: .board, asOf: "2025-10-09T08:53:20Z", board: board)), link: Sent())
        let source = PaneBoardSource(pane)
        XCTAssertEqual(ids(source, .review), ["lin_9f2"])
        XCTAssertFalse(source.takesInput)
    }

    func testAwayLabel() {
        var at = DateComponents(calendar: .current, year: 2026, month: 10, day: 8, hour: 13, minute: 5).date!
        let now = at.addingTimeInterval(3600)
        XCTAssertEqual(PaneBoardView.away(asOf: at, machine: "mac-m4", now: now), "as of \(Fmt.time(at)) · mac-m4 is asleep")
        XCTAssertEqual(PaneBoardView.away(asOf: nil, machine: nil, now: now), "Its machine is asleep")
        at = at.addingTimeInterval(-86_400)
        XCTAssertTrue(PaneBoardView.away(asOf: at, machine: "mac-m4", now: now).contains("Oct"), "another day names it")
    }

    #if os(macOS)
    // MARK: drawn

    /// The pane's board in a window, live and then away (the PNG paths are printed): the same kanban
    /// as core's, the tool's own state on a card, then greyed with since when.
    /// Drawn for real: an off-screen borderless window (a titled one draws nothing off screen), the
    /// board's columns and cards, then greyed when its node goes. The renders go to the log (logPNG).
    func testRendersInAWindow() throws {
        let link = Sent()
        let (pane, _) = live(link)
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 1400, height: 640), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        let host = NSHostingView(rootView: PaneBoardView(pane: pane).environment(AppModel())
            .background(Color(nsColor: .windowBackgroundColor)).frame(width: 1400, height: 640))
        window.contentView = host
        window.orderFront(nil)
        defer { window.orderOut(nil) }
        func shot(_ name: String) throws -> NSBitmapImageRep {
            for _ in 0..<10 { RunLoop.main.run(until: Date().addingTimeInterval(0.05)); host.layoutSubtreeIfNeeded() }
            let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
            host.cacheDisplay(in: host.bounds, to: rep)
            if let jpg = rep.representation(using: .jpeg, properties: [.compressionFactor: 0.85]) { logPNG("pane-board-\(name)", jpg) }
            return rep
        }
        /// how much of the top half isn't the background: the columns and cards start at the top
        func inked(_ rep: NSBitmapImageRep) -> Int {
            let bg = rep.colorAt(x: rep.pixelsWide - 2, y: rep.pixelsHigh - 2)
            return stride(from: 0, to: rep.pixelsHigh / 2, by: 8).reduce(0) { n, y in
                n + stride(from: 0, to: rep.pixelsWide, by: 8).filter { rep.colorAt(x: $0, y: y) != bg }.count
            }
        }
        let live = try shot("live")
        XCTAssertGreaterThan(inked(live), 200, "the columns and cards are drawn, from the top")
        pane.receive(["t": "pane_ctl", "id": "pane_14", "op": "closed", "reason": "node_gone",
                      "as_of": Date().ISO8601Format()])
        let away = try shot("away")
        XCTAssertNotEqual(live.tiffRepresentation, away.tiffRepresentation, "greyed when its node goes")
    }
    #endif
}
