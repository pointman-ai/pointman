import XCTest

/// The iPad's tiles and the iPhone's stack (MB-290, MB-342) in the real app, against a throwaway board
/// whose layout the test sets: screenshots of each step, for review. The board needs channels ch_1 and
/// ch_2 (any titles):
///   TEST_RUNNER_DAILIES_SERVER=http://127.0.0.1:8871 TEST_RUNNER_DAILIES_TOKEN=mb_… \
///   xcodebuild test … -only-testing:MessageBoardUITests/PanesUITests
final class PanesUITests: XCTestCase {
    private let env = ProcessInfo.processInfo.environment

    /// Each test starts upright, whatever the one before left (MessageBoardUITests).
    override func setUp() {
        super.setUp()
        XCUIDevice.shared.orientation = .portrait
        // each test from an empty layout; the one that wants tiles sets them (setLayout)
        if let server = env["DAILIES_SERVER"], let token = env["DAILIES_TOKEN"] { resetLayout(server: server, token: token) }
    }

    private func board() throws -> (String, String) {
        guard let server = env["DAILIES_SERVER"], let token = env["DAILIES_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_DAILIES_SERVER and TEST_RUNNER_DAILIES_TOKEN")
        }
        setSidebarItems(testedTabs, server: server, token: token)      // the Board and Inbox tabs these tap
        return (server, token)
    }

    /// Saves your layout in the board: its front tab's tree (JSON, as UpdatePaneLayout takes it), on top of whatever
    /// version is there.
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
        let version = (try call("GET", nil)["layout"] as? [String: Any])?["version"] as? Int ?? 0
        let body = #"{"version": \#(version), "windows": [{"tab": 0, "tabs": [{"title": "Panes", "root": \#(root)}]}]}"#
        let put = try call("PATCH", Data(body.utf8))
        XCTAssertNil(put["error"], "core took the layout")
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

    private static let channel1 = #"{"pane": {"kind": "channel", "channel": "ch_1"}}"#
    private static let channel2 = #"{"pane": {"kind": "channel", "channel": "ch_2"}}"#
    private static let terminal = #"{"pane": {"kind": "terminal", "opened_by": "cairn", "terminal": {"kind": "session", "handle": "cairn", "machine": "mac-m4"}}}"#

    /// At accessibility text sizes the iPad's sidebar steps aside while two tiles are open (four columns of
    /// ~130 pt broke words mid-way), comes back by itself with one, and its button brings it back meanwhile
    /// (loupe, channel 7376 [7588]). Upright, at AX-XL.
    @MainActor
    func testIPadSidebarStepsAsideAtLargeText() throws {
        guard UIDevice.current.userInterfaceIdiom == .pad else { throw XCTSkip("the iPad's") }
        let (server, token) = try board()
        try setLayout(#"{"split": {"axis": "AXIS_H", "children": [\#(Self.channel1), \#(Self.channel2)]}}"#)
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

        try setLayout(Self.channel1)                                       // one tile: back by itself
        for _ in 0..<20 where !sidebar() { sleep(1) }
        shot(app, "ax-2-one-tile")
        XCTAssertTrue(sidebar(), "one tile: the sidebar is back")

        try setLayout(#"{"split": {"axis": "AXIS_H", "children": [\#(Self.channel1), \#(Self.channel2)]}}"#)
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
        try setLayout(#"{"split": {"axis": "AXIS_H", "children": [\#(Self.channel1), \#(inbox), \#(Self.channel2), \#(inbox)]}}"#)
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

        try setLayout(#"{"split": {"axis": "AXIS_H", "children": [\#(Self.channel1), \#(Self.channel2)]}}"#)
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
        try setLayout(#"{"split": {"axis": "AXIS_H", "children": [\#(Self.channel1), {"split": {"axis": "AXIS_V", "children": [\#(Self.channel2), \#(Self.terminal)]}}], "ratio": 0.55}}"#)
        let app = try launch()
        let tiles = app.descendants(matching: .any)["tiles"].firstMatch
        XCTAssertTrue(tiles.waitForExistence(timeout: 15))
        XCTAssertTrue(app.descendants(matching: .any)["tile-3"].waitForExistence(timeout: 10), "core's three panes")
        sleep(3)
        shot(app, "ipad-1-from-core")

        // split the first panel down from its menu: a new panel asks what goes in it. The menu is on its bar, which
        // hover mode shows on the focused tile only: focus it first (a test before may have left another focused)
        app.descendants(matching: .any)["tile-1"].firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3)).tap()
        XCTAssertTrue(app.descendants(matching: .any)["tile-menu-1"].waitForExistence(timeout: 3))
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

    /// A tile's gestures (James, 12433 [12440]), side by side in landscape: a hold and a drag opens the ring and a tile of
    /// the kind let go on, beside the held one; a hold still is a post's own menu on a post and the tile's on blank
    /// space (Full Screen and back); a small pinch springs back and one past two thirds closes the tile; two fingers
    /// together move a tile onto another. The board's ch_1 is "First channel", with a post "Hold me for my menu".
    @MainActor
    func testIPadPaneGestures() throws {
        guard UIDevice.current.userInterfaceIdiom == .pad else { throw XCTSkip("the iPad's") }
        XCUIDevice.shared.orientation = .landscapeLeft
        try setLayout(#"{"split": {"axis": "AXIS_H", "children": [\#(Self.channel1), \#(Self.channel2)]}}"#)
        let app = try launch()
        let any = app.descendants(matching: .any)
        XCTAssertTrue(any["tile-2"].waitForExistence(timeout: 20), "two tiles")
        sleep(2)
        shot(app, "gestures-1-two")

        // hold, then drag toward the third of the five slices (Inbox): it opens below the first tile, its longer side
        let start = any["tile-1"].firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.45))
        let inbox = -Double.pi / 2 + 2 * (2 * Double.pi / 5)
        // (a drag starts between the hold, 0.3 s, and the menu a hold still brings, about 0.5 s)
        start.press(forDuration: 0.4, thenDragTo: start.withOffset(CGVector(dx: cos(inbox) * 85, dy: sin(inbox) * 85)),
                    withVelocity: XCUIGestureVelocity(250), thenHoldForDuration: 0.8)
        XCTAssertTrue(any["tile-3"].waitForExistence(timeout: 5), "the ring opened a tile")
        XCTAssertTrue(any["tile-2"].staticTexts["Inbox"].exists, "Inbox, beside the held tile: under it")
        sleep(1)
        shot(app, "gestures-2-ring-opened-inbox")

        // a hold and a drag let go in the hub opens nothing
        start.press(forDuration: 0.4, thenDragTo: start.withOffset(CGVector(dx: 22, dy: 0)), withVelocity: XCUIGestureVelocity(200), thenHoldForDuration: 0.3)
        sleep(1)
        XCTAssertFalse(any["tile-4"].exists, "let go in the middle: nothing")
        XCTAssertFalse(app.buttons["Full Screen"].exists, "nor the menu")
        let away = app.windows.firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.3, dy: 0.1))   // the Today column's title

        // held still on a post: the post's own menu, not the tile's
        let post = any.matching(NSPredicate(format: "label CONTAINS %@", "Hold me for my menu")).firstMatch
        if post.waitForExistence(timeout: 5) {
            post.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).press(forDuration: 1.2)   // its text isn't "hittable"
            XCTAssertTrue(app.buttons["Reply"].waitForExistence(timeout: 3), "the post's menu")
            XCTAssertFalse(app.buttons["Full Screen"].exists, "not the tile's")
            shot(app, "gestures-3-post-menu")
            away.tap()                                                   // put it away
            sleep(1)
        }

        // held still on blank space (the empty Inbox): the tile's menu, with Full Screen and Close
        let blank = any["tile-2"].firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.6))
        blank.press(forDuration: 1.2)
        XCTAssertTrue(app.buttons["Full Screen"].waitForExistence(timeout: 3), "the tile's own menu")
        XCTAssertTrue(app.buttons["Close Panel"].exists)
        shot(app, "gestures-4-tile-menu")
        app.buttons["Full Screen"].tap()
        sleep(1)
        XCTAssertEqual(any["tile-2"].frame.width, any["tiles"].frame.width, accuracy: 40, "it fills the tiles' room")
        XCTAssertGreaterThan(any["tile-2"].frame.height, any["tiles"].frame.height * 0.85)
        shot(app, "gestures-5-full-screen")
        blank.press(forDuration: 1.2)
        XCTAssertTrue(app.buttons["Exit Full Screen"].waitForExistence(timeout: 3))
        app.buttons["Exit Full Screen"].tap()
        sleep(1)
        XCTAssertTrue(any["tile-3"].exists, "all three again")

        // a small pinch springs back; one past two thirds closes the tile. Two fingers 240 pt apart in the middle of the
        // tile: XCUITest's pinch(withScale:velocity:) puts its fingers in the frame's corners, and a tile's top corner
        // is on its bar, which isn't the content's (it neither scrolls nor pinches)
        let t3 = any["tile-3"].firstMatch.frame
        let mid = CGPoint(x: t3.midX, y: t3.midY)
        try fingers([(CGPoint(x: mid.x, y: mid.y - 120), CGPoint(x: mid.x, y: mid.y - 85)),
                     (CGPoint(x: mid.x, y: mid.y + 120), CGPoint(x: mid.x, y: mid.y + 85))], seconds: 0.5)
        sleep(1)
        XCTAssertTrue(any["tile-3"].exists, "a small pinch (to 0.7): back as it was")
        try fingers([(CGPoint(x: mid.x, y: mid.y - 120), CGPoint(x: mid.x, y: mid.y - 30)),
                     (CGPoint(x: mid.x, y: mid.y + 120), CGPoint(x: mid.x, y: mid.y + 30))], seconds: 0.8)
        sleep(1)
        XCTAssertFalse(any["tile-3"].exists, "pinched closed (to 0.25)")
        shot(app, "gestures-6-pinched-closed")

        // two fingers together carry the first tile onto the second's right edge: they change places
        XCTAssertTrue(any["tile-1"].staticTexts["First channel"].exists)
        let one = any["tile-1"].firstMatch.frame, two = any["tile-2"].firstMatch.frame
        try twoFingerDrag(from: CGPoint(x: one.midX, y: one.midY), to: CGPoint(x: two.maxX - 40, y: two.midY))
        sleep(1)
        shot(app, "gestures-7-moved")
        XCTAssertTrue(any["tile-2"].staticTexts["First channel"].exists, "the first tile is second now")
    }

    /// A tap inside a web page focuses its tile, so in hover mode its bar, with ✕, shows (loupe, 12433 [12535]): the page
    /// keeps the touch, which SwiftUI's gestures round it never saw.
    @MainActor
    func testIPadTapInAPageFocusesItsTile() throws {
        guard UIDevice.current.userInterfaceIdiom == .pad else { throw XCTSkip("the iPad's") }
        XCUIDevice.shared.orientation = .landscapeLeft
        try setLayout(#"{"split": {"axis": "AXIS_H", "children": [\#(Self.channel1), {"pane": {"kind": "page", "url": "https://example.com/"}}]}}"#)
        let app = try launch()
        let any = app.descendants(matching: .any)
        XCTAssertTrue(any["tile-2"].waitForExistence(timeout: 20), "the channel and the page")
        any["tile-1"].firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.4)).tap()
        sleep(2)
        XCTAssertFalse(any["tile-close-2"].exists, "the channel has the focus: no bar on the page")
        shot(app, "page-1-channel-focused")
        any["tile-2"].firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.6)).tap()
        XCTAssertTrue(any["tile-close-2"].waitForExistence(timeout: 3), "a tap in the page: its tile's bar, with ✕")
        XCTAssertTrue(any["tile-2"].staticTexts["example.com"].exists, "the page's tile")
        shot(app, "page-2-page-focused")

        // focused, the page gets the taps: its link goes to IANA's page
        let link = app.links.firstMatch
        XCTAssertTrue(link.waitForExistence(timeout: 10), "example.com's link")
        let before = link.label
        link.tap()
        let gone = NSPredicate(format: "exists == false")
        expectation(for: gone, evaluatedWith: app.links[before], handler: nil)
        waitForExpectations(timeout: 15)
        shot(app, "page-3-link-followed")
    }

    /// A page without the focus pinched closed: the cover over it takes the two fingers (loupe, 12433 [12568]).
    @MainActor
    func testIPadPinchAnUnfocusedPageClosed() throws {
        guard UIDevice.current.userInterfaceIdiom == .pad else { throw XCTSkip("the iPad's") }
        XCUIDevice.shared.orientation = .landscapeLeft
        try setLayout(#"{"split": {"axis": "AXIS_H", "children": [\#(Self.channel1), {"pane": {"kind": "page", "url": "https://example.com/"}}]}}"#)
        let app = try launch()
        let any = app.descendants(matching: .any)
        XCTAssertTrue(any["tile-2"].waitForExistence(timeout: 20), "the channel and the page")
        any["tile-1"].firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.4)).tap()
        sleep(3)
        XCTAssertFalse(any["tile-close-2"].exists, "the page hasn't the focus")
        let f = any["tile-2"].firstMatch.frame
        try fingers([(CGPoint(x: f.midX, y: f.midY - 120), CGPoint(x: f.midX, y: f.midY - 30)),
                     (CGPoint(x: f.midX, y: f.midY + 120), CGPoint(x: f.midX, y: f.midY + 30))], seconds: 0.8)
        sleep(1)
        XCTAssertFalse(any["tile-2"].exists, "pinched closed")
    }

    /// A tap in a tile's own UIKit view (here the reply box) focuses the tile, as one in a video or a terminal does:
    /// the tile's recognizer sees it where SwiftUI's gestures don't.
    @MainActor
    func testIPadTapInATilesReplyBoxFocusesIt() throws {
        guard UIDevice.current.userInterfaceIdiom == .pad else { throw XCTSkip("the iPad's") }
        XCUIDevice.shared.orientation = .landscapeLeft
        try setLayout(#"{"split": {"axis": "AXIS_H", "children": [\#(Self.channel1), \#(Self.channel2)]}}"#)
        let app = try launch()
        let any = app.descendants(matching: .any)
        XCTAssertTrue(any["tile-2"].waitForExistence(timeout: 20))
        any["tile-1"].firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.4)).tap()
        sleep(2)
        XCTAssertFalse(any["tile-close-2"].exists, "the first has the focus")
        let second = any["tile-2"].firstMatch
        let box = second.textViews.firstMatch.exists ? second.textViews.firstMatch : second.textFields.firstMatch
        XCTAssertTrue(box.exists, "the second channel's reply box")
        box.tap()
        XCTAssertTrue(any["tile-close-2"].waitForExistence(timeout: 3), "a tap in its reply box focuses the tile")
    }

    /// Two fingers moved together, 80 pt apart, from `from` to `to` (the app's points): XCUITest has no two-finger drag,
    /// so XCTest's own event paths, as WebDriverAgent drives them. Skips where this XCTest hasn't got them.
    private func twoFingerDrag(from: CGPoint, to: CGPoint, seconds: Double = 0.9) throws {
        try fingers([(CGPoint(x: from.x - 40, y: from.y), CGPoint(x: to.x - 40, y: to.y)),
                     (CGPoint(x: from.x + 40, y: from.y), CGPoint(x: to.x + 40, y: to.y))], seconds: seconds)
    }

    /// Fingers down together, each moved in a straight line from its start to its end (the app's points) over
    /// `seconds`, then lifted.
    private func fingers(_ paths: [(CGPoint, CGPoint)], seconds: Double = 0.9) throws {
        guard let pathType = NSClassFromString("XCPointerEventPath"), let recordType = NSClassFromString("XCSynthesizedEventRecord") else {
            throw XCTSkip("XCTest has no event paths here")
        }
        typealias StartPath = @convention(c) (AnyObject, Selector, CGPoint, Double) -> AnyObject
        typealias MovePath = @convention(c) (AnyObject, Selector, CGPoint, Double) -> Void
        typealias LiftPath = @convention(c) (AnyObject, Selector, Double) -> Void
        typealias StartRecord = @convention(c) (AnyObject, Selector, NSString, Int) -> AnyObject
        typealias AddPath = @convention(c) (AnyObject, Selector, AnyObject) -> Void
        typealias Synthesize = @convention(c) (AnyObject, Selector, UnsafeMutablePointer<NSError?>?) -> Bool
        func call<F>(_ target: AnyObject, _ name: String, as: F.Type) throws -> (F, Selector) {
            let sel = NSSelectorFromString(name)
            guard target.responds(to: sel), let imp = target.method(for: sel) else { throw XCTSkip("XCTest has no \(name)") }
            return (unsafeBitCast(imp, to: F.self), sel)
        }
        func alloc(_ type: AnyClass) -> AnyObject { (type as! NSObject.Type).perform(NSSelectorFromString("alloc")).takeUnretainedValue() }
        // the paths are the device's upright points whatever orientation the record is given (sideways, a point at
        // the app's (x, y) is at the upright screen's (height - y, x) turned left, (y, width - x) turned right)
        let screen = XCUIApplication().windows.firstMatch.frame.size
        func upright(_ p: CGPoint) -> CGPoint {
            switch XCUIDevice.shared.orientation {
            case .landscapeLeft: CGPoint(x: screen.height - p.y, y: p.x)
            case .landscapeRight: CGPoint(x: p.y, y: screen.width - p.x)
            default: p
            }
        }
        let record = alloc(recordType)
        let (startRecord, s1) = try call(record, "initWithName:interfaceOrientation:", as: StartRecord.self)
        let made = startRecord(record, s1, "fingers" as NSString, 1)
        let steps = 12
        for (from, to) in paths {
            let path = alloc(pathType)
            let (start, s2) = try call(path, "initForTouchAtPoint:offset:", as: StartPath.self)
            let p = start(path, s2, upright(from), 0)
            let (move, s3) = try call(p, "moveToPoint:atOffset:", as: MovePath.self)
            for i in 1...steps {
                let f = Double(i) / Double(steps)
                move(p, s3, upright(CGPoint(x: from.x + (to.x - from.x) * f, y: from.y + (to.y - from.y) * f)), 0.15 + seconds * f)
            }
            let (lift, s4) = try call(p, "liftUpAtOffset:", as: LiftPath.self)
            lift(p, s4, 0.15 + seconds + 0.3)
            let (add, s5) = try call(made, "addPointerEventPath:", as: AddPath.self)
            add(made, s5, p)
        }
        let (synthesize, s6) = try call(made, "synthesizeWithError:", as: Synthesize.self)
        var error: NSError?
        XCTAssertTrue(synthesize(made, s6, &error), "two fingers: \(error?.localizedDescription ?? "")")
    }

    @MainActor
    func testIPhoneStack() throws {
        guard UIDevice.current.userInterfaceIdiom == .phone else { throw XCTSkip("the iPhone's") }
        try setLayout(#"{"split": {"axis": "AXIS_H", "children": [\#(Self.channel1), \#(Self.channel2)]}}"#)
        let app = try launch()
        let pill = app.buttons["pane-chip-1"]
        XCTAssertTrue(pill.waitForExistence(timeout: 15), "the strip's pills, Home's first")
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

        // cairn opens its session beside ch_2 while you're on Today: it waits behind a dot on its pill
        try setLayout(#"{"split": {"axis": "AXIS_H", "children": [\#(Self.channel1), \#(Self.channel2), \#(Self.terminal)]}}"#)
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

    /// "+" › New pane (James, channel 7235 [7239]): the Board's "+" lists what a pane can be, and picking one
    /// brings the stack up on it, beside the panes there were.
    /// The iPhone's stack (James, 12433 [12440]): a hold and a drag on the pane in front opens the ring, and a kind let go
    /// on opens a pane of it, in front; two fingers pinching in close it.
    /// Typing stays with the pane in front: a pane you leave with its keyboard up stays drawn behind the next (MB-1177),
    /// hidden, so it lets go of the keyboard; letters never land in its box, and its draft is there when you come back.
    /// The board needs channels ch_1 and ch_2.
    @MainActor
    func testIPhoneTypingStaysWithThePaneInFront() throws {
        guard UIDevice.current.userInterfaceIdiom == .phone else { throw XCTSkip("the iPhone's") }
        try setLayout(#"{"split": {"axis": "AXIS_H", "children": [\#(Self.channel1), \#(Self.channel2)]}}"#)
        let app = try launch()
        XCTAssertTrue(app.buttons["pane-chip-2"].waitForExistence(timeout: 15))
        app.buttons["pane-chip-1"].tap()
        // the front pane's reply box: the panes behind are hidden from the accessibility tree
        let box = app.descendants(matching: .any)["composer"].firstMatch
        XCTAssertTrue(box.waitForExistence(timeout: 10))
        box.coordinate(withNormalizedOffset: CGVector(dx: 0.98, dy: 0.95)).tap()      // the cursor at its end
        sleep(1)
        let kept = (box.value as? String).map { $0 == box.placeholderValue ? 0 : $0.count } ?? 0
        if kept > 0 { box.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: kept)) }   // a kept draft
        box.typeText("abc")
        shot(app, "typing-1-first-pane")
        app.buttons["pane-chip-2"].tap()
        sleep(2)
        XCTAssertEqual(front(app, of: 2), 2)
        XCTAssertFalse(app.keyboards.firstMatch.exists, "the keyboard went down with the pane it typed in")
        if app.keyboards.firstMatch.exists { app.typeText("xyz") }       // where would these go?
        shot(app, "typing-2-second-pane")
        app.buttons["pane-chip-1"].tap()
        sleep(2)
        XCTAssertEqual(front(app, of: 2), 1)
        XCTAssertTrue(box.waitForExistence(timeout: 5))
        XCTAssertEqual(box.value as? String, "abc", "the first pane's draft, and nothing typed while it was behind")
        XCTAssertFalse(box.value(forKey: "hasKeyboardFocus") as? Bool ?? false, "it let go of the keyboard")
    }

    @MainActor
    func testIPhonePaneGestures() throws {
        guard UIDevice.current.userInterfaceIdiom == .phone else { throw XCTSkip("the iPhone's") }
        try setLayout(#"{"split": {"axis": "AXIS_H", "children": [\#(Self.channel1), \#(Self.channel2)]}}"#)
        let app = try launch()
        let pill = app.buttons["pane-chip-1"]
        XCTAssertTrue(pill.waitForExistence(timeout: 15))
        pill.tap()
        let stack = app.descendants(matching: .any)["pane-stack"].firstMatch
        XCTAssertTrue(stack.waitForExistence(timeout: 5))
        sleep(2)
        // the ring's four (no Channel on the iPhone): Project, Inbox, Terminal, Rota; right is Inbox
        let start = stack.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.4))
        start.press(forDuration: 0.4, thenDragTo: start.withOffset(CGVector(dx: 85, dy: 0)),
                    withVelocity: XCUIGestureVelocity(250), thenHoldForDuration: 0.6)
        XCTAssertTrue(app.buttons["pane-chip-3"].waitForExistence(timeout: 5), "a third pane")
        sleep(1)
        XCTAssertEqual(front(app, of: 3), 2, "the new pane, in front, after the one held")
        XCTAssertTrue(app.buttons["pane-chip-2"].label.contains("Inbox"))
        shot(app, "iphone-gestures-1-ring")
        let f = stack.frame
        try fingers([(CGPoint(x: f.midX, y: f.midY - 140), CGPoint(x: f.midX, y: f.midY - 35)),
                     (CGPoint(x: f.midX, y: f.midY + 140), CGPoint(x: f.midX, y: f.midY + 35))], seconds: 0.8)
        sleep(1)
        XCTAssertFalse(app.buttons["pane-chip-3"].exists, "pinched closed: two panes again")
        shot(app, "iphone-gestures-2-pinched")
    }

    @MainActor
    func testIPhoneNewPaneFromPlus() throws {
        guard UIDevice.current.userInterfaceIdiom == .phone else { throw XCTSkip("the iPhone's") }
        try setLayout(Self.channel1)
        let app = try launch()
        let board = app.tabBars.buttons["Home"]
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
        XCTAssertFalse(app.buttons["Channel"].exists, "no empty channel pane on the iPhone")
        shot(app, "new-pane-2-kinds")
        project.tap()
        XCTAssertTrue(app.descendants(matching: .any)["pane-stack"].waitForExistence(timeout: 5), "the stack comes up on it")
        XCTAssertTrue(app.buttons["pane-chip-2"].waitForExistence(timeout: 5), "beside the channel pane")
        sleep(2)
        shot(app, "new-pane-3-stack")
    }

    /// The Board and the panes as cards (James, channel 7235 [7239]): a right-edge swipe from the tabs pulls
    /// the focused pane in, then the next; one that's let go early springs back; the last pane stretches;
    /// left-edge swipes go back to the first pane and the tabs; a flick goes on; a chip jumps. Paced for a
    /// screen recording. The board needs channels ch_1 and ch_2.
    @MainActor
    func testIPhoneCards() throws {
        guard UIDevice.current.userInterfaceIdiom == .phone else { throw XCTSkip("the iPhone's") }
        try setLayout(#"{"split": {"axis": "AXIS_H", "children": [\#(Self.channel1), {"pane": {"kind": "channel", "channel": "ch_2"}}, {"pane": {"kind": "inbox"}}]}}"#)
        let app = try launch()
        let board = app.tabBars.buttons["Home"]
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
        XCTAssertNil(front(app, of: 3), "the tab goes back to Home")
        app.buttons["pane-chip-2"].tap()
        sleep(1)
        XCTAssertEqual(front(app, of: 3), 2)
        app.tabBars.buttons["Inbox"].firstMatch.tap()          // another tab: its Board, at once
        sleep(1)
        XCTAssertNil(front(app, of: 3), "another tab goes to the tabs on that one")
        XCTAssertTrue(app.buttons["pane-chip-0"].label.contains("Inbox"), "the tabs' pill says which")
        shot(app, "cards-6-inbox-tab")
    }

    /// What the cards leave alone: a swipe across the middle of a pane is the pane's (no paging), and while
    /// a pane has a screen pushed its left edge is iOS's back swipe; with nothing pushed it's the cards' again.
    @MainActor
    func testIPhoneCardsLeaveSwipesAndBackToPanes() throws {
        guard UIDevice.current.userInterfaceIdiom == .phone else { throw XCTSkip("the iPhone's") }
        try setLayout(#"{"split": {"axis": "AXIS_H", "children": [\#(Self.channel1), {"pane": {"kind": "channel", "channel": "ch_2"}}]}}"#)
        let app = try launch()
        XCTAssertTrue(app.buttons["pane-chip-2"].waitForExistence(timeout: 15))
        sleep(1)

        app.tabBars.buttons["Home"].firstMatch.tap()          // the tabs' own back swipe works under the cards
        // the channel's row, not a pane's chip whose channel's title has the word ("Pane 1: General topic 1")
        let row = app.buttons["channel-1"].firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 5))
        row.tap()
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
        XCTAssertTrue(post.waitForExistence(timeout: 10), "the channel's post")
        let author = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "James Briggs")).firstMatch
        XCTAssertTrue(author.waitForExistence(timeout: 5))
        author.tap()                                           // their profile, pushed in the pane
        let about = app.staticTexts["About"]
        XCTAssertTrue(about.waitForExistence(timeout: 5), "the profile is pushed")
        shot(app, "cards-back-1-pushed")
        edgeSwipe(app, fromRight: false, 0.6)
        sleep(2)
        XCTAssertEqual(front(app, of: 2), 1, "the left edge popped the profile, not the card")
        XCTAssertFalse(about.exists, "back on the channel")
        shot(app, "cards-back-2-popped")
        edgeSwipe(app, fromRight: false, 0.6)
        sleep(1)
        XCTAssertNil(front(app, of: 2), "nothing pushed: the left edge goes back to the tabs")
    }
}
