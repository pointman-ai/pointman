import AppKit
import SwiftUI
import XCTest
@testable import Message_Board

/// MB-307/MB-310: requests tallied by route, and a sent post shown once.
@MainActor
final class SpeedTests: XCTestCase {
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

/// MB-334: a panel that holds a kept AppKit view (a page's web view, a terminal) shows it. SwiftUI made a
/// second host as the panel appeared and dropped it, and the view went with it: the panel was blank.
@MainActor
final class PanelPlacementTests: XCTestCase {
    // its panels are saved under the tests' key: the window tests after it expect one panel
    override func tearDown() { UserDefaults.standard.removeObject(forKey: Panels.key) }
}

extension PanelPlacementTests {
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
