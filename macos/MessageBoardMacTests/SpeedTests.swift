import AppKit
import SwiftUI
import XCTest
@testable import Message_Board

/// MB-307/MB-310: requests tallied by route, and a sent post shown once.
@MainActor
final class SpeedTests: XCTestCase {
    func testCoresOwnTimeFromServerTiming() {
        let slow = CoreTiming(#"db;dur=1203.5;desc="111 statements", total;dur=1340.2"#)
        XCTAssertEqual(slow, CoreTiming(total: 1340.2, db: 1203.5, statements: 111))
        XCTAssertEqual(slow?.description, "core 1340 ms (db 1204 ms, 111 statements)")
        XCTAssertEqual(CoreTiming("total;dur=1.2")?.description, "core 1 ms")
        XCTAssertNil(CoreTiming(#"db;dur=0.4;desc="2 statements""#))
    }

    /// core's average is over the replies that said it, and so is the wait beside it
    func testCoresAverageIsOverTheSameReplies() {
        XCTAssertEqual(Requests.averages(count: 2, wait: 600, timed: 2, timedWait: 600, core: 200), "300 ms, core 100 ms")
        XCTAssertEqual(Requests.averages(count: 4, wait: 1208, timed: 3, timedWait: 1020, core: 960), "302 ms; 3 timed: 340 ms, core 320 ms")
        XCTAssertEqual(Requests.averages(count: 2, wait: 500, timed: 0, timedWait: 0, core: 0), "250 ms")
    }

    /// Today's reloads read only what's newer than they had (thread 2800 [5067]): each post once, the newer copy.
    func testTodayMergesTheNewerOverWhatItHad() throws {
        func item(_ id: Int, _ at: Double, _ body: String) throws -> InboxItem {
            let m: [String: Any] = ["id": id, "channel_id": 1, "thread_id": 1, "body": body, "kind": "message", "meta": [:],
                                    "created_at": at, "deleted": false, "reply_count": 0, "attachments": [],
                                    "attachment_count": 0, "reactions": [], "mentions": []]
            return InboxItem(why: "mention", message: try API.decoder.decode(Message.self, from: JSONSerialization.data(withJSONObject: m)),
                             unread: false)
        }
        let had = [try item(2, 200, "✅ two"), try item(1, 100, "✅ one")]
        let merged = TodayState.merged([try item(3, 300, "✅ three"), try item(2, 200, "✅ two, edited")], into: had)
        XCTAssertEqual(merged.map(\.message.id), [3, 2, 1])
        XCTAssertEqual(merged[1].message.body, "✅ two, edited")
        XCTAssertEqual(TodayState.results(merged, since: 150).map(\.message.id), [3, 2])
    }

    func testRoutesFoldTheirIds() {
        let route = { (s: String) in Requests.route(URL(string: "https://board.example" + s)) }
        XCTAssertEqual(route("/v1/workspaces/ws_1/threads/thr_649/posts?after=3"), "/v1/workspaces/{id}/threads/{id}/posts")
        XCTAssertEqual(route("/v1/workspaces/ws_1/posts/post_31877/actions/2"), "/v1/workspaces/{id}/posts/{id}/actions/{id}")
        XCTAssertEqual(route("/v1/workspaces/ws_1/telemetry"), "/v1/workspaces/{id}/telemetry")
        XCTAssertEqual(route("/api/threads/2255"), "/api/threads/{id}")
        XCTAssertEqual(route("/v1/workspaces/ws_1/machines/mac_m4"), "/v1/workspaces/{id}/machines/mac_m4")
    }

    private func message(_ id: Int, by author: Int, _ body: String) -> Message {
        let json: [String: Any] = ["id": id, "channel_id": 3, "thread_id": 5, "author": ["id": author, "handle": "james", "name": "James", "kind": "human"],
                                   "body": body, "kind": "message", "meta": [:], "created_at": 1_791_400_000, "deleted": false,
                                   "reply_count": 0, "attachments": [], "attachment_count": 0, "reactions": [], "mentions": []]
        return try! API.decoder.decode(Message.self, from: JSONSerialization.data(withJSONObject: json))
    }

    func testYourPostArrivingFirstLeavesTheOutbox() {
        let model = AppModel(api: API(baseURL: URL(string: "http://127.0.0.1:9")!, token: ""))
        model.me = try! API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject:
            ["id": 9, "handle": "james", "name": "James", "kind": "human"]))
        _ = model.queue("on it", files: [], in: 5)
        _ = model.queue("on it", files: [], in: 5)
        let other = model.queue("something else", files: [], in: 5)
        model.settleOutbox(5, with: [message(1, by: 7, "on it")])            // someone else's: stays
        XCTAssertEqual(model.outbox[5]?.count, 3)
        model.settleOutbox(5, with: [message(2, by: 9, "on it\n")])          // yours, from the stream: one goes
        XCTAssertEqual(model.outbox[5]?.map(\.body), ["on it", "something else"])
        XCTAssertEqual(model.outbox[5]?.last?.id, other)
    }
}

/// MB-308: which posts of a real thread are slow to draw. Local only: it reads a copy of a thread's
/// disk cache at /tmp/loupe-649.json (skipped where there's none).
@MainActor
final class RealThreadDrawTests: XCTestCase {
    func testWhichPostsAreSlowToDraw() throws {
        let path = ProcessInfo.processInfo.environment["MB_THREAD_JSON"] ?? "/tmp/loupe-649.json"
        guard let data = FileManager.default.contents(atPath: path) else { throw XCTSkip("no \(path)") }
        let detail = try JSONDecoder().decode(ThreadDetail.self, from: data)
        let model = AppModel()
        let posts = Array(detail.posts.suffix(50))
        _ = PostFixtures.timeToDraw(Array(posts.prefix(3)), lazy: true, model: model)        // warm up
        var each: [(Double, Message)] = []
        for m in posts { each.append((PostFixtures.timeToDraw([m], lazy: false, model: model), m)) }
        for (ms, m) in each.sorted(by: { $0.0 > $1.0 }).prefix(8) {
            print(String(format: "DRAW %.0f ms post %d: %@", ms, m.id, PerfDrawn.thread(m.id, [m])))
        }
        print(String(format: "DRAW all 50, lazy: %.0f ms", PostFixtures.timeToDraw(posts, lazy: true, model: model)))
    }
}

/// The main thread held up is logged as a stall once it's free (MainStalls).
@MainActor
final class MainStallTests: XCTestCase {
    func testAHeldMainThreadIsLogged() async throws {
        var stalls: [Double] = []
        Perf.onStall = { stalls.append($0) }
        defer { Perf.onStall = nil }
        MainStalls.start(inFront: false)
        try await Task.sleep(for: .milliseconds(2300))          // its timer starts 2 s in
        XCTAssertTrue(stalls.isEmpty, "nothing held it yet")
        Thread.sleep(forTimeInterval: 0.4)                       // a stuck main thread
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(stalls.count, 1)
        XCTAssertGreaterThan(stalls.first ?? 0, 250)
    }
}

/// Draws a real thread's posts over and over for `MB_DRAW_LOOP` seconds, for a profiler to watch
/// (`sample <pid>`): which parts of a post's row cost the most. Off unless asked for.
@MainActor
final class RowCostLoopTests: XCTestCase {
    func testDrawLoop() throws {
        guard let seconds = ProcessInfo.processInfo.environment["MB_DRAW_LOOP"].flatMap(Double.init) else { throw XCTSkip("set MB_DRAW_LOOP") }
        let path = ProcessInfo.processInfo.environment["MB_THREAD_JSON"] ?? "/tmp/loupe-1018.json"
        guard let data = FileManager.default.contents(atPath: path) else { throw XCTSkip("no \(path)") }
        let posts = Array(try JSONDecoder().decode(ThreadDetail.self, from: data).posts.suffix(50))
        let model = AppModel()
        let end = Date().addingTimeInterval(seconds)
        var times: [Double] = []
        while Date() < end { times.append(PostFixtures.timeToDraw(posts, lazy: false, model: model)) }
        times.sort()
        print(String(format: "ROWLOOP %d draws of 50 posts: median %.0f ms", times.count, times[times.count / 2]))
    }
}

/// What a post's text costs before it's laid out: its links found and its markdown read
/// (MessageText.attributed), for every post of a real thread. Local only, as above.
@MainActor
final class PostTextCostTests: XCTestCase {
    func testWhatReadingPostsTextCosts() throws {
        for path in ["/tmp/loupe-649.json", "/tmp/loupe-1018.json"] {
            guard let data = FileManager.default.contents(atPath: path) else { continue }
            let posts = try JSONDecoder().decode(ThreadDetail.self, from: data).posts.suffix(50)
            _ = posts.map { MessageText.attributed($0.body, me: "james") }                // warm up
            let start = DispatchTime.now().uptimeNanoseconds
            for _ in 0..<10 { for m in posts { _ = MessageText.attributed(m.body, me: "james", here: m.channelId) } }
            let ms = Double(DispatchTime.now().uptimeNanoseconds - start) / 1_000_000 / 10
            print(String(format: "TEXTCOST %@: %.1f ms for %d posts (%.2f ms each)", path, ms, posts.count, ms / Double(posts.count)))
            let parts = DispatchTime.now().uptimeNanoseconds
            for _ in 0..<10 { for m in posts { _ = PostSegments.split(m.body); _ = PostShape.isLong(m.body) } }
            let partsMs = Double(DispatchTime.now().uptimeNanoseconds - parts) / 1_000_000 / 10
            let code = posts.flatMap { PostSegments.split($0.body) }.compactMap { part -> CodeBlock? in
                if case .code(let c) = part { return c } else { return nil }
            }
            let coloured = DispatchTime.now().uptimeNanoseconds
            for _ in 0..<10 { for c in code { _ = Syntax.attributed(c.lines.joined(separator: "\n"), fence: c.language, palette: ActiveLook.shared.syntax) } }
            let codeMs = Double(DispatchTime.now().uptimeNanoseconds - coloured) / 1_000_000 / 10
            print(String(format: "TEXTCOST %@: parts %.1f ms, %d code blocks coloured %.1f ms", path, partsMs, code.count, codeMs))
        }
    }
}

/// MB-309: a thread you've seen, from the click to its newest post drawn, as the window draws it:
/// the whole ThreadView (title, status, posts, reply box) from the memory cache. Local only, from a
/// copy of a thread's disk cache at /tmp/loupe-649.json.
@MainActor
final class CachedOpenTests: XCTestCase {
    func testACachedThreadOpens() throws {
        let path = ProcessInfo.processInfo.environment["MB_THREAD_JSON"] ?? "/tmp/loupe-649.json"
        guard let data = FileManager.default.contents(atPath: path) else { throw XCTSkip("no \(path)") }
        let whole = try JSONDecoder().decode(ThreadDetail.self, from: data)
        let n = ProcessInfo.processInfo.environment["MB_OPEN_POSTS"].flatMap(Int.init) ?? whole.posts.count
        let detail = ThreadDetail(thread: whole.thread, posts: Array(whole.posts.suffix(n)), present: whole.present, status: whole.status)
        let model = AppModel(api: API(baseURL: URL(string: "https://open-\(UUID().uuidString).example")!, token: "mb_test"))
        model.threadCache[detail.thread.id] = detail
        let nav = Navigator()
        var times: [Double] = []
        let rounds = Int(ProcessInfo.processInfo.environment["MB_OPEN_ROUNDS"] ?? "4") ?? 4
        for _ in 0..<rounds {
            var drawn: Double?
            Perf.onEnd = { name, ms, _ in if name == "thread" { drawn = ms } }
            let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 760, height: 900), styleMask: [.borderless],
                                  backing: .buffered, defer: false)
            window.orderFront(nil)
            Perf.start("thread-\(detail.thread.id)")
            let seeded = ProcessInfo.processInfo.environment["MB_OPEN_UNSEEDED"] == nil      // as PanelBody makes it
            window.contentView = NSHostingView(rootView: ThreadView(threadId: detail.thread.id, cached: seeded ? detail : nil).id(UUID())
                .environment(model).environment(nav).frame(width: 760, height: 900))
            let end = Date().addingTimeInterval(5)
            while drawn == nil, Date() < end { RunLoop.main.run(until: Date().addingTimeInterval(0.005)) }
            window.orderOut(nil)
            window.contentView = nil
            if let drawn { times.append(drawn) }
        }
        Perf.onEnd = nil
        print("OPEN cached thread \(detail.thread.id): " + times.map { String(format: "%.0f", $0) }.joined(separator: ", ") + " ms")
        XCTAssertFalse(times.isEmpty)
    }
}

