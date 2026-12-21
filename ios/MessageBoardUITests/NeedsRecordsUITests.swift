import XCTest

/// Needs you's records on a real board (MB-417): a terminal's button, a done record dismissed by its swipe, and a
/// record that changes on core arriving with the events. Against a local core seeded with mac-m4's records (a
/// blocked terminal, a session waiting for permission, an error, a done build):
///   TEST_RUNNER_NEEDS_SERVER=http://127.0.0.1:8871 TEST_RUNNER_NEEDS_TOKEN=mb_… \
///   TEST_RUNNER_NEEDS_CHANGED="0.12.6" xcodebuild test-without-building … -only-testing:MessageBoardUITests/NeedsRecordsUITests
/// NEEDS_CHANGED: words the build's record says once core has it again (sent while the test waits for it).
final class NeedsRecordsUITests: XCTestCase {
    func testRecordsInNeedsYou() throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["NEEDS_SERVER"], let token = env["NEEDS_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_NEEDS_SERVER and TEST_RUNNER_NEEDS_TOKEN")
        }
        setSidebarItems(testedTabs, server: server, token: token)      // the tab it opens on is one of them
        resetLayout(server: server, token: token)
        let app = XCUIApplication()
        app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token, "-DailiesTab", "inbox"]
        app.launch()
        let has = { (words: String) in app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", words)).firstMatch }

        XCTAssertTrue(has("cargo build --release").waitForExistence(timeout: 20), "the done build")
        XCTAssertTrue(has("terraform apply").exists, "the blocked terminal")
        XCTAssertTrue(has("Bash: rm -rf build/").exists, "the session waiting for permission")
        XCTAssertTrue(has("Disk nearly full").exists, "the error")
        shot(app, "needs-records-top")

        // the terminal's button: this app didn't open it, so it says why it can't show it
        let terminal = app.buttons.matching(NSPredicate(format: "label CONTAINS 'Open the terminal'")).firstMatch
        XCTAssertTrue(terminal.waitForExistence(timeout: 5))
        terminal.tap()
        XCTAssertTrue(has("only the app that opened it holds its key").waitForExistence(timeout: 5))
        shot(app, "needs-records-terminal")

        // posts after the records, as core's times have them
        app.swipeUp()
        XCTAssertTrue(has("which image generator").waitForExistence(timeout: 5), "the decision, below the records")
        shot(app, "needs-records-posts")
        app.swipeDown()

        // a done record's swipe: Dismiss, and it's gone at once, here, and from core's list once its Undo's run out (5 s,
        // MB-616; core took the seen)
        XCTAssertTrue(records(server, token).contains("mac-m4/health/build"), "core lists the done build")
        let done = app.cells.containing(NSPredicate(format: "label CONTAINS 'cargo build --release'")).firstMatch
        XCTAssertTrue(done.waitForExistence(timeout: 5))
        done.swipeLeft()
        let dismiss = app.buttons["Dismiss"]
        XCTAssertTrue(dismiss.waitForExistence(timeout: 5))
        shot(app, "needs-records-swipe")
        dismiss.tap()
        XCTAssertTrue(has("cargo build --release").waitForNonExistence(timeout: 5), "dismissed")
        let end = Date().addingTimeInterval(12)
        while records(server, token).contains("mac-m4/health/build"), Date() < end { Thread.sleep(forTimeInterval: 0.25) }
        XCTAssertFalse(records(server, token).contains("mac-m4/health/build"), "core took the seen")
        XCTAssertTrue(has("terraform apply").exists, "a blocked one not dismissed stays")

        // the build again, newer: it comes with the events, no reload asked for
        if let changed = env["NEEDS_CHANGED"] {
            print("NEEDS-UI waiting for \(changed)")
            XCTAssertTrue(has(changed).waitForExistence(timeout: 120), "the record core changed arrived")
            shot(app, "needs-records-changed")
        }
    }

    /// Every Needs you row opens what it's about, and one with nothing to open isn't there (MB-1159; James, 1018 [112406]:
    /// "Needs you displays alerts I can't do anything about / click"). James's tabs (Home, Threads, Inbox, You), Needs you
    /// from its row on Home, against a local core seeded with an agent's own record linking its post, a session waiting for
    /// permission, a machine's disk error and a record of core's with nothing to open:
    ///   TEST_RUNNER_ROWS_SERVER=… TEST_RUNNER_ROWS_TOKEN=mb_… [TEST_RUNNER_ROWS_LOOK=dark] [TEST_RUNNER_ROWS_TEXT=AccessibilityXXXL]
    ///   [TEST_RUNNER_ROWS_STILL_ONLY=1: the still, no taps (a build from before)]
    func testEachNeedsYouRowOpensWhatItsAbout() throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["ROWS_SERVER"], let token = env["ROWS_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_ROWS_SERVER and TEST_RUNNER_ROWS_TOKEN")
        }
        setSidebarItems(nil, server: server, token: token)
        resetLayout(server: server, token: token)
        XCUIDevice.shared.appearance = env["ROWS_LOOK"] == "dark" ? .dark : .light
        let app = XCUIApplication()
        app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token, "-DailiesTab", "board"]
        if let text = env["ROWS_TEXT"] { app.launchArguments += ["-UIPreferredContentSizeCategoryName", "UICTContentSizeCategory\(text)"] }
        app.launch()
        defer { XCUIDevice.shared.appearance = .light }
        let has = { (words: String) in app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", words)).firstMatch }
        let needsYou = app.descendants(matching: .any)["place-needsYou"]
        XCTAssertTrue(needsYou.waitForExistence(timeout: 20), "Home's Needs you row")
        needsYou.tap()
        XCTAssertTrue(app.navigationBars["Needs you"].waitForExistence(timeout: 20))
        sleep(2)
        let look = "\(env["ROWS_LOOK"] ?? "light")-\(env["ROWS_TEXT"] ?? "default")"
        shot(app, "needs-you-\(look)")
        if env["ROWS_TEXT"] != nil {          // the largest text: the plan row's button, in the row's width
            let open = app.buttons["needs-record-open"].firstMatch
            for _ in 0..<6 where !(open.exists && open.isHittable) { app.swipeUp() }
            XCTAssertLessThanOrEqual(open.frame.maxX, app.descendants(matching: .any)["needs-record-row"].firstMatch.frame.maxX + 1,
                                     "Open the post stays in the row")
            shot(app, "needs-you-\(env["ROWS_LOOK"] ?? "light")-\(env["ROWS_TEXT"]!)-button")
        }
        let permission = has("waiting for permission")
        for _ in 0..<6 where !(permission.exists && permission.isHittable) { app.swipeUp() }      // the largest text: further down
        XCTAssertTrue(permission.exists, "a session waiting for permission is shown")
        if env["ROWS_TEXT"] != nil { shot(app, "needs-you-\(look)-records") }
        if env["ROWS_STILL_ONLY"] != nil || env["ROWS_TEXT"] != nil { return }     // the taps at the default size
        XCTAssertFalse(has("empty-build").exists, "a record with nothing to open or say isn't shown")

        // core's words with nothing to open (the relays' bytes): Done, 44 pt, marks it complete with Undo
        let relays = has("Our relays sent")
        XCTAssertTrue(relays.exists, "words with nothing to open are shown")
        let done = app.buttons["needs-record-done"].firstMatch
        XCTAssertTrue(done.exists, "its Done")
        XCTAssertGreaterThanOrEqual(done.frame.height, 44, "Done is 44 pt tall")
        done.tap()
        XCTAssertTrue(relays.waitForNonExistence(timeout: 5), "Done takes it off")
        let undo = app.buttons["Undo"].firstMatch
        XCTAssertTrue(undo.waitForExistence(timeout: 3), "with Undo")
        undo.tap()
        XCTAssertTrue(relays.waitForExistence(timeout: 5), "Undo brings it back")

        // each row opens what it's about: the disk error, its machine (over Needs you, so Back comes back); the agent's
        // own, the post it links in its thread (its channel and thread pushed, as every jump to a post)
        let back = { app.buttons["BackButton"].firstMatch.tap() }       // the rail's Back on the Duo, the bar's elsewhere
        has("Disk nearly full").tap()
        XCTAssertTrue(has("Disk nearly full").waitForNonExistence(timeout: 10), "its machine, over Needs you")
        shot(app, "needs-you-opened-machine")
        back()
        XCTAssertTrue(has("Pick phase 1").waitForExistence(timeout: 10), "back on Needs you")
        has("Pick phase 1").tap()
        XCTAssertTrue(has("four calls are yours").waitForExistence(timeout: 10), "the post it links, in its thread")
        shot(app, "needs-you-opened-post")
    }

    /// A channel's status line that cites a post opens that post in its thread (MB-1159; James, 1018 [112406]: the line
    /// above the reply box had a chevron, and a tap did nothing). Against a local core where an agent's newest post in
    /// the channel, a reply in a thread, waits on you:
    ///   TEST_RUNNER_STATUS_SERVER=http://127.0.0.1:8797 TEST_RUNNER_STATUS_TOKEN=mb_… TEST_RUNNER_STATUS_CHANNEL=2
    ///   TEST_RUNNER_STATUS_AGENT=applesheep TEST_RUNNER_STATUS_WORDS="four calls are yours" xcodebuild test-without-building …
    func testAStatusLineOpensThePostItCites() throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["STATUS_SERVER"], let token = env["STATUS_TOKEN"], let channel = env["STATUS_CHANNEL"],
              let agent = env["STATUS_AGENT"], let words = env["STATUS_WORDS"] else {
            throw XCTSkip("set TEST_RUNNER_STATUS_SERVER, _TOKEN, _CHANNEL, _AGENT and _WORDS")
        }
        setSidebarItems(testedTabs, server: server, token: token)
        if let root = env["STATUS_PANES"] {                  // panes in the stack's strip, as James's Duo had (a channel, a shell)
            setLayout(root, server: server, token: token)
        } else {
            resetLayout(server: server, token: token)
        }
        let app = XCUIApplication()
        app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token, "-DailiesTab", "board", "-DailiesChannel", channel]
        app.launch()
        let line = app.descendants(matching: .any)["thread-status-\(agent)"]
        XCTAssertTrue(line.waitForExistence(timeout: 20), "the agent's line over the reply box")
        XCTAssertTrue(line.isHittable, "it can be tapped")
        shot(app, "status-line")
        line.tap()
        let post = app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", words)).firstMatch
        XCTAssertTrue(post.waitForExistence(timeout: 10), "the post it cites, in its thread")
        shot(app, "status-line-opened")
    }

    /// The same line in a channel pane at the front of the iPhone's stack (James's Duo, closed: a channel and a shell in
    /// the strip, MB-1159): its tap shows the post it cites, rather than opening it on the tab behind the pane.
    func testAStatusLineInAPaneOpensThePostItCites() throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["STATUS_SERVER"], let token = env["STATUS_TOKEN"], let channel = env["STATUS_CHANNEL"],
              let agent = env["STATUS_AGENT"], let words = env["STATUS_WORDS"] else {
            throw XCTSkip("set TEST_RUNNER_STATUS_SERVER, _TOKEN, _CHANNEL, _AGENT and _WORDS")
        }
        guard UIDevice.current.userInterfaceIdiom == .phone else { throw XCTSkip("the iPhone's stack") }
        setSidebarItems(testedTabs, server: server, token: token)
        let shell = #"{"pane": {"kind": "terminal", "opened_by": "cairn", "terminal": {"kind": "session", "handle": "cairn", "machine": "mac-m4"}}}"#
        setLayout(#"{"split": {"axis": "AXIS_H", "children": [{"pane": {"kind": "channel", "channel": "ch_\#(channel)"}}, \#(shell)]}}"#,
                  server: server, token: token)
        let app = XCUIApplication()
        app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token, "-DailiesTab", "board"]
        app.launch()
        let pill = app.buttons["pane-chip-1"]
        XCTAssertTrue(pill.waitForExistence(timeout: 20), "the channel's pane in the strip")
        pill.tap()
        let line = app.descendants(matching: .any)["thread-status-\(agent)"]
        XCTAssertTrue(line.waitForExistence(timeout: 20), "the agent's line over the pane's reply box")
        XCTAssertTrue(line.isHittable, "it can be tapped")
        shot(app, "pane-status-line")
        line.coordinate(withNormalizedOffset: CGVector(dx: 0.96, dy: 0.5)).tap()   // by its chevron: the names are links of their own
        let post = app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", words)).firstMatch
        let shown = post.waitForExistence(timeout: 10) && { for _ in 0..<10 where !post.isHittable { usleep(300_000) }; return post.isHittable }()
        shot(app, "pane-status-line-opened")
        XCTAssertTrue(shown, "the post it cites, on screen (not on the tab behind the pane)")
    }

    /// Your saved layout's front tab as `root` (UpdatePaneLayout's tree, JSON), at whatever version is there.
    private func setLayout(_ root: String, server: String, token: String) {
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
        let body = #"{"version": \#(version), "windows": [{"tab": 0, "tabs": [{"title": "Panes", "root": \#(root)}]}]}"#
        XCTAssertNil(call("PATCH", Data(body.utf8))["error"], "core took the layout")
    }

    /// The ids of the records core lists for you now (ListNeedRecords, as the app asks).
    private func records(_ server: String, _ token: String) -> [String] {
        var req = URLRequest(url: URL(string: server + "/v1/workspaces/ws_1/needRecords")!)
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        var ids: [String] = []
        let got = expectation(description: "records")
        URLSession.shared.dataTask(with: req) { data, _, _ in
            let answer = data.flatMap { try? JSONSerialization.jsonObject(with: $0) } as? [String: Any]
            ids = (answer?["needRecords"] as? [[String: Any]] ?? []).compactMap { $0["id"] as? String }
            got.fulfill()
        }.resume()
        wait(for: [got], timeout: 10)
        return ids
    }

    private func shot(_ app: XCUIApplication, _ name: String) {
        let a = XCTAttachment(screenshot: app.screenshot())
        a.name = name
        a.lifetime = .keepAlways
        add(a)
        print("NEEDS-UI shot \(name)")
    }
}
