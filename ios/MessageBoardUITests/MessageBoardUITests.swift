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

    /// Swipes up until the element is on screen (lists only build visible rows).
    private func scroll(_ app: XCUIApplication, to element: XCUIElement, swipes: Int = 6) -> Bool {
        for _ in 0..<swipes {
            if element.waitForExistence(timeout: 2), element.isHittable { return true }
            app.swipeUp()
        }
        return element.exists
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

    func testNoteMentionsAgentAndLinks() throws {
        let id = env["DAILIES_IMAGE"] ?? "2"
        let app = try launch(["-DailiesAsset", id])
        let field = app.textFields["note-field"]
        XCTAssertTrue(field.waitForExistence(timeout: 10))
        field.tap()
        field.typeText("@sc")
        let chip = app.buttons["mention-scene"]
        XCTAssertTrue(chip.waitForExistence(timeout: 5))
        shot(app, "note-mention-suggestions")
        chip.tap()
        field.typeText("is the window light too blue here?")
        app.buttons["note-add"].tap()
        let discussion = app.buttons["Discussion"].firstMatch
        XCTAssertTrue(discussion.waitForExistence(timeout: 10))
        shot(app, "note-posted-to-board")
        discussion.tap()
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label CONTAINS 'window light'")).firstMatch
            .waitForExistence(timeout: 10))
        shot(app, "note-thread")
        app.navigationBars.buttons.element(boundBy: 0).tap()
        app.navigationBars.buttons.element(boundBy: 1).tap()   // ⋯ menu
        let copy = app.buttons["copy-link"]
        XCTAssertTrue(copy.waitForExistence(timeout: 5))
        copy.tap()
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label BEGINSWITH 'Link copied'")).firstMatch
            .waitForExistence(timeout: 3))
        shot(app, "link-copied")
    }

    /// Posts a message with a file link to #general, then taps the link.
    func testAssetLinkInMessageOpensFile() throws {
        let server = env["DAILIES_SERVER"]!, token = env["DAILIES_TOKEN"]!
        let asset = env["DAILIES_IMAGE"] ?? "2"
        var req = URLRequest(url: URL(string: server + "/api/channels/1/messages")!)
        req.httpMethod = "POST"
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try JSONSerialization.data(withJSONObject: ["body": "Look at messageboard://asset/\(asset) please"])
        let posted = expectation(description: "posted")
        URLSession.shared.dataTask(with: req) { _, _, _ in posted.fulfill() }.resume()
        wait(for: [posted], timeout: 10)
        let app = try launch()
        XCTAssertTrue(app.staticTexts["general"].waitForExistence(timeout: 10))
        app.staticTexts["general"].tap()
        let link = app.links.containing(NSPredicate(format: "label CONTAINS '↗'")).firstMatch
        XCTAssertTrue(link.waitForExistence(timeout: 10))
        shot(app, "link-in-message")
        link.tap()
        XCTAssertTrue(app.staticTexts["Notes"].waitForExistence(timeout: 10))
        shot(app, "link-opened-asset")
    }

    /// DAILIES_MOVED_SERVER is `mb serve --moved-to <DAILIES_SERVER>`: the app should follow with its token.
    func testFollowsTheBoardWhenItMoves() throws {
        guard let old = env["DAILIES_MOVED_SERVER"], let token = env["DAILIES_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_DAILIES_MOVED_SERVER")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-DailiesServer", old, "-DailiesToken", token]
        app.launch()
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label BEGINSWITH 'Moved to'")).firstMatch
            .waitForExistence(timeout: 15))
        shot(app, "followed-move")
        XCTAssertTrue(app.staticTexts["general"].waitForExistence(timeout: 10))
    }

    /// Live updates: a message posted by someone else shows up without waiting for a poll.
    /// Needs DAILIES_OTHER_TOKEN (another member's token on the same server).
    func testNewMessageAppearsLive() throws {
        guard let other = env["DAILIES_OTHER_TOKEN"], let server = env["DAILIES_SERVER"] else {
            throw XCTSkip("set TEST_RUNNER_DAILIES_OTHER_TOKEN")
        }
        let app = try launch()
        XCTAssertTrue(app.staticTexts["general"].waitForExistence(timeout: 10))
        app.staticTexts["general"].tap()
        XCTAssertTrue(app.textFields["composer"].waitForExistence(timeout: 10))
        sleep(2)   // let the first long poll settle
        let text = "live \(Int(Date().timeIntervalSince1970) % 100000)"
        var req = URLRequest(url: URL(string: server + "/api/channels/1/messages")!)
        req.httpMethod = "POST"
        req.setValue("Bearer \(other)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try JSONSerialization.data(withJSONObject: ["body": text])
        let done = expectation(description: "posted")
        URLSession.shared.dataTask(with: req) { _, _, _ in done.fulfill() }.resume()
        wait(for: [done], timeout: 10)
        let posted = Date()
        XCTAssertTrue(app.staticTexts[text].waitForExistence(timeout: 3), "didn't appear within 3 s")
        print(String(format: "LIVE-LATENCY %.2fs", Date().timeIntervalSince(posted)))
        shot(app, "live-message")
    }

    /// The saved server can't be reached at all: the app tries MBFallbackServer with the same token.
    /// Needs DAILIES_FALLBACK_TOKEN: a token the fallback server (Info.plist) accepts.
    func testFallsBackWhenTheServerIsUnreachable() throws {
        guard let token = env["DAILIES_FALLBACK_TOKEN"] else { throw XCTSkip("set TEST_RUNNER_DAILIES_FALLBACK_TOKEN") }
        let app = XCUIApplication()
        app.launchArguments = ["-DailiesServer", "http://no-such-mac.local:8787", "-DailiesToken", token]
        app.launch()
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label BEGINSWITH 'Moved to'")).firstMatch
            .waitForExistence(timeout: 30))
        shot(app, "fallback")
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
        sleep(2)   // let the scroll to the new message and the live refresh settle
        let thumbs = app.buttons["👍"].firstMatch
        for _ in 0..<2 where !thumbs.exists {
            posted.press(forDuration: 1.0)
            _ = thumbs.waitForExistence(timeout: 4)
        }
        XCTAssertTrue(thumbs.exists)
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
        XCTAssertTrue(scroll(app, to: app.staticTexts["Render current timeline"]))
        shot(app, "mac-render-queued")
        let files = app.buttons["Files on the Mac"]
        XCTAssertTrue(scroll(app, to: files))
        files.tap()
        XCTAssertTrue(app.navigationBars["Files on the Mac"].waitForExistence(timeout: 10))
        shot(app, "mac-files")
    }
}
