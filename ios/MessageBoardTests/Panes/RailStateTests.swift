import XCTest
@testable import MessageBoard

/// One Rail's groups (MB-1150): a phone's own view over the tiles' panes, following the tree as panes open and close,
/// a new one joining the smaller group, and one pane or two keeping the groups as they were.
final class RailStateTests: XCTestCase {
    private let a = UUID(), b = UUID(), c = UUID(), d = UUID(), e = UUID()

    func testFirstLookSplitsThePanesInReadingOrderTopHalfFirst() {
        var rail = RailState()
        rail.reconcile([a, b, c, d, e])
        XCTAssertEqual(rail.top, [a, b, c])
        XCTAssertEqual(rail.bottom, [d, e])
        XCTAssertEqual(rail.shownTop, a)
        XCTAssertEqual(rail.shownBottom, d)
        XCTAssertEqual(rail.visible, [a, d])
    }

    func testOnePaneOpenShowsItAloneWithAnEmptyBottom() {
        var rail = RailState()
        rail.reconcile([a])
        XCTAssertEqual(rail.top, [a])
        XCTAssertEqual(rail.bottom, [])
        XCTAssertEqual(rail.visible, [a])
    }

    func testANewPaneJoinsWhicheverGroupHasFewer() {
        var rail = RailState()
        rail.reconcile([a, b, c])             // top a b, bottom c
        rail.reconcile([a, b, c, d])
        XCTAssertEqual(rail.bottom, [c, d])   // the bottom had fewer
        rail.reconcile([a, b, c, d, e])
        XCTAssertEqual(rail.top, [a, b, e])   // a tie: the top
        rail.move(a, to: .bottom)             // top b e, bottom a c d
        let f = UUID()
        rail.reconcile([a, b, c, d, e, f])
        XCTAssertEqual(rail.top, [b, e, f])
    }

    func testANewPaneIsPlacedWhereverItSitsInTheTreeNotByReadingOrder() {
        var rail = RailState()
        rail.reconcile([a, b])                // top a, bottom b
        rail.reconcile([c, a, b])             // c opened before a in the tree (the Mac split it in)
        XCTAssertEqual(rail.top, [a, c])
        XCTAssertEqual(rail.bottom, [b])
    }

    func testAClosedPaneDropsOutAndItsGroupShowsAnother() {
        var rail = RailState()
        rail.reconcile([a, b, c, d])          // top a b, bottom c d
        rail.show(b)
        rail.show(d)
        rail.reconcile([a, c, d])             // b closed
        XCTAssertEqual(rail.top, [a])
        XCTAssertEqual(rail.shownTop, a)
        XCTAssertEqual(rail.shownBottom, d)
        rail.reconcile([c, d])                // a closed: the Top group is empty, the bottom pane fills the room
        XCTAssertEqual(rail.top, [])
        XCTAssertNil(rail.shownTop)
        XCTAssertEqual(rail.visible, [d])
    }

    func testCoreReplacingEveryPaneStartsTheGroupsAfresh() {
        var rail = RailState()
        rail.reconcile([a, b])
        rail.reconcile([c, d, e])             // none of these was known: as a first look
        XCTAssertEqual(rail.top, [c, d])
        XCTAssertEqual(rail.bottom, [e])
    }

    func testShowingAPanePutsItInItsGroupsSlot() {
        var rail = RailState()
        rail.reconcile([a, b, c, d])
        rail.show(b)
        XCTAssertEqual(rail.visible, [b, c])
        rail.show(d)
        XCTAssertEqual(rail.visible, [b, d])
        rail.show(UUID())                     // not open: nothing changes
        XCTAssertEqual(rail.visible, [b, d])
    }

    func testOnePaneAndBackKeepsBothGroupsAsTheyWere() {
        var rail = RailState()
        rail.reconcile([a, b, c, d])          // top a b, bottom c d
        rail.show(b)
        rail.show(d)
        rail.toggle(focused: d)
        XCTAssertFalse(rail.two)
        XCTAssertEqual(rail.visible, [d])     // the pane you were in
        rail.toggle(focused: d)
        XCTAssertTrue(rail.two)
        XCTAssertEqual(rail.top, [a, b])
        XCTAssertEqual(rail.bottom, [c, d])
        XCTAssertEqual(rail.visible, [b, d])
    }

