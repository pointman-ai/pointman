import AppKit
import SwiftUI

// MB-713: how long the Mac's main thread is held when a long thread opens, off screen (macrender).
//   macos/Tools/render-bench/run.sh [--build-only]
// RENDER_BENCH_POSTS: `pointman posts list --thread thr_1018 --order newest --limit 60 --json` saved to a file.
// Opens that thread, then a small one, alternately; for each open, the main thread's held time (a helper thread
// asks it for a moment every 5 ms) from the click to settled (no hold over 25 ms for 700 ms).
// Never `try!`, never a trap: a crash puts a dialog on the Mac's screen.

final class BenchWindow: NSWindow {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { true }
    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect { frameRect }
}

func stop(_ why: String) -> Never { print("FAIL \(why)"); exit(1) }

final class Meter: @unchecked Sendable {
    private let lock = NSLock()
    private var running = true
    private var held: [(at: Double, ms: Double)] = []
    func start() {
        let t = Thread { [self] in
            while true {
                lock.lock(); let go = running; lock.unlock()
                if !go { return }
                let sent = DispatchTime.now().uptimeNanoseconds
                let sem = DispatchSemaphore(value: 0)
                DispatchQueue.main.async { sem.signal() }
                sem.wait()
                let ms = Double(DispatchTime.now().uptimeNanoseconds - sent) / 1e6
                if ms > 25 { lock.lock(); held.append((Double(sent) / 1e9, ms)); lock.unlock() }
                Thread.sleep(forTimeInterval: 0.005)
            }
        }
        t.qualityOfService = .userInteractive
        t.start()
    }
    func since(_ t0: Double) -> [(at: Double, ms: Double)] { lock.lock(); defer { lock.unlock() }; return held.filter { $0.at >= t0 } }
}

func now() -> Double { Double(DispatchTime.now().uptimeNanoseconds) / 1e9 }

