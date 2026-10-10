import XCTest

/// The iPad's tiles and the iPhone's stack (MB-290, MB-342) in the real app, against a throwaway board
/// whose layout the test sets: screenshots of each step, for review. The board needs threads thr_1 and
/// thr_5 (any titles):
///   TEST_RUNNER_DAILIES_SERVER=http://127.0.0.1:8871 TEST_RUNNER_DAILIES_TOKEN=mb_… \
///   xcodebuild test … -only-testing:MessageBoardUITests/PanesUITests
final class PanesUITests: XCTestCase {
    private let env = ProcessInfo.processInfo.environment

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

    private static let thread1 = #"{"pane": {"kind": "thread", "thread": "thr_1"}}"#
    private static let thread5 = #"{"pane": {"kind": "thread", "thread": "thr_5"}}"#
    private static let terminal = #"{"pane": {"kind": "terminal", "opened_by": "cairn", "terminal": {"kind": "session", "handle": "cairn", "machine": "mac-m4"}}}"#

    @MainActor
    func testIPadTiles() throws {
        guard UIDevice.current.userInterfaceIdiom == .pad else { throw XCTSkip("the iPad's") }
        XCUIDevice.shared.orientation = .landscapeLeft
        try setLayout(#"{"split": "h", "ratio": 0.55, "children": [\#(Self.thread1), {"split": "v", "children": [\#(Self.thread5), \#(Self.terminal)]}]}"#)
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
        try setLayout(#"{"split": "h", "children": [\#(Self.thread1), \#(Self.thread5)]}"#)
        let app = try launch()
        let button = app.buttons["panes-button"]
        XCTAssertTrue(button.waitForExistence(timeout: 15))
        shot(app, "iphone-1-today")
        button.tap()
        XCTAssertTrue(app.descendants(matching: .any)["pane-stack"].waitForExistence(timeout: 5))
        sleep(2)
        shot(app, "iphone-2-stack")
        app.swipeLeft()
        sleep(1)
        shot(app, "iphone-3-swiped")
        app.buttons["pane-stack-close"].tap()
        sleep(1)

        // cairn opens its session beside thr_5 while you're on Today: it waits behind a badge
        try setLayout(#"{"split": "h", "children": [\#(Self.thread1), \#(Self.thread5), \#(Self.terminal)]}"#)
        let badge = app.buttons["Panes, 1 new"]
        XCTAssertTrue(badge.waitForExistence(timeout: 15), "the agent's pane waits behind a badge")
        sleep(1)
        shot(app, "iphone-4-badge")
        badge.tap()
        sleep(2)
        shot(app, "iphone-5-waiting-dot")
        app.buttons["pane-chip-3"].tap()
        sleep(2)
        shot(app, "iphone-6-agent-pane")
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
}
