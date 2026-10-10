import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// A board pane's card in full (James, 5179 [6062]; patchbay's inputs [6065]): the tool's people, labels and
/// sprints read from the board; an edit, a comment and a new card sent as inputs, shown at once, settled by
/// the node's answer or taken back by its refusal.
@MainActor
final class PaneCardTests: XCTestCase {
    typealias Sent = PaneBoardTests.Sent

    nonisolated static func board(_ change: (inout [[String: Any]]) -> Void = { _ in }) -> [String: Any] {
        var b = PaneBoardTests.board(change)
        b["groups"] = [
            "people": [["handle": "james", "name": "James Briggs", "avatar": "https://linear.app/a/james.png"],
                       ["handle": "ana", "name": "Ana Ruiz", "avatar": "http://not-https.example/a.png"]],
            "labels": [["name": "Bug", "color": "#e5484d"], ["name": "Voice", "color": "#3e63dd"]],
            "sprints": [["id": "s41", "name": "Sprint 41", "start": "2026-10-06", "end": "2026-10-20"]],
            "milestones": [],
        ]
        var items = b["items"] as! [[String: Any]]
        if let i = items.firstIndex(where: { $0["id"] as? String == "lin_2" }) {
            items[i]["labels"] = ["Bug"]
            items[i]["estimate"] = 3
            items[i]["created_at"] = "2026-10-01T09:00:00Z"
        }
        b["items"] = items
        return b
    }

    private var seq: UInt64 = 1

    private func patch(_ pane: PaneSession, _ ops: [[String: Any]]) {
        pane.receive(["t": "pane", "id": "pane_14", "seq": seq, "op": "patch", "patch": ops])
        seq += 1
    }

    func testTheToolsPeopleLabelsAndSprints() throws {
        let board = try XCTUnwrap(PaneBoard(try XCTUnwrap(PaneJSON.value(Self.board()))))
        XCTAssertEqual(board.people.map(\.handle), ["james", "ana"])
        XCTAssertEqual(board.person("james")?.name, "James Briggs")
        XCTAssertEqual(board.person("james")?.avatar?.absoluteString, "https://linear.app/a/james.png")
        XCTAssertNil(board.person("ana")?.avatar, "only https pictures")
        XCTAssertEqual(board.person("james")?.initials, "JB")
        XCTAssertEqual(board.labels.map(\.name), ["Bug", "Voice"])
        XCTAssertEqual(board.sprints, [PaneBoard.Sprint(id: "s41", name: "Sprint 41")])
        XCTAssertEqual(board.details["lin_2"]?.labels, ["Bug"])
        XCTAssertEqual(board.details["lin_2"]?.estimate, 3)
        XCTAssertEqual(board.details["lin_2"]?.createdAt, "2026-10-01T09:00:00Z")
        XCTAssertNil(board.details["lin_2"]?.body, "nothing until it's opened")
        XCTAssertEqual(board.raw["lin_2"]?["title"], .string("Ship the importer"))
    }

    func testOpeningShowsTheCardAndItsDetailFillsIn() throws {
        let link = Sent()
        let (pane, source) = PaneBoardTests().live(link, board: Self.board())
        source.open("lin_2")
        XCTAssertEqual(source.opened, "lin_2")
        XCTAssertEqual(link.events.last?["kind"] as? String, "open")
        patch(pane, [["op": "add", "path": "/i/lin_2/body", "value": "Imports **everything**."],
                     ["op": "add", "path": "/i/lin_2/comments", "value": [["author": "ana", "body": "On it", "at": "2026-10-09T10:00:00Z"]]],
                     ["op": "add", "path": "/i/lin_2/children", "value": ["ALA-3"]]])
        let detail = try XCTUnwrap(source.board?.details["lin_2"])
        XCTAssertEqual(detail.body, "Imports **everything**.")
        XCTAssertEqual(detail.comments?.map(\.body), ["On it"])
        XCTAssertEqual(detail.children, ["ALA-3"])
    }

