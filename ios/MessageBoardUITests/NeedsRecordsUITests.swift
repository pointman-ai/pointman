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

    /// The ids of the records core lists for you now (ListNeedRecords, as the app asks).
    private func records(_ server: String, _ token: String) -> [String] {
        var req = URLRequest(url: URL(string: server + "/v1/workspaces/ws_1/needRecords")!)
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        var ids: [String] = []
        let got = expectation(description: "records")
        URLSession.shared.dataTask(with: req) { data, _, _ in
            let answer = data.flatMap { try? JSONSerialization.jsonObject(with: $0) } as? [String: Any]
            ids = (answer?["needRecords"] as? [[String: Any]] ?? []).compactMap { ($0["id"] as? [String: Any])?["value"] as? String }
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
