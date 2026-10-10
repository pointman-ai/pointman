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
}
