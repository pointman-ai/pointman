import XCTest

/// Mark Complete and Dismiss in the iPhone's Needs you (MB-616; James, channel 649 [18966]): a row's swipe shows both, a
/// long press opens the menu with both, and either takes the row off at once with an Undo toast; Undo brings it back.
/// With NEEDS_CALLS, the calls go too: a post's Mark Complete, a done record's Dismiss and a blocked one's, each gone
/// from core's lists once the Undo's run out. Against a local core with two posts asking you something and a blocked and a done record:
///   TEST_RUNNER_NEEDS_SERVER=http://127.0.0.1:8861 TEST_RUNNER_NEEDS_TOKEN=mb_… [TEST_RUNNER_NEEDS_CALLS=1] \
///   xcodebuild test-without-building … -only-testing:MessageBoardUITests/NeedsActionsUITests
/// testATapOnAWordOpensThePost (MB-982) wants an Asked of you row, a Needs you row and an Inbox row in one channel, whose words
/// hold @names and a web link, and what finds each: NEEDS_ROWS="can you read|pick for|the plan by", NEEDS_CHANNEL="Its title".
final class NeedsActionsUITests: XCTestCase {
    /// A tap on an @name or a link in a row's words opens the row's post, not the profile or the web page.
    func testATapOnAWordOpensThePost() throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["NEEDS_SERVER"], let token = env["NEEDS_TOKEN"], let rows = env["NEEDS_ROWS"], let channel = env["NEEDS_CHANNEL"] else {
            throw XCTSkip("set TEST_RUNNER_NEEDS_SERVER, _TOKEN, _ROWS and _CHANNEL")
        }
        let app = XCUIApplication()
        for words in rows.split(separator: "|").map(String.init) {
            let links = inboxRow(app, words, server, token).links.allElementsBoundByIndex.count
            XCTAssertGreaterThan(links, 1, "\(words): its words have links")
            for i in 0..<links {
                let link = inboxRow(app, words, server, token).links.element(boundBy: i), name = link.label, f = link.frame
                // a link over two lines: the end of its first
                let at = f.height > 30 ? CGPoint(x: f.maxX - 20, y: f.minY + 10) : CGPoint(x: f.midX, y: f.midY)
                app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: at.x, dy: at.y)).tap()
                XCTAssertTrue(app.navigationBars[channel].waitForExistence(timeout: 8), "\(words): a tap on \(name) at \(at) opens its post")
            }
        }
    }

    /// The same for a post's row on a profile and in Pinned. The first of NEEDS_ROWS is its words, NEEDS_PROFILE who wrote it; it's pinned.
    func testATapOnAWordOnAProfileOrInPinnedOpensThePost() throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["NEEDS_SERVER"], let token = env["NEEDS_TOKEN"], let words = env["NEEDS_ROWS"]?.split(separator: "|").first.map(String.init),
              let handle = env["NEEDS_PROFILE"], let channel = env["NEEDS_CHANNEL"] else {
            throw XCTSkip("set TEST_RUNNER_NEEDS_SERVER, _TOKEN, _ROWS, _PROFILE and _CHANNEL")
        }
        let app = XCUIApplication()
        func row(_ place: String) -> XCUIElement {
            app.terminate()
            app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token, "-DailiesTab", place == "pinned" ? "you" : "board"]
            app.launch()
            XCTAssertTrue(app.tabBars.firstMatch.waitForExistence(timeout: 20))
            Thread.sleep(forTimeInterval: 2)
            if place == "pinned" {
                let pinned = app.descendants(matching: .any).matching(identifier: "place-pinned").firstMatch
                for _ in 0..<4 where !pinned.isHittable { app.swipeUp(velocity: .slow) }
                pinned.tap()
            } else {
                app.open(URL(string: "pointman://member/\(handle)")!)
            }
            let row = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", words)).firstMatch
            _ = row.waitForExistence(timeout: 6)
            for _ in 0..<6 where !row.exists || row.frame.maxY > app.tabBars.firstMatch.frame.minY - 10 {
                app.swipeUp(velocity: .slow)
                Thread.sleep(forTimeInterval: 1)
            }
            XCTAssertTrue(row.exists, "\(place)'s row")
            return row
        }
        for place in ["profile", "pinned"] {
            let links = row(place).links.allElementsBoundByIndex.count
            XCTAssertGreaterThan(links, 1, "\(place): its words have links")
            for i in 0..<links {
                let link = row(place).links.element(boundBy: i), name = link.label, f = link.frame
                let at = f.height > 30 ? CGPoint(x: f.maxX - 20, y: f.minY + 10) : CGPoint(x: f.midX, y: f.midY)
                app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: at.x, dy: at.y)).tap()
                XCTAssertTrue(app.navigationBars[channel].waitForExistence(timeout: 8), "\(place): a tap on \(name) at \(at) opens its post")
            }
        }
    }

    /// The same for a Threads row, whose tap opens its thread. NEEDS_THREADS finds the rows: "what's left|the plan".
    func testATapOnAWordOfAThreadsRowOpensTheThread() throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["NEEDS_SERVER"], let token = env["NEEDS_TOKEN"], let rows = env["NEEDS_THREADS"] else {
            throw XCTSkip("set TEST_RUNNER_NEEDS_SERVER, _TOKEN and _THREADS")
        }
        let app = XCUIApplication()
        func row(_ words: String) -> XCUIElement {
            app.terminate()
            app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token, "-DailiesTab", "threads"]
            app.launch()
            let row = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'followed-' AND label CONTAINS %@", words)).firstMatch
            XCTAssertTrue(row.waitForExistence(timeout: 20), words)
            Thread.sleep(forTimeInterval: 4)
            return row
        }
        for words in rows.split(separator: "|").map(String.init) {
            let links = row(words).links.allElementsBoundByIndex.count
            XCTAssertGreaterThan(links, 0, "\(words): its words have links")
            for i in 0..<links {
                let link = row(words).links.element(boundBy: i), name = link.label, f = link.frame
                let at = f.height > 30 ? CGPoint(x: f.maxX - 20, y: f.minY + 10) : CGPoint(x: f.midX, y: f.midY)
                app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: at.x, dy: at.y)).tap()
                XCTAssertTrue(app.navigationBars.matching(NSPredicate(format: "identifier BEGINSWITH 'Thread ·'")).firstMatch.waitForExistence(timeout: 8),
                              "\(words): a tap on \(name) at \(at) opens the thread")
            }
        }
    }

    /// A tap between the label and the time, at the top of an Asked of you, a Needs you or an Inbox row, opens its post (MB-990).
    func testATapBesideTheLabelOpensThePost() throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["NEEDS_SERVER"], let token = env["NEEDS_TOKEN"], let rows = env["NEEDS_ROWS"], let channel = env["NEEDS_CHANNEL"] else {
            throw XCTSkip("set TEST_RUNNER_NEEDS_SERVER, _TOKEN, _ROWS and _CHANNEL")
        }
        let app = XCUIApplication()
        for words in rows.split(separator: "|").map(String.init) {
            let f = inboxRow(app, words, server, token).frame
            // its first line, right of the longest label and left of the time
            app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: f.minX + f.width * 0.73, dy: f.minY + 25)).tap()
            XCTAssertTrue(app.navigationBars[channel].waitForExistence(timeout: 8), "\(words): a tap beside its label opens its post")
        }
    }

    /// The Inbox's row with `words`, the app launched again on it.
    private func inboxRow(_ app: XCUIApplication, _ words: String, _ server: String, _ token: String) -> XCUIElement {
        app.terminate()
        app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token, "-DailiesTab", "inbox"]
        app.launch()
        let row = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", words)).firstMatch
        _ = row.waitForExistence(timeout: 10)
        Thread.sleep(forTimeInterval: 5)                             // the list comes in parts: each moves the ones under it
        for _ in 0..<5 where !row.exists || row.frame.maxY > app.tabBars.firstMatch.frame.minY - 10 {
            app.swipeUp(velocity: .slow)
            Thread.sleep(forTimeInterval: 2)
        }
        XCTAssertTrue(row.exists, words)
        return row
    }

    func testSwipeLongPressAndUndo() throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["NEEDS_SERVER"], let token = env["NEEDS_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_NEEDS_SERVER and TEST_RUNNER_NEEDS_TOKEN")
        }
        setSidebarItems(nil, server: server, token: token)             // the default: Today, Needs you, Extensions, Board
        resetLayout(server: server, token: token)
        let app = XCUIApplication()
        app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token, "-DailiesTab", "needsYou"]
        app.launch()
        let has = { (words: String) in app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", words)).firstMatch }
        let cell = { (words: String) in app.cells.containing(NSPredicate(format: "label CONTAINS %@", words)).firstMatch }

        XCTAssertTrue(has("Keep the old sidebar order").waitForExistence(timeout: 20), "the question")
        XCTAssertTrue(has("can I ship it tonight").exists, "the request")
        XCTAssertTrue(has("cargo build --release").exists, "the done build")
        XCTAssertTrue(has("rm -rf build/").exists, "the blocked session")
        shot(app, "needs-list")

        // a post's swipe: Complete (the full swipe) and Dismiss
        let question = cell("Keep the old sidebar order")
        question.swipeLeft()
        XCTAssertTrue(app.buttons["Complete"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["Dismiss"].exists)
        shot(app, "needs-swipe-post")
        question.swipeRight()                                           // closed again
        Thread.sleep(forTimeInterval: 0.6)

        // a blocked record's swipe has both too
        let blocked = cell("rm -rf build/")
        blocked.swipeLeft()
        XCTAssertTrue(app.buttons["Dismiss"].waitForExistence(timeout: 5), "a blocked record can be dismissed now")
        shot(app, "needs-swipe-record")
        blocked.swipeRight()
        Thread.sleep(forTimeInterval: 0.6)

        // a long press: the menu with both
        question.press(forDuration: 1.2)
        let menuDismiss = app.buttons["Dismiss"]
        XCTAssertTrue(app.buttons["Mark Complete"].waitForExistence(timeout: 5), "the menu's Mark Complete")
        XCTAssertTrue(menuDismiss.exists)
        shot(app, "needs-long-press")

        // Dismiss: off at once, "Dismissed" with Undo at the foot; Undo brings it back
        menuDismiss.tap()
        XCTAssertTrue(has("Keep the old sidebar order").waitForNonExistence(timeout: 3), "off at once")
        let undo = app.buttons["Undo"]
        XCTAssertTrue(undo.waitForExistence(timeout: 3), "the toast's Undo")
        XCTAssertTrue(has("Dismissed").exists)
        shot(app, "needs-undo")
        undo.tap()
        XCTAssertTrue(has("Keep the old sidebar order").waitForExistence(timeout: 3), "back with Undo")
        Thread.sleep(forTimeInterval: 6)
        XCTAssertTrue(needs(server, token, has: "Keep the old sidebar order"), "undone: core never heard")

        guard env["NEEDS_CALLS"] != nil else { return }
        // the calls: the question marked complete by its full swipe, the done build dismissed from its menu
        question.swipeLeft()
        XCTAssertTrue(app.buttons["Complete"].waitForExistence(timeout: 5))
        app.buttons["Complete"].tap()
        let build = cell("cargo build --release")
        XCTAssertTrue(build.waitForExistence(timeout: 5))
        build.press(forDuration: 1.2)
        XCTAssertTrue(app.buttons["Dismiss"].waitForExistence(timeout: 5))
        app.buttons["Dismiss"].tap()
        XCTAssertTrue(has("cargo build --release").waitForNonExistence(timeout: 3))
        // and the blocked session dismissed by its swipe: core's dismiss (release 45)
        blocked.swipeLeft()
        XCTAssertTrue(app.buttons["Dismiss"].waitForExistence(timeout: 5))
        app.buttons["Dismiss"].tap()
        XCTAssertTrue(has("rm -rf build/").waitForNonExistence(timeout: 3))
        let session = "mac-m4/sessions/configurate/permission"
        let end = Date().addingTimeInterval(15)
        while Date() < end, needs(server, token, has: "Keep the old sidebar order")
                || !Set(records(server, token)).isDisjoint(with: ["mac-m4/health/build", session]) {
            Thread.sleep(forTimeInterval: 0.5)
        }
        XCTAssertFalse(needs(server, token, has: "Keep the old sidebar order"), "core took the done")
        XCTAssertFalse(records(server, token).contains("mac-m4/health/build"), "core took the seen")
        XCTAssertFalse(records(server, token).contains(session), "core took the dismiss")
        XCTAssertTrue(has("can I ship it tonight").exists, "the rest stay")
        shot(app, "needs-after-calls")
    }

    /// Whether a post in your Needs you on core now says `words` in a text block (ListNeedsYou, as the app asks).
    private func needs(_ server: String, _ token: String, has words: String) -> Bool {
        get(server + "/v1/workspaces/ws_1/needsYou", token, "items")
            .flatMap { ($0["post"] as? [String: Any])?["blocks"] as? [[String: Any]] ?? [] }
            .compactMap { ($0["text"] as? [String: Any])?["markdown"] as? String }.contains { $0.contains(words) }
    }

    /// The ids of the records core lists for you now (ListNeedRecords).
    private func records(_ server: String, _ token: String) -> [String] {
        get(server + "/v1/workspaces/ws_1/needRecords", token, "needRecords").compactMap { $0["id"] as? String }
    }

    /// A list core answers, from its answer's `key`.
    private func get(_ url: String, _ token: String, _ key: String) -> [[String: Any]] {
        var req = URLRequest(url: URL(string: url)!)
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        var list: [[String: Any]] = []
        let got = expectation(description: url)
        URLSession.shared.dataTask(with: req) { data, _, _ in
            let answer = data.flatMap { try? JSONSerialization.jsonObject(with: $0) } as? [String: Any]
            list = answer?[key] as? [[String: Any]] ?? []
            got.fulfill()
        }.resume()
        wait(for: [got], timeout: 10)
        return list
    }

    private func shot(_ app: XCUIApplication, _ name: String) {
        let a = XCTAttachment(screenshot: app.screenshot())
        a.name = name
        a.lifetime = .keepAlways
        add(a)
        print("NEEDS-UI shot \(name)")
    }
}
