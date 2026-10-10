import XCTest
@testable import MessageBoard

/// The iPhone's panes as cards (James, thread 7235 [7239]): the order, where each edge goes, when a let-go
/// swipe goes on or springs back, the stretch past the last pane, and how the moving cards look.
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

    func testAMoveForwardPullsTheLaterCardOverAndBackSlidesItOff() throws {
        let forward = try XCTUnwrap(CardDeck.Move(from: .board, to: .pane(b), in: cards))
        XCTAssertEqual(forward.top, .pane(b))
        XCTAssertEqual(forward.under, .board)
        XCTAssertEqual(forward.t, 0, "starts off to the right")
        XCTAssertEqual(forward.end(.pane(b)), 1)
        XCTAssertEqual(forward.at(0.25, to: .pane(b)), 0.25)

        let back = try XCTUnwrap(CardDeck.Move(from: .pane(b), to: .pane(a), in: cards))
        XCTAssertEqual(back.top, .pane(b))
        XCTAssertEqual(back.under, .pane(a))
        XCTAssertEqual(back.t, 1, "starts covering the one before it")
        XCTAssertEqual(back.end(.pane(a)), 0)
        XCTAssertEqual(back.at(0.25, to: .pane(a)), 0.75)
        XCTAssertEqual(back.at(1.6, to: .pane(a)), 0, "never past the end")

        XCTAssertNil(CardDeck.Move(from: .pane(a), to: .pane(a), in: cards))
        XCTAssertNil(CardDeck.Move(from: .pane(UUID()), to: .pane(a), in: cards), "a closed pane's card just goes")
    }

    func testTheCardUnderSlidesALittleShrinksToAbout094AndDims() {
        XCTAssertEqual(CardDeck.under(0), CardDeck.Look())
        let covered = CardDeck.under(1)
        XCTAssertLessThan(covered.offset, 0)
        XCTAssertGreaterThan(covered.offset, -0.2, "a little")
        XCTAssertEqual(covered.scale, 0.94, accuracy: 0.001)
        XCTAssertGreaterThan(covered.dim, 0)
        XCTAssertEqual(CardDeck.top(1), CardDeck.Look(), "the card on top, all the way in")
        XCTAssertEqual(CardDeck.top(0).offset, 1, "off to the right")
    }
}
