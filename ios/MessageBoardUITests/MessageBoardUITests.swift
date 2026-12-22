import XCTest

/// The tabs these tests were written for: Today, the Board, Inbox, Projects and Machines. Since app.sidebar.items (James,
/// channel 9921 [12920]) they aren't the default (Today, Needs you, Extensions, Board), so a test that taps them sets them
/// on its board first and taps what it always did; on the iPad they're the sidebar's rows.
let testedTabs = ["today", "board", "inbox", "projects", "machines"]

/// Empties the test board's saved layout (one empty panel), so a test starts without the tiles or panes another left
/// there (loupe, channel 9921 [13138]: an earlier test's channel tile put a second "general" on the iPad). GetPaneLayout,
/// then UpdatePaneLayout at its version (protobuf's JSON, which leaves a version of 0 out).
func resetLayout(server: String, token: String, file: StaticString = #filePath, line: UInt = #line) {
    func call(_ method: String, _ body: [String: Any]?) -> (Int, [String: Any]) {
        var req = URLRequest(url: URL(string: server + "/v1/workspaces/ws_1/layout")!)
        req.httpMethod = method
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        if let body {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try? JSONSerialization.data(withJSONObject: body)
        }
        var out: (Int, [String: Any]) = (0, [:])
        let done = DispatchSemaphore(value: 0)
        URLSession.shared.dataTask(with: req) { data, response, _ in
            out = ((response as? HTTPURLResponse)?.statusCode ?? 0,
                   (data.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }) ?? [:])
            done.signal()
        }.resume()
        _ = done.wait(timeout: .now() + 10)
        return out
    }
    let empty: [String: Any] = ["tab": 0, "tabs": [["title": "Panes", "root": ["pane": ["kind": "channel"]]]]]
    var status = 0
    for _ in 0..<2 where status != 200 {          // once more when another write moved the version (409)
        let version = (call("GET", nil).1["layout"] as? [String: Any])?["version"] as? Int ?? 0
        status = call("PATCH", ["version": version, "windows": [empty]]).0
    }
    XCTAssertEqual(status, 200, "the test board's layout emptied", file: file, line: line)
}

/// Sets the tabs (`app.phone.tabs`, the iPhone's, and `app.sidebar.items`, the iPad's rows) for the test board's person (UpdateConfig at the version GetConfig says; nil: the default),
/// before the app is launched.
func setSidebarItems(_ items: [String]?, server: String, token: String, file: StaticString = #filePath, line: UInt = #line) {
    func call(_ method: String, _ body: [String: Any]?) -> (Int, [String: Any]) {
        var req = URLRequest(url: URL(string: server + "/v1/me/config")!)
        req.httpMethod = method
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        if let body {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try? JSONSerialization.data(withJSONObject: body)
        }
        var out: (Int, [String: Any]) = (0, [:])
        let done = DispatchSemaphore(value: 0)
        URLSession.shared.dataTask(with: req) { data, response, _ in
            out = ((response as? HTTPURLResponse)?.statusCode ?? 0,
                   (data.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }) ?? [:])
            done.signal()
        }.resume()
        _ = done.wait(timeout: .now() + 10)
        return out
    }
    var status = 0
    for _ in 0..<2 where status != 200 {          // once more when another write moved the version (409)
        let version = (call("GET", nil).1["config"] as? [String: Any])?["version"] as? Int ?? 0
        status = call("PATCH", ["version": version, "values": ["app.sidebar.items": items.map { $0 as Any } ?? NSNull(),
                                                                         "app.phone.tabs": items.map { $0 as Any } ?? NSNull()]]).0
    }
    XCTAssertEqual(status, 200, "the test board took the tabs", file: file, line: line)
}

/// Drives the app against a running Message Board server. Run with
///   TEST_RUNNER_DAILIES_SERVER=http://localhost:8799 TEST_RUNNER_DAILIES_TOKEN=dl_... \
///   xcodebuild test -scheme MessageBoard -destination 'platform=iOS Simulator,name=iPhone 17 Pro'
/// Optional: TEST_RUNNER_DAILIES_VIDEO / _MODEL / _IMAGE asset ids.
final class MessageBoardUITests: XCTestCase {
    private var env: [String: String] { ProcessInfo.processInfo.environment }

    /// Each test starts upright: one that turned the device and failed before turning it back left the
    /// rest on their side, with buttons below the fold and presses in the wrong place.
    override func setUp() {
        super.setUp()
        XCUIDevice.shared.orientation = .portrait
        if let server = env["DAILIES_SERVER"], let token = env["DAILIES_TOKEN"] { resetLayout(server: server, token: token) }
    }

