import XCTest
@testable import Message_Board

/// Tiles' tree (Panels/PanelTree.swift): splitting, closing, moving between and resizing panels.
final class PanelTreeTests: XCTestCase {
    private let a = Panel(content: .thread(1)), b = Panel(content: .thread(2)), c = Panel(content: PanelContent(kind: .inbox))

    /// a | (b over c)
    private var three: PanelNode {
        var t = PanelNode.leaf(a)
        t.split(a.id, .h, with: b)
        t.split(b.id, .v, with: c)
        return t
    }

    func testSplitPutsTheNewPanelAfterOrBefore() {
        XCTAssertEqual(three.leaves.map(\.id), [a.id, b.id, c.id])
        var t = PanelNode.leaf(a)
        t.split(a.id, .h, with: b, before: true)
        XCTAssertEqual(t.leaves.map(\.id), [b.id, a.id])
    }

    func testFramesShareTheRoomWithAGap() {
        let f = three.frames(in: CGRect(x: 0, y: 0, width: 1006, height: 606), gap: 6)
        XCTAssertEqual(f[a.id], CGRect(x: 0, y: 0, width: 500, height: 606))
        XCTAssertEqual(f[b.id], CGRect(x: 506, y: 0, width: 500, height: 300))
        XCTAssertEqual(f[c.id], CGRect(x: 506, y: 306, width: 500, height: 300))
    }

    func testNeighbours() {
        let t = three
        XCTAssertEqual(t.neighbour(of: a.id, .right), b.id)          // b and c share as much of a's side: the top one
        XCTAssertEqual(t.neighbour(of: b.id, .down), c.id)
        XCTAssertEqual(t.neighbour(of: c.id, .up), b.id)
        XCTAssertEqual(t.neighbour(of: c.id, .left), a.id)
        XCTAssertNil(t.neighbour(of: a.id, .left))
        XCTAssertNil(t.neighbour(of: b.id, .up))
    }

    func testClosingGivesTheRoomToTheNeighbourAndReopenPutsItBack() {
        var t = three
        let gone = t.close(b.id)
        XCTAssertEqual(t.leaves.map(\.id), [a.id, c.id])
        XCTAssertNotNil(gone)
        t.reopen(gone!, fallback: a.id)
        XCTAssertEqual(t.leaves.map(\.id), [a.id, b.id, c.id])
        XCTAssertEqual(t.neighbour(of: b.id, .down), c.id)
    }

    func testTheLastPanelStays() {
        var t = PanelNode.leaf(a)
        XCTAssertNil(t.close(a.id))
        XCTAssertEqual(t.count, 1)
    }

    func testSwapKeepsIdsAndRoom() {
        var t = three
        t.swap(a.id, c.id)
        XCTAssertEqual(t.leaves.map(\.id), [c.id, b.id, a.id])
        XCTAssertEqual(t.neighbour(of: a.id, .up), b.id)
    }

    func testResizeMovesTheNearestEdgeAlongTheArrow() {
        var t = three
        t.resize(b.id, .down)                                          // the b/c divider moves down
        guard case .split(_, let outer, _, let right) = t, case .split(_, let inner, _, _) = right else { return XCTFail() }
        XCTAssertEqual(outer, 0.5, accuracy: 0.001)
        XCTAssertEqual(inner, 0.55, accuracy: 0.001)
        t.resize(c.id, .left)                                          // the a | right divider moves left
        guard case .split(_, let outer2, _, _) = t else { return XCTFail() }
        XCTAssertEqual(outer2, 0.45, accuracy: 0.001)
        for _ in 0..<20 { t.resize(c.id, .left) }
        guard case .split(_, let floor, _, _) = t else { return XCTFail() }
        XCTAssertEqual(floor, PanelNode.minRatio, accuracy: 0.001)
    }

    func testEvenSharesAlongTheAxis() {
        var t = PanelNode.leaf(a)
        t.split(a.id, .h, with: b)
        t.split(b.id, .h, with: c)                                     // a | (b | c): a third each
        t.setRatio(at: [], 0.8)
        t.even()
        let f = t.frames(in: CGRect(x: 0, y: 0, width: 900, height: 100))
        XCTAssertEqual(f[a.id]!.width, 300, accuracy: 1)
        XCTAssertEqual(f[b.id]!.width, 300, accuracy: 1)
        XCTAssertEqual(f[c.id]!.width, 300, accuracy: 1)
    }

