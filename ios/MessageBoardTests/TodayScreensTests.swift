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

/// The todos' history in a window, as PNGs in TODAY_SCREENS_DIR (TEST_RUNNER_TODAY_SCREENS_DIR),
/// light and dark. Skipped without it.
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
