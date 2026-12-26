import XCTest

/// Sign in with Pointman on the simulator, against the stand-in (ios/Tools/signin-standin.py), a screenshot at each
/// step. The app must start signed out, with nothing kept: `xcrun simctl uninstall <sim> ai.pointman.ios` and
/// `xcrun simctl keychain <sim> reset` first. Run with
///   TEST_RUNNER_SIGNIN_STANDIN=http://127.0.0.1:8931 xcodebuild test … -only-testing:MessageBoardUITests/SignInUITests
/// with the stand-in's --auto-continue set, as a UI test can't tap inside the web sheet.
final class SignInUITests: XCTestCase {
    private var standIn: String? { ProcessInfo.processInfo.environment["SIGNIN_STANDIN"] }

    override func setUp() {
        super.setUp()
        continueAfterFailure = false
        XCUIDevice.shared.orientation = .portrait
    }

    private func shot(_ name: String) {
        let a = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        a.name = name
        a.lifetime = .keepAlways
        add(a)
    }

    private func launch(_ standIn: String) -> XCUIApplication {
        let app = XCUIApplication()
        app.launchArguments = ["-MBAuthClientID", "client_standin", "-MBAuthURL", standIn, "-MBAccountsURL", standIn]
        app.launch()
        return app
    }

    /// Sign in → the system's "wants to use … to sign in" → AuthKit's page → Choose a Workspace → in, and then
    /// Settings' Switch Workspace, which needs no web page.
    func testSignInWithPointman() throws {
        guard let standIn else { throw XCTSkip("set TEST_RUNNER_SIGNIN_STANDIN") }
        let app = launch(standIn)
        let signIn = app.buttons["sign-in-pointman"]
        XCTAssertTrue(signIn.waitForExistence(timeout: 20), "the first screen has Sign in with Pointman")
        shot("1-first-screen")

        signIn.tap()
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        let go = springboard.buttons["Continue"]
        if go.waitForExistence(timeout: 10) {
            shot("2-system-asks")
            go.tap()
        }
        sleep(2)
        shot("3-authkit-page")

        let picker = app.navigationBars["Choose a Workspace"]
        XCTAssertTrue(picker.waitForExistence(timeout: 20), "several workspaces: the picker")
        sleep(1)
        shot("4-choose-a-workspace")

        app.buttons["workspace-james"].tap()
        XCTAssertTrue(app.tabBars.firstMatch.waitForExistence(timeout: 20), "signed in: the board's tabs")
        sleep(3)
        shot("5-signed-in")

        app.open(URL(string: "pointman://settings/account")!)
        let row = app.buttons["settings-switch-workspace"]
        XCTAssertTrue(row.waitForExistence(timeout: 10), "Settings › Account & devices offers Switch Workspace")
        shot("6-settings-account")
        row.tap()
        XCTAssertTrue(app.buttons["workspace-example"].waitForExistence(timeout: 15), "the kept session lists them again, no web page")
        sleep(1)
        shot("7-switch-workspace")
    }

    /// In no workspace and not invited (stand-in run with --workspaces ""): it says so, with Use Another Account.
    func testNotInvited() throws {
        guard let standIn else { throw XCTSkip("set TEST_RUNNER_SIGNIN_STANDIN") }
        let app = launch(standIn)
        let signIn = app.buttons["sign-in-pointman"]
        XCTAssertTrue(signIn.waitForExistence(timeout: 20))
        signIn.tap()
        let go = XCUIApplication(bundleIdentifier: "com.apple.springboard").buttons["Continue"]
        if go.waitForExistence(timeout: 10) { go.tap() }
        let problem = app.staticTexts["sign-in-problem"]
        XCTAssertTrue(problem.waitForExistence(timeout: 20))
        XCTAssertTrue(problem.label.contains("invite-only"), problem.label)
        shot("8-not-invited")
    }

    /// The console's Open for a workspace this account isn't in (pointman://workspace/<name>; stand-in run with
    /// --workspaces james,example): signed out, the link starts Sign in with Pointman itself, and the picker says so.
    func testAWorkspaceLinkYoureNotIn() throws {
        guard let standIn else { throw XCTSkip("set TEST_RUNNER_SIGNIN_STANDIN") }
        let app = launch(standIn)
        XCTAssertTrue(app.buttons["sign-in-pointman"].waitForExistence(timeout: 20))
        app.open(URL(string: "pointman://workspace/harbour")!)
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        let open = springboard.buttons["Open"]                    // the system's "Open in “Pointman”?"
        if open.waitForExistence(timeout: 5) { open.tap() }
        let go = springboard.buttons["Continue"]
        if go.waitForExistence(timeout: 10) {
            shot("9-link-system-asks")
            go.tap()
        }
        let problem = app.staticTexts["sign-in-problem"]
        XCTAssertTrue(problem.waitForExistence(timeout: 20), "no Sign in tap: the link started it")
        XCTAssertTrue(problem.label.contains("isn't in harbour"), problem.label)
        XCTAssertTrue(app.buttons["workspace-james"].exists, "the picker, with the workspaces you're in")
        sleep(1)
        shot("10-link-not-in")
    }
}

