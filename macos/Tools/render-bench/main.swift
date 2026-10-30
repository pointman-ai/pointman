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
    linked["channels"] = [["id": "ch_3", "name": "c3", "kind": "KIND_CHANNEL"]]
    let headBig: [String: Any] = [
        "thread": ["id": "thr_\(big)", "channel": ["id": "ch_3"], "title": "Bug reports", "createdAt": at, "replies": newest.count],
        "posts": Array(newest.reversed()), "linked": linked]
    let small: [String: Any] = [
        "thread": ["id": "thr_100", "channel": ["id": "ch_3"], "title": "Small", "createdAt": at, "replies": 1],
        "posts": [["id": "post_1000", "thread": ["id": "thr_100"], "author": ["id": "mem_2"], "createdAt": at,
                   "blocks": [["text": ["markdown": "one post"]]]]], "linked": linked]
    let bigData = (try? JSONSerialization.data(withJSONObject: headBig)) ?? Data()
    let smallData = (try? JSONSerialization.data(withJSONObject: small)) ?? Data()

    let model = AppModel(api: API(baseURL: URL(string: "http://127.0.0.1:9")!, token: ""))
    guard let api = model.api else { stop("no API") }
    BoardV1.answer(api, with: StubTransport { method, p, _ in
        if p.hasSuffix("/me") {
            return (200, Data(#"{"me": {"id": "mem_2", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
        }
        if method == "GET", p.contains("/threads/thr_\(big)"), !p.contains("/threads/thr_\(big)/") { return (200, bigData) }
        if method == "GET", p.contains("/threads/thr_100"), !p.contains("/threads/thr_100/") { return (200, smallData) }
        if method == "GET", p.contains("/events") { try? await Task.sleep(for: .seconds(25)); return (200, Data("{}".utf8)) }   // a long poll
        if method == "GET" { return (200, Data("{}".utf8)) }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
    _ = try? await model.workspaceID(BoardV1(api))
    let james = ["id": 2, "handle": "james", "name": "James", "kind": "human"] as [String: Any]
    model.me = try? API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: james))
    model.members = (try? [API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: james))]) ?? []
    Directory.shared.learn(members: model.members)
    let nav = Navigator()
    nav.sidebar = .channel(3)
    nav.show(thread: 100)

    let size = CGSize(width: 1400, height: 860)
    let rect = NSRect(x: -9000, y: 200, width: size.width, height: size.height)
    let window = BenchWindow(contentRect: rect, styleMask: [.titled, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    let host = NSHostingView<AnyView>(rootView: AnyView(Zoomed(minSize: CGSize(width: 900, height: 560)) {
        MainWindow().environment(model).environment(nav).lookScheme()
    }.frame(maxWidth: .infinity, maxHeight: .infinity)))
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
    // RENDER_BENCH_FLOOR=1: SwiftUI's own floor (MB-716): 40 bare rows, an author line and its words, drawn the way the
    // thread draws them (a LazyVStack in a ScrollView), the main thread's held time to settled, no app views at all.
    if ProcessInfo.processInfo.environment["RENDER_BENCH_FLOOR"] != nil {
        struct Bare: View {
            let posts: [[String: Any]]
            var body: some View {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(0..<posts.count, id: \.self) { i in
                            VStack(alignment: .leading, spacing: 5) {
                                HStack(spacing: 6) { Text("Author \(i)").fontWeight(.semibold); Text("10:0\(i % 10)").font(.caption).foregroundStyle(.secondary) }
                                Text((posts[i]["id"] as? String) ?? "a post that says something in a line or two of words")
                                    .font(.system(size: 15)).lineSpacing(5)
                            }
                            .frame(maxWidth: 700, alignment: .leading).frame(maxWidth: .infinity)
                            .padding(.horizontal, 16).padding(.vertical, 10)
                        }
                    }
                }
            }
        }
        var floors: [Double] = []
        for _ in 0..<opens {
            host.rootView = AnyView(Color.clear)
            await settle(0.5)
            let t0 = now()
            host.rootView = AnyView(Bare(posts: Array(newest.prefix(40))))
            host.layoutSubtreeIfNeeded()          // the layout and draw itself, on this thread, timed directly (the meter sees holds over 25 ms)
            host.displayIfNeeded()
            let direct = (now() - t0) * 1000
            await settle(1.0)
            floors.append(max(direct, meter.since(t0).reduce(0) { $0 + $1.ms }))
        }
        floors.sort()
        print(String(format: "RESULT floor: 40 bare rows, median held %.0f ms (min %.0f, max %.0f)", floors[floors.count / 2], floors.first ?? 0, floors.last ?? 0))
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

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
app.run()
