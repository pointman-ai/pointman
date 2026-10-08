import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Panes (MB-342): an input goes to the node as panes.md's `event`.
final class PaneInputTests: XCTestCase {
    func testEventsAreTheSpecs() {
        XCTAssertEqual(PaneInput.tap(block: "approve").event,
                       .object(["kind": .string("tap"), "block": .string("approve"), "value": .null]))
        XCTAssertEqual(PaneInput.select(block: "tabs", value: "files").event,
                       .object(["kind": .string("select"), "block": .string("tabs"), "value": .string("files")]))
        XCTAssertEqual(PaneInput.scrollEnd(block: "commits").event,
                       .object(["kind": .string("scroll_end"), "block": .string("commits"), "value": .null]))
        XCTAssertEqual(PaneInput.submit(block: "add", values: ["name": .string("x")]).block, "add")
    }

    func testBoardGesturesNameTheItem() {
        XCTAssertEqual(PaneInput.move(item: "lin_9f2", to: "In QA").event,
                       .object(["kind": .string("move"), "item": .string("lin_9f2"), "to": .string("In QA")]))
        XCTAssertEqual(PaneInput.rank(item: "lin_9f2", before: "lin_a01").event,
                       .object(["kind": .string("rank"), "item": .string("lin_9f2"), "before": .string("lin_a01")]))
        XCTAssertEqual(PaneInput.open(item: "lin_9f2").event, .object(["kind": .string("open"), "item": .string("lin_9f2")]))
        XCTAssertNil(PaneInput.edit(item: "lin_9f2", fields: ["title": .string("x")]).block)
    }
}
