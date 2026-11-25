import XCTest

/// Every main screen of the iPhone and iPad app, for checking by eye (iobugs, channel 7376): Today, the Board
/// and a channel, a thread with images and its long one, the composer's @ and / suggestions, Inbox,
/// Projects, Machines and Settings, upright and on its side. Screenshots are the test's attachments.
/// `TEST_RUNNER_TOUR_TEXT` sets the text size (a UIContentSizeCategory name, e.g.
/// UICTContentSizeCategoryAccessibilityXL); the scheme (light or dark) is the simulator's, and `TEST_RUNNER_TOUR_LOOK`
/// a theme to show instead of Automatic's (an id: `dusk`, for MB-803's proof that another theme keeps its chrome). The board
/// needs #general's "general topic 1" (with images), #pm-ios's "Long channel: 150 posts" and a member @bob.
final class TourUITests: XCTestCase {
    private var env: [String: String] { ProcessInfo.processInfo.environment }
    private var phone: Bool { UIDevice.current.userInterfaceIdiom == .phone }

    /// Each test from an empty saved layout, not another's tiles (loupe, channel 9921 [13138]).
    override func setUp() {
        super.setUp()
        if let server = env["DAILIES_SERVER"], let token = env["DAILIES_TOKEN"] { resetLayout(server: server, token: token) }
    }

