import SwiftUI
import XCTest
@testable import MessageBoard

/// Your todos' history as a test says core has it (core isn't asked): the days in pages, each day's todos; and
/// what was asked for.
final class FakeTodaySource: TodaySource {
    var days: [TodoDayCount] = []
    var todos: [String: TodoDay] = [:]
    var fails = false
    private(set) var asked: [String] = []

    func todos(day: String?) async throws -> TodoDay {
        asked.append("todos \(day ?? "today")")
        if fails { throw URLError(.notConnectedToInternet) }
        return todos[day ?? ""] ?? TodoDay(day: day ?? "", open: [], done: [])
    }

    func todoDays(before: String?, limit: Int) async throws -> [TodoDayCount] {
        asked.append("days before=\(before ?? "-") limit=\(limit)")
        if fails { throw URLError(.notConnectedToInternet) }
        return Array(days.filter { before == nil || $0.day < before! }.sorted { $0.day > $1.day }.prefix(limit))
    }
}

/// Today's sections' order (Today/TodayOrder.swift): shown in order, the rest to add, moves, hides and shows;
/// and Settings' row, which names them short.
final class TodayOrderTests: XCTestCase {
    private let reviews = TodayOffer(id: "ext:github/reviews", title: "Reviews", from: "github")
    private let standup = TodayOffer(id: "ext:dailies/standup", title: "", from: "dailies")

    func testShownInYourOrderAndTheRestToAdd() {
        let order = TodayOrder(order: ["todos", "rings", "todos", ""])
        XCTAssertEqual(order.ids, ["todos", "rings"], "each once, none empty")
        XCTAssertEqual(order.shown.map(\.title), ["Todos", "Rings"])
        XCTAssertEqual(order.hidden.map(\.id), ["needs_you", "done"], "core's own are always there to add")
        XCTAssertEqual(order.rows.map(\.id), ["todos", "rings", "needs_you", "done"])
        XCTAssertFalse(order.changed)
    }

    func testOffersJoinTheHiddenWithTheirTitles() {
        var order = TodayOrder(order: TodayPage.defaultOrder)
        order.offer([TodayOffer(id: "rings", title: "Rings", from: "core"), reviews, standup])
        XCTAssertEqual(order.hidden.map(\.id), ["ext:github/reviews", "ext:dailies/standup"])
        XCTAssertEqual(order.hidden.map(\.title), ["Reviews", "Standup"], "an empty title is made from the id")
        XCTAssertEqual(order.hidden.map(\.detail), ["From github", "From dailies"])
        XCTAssertEqual(order.shown.first?.detail, "Needs you, agents at work, machines", "core's keep saying what they show")
        XCTAssertFalse(order.changed, "offers alone change nothing saved")
    }

    func testAnExtensionNoLongerOfferedSaysSo() {
        var order = TodayOrder(order: ["rings", "ext:linear/cycle"])
        XCTAssertEqual(order.shown.last?.title, "Cycle")
        XCTAssertEqual(order.shown.last?.detail, "From linear")
        XCTAssertFalse(order.shown.last?.gone ?? true, "not known to be gone before the offers come")
        order.offer([reviews])
        let cycle = order.shown.last
        XCTAssertEqual(cycle?.id, "ext:linear/cycle", "still shown until you hide it")
        XCTAssertEqual(cycle?.gone, true)
        XCTAssertEqual(cycle?.detail, "No machine runs it now")
        order.hide("ext:linear/cycle")
        XCTAssertTrue(order.hidden.contains { $0.id == "ext:linear/cycle" }, "and there to show again while you're here")
        XCTAssertEqual(order.ids, ["rings"])
    }

    func testSectionTitlesFromCore() {
        let order = TodayOrder(order: ["needs_you", "ext:github/reviews"],
                               sections: [TodaySection(id: "ext:github/reviews", title: "PRs to review", pane: nil)])
        XCTAssertEqual(order.shown.map(\.title), ["Waiting on you", "PRs to review"])
    }

