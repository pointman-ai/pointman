import XCTest

/// Today scrolls wherever a drag starts (James, thread 649 [15613]): a swipe or a drag up that starts on a Waiting on
/// you card or on a todo moves the page as one beside them does, and the left swipes still do what they did (a todo's
/// deletes it, a card's marks it Done). Seeds what it needs on a local core: three questions to you from an agent
/// (Waiting on you's three cards) and 16 open todos, so the page is longer than the screen:
///   TEST_RUNNER_TODAY_SERVER=http://127.0.0.1:8874 TEST_RUNNER_TODAY_TOKEN=mb_… (yours) \
///   TEST_RUNNER_TODAY_AGENT_TOKEN=mb_… (an agent's, which asks the questions) \
///   xcodebuild test-without-building … -only-testing:MessageBoardUITests/TodayScrollUITests
final class TodayScrollUITests: XCTestCase {
    /// How far a page that scrolled moves at least (a swipe or a drag moves it a few hundred points).
    private let scrolled: CGFloat = 80
    private let app = XCUIApplication()
    /// a card is a button that carries its section's identifier (Today's, over the card's own)
    private var card: XCUIElement { app.buttons.matching(identifier: "today-needs_you").firstMatch }
    /// the empty space right of Waiting on you's title: nothing there takes a drag but the page
    private var gap: XCUICoordinate {
        app.staticTexts.matching(identifier: "today-needs_you").firstMatch
            .coordinate(withNormalizedOffset: CGVector(dx: 0, dy: 0.5)).withOffset(CGVector(dx: 260, dy: 0))
    }