/// A form verb typed in a reply box (EXT-271), against a board whose browser extension has its login form:
///   TEST_RUNNER_DAILIES_SERVER, TEST_RUNNER_DAILIES_TOKEN and TEST_RUNNER_DAILIES_FORM_CHANNEL (a channel's number)
final class FormVerbUITests: XCTestCase {
    /// `/browser add youtube-studio`, then Send: the form opens with that label, and nothing's left in the box.
    func testAFormVerbTakesItsLabelFromTheBox() throws {
        let (app, box) = try open()
        box.typeText("/browser add youtube-studio")
        shot(app, "1-typed")
        let label = app.textFields["credential-label"].firstMatch
        XCTAssertFalse(label.waitForExistence(timeout: 2), "the form waits for Send")
        app.buttons["send"].firstMatch.tap()
        XCTAssertTrue(label.waitForExistence(timeout: 10), "the form opened")
        shot(app, "2-form")
        XCTAssertEqual(label.value as? String, "youtube-studio")
        let page = app.textFields["sign-in-page"].firstMatch
        XCTAssertTrue(page.exists, "Sign in yourself asks for its page")
        page.tap()
        page.typeText("https://studio.youtube.com")
        shot(app, "3-page")
        XCTAssertTrue(app.buttons["sign-in-start"].firstMatch.isEnabled)
        app.buttons["sign-in-start"].firstMatch.tap()
        sleep(2)
        shot(app, "4-starting")
        app.buttons["secret-cancel"].firstMatch.tap()
        XCTAssertTrue(box.waitForExistence(timeout: 5))
        XCTAssertFalse(((box.value as? String) ?? "").contains("youtube"), "nothing's left in the box")
    }

    /// `/browser add` alone: the form asks for the label, and Sign in yourself without one says so.
    func testAFormVerbWithNoLabelSaysItNeedsOne() throws {
        let (app, box) = try open()
        box.typeText("/browser add ")
        app.buttons["send"].firstMatch.tap()
        let page = app.textFields["sign-in-page"].firstMatch
        XCTAssertTrue(page.waitForExistence(timeout: 10), "the form opened")
        page.tap()
        page.typeText("https://studio.youtube.com")
        app.buttons["sign-in-start"].firstMatch.tap()
        XCTAssertTrue(app.staticTexts["It needs a label, like work."].waitForExistence(timeout: 5))
        shot(app, "5-needs-label")
        let label = app.textFields["credential-label"].firstMatch
        app.typeText("work")                              // the cursor's in the label already
        XCTAssertEqual(label.value as? String, "work")
        XCTAssertFalse(app.staticTexts["It needs a label, like work."].exists, "gone once there's one")
        app.buttons["secret-cancel"].firstMatch.tap()
    }

    /// The board on the channel, the keys in its reply box.
    private func open() throws -> (XCUIApplication, XCUIElement) {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["DAILIES_SERVER"], let token = env["DAILIES_TOKEN"], let channel = env["DAILIES_FORM_CHANNEL"] else {
            throw XCTSkip("set TEST_RUNNER_DAILIES_SERVER, _TOKEN and _FORM_CHANNEL")
        }
        setSidebarItems(testedTabs, server: server, token: token)
        let app = XCUIApplication()
        app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token, "-DailiesTab", "board", "-DailiesChannel", channel]
        app.launch()
        let box = app.textFields["composer"].firstMatch
        XCTAssertTrue(box.waitForExistence(timeout: 20))
        sleep(3)                                          // the machines and their forms are in
        box.tap()
        if let left = box.value as? String, left != box.placeholderValue {      // a draft an earlier run left
            box.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: left.count))
        }
        return (app, box)
    }

    private func shot(_ app: XCUIApplication, _ name: String) {
        let a = XCTAttachment(screenshot: app.screenshot())
        a.name = name
        a.lifetime = .keepAlways
        add(a)
    }
}