    func testMovesStopAtTheEnds() {
        var order = TodayOrder(order: TodayPage.defaultOrder)
        XCTAssertFalse(order.move("rings", by: -1))
        XCTAssertTrue(order.move("rings", by: 1))
        XCTAssertEqual(order.ids, ["needs_you", "rings", "todos", "done"])
        XCTAssertFalse(order.move("done", by: 1))
        XCTAssertTrue(order.changed)
        XCTAssertTrue(order.move("rings", by: -1))
        XCTAssertFalse(order.changed, "back as it was")
        order.hide("todos")
        XCTAssertFalse(order.move("todos", by: -1), "a hidden one doesn't move")
    }

    func testDragsAsAListMovesThem() {
        var order = TodayOrder(order: ["a", "b", "c", "d"])
        order.move(fromOffsets: IndexSet(integer: 0), toOffset: 2)
        XCTAssertEqual(order.ids, ["b", "a", "c", "d"])
        order.move(fromOffsets: IndexSet(integer: 3), toOffset: 0)
        XCTAssertEqual(order.ids, ["d", "b", "a", "c"])
        order.move(fromOffsets: IndexSet([0, 2]), toOffset: 4)
        XCTAssertEqual(order.ids, ["b", "c", "d", "a"])
        var array = ["d", "b", "a", "c"]
        array.move(fromOffsets: IndexSet([0, 2]), toOffset: 4)
        XCTAssertEqual(array, order.ids, "as SwiftUI's own move does")
    }

    func testHidingAndShowingAgainPutsItBack() {
        var order = TodayOrder(order: TodayPage.defaultOrder)
        order.toggle("needs_you")
        XCTAssertEqual(order.ids, ["rings", "todos", "done"])
        XCTAssertEqual(order.hidden.map(\.id), ["needs_you"])
        order.toggle("needs_you")
        XCTAssertEqual(order.ids, TodayPage.defaultOrder, "where it was")
        XCTAssertFalse(order.changed)

        order.offer([reviews])
        order.show("ext:github/reviews")
        XCTAssertEqual(order.ids.last, "ext:github/reviews", "a new one goes last")
        order.show("nothing-offered")
        XCTAssertFalse(order.isShown("nothing-offered"), "only what's known can be shown")
        XCTAssertEqual(order.ids, TodayPage.defaultOrder + ["ext:github/reviews"])
    }

    /// app.toml edited (or another device saved) while Edit Today is open (James, 7945 [8039]).
    func testAnEditElsewhereIsShownWhenNothingsChangedHere() {
        var order = TodayOrder(order: TodayPage.defaultOrder)
        order.offer([reviews])
        order.hide("needs_you")
        order.show("needs_you")
        order.follow(["todos", "rings", "todos", "ext:linear/cycle"])
        XCTAssertEqual(order.ids, ["todos", "rings", "ext:linear/cycle"], "as the file has it, each once")
        XCTAssertEqual(order.saved, order.ids)
        XCTAssertFalse(order.changed)
        XCTAssertFalse(order.overtaken)
        XCTAssertEqual(order.shown.last?.title, "Cycle", "a section only the file named")
        XCTAssertEqual(order.shown.last?.gone, true, "and no machine runs it")
        XCTAssertTrue(order.hidden.contains { $0.id == "ext:github/reviews" })
        order.show("needs_you")
        XCTAssertEqual(order.ids.last, "needs_you", "where it was before isn't where it was in the file")
    }

    func testAnEditElsewhereDoesntUndoYours() {
        var order = TodayOrder(order: TodayPage.defaultOrder)
        order.move("todos", by: -1)
        order.follow(["rings", "done"])
        XCTAssertEqual(order.ids, ["rings", "todos", "needs_you", "done"], "yours stays")
        XCTAssertTrue(order.overtaken)
        XCTAssertTrue(order.changed, "so saving puts it in the file's place")
        XCTAssertEqual(order.saved, ["rings", "done"])
        order.follow(order.ids)
        XCTAssertFalse(order.overtaken, "saved as it is here (this one's own save)")
        XCTAssertFalse(order.changed)
    }

