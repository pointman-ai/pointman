import XCTest
@testable import MessageBoard

/// The iPhone's panes as pages (James, channel 7235 [7239], [7392]): the order, where each edge goes, when a
/// let-go swipe goes on or springs back, the stretch past the last pane, how the content pages, and the lit
/// pill gliding with it.
final class CardDeckTests: XCTestCase {
    private let a = UUID(), b = UUID(), c = UUID()
    private var cards: [CardDeck.Card] { CardDeck.cards([a, b, c]) }

    func testTheBoardIsCardZeroThenThePanesInOrder() {
        XCTAssertEqual(cards, [.board, .pane(a), .pane(b), .pane(c)])
        XCTAssertEqual(CardDeck.cards([]), [.board])
    }

    func testTheFocusedPaneIsInFrontOnlyWhileTheStackIsUp() {
        XCTAssertEqual(CardDeck.front(stackShown: true, focused: b), .pane(b))
        XCTAssertEqual(CardDeck.front(stackShown: false, focused: b), .board)
    }

    func testTheRightEdgeBringsTheNextCardAndStretchesAtTheLast() {
        XCTAssertEqual(CardDeck.swipe(.right, from: .board, in: cards, pushed: false), .to(.pane(a)))
        XCTAssertEqual(CardDeck.swipe(.right, from: .pane(a), in: cards, pushed: false), .to(.pane(b)))
        XCTAssertEqual(CardDeck.swipe(.right, from: .pane(b), in: cards, pushed: true), .to(.pane(c)), "a pushed screen keeps only the left edge")
        XCTAssertEqual(CardDeck.swipe(.right, from: .pane(c), in: cards, pushed: false), .stretch)
    }

    func testTheLeftEdgeGoesBackAndFromTheFirstPaneToTheBoard() {
        XCTAssertEqual(CardDeck.swipe(.left, from: .pane(c), in: cards, pushed: false), .to(.pane(b)))
        XCTAssertEqual(CardDeck.swipe(.left, from: .pane(a), in: cards, pushed: false), .to(.board))
    }

    func testTheLeftEdgeStaysTheBackSwipeOnTheBoardAndWhileAScreenIsPushed() {
        XCTAssertNil(CardDeck.swipe(.left, from: .board, in: cards, pushed: false), "the tabs' own back swipe")
        XCTAssertNil(CardDeck.swipe(.left, from: .pane(b), in: cards, pushed: true), "iOS's back swipe wins")
        XCTAssertNil(CardDeck.swipe(.left, from: .pane(a), in: cards, pushed: true))
    }

    func testNoPanesOrACardNotInTheDeckIsNoSwipe() {
        XCTAssertNil(CardDeck.swipe(.right, from: .board, in: [.board], pushed: false))
        XCTAssertNil(CardDeck.swipe(.right, from: .pane(UUID()), in: cards, pushed: false), "a pane closed under the finger")
    }

    func testALetGoSwipeGoesOnPastThirtyPercentOrOnAFlick() {
        XCTAssertFalse(CardDeck.commits(progress: 0.2, velocity: 0))
        XCTAssertFalse(CardDeck.commits(progress: 0.3, velocity: 0))
        XCTAssertTrue(CardDeck.commits(progress: 0.31, velocity: 0))
        XCTAssertTrue(CardDeck.commits(progress: 0.05, velocity: 900), "a quick flick that way")
        XCTAssertFalse(CardDeck.commits(progress: 0.7, velocity: -900), "a flick back springs back")
        XCTAssertTrue(CardDeck.commits(progress: 0.7, velocity: -200), "a slow drift back doesn't")
    }

    func testPastTheLastPaneItStretchesLessAndLessAndNeverToTheLimit() {
        XCTAssertEqual(CardDeck.stretch(0, limit: 80), 0)
        XCTAssertEqual(CardDeck.stretch(-30, limit: 80), 0)
        let near = CardDeck.stretch(20, limit: 80), mid = CardDeck.stretch(100, limit: 80), far = CardDeck.stretch(1000, limit: 80)
        XCTAssertLessThan(near, 20)
        XCTAssertLessThan(near, mid)
        XCTAssertLessThan(mid, far)
        XCTAssertLessThan(far, 80)
        XCTAssertLessThan(mid - near, 80, "each point further moves it less")
    }

    func testForwardTheContentPagesLeftSideBySide() throws {
        var move = try XCTUnwrap(CardDeck.Move(from: .board, to: .pane(a), in: cards))
        XCTAssertTrue(move.forward)
        XCTAssertEqual(move.offset(.board), 0)
        XCTAssertEqual(move.offset(.pane(a)), 1, "the next one waits off to the right")
        move.p = 0.25
        XCTAssertEqual(move.offset(.board), -0.25)
        XCTAssertEqual(move.offset(.pane(a)), 0.75, "edge to edge with the one leaving")
        move.p = 1
        XCTAssertEqual(move.offset(.board), -1)
        XCTAssertEqual(move.offset(.pane(a)), 0)
        XCTAssertNil(move.offset(.pane(b)), "a card that isn't moving isn't on screen")
    }

    func testBackTheContentPagesRight() throws {
        var move = try XCTUnwrap(CardDeck.Move(from: .pane(b), to: .pane(a), in: cards))
        XCTAssertFalse(move.forward)
        XCTAssertEqual(move.offset(.pane(a)), -1, "the one before waits off to the left")
        move.p = 0.4
        XCTAssertEqual(try XCTUnwrap(move.offset(.pane(b))), 0.4, accuracy: 0.0001)
        XCTAssertEqual(try XCTUnwrap(move.offset(.pane(a))), -0.6, accuracy: 0.0001)
    }

    func testAPillTappedFarAwayStillPagesStraightThere() throws {
        let move = try XCTUnwrap(CardDeck.Move(from: .pane(a), to: .pane(c), in: cards))
        XCTAssertEqual(move.offset(.pane(c)), 1, "from the right, next to the one leaving")
        XCTAssertNil(move.offset(.pane(b)), "nothing in between shows")
        XCTAssertNil(CardDeck.Move(from: .pane(a), to: .pane(a), in: cards))
        XCTAssertNil(CardDeck.Move(from: .pane(UUID()), to: .pane(a), in: cards), "a closed pane's page just goes")
    }

    func testTheSwipeMadeIsHowFarTheContentHasPaged() {
        XCTAssertEqual(CardDeck.Move.at(0.3), 0.3)
        XCTAssertEqual(CardDeck.Move.at(-0.2), 0)
        XCTAssertEqual(CardDeck.Move.at(1.4), 1)
    }

    func testTheLitPillGlidesBetweenTwoPills() {
        let one = CGRect(x: 10, y: 4, width: 80, height: 32), two = CGRect(x: 100, y: 4, width: 120, height: 32)
        XCTAssertEqual(CardDeck.glide(one, two, 0), one)
        XCTAssertEqual(CardDeck.glide(one, two, 1), two)
        XCTAssertEqual(CardDeck.glide(one, two, 0.5), CGRect(x: 55, y: 4, width: 100, height: 32), "halfway, and halfway between their widths")
        XCTAssertEqual(CardDeck.glide(two, one, 0.25).minX, 77.5, "back the other way too")
    }
}