    func testShapeIsSplitsSizesAndKinds() {
        var t = three, u = three
        XCTAssertEqual(t.shape, u.shape)
        u.setRatio(at: [], 0.6)
        XCTAssertNotEqual(t.shape, u.shape)
        t.set(a.id, content: .thread(9))                               // another thread: the same layout
        XCTAssertEqual(t.shape, three.shape)
        t.set(a.id, content: PanelContent(kind: .inbox))               // another kind of panel: changed
        XCTAssertNotEqual(t.shape, three.shape)
    }

    func testItKeepsThroughJSON() throws {
        let t = three
        let back = try JSONDecoder().decode(PanelNode.self, from: JSONEncoder().encode(t))
        XCTAssertEqual(back, t)
    }

    func testDropZones() {
        let size = CGSize(width: 800, height: 600)
        XCTAssertEqual(PanelDropZone.at(CGPoint(x: 780, y: 300), in: size), .edge(.right))
        XCTAssertEqual(PanelDropZone.at(CGPoint(x: 10, y: 300), in: size), .edge(.left))
        XCTAssertEqual(PanelDropZone.at(CGPoint(x: 400, y: 590), in: size), .edge(.down))
        XCTAssertEqual(PanelDropZone.at(CGPoint(x: 400, y: 300), in: size), .middle)
    }

    func testAMovedPanelTakesTheHalfAndItsOldSlotCloses() {
        var t = three
        XCTAssertTrue(t.move(c.id, onto: a.id, .up))                 // c over a, b beside them
        XCTAssertEqual(t, .split(axis: .h, ratio: 0.5, first: .split(axis: .v, ratio: 0.5, first: .leaf(c), second: .leaf(a)),
                                 second: .leaf(b)))
        t = three
        XCTAssertTrue(t.move(a.id, onto: b.id, .right))              // b | a, over c
        XCTAssertEqual(t, .split(axis: .v, ratio: 0.5, first: .split(axis: .h, ratio: 0.5, first: .leaf(b), second: .leaf(a)),
                                 second: .leaf(c)))
        t = three
        XCTAssertTrue(t.move(b.id, onto: c.id, .down))               // c over b, the split around them kept
        XCTAssertEqual(t.leaves.map(\.id), [a.id, c.id, b.id])
        XCTAssertEqual(t.neighbour(of: c.id, .down), b.id)
    }

    func testAPanelDoesNotMoveOntoItselfOrNowhere() {
        var t = three
        XCTAssertFalse(t.move(a.id, onto: a.id, .left))
        XCTAssertFalse(t.move(a.id, onto: UUID(), .left))
        XCTAssertEqual(t, three)
        var one = PanelNode.leaf(a)
        XCTAssertFalse(one.move(a.id, onto: b.id, .left))
        XCTAssertEqual(one, .leaf(a))
    }

    func testHalvesByTheNearestSide() {
        let size = CGSize(width: 800, height: 600)
        XCTAssertEqual(PanelDropZone.half(at: CGPoint(x: 400, y: 20), in: size), .up)
        XCTAssertEqual(PanelDropZone.half(at: CGPoint(x: 400, y: 590), in: size), .down)
        XCTAssertEqual(PanelDropZone.half(at: CGPoint(x: 200, y: 300), in: size), .left)
        XCTAssertEqual(PanelDropZone.half(at: CGPoint(x: 700, y: 280), in: size), .right)
        XCTAssertEqual(PanelDropZone.half(at: CGPoint(x: 380, y: 140), in: size), .up)  // by share: 0.23 of the height
    }

    func testPreviousAndNextGoRound() {
        let t = three
        XCTAssertEqual(t.panel(after: a.id, forward: true), b.id)
        XCTAssertEqual(t.panel(after: c.id, forward: true), a.id)
        XCTAssertEqual(t.panel(after: a.id, forward: false), c.id)
        XCTAssertNil(PanelNode.leaf(a).panel(after: a.id, forward: true))
    }
}
