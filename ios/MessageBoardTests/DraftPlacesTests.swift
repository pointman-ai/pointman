import XCTest
@testable import MessageBoard

/// Where a channel's and a thread's part-written posts are kept (MB-827): never two boxes in one place.
final class DraftPlacesTests: XCTestCase {
    /// A merged DM has its oldest thread's id, and that thread's root is the same number: two boxes, two drafts.
    func testAMergedDMAndItsOldestThreadKeepTwoDrafts() {
        XCTAssertNotEqual(Drafts.place(channel: 5), Drafts.place(thread: 5))
        XCTAssertNil(Drafts.before(thread: 5, in: 5, dm: true))
    }

    /// Its other old threads' drafts come with them, under the number they had.
    func testAMergedDMsOtherThreadsFindTheirOldDrafts() {
        XCTAssertEqual(Drafts.before(thread: 9, in: 5, dm: true), Drafts.place(channel: 9))
    }

    /// A channel's thread was never a thread of its own.
    func testAChannelsThreadHasOnePlace() {
        XCTAssertNil(Drafts.before(thread: 9, in: 5, dm: false))
    }
}