/// Today draws as it was last loaded, at once, while it loads again (sprint, thread 6216).
final class KeptTodayTests: XCTestCase {
    func testTodayIsKeptAndAnotherDaysLendsOnlyWhatIsntTheDays() throws {
        let run = AgentRun(id: 1, handle: "scene", name: "Scene", channelId: 3, threadId: 9, triggerMessageId: nil, status: "running",
                           sessionId: nil, startedAt: 100, finishedAt: nil, costUsd: nil, error: nil, summary: nil, activity: nil, steps: nil)
        var state = TodayState()
        state.working = [run]
        state.today = [run]
        state.machines = 3
        state.machinesOnline = 2
        let kept = try JSONDecoder().decode(KeptToday.self, from: JSONEncoder().encode(KeptToday(day: 1000, state: state)))
        XCTAssertEqual(kept.shown(on: 1000), state, "the same day: all of it")
        let tomorrow = kept.shown(on: 1000 + 86_400)
        XCTAssertTrue(tomorrow.working.isEmpty && tomorrow.today.isEmpty, "yesterday's runs aren't today's")
        XCTAssertEqual(tomorrow.machines, 3)
        XCTAssertEqual(tomorrow.machinesOnline, 2)
    }
}

/// A thread's agents at work from run events, which carry the run (sprint, thread 6216): no request
/// after each, and a run that ended goes.
@MainActor
final class LiveRunsTests: XCTestCase {
    private func run(_ id: Int, _ status: String, at: Double = 100) -> AgentRun {
        AgentRun(id: id, handle: "scene", name: "Scene", channelId: 3, threadId: 9, triggerMessageId: nil, status: status,
                 sessionId: nil, startedAt: at, finishedAt: nil, costUsd: nil, error: nil, summary: nil, activity: nil, steps: nil)
    }

