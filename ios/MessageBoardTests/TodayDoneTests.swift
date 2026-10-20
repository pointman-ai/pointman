import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Today's "Waiting on you" cards are done by a swipe on iOS (James, 649 [6608]): far enough, or flicked,
/// it goes; a nudge or a slow short drag springs back.
final class TodayDoneTests: XCTestCase {
    func testHowFarASwipeGoes() {
        let w: CGFloat = 360
        XCTAssertTrue(SwipeToDone.goes(moved: -160, flung: -170, width: w), "past two fifths")
        XCTAssertFalse(SwipeToDone.goes(moved: -100, flung: -110, width: w), "short and slow: back")
        XCTAssertTrue(SwipeToDone.goes(moved: -60, flung: -400, width: w), "a flick")
        XCTAssertFalse(SwipeToDone.goes(moved: -10, flung: -400, width: w), "a twitch isn't a flick")
        XCTAssertFalse(SwipeToDone.goes(moved: 200, flung: 300, width: w), "rightwards does nothing")
    }

    /// A drag on a card is the swipe's only when it heads sideways; up or down is the page's scrolling, wherever it
    /// starts (James, 649 [15613]: a drag on a card didn't scroll Today).
    func testWhichWayADragGoes() {
        XCTAssertNil(SidewaysDrag.sideways(dx: 6, dy: 5), "too short to tell")
        XCTAssertEqual(SidewaysDrag.sideways(dx: 2, dy: -14), false, "up: the page's")
        XCTAssertEqual(SidewaysDrag.sideways(dx: -9, dy: 12), false, "more down than across: the page's")
        XCTAssertEqual(SidewaysDrag.sideways(dx: -14, dy: 10), false, "not half again as far across")
        XCTAssertEqual(SidewaysDrag.sideways(dx: -16, dy: 10), true, "across: the swipe's")
        XCTAssertEqual(SidewaysDrag.sideways(dx: 12, dy: 0), true, "rightwards too (it springs back)")
    }

    /// A fling carries on as a scroll view's would, about half a second of its speed, so a quick flick still goes.
    func testAFlingCarriesOn() {
        XCTAssertEqual(SidewaysDrag.glide(-1000), -499, accuracy: 1)
        XCTAssertEqual(SidewaysDrag.glide(0), 0)
        XCTAssertTrue(SwipeToDone.goes(moved: -60, flung: -60 + SidewaysDrag.glide(-800), width: 360), "a flick at 800 pt/s")
        XCTAssertFalse(SwipeToDone.goes(moved: -60, flung: -60 + SidewaysDrag.glide(-200), width: 360), "a slow drag")
    }
}