    private func launch() throws -> XCUIApplication {
        guard let server = env["DAILIES_SERVER"], let token = env["DAILIES_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_DAILIES_SERVER and TEST_RUNNER_DAILIES_TOKEN")
        }
        let app = XCUIApplication()
        setSidebarItems(testedTabs, server: server, token: token)
        app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token]
        if let size = env["TOUR_TEXT"] { app.launchArguments += ["-UIPreferredContentSizeCategoryName", size] }
        if let look = env["TOUR_LOOK"] { app.launchArguments += ["-look", look, "-themesEarned", look] }
        app.launch()
        return app
    }

    private func shot(_ app: XCUIApplication, _ name: String) {
        let a = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        a.name = name
        a.lifetime = .keepAlways
        add(a)
    }

    private func tab(_ app: XCUIApplication, _ name: String) {
        // the iPhone's tab bar is a TabBar; the iPad's tabs are plain buttons, at accessibility text sizes too
        // (iPadOS 18 puts them in a top bar that XCUITest doesn't list under tabBars)
        if phone {
            let b = app.tabBars.buttons[name]
            XCTAssertTrue(b.waitForExistence(timeout: 15), name)
            b.tap()
        } else {
            let b = app.buttons[name].firstMatch.exists ? app.buttons[name].firstMatch : app.staticTexts[name].firstMatch
            XCTAssertTrue(b.waitForExistence(timeout: 15), name)
            b.tap()
        }
    }

    private func open(_ app: XCUIApplication, _ text: String) {
        let e = app.staticTexts[text].firstMatch
        _ = e.waitForExistence(timeout: 15)
        for _ in 0..<6 where !(e.exists && e.isHittable) { app.swipeUp() }     // big text: further down
        XCTAssertTrue(e.exists, text)
        e.tap()
    }

    /// A channel's number on the board, by its name.
    private func oldChannel(_ name: String) throws -> Int {
        guard let server = env["DAILIES_SERVER"], let token = env["DAILIES_TOKEN"] else { throw XCTSkip("no board") }
        var req = URLRequest(url: URL(string: server + "/v1/workspaces/ws_1/channels?limit=200")!)
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        var id: Int?
        let done = expectation(description: "channels")
        URLSession.shared.dataTask(with: req) { data, _, _ in
            let list = data.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }?["channels"] as? [[String: Any]] ?? []
            id = list.first { $0["name"] as? String == name }.flatMap { ($0["id"] as? String)?.split(separator: "_").last }
                .flatMap { Int($0) }
            done.fulfill()
        }.resume()
        wait(for: [done], timeout: 10)
        return try XCTUnwrap(id, name)
    }

    /// Saves your layout in the board (as PanesUITests does): its front tab's tree, as UpdatePaneLayout takes it.
    private func setLayout(_ root: String) throws {
        guard let server = env["DAILIES_SERVER"], let token = env["DAILIES_TOKEN"] else { throw XCTSkip("no board") }
        func call(_ method: String, _ body: Data?) -> [String: Any] {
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
        let version = (call("GET", nil)["layout"] as? [String: Any])?["version"] as? Int ?? 0
        _ = call("PATCH", Data(#"{"version": \#(version), "windows": [{"tab": 0, "tabs": [{"title": "Panes", "root": \#(root)}]}]}"#.utf8))
    }

    /// The iPad's tiles: with two up, the long channel in the first still scrolls under a finger (each tile
    /// takes a touch to focus it), and the second's Inbox too.
    @MainActor
    func testIPadTilesScroll() throws {
        guard !phone else { throw XCTSkip("the iPad's") }
        try setLayout(#"{"split": {"axis": "AXIS_H", "children": [{"pane": {"kind": "thread", "thread": "thr_21"}}, {"pane": {"kind": "inbox"}}]}}"#)
        let app = try launch()
        XCTAssertTrue(app.descendants(matching: .any)["tile-2"].waitForExistence(timeout: 20), "two tiles")
        sleep(4)
        shot(app, "pad-01-tiles")
        let tile = app.descendants(matching: .any)["tile-1"].firstMatch
        let before = tile.screenshot().pngRepresentation
        for _ in 0..<3 { tile.swipeDown(velocity: .fast) }
        sleep(2)
        shot(app, "pad-02-tile-scrolled")
        XCTAssertNotEqual(tile.screenshot().pngRepresentation, before, "the thread in a tile scrolls")
        let inbox = app.descendants(matching: .any)["tile-2"].firstMatch
        let inboxBefore = inbox.screenshot().pngRepresentation
        inbox.swipeUp(velocity: .fast)
        sleep(2)
        XCTAssertNotEqual(inbox.screenshot().pngRepresentation, inboxBefore, "the Inbox in a tile scrolls")
        XCUIDevice.shared.orientation = .landscapeLeft
        sleep(2)
        shot(app, "pad-03-landscape")
        XCUIDevice.shared.orientation = .portrait
    }

    /// A big text file (`TEST_RUNNER_TOUR_LOG_ASSET`: a document of a megabyte or so) opens and scrolls at
    /// once: drawn as one Text it was laid out whole on the main thread, for seconds.
    /// Sets one of your app.* settings in core (`nil` puts it back to its default).
    private func setConfig(_ key: String, _ value: String?) throws {
        guard let server = env["DAILIES_SERVER"], let token = env["DAILIES_TOKEN"] else { throw XCTSkip("no board") }
        func call(_ method: String, _ body: Data?) -> [String: Any] {
            var req = URLRequest(url: URL(string: server + "/v1/me/config")!)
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
        let version = (call("GET", nil)["config"] as? [String: Any])?["version"] as? Int ?? 0
        let values: [String: Any] = [key: value.map { $0 as Any } ?? NSNull()]
        _ = call("PATCH", try JSONSerialization.data(withJSONObject: ["version": version, "values": values]))
    }

    /// A file's ⋯ › Share link (24 h) brings up the share sheet, and with app.links.open = browser a web
    /// link in a post opens in Safari, not over the channel. `TEST_RUNNER_TOUR_LINKS_THREAD`: a channel with
    /// https://pointman.ai/docs in it; `TEST_RUNNER_DAILIES_IMAGE`: an image's number.
    @MainActor
    func testShareSheetAndLinksInTheBrowser() throws {
        guard let channel = env["TOUR_LINKS_THREAD"], let image = env["DAILIES_IMAGE"] else {
            throw XCTSkip("set TEST_RUNNER_TOUR_LINKS_THREAD and TEST_RUNNER_DAILIES_IMAGE")
        }
        guard let server = env["DAILIES_SERVER"], let token = env["DAILIES_TOKEN"] else { throw XCTSkip("no board") }
        let app = XCUIApplication()
        app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token, "-DailiesAsset", image]
        app.launch()
        let more = app.navigationBars.buttons.matching(NSPredicate(format: "label == 'More'")).firstMatch
        XCTAssertTrue(more.waitForExistence(timeout: 15), "the file's ⋯")
        more.tap()
        let share = app.buttons["Share link (24 h)"]
        XCTAssertTrue(share.waitForExistence(timeout: 5))
        share.tap()
        let sheet = app.otherElements["ActivityListView"]
        XCTAssertTrue(sheet.waitForExistence(timeout: 10), "the share sheet")
        sleep(1)
        shot(app, "share-sheet")
        app.terminate()

        try setConfig("app.links.open", "browser")
        defer { try? setConfig("app.links.open", nil) }
        app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token, "-DailiesThread", channel]
        app.launch()
        let link = app.links.matching(NSPredicate(format: "identifier == 'https://pointman.ai/docs'")).firstMatch
        _ = link.waitForExistence(timeout: 15)
        for _ in 0..<8 where !(link.exists && link.isHittable) { app.swipeDown() }   // newer posts may be below it
        XCTAssertTrue(link.exists)
        sleep(3)                                        // the setting comes with the config, after launch
        link.tap()
        let safari = XCUIApplication(bundleIdentifier: "com.apple.mobilesafari")
        XCTAssertTrue(safari.wait(for: .runningForeground, timeout: 15), "the link opens in Safari")
        shot(app, "link-in-safari")
        app.activate()
    }

    /// A reply with a photo from the library: + picks it, its chip uploads, and Send posts it with the photo.
    /// Needs a photo in the simulator's library (`xcrun simctl addmedia`) and TEST_RUNNER_TOUR_LINKS_THREAD.
    @MainActor
    func testAReplyWithAPhoto() throws {
        guard let channel = env["TOUR_LINKS_THREAD"] else { throw XCTSkip("set TEST_RUNNER_TOUR_LINKS_THREAD") }
        guard let server = env["DAILIES_SERVER"], let token = env["DAILIES_TOKEN"] else { throw XCTSkip("no board") }
        let app = XCUIApplication()
        app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token, "-DailiesThread", channel]
        app.launch()
        let attach = app.buttons["Attach photos or videos"].firstMatch
        XCTAssertTrue(attach.waitForExistence(timeout: 15))
        attach.tap()
        sleep(4)                                               // the picker runs out of process: its grid isn't
        shot(app, "photo-1-picker")                            // in the app's elements, so by where it's drawn
        let origin = app.windows.firstMatch.coordinate(withNormalizedOffset: .zero)
        origin.withOffset(CGVector(dx: 66, dy: 410)).tap()     // the first photo
        sleep(1)
        origin.withOffset(CGVector(dx: 362, dy: 143)).tap()    // ✓
        sleep(2)
        let box = (app.textFields["composer"].exists ? app.textFields["composer"] : app.textViews["composer"]).firstMatch
        XCTAssertTrue(box.waitForExistence(timeout: 10))
        typeAfresh(box, "A photo from the library \(Int(Date().timeIntervalSince1970) % 100_000)")
        let send = app.buttons["send"]
        let ready = NSPredicate(format: "isEnabled == true")
        expectation(for: ready, evaluatedWith: send)
        waitForExpectations(timeout: 30)                      // once the photo is up
        shot(app, "photo-2-ready")
        send.tap()
        let posted = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'attachment-'")).firstMatch
        _ = posted.waitForExistence(timeout: 15)
        sleep(2)
        shot(app, "photo-3-posted")
        XCTAssertFalse(app.descendants(matching: .any)["unsent-post"].exists, "it was sent")
    }

    /// Types into a field that may hold a kept draft: the draft goes first.
    private func typeAfresh(_ field: XCUIElement, _ text: String) {
        field.coordinate(withNormalizedOffset: CGVector(dx: 0.98, dy: 0.95)).tap()
        let kept = (field.value as? String).map { $0 == field.placeholderValue ? 0 : $0.count } ?? 0
        if kept > 0 { field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: kept)) }
        field.typeText(text)
    }

    /// The gear opens Settings, from Today, the Board, Inbox, Projects and Machines (iPhone).
    @MainActor
    func testTheGearOpensSettings() throws {
        let app = try launch()
        for tab in ["Today", "Board", "Inbox", "Projects", "Machines"] {
            self.tab(app, tab)
            sleep(1)
            let gear = app.navigationBars.buttons["Settings"].firstMatch
            XCTAssertTrue(gear.waitForExistence(timeout: 10), "\(tab): a gear")
            gear.tap()
            let done = app.buttons["Done"].firstMatch
            XCTAssertTrue(done.waitForExistence(timeout: 5), "\(tab): Settings opens")
            shot(app, "gear-\(tab)")
            if done.exists { done.tap(); sleep(1) }
        }
    }

    @MainActor
    func testABigTextFileOpens() throws {
        guard let asset = env["TOUR_LOG_ASSET"] else { throw XCTSkip("set TEST_RUNNER_TOUR_LOG_ASSET") }
        guard let server = env["DAILIES_SERVER"], let token = env["DAILIES_TOKEN"] else { throw XCTSkip("no board") }
        let app = XCUIApplication()
        app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token, "-DailiesAsset", asset]
        app.launch()
        let first = app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'handled request 1 in'")).firstMatch
        XCTAssertTrue(first.waitForExistence(timeout: 15), "its start is drawn")
        shot(app, "log-1-open")
        let start = Date()
        for _ in 0..<3 { app.swipeUp(velocity: .fast) }
        XCTAssertLessThan(Date().timeIntervalSince(start), 15, "it scrolls without stalling")
        shot(app, "log-2-scrolled")
    }

    @MainActor
    func testTour() throws {
        let app = try launch()
        XCUIDevice.shared.orientation = .portrait
        sleep(3)
        shot(app, "01-today")

        tab(app, "Board")
        sleep(1)
        shot(app, "02-board")
        open(app, "general")
        sleep(2)
        shot(app, "03-general")
        open(app, "general topic 1")
        sleep(3)
        shot(app, "04-thread-images")

        // the composer: @ then /
        let box = (app.textFields["composer"].exists ? app.textFields["composer"] : app.textViews["composer"]).firstMatch   // the iPad can show two
        if box.waitForExistence(timeout: 10) {
            box.tap()
            box.typeText("@")
            sleep(2)
            shot(app, "05-mention-suggestions")
            if app.buttons["mention-bob"].waitForExistence(timeout: 5) { app.buttons["mention-bob"].tap() }
            box.typeText("tour reply with an attachment-free body")
            shot(app, "06-composed")
            app.buttons["send"].tap()
            sleep(2)
            shot(app, "07-sent")
            // a fresh query: at accessibility sizes the old composer's query has timed out after Send, and the send
            // sometimes doesn't finish at all (MB-850)
            let again = (app.textFields["composer"].exists ? app.textFields["composer"] : app.textViews["composer"]).firstMatch
            XCTAssertTrue(again.waitForExistence(timeout: 15), "the composer after sending")
            again.tap()
            again.typeText("/")
            sleep(2)
            shot(app, "08-commands")
            again.typeText(XCUIKeyboardKey.delete.rawValue)
        }

        XCUIDevice.shared.orientation = .landscapeLeft
        sleep(2)
        shot(app, "09-thread-landscape")
        XCUIDevice.shared.orientation = .portrait
        sleep(2)

        app.open(URL(string: "pointman://channel/\(try oldChannel("pm-ios"))")!)       // straight there: the bar has the panes' strip
        open(app, "Long thread: 150 posts")
        sleep(3)
        shot(app, "10-long-thread")
        for _ in 0..<6 { app.swipeDown(velocity: .fast) }
        sleep(3)
        shot(app, "11-long-thread-earlier")

        tab(app, "Inbox")
        sleep(2)
        shot(app, "12-inbox")
        tab(app, "Projects")
        sleep(2)
        shot(app, "13-projects")
        tab(app, "Machines")
        sleep(2)
        shot(app, "14-machines")
        XCUIDevice.shared.orientation = .landscapeLeft
        sleep(2)
        shot(app, "15-machines-landscape")
        XCUIDevice.shared.orientation = .portrait
        sleep(2)

        tab(app, "Today")
        let settings = app.buttons["Settings"].firstMatch
        if settings.waitForExistence(timeout: 10) {
            settings.tap()
            sleep(2)
            shot(app, "16-settings")
            for i in 0..<4 {
                app.swipeUp()
                sleep(1)
                shot(app, "17-settings-\(i)")
            }
        }
    }
}