    func testRunsComeGoAndChangeInPlace() {
        let working = [run(1, "running", at: 100)]
        XCTAssertEqual(LiveRuns.merged(working, with: [run(2, "running", at: 50)]).map(\.id), [2, 1], "a new one, by when it started")
        XCTAssertEqual(LiveRuns.merged(working, with: [run(1, "cancelling")]).first?.status, "cancelling", "stopping is still at work")
        XCTAssertTrue(LiveRuns.merged(working, with: [run(1, "done")]).isEmpty, "an ended one goes")
        XCTAssertTrue(LiveRuns.merged([], with: [run(3, "failed")]).isEmpty)
    }

    func testOnlyWhatChangedSinceTheLastEventApplies() {
        let before = [run(1, "running")], after = [run(1, "running"), run(2, "running")]
        XCTAssertEqual(LiveRuns.changed(before, after).map(\.id), [2], "run 1's old news isn't applied again")
        XCTAssertEqual(LiveRuns.changed(nil, before).map(\.id), [1])
    }

    func testARunEventCarriesItsRunSoNothingIsAsked() throws {
        let model = AppModel(api: API(baseURL: URL(string: "https://runs-\(UUID().uuidString).example")!, token: "mb_test"))
        let json: [String: Any] = ["at": "2026-10-09T18:00:00Z", "cursor": "ev_7", "workspace": "ws_1", "type": "run.updated",
                                   "channel": "ch_3", "thread": "thr_9",
                                   "run": ["id": "run_5", "status": "running", "channel": "ch_3", "thread": "thr_9",
                                           "started_at": "2026-10-09T17:59:00Z",
                                           "agent": ["id": "mem_4", "handle": "scene", "name": "Scene", "kind": "agent"]]]
        model.apply([try JSONDecoder().decode(BoardV1.Event.self, from: JSONSerialization.data(withJSONObject: json))])
        XCTAssertEqual(model.liveRuns[9]?.map(\.id), [5])
        XCTAssertNil(model.runRevs[9], "the thread doesn't ask for its runs")
        var bare = json
        bare["run"] = nil
        bare["cursor"] = "ev_8"
        model.apply([try JSONDecoder().decode(BoardV1.Event.self, from: JSONSerialization.data(withJSONObject: bare))])
        XCTAssertEqual(model.runRevs[9], "ev_8", "an older core's event without its run: the thread asks, as before")
        XCTAssertEqual(model.liveRunsAll.map(\.id), [5], "and the workspace's, for Today")
        var threadless = json
        threadless["thread"] = nil
        threadless["cursor"] = "ev_9"
        threadless["run"] = ["id": "run_6", "status": "running", "channel": "ch_3", "started_at": "2026-10-09T18:01:00Z",
                             "agent": ["id": "mem_5", "handle": "loupe", "name": "Loupe", "kind": "agent"]]
        model.apply([try JSONDecoder().decode(BoardV1.Event.self, from: JSONSerialization.data(withJSONObject: threadless))])
        XCTAssertEqual(model.liveRunsAll.map(\.id), [5, 6], "a run outside a thread counts for Today too")
    }
}