    func testAPaneShownInOnePaneShowsInItsGroupBackInTwo() {
        var rail = RailState()
        rail.reconcile([a, b, c, d])
        rail.toggle(focused: a)
        rail.show(c)                          // the one list: a Bottom pane in the one pane
        XCTAssertEqual(rail.visible, [c])
        rail.toggle(focused: c)
        XCTAssertEqual(rail.visible, [a, c])
        XCTAssertEqual(rail.top, [a, b])
        XCTAssertEqual(rail.bottom, [c, d])
    }

    func testAPaneOpenedInOnePaneJoinsTheSmallerGroupForTwo() {
        var rail = RailState()
        rail.reconcile([a, b, c])             // top a b, bottom c
        rail.toggle(focused: a)
        rail.reconcile([a, b, c, d])
        rail.show(d)                          // it takes the focus, so it shows
        XCTAssertEqual(rail.visible, [d])
        rail.toggle(focused: d)
        XCTAssertEqual(rail.bottom, [c, d])
        XCTAssertEqual(rail.visible, [a, d])
    }

    func testMovingAPaneToTheOtherGroupShowsItThereAndItsOldGroupShowsTheNext() {
        var rail = RailState()
        rail.reconcile([a, b, c, d, e])       // top a b c, bottom d e
        rail.show(b)
        rail.move(b, to: .bottom)
        XCTAssertEqual(rail.top, [a, c])
        XCTAssertEqual(rail.bottom, [b, d, e])
        XCTAssertEqual(rail.shownTop, c)      // the one after it
        XCTAssertEqual(rail.shownBottom, b)
        rail.move(e, to: .top, at: 1)
        XCTAssertEqual(rail.top, [a, e, c])
        XCTAssertEqual(rail.shownTop, e)
        XCTAssertEqual(rail.shownBottom, b)   // e wasn't the one shown there
    }

    func testMovingTheLastPaneOfAGroupLeavesItEmpty() {
        var rail = RailState()
        rail.reconcile([a, b])
        rail.move(b, to: .top)
        XCTAssertEqual(rail.top, [b, a])
        XCTAssertEqual(rail.bottom, [])
        XCTAssertNil(rail.shownBottom)
        XCTAssertEqual(rail.visible, [b])
    }

    func testKeptOnThisDevice() throws {
        let defaults = try XCTUnwrap(UserDefaults(suiteName: "RailStateTests"))
        defer { UserDefaults().removePersistentDomain(forName: "RailStateTests") }
        var rail = RailState()
        rail.reconcile([a, b, c])
        rail.move(a, to: .bottom)
        rail.toggle(focused: a)
        rail.save(defaults, key: "rail")
        XCTAssertEqual(RailState.load(defaults, key: "rail"), rail)
        XCTAssertEqual(RailState.load(defaults, key: "none"), RailState())
    }

    func testIconsFadeOnlyTowardsAnEndWithMoreBeyond() {
        let step = OneRailView.icon + OneRailView.iconGap
        // fits: nothing fades
        let fits = RailScroll(offset: 0, viewport: 400, content: 3 * step)
        XCTAssertEqual(fits.fade(2).scale, 1)
        // more below only: the top is whole, the icon at the bottom edge smallest
        let atTop = RailScroll(offset: 0, viewport: 10 * step - OneRailView.iconGap, content: 13 * step)
        XCTAssertEqual(atTop.fade(0).scale, 1)
        XCTAssertEqual(atTop.fade(9).scale, OneRailView.leastScale, accuracy: 0.001)
        XCTAssertEqual(atTop.fade(9).opacity, OneRailView.leastOpacity, accuracy: 0.001)
        // scrolled on: the top edge's icon fades too
        let middle = RailScroll(offset: 2 * step, viewport: 6 * step, content: 13 * step)
        XCTAssertEqual(middle.fade(2).scale, OneRailView.leastScale, accuracy: 0.001)
        // 144 pt from the top edge, 100 from the bottom one (with more below): 100/120 of the way back
        XCTAssertEqual(middle.fade(5).scale, 0.4 + 0.6 * 100 / 120, accuracy: 0.001)
        XCTAssertEqual(middle.fade(5).opacity, 0.2 + 0.8 * 100 / 120, accuracy: 0.001)
    }
}
