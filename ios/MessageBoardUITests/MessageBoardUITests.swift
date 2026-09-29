import XCTest

/// Drives the app against a running dailies server. Run with
///   TEST_RUNNER_DAILIES_SERVER=http://localhost:8799 TEST_RUNNER_DAILIES_TOKEN=dl_... \
///   xcodebuild test -scheme Dailies -destination 'platform=iOS Simulator,name=iPhone 17 Pro'
/// Optional: TEST_RUNNER_DAILIES_VIDEO / _MODEL / _IMAGE asset ids.
final class MessageBoardUITests: XCTestCase {
    private var env: [String: String] { ProcessInfo.processInfo.environment }

    private func launch(_ extra: [String] = []) throws -> XCUIApplication {
        guard let server = env["DAILIES_SERVER"], let token = env["DAILIES_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_DAILIES_SERVER and TEST_RUNNER_DAILIES_TOKEN")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token] + extra
        app.launch()
        return app
    }

    private func shot(_ app: XCUIApplication, _ name: String) {
        let a = XCTAttachment(screenshot: app.screenshot())
        a.name = name
        a.lifetime = .keepAlways
        add(a)
    }

    func testFeedOpensAsset() throws {
        let app = try launch(["-DailiesTab", "dailies"])
        let first = app.scrollViews.firstMatch.buttons.element(boundBy: 0)
        XCTAssertTrue(app.staticTexts["Dailies"].waitForExistence(timeout: 10))
        shot(app, "feed")
        if first.waitForExistence(timeout: 5) { first.tap() }
        XCTAssertTrue(app.staticTexts["Notes"].waitForExistence(timeout: 10))
        shot(app, "feed-detail")
    }

    func testAddNoteOnVideo() throws {
        let id = env["DAILIES_VIDEO"] ?? "7"
        let app = try launch(["-DailiesAsset", id])
        let field = app.textFields["note-field"]
        XCTAssertTrue(field.waitForExistence(timeout: 10))
        field.tap()
        let text = "UI test note \(Int(Date().timeIntervalSince1970) % 10000)"
        field.typeText(text)
        app.buttons["note-add"].tap()
        XCTAssertTrue(app.staticTexts[text].waitForExistence(timeout: 10))
        shot(app, "video-note-added")
    }

    func testPinNoteOnImage() throws {
        let id = env["DAILIES_IMAGE"] ?? "2"
        let app = try launch(["-DailiesAsset", id])
        let pin = app.descendants(matching: .any)["pin-toggle"]
        XCTAssertTrue(pin.waitForExistence(timeout: 10))
        pin.tap()
        let image = app.descendants(matching: .any)["pinned-image"]
        XCTAssertTrue(image.waitForExistence(timeout: 5))
        image.coordinate(withNormalizedOffset: CGVector(dx: 0.8, dy: 0.8)).tap()
        let field = app.textFields["note-field"]
        field.tap()
        field.typeText("Pinned from UI test")
        app.buttons["note-add"].tap()
        XCTAssertTrue(app.staticTexts["Pinned from UI test"].waitForExistence(timeout: 10))
        shot(app, "image-pin-added")
    }

    func testModelRotates() throws {
        let id = env["DAILIES_MODEL"] ?? "6"
        let app = try launch(["-DailiesAsset", id])
        let rotate = app.buttons["rotate-3d"]
        XCTAssertTrue(rotate.waitForExistence(timeout: 10))
        rotate.tap()
        XCTAssertTrue(app.buttons["reload-3d"].waitForExistence(timeout: 20))
        sleep(2)
        shot(app, "model-scenekit")
    }

    func testBoardPostAndReact() throws {
        let app = try launch()
        XCTAssertTrue(app.staticTexts["general"].waitForExistence(timeout: 10))
        shot(app, "board")
        app.staticTexts["general"].tap()
        let composer = app.textFields["composer"]
        XCTAssertTrue(composer.waitForExistence(timeout: 10))
        composer.tap()
        let text = "UI test hello \(Int(Date().timeIntervalSince1970) % 10000)"
        composer.typeText(text)
        app.buttons["send"].tap()
        let posted = app.staticTexts[text]
        XCTAssertTrue(posted.waitForExistence(timeout: 10))
        posted.press(forDuration: 1.0)
        let thumbs = app.buttons["👍"].firstMatch
        XCTAssertTrue(thumbs.waitForExistence(timeout: 5))
        sleep(1)   // let the context menu finish animating in
        thumbs.tap()
        XCTAssertTrue(app.buttons.matching(NSPredicate(format: "label BEGINSWITH '👍 1'")).firstMatch
            .waitForExistence(timeout: 10))
        shot(app, "channel-posted")
    }

    func testMacTabQueuesRender() throws {
        let app = try launch(["-DailiesTab", "mac"])
        let render = app.buttons["Render a preview"]
        XCTAssertTrue(render.waitForExistence(timeout: 10))
        render.tap()
        XCTAssertTrue(app.staticTexts["Render current timeline"].waitForExistence(timeout: 10))
        shot(app, "mac-render-queued")
        app.swipeUp()
        app.buttons["Files on the Mac"].tap()
        XCTAssertTrue(app.navigationBars["Files on the Mac"].waitForExistence(timeout: 10))
        shot(app, "mac-files")
    }
}