/// MB-334: a panel that holds a kept AppKit view (a page's web view, a terminal) shows it. SwiftUI made a
/// second host as the panel appeared and dropped it, and the view went with it: the panel was blank.
@MainActor
final class PanelPlacementTests: XCTestCase {
    // its panels are saved under the tests' key: the window tests after it expect one panel
    override func tearDown() { UserDefaults.standard.removeObject(forKey: Panels.key) }
}

extension PanelPlacementTests {
    /// James, 5827 [6700]: a setting changed (the terminal's opacity) and the terminal's panel went blank.
    /// Every host of the terminal was updated, a hidden one off screen last, and it took the terminal.
    func testAnUpdateOffScreenLeavesTheViewInThePanel() {
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 400, height: 300), styleMask: [.borderless], backing: .buffered, defer: true)
        defer { window.contentView = nil }
        let tv = NSView(), panel = KeptViewHost(), hidden = KeptViewHost()
        window.contentView!.addSubview(panel)
        hidden.keep(tv)                       // made first, while the panel's wasn't there
        panel.keep(tv)                        // the panel's, on screen
        panel.keep(tv, force: false)          // a setting changes: each is updated, the hidden one last
        hidden.keep(tv, force: false)
        XCTAssertTrue(tv.superview === panel, "the terminal stays in the panel on screen")

        let dropped = KeptViewHost()          // MB-334 still: a host SwiftUI made and dropped gives it back
        dropped.keep(tv)
        panel.layout()
        XCTAssertTrue(tv.superview === panel)
    }

    /// The real thing: a page panel beside a thread, and where its AppKit view ends up.
    func testAPagePanelsViewIsInItsPanel() throws {
        guard let a = FileManager.default.contents(atPath: "/tmp/loupe-649.json") else { throw XCTSkip("no thread cache") }
        let detail = try JSONDecoder().decode(ThreadDetail.self, from: a)
        UserDefaults.standard.removeObject(forKey: Panels.key)
        let model = AppModel(api: API(baseURL: URL(string: "https://place-\(UUID().uuidString).example")!, token: "mb_test"))
        model.threadCache[detail.thread.id] = detail
        let nav = Navigator()
        nav.sidebar = .channel(1)
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 1000, height: 700), styleMask: [.borderless], backing: .buffered, defer: false)
        window.orderFront(nil)
        defer { window.orderOut(nil); window.contentView = nil }
        let host = NSHostingView(rootView: NavigationStack { PanelsView() }.environment(model).environment(nav).frame(width: 1000, height: 700))
        window.contentView = host
        nav.show(thread: detail.thread.id)
        RunLoop.main.run(until: Date().addingTimeInterval(0.5))
        nav.panels.openPage(URL(string: "data:text/html,<body style='background:red'>page</body>")!, from: detail.thread.id)
        RunLoop.main.run(until: Date().addingTimeInterval(1.5))
        func find(_ v: NSView) -> [NSView] { (v is PageHost ? [v] : []) + v.subviews.flatMap(find) }
        let hosts = find(host)
        print("PAGE panels: \(nav.panels.count), hosts: \(hosts.count), frames: \(PanelKeys.frames.values.map { NSStringFromRect($0) })")
        for h in hosts {
            var r = h.convert(h.bounds, to: host)
            if !host.isFlipped { r.origin.y = host.bounds.height - r.maxY }
            var masked: [String] = []
            var v: NSView? = h
            while let x = v { if x.layer?.mask != nil { masked.append(String(describing: type(of: x))) }; v = x.superview }
            print("PAGE host at \(NSStringFromRect(r)), visible \(NSStringFromRect(h.visibleRect)), hidden \(h.isHiddenOrHasHiddenAncestor), subviews \(h.subviews.count), masks on \(masked)")
        }
        XCTAssertEqual(hosts.count, 1)
        XCTAssertEqual(hosts.first?.subviews.count, 1, "the page's web view is in the panel's host")
    }
}