    func testTheSameOrderAgainChangesNothing() {
        var order = TodayOrder(order: ["rings", "todos"])
        order.move("todos", by: -1)
        let before = order
        order.follow(["rings", "todos", "rings"])
        XCTAssertEqual(order, before)
    }

    func testEverythingHidden() {
        var order = TodayOrder(order: TodayPage.defaultOrder)
        for id in TodayPage.defaultOrder { order.hide(id) }
        XCTAssertEqual(order.ids, [])
        XCTAssertEqual(order.rows.map(\.id), TodayPage.defaultOrder)
    }

    func testExtensionIds() {
        XCTAssertEqual(TodayOrder.parts("ext:github/reviews").ext, "github")
        XCTAssertEqual(TodayOrder.parts("ext:github/reviews").name, "reviews")
        XCTAssertNil(TodayOrder.parts("todos").ext)
        XCTAssertEqual(TodayOrder.row("ext:gh/open_prs").title, "Open prs")
    }

    /// Settings › General › Today's sections names the shown ones short, in order (thread 649 [9176]).
    func testTheRowNamesThemShort() {
        XCTAssertEqual(TodayOrder.summary(TodayPage.defaultOrder), "Rings, Needs you, Todos, Done")
        XCTAssertEqual(TodayOrder.summary(["todos", "ext:github/reviews", "todos"]), "Todos, Reviews")
        XCTAssertEqual(TodayOrder.summary([]), "None, just the date")
        XCTAssertEqual(TodayOrder.summary(TodayPage.defaultOrder + ["ext:github/reviews", "ext:linear/cycle"]),
                       "Rings, Needs you, Todos, Done +2", "past four, how many more")
    }

    /// The iPhone's page saves as you go: what it saved is your order as saved, so an edit elsewhere after it
    /// is shown, not taken for one that overtook yours.
    func testASaveFromHereIsYourSavedOrder() {
        var order = TodayOrder(order: TodayPage.defaultOrder)
        order.hide("done")
        XCTAssertTrue(order.changed)
        order.took(order.ids)
        XCTAssertFalse(order.changed)
        XCTAssertEqual(order.saved, ["rings", "needs_you", "todos"])
        order.follow(["todos", "rings"])
        XCTAssertEqual(order.ids, ["todos", "rings"], "shown as the file has it")
        XCTAssertFalse(order.overtaken)
    }

    /// A save that failed: back to what's saved, so the switches say what Today shows.
    func testAFailedSaveGoesBack() {
        var order = TodayOrder(order: TodayPage.defaultOrder)
        order.hide("rings")
        order.move("done", by: -1)
        order.revert()
        XCTAssertEqual(order.ids, TodayPage.defaultOrder)
        XCTAssertFalse(order.changed)
        order.hide("todos")
        order.show("todos")
        XCTAssertEqual(order.ids, TodayPage.defaultOrder, "a hide after it remembers its own place")
    }
}

/// The todos' history (Today/TodoHistory.swift): days a page at a time, newest first, and each day's todos.
@MainActor
final class TodoHistoryTests: XCTestCase {
    private func days(_ n: Int, from: String = "2026-10-11") -> [TodoDayCount] {
        let first = TodayDay.date(from, zone: TimeZone(identifier: "UTC")!)!
        return (0..<n).map { i in
            TodoDayCount(day: TodayDay.name(first.addingTimeInterval(Double(-i) * 86400), zone: TimeZone(identifier: "UTC")!),
                         done: i % 3, open: i % 2)
        }
    }

    private func todo(_ id: String, _ text: String, done: Bool) -> Todo {
        Todo(id: id, text: text, link: nil, position: 1, createdAt: "2026-10-11T08:00:00Z", doneAt: done ? "2026-10-11T15:30:00.123Z" : nil)
    }

