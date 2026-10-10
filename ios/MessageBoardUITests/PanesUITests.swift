import XCTest

/// The iPad's tiles and the iPhone's stack (MB-290, MB-342) in the real app, against a throwaway board
/// whose layout the test sets: screenshots of each step, for review. The board needs threads thr_1 and
/// thr_2 (any titles):
///   TEST_RUNNER_DAILIES_SERVER=http://127.0.0.1:8871 TEST_RUNNER_DAILIES_TOKEN=mb_… \
///   xcodebuild test … -only-testing:MessageBoardUITests/PanesUITests
final class PanesUITests: XCTestCase {
    private let env = ProcessInfo.processInfo.environment

    /// Each test starts upright, whatever the one before left (MessageBoardUITests).
    override func setUp() {
        super.setUp()
        XCUIDevice.shared.orientation = .portrait
    }

    private func board() throws -> (String, String) {
        guard let server = env["DAILIES_SERVER"], let token = env["DAILIES_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_DAILIES_SERVER and TEST_RUNNER_DAILIES_TOKEN")
        }
        return (server, token)
    }

    /// Saves your layout in the board: its front tab's tree (JSON), on top of whatever version is there.
    private func setLayout(_ root: String) throws {
        let (server, token) = try board()
        func call(_ method: String, _ body: Data?) throws -> [String: Any] {
            var req = URLRequest(url: URL(string: server + "/v1/workspaces/ws_1/layout")!)
            req.httpMethod = method
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = body
            var out: [String: Any] = [:]
            let done = expectation(description: method)
            URLSession.shared.dataTask(with: req) { data, _, _ in
                out = data.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] } ?? [:]
                done.fulfill()
            }.resume()
            wait(for: [done], timeout: 10)
            return out
        }
        let version = try call("GET", nil)["version"] as? Int ?? 0
        let body = #"{"version": \#(version), "windows": [{"tab": 0, "tabs": [{"title": "Panes", "root": \#(root)}]}]}"#
        _ = try call("PUT", Data(body.utf8))
    }

    private func launch() throws -> XCUIApplication {
        let (server, token) = try board()
        let app = XCUIApplication()
        app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token]
        app.launch()
        return app
    }

    private func shot(_ app: XCUIApplication, _ name: String) {
        let a = XCTAttachment(screenshot: app.screenshot())
        a.name = name
        a.lifetime = .keepAlways
        add(a)
    }

    /// A swipe in from the screen's left or right edge, `share` of the width across: at a finger's pace,
    /// `slow` enough to see the card follow it, or a quick flick. (iOS's own back swipe doesn't take the
    /// slow one: it's let go standing still.)
    private func edgeSwipe(_ app: XCUIApplication, fromRight: Bool, _ share: CGFloat, slow: Bool = false, flick: Bool = false) {
        let frame = app.windows.firstMatch.frame
        let start = app.windows.firstMatch.coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: fromRight ? frame.width - 2 : 2, dy: frame.height * 0.55))
        let end = start.withOffset(CGVector(dx: (fromRight ? -1 : 1) * frame.width * share, dy: 0))
        let velocity: XCUIGestureVelocity = flick ? .fast : slow ? XCUIGestureVelocity(400) : .default
        start.press(forDuration: flick ? 0.05 : 0.1, thenDragTo: end, withVelocity: velocity, thenHoldForDuration: flick ? 0 : 0.15)
    }

    /// The pane in front (its pill in the strip is lit), or nil for the Board (pill 0).
    private func front(_ app: XCUIApplication, of count: Int) -> Int? {
        let lit = (0...count).first { app.buttons["pane-chip-\($0)"].isSelected }
        XCTAssertNotNil(lit, "a pill is lit")
        XCTAssertEqual(app.descendants(matching: .any)["pane-stack"].exists, lit != 0, "a pane shows only with its pill lit")
        return lit == 0 ? nil : lit
    }

    private static let thread1 = #"{"pane": {"kind": "thread", "thread": "thr_1"}}"#
    private static let thread2 = #"{"pane": {"kind": "thread", "thread": "thr_2"}}"#
    private static let terminal = #"{"pane": {"kind": "terminal", "opened_by": "cairn", "terminal": {"kind": "session", "handle": "cairn", "machine": "mac-m4"}}}"#

    /// At accessibility text sizes the iPad's sidebar steps aside while two tiles are open (four columns of
    /// ~130 pt broke words mid-way), comes back by itself with one, and its button brings it back meanwhile
    /// (loupe, thread 7376 [7588]). Upright, at AX-XL.
    @MainActor
    func testIPadSidebarStepsAsideAtLargeText() throws {
        guard UIDevice.current.userInterfaceIdiom == .pad else { throw XCTSkip("the iPad's") }
        let (server, token) = try board()
        try setLayout(#"{"split": "h", "children": [\#(Self.thread1), \#(Self.thread2)]}"#)
        let app = XCUIApplication()
        app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token,
                               "-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryAccessibilityXL"]
        app.launch()
        XCTAssertTrue(app.descendants(matching: .any)["tile-2"].waitForExistence(timeout: 20), "two tiles")
        // the split view's own button says which: Hide Sidebar while it shows (its rows' identifiers don't
        // come through at these sizes)
        func sidebar() -> Bool { app.buttons["Hide Sidebar"].firstMatch.exists }
        sleep(2)
        shot(app, "ax-1-aside")
        XCTAssertFalse(sidebar(), "two tiles at AX-XL: the sidebar steps aside")

        try setLayout(Self.thread1)                                       // one tile: back by itself
        for _ in 0..<20 where !sidebar() { sleep(1) }
        shot(app, "ax-2-one-tile")
        XCTAssertTrue(sidebar(), "one tile: the sidebar is back")

        try setLayout(#"{"split": "h", "children": [\#(Self.thread1), \#(Self.thread2)]}"#)
        for _ in 0..<20 where sidebar() { sleep(1) }
        XCTAssertFalse(sidebar(), "two again: aside again")
        let show = app.buttons["Show Sidebar"].firstMatch                 // its button brings it back
        XCTAssertTrue(show.waitForExistence(timeout: 5))
        show.tap()
        for _ in 0..<5 where !sidebar() { sleep(1) }
        shot(app, "ax-3-shown")
        XCTAssertTrue(sidebar(), "the sidebar button still shows it")
    }

    /// At accessibility text sizes, tiles that would be narrower than 200 pt page one at a time as on the
    /// iPhone (the tabs, the pane strip, edge swipes); with room they're tiles again (loupe, 7376 [7660]).
    /// AX-XL: four upright are the deck; two on its side are tiles.
    @MainActor
    func testIPadTilesPageAtLargeText() throws {
        guard UIDevice.current.userInterfaceIdiom == .pad else { throw XCTSkip("the iPad's") }
        let (server, token) = try board()
        let inbox = #"{"pane": {"kind": "inbox"}}"#
        try setLayout(#"{"split": "h", "children": [\#(Self.thread1), \#(inbox), \#(Self.thread2), \#(inbox)]}"#)
        let app = XCUIApplication()
        app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token,
                               "-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryAccessibilityXL"]
        app.launch()
        let strip = app.buttons["pane-chip-4"]                     // the iPhone's strip of panes (its tabs are on top)
        XCTAssertTrue(strip.waitForExistence(timeout: 20), "four upright: one at a time, with the strip")
        XCTAssertFalse(app.descendants(matching: .any)["tile-1"].exists, "no tiles")
        app.buttons["pane-chip-2"].tap()
        sleep(2)
        shot(app, "ax-deck-1-upright")

        try setLayout(#"{"split": "h", "children": [\#(Self.thread1), \#(Self.thread2)]}"#)
        XCUIDevice.shared.orientation = .landscapeLeft
        XCTAssertTrue(app.descendants(matching: .any)["tile-2"].waitForExistence(timeout: 20), "two on its side: tiles")
        XCTAssertFalse(strip.exists, "the columns again")
        sleep(2)
        shot(app, "ax-deck-2-landscape-tiles")
    }

    @MainActor
    func testIPadTiles() throws {
        guard UIDevice.current.userInterfaceIdiom == .pad else { throw XCTSkip("the iPad's") }
        XCUIDevice.shared.orientation = .landscapeLeft
        try setLayout(#"{"split": "h", "ratio": 0.55, "children": [\#(Self.thread1), {"split": "v", "children": [\#(Self.thread2), \#(Self.terminal)]}]}"#)
        let app = try launch()
        let tiles = app.descendants(matching: .any)["tiles"].firstMatch
        XCTAssertTrue(tiles.waitForExistence(timeout: 15))
        XCTAssertTrue(app.descendants(matching: .any)["tile-3"].waitForExistence(timeout: 10), "core's three panes")
        sleep(3)
        shot(app, "ipad-1-from-core")

        // split the first panel down from its menu: a new panel asks what goes in it
        app.descendants(matching: .any)["tile-menu-1"].firstMatch.tap()
        app.buttons["Split Down"].tap()
        sleep(1)
        shot(app, "ipad-2-split")
        app.descendants(matching: .any)["key-pick-kind:inbox"].firstMatch.tap()
        sleep(2)
        shot(app, "ipad-3-inbox")

        // a divider dragged: the share shows while it moves
        let divider = app.descendants(matching: .any).matching(identifier: "tile-divider").firstMatch
        if divider.exists {
            let from = divider.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
            from.press(forDuration: 0.1, thenDragTo: from.withOffset(CGVector(dx: -160, dy: 0)))
            sleep(1)
            shot(app, "ipad-4-resized")
        }

        // the keys: ⌥⌘→ moves the focus, ⌘W closes, ⇧⌘T brings it back
        app.typeKey(.rightArrow, modifierFlags: [.command, .option])
        sleep(1)
        app.typeKey("w", modifierFlags: .command)
        sleep(1)
        shot(app, "ipad-5-closed")
        app.typeKey("t", modifierFlags: [.command, .shift])
        sleep(1)
        shot(app, "ipad-6-reopened")
    }

    @MainActor
    func testIPhoneStack() throws {
        guard UIDevice.current.userInterfaceIdiom == .phone else { throw XCTSkip("the iPhone's") }
        try setLayout(#"{"split": "h", "children": [\#(Self.thread1), \#(Self.thread2)]}"#)
        let app = try launch()
        let pill = app.buttons["pane-chip-1"]
        XCTAssertTrue(pill.waitForExistence(timeout: 15), "the strip's pills, the Board's first")
        shot(app, "iphone-1-today")
        pill.tap()
        XCTAssertTrue(app.descendants(matching: .any)["pane-stack"].waitForExistence(timeout: 5))
        sleep(2)
        shot(app, "iphone-2-stack")
        edgeSwipe(app, fromRight: true, 0.6)
        sleep(1)
        shot(app, "iphone-3-swiped")
        app.buttons["pane-chip-0"].tap()
        sleep(1)

        // cairn opens its session beside thr_2 while you're on Today: it waits behind a dot on its pill
        try setLayout(#"{"split": "h", "children": [\#(Self.thread1), \#(Self.thread2), \#(Self.terminal)]}"#)
        let waiting = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "opened by @cairn")).firstMatch
        XCTAssertTrue(waiting.waitForExistence(timeout: 15), "the agent's pane waits behind a dot")
        XCTAssertNil(front(app, of: 3), "and doesn't come up")
        sleep(1)
        shot(app, "iphone-4-waiting-dot")
        waiting.tap()
        sleep(2)
        XCTAssertEqual(front(app, of: 3), 3)
        shot(app, "iphone-5-agent-pane")
    }

    /// "+" › New pane (James, thread 7235 [7239]): the Board's "+" lists what a pane can be, and picking one
    /// brings the stack up on it, beside the panes there were.
    @MainActor
    func testIPhoneNewPaneFromPlus() throws {
        guard UIDevice.current.userInterfaceIdiom == .phone else { throw XCTSkip("the iPhone's") }
        try setLayout(Self.thread1)
        let app = try launch()
        let board = app.tabBars.buttons["Board"]
        XCTAssertTrue(board.waitForExistence(timeout: 15))
        board.tap()
        let plus = app.buttons["board-add"]
        XCTAssertTrue(plus.waitForExistence(timeout: 10))
        plus.tap()
        let newPane = app.buttons["New pane"]
        XCTAssertTrue(newPane.waitForExistence(timeout: 5), "New pane is in the + menu")
        shot(app, "new-pane-1-plus")
        newPane.tap()
        let project = app.buttons["Project"]
        XCTAssertTrue(project.waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["Thread"].exists, "no empty thread pane on the iPhone")
        shot(app, "new-pane-2-kinds")
        project.tap()
        XCTAssertTrue(app.descendants(matching: .any)["pane-stack"].waitForExistence(timeout: 5), "the stack comes up on it")
        XCTAssertTrue(app.buttons["pane-chip-2"].waitForExistence(timeout: 5), "beside the thread pane")
        sleep(2)
        shot(app, "new-pane-3-stack")
    }

    /// The Board and the panes as cards (James, thread 7235 [7239]): a right-edge swipe from the tabs pulls
    /// the focused pane in, then the next; one that's let go early springs back; the last pane stretches;
    /// left-edge swipes go back to the first pane and the tabs; a flick goes on; a chip jumps. Paced for a
    /// screen recording. The board needs threads thr_1 and thr_2.
    @MainActor
    func testIPhoneCards() throws {
        guard UIDevice.current.userInterfaceIdiom == .phone else { throw XCTSkip("the iPhone's") }
        try setLayout(#"{"split": "h", "children": [\#(Self.thread1), {"pane": {"kind": "thread", "thread": "thr_2"}}, {"pane": {"kind": "inbox"}}]}"#)
        let app = try launch()
        let board = app.tabBars.buttons["Board"]
        XCTAssertTrue(board.waitForExistence(timeout: 15))
        board.tap()
        XCTAssertTrue(app.buttons["pane-chip-3"].waitForExistence(timeout: 15), "core's layout is in the strip")
        sleep(2)
        shot(app, "cards-0-board")

        edgeSwipe(app, fromRight: true, 0.15, slow: true)     // let go early: it springs back
        sleep(1)
        XCTAssertNil(front(app, of: 3), "springs back to the tabs")
        edgeSwipe(app, fromRight: true, 0.6, slow: true)
        XCTAssertTrue(app.descendants(matching: .any)["pane-stack"].waitForExistence(timeout: 3))
        sleep(1)
        XCTAssertEqual(front(app, of: 3), 1, "the focused pane, beside the tab")
        XCTAssertTrue(board.isHittable, "the tab bar stays")
        XCTAssertTrue(app.buttons["pane-chip-0"].isHittable, "and the strip")
        shot(app, "cards-1-first-pane")

        edgeSwipe(app, fromRight: true, 0.6, slow: true)
        sleep(1)
        XCTAssertEqual(front(app, of: 3), 2, "next")
        shot(app, "cards-2-next")
        edgeSwipe(app, fromRight: true, 0.6, slow: true)
        sleep(1)
        XCTAssertEqual(front(app, of: 3), 3)
        edgeSwipe(app, fromRight: true, 0.5, slow: true)      // past the last: it stretches and stays
        sleep(1)
        XCTAssertEqual(front(app, of: 3), 3, "the last pane stretches")
        shot(app, "cards-3-last")

        edgeSwipe(app, fromRight: false, 0.6, slow: true)
        sleep(1)
        XCTAssertEqual(front(app, of: 3), 2, "previous")
        edgeSwipe(app, fromRight: false, 0.6, slow: true)
        sleep(1)
        XCTAssertEqual(front(app, of: 3), 1)
        edgeSwipe(app, fromRight: false, 0.6, slow: true)
        sleep(1)
        XCTAssertNil(front(app, of: 3), "back to the tabs from the first pane")
        XCTAssertTrue(board.isHittable)
        shot(app, "cards-4-board-again")

        edgeSwipe(app, fromRight: true, 0.12, flick: true)    // a flick goes on
        sleep(1)
        XCTAssertEqual(front(app, of: 3), 1, "a flick brings the pane in")
        app.buttons["pane-chip-3"].tap()                       // a pill pages straight there
        sleep(1)
        XCTAssertEqual(front(app, of: 3), 3, "the pill's pane")
        shot(app, "cards-5-pill")
        board.tap()                                            // the tab you're on: back to its Board
        sleep(1)
        XCTAssertNil(front(app, of: 3), "the tab goes back to the Board")
        app.buttons["pane-chip-2"].tap()
        sleep(1)
        XCTAssertEqual(front(app, of: 3), 2)
        app.tabBars.buttons["Inbox"].firstMatch.tap()          // another tab: its Board, at once
        sleep(1)
        XCTAssertNil(front(app, of: 3), "another tab goes to the Board on that tab")
        XCTAssertTrue(app.buttons["pane-chip-0"].label.contains("Inbox"), "the Board's pill says which tab")
        shot(app, "cards-6-inbox-tab")
    }

    /// What the cards leave alone: a swipe across the middle of a pane is the pane's (no paging), and while
    /// a pane has a screen pushed its left edge is iOS's back swipe; with nothing pushed it's the cards' again.
    @MainActor
    func testIPhoneCardsLeaveSwipesAndBackToPanes() throws {
        guard UIDevice.current.userInterfaceIdiom == .phone else { throw XCTSkip("the iPhone's") }
        try setLayout(#"{"split": "h", "children": [\#(Self.thread1), {"pane": {"kind": "thread", "thread": "thr_2"}}]}"#)
        let app = try launch()
        XCTAssertTrue(app.buttons["pane-chip-2"].waitForExistence(timeout: 15))
        sleep(1)

        app.tabBars.buttons["Board"].firstMatch.tap()          // the tabs' own back swipe works under the cards
        // the channel's row, not a pane's chip whose thread's title has the word ("Pane 1: general topic 1")
        let general = app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", "general")).firstMatch
        XCTAssertTrue(general.waitForExistence(timeout: 5))
        general.tap()
        sleep(2)
        XCTAssertFalse(app.staticTexts["Channels"].exists, "the channel is pushed")
        edgeSwipe(app, fromRight: false, 0.6)
        sleep(2)
        XCTAssertTrue(app.staticTexts["Channels"].exists, "the left edge on the tabs went back")
        XCTAssertNil(front(app, of: 2))

        edgeSwipe(app, fromRight: true, 0.6)
        XCTAssertTrue(app.descendants(matching: .any)["pane-stack"].waitForExistence(timeout: 3))
        sleep(1)
        XCTAssertEqual(front(app, of: 2), 1)

        app.swipeLeft()                                        // across the middle: no paging
        sleep(1)
        XCTAssertEqual(front(app, of: 2), 1, "a swipe across the middle is the pane's")
        app.swipeRight()
        sleep(1)
        XCTAssertEqual(front(app, of: 2), 1, "either way")

        let post = app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "A first post")).firstMatch
        XCTAssertTrue(post.waitForExistence(timeout: 10), "the thread's post")
        let author = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "James Briggs")).firstMatch
        XCTAssertTrue(author.waitForExistence(timeout: 5))
        author.tap()                                           // their profile, pushed in the pane
        let about = app.staticTexts["About"]
        XCTAssertTrue(about.waitForExistence(timeout: 5), "the profile is pushed")
        shot(app, "cards-back-1-pushed")
        edgeSwipe(app, fromRight: false, 0.6)
        sleep(2)
        XCTAssertEqual(front(app, of: 2), 1, "the left edge popped the profile, not the card")
        XCTAssertFalse(about.exists, "back on the thread")
        shot(app, "cards-back-2-popped")
        edgeSwipe(app, fromRight: false, 0.6)
        sleep(1)
        XCTAssertNil(front(app, of: 2), "nothing pushed: the left edge goes back to the tabs")
    }
}