/// MB-311: a post's event carries the badges, so the board isn't asked for them.
@MainActor
final class EventBadgeTests: XCTestCase {
    private func event(_ json: [String: Any]) throws -> BoardV1.Event {
        var all: [String: Any] = ["at": "2026-10-08T06:00:00Z", "cursor": "ev_1", "workspace": "ws_1"]
        all.merge(json) { _, new in new }
        return try JSONDecoder().decode(BoardV1.Event.self, from: JSONSerialization.data(withJSONObject: all))
    }

    func testAPostsEventSetsItsChannelsBadgesAndTheInbox() throws {
        let model = AppModel(api: API(baseURL: URL(string: "https://badges-\(UUID().uuidString).example")!, token: "mb_test"))
        model.channels = try [3, 4].map { id in
            try API.decoder.decode(Channel.self, from: JSONSerialization.data(withJSONObject: [
                "id": id, "name": "c\(id)", "kind": "channel", "created_at": 1, "unread": 0, "last_read": 0, "mentions": 0, "title": "c\(id)"]))
        }
        model.apply([try event(["type": "post.created", "channel": "ch_3", "thread": "thr_9",
                                "counts": ["unread": 2, "mentions": 1, "inbox": 5]])])
        XCTAssertEqual(model.channels.first { $0.id == 3 }?.unread, 2)
        XCTAssertEqual(model.channels.first { $0.id == 3 }?.mentions, 1)
        XCTAssertEqual(model.channels.first { $0.id == 4 }?.unread, 0)
        XCTAssertEqual(model.inboxUnread, 5)
        XCTAssertFalse(model.boardReloadWaiting, "the counts came with it: nothing to ask")
    }