    func testAnEditShowsAtOnceAndSettlesWhereTheToolPutsIt() throws {
        let link = Sent()
        let (pane, source) = PaneBoardTests().live(link, board: Self.board())
        source.edit("lin_2", "owner", .string("ana"))
        XCTAssertEqual(source.field("lin_2", "owner"), .string("ana"), "shown at once")
        let event = try XCTUnwrap(link.events.last)
        XCTAssertEqual(event["kind"] as? String, "edit")
        XCTAssertEqual(event["item"] as? String, "lin_2")
        XCTAssertEqual((event["fields"] as? [String: Any])?["owner"] as? String, "ana")
        // the same again sends nothing
        source.edit("lin_2", "owner", .string("ana"))
        XCTAssertEqual(link.events.count, 1)
        patch(pane, [["op": "replace", "path": "/i/lin_2/owner", "value": "ana"]])
        XCTAssertEqual(source.field("lin_2", "owner"), .string("ana"))
        // the tool puts it elsewhere later: the card follows the tool, not what was sent
        patch(pane, [["op": "replace", "path": "/i/lin_2/owner", "value": "james"]])
        XCTAssertEqual(source.field("lin_2", "owner"), .string("james"))
    }

    func testARefusalTakesTheEditBack() throws {
        let link = Sent()
        let (pane, source) = PaneBoardTests().live(link, board: Self.board())
        source.edit("lin_2", "priority", .string("urgent"))
        XCTAssertEqual(source.field("lin_2", "priority"), .string("urgent"))
        pane.receive(["t": "pane", "id": "pane_14", "seq": 1, "op": "refused", "input": 0, "reason": "Linear says no"])
        XCTAssertNil(source.field("lin_2", "priority"), "back to the node's: none")
    }

    func testACommentShowsUntilTheToolHasIt() throws {
        let link = Sent()
        let (pane, source) = PaneBoardTests().live(link, board: Self.board())
        source.comment("lin_2", "  Shipping today  ")
        XCTAssertEqual(link.events.last?["kind"] as? String, "comment")
        XCTAssertEqual(link.events.last?["body"] as? String, "Shipping today")
        XCTAssertEqual(source.saying(on: "lin_2"), ["Shipping today"])
        patch(pane, [["op": "add", "path": "/i/lin_2/comments", "value": [["author": "james", "body": "Shipping today"]]]])
        XCTAssertEqual(source.saying(on: "lin_2"), [])
        XCTAssertEqual(source.board?.details["lin_2"]?.comments?.count, 1)
    }

    func testANewCardWaitsInItsColumnUntilItsOnTheBoard() throws {
        let link = Sent()
        let (pane, source) = PaneBoardTests().live(link, board: Self.board())
        source.create("Voice telemetry", in: .todo)
        let event = try XCTUnwrap(link.events.last)
        XCTAssertEqual(event["kind"] as? String, "create")
        XCTAssertEqual(event["fields"] as? [String: String], ["title": "Voice telemetry", "state": "Todo"])
        let first = try XCTUnwrap(source.cards(in: .todo).first)
        XCTAssertTrue(first.id.hasPrefix("adding:"))
        XCTAssertEqual(first.title, "Voice telemetry")
        XCTAssertEqual(source.state(of: first), "Adding…")
        // it's on the board: the placeholder goes
        let after = Self.board { items in
            items.append(["id": "lin_10", "ref": "ALA-10", "level": "task", "kind": "task", "title": "Voice telemetry",
                          "state": "Todo", "category": "todo", "rank": "a0"])
        }
        pane.receive(["t": "pane", "id": "pane_14", "seq": 1, "op": "set", "board": after])
        XCTAssertFalse(source.cards(in: .todo).contains { $0.id.hasPrefix("adding:") })
        XCTAssertTrue(source.cards(in: .todo).contains { $0.id == "lin_10" })
    }

    func testTheNewInputsOnTheWire() {
        XCTAssertEqual(PaneInput.create(fields: ["title": .string("x")]).event,
                       .object(["kind": .string("create"), "fields": .object(["title": .string("x")])]))
        XCTAssertEqual(PaneInput.comment(item: "lin_1", body: "hi").event,
                       .object(["kind": .string("comment"), "item": .string("lin_1"), "body": .string("hi")]))
        XCTAssertNil(PaneInput.comment(item: "lin_1", body: "hi").block)
    }

    /// An estimate shows whole without its ".0", and one too big for an Int as it is (iobugs, thread 7376).
    func testAnEstimateOfAnySize() {
        XCTAssertEqual(PaneCardView.estimate(3), "3")
        XCTAssertEqual(PaneCardView.estimate(2.5), "2.5")
        XCTAssertEqual(PaneCardView.estimate(1e19), String(1e19))
    }
}
