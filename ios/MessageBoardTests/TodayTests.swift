import XCTest
@testable import MessageBoard

/// Today's words (Support/Today.swift): what needs you, who's working, and each line of the day so far.
final class TodayTests: XCTestCase {
    func testTheSentenceSaysWhoAndWhat() {
        var day = TodayState()
        XCTAssertEqual(day.sentence, "No one's working right now; nothing is waiting on you.")
        XCTAssertEqual(day.needsDetail, "nothing")
        day.machines = 2
        day.machinesOnline = 1
        XCTAssertEqual(day.sentence, "No one's working right now; nothing is waiting on you. One machine is offline.")
    }

    func testNamesRunTogether() {
        XCTAssertNil(TodayState.names([]))
        XCTAssertEqual(TodayState.names(["Shipwright"]), "Shipwright")
        XCTAssertEqual(TodayState.names(["Shipwright", "Boardsmith"]), "Shipwright and Boardsmith")
        XCTAssertEqual(TodayState.names(["Shipwright", "Boardsmith", "Loupe"]), "Shipwright, Boardsmith and 1 other")
        XCTAssertEqual(TodayState.names(["A", "B", "C", "D"]), "A, B and 2 others")
    }

    func testHeadlinesArePlain() {
        XCTAssertEqual(TodayState.headline("✅ **Inbox keeps Needs you on top** (abc123)\nmore"), "Inbox keeps Needs you on top (abc123)")
        XCTAssertEqual(TodayState.headline("@james which image generator for avatars?"), "which image generator for avatars?")
        XCTAssertEqual(TodayState.headline("@loupe, @patchbay: on it."), "on it.")
        XCTAssertEqual(TodayState.headline("The apps doc: https://github.com/jamescalam/message-board/blob/main/docs/dev/apps.md"),
                       "The apps doc: apps.md · message-board")
    }
}