    func testEventsNeverAskForTheBoard() throws {
        let model = AppModel(api: API(baseURL: URL(string: "https://badges-\(UUID().uuidString).example")!, token: "mb_test"))
        model.apply([try event(["type": "work.updated"]), try event(["type": "item.moved"]), try event(["type": "agent.updated"])])
        XCTAssertFalse(model.boardReloadWaiting, "at-work rows, items and agents don't move the badges")
        model.apply([try event(["type": "thread.read", "channel": "ch_3", "thread": "thr_9",
                                "counts": ["unread": 0, "mentions": 0, "inbox": 0]])])
        XCTAssertFalse(model.boardReloadWaiting, "a read carries its badges")
    }
}

/// The 8 Oct 14:35 freeze: James opened thread 607 ("Bug megathread", 5 images) and the main thread
/// looped in SwiftUI's layout (SelectionOverlay, LinkCursor) until he force-quit. This opens the same
/// thread from a copy of its cache as the app does, and checks the main thread goes quiet after.
@MainActor
final class FreezeTests: XCTestCase {
    func testThreadSixOhSevenSettles() throws {
        guard let data = FileManager.default.contents(atPath: "/tmp/loupe-607.json") else { throw XCTSkip("no /tmp/loupe-607.json") }
        let detail = try JSONDecoder().decode(ThreadDetail.self, from: data)
        UserDefaults.standard.removeObject(forKey: Panels.key)
        defer { UserDefaults.standard.removeObject(forKey: Panels.key) }
        let model = AppModel(api: API(baseURL: URL(string: "https://freeze-\(UUID().uuidString).example")!, token: "mb_test"))
        model.threadCache[detail.thread.id] = detail
        let nav = Navigator()
        nav.sidebar = .channel(1)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 900, height: 800), styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        window.orderFront(nil)
        defer { window.orderOut(nil); window.contentView = nil }
        window.contentView = NSHostingView(rootView: NavigationStack { PanelsView() }.environment(model).environment(nav).frame(width: 900, height: 800))
        nav.show(thread: detail.thread.id)
        // each 50 ms turn of the run loop should come back in about 50 ms; a layout loop keeps it busy
        var slowest = 0.0
        for _ in 0..<60 {
            let t = Date()
            RunLoop.main.run(until: Date().addingTimeInterval(0.05))
            slowest = max(slowest, Date().timeIntervalSince(t))
        }
        print(String(format: "FREEZE 607: slowest run-loop turn %.0f ms", slowest * 1000))
        XCTAssertLessThan(slowest, 1.0, "the main thread kept busy after the thread opened")
    }
}

/// A real web page loads in the app's own web view (opt-in, MB_PAGE_URL): to tell whether WebKit page
/// loads freeze this app on this Mac (9 Oct from 16:25 UTC, thread 6216).
@MainActor
final class PageLoadProbeTests: XCTestCase {
    func testAPageLoads() async throws {
        guard let url = ProcessInfo.processInfo.environment["MB_PAGE_URL"].flatMap(URL.init(string:)) else { throw XCTSkip("set MB_PAGE_URL") }
        PageLoads.clear()                               // a probe that froze before left its mark: this one loads
        let page = WebPageModel()
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 800, height: 600), styleMask: [.borderless], backing: .buffered, defer: false)
        window.contentView = NSHostingView(rootView: DocWebView(page: page, url: url).frame(width: 800, height: 600))
        window.orderFront(nil)
        let start = Date()
        while Date().timeIntervalSince(start) < 20 {
            try await Task.sleep(for: .milliseconds(100))
            if !page.loading, !page.title.isEmpty { break }
        }
        print(String(format: "PAGEPROBE %@ title %@ in %.1f s", url.absoluteString, page.title, Date().timeIntervalSince(start)))
        window.orderOut(nil)
    }
}