    func testDragsOnCardsScrollToday() throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["TODAY_SERVER"], let token = env["TODAY_TOKEN"], let agent = env["TODAY_AGENT_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_TODAY_SERVER, TEST_RUNNER_TODAY_TOKEN and TEST_RUNNER_TODAY_AGENT_TOKEN")
        }
        XCUIDevice.shared.orientation = .portrait
        let todos = seed(server, token: token, agent: agent)
        XCTAssertGreaterThanOrEqual(todos.count, 16, "16 open todos on the board")
        guard todos.count >= 2 else { return }
        setSidebarItems(testedTabs, server: server, token: token)
        resetLayout(server: server, token: token)
        app.launchArguments = ["-DailiesServer", server, "-DailiesToken", token, "-DailiesTab", "today"]
        let first = row(todos[0].text), second = row(todos[1].text)

        // the control: a drag from beside Waiting on you's title scrolls Today (so the page is long enough to)
        today(first)
        shot("1-today-top")
        check("drag up beside the title", card, shot: "2-drag-up-beside-title") {
            self.gap.press(forDuration: 0.1, thenDragTo: self.gap.withOffset(CGVector(dx: 0, dy: -300)),
                           withVelocity: .default, thenHoldForDuration: 0.1)
        }

        // on a Waiting on you card: a swipe (XCUITest's flick), and a drag (a finger moved, then held)
        today(first)
        check("swipe up on a card", card, shot: "3-swipe-up-on-card") { self.card.swipeUp() }
        today(first)
        check("drag up on a card", card, shot: "4-drag-up-on-card") { self.drag(self.card) }

        // on a todo, once the todos are up in the middle of the screen
        today(first)
        bringTodos()
        shot("5-todos-in-view")
        check("swipe up on a todo", first, shot: "6-swipe-up-on-todo") { first.swipeUp() }
        today(first)
        bringTodos()
        check("drag up on a todo", first, shot: "7-drag-up-on-todo") { self.drag(first) }

        // a todo's left swipe still deletes it: gone here and from core's open todos
        today(first)
        bringTodos()
        XCTAssertTrue(second.isHittable, "the second todo is on screen")
        second.swipeLeft()
        XCTAssertTrue(second.waitForNonExistence(timeout: 5), "the swiped todo left Today")
        XCTAssertFalse(app.keyboards.firstMatch.exists, "the todo's swipe didn't start editing one")
        shot("8-todo-swiped-left")
        XCTAssertTrue(eventually { !self.open(server, token: token).contains { $0.id == todos[1].id } }, "core deleted the swiped todo")

        // a card's left swipe still marks it Done: gone here and from core's Needs you
        today(first)
        let label = card.label
        let post = waiting(server, token: token).first { label.contains($0.text) }
        XCTAssertNotNil(post, "the card's post is waiting on you in core")
        card.swipeLeft()
        let swiped = app.buttons.matching(NSPredicate(format: "identifier == 'today-needs_you' AND label == %@", label)).firstMatch
        XCTAssertTrue(swiped.waitForNonExistence(timeout: 5), "the swiped card left Today")
        XCTAssertFalse(app.buttons["BackButton"].exists, "the card's swipe didn't open its thread too")
        shot("9-card-swiped-left")
        XCTAssertTrue(eventually { !self.waiting(server, token: token).contains { $0.id == post?.id } }, "core took the card's Done")
    }

    /// Today afresh, at the top: the app launched again, its cards and todos drawn.
    private func today(_ todo: XCUIElement) {
        app.launch()
        XCTAssertTrue(card.waitForExistence(timeout: 20), "Waiting on you's cards")
        XCTAssertTrue(todo.waitForExistence(timeout: 10), "the todos")
    }

    /// The todos up into the middle of the screen: a slow drag from beside the title, held so the page stops there.
    private func bringTodos() {
        gap.press(forDuration: 0.1, thenDragTo: gap.withOffset(CGVector(dx: 0, dy: -300)), withVelocity: .slow,
                  thenHoldForDuration: 0.3)
        Thread.sleep(forTimeInterval: 0.5)
    }

    /// A finger on the element's middle, moved 300 points up and held there, so the page moves only as far as it's dragged.
    private func drag(_ element: XCUIElement) {
        let start = element.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        start.press(forDuration: 0.1, thenDragTo: start.withOffset(CGVector(dx: 0, dy: -300)), withVelocity: .default,
                    thenHoldForDuration: 0.1)
    }

    /// Does `gesture`, starting on `element`, scroll Today? Its top moves up by `scrolled` at least, and Today is still
    /// there: a gesture taken as a tap opens the card's thread instead.
    private func check(_ what: String, _ element: XCUIElement, shot name: String, _ gesture: () -> Void) {
        guard element.waitForExistence(timeout: 5), element.isHittable else {
            shot(name)
            return XCTFail("\(what): the element isn't on screen")
        }
        let before = settled(element)
        gesture()
        if app.buttons["BackButton"].waitForExistence(timeout: 1) {
            let opened = app.navigationBars.firstMatch.identifier
            print("TODAY-SCROLL \(what): opened “\(opened)” instead of scrolling")
            shot(name)
            return XCTFail("\(what): opened “\(opened)” instead of scrolling Today")
        }
        if app.keyboards.firstMatch.exists {          // a todo's text, tapped, edits it
            print("TODAY-SCROLL \(what): started editing (the keyboard is up)")
            XCTFail("\(what): started editing instead of scrolling Today")
        }
        let after = settled(element)
        report(what, before, after)
        shot(name)
        XCTAssertGreaterThan(before - after, scrolled, "\(what) scrolls Today")
    }

    /// Whether `done` comes true within 5 s (core takes an input a moment after the app shows it).
    private func eventually(_ done: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(5)
        while !done(), Date() < end { Thread.sleep(forTimeInterval: 0.25) }
        return done()
    }

    /// The row a todo's text is in (its circle and text are one button): its label, or its value while it's edited.
    private func row(_ text: String) -> XCUIElement {
        app.buttons.matching(NSPredicate(format: "identifier == 'today-todos' AND (label CONTAINS %@ OR value CONTAINS %@)",
                                         text, text)).firstMatch
    }

    /// Where the element's top is once the page has stopped moving (a swipe's fling goes on after it ends).
    private func settled(_ element: XCUIElement) -> CGFloat {
        var y = element.frame.minY
        for _ in 0..<12 {
            Thread.sleep(forTimeInterval: 0.3)
            let now = element.frame.minY
            if now == y { break }
            y = now
        }
        return y
    }

    private func report(_ what: String, _ before: CGFloat, _ after: CGFloat) {
        print("TODAY-SCROLL \(what): top \(Int(before)) → \(Int(after)), moved \(Int(before - after)) pt")
    }

    private func shot(_ name: String) {
        let a = XCTAttachment(screenshot: app.screenshot())
        a.name = name
        a.lifetime = .keepAlways
        add(a)
        print("TODAY-SCROLL shot \(name)")
    }

    // MARK: the board

    private struct Todo { let id: String, text: String }

    /// Three things waiting on you (the agent asks them, in #general) and the 16 todos "Scroll todo 01"…"16", each
    /// made again if an earlier run swiped it away; the open todos, in Today's order.
    private func seed(_ server: String, token: String, agent: String) -> [Todo] {
        let me = (call(server, token, "GET", "/v1/me") as? [String: Any])?["me"] as? [String: Any]
        let handle = me?["handle"] as? String ?? "james"
        let channels = (call(server, token, "GET", "/v1/workspaces/ws_1/channels?limit=200") as? [String: Any])?["channels"] as? [[String: Any]] ?? []
        let general = ((channels.first { $0["name"] as? String == "general" } ?? channels.first)?["id"] as? [String: Any])?["value"] as? String ?? "ch_1"
        let asked = waiting(server, token: token).count, build = Int(Date().timeIntervalSince1970) % 1000
        for n in asked..<max(3, asked) {      // each its own build number, so a card's text names one post
            _ = call(server, agent, "POST", "/v1/workspaces/ws_1/threads",
                     ["channel": ["value": general], "title": "Build \(build + n) for review",
                      "blocks": [["text": ["markdown": "@\(handle) can you look at build \(build + n) before I ship it?"]]]])
        }
        let have = Set(open(server, token: token).map(\.text))
        for n in 1...16 where !have.contains(String(format: "Scroll todo %02d", n)) {
            _ = call(server, token, "POST", "/v1/me/todos", ["todo": ["text": String(format: "Scroll todo %02d", n)]])
        }
        return open(server, token: token).filter { $0.text.hasPrefix("Scroll todo ") }
    }

    /// Your open todos, as core lists them (ListTodos: each id its own message, `{"value": "todo_12"}`).
    private func open(_ server: String, token: String) -> [Todo] {
        let day = call(server, token, "GET", "/v1/me/todos?tz=\(TimeZone.current.identifier)") as? [String: Any]
        return (day?["open"] as? [[String: Any]] ?? []).compactMap { t in
            guard let id = (t["id"] as? [String: Any])?["value"] as? String, let text = t["text"] as? String else { return nil }
            return Todo(id: id, text: text)
        }
    }

    /// The posts waiting on you (ListNeedsYou): their ids and words (their first text block's).
    private func waiting(_ server: String, token: String) -> [(id: String, text: String)] {
        let items = (call(server, token, "GET", "/v1/workspaces/ws_1/needsYou") as? [String: Any])?["items"] as? [[String: Any]] ?? []
        return items.compactMap { item in
            guard let post = item["post"] as? [String: Any], let id = (post["id"] as? [String: Any])?["value"] as? String,
                  let text = (post["blocks"] as? [[String: Any]] ?? []).lazy.compactMap({ ($0["text"] as? [String: Any])?["markdown"] as? String }).first
            else { return nil }
            return (id, text)
        }
    }

    private func call(_ server: String, _ token: String, _ method: String, _ path: String, _ body: [String: Any]? = nil) -> Any? {
        var req = URLRequest(url: URL(string: server + path)!)
        req.httpMethod = method
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        if let body {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try? JSONSerialization.data(withJSONObject: body)
        }
        var out: Any?
        let done = DispatchSemaphore(value: 0)
        URLSession.shared.dataTask(with: req) { data, _, _ in
            out = data.flatMap { try? JSONSerialization.jsonObject(with: $0) }
            done.signal()
        }.resume()
        _ = done.wait(timeout: .now() + 10)
        return out
    }
}