    private func launch(_ extra: [String] = []) throws -> XCUIApplication {
        guard let server = env["DAILIES_SERVER"], let token = env["DAILIES_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_DAILIES_SERVER and TEST_RUNNER_DAILIES_TOKEN")
        }
        setSidebarItems(testedTabs, server: server, token: token)
        let app = XCUIApplication()
        // a channel opens on the launch's tab: Home, which is a tab before the app has heard of the tabs set above
        let home = extra.contains("-DailiesChannel") && !extra.contains("-DailiesTab") ? ["-DailiesTab", "board"] : []
        app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token] + home + extra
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


    /// POST some JSON to the test server (as DAILIES_TOKEN, or another token); returns the response object.
    @discardableResult
    private func api(_ path: String, _ body: [String: Any], token: String? = nil) throws -> [String: Any] {
        var req = URLRequest(url: URL(string: env["DAILIES_SERVER"]! + path)!)
        req.httpMethod = "POST"
        req.setValue("Bearer \(token ?? env["DAILIES_TOKEN"]!)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try JSONSerialization.data(withJSONObject: body)
        var out: [String: Any] = [:]
        let done = expectation(description: "posted")
        URLSession.shared.dataTask(with: req) { data, _, _ in
            out = (data.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }) ?? [:]
            done.fulfill()
        }.resume()
        wait(for: [done], timeout: 10)
        return out
    }

    private func get(_ path: String, token: String? = nil) throws -> [String: Any] {
        var req = URLRequest(url: URL(string: env["DAILIES_SERVER"]! + path)!)
        req.setValue("Bearer \(token ?? env["DAILIES_TOKEN"]!)", forHTTPHeaderField: "Authorization")
        var out: [String: Any] = [:]
        let done = expectation(description: "got")
        URLSession.shared.dataTask(with: req) { data, _, _ in
            out = (data.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }) ?? [:]
            done.fulfill()
        }.resume()
        wait(for: [done], timeout: 10)
        return out
    }

    /// The test board's workspace (GetMe), for its paths: `v1("posts")`.
    private func v1(_ path: String) throws -> String {
        let me = try get("/v1/me")["me"] as? [String: Any]
        let ws = (me?["workspaces"] as? [[String: Any]])?.first?["id"] as? String
        return "/v1/workspaces/\(try XCTUnwrap(ws))/" + path
    }

    /// Who a token is (GetMe): its handle.
    private func handle(token: String? = nil) throws -> String? {
        (try get("/v1/me", token: token)["me"] as? [String: Any])?["handle"] as? String
    }

    /// A post's blocks as the app writes them: its words as a text block, then its files (`file_12`) as a Files block.
    private func blocks(_ text: String, files: [String] = []) -> [[String: Any]] {
        var blocks: [[String: Any]] = [["text": ["markdown": text]]]
        if !files.isEmpty { blocks.append(["files": ["files": files.map { ["file": ["id": $0]] }]]) }
        return blocks
    }

    /// Makes a channel with its first post (CreateChannel, as DAILIES_TOKEN or another token, who's in it): its id, `ch_12`.
    @discardableResult
    private func newChannel(_ name: String, _ text: String, files: [String] = [], token: String? = nil) throws -> String {
        let made = try api(try v1("channels"), ["name": name, "blocks": blocks(text, files: files)], token: token)
        return try XCTUnwrap((made["channel"] as? [String: Any])?["id"] as? String, "\(made)")
    }

    /// A post in a channel (CreatePost): its id, `post_12`. `root`: a reply to that post, in its thread.
    @discardableResult
    private func reply(_ channel: String, _ text: String, inThread root: String? = nil, token: String? = nil) throws -> String {
        var body: [String: Any] = ["blocks": blocks(text)]
        if let root { body["replyTo"] = ["id": root]; body["inThread"] = ["id": root] } else { body["channel"] = ["id": channel] }
        let made = try api(try v1("posts"), body, token: token)
        return try XCTUnwrap((made["post"] as? [String: Any])?["id"] as? String, "\(made)")
    }

    /// A page of a channel's posts (ListPosts): each one's id (`post_12`) and its words, its first text block's.
    private func posts(_ channel: String, _ query: String) throws -> [(id: String, text: String)] {
        let page = try get(try v1("posts?channel=\(channel)&" + query))
        return (page["posts"] as? [[String: Any]] ?? []).map { p in
            let words = (p["blocks"] as? [[String: Any]] ?? []).lazy.compactMap { ($0["text"] as? [String: Any])?["markdown"] as? String }.first
            return ((p["id"] as? String) ?? "", words ?? "")
        }
    }

    private func stamp() -> Int { Int(Date().timeIntervalSince1970 * 10) % 1_000_000 }

    /// Types into a field that may hold a kept draft (a reply box's, a new channel's): the draft goes first.
    private func typeAfresh(_ field: XCUIElement, _ text: String) {
        field.coordinate(withNormalizedOffset: CGVector(dx: 0.98, dy: 0.95)).tap()      // the cursor at its end
        let kept = (field.value as? String).map { $0 == field.placeholderValue ? 0 : $0.count } ?? 0
        if kept > 0 { field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: kept)) }
        field.typeText(text)
    }

    /// Home: your channels.
    private func openHome(_ app: XCUIApplication) {
        // the app opens on Today: the channels are Home's (the iPad's sidebar has it as a row)
        if UIDevice.current.userInterfaceIdiom == .phone {
            if app.tabBars.buttons["Home"].waitForExistence(timeout: 15) { app.tabBars.buttons["Home"].tap() }
        } else {
            let row = app.descendants(matching: .any)["sidebar-board"].firstMatch
            if row.waitForExistence(timeout: 15) { row.tap() }
        }
        XCTAssertTrue(app.buttons["board-add"].firstMatch.waitForExistence(timeout: 15), "your channels")
    }

    /// Opens a channel of yours from Home, by its name.
    private func openChannel(_ app: XCUIApplication, _ name: String) {
        openHome(app)
        let row = app.staticTexts[name].firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 10), name)
        row.tap()
    }

    /// Each tab in each look (James, 649 [1987]): Today, Board, a channel, Inbox and Machines on
    /// Dawn's and Pulse's skies. Screenshots are the test's attachments.
    /// Background images (649 [2054]): Today with each theme's scene, and Settings › Theme › Background.
    func testBackgroundsTour() throws {
        for look in ["pulse", "aurora", "loft", "dawn"] {
            let app = try launch(["-look", look, "-backgroundOn.\(look)", "YES", "-themesEarned", "aurora,dusk,loft"])
            XCTAssertTrue(app.staticTexts["Today"].firstMatch.waitForExistence(timeout: 15))
            sleep(2)
            shot(app, "background-\(look)-today")
            if look == "pulse" {
                app.buttons["Settings"].firstMatch.tap()
                let theme = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Theme'")).firstMatch
                XCTAssertTrue(theme.waitForExistence(timeout: 5))
                theme.tap()
                let picker = app.descendants(matching: .any)["background-switch"]
                for _ in 0..<4 where !picker.isHittable { app.swipeUp() }
                XCTAssertTrue(picker.exists, "Settings › Theme has Background")
                sleep(1)
                shot(app, "background-settings")
            }
            app.terminate()
        }
    }

    /// Hackerman and Catppuccin (649 [2168], [2171]): Today with their scenes, Catppuccin's flavour
    /// under it in Settings › Theme.
    func testNewThemesTour() throws {
        for look in ["hackerman", "catppuccin-mocha"] {
            let app = try launch(["-look", look, "-backgroundOn.\(look)", "YES"])
            XCTAssertTrue(app.staticTexts["Today"].firstMatch.waitForExistence(timeout: 15))
            sleep(2)
            shot(app, "theme-\(look)-today")
            app.buttons["Settings"].firstMatch.tap()
            let theme = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Theme'")).firstMatch
            XCTAssertTrue(theme.waitForExistence(timeout: 5))
            theme.tap()
            sleep(1)
            if look == "catppuccin-mocha" {
                XCTAssertTrue(app.descendants(matching: .any)["family-picker"].waitForExistence(timeout: 5), "the flavour under Catppuccin")
            }
            shot(app, "theme-\(look)-settings")
            app.terminate()
        }
    }

    /// Every theme's whole palette in the app (649 [2231]-[2246], [2305], [2311]): Today, a channel, a
    /// channel, the Inbox and Settings › Theme; Automatic with Catppuccin Latte by day and Hackerman by
    /// night. Run in light and in dark (simctl ui <device> appearance) for Automatic's two.
    func testPalettesTour() throws {
        let only = env["DAILIES_LOOKS"].map { Set($0.split(separator: ",").map(String.init)) }
        let looks: [(String, [String])] = [
            ("dawn", []), ("pulse", []), ("dusk", []), ("aurora", []), ("loft", []), ("hackerman", []),
            ("catppuccin-latte", []), ("catppuccin-mocha", []),
            ("automatic", ["-lookDay", "catppuccin-latte", "-lookNight", "hackerman"]),
        ]
        for (name, extra) in looks where only?.contains(name) ?? true {
            let app = try launch(["-look", name, "-themesEarned", "dusk,aurora,loft",
                                  "-backgroundOn.\(name == "automatic" ? "hackerman" : name)", "YES"] + extra)
            XCTAssertTrue(app.staticTexts["Today"].firstMatch.waitForExistence(timeout: 15))
            sleep(2)
            shot(app, "palette-\(name)-today")
            app.tabBars.buttons["Home"].tap()
            sleep(2)
            shot(app, "palette-\(name)-board")
            let channel = app.staticTexts["UI/UX"].firstMatch
            if channel.waitForExistence(timeout: 5) {
                channel.tap()
                sleep(3)
                shot(app, "palette-\(name)-channel")
            }
            app.tabBars.buttons["Inbox"].tap()
            sleep(2)
            shot(app, "palette-\(name)-inbox")
            app.tabBars.buttons["Today"].tap()
            app.buttons["Settings"].firstMatch.tap()
            let theme = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Theme'")).firstMatch
            if theme.waitForExistence(timeout: 5) {
                shot(app, "palette-\(name)-settings")
                theme.tap()
                sleep(1)
                if name == "automatic" {
                    XCTAssertTrue(app.descendants(matching: .any)["night-picker"].waitForExistence(timeout: 5), "the day and night themes")
                }
                shot(app, "palette-\(name)-theme")
                app.swipeUp()                         // the Background switch, on: a switch in the theme's tint
                app.swipeUp()
                if app.switches.firstMatch.waitForExistence(timeout: 3) {
                    sleep(1)
                    shot(app, "palette-\(name)-switch")
                }
            }
            app.terminate()
        }
    }

    func testLooksTour() throws {
        for look in ["dawn", "pulse"] {
            let app = try launch(["-look", look])
            XCTAssertTrue(app.staticTexts["Today"].firstMatch.waitForExistence(timeout: 15))
            sleep(2)
            shot(app, "\(look)-today")
            app.tabBars.buttons["Home"].tap()
            sleep(2)
            shot(app, "\(look)-board")
            let channel = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'channel-'")).firstMatch
            if channel.waitForExistence(timeout: 5) {
                channel.tap()
                sleep(2)
                shot(app, "\(look)-channel")
            }
            app.tabBars.buttons["Inbox"].tap()
            sleep(2)
            shot(app, "\(look)-inbox")
            let post = app.cells.element(boundBy: 1)
            if post.waitForExistence(timeout: 5) {
                post.tap()
                sleep(3)
                shot(app, "\(look)-inbox-post")
                app.navigationBars.buttons.element(boundBy: 0).tap()
            }
            app.tabBars.buttons["Machines"].tap()
            sleep(2)
            shot(app, "\(look)-machines")
            app.terminate()
        }
    }

    /// Projects (channel 2141): the Projects tab, a project's board paged column by column, a card,
    /// and a move with its Undo, in Dawn and Pulse. Needs a project MB on the test core.
    func testProjectsTour() throws {
        for look in ["dawn", "pulse"] {
            let app = try launch(["-look", look])
            XCTAssertTrue(app.tabBars.buttons["Projects"].waitForExistence(timeout: 15))
            app.tabBars.buttons["Projects"].tap()
            let project = app.staticTexts["Message Board"].firstMatch
            XCTAssertTrue(project.waitForExistence(timeout: 10))
            sleep(1)
            shot(app, "\(look)-projects")
            project.tap()
            XCTAssertTrue(app.staticTexts["In progress"].firstMatch.waitForExistence(timeout: 10) || app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'In progress'")).firstMatch.waitForExistence(timeout: 5))
            sleep(2)
            shot(app, "\(look)-board")
            app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'In review'")).firstMatch.tap()
            sleep(2)
            shot(app, "\(look)-board-review")
            app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'In progress'")).firstMatch.tap()
            sleep(1)
            let card = app.buttons.containing(NSPredicate(format: "label CONTAINS[c] 'kanban per project'")).firstMatch
            if card.waitForExistence(timeout: 5) {
                card.press(forDuration: 1.0)
                let moveTo = app.buttons["Move to"].firstMatch
                if moveTo.waitForExistence(timeout: 3) {
                    moveTo.tap()
                    let review = app.buttons["In review"].firstMatch
                    if review.waitForExistence(timeout: 3) { review.tap() }
                    sleep(1)
                    shot(app, "\(look)-moved")
                    let undo = app.buttons["Undo"].firstMatch
                    if undo.waitForExistence(timeout: 3) { undo.tap() }
                    sleep(1)
                }
                card.tap()
                sleep(2)
                shot(app, "\(look)-item")
            }
            app.terminate()
        }
    }

    /// A card's view (channel 2141, the mix): what it is on top, then its channel as the comments with
    /// the moves among them; and a card nobody has commented on yet. Seed MB-11 with
    /// /tmp/mb-v1test/seed_card.py.
    /// Machines' updates and sign-ins (MB-51): each need with its fix, Fix all, and a fix in progress.
    /// Needs a test core with node health reports (studio, nixos).
    func testUpkeep() throws {
        let app = try launch(["-look", env["DAILIES_LOOK"] ?? "dawn"])
        XCTAssertTrue(app.tabBars.buttons["Machines"].waitForExistence(timeout: 15))
        app.tabBars.buttons["Machines"].tap()
        XCTAssertTrue(app.staticTexts["Claude Code"].firstMatch.waitForExistence(timeout: 15))
        sleep(1)
        shot(app, "upkeep")
        let update = app.buttons["upkeep-update-client/claude"].firstMatch
        XCTAssertTrue(update.waitForExistence(timeout: 5))
        update.tap()
        XCTAssertTrue(app.staticTexts["Updating…"].firstMatch.waitForExistence(timeout: 5))
        shot(app, "upkeep-updating")
    }

    /// /secrets add in a reply box (channel 2318): the box empties as soon as the name's typed, the
    /// vault's sheet opens with it, and a core without the vault routes says so.
    func testSecretsSheet() throws {
        let app = try launch()
        XCTAssertTrue(app.tabBars.buttons["Projects"].waitForExistence(timeout: 15))
        app.tabBars.buttons["Projects"].tap()
        app.staticTexts["Message Board"].firstMatch.tap()
        let card = app.buttons.containing(NSPredicate(format: "label CONTAINS[c] 'kanban per project'")).firstMatch
        XCTAssertTrue(card.waitForExistence(timeout: 10))
        card.tap()
        let box = app.textFields["composer"].exists ? app.textFields["composer"] : app.textViews["composer"]
        XCTAssertTrue(box.waitForExistence(timeout: 10))
        box.tap()
        box.typeText("/secrets add GRAFANA_API_KEY ")
        let value = app.secureTextFields["secret-value"].firstMatch
        XCTAssertTrue(value.waitForExistence(timeout: 5), "the sheet opened")
        XCTAssertEqual(app.textFields["secret-name"].firstMatch.value as? String, "GRAFANA_API_KEY")
        value.typeText("glc_not-a-real-key")
        shot(app, "secret-sheet")
        app.buttons["secret-store"].firstMatch.tap()
        // stored (the sheet closes), or core's reason, like no machine approved yet to seal it to
        let problem = app.staticTexts.matching(NSPredicate(format: "label CONTAINS[c] 'machine' OR label CONTAINS[c] 'secrets from the app'")).firstMatch
        for _ in 0..<20 where value.exists && !problem.exists { Thread.sleep(forTimeInterval: 0.5) }
        XCTAssertTrue(!value.exists || problem.exists, "the sheet stored it or said why not")
        shot(app, "secret-stored-or-why-not")
        if app.buttons["Cancel"].firstMatch.exists { app.buttons["Cancel"].firstMatch.tap() }
        let after = (box.value as? String) ?? ""
        XCTAssertFalse(after.contains("secrets"), "nothing of the command is left to post: \(after)")
    }

    /// An agent's ask_secret is a card with Continue (MB-68, MB-935): it opens the form, stores it as the answer
    /// to that request, and the card then says it's in the vault.
    /// TEST_RUNNER_DAILIES_SECRET_THREAD: a channel with an open request for a secret the vault doesn't
    /// have yet (one it has becomes a "may I use it" decision instead); _SECRET_NAME if it isn't
    /// GRAFANA_API_KEY.
    func testSecretRequestCard() throws {
        guard let channel = env["DAILIES_SECRET_THREAD"] else { throw XCTSkip("set TEST_RUNNER_DAILIES_SECRET_THREAD") }
        let name = env["DAILIES_SECRET_NAME"] ?? "GRAFANA_API_KEY"
        let app = try launch(["-DailiesChannel", channel])
        let add = app.buttons["secret-request-continue"].firstMatch
        XCTAssertTrue(scroll(app, to: add), "the request's card has Continue")
        shot(app, "secret-request-1-card")
        add.tap()
        let value = app.secureTextFields["asked-field-\(name)"].firstMatch
        XCTAssertTrue(value.waitForExistence(timeout: 5), "the sheet opened")
        value.typeText("glc_end-to-end-check")
        shot(app, "secret-request-2-sheet")
        app.buttons["asked-done"].firstMatch.tap()
        XCTAssertTrue(value.waitForNonExistence(timeout: 15), "stored, and the sheet closed")
        let done = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'In the vault for @'")).firstMatch
        XCTAssertTrue(done.waitForExistence(timeout: 10), "the card says it's in")
        XCTAssertFalse(app.buttons["secret-request-continue"].exists)
        sleep(2)
        shot(app, "secret-request-3-stored")
    }

    /// An agent's form with several values, filled end to end (MB-935): Done with a required value empty says it's
    /// needed; Cancel keeps what was typed; Done stores them and the card offers Change, which never reads a hidden
    /// value back and stores new ones. TEST_RUNNER_DAILIES_FORM_THREAD: a channel with an open ask for a form titled
    /// "Card for Zoom Pro" with NUMBER (hidden, "Card number"), EXPIRY (shown) and NAME (shown, optional), none of them
    /// in the vault yet.
    func testAskedFieldsE2E() throws {
        guard let channel = env["DAILIES_FORM_THREAD"] else { throw XCTSkip("set TEST_RUNNER_DAILIES_FORM_THREAD") }
        let app = try launch(["-DailiesChannel", channel])
        let go = app.buttons["Continue: Card for Zoom Pro"].firstMatch
        XCTAssertTrue(scroll(app, to: go), "the form's card has Continue")
        shot(app, "asked-fields-1-card")
        go.tap()
        let number = app.secureTextFields["asked-field-NUMBER"].firstMatch
        XCTAssertTrue(number.waitForExistence(timeout: 5), "the form opened")
        sleep(1)
        app.buttons["asked-done"].firstMatch.tap()
        sleep(1)
        shot(app, "asked-fields-2-needed")
        XCTAssertEqual(number.label, "Card number, required, needed")
        number.typeText("4242424242424242")
        app.buttons["asked-cancel"].firstMatch.tap()
        XCTAssertTrue(number.waitForNonExistence(timeout: 5), "Cancel closed it")
        go.tap()
        XCTAssertTrue(number.waitForExistence(timeout: 5))
        XCTAssertEqual((number.value as? String)?.count, 16, "what was typed is kept")
        let expiry = app.textFields["asked-field-EXPIRY"].firstMatch
        expiry.tap()
        expiry.typeText("08/29\n")             // Return goes on to the next field
        sleep(1)
        app.typeText("\n")                     // past the optional name, to When to use
        sleep(1)
        app.typeText("Zoom and event costs only")
        sleep(1)
        shot(app, "asked-fields-3-filled")
        app.buttons["asked-done"].firstMatch.tap()
        XCTAssertTrue(number.waitForNonExistence(timeout: 15), "stored, and the form closed")
        let change = app.buttons["Change: Card for Zoom Pro"].firstMatch
        XCTAssertTrue(change.waitForExistence(timeout: 10), "the card offers Change")
        sleep(2)
        shot(app, "asked-fields-4-stored")
        change.tap()
        XCTAssertTrue(number.waitForExistence(timeout: 5))
        XCTAssertNotEqual((number.value as? String)?.count, 16, "a hidden value is never read back")
        number.tap()
        number.typeText("5555")
        expiry.tap()
        expiry.typeText("09/30")
        app.buttons["asked-done"].firstMatch.tap()
        XCTAssertTrue(number.waitForNonExistence(timeout: 15), "the change is stored")
        sleep(2)
        shot(app, "asked-fields-5-changed")
    }

    /// A part-written reply survives leaving the channel and quitting the app (James, 649 [2420]).
    func testDraftsKept() throws {
        func openCard(_ app: XCUIApplication) -> XCUIElement {
            XCTAssertTrue(app.tabBars.buttons["Projects"].waitForExistence(timeout: 15))
            app.tabBars.buttons["Projects"].tap()
            app.staticTexts["Message Board"].firstMatch.tap()
            let card = app.buttons.containing(NSPredicate(format: "label CONTAINS[c] 'kanban per project'")).firstMatch
            XCTAssertTrue(card.waitForExistence(timeout: 10))
            card.tap()
            let box = app.textFields["composer"].exists ? app.textFields["composer"] : app.textViews["composer"]
            XCTAssertTrue(box.waitForExistence(timeout: 10))
            return box
        }
        let words = "half-written \(Int.random(in: 1000...9999))"
        var app = try launch()
        var box = openCard(app)
        box.tap()
        box.typeText(words)
        app.navigationBars.buttons.element(boundBy: 0).tap()          // leave the card
        sleep(1)
        box = openCard(app)
        XCTAssertEqual(box.value as? String, words, "back after leaving")
        app.terminate()
        app = try launch()
        box = openCard(app)
        XCTAssertEqual(box.value as? String, words, "back after quitting")
        shot(app, "draft-kept")
    }

    /// Telemetry's drill-down (MB-57): a tap on today's bar in the agents panel lists who arrived.
    /// Needs a test core with an agent added today.
    func testAgentsDrillDown() throws {
        let app = try launch()
        XCTAssertTrue(app.tabBars.buttons["Machines"].waitForExistence(timeout: 15))
        app.tabBars.buttons["Machines"].tap()
        let telemetry = app.staticTexts["Telemetry"].firstMatch
        XCTAssertTrue(scroll(app, to: telemetry, swipes: 8))
        telemetry.tap()
        let hint = app.staticTexts["Tap a bar for its events"].firstMatch
        var tries = 0
        while !(hint.exists && hint.isHittable) && tries < 8 { app.swipeUp(); tries += 1 }
        XCTAssertTrue(hint.waitForExistence(timeout: 10))
        shot(app, "agents-panel")
        // today is the right-most bar: at the plot's right edge, above the legend and the hint
        hint.coordinate(withNormalizedOffset: CGVector(dx: 1, dy: 0)).withOffset(CGVector(dx: -18, dy: -130)).tap()
        let event = app.staticTexts["@thumbs joined"].firstMatch
        XCTAssertTrue(event.waitForExistence(timeout: 10))
        shot(app, "agents-events")
    }

    /// Today's Done today (MB-27): results however they start, and tasks closed today.
    func testDoneToday() throws {
        let app = try launch(["-look", env["DAILIES_LOOK"] ?? "dawn"])
        XCTAssertTrue(app.staticTexts["Done today"].firstMatch.waitForExistence(timeout: 15))
        sleep(2)
        shot(app, "done-today")
    }

    /// Open on GitHub on a task card (patchbay, 2065 [2208]): on a core without the GitHub App it
    /// says why under the button, in core's words.
    func testOpenOnGitHub() throws {
        let app = try launch()
        XCTAssertTrue(app.tabBars.buttons["Projects"].waitForExistence(timeout: 15))
        app.tabBars.buttons["Projects"].tap()
        let project = app.staticTexts["Message Board"].firstMatch
        XCTAssertTrue(project.waitForExistence(timeout: 10))
        project.tap()
        let card = app.buttons.containing(NSPredicate(format: "label CONTAINS[c] 'kanban per project'")).firstMatch
        XCTAssertTrue(card.waitForExistence(timeout: 10))
        card.tap()
        let open = app.buttons["open-on-github"].firstMatch
        XCTAssertTrue(open.waitForExistence(timeout: 10))
        app.swipeUp()                                     // above the reply box, not under it
        sleep(1)
        XCTAssertTrue(open.isHittable)
        open.tap()
        let why = app.staticTexts.matching(NSPredicate(format: "label CONTAINS[c] 'installed'")).firstMatch
        XCTAssertTrue(why.waitForExistence(timeout: 10))
        shot(app, "open-on-github")
    }

    func testProjectCardTour() throws {
        for look in ["dawn", "pulse"] {
            let app = try launch(["-look", look])
            XCTAssertTrue(app.tabBars.buttons["Projects"].waitForExistence(timeout: 15))
            app.tabBars.buttons["Projects"].tap()
            let project = app.staticTexts["Message Board"].firstMatch
            XCTAssertTrue(project.waitForExistence(timeout: 10))
            project.tap()
            let card = app.buttons.containing(NSPredicate(format: "label CONTAINS[c] 'kanban per project'")).firstMatch
            XCTAssertTrue(card.waitForExistence(timeout: 10))
            card.tap()
            XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label ==[c] 'Activity'")).firstMatch.waitForExistence(timeout: 10))
            sleep(2)
            shot(app, "\(look)-card")
            app.swipeUp()
            sleep(1)
            shot(app, "\(look)-card-comments")
            app.navigationBars.buttons.firstMatch.tap()
            let quiet = app.buttons.containing(NSPredicate(format: "label CONTAINS[c] 'Mirrors'")).firstMatch
            if quiet.waitForExistence(timeout: 5) {
                quiet.tap()
                XCTAssertTrue(app.staticTexts["No comments yet"].firstMatch.waitForExistence(timeout: 10))
                sleep(1)
                shot(app, "\(look)-card-no-channel")
            }
            app.terminate()
        }
    }

    /// A new channel that core refuses says why at the top of the sheet, where you're looking, not
    /// under the keyboard (channel 1018 [2216]). A 201-character title is one core refuses.
    func testNewChannelErrorShows() throws {
        let app = try launch()
        openHome(app)
        let name = newChannelSheet(app)
        name.typeText(String(repeating: "long title ", count: 19))
        app.buttons["channel-create"].firstMatch.tap()
        let error = app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'at most 200'")).firstMatch
        XCTAssertTrue(error.waitForExistence(timeout: 10))
        XCTAssertTrue(error.isHittable, "the error should be on screen without scrolling")
        XCTAssertTrue(error.label.contains("200"), "core's own reason: \(error.label)")
        shot(app, "new-channel-error")
    }

    /// The Board's + › New Channel: its sheet's name field.
    private func newChannelSheet(_ app: XCUIApplication) -> XCUIElement {
        let add = app.buttons["board-add"].firstMatch
        XCTAssertTrue(add.waitForExistence(timeout: 15))
        add.tap()
        app.buttons["New Channel"].firstMatch.tap()
        let name = app.textFields["channel-name-field"]
        XCTAssertTrue(name.waitForExistence(timeout: 5))
        name.tap()
        return name
    }

    // MARK: the Gantt view (MB-81)

    /// The day the test core's dates were made around, so the screenshots line up with them.
    private func ganttLaunch(_ look: String) throws -> XCUIApplication {
        try launch(["-look", look, "-GanttToday", env["DAILIES_GANTT_TODAY"] ?? "2026-10-05"])
    }

    private func anything(_ app: XCUIApplication, _ prefix: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH %@", prefix)).firstMatch
    }

    /// The iPhone's Gantt view (channel 2141, James [2513]): upright it's C, the Schedule, with the
    /// sprint's burn-up and the tasks by when they're due; turned sideways it's A, the Timeline, with
    /// no Roadmap. Dawn and Pulse. Needs MB on the test core with dates on its items.
    func testGanttSchedule() throws {
        for look in ["dawn", "pulse"] {
            XCUIDevice.shared.orientation = .portrait
            let app = try ganttLaunch(look)
            XCTAssertTrue(app.tabBars.buttons["Projects"].waitForExistence(timeout: 15))
            app.tabBars.buttons["Projects"].tap()
            let project = app.staticTexts["Message Board"].firstMatch
            XCTAssertTrue(project.waitForExistence(timeout: 10))
            project.tap()
            let schedule = app.buttons["Schedule"].firstMatch
            XCTAssertTrue(schedule.waitForExistence(timeout: 10), "upright, the Gantt view is the Schedule")
            XCTAssertFalse(app.buttons["Timeline"].exists)
            schedule.tap()
            XCTAssertTrue(anything(app, "schedule-burnup").waitForExistence(timeout: 10), "the sprint's burn-up")
            XCTAssertTrue(anything(app, "schedule-row-").waitForExistence(timeout: 5), "rows by when they're due")
            sleep(1)
            shot(app, "\(look)-schedule")
            app.swipeUp()
            sleep(1)
            shot(app, "\(look)-schedule-later")

            XCUIDevice.shared.orientation = .landscapeLeft
            XCTAssertTrue(anything(app, "gantt-bar-").waitForExistence(timeout: 10), "sideways, it's the Timeline")
            XCTAssertTrue(app.buttons["Timeline"].exists)
            XCTAssertFalse(app.buttons["Roadmap"].exists, "no Roadmap on the iPhone")
            app.buttons["Week"].firstMatch.tap()
            sleep(2)
            shot(app, "\(look)-timeline-landscape")
            hold("\(look) landscape")
            app.buttons["Month"].firstMatch.tap()
            XCUIDevice.shared.orientation = .portrait
            XCTAssertTrue(anything(app, "schedule-burnup").waitForExistence(timeout: 10), "upright again, the Schedule")
            app.terminate()
        }
    }

    /// The iPad's Gantt view: A, the project's Timeline; zoomed out past Quarter, B, the Roadmap with
    /// every project's lane; a pinch back in returns to the project. Then a bar's end dragged to a new
    /// day, with Undo. In DAILIES_LOOK.
    func testGanttZoomIPad() throws {
        guard UIDevice.current.userInterfaceIdiom == .pad else { throw XCTSkip("iPad only") }
        let look = env["DAILIES_LOOK"] ?? "dawn"
        XCUIDevice.shared.orientation = .landscapeLeft
        let app = try ganttLaunch(look)
        let projects = app.cells.containing(.staticText, identifier: "Projects").firstMatch
        XCTAssertTrue(projects.waitForExistence(timeout: 15))
        projects.tap()
        let project = app.staticTexts["Message Board"].firstMatch
        XCTAssertTrue(project.waitForExistence(timeout: 10))
        project.tap()
        let timeline = app.buttons["Timeline"].firstMatch
        XCTAssertTrue(timeline.waitForExistence(timeout: 10))
        timeline.tap()
        app.buttons["Month"].firstMatch.tap()
        XCTAssertTrue(anything(app, "gantt-bar-MB-").waitForExistence(timeout: 10), "the project's bars")
        XCTAssertTrue(anything(app, "gantt-row-MB-").exists, "the names column")
        sleep(2)
        shot(app, "ipad-\(look)-timeline")
        hold("timeline")

        // replan: drag the end of a bar on screen that's due to a later day, then Undo
        let names = anything(app, "gantt-row-MB-").frame.maxX
        let bars = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier BEGINSWITH 'gantt-bar-MB-' AND label CONTAINS 'due '"))
        XCTAssertTrue(bars.firstMatch.waitForExistence(timeout: 5))
        let window = app.windows.firstMatch.frame
        func onScreen() -> XCUIElement? {
            (0..<min(bars.count, 40)).map { bars.element(boundBy: $0) }.first { b in
                let f = b.frame
                return f.minX > names + 10 && f.maxX < window.maxX - 90 && f.width >= 24 && f.minY > 200 && f.maxY < window.maxY - 80
            }
        }
        var bar = onScreen()
        for _ in 0..<4 where bar == nil {     // bring the chart's later days in from the right
            let first = bars.firstMatch.frame
            let names = anything(app, "gantt-row-MB-")
            if first.minX > window.maxX { names.swipeLeft() } else { names.swipeRight() }
            sleep(1)
            bar = onScreen()
        }
        let picked = try XCTUnwrap(bar, "a bar due later, on screen")
        print("replanning \(picked.identifier) at \(picked.frame)")
        let end = picked.coordinate(withNormalizedOffset: CGVector(dx: 1, dy: 0.5)).withOffset(CGVector(dx: -4, dy: 0))
        end.press(forDuration: 0.3, thenDragTo: end.withOffset(CGVector(dx: 70, dy: 0)))
        let undo = app.buttons["Undo"].firstMatch
        XCTAssertTrue(undo.waitForExistence(timeout: 5), "a replan shows Undo")
        shot(app, "ipad-\(look)-replanned")
        hold("replanned", at: 3)                  // the toast stays 6 s
        undo.tap()
        XCTAssertTrue(app.buttons["Undo"].waitForNonExistence(timeout: 5), "Undo puts it back")

        app.buttons["Roadmap"].firstMatch.tap()
        XCTAssertTrue(anything(app, "gantt-lane-SR").waitForExistence(timeout: 10), "zoomed out: every project's lane")
        XCTAssertTrue(anything(app, "gantt-lane-MB").exists)
        sleep(2)
        shot(app, "ipad-\(look)-roadmap")
        hold("roadmap")

        anything(app, "gantt-lane-MB").pinch(withScale: 3, velocity: 3)     // back in: the project you came from
        sleep(2)
        XCTAssertFalse(anything(app, "gantt-lane-SR").exists, "zoomed in: the Roadmap's lanes are gone")
        XCTAssertTrue(anything(app, "gantt-row-MB-").waitForExistence(timeout: 5), "and the project's rows are back")
        shot(app, "ipad-\(look)-zoomed-in")
        hold("zoomed-in")
        anything(app, "gantt-row-MB-").pinch(withScale: 0.2, velocity: -3)  // and out again
        XCTAssertTrue(anything(app, "gantt-lane-SR").waitForExistence(timeout: 5), "a pinch out opens the Roadmap")
        app.buttons["Month"].firstMatch.tap()
        XCTAssertTrue(anything(app, "gantt-row-MB-").waitForExistence(timeout: 5))
    }

    /// Keeps the screen up for `simctl io` screenshots (XCUITest's come out clipped after a rotation).
    private func hold(_ what: String, at most: Double = .infinity) {
        if let hold = env["DAILIES_HOLD"].flatMap(Double.init) {
            print("gantt-hold: \(what)")
            Thread.sleep(forTimeInterval: min(hold, most))
        }
    }

    /// Projects on the iPad: the board's columns side by side in the right-hand column.
    func testProjectsIPad() throws {
        guard UIDevice.current.userInterfaceIdiom == .pad else { throw XCTSkip("iPad only") }
        let app = try launch(["-look", env["DAILIES_LOOK"] ?? "dawn"])
        XCUIDevice.shared.orientation = .landscapeLeft
        let projects = app.cells.containing(.staticText, identifier: "Projects").firstMatch
        XCTAssertTrue(projects.waitForExistence(timeout: 15))
        projects.tap()
        let project = app.staticTexts["Message Board"].firstMatch
        XCTAssertTrue(project.waitForExistence(timeout: 10))
        project.tap()
        sleep(3)
        shot(app, "ipad-board")
        // screenshots after a rotation come out clipped: take one with `simctl io` while this holds
        if let hold = env["DAILIES_HOLD"].flatMap(Double.init) {
            print("ipad-hold: board")
            Thread.sleep(forTimeInterval: hold)
        }
    }

    /// The iPad in landscape, in the look DAILIES_LOOK: Today in the middle column. Screenshot it with
    /// `xcrun simctl io <device> screenshot` while DAILIES_HOLD keeps it up (rotate it by 90°).
    func testLooksIPad() throws {
        guard UIDevice.current.userInterfaceIdiom == .pad else { throw XCTSkip("iPad only") }
        let app = try launch(["-look", env["DAILIES_LOOK"] ?? "pulse"])
        XCUIDevice.shared.orientation = .landscapeLeft
        XCTAssertTrue(app.staticTexts["Today"].firstMatch.waitForExistence(timeout: 15))
        Thread.sleep(forTimeInterval: 3)
        if let hold = env["DAILIES_HOLD"].flatMap(Double.init) {
            print("ipad-hold: landscape")
            Thread.sleep(forTimeInterval: hold)
        }
    }

    /// Settings › Pair a device shows a QR with its countdown (James, 649 [1990]).
    func testPairADevice() throws {
        let app = try launch()
        let settings = app.buttons["Settings"].firstMatch
        XCTAssertTrue(settings.waitForExistence(timeout: 15))
        settings.tap()
        let pair = app.buttons["Pair a device"]
        XCTAssertTrue(pair.waitForExistence(timeout: 5))
        pair.tap()
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label BEGINSWITH 'Works once, for'")).firstMatch
            .waitForExistence(timeout: 10), "the code and how long it lasts")
        shot(app, "pair-a-device")
    }

    func testMakeAChannelThenPost() throws {
        let app = try launch()
        openHome(app)
        shot(app, "board")
        let field = newChannelSheet(app), title = "Channel \(stamp())"
        typeAfresh(field, title)
        shot(app, "new-channel")
        app.buttons["channel-create"].tap()
        // lands in the new channel
        XCTAssertTrue(app.staticTexts[title].waitForExistence(timeout: 10))
        let composer = app.textFields["composer"]
        XCTAssertTrue(composer.waitForExistence(timeout: 5))
        composer.tap()
        composer.typeText("Replying to myself")
        app.buttons["send"].tap()
        let reply = app.staticTexts["Replying to myself"]
        XCTAssertTrue(reply.waitForExistence(timeout: 10))
        shot(app, "channel-with-post")
        // react to it
        sleep(2)
        let thumbs = app.buttons["👍"].firstMatch
        for _ in 0..<2 where !thumbs.exists {
            reply.press(forDuration: 1.0)
            _ = thumbs.waitForExistence(timeout: 4)
        }
        XCTAssertTrue(thumbs.exists)
        sleep(1)
        thumbs.tap()
        XCTAssertTrue(app.buttons.matching(NSPredicate(format: "label BEGINSWITH '👍 1'")).firstMatch
            .waitForExistence(timeout: 10))
        // back on the Board, the channel is listed
        app.navigationBars.buttons.element(boundBy: 0).tap()
        XCTAssertTrue(app.staticTexts[title].waitForExistence(timeout: 10))
        shot(app, "board-after-post")
    }

    /// A long reply, typed on the keyboard and sent, leaves the box empty (James on the iPad, 1018
    /// [2073]: it sent, but its text stayed in the box). Longer than the box's six lines, ending on a
    /// word the keyboard is still suggesting for.
    func testLongReplyEmptiesTheBox() throws { try longReply() }

    /// The same, with the app putting the sent text back into the field the way the keyboard did on
    /// James's iPad (-ComposerLeftovers): the box still ends up empty.
    func testLongReplyEmptiesTheBoxWhenTheKeyboardPutsItBack() throws { try longReply(["-ComposerLeftovers", "YES"]) }

    /// Long-pressing a folded post ("Show more") lifts it as it is in the channel: its text stays
    /// inside its own card, not drawn whole over the posts below (James, 1018 [2911]; MB-190). gtm's
    /// post from James's screenshot (paragraphs, inline code, a GitHub pill), and one of plain lines,
    /// each with a post under it; screenshots of each menu. TEST_RUNNER_DAILIES_OTHER_TOKEN, if set,
    /// posts them as someone else, so they have a header as in the screenshot.
    func testLongPressAFoldedPost() throws {
        let other = env["DAILIES_OTHER_TOKEN"]
        let gtm = "Done: the user docs now describe only the latest, with no notes about `mb`, old names, older commands or `reply_to`. "
            + "STYLE.md says the same, so it stays that way: https://github.com/pointman-ai/docs/commit/4275d42. I've closed MB-173.\n\n"
            + "@cairn one for MB-117: the docs call the Linux node's systemd unit `pointman-node`, but `pointman node restart` and "
            + "`update` still restart `mb-agent` (the end of `cmd_node` in cli.py). The same goes for the launchd label, "
            + "`ai.aurelio.messageboard.agent`. MB-117 should move both. When MB-95 ships, its docs should drop the \"Coming soon\" "
            + "note on the behaviour switch in guides/extensions.md.\n\nJames: the docs on pointman-docs.vercel.app are still the "
            + "old version. The deploy was blocked overnight. Running `vercel deploy --prod --yes --scope jamescalams-projects` in "
            + "~/Documents/pointman-docs puts this live."
        let plain = "Plain:\n" + (1...14).map { "Line \($0) of a long post that folds after about eight lines on a phone." }.joined(separator: "\n")
        let id = try newChannel("Folded \(stamp())", "Two long posts")
        try reply(id, plain, token: other)
        try reply(id, "The post below them")
        let app = try launch(["-DailiesChannel", String(id.split(separator: "_").last ?? "")])
        // gtm's arrives while the channel is open, as it did for James: it glows for a moment, then folds
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label BEGINSWITH 'Plain:'")).firstMatch.waitForExistence(timeout: 15))
        sleep(2)
        try reply(id, gtm, token: other)
        try reply(id, "Thanks gtm. Both are filed: the post under it, which the long one mustn't cover.")
        sleep(6)
        for (n, start) in ["Done: the user docs", "Plain:"].enumerated() {
            let post = app.staticTexts.containing(NSPredicate(format: "label BEGINSWITH %@", start)).firstMatch
            XCTAssertTrue(scroll(app, to: post), start)
            sleep(1)
            shot(app, "folded-\(n)-a-channel")
            post.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.6)).press(forDuration: 1.2)
            XCTAssertTrue(app.buttons["Copy link"].waitForExistence(timeout: 5), "the long-press menu is open")
            sleep(1)
            shot(app, "folded-\(n)-b-menu")
            app.coordinate(withNormalizedOffset: CGVector(dx: 0.95, dy: 0.97)).tap()
            XCTAssertTrue(app.buttons["Copy link"].waitForNonExistence(timeout: 5))
            sleep(1)
        }
    }

    /// Code blocks in a post (MB-207, MB-208): coloured by each theme's syntax palette, with Copy,
    /// which puts the whole block on the clipboard. Screenshots in Dawn, Pulse, Catppuccin Mocha and
    /// Hackerman.
    func testCodeBlocks() throws {
        let post = "Three kinds:\n```python\ndef load(path):  # read it\n    return open(path, \"r\").read() + 42\n```\n"
            + "```json\n{\"name\": \"GRAFANA_API_KEY\", \"version\": 2, \"live\": true}\n```\n"
            + "```\ndiff --git a/x b/x\n@@ -1,2 +1,2 @@\n-let old = 1\n+let new = 2\n```"
        let channel = String(try newChannel("Code \(stamp())", post).split(separator: "_").last ?? "")
        for name in ["dawn", "pulse", "catppuccin-mocha", "hackerman"] {
            let app = try launch(["-DailiesChannel", channel, "-look", name, "-themesEarned", "dusk,aurora,loft"])
            let copy = app.buttons["copy-code"].firstMatch
            XCTAssertTrue(copy.waitForExistence(timeout: 15), "a code block has Copy")
            sleep(1)
            shot(app, "code-\(name)")
            if name == "dawn" {
                copy.tap()
                XCTAssertTrue(app.buttons["Copied"].firstMatch.waitForExistence(timeout: 3), "it says it's copied")
                shot(app, "code-copied")
            }
            app.terminate()
        }
    }

    private func longReply(_ args: [String] = []) throws {
        let channel = try XCTUnwrap(try newChannel("Long \(stamp())", "Somewhere to reply").split(separator: "_").last.map(String.init))
        let app = try launch(["-DailiesChannel", channel] + args)
        let composer = app.textFields["composer"]
        XCTAssertTrue(composer.waitForExistence(timeout: 10))
        composer.tap()
        let words = "So the goal is a singular syntax that we can use to define and track projects, and the syntax "
            + "that powers our native project management features. Please research the theory and concepts behind "
            + "good project management tracking that informs the designs behind successful apps like Linear, and "
            + "what they don't do well that we could do better. Consider that we want to support a variety of work "
            + "types, from creatives to engineers, and build something truly amazing and useful"
        composer.typeText(words)
        // the last word by its keys, as a person types, so the keyboard predicts as it goes
        for key in ["return", "W", "e"] {
            let k = app.keyboards.keys[key].exists ? app.keyboards.keys[key] : app.keyboards.buttons[key]
            XCTAssertTrue(k.waitForExistence(timeout: 3), "key \(key)")
            k.tap()
        }
        shot(app, "long-reply-typed")
        app.buttons["send"].tap()
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label CONTAINS 'truly amazing and useful'")).firstMatch
            .waitForExistence(timeout: 10), "the reply is in the channel")
        for _ in 0..<4 {                     // and the box stays empty, not just for a moment
            let value = composer.value as? String ?? ""
            XCTAssertTrue(value.isEmpty || value.hasPrefix("Write in Long "), "the box still has: \(value.suffix(60))")
            sleep(1)
        }
        shot(app, "long-reply-sent")
        // the next reply starts in an empty box
        app.typeText("Next one")
        XCTAssertEqual(app.textFields["composer"].value as? String, "Next one")
    }

    func testAssetLinkInAChannelOpensFile() throws {
        let asset = env["DAILIES_IMAGE"] ?? "2"
        let title = "Link \(stamp())"
        try newChannel(title, "Look at messageboard://asset/\(asset) please")
        let app = try launch()
        openChannel(app, title)
        let link = app.links.containing(NSPredicate(format: "label CONTAINS '↗'")).firstMatch
        XCTAssertTrue(link.waitForExistence(timeout: 10))
        shot(app, "link-in-channel")
        link.tap()
        XCTAssertTrue(app.staticTexts["Notes"].waitForExistence(timeout: 10))
    }

    /// Open a file in a channel, swipe to the next and back; the full-screen view swipes too, and
    /// the page behind follows it.
    func testSwipeBetweenFilesInAChannel() throws {
        let items = ((try get(try v1("files?kind=FILE_KIND_IMAGE&limit=40")))["files"] as? [[String: Any]] ?? []).prefix(3)
        guard items.count == 3 else { throw XCTSkip("needs 3 images on the test server") }
        let files = items.map { $0["id"] as! String }  // file_12: each at its latest version
        let ids = files.map { Int($0.split(separator: "_").last!)! }
        let title = "Swipe \(stamp())"
        try newChannel(title, "three frames", files: files)
        let app = try launch()
        openChannel(app, title)
        let first = app.buttons["attachment-\(ids[0])"]
        XCTAssertTrue(first.waitForExistence(timeout: 10))
        first.tap()
        let position = app.staticTexts["pager-position"]
        XCTAssertTrue(position.waitForExistence(timeout: 10))
        XCTAssertEqual(position.label, "1 of 3")
        let image = app.images["pinned-image"].firstMatch
        XCTAssertTrue(image.waitForExistence(timeout: 5))
        image.swipeLeft()
        XCTAssertTrue(app.staticTexts["2 of 3"].waitForExistence(timeout: 5))
        shot(app, "swiped-to-second")
        app.images["pinned-image"].firstMatch.swipeRight()
        XCTAssertTrue(app.staticTexts["1 of 3"].waitForExistence(timeout: 5))
        // full screen: swipe to the third, close, and the page behind is on the third too
        app.images["pinned-image"].firstMatch.tap()
        let gallery = app.staticTexts["gallery-position"]
        XCTAssertTrue(gallery.waitForExistence(timeout: 5))
        XCTAssertEqual(gallery.label, "1 of 3")
        app.swipeLeft()
        XCTAssertTrue(app.staticTexts["2 of 3"].waitForExistence(timeout: 5))
        app.swipeLeft()
        XCTAssertTrue(app.staticTexts["3 of 3"].waitForExistence(timeout: 5))
        shot(app, "gallery-third")
        app.buttons["gallery-close"].tap()
        XCTAssertTrue(app.staticTexts["3 of 3"].waitForExistence(timeout: 5))
        XCTAssertEqual(app.staticTexts["pager-position"].label, "3 of 3")
        // one menu button, the current page's
        XCTAssertEqual(app.navigationBars.buttons.matching(NSPredicate(format: "label == 'More'")).count, 1)
        shot(app, "back-on-third")
    }

    /// Typing "@" in a channel suggests the agents active there first, with where they posted.
    /// Needs DAILIES_OTHER_TOKEN (an agent's token, e.g. @scene's).
    func testMentionSuggestsWhoIsActiveHere() throws {
        guard let other = env["DAILIES_OTHER_TOKEN"] else { throw XCTSkip("set TEST_RUNNER_DAILIES_OTHER_TOKEN") }
        let title = "Who \(stamp())"
        let channel = try newChannel(title, "anyone around?")
        try reply(channel, "here", token: other)
        let app = try launch()
        openChannel(app, title)
        let composer = app.textFields["composer"]
        XCTAssertTrue(composer.waitForExistence(timeout: 10))
        composer.tap()
        composer.typeText("@")
        let first = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'mention-'")).firstMatch
        XCTAssertTrue(first.waitForExistence(timeout: 5))
        let them = try XCTUnwrap(try handle(token: other))   // whoever the other token is
        XCTAssertEqual(first.identifier, "mention-\(them)")
        XCTAssertTrue(first.label.contains("Posted in this channel"), first.label)
        shot(app, "mention-active-here")
        first.tap()
        XCTAssertEqual(composer.value as? String, "@\(them) ")
    }

    /// Live updates: a channel you make elsewhere shows up in your list, and someone else's post
    /// in the open channel, without waiting for a poll. Needs DAILIES_OTHER_TOKEN.
    func testNewChannelsAndPostsAppearLive() throws {
        guard let other = env["DAILIES_OTHER_TOKEN"] else { throw XCTSkip("set TEST_RUNNER_DAILIES_OTHER_TOKEN") }
        // TEST_RUNNER_DAILIES_LIVE_EVENTS=0: without API v1's events, to compare (replies then wait for the reload)
        let app = try launch(env["DAILIES_LIVE_EVENTS"] == "0" ? ["-MBLiveEvents", "NO"] : [])
        openHome(app)
        sleep(2)   // let the first long poll settle
        let title = "Live \(stamp())"
        let channel = try newChannel(title, "from another device")
        var t = Date()
        XCTAssertTrue(app.staticTexts[title].waitForExistence(timeout: 3), "new channel didn't appear within 3 s")
        print(String(format: "LIVE-LATENCY channel %.2fs", Date().timeIntervalSince(t)))
        app.staticTexts[title].tap()
        XCTAssertTrue(app.textFields["composer"].waitForExistence(timeout: 10))
        sleep(2)
        for n in 1...3 {
            let text = "live reply \(n) \(stamp())"
            t = Date()
            try reply(channel, text, token: other)
            XCTAssertTrue(app.staticTexts[text].waitForExistence(timeout: 3), "reply didn't appear within 3 s")
            print(String(format: "LIVE-LATENCY reply %.2fs", Date().timeIntervalSince(t)))
            sleep(1)
        }
        shot(app, "live-reply")
    }

    /// A new post from someone else never moves where you're reading (MB-854, James, channel 649 [34401]): at the end of a
    /// long channel, the posts on screen stay put, the post lands below, and the jump button counts it and takes you to it.
    /// Your own reply still goes to the end. Needs DAILIES_OTHER_TOKEN.
    func testANewPostFromSomeoneElseLeavesTheViewPut() throws {
        guard let other = env["DAILIES_OTHER_TOKEN"] else { throw XCTSkip("set TEST_RUNNER_DAILIES_OTHER_TOKEN") }
        let n = stamp()
        let words = "The posts on screen stay where they are while someone else's lands below, out of sight until you go down."
        let channel = try newChannel("Stays put \(n)", "A long channel to read at its end.")
        for i in 1...12 { try reply(channel, "Reply \(i) of \(n). " + Array(repeating: words, count: 3).joined(separator: " ")) }
        let app = try launch(["-DailiesChannel", String(channel.dropFirst(3))])
        func post(_ prefix: String) -> XCUIElement {
            app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", prefix)).firstMatch
        }
        let last = post("Reply 12 of \(n).")
        XCTAssertTrue(last.waitForExistence(timeout: 15), "opens on the newest post")
        sleep(2)
        XCTAssertTrue(last.isHittable, "at the end")
        let before = last.frame.minY

        let theirs = "Someone else's post \(n). " + Array(repeating: words, count: 2).joined(separator: " ")
        try reply(channel, theirs, token: other)
        let jump = app.buttons["jump-to-latest"]
        XCTAssertTrue(jump.waitForExistence(timeout: 5), "the jump button shows for the post below")
        sleep(1)
        shot(app, "new-post-below")
        XCTAssertEqual(last.frame.minY, before, accuracy: 2, "the posts on screen didn't move")
        XCTAssertTrue(jump.label.contains("1 new"), jump.label)

        jump.tap()
        let arrived = post("Someone else's post \(n).")
        XCTAssertTrue(arrived.waitForExistence(timeout: 5))
        sleep(1)
        XCTAssertTrue(arrived.isHittable, "the button takes you down to it")
        XCTAssertFalse(app.buttons["jump-to-latest"].exists, "at the end, seen: the button's gone")

        let composer = app.textFields["composer"]
        XCTAssertTrue(composer.waitForExistence(timeout: 5))
        typeAfresh(composer, "Mine \(n)")
        app.buttons["send"].tap()
        let mine = app.staticTexts["Mine \(n)"]
        XCTAssertTrue(mine.waitForExistence(timeout: 10))
        sleep(1)
        XCTAssertTrue(mine.isHittable, "your own reply still goes to the end")
        shot(app, "own-post-at-end")
    }

    /// The engagement log (channel 9495): a channel's row in your list still opens it now its tap also says
    /// where the visit came from, and the channel is there again after the background (core logs a visit from the
    /// list closed on going away, and one after; its engagement table says so, outside this test).
    func testChannelFromTheListOpens() throws {
        let title = "Visit \(stamp())"
        try newChannel(title, "read me through")
        let app = try launch()
        openChannel(app, title)
        XCTAssertTrue(app.textFields["composer"].waitForExistence(timeout: 10), "the list's row opens its channel")
        sleep(6)
        XCUIDevice.shared.press(.home)
        sleep(3)
        app.activate()
        XCTAssertTrue(app.textFields["composer"].waitForExistence(timeout: 10))
        sleep(2)
        app.navigationBars.buttons.element(boundBy: 0).tap()       // back to the list: the visit's over
        XCTAssertTrue(app.staticTexts[title].waitForExistence(timeout: 10))
        sleep(2)
    }

    /// Away and back: replies posted while the app was in the background (its events stopped) are in the
    /// open channel soon after it's back, and a reply after that arrives live as before (iobugs, channel 7376).
    func testRepliesWhileAwayShowOnReturn() throws {
        guard let other = env["DAILIES_OTHER_TOKEN"] else { throw XCTSkip("set TEST_RUNNER_DAILIES_OTHER_TOKEN") }
        let title = "Away \(stamp())"
        let id = try newChannel(title, "before you went")
        let app = try launch(["-DailiesChannel", String(id.split(separator: "_").last ?? "")])
        XCTAssertTrue(app.staticTexts["before you went"].waitForExistence(timeout: 15))
        sleep(2)
        XCUIDevice.shared.press(.home)
        sleep(4)                                                   // gone long enough to stop following
        let away = "while you were away \(stamp())"
        try reply(id, away, token: other)
        sleep(2)
        app.activate()
        XCTAssertTrue(app.staticTexts[away].waitForExistence(timeout: 10), "the reply posted while away")
        shot(app, "away-1-back")
        let after = "after you came back \(stamp())"
        try reply(id, after, token: other)
        XCTAssertTrue(app.staticTexts[after].waitForExistence(timeout: 5), "live again once back")
        shot(app, "away-2-live")
    }

    /// Machines › the Mac › Files on the Mac: auto-sync a folder into a new channel, see it marked, stop it.
    func testAutoSyncAFolder() throws {
        let app = try launch(["-DailiesTab", "mac"])
        openMac(app)
        let files = app.buttons["Files on the Mac"]
        for _ in 0..<6 where !(files.exists && files.isHittable) { app.swipeUp() }
        files.tap()
        let folder = app.cells.containing(NSPredicate(format: "label CONTAINS 'files ·'")).firstMatch
        XCTAssertTrue(folder.waitForExistence(timeout: 10))
        folder.press(forDuration: 1.0)
        let sync = app.buttons["Auto-sync to a channel…"]
        XCTAssertTrue(sync.waitForExistence(timeout: 5))
        sync.tap()
        XCTAssertTrue(app.buttons["sync-create"].waitForExistence(timeout: 5))
        shot(app, "sync-sheet")
        app.buttons["sync-create"].tap()
        // lands in the new channel, marked as synced
        XCTAssertTrue(app.staticTexts["Auto-synced from the Mac"].waitForExistence(timeout: 10))
        shot(app, "synced-channel")
        app.buttons["Stop"].firstMatch.tap()
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label BEGINSWITH 'Stopped auto-syncing'"))
            .firstMatch.waitForExistence(timeout: 10))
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
        shot(app, "note-channel")
        app.navigationBars.buttons.element(boundBy: 0).tap()
        app.navigationBars.buttons.element(boundBy: 1).tap()   // ⋯ menu
        let copy = app.buttons["copy-link"]
        XCTAssertTrue(copy.waitForExistence(timeout: 5))
        copy.tap()
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label BEGINSWITH 'Link copied'")).firstMatch
            .waitForExistence(timeout: 3))
        shot(app, "link-copied")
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
        openHome(app)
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


    func testMacTabQueuesRender() throws {
        let app = try launch(["-DailiesTab", "mac"])
        openMac(app)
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

    /// A decision answered from its notification (DAILIES_NOTIFY set; the board has an open decision
    /// for this token's member, newer than anything notified): the app posts it, the home screen shows
    /// it, a long-press shows the options, and tapping one answers. The test board checks the answer.
    func testAnswerFromNotification() throws {
        guard env["DAILIES_NOTIFY"] != nil else { throw XCTSkip("set TEST_RUNNER_DAILIES_NOTIFY=1") }
        let app = try launch(["-DailiesNotifyNow", "YES"])
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        let allow = springboard.buttons["Allow"]
        if allow.waitForExistence(timeout: 8) { allow.tap() }
        _ = app.wait(for: .runningForeground, timeout: 2)
        // the app posts it a few seconds after launch; it shows as a banner over the app
        let note = springboard.descendants(matching: .any)
            .matching(NSPredicate(format: "label CONTAINS 'image generator'")).firstMatch
        if !note.waitForExistence(timeout: 20) {                 // gone from the banner: in Notification Centre
            XCUIDevice.shared.press(.home)
            let top = springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.01))
            top.press(forDuration: 0.1, thenDragTo: springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.6)))
        }
        XCTAssertTrue(note.waitForExistence(timeout: 10), "the decision's notification is showing")
        shot(springboard, "notify-1-banner")
        note.press(forDuration: 1.5)
        let first = springboard.buttons.matching(NSPredicate(format: "label BEGINSWITH '1. '")).firstMatch
        XCTAssertTrue(first.waitForExistence(timeout: 5), "a long-press shows the options")
        XCTAssertTrue(springboard.buttons["Other…"].exists)
        shot(springboard, "notify-2-options")
        first.tap()
        Thread.sleep(forTimeInterval: 4)                           // the answer goes in the background
        shot(springboard, "notify-3-after")
    }

    /// Replying from a mention's notification (DAILIES_NOTIFY_REPLY set; the newest mention of this
    /// member asks "…renders done?"): long-press, Reply, type, Send. The test board checks the reply.
    func testReplyFromNotification() throws {
        guard env["DAILIES_NOTIFY_REPLY"] != nil else { throw XCTSkip("set TEST_RUNNER_DAILIES_NOTIFY_REPLY=1") }
        let app = try launch(["-DailiesNotifyNow", "YES"])
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        let allow = springboard.buttons["Allow"]
        if allow.waitForExistence(timeout: 8) { allow.tap() }
        _ = app.wait(for: .runningForeground, timeout: 2)
        let note = springboard.descendants(matching: .any)
            .matching(NSPredicate(format: "label CONTAINS 'renders done'")).firstMatch
        XCTAssertTrue(note.waitForExistence(timeout: 20), "the mention's notification is showing")
        // Reply is its only action, so iOS opens the reply field straight away
        note.press(forDuration: 1.5)
        let field = springboard.textFields.firstMatch.exists ? springboard.textFields.firstMatch : springboard.textViews.firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 5), "a long-press opens Reply")
        field.typeText("Yes, all three")
        shot(springboard, "notify-5-typed")
        springboard.buttons["Send"].tap()
        Thread.sleep(forTimeInterval: 4)
    }

    /// Motion, for a screen recording (DAILIES_MOTION set, DAILIES_CHANNEL open): send a reply, then
    /// wait while someone else's post arrives (posted from outside the test).
    func testMotionDemo() throws {
        guard env["DAILIES_MOTION"] != nil else { throw XCTSkip("set TEST_RUNNER_DAILIES_MOTION=1") }
        let app = try launch(["-DailiesChannel", env["DAILIES_CHANNEL"] ?? "1"])
        let composer = app.descendants(matching: .any)["composer"]
        XCTAssertTrue(composer.waitForExistence(timeout: 15))
        Thread.sleep(forTimeInterval: 2)
        composer.tap()
        composer.typeText("On my way, two minutes")
        app.buttons["send"].tap()
        Thread.sleep(forTimeInterval: 12)
    }

    /// A long channel opened from your list again and again, then scrolled hard (with
    /// DAILIES_PERF set): each open logs "PERF channel … from cache" after the first, so the median and
    /// p95 of a tap → channel come from one run, and the scrolling is for Animation Hitches (xctrace) to
    /// record. DAILIES_PERF_CHANNEL names the channel ("Long channel"),
    /// DAILIES_PERF_OPENS how many opens (25) and DAILIES_PERF_SWIPES how many flicks each way (12).
    func testChannelOpens() throws {
        guard env["DAILIES_PERF"] != nil else { throw XCTSkip("set TEST_RUNNER_DAILIES_PERF=1") }
        let opens = Int(env["DAILIES_PERF_OPENS"] ?? "") ?? 25
        let swipes = Int(env["DAILIES_PERF_SWIPES"] ?? "") ?? 12
        let app = try launch(["-DailiesTab", "board"])
        let title = env["DAILIES_PERF_CHANNEL"] ?? "Long channel"
        let row = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", title)).firstMatch
        let composer = app.descendants(matching: .any)["composer"]
        for _ in 0..<opens {
            XCTAssertTrue(row.waitForExistence(timeout: 15))
            row.tap()
            XCTAssertTrue(composer.waitForExistence(timeout: 15))
            Thread.sleep(forTimeInterval: 1)
            app.navigationBars.buttons.element(boundBy: 0).tap()
            Thread.sleep(forTimeInterval: 0.5)
        }
        row.tap()
        XCTAssertTrue(composer.waitForExistence(timeout: 15))
        Thread.sleep(forTimeInterval: 2)
        for _ in 0..<2 {
            for _ in 0..<swipes { app.swipeDown(velocity: .fast) }
            for _ in 0..<swipes { app.swipeUp(velocity: .fast) }
        }
    }

    /// The lists flicked through (with DAILIES_PERF set), for their FRAMES lines: your channels, then the Inbox, DAILIES_PERF_SWIPES flicks each way (6), twice.
    func testListScrolls() throws {
        guard env["DAILIES_PERF"] != nil else { throw XCTSkip("set TEST_RUNNER_DAILIES_PERF=1") }
        let swipes = Int(env["DAILIES_PERF_SWIPES"] ?? "") ?? 6
        let app = try launch(["-DailiesTab", "board"])
        XCTAssertTrue(app.descendants(matching: .any)["browse-channels"].firstMatch.waitForExistence(timeout: 15))
        Thread.sleep(forTimeInterval: 2)
        for _ in 0..<2 {
            for _ in 0..<swipes { app.swipeUp(velocity: .fast) }
            for _ in 0..<swipes { app.swipeDown(velocity: .fast) }
        }
        app.tabBars.buttons["Inbox"].tap()
        Thread.sleep(forTimeInterval: 3)
        for _ in 0..<2 {
            for _ in 0..<swipes { app.swipeUp(velocity: .fast) }
            for _ in 0..<swipes { app.swipeDown(velocity: .fast) }
        }
    }

    /// Tap-to-content on James's paths (with DAILIES_PERF set): the biggest channel, a
    /// long channel scrolled hard, then the Inbox, each twice. The app logs each timing ("PERF …",
    /// Support/Perf.swift); scroll hitches are measured here.
    func testPerfTour() throws {
        guard env["DAILIES_PERF"] != nil else { throw XCTSkip("set TEST_RUNNER_DAILIES_PERF=1") }
        let app = try launch(["-DailiesTab", "board"])
        for round in 0..<2 {
            let big = app.staticTexts["Architecture"].firstMatch
            XCTAssertTrue(big.waitForExistence(timeout: 15))
            big.tap()
            XCTAssertTrue(app.descendants(matching: .any)["composer"].waitForExistence(timeout: 15))
            Thread.sleep(forTimeInterval: 2)
            app.navigationBars.buttons.element(boundBy: 0).tap()
            let long = app.staticTexts["UI/UX"].firstMatch
            XCTAssertTrue(long.waitForExistence(timeout: 15))
            long.tap()
            Thread.sleep(forTimeInterval: 2)
            if round == 1 {
                let options = XCTMeasureOptions()
                options.iterationCount = 3
                measure(metrics: [XCTOSSignpostMetric.scrollDecelerationMetric], options: options) {
                    app.swipeDown(velocity: .fast)
                    app.swipeUp(velocity: .fast)
                }
            }
            app.navigationBars.buttons.element(boundBy: 0).tap()
            app.tabBars.buttons["Inbox"].tap()
            Thread.sleep(forTimeInterval: 2)
            app.tabBars.buttons["Home"].tap()
            Thread.sleep(forTimeInterval: 1)
        }
    }

    /// A post's actions on the phone (DAILIES_CHANNEL: a channel whose last post is someone else's,
    /// "…swipe me right…"): scrolling still works with every post swipeable, swiping a post right
    /// puts its author's @handle in the reply box, and a long-press offers reply, copy and reactions.
    /// Videos play in the channel (MB-268): play starts one in its card, in its own shape; starting
    /// another stops the first; the expand button opens the file page. Needs a channel
    /// (DAILIES_CHANNEL) with a vertical video post and then a wide one.
    func testInlineVideo() throws {
        let app = try launch(["-DailiesChannel", env["DAILIES_CHANNEL"] ?? "1"])
        let plays = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'play-'"))
        let first = plays.element(boundBy: 0)
        _ = first.waitForExistence(timeout: 15)
        shot(app, "video-0-open")
        XCTAssertTrue(first.exists, "a video card's play button")
        let tall = String(first.identifier.dropFirst(5))
        shot(app, "video-1-cards")
        first.tap()
        let playing = app.descendants(matching: .any)["inline-video-\(tall)"]
        XCTAssertTrue(playing.waitForExistence(timeout: 10), "it plays in the card")
        sleep(2)
        shot(app, "video-2-playing")
        let second = plays.element(boundBy: 0)               // the other card's, now the only play button
        XCTAssertTrue(second.waitForExistence(timeout: 5))
        let wide = String(second.identifier.dropFirst(5))
        XCTAssertNotEqual(tall, wide)
        if !second.isHittable { app.swipeUp() }
        second.tap()
        XCTAssertTrue(app.descendants(matching: .any)["inline-video-\(wide)"].waitForExistence(timeout: 10))
        XCTAssertFalse(playing.exists, "one plays at a time")
        sleep(2)
        shot(app, "video-3-second")
        app.buttons["expand-file"].firstMatch.tap()
        XCTAssertFalse(app.descendants(matching: .any)["inline-video-\(wide)"].waitForExistence(timeout: 3) &&
                       app.descendants(matching: .any)["inline-video-\(wide)"].isHittable, "the file page is open")
        sleep(2)
        shot(app, "video-4-file-page")
    }

    /// "/" in a reply box lists the commands between the bar and the box, which stays above the keyboard:
    /// every command was taller than the room, so the list ran under the bars and pushed the box below the
    /// keyboard (iobugs, channel 7376).
    func testCommandsLeaveTheReplyBoxInView() throws {
        let app = try launch(["-DailiesChannel", env["DAILIES_CHANNEL"] ?? "1"])
        let box = app.descendants(matching: .any)["composer"]
        XCTAssertTrue(box.waitForExistence(timeout: 15))
        typeAfresh(box, "/")
        let list = app.descendants(matching: .any)["command-suggestions"].firstMatch
        XCTAssertTrue(list.waitForExistence(timeout: 10))
        sleep(1)
        shot(app, "commands-over-the-keyboard")
        XCTAssertLessThanOrEqual(box.frame.maxY, app.keyboards.firstMatch.frame.minY + 1, "the reply box is above the keyboard")
        let bar = app.navigationBars.firstMatch
        XCTAssertGreaterThanOrEqual(list.frame.minY, bar.frame.maxY - 1, "the list starts below the bar")
        // a short screen (the iPhone Duo closed, 678 pt): the list fits the room, so the page isn't pushed up and its bar
        // stays on screen (MB-1175)
        XCTAssertGreaterThanOrEqual(bar.frame.minY, app.windows.firstMatch.frame.minY - 1, "the bar stays on screen")
        box.typeText(XCUIKeyboardKey.delete.rawValue)
    }

    /// "/" in a thread's reply box on a short screen (the iPhone Duo closed, 678 pt): the list, the Also show in channel
    /// row and the box were taller than the room above the keyboard, so the whole page was pushed up and its title bar
    /// went off the top (MB-1175). The list now fits what's left under the bar and the thread's header.
    func testCommandsInAThreadKeepItsBarOnScreen() throws {
        guard let root = env["DAILIES_THREAD"] else { throw XCTSkip("set TEST_RUNNER_DAILIES_THREAD (a root post in DAILIES_CHANNEL)") }
        let channel = env["DAILIES_CHANNEL"] ?? "1"
        let app = try launch(["-DailiesChannel", channel])
        app.open(URL(string: "pointman://channel/\(channel)?thread=\(root)")!)
        // the thread's reply box: the one you can reach (its channel's is behind it), found by place, not its words,
        // which a draft left by an earlier run hides
        let composers = app.descendants(matching: .any).matching(identifier: "composer")
        XCTAssertTrue(composers.firstMatch.waitForExistence(timeout: 15), "a reply box")
        sleep(1)                // the thread's pushed over its channel
        let box = try XCTUnwrap(composers.allElementsBoundByIndex.last { $0.isHittable }, "the thread's reply box")
        typeAfresh(box, "/")
        let list = app.descendants(matching: .any)["command-suggestions"].firstMatch
        XCTAssertTrue(list.waitForExistence(timeout: 10))
        sleep(1)
        shot(app, "commands-in-a-thread")
        // the thread's title: in a navigation bar, or on the iPhone Duo's closed screen a title of its own above the thread
        let bar = app.navigationBars.firstMatch
        let title = bar.exists ? bar : app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Thread'")).firstMatch
        XCTAssertTrue(title.exists, "the thread's title")
        XCTAssertGreaterThanOrEqual(title.frame.minY, app.windows.firstMatch.frame.minY - 1, "the title stays on screen")
        XCTAssertGreaterThanOrEqual(list.frame.minY, title.frame.maxY - 1, "the list starts below the title")
        XCTAssertTrue(box.isHittable, "the reply box can be reached")
        XCTAssertLessThanOrEqual(box.frame.maxY, app.keyboards.firstMatch.frame.minY + 1, "the reply box is above the keyboard")
        box.typeText(XCUIKeyboardKey.delete.rawValue)
    }

    /// Settings › Account on a board given at launch: it reads your Pointman account from the Keychain, which wasn't
    /// read yet without a paired board, so the app stopped (debug) or hid Switch Workspace (MB-1172).
    func testAccountSettingsOpenOnABoardGivenAtLaunch() throws {
        let app = try launch()
        app.open(URL(string: "pointman://settings/account")!)
        // the page's own title, not any bar (every Settings page has one); Switch Workspace shows only with a Pointman
        // account saved, which a board given at launch hasn't
        XCTAssertTrue(app.staticTexts["Account & devices"].waitForExistence(timeout: 10), "Settings › Account is open")
        shot(app, "settings-account")
        XCTAssertEqual(app.state, .runningForeground, "the app is still running")
    }

    /// At the largest text size the thread's Follow and a task's kind and ref stay on one line
    func testFollowAndATasksRefStayOnOneLineAtTheLargestTextSize() throws {
        guard let root = env["DAILIES_THREAD"] else { throw XCTSkip("set TEST_RUNNER_DAILIES_THREAD (a root post in DAILIES_CHANNEL)") }
        let channel = env["DAILIES_CHANNEL"] ?? "1"
        let app = try launch(["-DailiesChannel", channel, "-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryAccessibilityXXXL"])
        app.open(URL(string: "pointman://channel/\(channel)?thread=\(root)")!)
        let follow = app.buttons["side-follow"].firstMatch
        XCTAssertTrue(follow.waitForExistence(timeout: 15), "the thread's Follow")
        sleep(1)
        shot(app, "follow-at-ax")
        XCTAssertLessThan(follow.frame.height, 90, "Follow is one line high, not a letter a line")

        let ref = env["TASK_REF"] ?? "DW-1"
        app.open(URL(string: "pointman://item/\(ref)")!)
        let refs = app.staticTexts.matching(NSPredicate(format: "label == %@", ref))
        XCTAssertTrue(refs.firstMatch.waitForExistence(timeout: 15), "the task's ref")
        sleep(1)
        shot(app, "task-ref-at-ax")
        // the header's, under the title bar's (which says it too)
        let refText = try XCTUnwrap(refs.allElementsBoundByIndex.max { $0.frame.minY < $1.frame.minY })
        XCTAssertLessThan(refText.frame.height, 90, "the ref is one line high")
        XCTAssertGreaterThan(refText.frame.width, refText.frame.height, "the ref runs across, not down")
    }

    func testPostActions() throws {
        let app = try launch(["-DailiesChannel", env["DAILIES_CHANNEL"] ?? "1"])
        let last = app.staticTexts.containing(NSPredicate(format: "label CONTAINS 'swipe me right'")).firstMatch
        XCTAssertTrue(last.waitForExistence(timeout: 15))
        let first = app.staticTexts.containing(NSPredicate(format: "label CONTAINS 'Post 1 from'")).firstMatch
        for _ in 0..<8 where !(first.exists && first.isHittable) { app.swipeDown() }
        XCTAssertTrue(first.exists && first.isHittable, "scrolling up reaches the first posts")
        for _ in 0..<8 where !(last.exists && last.isHittable) { app.swipeUp() }
        XCTAssertTrue(last.isHittable, "scrolling down reaches the last post")
        shot(app, "post-actions-1-channel")
        XCTAssertFalse(app.buttons["jump-to-latest"].exists, "at the bottom, no jump-to-latest button")

        let start = last.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0.5))
        start.press(forDuration: 0.05, thenDragTo: start.withOffset(CGVector(dx: 170, dy: 0)))
        let composer = app.descendants(matching: .any)["composer"]
        XCTAssertTrue(composer.waitForExistence(timeout: 5))
        let typed = { (composer.value as? String) ?? "" }
        for _ in 0..<10 where !typed().contains("@") { Thread.sleep(forTimeInterval: 0.3) }
        XCTAssertTrue(typed().hasPrefix("@"), "swiping right starts a reply to the author: \(typed())")
        shot(app, "post-actions-2-swiped")

        last.press(forDuration: 1.2)
        XCTAssertTrue(app.buttons["Copy link"].waitForExistence(timeout: 5), "the long-press menu has Copy link")
        XCTAssertTrue(app.buttons["Reply"].exists)
        XCTAssertTrue(app.buttons["Copy text"].exists)
        shot(app, "post-actions-3-menu")
        app.buttons["Copy link"].tap()
    }

    /// The iPad's columns have one Settings gear, the sidebar's: Today and Machines drew their own beside it
    /// (iobugs, channel 7376), as Inbox no longer did.
    func testIPadOneSettingsGear() throws {
        guard UIDevice.current.userInterfaceIdiom == .pad else { throw XCTSkip("iPad only") }
        let app = try launch()
        let gears = app.buttons.matching(NSPredicate(format: "label == 'Settings'"))
        for screen in ["Today", "Inbox", "Projects", "Machines"] {
            let row = app.staticTexts[screen].firstMatch
            XCTAssertTrue(row.waitForExistence(timeout: 15), screen)
            row.tap()
            sleep(2)
            XCTAssertEqual(gears.count, 1, "one gear on \(screen)")
        }
    }

    /// The iPad: three columns. The sidebar's Board lists your channels in the middle; picking one opens it on the
    /// right; it holds in portrait. Run on an iPad simulator.
    func testIPadColumns() throws {
        guard UIDevice.current.userInterfaceIdiom == .pad else { throw XCTSkip("iPad only") }
        XCUIDevice.shared.orientation = .landscapeLeft
        let app = try launch()
        let inbox = app.descendants(matching: .any)["sidebar-inbox"]
        XCTAssertTrue(inbox.waitForExistence(timeout: 15), "the sidebar")
        Thread.sleep(forTimeInterval: 1)
        shot(app, "ipad-1-inbox")
        openHome(app)
        let channel = app.staticTexts["UI/UX"]
        XCTAssertTrue(channel.waitForExistence(timeout: 10), "your channels, in the middle")
        channel.tap()
        let composer = app.descendants(matching: .any)["composer"]
        XCTAssertTrue(composer.waitForExistence(timeout: 10), "the channel, on the right")
        XCTAssertTrue(inbox.exists, "the sidebar stays")
        // ⌘1–3 (Go menu) aren't checked here: with the on-screen keyboard up the simulator drops the ⌘
        XCUIDevice.shared.orientation = .portrait
        Thread.sleep(forTimeInterval: 2)
        shot(app, "ipad-2-portrait")
        XCUIDevice.shared.orientation = .landscapeLeft
        Thread.sleep(forTimeInterval: 2)
        // XCUITest's own screenshots come out clipped after a turn: DAILIES_HOLD keeps the app up for
        // `xcrun simctl io <device> screenshot` (rotate it by 90°)
        if let hold = env["DAILIES_HOLD"].flatMap(Double.init) {
            print("ipad-hold: landscape")
            Thread.sleep(forTimeInterval: hold)
        }
    }

    /// By default the iPhone's tabs are Home, Threads, Inbox and You (MB-972), Today a row of Home's; the iPad's sidebar has
    /// Today, Needs you, Extensions and Home (James, channel 9921 [12920], [12928]). A list that isn't one of them opens
    /// from Today's ring: on the iPhone on You (loupe, channel 2800 [77633]).
    func testTheDefaultTabs() throws {
        guard let server = env["DAILIES_SERVER"], let token = env["DAILIES_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_DAILIES_SERVER and TEST_RUNNER_DAILIES_TOKEN")
        }
        setSidebarItems(nil, server: server, token: token)
        let app = XCUIApplication()
        app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token]
        app.launch()
        let any = app.descendants(matching: .any)
        if UIDevice.current.userInterfaceIdiom == .phone {
            for name in ["Home", "Threads", "Inbox", "You"] {
                let tab = app.tabBars.buttons[name]
                XCTAssertTrue(tab.waitForExistence(timeout: 15), name)
                tab.tap()
                let settings = name == "You" ? any["you-settings"] : app.navigationBars.buttons["Settings"].firstMatch
                XCTAssertTrue(settings.waitForExistence(timeout: 10), "\(name): Settings")
                shot(app, "default-tab-\(name)")
            }
            XCTAssertEqual(app.tabBars.buttons.count, 4, "four tabs, no More")
            XCTAssertFalse(app.tabBars.buttons["Today"].exists)
            XCTAssertFalse(app.tabBars.buttons["Machines"].exists)
        } else {
            for id in ["sidebar-today", "sidebar-needs-you", "sidebar-extensions"] {
                XCTAssertTrue(any[id].waitForExistence(timeout: 15), id)
            }
            XCTAssertTrue(any["sidebar-board"].exists, "Home's row")
            XCTAssertFalse(any["sidebar-inbox"].exists)
            XCTAssertFalse(any["sidebar-machines"].exists)
            shot(app, "default-sidebar")
            // Needs you and Extensions open as tiles, the middle column keeping Today (James, channel 5179 [12954])
            any["sidebar-needs-you"].tap()
            XCTAssertTrue(app.staticTexts["Nothing needs you"].waitForExistence(timeout: 10), "Needs you's tile")
            any["sidebar-extensions"].tap()
            XCTAssertTrue(any["extensions-manager"].waitForExistence(timeout: 10), "the extensions manager's tile")
            XCTAssertTrue(app.staticTexts["Nothing needs you"].exists, "beside Needs you's")
            XCTAssertTrue(app.staticTexts["Agents"].exists, "Today (its rings) stays in the middle")
            shot(app, "default-sidebar-tiles")
        }
        guard UIDevice.current.userInterfaceIdiom == .phone else { return }
        app.tabBars.buttons["Home"].tap()
        app.staticTexts["Today"].firstMatch.tap()                        // Home's row
        let ring = app.buttons.matching(NSPredicate(format: "identifier == 'today-rings' AND label BEGINSWITH 'Nodes'")).firstMatch
        XCTAssertTrue(ring.waitForExistence(timeout: 15), "Today's Nodes ring")
        ring.tap()
        XCTAssertTrue(app.navigationBars["Machines"].waitForExistence(timeout: 10), "Machines isn't a tab: You's page")
        XCTAssertTrue(app.tabBars.buttons["You"].isSelected, "on You")
        XCTAssertFalse(app.buttons["list-sheet-done"].exists, "no sheet")
        shot(app, "default-machines-on-you")
    }

    /// Several agents at work: one pill above the reply box that opens their rows (MB-629); typing closes
    /// it, and dragging the channel down puts the keyboard away. Needs a channel with 2+ running agents.
    func testSeveralAgentsWorking() throws {
        let app = try launch(["-DailiesChannel", env["DAILIES_CHANNEL"] ?? "1"])
        let summary = app.buttons["status-pill"]
        XCTAssertTrue(summary.waitForExistence(timeout: 15), "more than one agent: one pill")
        XCTAssertFalse(app.buttons["Stop"].exists, "their rows are closed")
        let composer = app.descendants(matching: .any)["composer"]
        let keyboard = app.keyboards.firstMatch
        let channel = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3))   // above the keyboard
        composer.tap()
        composer.typeText("O")                          // typing brings up the on-screen keyboard
        XCTAssertTrue(keyboard.waitForExistence(timeout: 5))
        Thread.sleep(forTimeInterval: 0.8)
        shot(app, "working-1-typing")
        channel.press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.95)))   // into the keyboard
        for _ in 0..<10 where keyboard.exists { Thread.sleep(forTimeInterval: 0.3) }
        XCTAssertFalse(keyboard.exists, "dragging the channel down puts the keyboard away")
        composer.tap()
        composer.typeText("K")
        XCTAssertTrue(keyboard.waitForExistence(timeout: 5))
        channel.tap()
        for _ in 0..<10 where keyboard.exists { Thread.sleep(forTimeInterval: 0.3) }
        XCTAssertFalse(keyboard.exists, "so does tapping it")
        summary.tap()
        XCTAssertTrue(app.buttons["Stop"].waitForExistence(timeout: 5), "a tap opens their rows, with Stop")
        shot(app, "working-2-open")
        composer.tap()
        composer.typeText(" ")
        for _ in 0..<10 where app.buttons["Stop"].exists { Thread.sleep(forTimeInterval: 0.3) }
        XCTAssertFalse(app.buttons["Stop"].exists, "typing closes them again")
        Thread.sleep(forTimeInterval: 0.8)
        shot(app, "working-3-typing-again")
    }

    /// A thread's keyboard (MB-630; James, channel 649 [20276]: "i cant collapse the keyboard in sub threads so they
    /// are very hard to read through"). Opened from its line under a post, it opens to read: the keyboard down and no "Also
    /// show in channel" row. Typing in its reply box brings the keyboard up, with that row and the box above it;
    /// dragging the posts down puts it away, and so does a tap on them. On a thread of 14 replies made here: pushed
    /// in on the iPhone, beside its channel on the iPad. Screenshots of each step (light or dark, as the simulator is).
    func testAThreadPutsTheKeyboardAway() throws {
        let id = try newChannel("Thread keys \(stamp())", "Where should the relay go?")
        let root = try reply(id, "Singapore, from the latency numbers.")
        for n in 1...14 {
            try reply(id, "Thread reply \(n) of 14: a line to scroll through.", inThread: root)
        }
        let n = String(id.split(separator: "_").last ?? "")
        let app = try launch(["-DailiesChannel", n])
        let line = app.descendants(matching: .any)["side-line"].firstMatch
        if UIDevice.current.userInterfaceIdiom == .pad {   // the iPad's columns open a channel from its link, once it's up
            XCTAssertTrue(app.descendants(matching: .any)["tiles"].firstMatch.waitForExistence(timeout: 60), "the iPad's tiles")
            sleep(5)                                    // the board's saved layout, in: it put back the empty panel
            for _ in 0..<3 {
                app.open(URL(string: "messageboard://channel/\(n)")!)
                if line.waitForExistence(timeout: 10) { sleep(2); if line.exists { break } }
            }
        }
        XCTAssertTrue(line.waitForExistence(timeout: 15), "the root's line: 14 replies")
        line.tap()
        let follow = app.descendants(matching: .any)["side-follow"].firstMatch
        XCTAssertTrue(follow.waitForExistence(timeout: 10), "the thread, open")
        let composers = app.descendants(matching: .any).matching(identifier: "composer")
        XCTAssertTrue(composers.matching(NSPredicate(format: "placeholderValue == %@", "Reply in the thread")).firstMatch
            .waitForExistence(timeout: 5), "its reply box")
        // by its place among them (the iPad has the channel's too): its placeholder goes once there's text in it
        let i = try XCTUnwrap(composers.allElementsBoundByIndex.firstIndex { $0.placeholderValue == "Reply in the thread" })
        let box = composers.element(boundBy: i)
        let also = app.descendants(matching: .any)["also-in-thread"].firstMatch
        let keyboard = app.keyboards.firstMatch
        let focused = { (box.value(forKey: "hasKeyboardFocus") as? Bool) ?? false }
        let newest = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Thread reply 14 of 14'")).firstMatch
        XCTAssertTrue(newest.waitForExistence(timeout: 10), "at its newest reply")
        Thread.sleep(forTimeInterval: 1.5)
        XCTAssertFalse(keyboard.exists, "opened from its line: the keyboard stays down")
        XCTAssertFalse(focused(), "and its reply box doesn't take the keys")
        XCTAssertFalse(also.exists, "reading: no Also show in channel row")
        shot(app, "thread-keys-1-opened")

        /// a point in its posts, between its header and its reply box, and a drag from there down into the keyboard
        func posts() -> XCUICoordinate {
            app.coordinate(withNormalizedOffset: .zero)
                .withOffset(CGVector(dx: box.frame.midX, dy: (follow.frame.maxY + box.frame.minY) / 2))
        }
        box.tap()
        box.typeText("O")                               // typing brings up the on-screen keyboard
        XCTAssertTrue(keyboard.waitForExistence(timeout: 5))
        XCTAssertTrue(also.waitForExistence(timeout: 3), "writing: Also show in channel")
        Thread.sleep(forTimeInterval: 0.8)
        XCTAssertLessThanOrEqual(box.frame.maxY, keyboard.frame.minY + 1, "the reply box is above the keyboard")
        XCTAssertLessThanOrEqual(also.frame.maxY, box.frame.minY + 1, "Also show in channel over it")
        XCTAssertGreaterThan(also.frame.minY, follow.frame.maxY, "under the thread's header")
        XCTAssertLessThanOrEqual(newest.frame.maxY, also.frame.minY + 1, "the newest reply stays in view over them")
        shot(app, "thread-keys-2-typing")
        posts().press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: box.frame.midX, dy: app.frame.maxY - 10)))
        for _ in 0..<10 where keyboard.exists { Thread.sleep(forTimeInterval: 0.3) }
        XCTAssertFalse(keyboard.exists, "dragging the posts down puts the keyboard away")
        Thread.sleep(forTimeInterval: 0.5)
        shot(app, "thread-keys-3-dragged")

        box.coordinate(withNormalizedOffset: CGVector(dx: 0.98, dy: 0.95)).tap()      // the cursor after the O
        box.typeText(XCUIKeyboardKey.delete.rawValue)   // the box empty again (an empty box's value is its placeholder),
        for _ in 0..<3 where (box.value as? String) != "Reply in the thread" {   // the keyboard up
            Thread.sleep(forTimeInterval: 0.5)
            box.typeText(XCUIKeyboardKey.delete.rawValue)
        }
        XCTAssertTrue(keyboard.waitForExistence(timeout: 5))
        XCTAssertEqual(box.value as? String, "Reply in the thread", "the box empty")
        Thread.sleep(forTimeInterval: 0.8)
        posts().tap()
        for _ in 0..<10 where keyboard.exists { Thread.sleep(forTimeInterval: 0.3) }
        XCTAssertFalse(keyboard.exists, "so does tapping them")
        XCTAssertFalse(focused())
        for _ in 0..<5 where also.exists { Thread.sleep(forTimeInterval: 0.3) }
        XCTAssertFalse(also.exists, "the box empty and the keyboard down: the row's gone")
        shot(app, "thread-keys-4-tapped")
    }

    /// A link to one of our docs opens in the app, in Safari's in-app view, rather than on GitHub
    /// (James, 868 [1922]). Needs a channel with a post linking docs/dev/apps.md (DAILIES_CHANNEL).
    func testDocLinkOpensInTheApp() throws {
        let app = try launch(["-DailiesChannel", env["DAILIES_CHANNEL"] ?? "1"])
        let link = app.links.matching(NSPredicate(format: "identifier CONTAINS 'docs/dev/apps.md'")).firstMatch
        XCTAssertTrue(scroll(app, to: link), "the doc's link in the channel")
        link.tap()
        let close = app.buttons["Close"]
        XCTAssertTrue(close.waitForExistence(timeout: 10), "the doc opens in the app, with Close")
        sleep(2)
        shot(app, "doc-in-app")
        close.tap()
        XCTAssertTrue(link.waitForExistence(timeout: 5), "back in the channel")
    }

    /// A file's version with a link (868 [1925]): "Open in Claude" (or Figma, or Open link) under its
    /// card. Needs a channel (DAILIES_CHANNEL) whose file's version has a link.
    func testWorkLinkOnACard() throws {
        let app = try launch(["-DailiesChannel", env["DAILIES_CHANNEL"] ?? "1"])
        let link = app.links["work-link"].exists ? app.links["work-link"] : app.descendants(matching: .any)["work-link"]
        XCTAssertTrue(scroll(app, to: link), "the link under the card")
        shot(app, "work-link-card")
    }

    /// Tables in a channel, at the default text size and the largest (where each row stacks).
    /// Needs a channel whose posts have markdown tables (DAILIES_CHANNEL).
    func testTablesInAChannel() throws {
        for size in ["UICTContentSizeCategoryL", "UICTContentSizeCategoryAccessibilityXXXL"] {
            let app = try launch(["-DailiesChannel", env["DAILIES_CHANNEL"] ?? "1", "-UIPreferredContentSizeCategoryName", size])
            // a cell reads with its column's header ("Run: Today (PyTorch)")
            let cell = app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'Today (PyTorch)'")).firstMatch
            for _ in 0..<8 where !(cell.exists && cell.isHittable) { app.swipeDown() }
            XCTAssertTrue(cell.waitForExistence(timeout: 15), "the table's cells are text")
            shot(app, "tables-\(size)")
            app.terminate()
        }
    }

    /// Fenced code in a channel (MB-28): every line kept, in monospace, on the theme's code fill; a
    /// long line scrolls sideways, and a sideways drag on the code doesn't swipe its post into a
    /// reply. Dawn and Pulse, and the largest text size. Needs a channel with code blocks
    /// (DAILIES_CODE_THREAD; /tmp/mb-posts/seed.py makes one).
    func testCodeBlocksInAChannel() throws {
        guard let channel = env["DAILIES_CODE_THREAD"] else { throw XCTSkip("set TEST_RUNNER_DAILIES_CODE_THREAD") }
        for (look, size) in [("dawn", "UICTContentSizeCategoryL"), ("pulse", "UICTContentSizeCategoryL"),
                             ("dawn", "UICTContentSizeCategoryAccessibilityXXXL")] {
            let app = try launch(["-DailiesChannel", channel, "-look", look, "-UIPreferredContentSizeCategoryName", size])
            let more = app.buttons["fold-post"].firstMatch           // the bash block is past the fold
            XCTAssertTrue(more.waitForExistence(timeout: 15))
            for _ in 0..<8 where !more.isHittable { app.swipeDown() }
            more.tap()
            let block = app.descendants(matching: .any).matching(NSPredicate(
                format: "identifier == 'post-code' AND label CONTAINS 'force-reinstall'")).firstMatch
            XCTAssertTrue(block.waitForExistence(timeout: 15), "the bash block is a code block")
            for _ in 0..<8 where !(block.exists && block.isHittable) { app.swipeDown() }
            sleep(1)
            shot(app, "code-\(look)-\(size)")
            guard look == "dawn", size.hasSuffix("CategoryL") else { app.terminate(); continue }

            block.swipeLeft()
            sleep(1)
            shot(app, "code-scrolled")
            let start = block.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0.5))
            start.press(forDuration: 0.05, thenDragTo: start.withOffset(CGVector(dx: 170, dy: 0)))
            sleep(1)
            let composer = app.descendants(matching: .any)["composer"]
            XCTAssertFalse(((composer.value as? String) ?? "").hasPrefix("@"),
                           "a sideways drag on code scrolls it rather than starting a reply")
            shot(app, "code-scrolled-back")
            app.terminate()
        }
    }

    /// Decisions settled in the conversation (MB-31): answered, settled by the agent, by a reply,
    /// marked decided, asked again, and an open one; then "Already decided" on the open one.
    /// Dawn and Pulse. Needs /tmp/mb-posts/seed.py's channel (DAILIES_DECISIONS_THREAD).
    func testSettledDecisions() throws {
        guard let channel = env["DAILIES_DECISIONS_THREAD"] else { throw XCTSkip("set TEST_RUNNER_DAILIES_DECISIONS_THREAD") }
        for look in ["dawn", "pulse"] {
            let app = try launch(["-DailiesChannel", channel, "-look", look])
            let cards = app.descendants(matching: .any).matching(identifier: "decision-card")
            XCTAssertTrue(cards.firstMatch.waitForExistence(timeout: 15))
            for _ in 0..<6 { app.swipeDown() }
            sleep(1)
            shot(app, "decisions-\(look)-1")
            app.swipeUp()
            sleep(1)
            shot(app, "decisions-\(look)-2")
            for _ in 0..<4 { app.swipeUp() }
            sleep(1)
            shot(app, "decisions-\(look)-3")
            if look == "pulse" {
                let settle = app.buttons["Already decided"]            // (the card's identifier covers its parts)
                XCTAssertTrue(settle.waitForExistence(timeout: 5), "the open card has Already decided")
                settle.tap()
                let pick = app.buttons["3. #apps"]
                XCTAssertTrue(pick.waitForExistence(timeout: 5), "Already decided lists the options")
                shot(app, "decisions-already-decided-menu")
                pick.tap()
                let marked = app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH 'You marked it decided'"))
                for _ in 0..<20 where marked.count < 2 { Thread.sleep(forTimeInterval: 0.5) }
                XCTAssertEqual(marked.count, 2, "marked decided, the card says so (beside the seeded one)")
                sleep(1)
                shot(app, "decisions-marked")
            }
            app.terminate()
        }
    }

    /// A late tap (MB-31): someone else settles a decision while the card still shows it open; the
    /// tap then says it was already settled, and by whom. Live events off, so the card is stale.
    /// Needs DAILIES_LATE_THREAD and DAILIES_LATE_POST (an open decision for you and
    /// DAILIES_OTHER_TOKEN's member).
    func testLateTapOnASettledDecision() throws {
        guard let channel = env["DAILIES_LATE_THREAD"], let post = env["DAILIES_LATE_POST"],
              let other = env["DAILIES_OTHER_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_DAILIES_LATE_THREAD, _LATE_POST and _OTHER_TOKEN")
        }
        let app = try launch(["-DailiesChannel", channel, "-look", "dawn", "-MBLiveEvents", "NO"])
        let option = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Option 1:'")).firstMatch
        XCTAssertTrue(option.waitForExistence(timeout: 15))
        try api(try v1("decisions/post_\(post):settle"), ["decision": ["id": "post_\(post)"], "choice": 2], token: other)
        option.tap()
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label BEGINSWITH 'Already settled by'"))
            .firstMatch.waitForExistence(timeout: 10), "a late tap says it was already settled, and by whom")
        sleep(1)
        shot(app, "decision-late-tap")
    }

    /// /spawn: picking a machine shows its folders straight away; typing part of a path narrows
    /// them; a chip puts in the whole path. Needs a board whose machines have sessions in folders.
    func testSpawnSuggestsFolders() throws {
        let app = try launch(["-DailiesChannel", env["DAILIES_CHANNEL"] ?? "1"])
        let composer = app.descendants(matching: .any)["composer"]
        XCTAssertTrue(composer.waitForExistence(timeout: 15))
        composer.tap()
        composer.typeText("/spawn thumbs claude ")
        let machine = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'command-choice-M4'")).firstMatch
        XCTAssertTrue(machine.waitForExistence(timeout: 5))
        shot(app, "spawn-1-machines")
        machine.tap()
        let youtube = app.buttons["command-choice-~/Documents/youtube"]
        XCTAssertTrue(youtube.waitForExistence(timeout: 5), "the machine's folders show without typing ~")
        shot(app, "spawn-2-folders")
        composer.typeText("spark")
        let spark = app.buttons["command-choice-~/Documents/acme/lab/spark/main"]
        XCTAssertTrue(spark.waitForExistence(timeout: 5))
        XCTAssertFalse(youtube.exists)
        shot(app, "spawn-3-narrowed")
        spark.tap()
        XCTAssertTrue((composer.value as? String ?? "").hasSuffix("Pro ~/Documents/acme/lab/spark/main"),
                      composer.value as? String ?? "")
        shot(app, "spawn-4-picked")
    }

    /// The board's search: chips before typing, channels as results with the words that matched,
    /// a chip narrowing them, and a result opening its channel. Needs a board with channels about
    /// deploying, some by @sam.
    func testSearchFindsChannels() throws {
        let app = try launch()
        let field = app.searchFields.firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 15))
        field.tap()
        XCTAssertTrue(app.buttons["search-chip-from"].waitForExistence(timeout: 5), "the chips show before typing")
        shot(app, "search-1-empty")
        field.typeText("deploys")
        let spark = app.staticTexts["Deploying Spark to staging"]
        XCTAssertTrue(spark.waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["Architecture"].exists)
        shot(app, "search-2-results")
        app.buttons["search-chip-from"].tap()
        let sam = app.buttons["Sam"]
        XCTAssertTrue(sam.waitForExistence(timeout: 5))
        shot(app, "search-3-from-menu")
        sam.tap()
        XCTAssertTrue(((field.value as? String) ?? "").contains("from:@sam"), (field.value as? String) ?? "")
        XCTAssertTrue(app.staticTexts["UI/UX overnight"].waitForExistence(timeout: 10))
        shot(app, "search-4-from-sam")
        app.staticTexts["UI/UX overnight"].tap()
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label CONTAINS 'the Mac at 02:10'")).firstMatch
            .waitForExistence(timeout: 10))
        shot(app, "search-5-channel")
    }

    /// An agent's profile shows how it runs, and an owner edits it. Needs an agent @scene on the board
    /// and an owner's token (DAILIES_TOKEN).
    func testAgentSettingsOnItsProfile() throws {
        let app = try launch()
        XCTAssertTrue(app.tabBars.buttons["Home"].waitForExistence(timeout: 15))
        app.open(URL(string: "messageboard://member/scene")!)
        let edit = app.buttons["Edit how it runs"]
        XCTAssertTrue(scroll(app, to: edit), "an owner can edit how it runs")
        shot(app, "agent-1-profile")
        edit.tap()
        let keep = app.switches["Keep its session open"]
        XCTAssertTrue(keep.waitForExistence(timeout: 5))
        shot(app, "agent-2-editor")
        XCTAssertFalse(app.buttons["Save"].isEnabled, "nothing changed yet")
        let wasOpen = (keep.value as? String) == "1"           // as a run before this one left it
        keep.switches.firstMatch.tap()
        XCTAssertTrue(app.buttons["Save"].isEnabled)
        app.buttons["Save"].tap()
        let now = wasOpen ? "A new run each time it's woken" : "Stays open between posts"
        let saved = app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", now)).firstMatch
        XCTAssertTrue(saved.waitForExistence(timeout: 10), "saved, and back on the profile")
        shot(app, "agent-3-saved")
    }

    /// Settings › Apps signed in as you: signing another app out asks first, then it's gone. Needs a
    /// second app token for the same person on the board (`mb token create … --member <them>`).
    func testSignOutAnotherApp() throws {
        let app = try launch()
        let settings = app.buttons["Settings"].firstMatch
        XCTAssertTrue(settings.waitForExistence(timeout: 15))
        settings.tap()
        let signOut = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Sign out '")).firstMatch
        XCTAssertTrue(scroll(app, to: signOut), "another app to sign out")
        let name = signOut.label.replacingOccurrences(of: "Sign out ", with: "")
        shot(app, "apps-1-list")
        signOut.tap()
        let confirm = app.buttons["Sign Out"].firstMatch
        XCTAssertTrue(confirm.waitForExistence(timeout: 5), "it asks first")
        shot(app, "apps-2-confirm")
        confirm.tap()
        XCTAssertTrue(app.buttons["Sign out \(name)"].waitForNonExistence(timeout: 10), "\(name) is signed out")
        shot(app, "apps-3-gone")
    }

    /// Settings › Integrations › GitHub: the connected accounts, the repos and the channels following
    /// each; a channel follows a repo with a tap. Then a thread's GitHub pills show what each link is
    /// now. Needs a core with the GitHub App and installations for the workspace (a stand-in GitHub,
    /// as in tests/test_github_app.py) and TEST_RUNNER_DAILIES_GH_CHANNEL, a channel with PR and issue links.
    func testGitHubSettingsAndPills() throws {
        let app = try launch()
        let settings = app.buttons["Settings"].firstMatch
        XCTAssertTrue(settings.waitForExistence(timeout: 15))
        settings.tap()
        let gitHub = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'GitHub'")).firstMatch
        XCTAssertTrue(scroll(app, to: gitHub), "GitHub in Integrations")
        shot(app, "github-1-integrations")
        gitHub.tap()
        let repo = app.buttons.matching(NSPredicate(format: "label CONTAINS 'semantic-router'")).firstMatch
        XCTAssertTrue(repo.waitForExistence(timeout: 10), "the installations' repos")
        shot(app, "github-2-screen")
        app.swipeUp()
        shot(app, "github-3-repos")
        repo.tap()
        let channel = app.buttons["Loft"]
        XCTAssertTrue(channel.waitForExistence(timeout: 5))
        if app.images["checkmark"].waitForExistence(timeout: 2) {      // from a run before: stop it first
            channel.tap()
            XCTAssertTrue(app.images["checkmark"].waitForNonExistence(timeout: 10))
        }
        channel.tap()
        XCTAssertTrue(app.images["checkmark"].waitForExistence(timeout: 10), "it follows now")
        shot(app, "github-4-follow")
        app.navigationBars.buttons.firstMatch.tap()
        let followed = app.buttons.matching(NSPredicate(format: "label CONTAINS 'semantic-router' AND label CONTAINS 'Loft'")).firstMatch
        XCTAssertTrue(followed.waitForExistence(timeout: 5), "the list shows the channel")
        shot(app, "github-5-back")
        if let pills = env["DAILIES_GH_CHANNEL"] {
            app.navigationBars.buttons.firstMatch.tap()
            XCTAssertTrue(app.buttons["Done"].firstMatch.waitForExistence(timeout: 5))
            app.buttons["Done"].firstMatch.tap()
            app.open(URL(string: "messageboard://channel/\(pills)")!)
            sleep(6)
            shot(app, "github-6-pills")
        }
    }

    /// A long channel opens on its newest 50 posts and earlier ones load as you scroll up (MB-200),
    /// with no jump as they come in: the posts in view only ever step back a little. One you're sent
    /// to from further back is loaded and shown. DAILIES_LONG_CHANNEL: a channel of 300+ posts whose
    /// replies read "Post <n> of …" (n from 1); DAILIES_SHORT_CHANNEL (optional): one of under 50.
    func testLongChannelPagesBack() throws {
        guard let long = env["DAILIES_LONG_CHANNEL"].flatMap(Int.init) else { throw XCTSkip("set TEST_RUNNER_DAILIES_LONG_CHANNEL") }
        let newest = try posts("ch_\(long)", "order=ORDER_NEWEST&limit=20")
        let replies = try XCTUnwrap(newest.lazy.map { $0.text.split(separator: " ") }
            .first { $0.first == "Post" }.flatMap { Int($0[1]) }, "the newest numbered post")
        var app = try launch(["-DailiesChannel", "\(long)"])
        let numbered = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Post '"))
        func post(_ n: Int) -> XCUIElement { app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", "Post \(n) of")).firstMatch }
        /// the earliest post in view
        func top() -> Int? {
            numbered.allElementsBoundByIndex.filter { $0.isHittable }
                .compactMap { Int($0.label.split(separator: " ")[1]) }.min()
        }
        XCTAssertTrue(post(replies).waitForExistence(timeout: 15), "opens on the newest post")
        shot(app, "paging-1-newest")
        // up through the newest 50 and past them, a swipe at a time
        var last = try XCTUnwrap(top())
        var steps: [Int] = [last]
        while last > replies - 120 && steps.count < 60 {
            app.swipeDown(velocity: .slow)
            sleep(1)                                         // earlier posts come in
            guard let now = top() else { continue }
            XCTAssertLessThanOrEqual(now, last + 2, "scrolling up never moves the channel forward")
            XCTAssertGreaterThanOrEqual(now, last - 25, "nor jumps back: earlier posts go in above, out of view")
            steps.append(now)
            last = now
        }
        print("PAGING-STEPS \(steps)")
        XCTAssertLessThanOrEqual(last, replies - 120, "scrolled back past the first page")
        shot(app, "paging-2-earlier")
        // on up to the channel's first post
        let root = app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'the first post'")).firstMatch
        for _ in 0..<80 where !(root.exists && root.isHittable) { app.swipeDown(velocity: .fast) }
        XCTAssertTrue(root.waitForExistence(timeout: 5), "reaches the channel's first post")
        XCTAssertFalse(app.descendants(matching: .any)["earlier-posts"].exists, "nothing before the first post")
        shot(app, "paging-3-first")

        // sent to post 20 from a link, the app just opened: it's loaded and in view
        let twenty = try XCTUnwrap(try posts("ch_\(long)", "limit=30").first { $0.text.hasPrefix("Post 20 of") }?.id)
        app.terminate()
        app = try launch()
        XCTAssertTrue(app.tabBars.firstMatch.waitForExistence(timeout: 15))
        app.open(URL(string: "messageboard://channel/\(long)?post=\(twenty.split(separator: "_").last!)")!)
        XCTAssertTrue(post(20).waitForExistence(timeout: 15), "the post it was sent to")
        XCTAssertTrue(post(20).isHittable, "in view")
        shot(app, "paging-4-focus")

        if let short = env["DAILIES_SHORT_CHANNEL"] {
            app.terminate()
            app = try launch(["-DailiesChannel", short])
            XCTAssertTrue(app.descendants(matching: .any)["composer"].waitForExistence(timeout: 15))
            let first = app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'the first post'")).firstMatch
            for _ in 0..<4 where !(first.exists && first.isHittable) { app.swipeDown() }
            XCTAssertTrue(first.isHittable, "a short channel is whole")
            XCTAssertFalse(app.descendants(matching: .any)["earlier-posts"].exists)
            shot(app, "paging-5-short")
        }
    }

    /// The Machines tab lists the machines; the Mac's row opens its page (Resolve, requests, files).
    private func openMac(_ app: XCUIApplication) {
        let row = app.buttons["open-mac"]
        XCTAssertTrue(row.waitForExistence(timeout: 10))
        row.tap()
    }

    /// Settings › Appearance with Lava lamp picked and Motion on (James, 7777 [7779]: the theme list froze at the
    /// same place every time; channel 9175): the strip swiped to its last theme and back, the page down to Motion
    /// and back, then All 26 themes down to its last and back up to Automatic, twice. Each swipe and look must
    /// come back within SCROLL_BUDGET seconds (8 by default), or the app has stopped answering. The same scroll of
    /// the list before the rebuild, with Background's moving preview in it, hung 3 runs of 3 until ThemeScene
    /// stopped swapping views (scenehang, 9175 [9291]); Settings now draws no moving scene at all.
    func testAppearanceThemesScrollWithAMovingScene() throws {
        let budget = env["SCROLL_BUDGET"].flatMap(Double.init) ?? 8
        let app = try launch(["-look", "lava", "-backgroundOn.lava", "YES", "-themeMotion", "YES"])
        XCTAssertTrue(app.staticTexts["Today"].firstMatch.waitForExistence(timeout: 30))
        app.buttons["Settings"].firstMatch.tap()
        let appearance = app.descendants(matching: .any)["settings-page-appearance"]
        XCTAssertTrue(appearance.waitForExistence(timeout: 10), "Settings' pages")
        appearance.tap()
        var slowest = 0.0, steps: [String] = []
        /// one swipe, then whether `end` is on screen: how long the two took
        func step(_ name: String, _ swipe: () -> Void, until end: XCUIElement) -> Bool {
            let started = Date()
            swipe()
            let there = end.exists && end.isHittable
            let took = Date().timeIntervalSince(started)
            slowest = max(slowest, took)
            steps.append(String(format: "%@ %.1f s", name, took))
            XCTAssertLessThan(took, budget, "\(name) took \(Int(took)) s: the app stopped answering")
            return there
        }
        /// swipes until `end` shows, at most 24 times
        func scroll(_ name: String, _ swipe: () -> Void, to end: XCUIElement) {
            var n = 0
            while n < 24, !step("\(name) \(n)", swipe, until: end) { n += 1 }
            XCTAssertTrue(end.isHittable, "\(name): got there")
        }
        let strip = app.scrollViews["theme-strip"]
        XCTAssertTrue(strip.waitForExistence(timeout: 10), "the strip")
        let first = app.buttons["theme-automatic"], last = app.buttons["theme-synthwave84"]
        let motion = app.switches["motion-switch"], all = app.buttons["all-themes"]
        for round in 1...2 {
            scroll("round \(round) strip left", { strip.swipeLeft(velocity: .slow) }, to: last)
            scroll("round \(round) strip right", { strip.swipeRight(velocity: .slow) }, to: first)
            scroll("round \(round) page down", { app.swipeUp(velocity: .slow) }, to: motion)
            scroll("round \(round) page up", { app.swipeDown(velocity: .slow) }, to: all)
        }
        all.tap()
        let top = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Automatic'")).firstMatch
        let bottom = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Synthwave'")).firstMatch
        XCTAssertTrue(top.waitForExistence(timeout: 10), "All 26 themes")
        for round in 1...2 {
            scroll("round \(round) list down", { app.swipeUp(velocity: .slow) }, to: bottom)
            scroll("round \(round) list up", { app.swipeDown(velocity: .slow) }, to: top)
        }
        let log = XCTAttachment(string: steps.joined(separator: "\n") + String(format: "\nslowest %.1f s", slowest))
        log.name = "appearance-scroll-steps"
        log.lifetime = .keepAlways
        add(log)
        print(String(format: "THEMESCROLL appearance slowest %.1f s over %d steps", slowest, steps.count))
    }
}
