import XCTest

/// A terminal opened from the app against a board whose machine takes terminals (MB-265): a shell that
/// takes typing and the key bar's keys, Hide leaving it open under the banner, and End. Needs a core
/// with the stream on and a node on it (a test board, or docs/dev/apps.md's fake one):
///   TEST_RUNNER_DAILIES_SERVER=http://127.0.0.1:8831 TEST_RUNNER_DAILIES_TOKEN=mb_… \
///   TEST_RUNNER_DAILIES_TERMINAL_MACHINE=studio xcodebuild test … -only-testing:MessageBoardUITests/TerminalUITests
final class TerminalUITests: XCTestCase {
    func testAShellTakesTypingAndTheKeyBar() throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["DAILIES_SERVER"], let token = env["DAILIES_TOKEN"], let machine = env["DAILIES_TERMINAL_MACHINE"] else {
            throw XCTSkip("set TEST_RUNNER_DAILIES_SERVER, _TOKEN and _TERMINAL_MACHINE")
        }
        setSidebarItems(testedTabs, server: server, token: token)      // the tab it opens on is one of them
        resetLayout(server: server, token: token)
        let app = XCUIApplication()
        app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token, "-DailiesTab", "mac",
                               "-MBTerminal", "shell \(machine)"]
        app.launch()

        // a machine this device hasn't sealed to before: its key is checked against the machine's screen first (MB-274)
        if app.buttons["They match: Trust"].waitForExistence(timeout: 15) { app.buttons["They match: Trust"].tap() }
        // End is in the sheet's ⋯ menu, and on the banner while the sheet is away (MB-265)
        XCTAssertTrue(app.buttons["terminal-more"].waitForExistence(timeout: 30), "the terminal opens, with its menu")
        XCTAssertTrue(app.buttons["key-tab"].waitForExistence(timeout: 10), "a shell has the keys, so the key bar shows")
        if app.buttons["Continue"].waitForExistence(timeout: 3) { app.buttons["Continue"].tap() }   // the keyboard's first-run tip
        app.typeText("echo typed\n")
        app.buttons["key-up"].tap()                                  // the line again, from the shell's history
        app.typeText("\n")
        attach(app, "shell")

        app.buttons["terminal-hide"].tap()
        XCTAssertTrue(app.buttons["terminal-show"].waitForExistence(timeout: 5), "hidden, it's still open under the banner")
        attach(app, "banner")
        XCTAssertTrue(app.buttons["terminal-end"].exists, "the banner has End")
        app.buttons["terminal-show"].tap()
        XCTAssertTrue(app.buttons["terminal-more"].waitForExistence(timeout: 5))
        app.buttons["terminal-more"].tap()
        XCTAssertTrue(app.buttons["End"].waitForExistence(timeout: 5), "End, in the sheet's menu")
        app.buttons["End"].tap()
        XCTAssertTrue(app.buttons["terminal-reopen"].waitForExistence(timeout: 10), "closed: Open again")
        attach(app, "closed")
    }

    private func attach(_ app: XCUIApplication, _ name: String) {
        let shot = XCTAttachment(screenshot: app.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
    }
}