Task { @MainActor in
    guard let path = ProcessInfo.processInfo.environment["RENDER_BENCH_POSTS"],
          let data = FileManager.default.contents(atPath: path),
          var fixture = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
          let newest = fixture["posts"] as? [[String: Any]] else { stop("RENDER_BENCH_POSTS isn't a posts list") }
    let big = 1018
    let opens = Int(ProcessInfo.processInfo.environment["RENDER_BENCH_OPENS"] ?? "") ?? 5
    if let id = Bundle.main.bundleIdentifier { UserDefaults.standard.removePersistentDomain(forName: id) }
    UserDefaults.standard.set("pulse", forKey: Look.key)
    UserDefaults.standard.removeObject(forKey: Panels.key)
    ActiveLook.shared.reload()
    WrappingFields.install()
    PostTextMenus.install()

    let at = "2026-10-29T15:00:00Z"
    fixture["posts"] = nil
    var linked = (fixture["linked"] as? [String: Any]) ?? [:]
    linked["channels"] = [["id": "ch_3", "name": "c3", "kind": "KIND_CHANNEL"], ["id": "ch_4", "name": "c4", "kind": "KIND_CHANNEL"]]
    let headBig: [String: Any] = [
        "thread": ["id": "thr_\(big)", "channel": ["id": "ch_3"], "title": "Bug reports", "createdAt": at, "replies": newest.count],
        "posts": Array(newest.reversed()), "linked": linked]
    let small: [String: Any] = [
        "thread": ["id": "thr_100", "channel": ["id": "ch_3"], "title": "Small", "createdAt": at, "replies": 1],
        "posts": [["id": "post_1000", "thread": ["id": "thr_100"], "author": ["id": "mem_2"], "createdAt": at,
                   "blocks": [["text": ["markdown": "one post"]]]]], "linked": linked]
    // the list: 30 threads a channel (ch_3 has thread 1018 and the small one among them)
    func listData(_ ch: Int) -> Data {
        var items: [[String: Any]] = []
        for i in 0..<30 {
            let id = ch == 3 ? (i == 0 ? big : i == 1 ? 100 : 200 + i) : 400 + i
            items.append(["id": "thr_\(id)", "channel": ["id": "ch_\(ch)"], "title": i == 0 && ch == 3 ? "Bug reports" : "Thread \(id): something people said",
                          "createdAt": at, "lastPostAt": at, "replies": 3 + i, "preview": "the last thing said in thread \(id)"])
        }
        return (try? JSONSerialization.data(withJSONObject: ["threads": items, "page": [String: Any](), "linked": linked])) ?? Data()
    }
    let bigData = (try? JSONSerialization.data(withJSONObject: headBig)) ?? Data()
    let smallData = (try? JSONSerialization.data(withJSONObject: small)) ?? Data()

    let model = AppModel(api: API(baseURL: URL(string: "http://127.0.0.1:9")!, token: ""))
    guard let api = model.api else { stop("no API") }
    BoardV1.answer(api, with: StubTransport { method, p, _ in
        if p.hasSuffix("/me") {
            return (200, Data(#"{"me": {"id": "mem_2", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "example", "name": "Example", "role": "ROLE_OWNER"}]}}"#.utf8))
        }
        if method == "GET", p.contains("/threads/thr_\(big)"), !p.contains("/threads/thr_\(big)/") { return (200, bigData) }
        if method == "GET", p.contains("/threads/thr_100"), !p.contains("/threads/thr_100/") { return (200, smallData) }
        if method == "GET", p.contains("/threads"), !p.contains("/threads/"), let ch = p.range(of: "channel=ch_").map({ Int(p[$0.upperBound...].prefix { $0.isNumber }) ?? 3 }) {
            return (200, listData(ch))
        }
        if method == "GET", p.contains("/events") { try? await Task.sleep(for: .seconds(25)); return (200, Data("{}".utf8)) }   // a long poll
        if method == "GET" { return (200, Data("{}".utf8)) }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
    _ = try? await model.workspaceID(BoardV1(api))
    let james = ["id": 2, "handle": "james", "name": "James", "kind": "human"] as [String: Any]
    model.me = try? API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: james))
    model.members = (try? [API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: james))]) ?? []
    Directory.shared.learn(members: model.members)
    let nowSec = Date().timeIntervalSince1970
    model.channels = ((try? [3, 4].map { n in try API.decoder.decode(Channel.self, from: JSONSerialization.data(withJSONObject: [
        "id": n, "name": "c\(n)", "kind": "channel", "created_at": nowSec, "last_message_at": nowSec, "unread": 0, "last_read": 0,
        "mentions": 0, "title": "c\(n)"] as [String: Any])) }) ?? [])
    let nav = Navigator()
    nav.sidebar = .channel(3)
    nav.show(thread: 100)

    let size = CGSize(width: 1400, height: 860)
    let rect = NSRect(x: -9000, y: 200, width: size.width, height: size.height)
    let window = BenchWindow(contentRect: rect, styleMask: [.titled, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    let host = NSHostingView(rootView: Zoomed(minSize: CGSize(width: 900, height: 560)) {
        MainWindow().environment(model).environment(nav).lookScheme()
    }.frame(maxWidth: .infinity, maxHeight: .infinity))
    host.frame = NSRect(origin: .zero, size: size)
    window.contentView = host
    window.setFrame(rect, display: true)
    window.orderFrontRegardless()
    if ProcessInfo.processInfo.environment["RENDER_BENCH_KEY"] != nil { window.makeKey() }     // as the window you use: key, not just ordered in
    let meter = Meter()
    meter.start()
    func settle(_ s: Double) async { let end = Date().addingTimeInterval(s); while Date() < end { try? await Task.sleep(for: .milliseconds(10)) } }
    await settle(2.0)

    @MainActor func open(_ id: Int) async -> (total: Double, worst: Double, firstDrawn: Double?, settledAfter: Double) {
        var drawn: Double?
        let t0 = now()
        Perf.onEnd = { name, _, _ in if name == "thread" || name.hasPrefix("thread") { drawn = drawn ?? (now() - t0) } }
        nav.show(thread: id)
        var last = t0
        while now() - t0 < 12 {
            await settle(0.1)
            let h = meter.since(t0)
            if let l = h.last { last = max(last, l.at + l.ms / 1000) }
            if now() - last > 0.7 && now() - t0 > 1.0 { break }
        }
        let h = meter.since(t0)
        return (h.reduce(0) { $0 + $1.ms }, h.map(\.ms).max() ?? 0, drawn, last - t0)
    }
    mainPort = mach_thread_self()
    let only = ProcessInfo.processInfo.environment["RENDER_BENCH_ONLY"]
    // RENDER_BENCH_FLOOR=1 (MB-716): the thread's rows built up one piece at a time, 40 posts in a LazyVStack, the open's main-thread
    // CPU (layout + draw, timed directly), median of RENDER_BENCH_OPENS:
    //  0 bare: author line + plain Text   1 + MessageText, not selectable   2 + selectable   3 + the real header and Avatar
    //  4 the real MessageRow, as the thread builds it (its 40 newest posts from the cache after one open)
    if ProcessInfo.processInfo.environment["RENDER_BENCH_FLOOR"] != nil {
        struct Bare: View {
            let posts: [[String: Any]]
            let level: Int
            var msgs: [Message] = []
            @Environment(AppModel.self) private var model
            @Environment(Navigator.self) private var nav
            func words(_ i: Int) -> String {
                let blocks = posts[i]["blocks"] as? [[String: Any]] ?? []
                return blocks.compactMap { ($0["text"] as? [String: Any])?["markdown"] as? String }.joined(separator: "\n\n")
            }
            @ViewBuilder func text(_ i: Int) -> some View {
                switch level {
                case 0: Text(words(i)).font(.system(size: 15)).lineSpacing(5)
                case 1: MessageText(text: words(i), selectable: false).font(.system(size: 15)).lineSpacing(5)
                default: MessageText(text: words(i)).font(.system(size: 15)).lineSpacing(5)
                }
            }
            var body: some View {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(0..<(level == 4 ? msgs.count : posts.count), id: \.self) { i in
                            if level == 4 {
                                MessageRow(message: msgs[i], showHeader: true, onSide: {}, onReply: {}).environment(nav)
                            } else {
                            HStack(alignment: .top, spacing: 10) {
                                if level >= 3 { Avatar(member: model.me, size: 34) }
                                VStack(alignment: .leading, spacing: 5) {
                                    HStack(spacing: 6) { Text(level >= 3 ? "James" : "Author \(i)").fontWeight(.semibold); Text("10:0\(i % 10)").font(.caption).foregroundStyle(.secondary) }
                                    text(i)
                                }
                            }
                            .frame(maxWidth: 640, alignment: .leading).frame(maxWidth: .infinity)
                            .padding(.horizontal, 16).padding(.vertical, 10)
                            }
                        }
                    }
                }
            }
        }
        let realPosts: [Message] = Array(((try? await model.api?.threadScreen(big))?.0.posts ?? []).suffix(40))
        print("RESULT floor level 4 posts: \(realPosts.count)")
        let fh = NSHostingView(rootView: AnyView(Color.clear))
        fh.frame = NSRect(origin: .zero, size: size)
        window.contentView = fh
        for level in (Int(ProcessInfo.processInfo.environment["RENDER_BENCH_LEVEL"] ?? "").map { [$0] } ?? Array(0...4)) {
            var cpus: [Double] = [], walls: [Double] = []
            for _ in 0..<opens {
                fh.rootView = AnyView(Color.clear)
                await settle(0.5)
                let c0 = mainCPU(), t0 = now()
                fh.rootView = AnyView(Bare(posts: Array(newest.prefix(40)), level: level, msgs: realPosts).environment(model).environment(nav))
                fh.layoutSubtreeIfNeeded()
                fh.displayIfNeeded()
                cpus.append((mainCPU() - c0) * 1000); walls.append((now() - t0) * 1000)
                await settle(1.0)
            }
            print(String(format: "RESULT floor level %d: 40 posts, main-thread cpu median %.1f ms (runs %@); wall median %.1f", level, percentile(cpus, 0.5),
                         cpus.map { String(format: "%.1f", $0) }.joined(separator: " "), percentile(walls, 0.5)))
        }
        window.orderOut(nil); exit(0)
    }
    if only != "opens" {
        let turns = Turns()
        turns.start()
        let lat = await driveLatency(Rig(model: model, nav: nav, window: window, turns: turns, big: big, small: 100, otherChannel: 4, channel: 3,
                                         settle: { await settle($0) }),
                                     runs: Int(ProcessInfo.processInfo.environment["RENDER_BENCH_RUNS"] ?? "") ?? 20)
        let held = lat.report()
        print("RESULT latency budgets: \(held ? "all held" : "over budget")")
        if only == "latency" { window.orderOut(nil); exit(0) }
    }
    var rows: [String] = []
    var totals: [Double] = []
    var smalls: [Double] = []
    for i in 0..<opens {
        let a = await open(big)
        totals.append(a.total)
        rows.append(String(format: "open %d  held %.0f ms in total, worst %.0f ms, newest post drawn at %@, settled at %.2f s", i + 1, a.total, a.worst,
                           a.firstDrawn.map { String(format: "%.2f s", $0) } ?? "never", a.settledAfter))
        smalls.append(await open(100).total)
    }
    for r in rows { print(r) }
    print("RESULT window key: \(window.isKeyWindow), visible: \(window.isVisible)")
    totals.sort()
    print(String(format: "RESULT thread %d, %d posts: median held %.0f ms (min %.0f, max %.0f)", big, newest.count,
                 totals[totals.count / 2], totals.first ?? 0, totals.last ?? 0))
    smalls.sort()
    print(String(format: "RESULT small thread: median held %.0f ms", smalls[smalls.count / 2]))
    window.orderOut(nil)
    exit(0)
}

Keychain.inMemory()                        // never the login Keychain: each build is a new app to macOS, so a read prompted James (MB-740)
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
app.run()