    func testStartsOnTheNewestDay() async {
        let core = FakeTodaySource()
        core.days = days(3)
        core.todos["2026-10-11"] = TodoDay(day: "2026-10-11", open: [todo("todo_2", "Reply to Dawn", done: false)],
                                           done: [todo("todo_1", "Ship Edit Today", done: true)])
        let history = TodoHistory(page: 30)
        await history.start(core, pick: true)
        XCTAssertEqual(history.days.map(\.day), ["2026-10-11", "2026-10-10", "2026-10-09"])
        XCTAssertEqual(history.picked, "2026-10-11")
        XCTAssertEqual(history.todos["2026-10-11"]?.done.map(\.text), ["Ship Edit Today"])
        XCTAssertFalse(history.more, "a short page is the last")
        XCTAssertEqual(core.asked, ["days before=- limit=30", "todos 2026-10-11"])

        await history.start(core, pick: true)
        XCTAssertEqual(core.asked.count, 2, "started once")
    }

    func testTheIPhoneStartsOnTheDays() async {
        let core = FakeTodaySource()
        core.days = days(2)
        let history = TodoHistory()
        await history.start(core, pick: false)
        XCTAssertNil(history.picked)
        XCTAssertEqual(core.asked, ["days before=- limit=30"])
    }

    func testSteppingPastTheOldestReadsTheNextPage() async {
        let core = FakeTodaySource()
        core.days = days(5)
        let history = TodoHistory(page: 2)
        await history.start(core, pick: true)
        XCTAssertEqual(history.days.count, 2)
        XCTAssertTrue(history.more)
        await history.step(1)
        XCTAssertEqual(history.picked, "2026-10-10")
        await history.step(1)
        XCTAssertEqual(history.picked, "2026-10-09", "the next page came first")
        XCTAssertTrue(core.asked.contains("days before=2026-10-10 limit=2"))
        await history.step(1); await history.step(1)
        XCTAssertEqual(history.picked, "2026-10-07")
        XCTAssertFalse(history.more)
        await history.step(1)
        XCTAssertEqual(history.picked, "2026-10-07", "nothing older")
        XCTAssertEqual(history.days.count, 5)
        await history.step(-1)
        XCTAssertEqual(history.picked, "2026-10-08")
        let reads = core.asked.filter { $0.hasPrefix("todos") }
        XCTAssertEqual(reads.count, Set(reads).count, "each day read once")
    }

    func testANewerStepAtTheTopStays() async {
        let core = FakeTodaySource()
        core.days = days(2)
        let history = TodoHistory()
        await history.start(core, pick: true)
        await history.step(-1)
        XCTAssertEqual(history.picked, "2026-10-11")
    }

    func testCoreUnreachableSaysSoAndTriesAgain() async {
        let core = FakeTodaySource()
        core.days = days(2)
        core.fails = true
        let history = TodoHistory()
        await history.start(core, pick: true)
        XCTAssertNotNil(history.problem)
        XCTAssertFalse(history.started)
        core.fails = false
        await history.start(core, pick: true)
        XCTAssertNil(history.problem)
        XCTAssertEqual(history.picked, "2026-10-11")
    }

    func testPagesMergeNewestFirstEachOnce() {
        let merged = TodoHistory.merged(days(2, from: "2026-10-10"), into: days(2))
        XCTAssertEqual(merged.map(\.day), ["2026-10-11", "2026-10-10", "2026-10-09"])
        XCTAssertNil(TodoHistory.stepped(days(2), from: 1, by: 1))
        XCTAssertEqual(TodoHistory.stepped(days(2), from: -1, by: 1), 0, "nothing picked: the newest")
    }

    func testDayNames() {
        let utc = TimeZone(identifier: "UTC")!
        let now = TodayDay.date("2026-10-12", zone: utc)!.addingTimeInterval(9 * 3600)
        XCTAssertEqual(TodoHistory.label("2026-10-12", now: now, zone: utc), "Today")
        XCTAssertEqual(TodoHistory.label("2026-10-11", now: now, zone: utc), "Yesterday")
        let older = TodoHistory.label("2026-10-04", now: now, zone: utc)
        XCTAssertTrue(older.contains("4") && !older.contains("2026"), older)
        XCTAssertTrue(TodoHistory.label("2025-12-31", now: now, zone: utc).contains("2025"), "another year's says it")
        XCTAssertEqual(TodoHistory.counts(TodoDayCount(day: "x", done: 3, open: 2)), "3 done · 2 open")
        XCTAssertEqual(TodoHistory.counts(TodoDayCount(day: "x", done: 0, open: 1)), "1 open")
    }
}

