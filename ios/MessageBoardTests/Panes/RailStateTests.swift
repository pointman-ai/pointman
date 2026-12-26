import XCTest
import SwiftUI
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

    /// ⌥⌘↑ and ↓ go between the two panes on screen, whatever the tree's shape (the Mac's side-by-side layout puts a
    /// and b in Top and c in Bottom); nothing else is reached by a key.
    func testTheKeysGoBetweenThePanesOnScreenOnly() {
        var rail = RailState()
        rail.reconcile([a, b, c])             // top a b, bottom c: a over c on screen
        XCTAssertEqual(rail.neighbour(of: a, .down), c)
        XCTAssertEqual(rail.neighbour(of: c, .up), a)
        XCTAssertNil(rail.neighbour(of: a, .up))
        XCTAssertNil(rail.neighbour(of: c, .down))
        XCTAssertNil(rail.neighbour(of: a, .right), "b is in Top's group, off screen")
        XCTAssertNil(rail.neighbour(of: b, .down), "b isn't on screen")
        rail.toggle(focused: a)               // one pane: nothing above or below it
        XCTAssertNil(rail.neighbour(of: a, .down))
    }

    /// ⌥⌘→ and ← step through the focused pane's group in the rail's order, and stop at its ends; with one pane, the
    /// one list.
    func testLeftAndRightStepThroughTheFocusedPanesGroup() {
        var rail = RailState()
        rail.reconcile([a, b, c, d])          // top a b, bottom c d
        XCTAssertEqual(rail.stepInGroup(a, .right), b)
        XCTAssertNil(rail.stepInGroup(b, .right), "the end of Top: not on into Bottom")
        XCTAssertEqual(rail.stepInGroup(b, .left), a)
        XCTAssertNil(rail.stepInGroup(a, .left))
        XCTAssertEqual(rail.stepInGroup(c, .right), d)
        XCTAssertNil(rail.stepInGroup(a, .down), "up and down are neighbour's")
        rail.toggle(focused: a)
        XCTAssertEqual(rail.stepInGroup(b, .right), c, "one pane: the one list, Top then Bottom")
    }

    func testSwappingTheTwoOnScreenTradesTheirPlacesInTheirGroups() {
        var rail = RailState()
        rail.reconcile([a, b, c, d])          // top a b, bottom c d
        XCTAssertTrue(rail.swapShown(a, .down))
        XCTAssertEqual(rail.top, [c, b])
        XCTAssertEqual(rail.bottom, [a, d])
        XCTAssertEqual(rail.visible, [c, a])
        XCTAssertFalse(rail.swapShown(a, .down), "the bottom pane has nothing below it")
        XCTAssertEqual(rail.visible, [c, a])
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

    /// MB-1222: a name in the pane list shows where you are; one on screen already stays where it is.
    func testANameShowsWhereYouAre() {
        var rail = RailState()
        rail.reconcile([a, b, c, d])                                   // a and b on top, c and d below
        rail.pick(b, focused: c)
        XCTAssertEqual(rail.visible, [a, b], "b took c's slot")
        rail.pick(a, focused: b)
        XCTAssertEqual(rail.visible, [a, b], "both there already")
        rail.toggle(focused: a)
        rail.pick(d, focused: a)
        XCTAssertEqual(rail.visible, [d], "one pane")
    }

    /// MB-1222: the button beside a name shows it below, whatever was there.
    func testTheButtonBesideANameShowsItBelow() {
        for (id, over, two) in [(a, c, true), (b, a, true), (c, a, true), (d, a, true), (a, b, false), (b, a, false), (d, a, false)] {
            var rail = RailState()
            rail.reconcile([a, b, c, d])
            if !two { rail.toggle(focused: a) }
            rail.below(id)
            XCTAssertEqual(rail.visible, [over, id])
            XCTAssertEqual(Set(rail.top + rail.bottom), [a, b, c, d], "none lost")
        }
        var alone = RailState()
        alone.reconcile([a])
        alone.below(a)
        XCTAssertEqual(alone.visible, [a], "nothing to put over it")
    }

    /// MB-1202: iOS's own icons take more of the rail's top while music plays; the regions are the Duo simulator's, in
    /// the rail's space (it starts at x 855 of 951).
    func testTheIconsStartBelowWhatIOSCovers() {
        let rail = CGSize(width: 96, height: 669)
        let camera = CGRect(x: -177.7, y: 21, width: 58, height: 37)
        let clear = { (covered: [CGRect]) in OneRailView.statusClear(covered: covered, in: rail) }
        XCTAssertEqual(clear([camera, CGRect(x: 12, y: 0, width: 84, height: 124)]), 124)
        XCTAssertEqual(clear([camera, CGRect(x: 12, y: 0, width: 84, height: 208.7)]), 208.7, "music playing")
        XCTAssertEqual(clear([camera]), OneRailView.statusClear, "nothing over the rail: the fixed start")
        XCTAssertEqual(clear([CGRect(x: 0, y: 600, width: 96, height: 69)]), OneRailView.statusClear, "one at its foot")
    }
}

