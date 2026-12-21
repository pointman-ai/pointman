import XCTest
@testable import MessageBoard

/// The closed screen's panes kept drawn behind the one in front (PaneKeeping), so a pill tapped shows its pane
/// without building it again.
final class PaneKeepingTests: XCTestCase {
    private let channel = Panel(content: PanelContent(kind: .channel, channel: 2))
    private let inbox = Panel(content: PanelContent(kind: .inbox))
    private let terminal = Panel(content: PanelContent(kind: .terminal))
    private let page = Panel(content: PanelContent(kind: .page))
    private let empty = Panel(content: nil)
    private var order: [Panel] { [channel, inbox, terminal, page, empty] }

    func testOnlyThePaneInFrontBeforeAnyOtherHasBeen() {
        XCTAssertEqual(PaneKeeping.drawn(order, shown: [inbox.id], visited: [inbox.id]), [inbox.id])
    }

    func testAChannelOrAListThatHasBeenInFrontStaysDrawn() {
        let visited = [channel.id, inbox.id, terminal.id]
        XCTAssertEqual(PaneKeeping.drawn(order, shown: [terminal.id], visited: visited),
                       [channel.id, inbox.id, terminal.id], "in reading order, the front one among them")
    }

    func testWhatPlaysOrStreamsGoesWhenLeft() {
        let visited = [terminal.id, page.id, empty.id, channel.id]
        XCTAssertEqual(PaneKeeping.drawn(order, shown: [channel.id], visited: visited), [channel.id])
    }

    func testBothPanesOfAMoveAreDrawn() {
        XCTAssertEqual(PaneKeeping.drawn(order, shown: [page.id, terminal.id], visited: []), [terminal.id, page.id])
    }

    func testAClosedPaneIsntDrawn() {
        let gone = Panel(content: PanelContent(kind: .channel, channel: 9))
        XCTAssertEqual(PaneKeeping.drawn(order, shown: [channel.id], visited: [gone.id, channel.id]), [channel.id])
    }

    func testOnlyTheLastThreeVisitedStay() {
        let channels = (1...10).map { Panel(content: PanelContent(kind: .channel, channel: $0)) }
        let ids = channels.map(\.id)
        let drawn = PaneKeeping.drawn(channels, shown: [ids[9]], visited: ids)
        XCTAssertEqual(drawn, Array(ids.suffix(3)), "a strip of 10 holds the last 3, the front one among them")
        XCTAssertEqual(PaneKeeping.drawn(channels, shown: [ids[0]], visited: ids), [ids[0]] + Array(ids.suffix(3)),
                       "and the one in front, whenever it was last seen")
    }

    func testAVisitMovesThePanesToTheEnd() {
        let a = UUID(), b = UUID(), c = UUID()
        XCTAssertEqual(PaneKeeping.visit([a], after: [a, b, c]), [b, c, a])
        XCTAssertEqual(PaneKeeping.visit([c, a], after: [a, b]), [b, c, a], "both panes of a move")
        XCTAssertEqual(PaneKeeping.visit([a], after: (0..<30).map { _ in UUID() }).count, 20, "the list stays short")
    }
}