/// Settings' Today's sections (its row and the editor's page) and the todos' history in a window, as PNGs in
/// TODAY_SCREENS_DIR (TEST_RUNNER_TODAY_SCREENS_DIR), light and dark. Skipped without it.
@MainActor
final class TodayScreensRenderTests: XCTestCase {
    func testRenderScreens() async throws {
        guard let dir = ProcessInfo.processInfo.environment["TODAY_SCREENS_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("TODAY_SCREENS_DIR not set")
        }
        let core = FakeTodaySource()
        let today = TodayDay.name(.now)
        let day = { (back: Int) in TodayDay.name(Calendar.current.date(byAdding: .day, value: -back, to: .now)!) }
        core.days = [TodoDayCount(day: today, done: 2, open: 3), TodoDayCount(day: day(1), done: 4, open: 1),
                     TodoDayCount(day: day(2), done: 3, open: 0), TodoDayCount(day: day(4), done: 1, open: 2),
                     TodoDayCount(day: day(7), done: 5, open: 0)]
        func todo(_ n: Int, _ text: String, done: String? = nil) -> Todo {
            Todo(id: "todo_\(n)", text: text, link: nil, position: Double(n), createdAt: "2026-10-11T08:00:00Z",
                 doneAt: done.map { "\(day(1))T\($0):00Z" })
        }
        core.todos[day(1)] = TodoDay(day: day(1), open: [todo(5, "Write up the Linux check for the node")],
                                     done: [todo(1, "Review todaycore's /v1/me/todos", done: "08:12"),
                                            todo(2, "Reply to Dawn about the rings", done: "10:40"),
                                            todo(3, "Book the iPad for UI tests", done: "13:05"),
                                            todo(4, "Merge the apps half of MB-410", done: "16:58")])

        let model = AppModel()
        model.config = AppConfig(version: 1, values: [AppConfig.todayKey: .array(["rings", "todos", "needs_you", "ext:github/reviews"]
            .map(JSONValue.string))])
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.makeKeyAndVisible()
        defer { window.isHidden = true }

        func shoot(_ name: String, _ view: some View) async throws {
            for style in [UIUserInterfaceStyle.light, .dark] {
                window.overrideUserInterfaceStyle = style
                window.rootViewController = UIHostingController(rootView: view.environment(model))
                try await Task.sleep(for: .seconds(1.2))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                let url = dir.appendingPathComponent("\(name)-\(style == .dark ? "dark" : "light").png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
        let offers = FakeTodayCore(page: TodayPage(day: today, version: 1, sections: [], available: [
            TodayOffer(id: "rings", title: "Rings", from: "core"), TodayOffer(id: "needs_you", title: "Waiting on you", from: "core"),
            TodayOffer(id: "todos", title: "Todos", from: "core"), TodayOffer(id: "done", title: "Done today", from: "core"),
            TodayOffer(id: "ext:github/reviews", title: "Reviews", from: "github"),
            TodayOffer(id: "ext:linear/cycle", title: "This cycle", from: "linear")]))
        try await shoot("today-sections-row", NavigationStack {
            Form { Section("Today") { TodaySectionsRow() } }
                .navigationTitle("General")
                .navigationBarTitleDisplayMode(.inline)
        })
        try await shoot("today-sections", NavigationStack { EditTodayView(source: offers) })
        try await shoot("today-sections-editing", NavigationStack {
            EditTodayView(source: offers).environment(\.editMode, .constant(.active))
        })
        try await shoot("todo-history", TodoHistoryView(source: core))
        let history = TodoHistory()
        await history.start(core, pick: false)
        await history.pick(day(1))
        try await shoot("todo-history-day", NavigationStack {
            ScrollView { TodoDayPage(day: day(1), todos: history.todos[day(1)]) }
                .lookSky()
                .navigationTitle(TodoHistory.label(day(1)))
                .navigationBarTitleDisplayMode(.inline)
        })
    }
}