/// The panel keys in One Rail itself: the Mac's layout (three panes side by side) in a phone's columns, where the tree's
/// neighbours aren't what's on screen.
@MainActor
final class RailKeysTests: XCTestCase {
    func testFocusDownGoesToTheBottomPaneWhateverTheTreesShape() async throws {
        let defaults = try XCTUnwrap(UserDefaults(suiteName: "rail-keys-tests"))
        defaults.removePersistentDomain(forName: "rail-keys-tests")
        let model = AppModel()
        model.columns = true
        let tiles = TouchTiles()
        let a = Panel(content: .channel(1)), b = Panel(content: .channel(2)), c = Panel(content: .channel(3))
        tiles.adopt(.split(axis: .h, ratio: 0.33, first: .leaf(a), second: .split(axis: .h, ratio: 0.5, first: .leaf(b), second: .leaf(c))))
        tiles.focus(a.id)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(x: 0, y: 0, width: 491, height: 669)
        window.rootViewController = UIHostingController(rootView: OneRailView(defaults: defaults).environment(model).environment(tiles))
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        try await Task.sleep(for: .milliseconds(500))
        XCTAssertEqual(RailState.load(defaults).visible, [a.id, c.id], "a over c")

        TileKeys.run("panels.focus_down", model: model, tiles: tiles)
        XCTAssertEqual(tiles.focused, c.id, "⌥⌘↓: the bottom pane")
        TileKeys.run("panels.focus_right", model: model, tiles: tiles)
        XCTAssertEqual(tiles.focused, c.id, "⌥⌘→: c is alone in Bottom, so it stays (never b, in Top)")
        TileKeys.run("panels.focus_up", model: model, tiles: tiles)
        XCTAssertEqual(tiles.focused, a.id, "⌥⌘↑: the top pane")
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(RailState.load(defaults).visible, [a.id, c.id], "the same two on screen")

        TileKeys.run("panels.focus_right", model: model, tiles: tiles)
        XCTAssertEqual(tiles.focused, b.id, "⌥⌘→: the next in Top's group")
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(RailState.load(defaults).visible, [b.id, c.id], "b shows over c")
        TileKeys.run("panels.focus_right", model: model, tiles: tiles)
        XCTAssertEqual(tiles.focused, b.id, "the end of Top: it stays")
        TileKeys.run("panels.focus_left", model: model, tiles: tiles)
        XCTAssertEqual(tiles.focused, a.id, "⌥⌘←: back to a")
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(RailState.load(defaults).visible, [a.id, c.id])
    }
}

/// A thread in one of two panes on iPhone Duo's open screen (MB-1173): too short to stack under its channel, it fills
/// the pane, and the keys don't go into the channel hidden under it.
@MainActor
final class ThreadFillsTests: XCTestCase {
    func testAThreadTooShortToStackFillsItsPane() {
        XCTAssertTrue(ThreadSplit.fills(CGSize(width: 435, height: 300)), "one of two panes on the open Duo")
        XCTAssertFalse(ThreadSplit.fills(CGSize(width: 435, height: 669)), "one pane: stacked, as before")
        XCTAssertFalse(ThreadSplit.fills(CGSize(width: 880, height: 300)), "wide: side by side, as before")
    }

    func testTheKeysDontGoIntoTheChannelUnderAThreadThatFillsItsPane() async throws {
        let defaults = try XCTUnwrap(UserDefaults(suiteName: "thread-fills-tests"))
        defaults.removePersistentDomain(forName: "thread-fills-tests")
        let model = AppModel()
        model.columns = true
        let tiles = TouchTiles()
        let a = Panel(content: .channel(1)), c = Panel(content: .channel(3))
        tiles.adopt(.split(axis: .v, ratio: 0.5, first: .leaf(a), second: .leaf(c)))
        tiles.focus(a.id)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(x: 0, y: 0, width: 491, height: 669)
        window.rootViewController = UIHostingController(rootView: OneRailView(defaults: defaults).environment(model).environment(tiles))
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        try await Task.sleep(for: .milliseconds(500))
        XCTAssertEqual(RailState.load(defaults).visible, [a.id, c.id], "a over c")
        let slot = try XCTUnwrap(tiles.slot)
        XCTAssertLessThan(slot.height, 2 * ThreadSplit.tall, "two panes: each too short to stack a thread")

        tiles.openThread(ThreadRef(channel: 1, root: 10))
        tiles.focus(a.id, thread: true)
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertTrue(tiles.sideFills(a.id), "the thread fills a")
        TileKeys.run("panels.focus_up", model: model, tiles: tiles)
        XCTAssertEqual(tiles.focused, a.id)
        XCTAssertTrue(tiles.threads.onThread(a.id), "⌥⌘↑: nothing above, and never the hidden channel")
        TileKeys.run("panels.focus_down", model: model, tiles: tiles)
        XCTAssertEqual(tiles.focused, c.id, "⌥⌘↓: the bottom pane")
        TileKeys.run("panels.focus_up", model: model, tiles: tiles)
        XCTAssertEqual(tiles.focused, a.id, "⌥⌘↑: back to a")
        XCTAssertTrue(tiles.threads.onThread(a.id), "at its thread, the half that shows")
    }
}
