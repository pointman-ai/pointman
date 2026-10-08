import XCTest
import SwiftUI
import WebKit
@testable import Message_Board

/// Panes end to end (MB-342): this app's hub and session against a real core and a real node running an
/// extension's panes (pointman-extension's examples/panes), as a person. Never production: run it with
/// MB_PANES_SERVER and MB_PANES_TOKEN set to a throwaway local core (node/scripts/local_core.py) whose
/// node runs the example. It opens the counter, taps it, has a tap refused, moves the board's cards
/// (one settles, one is refused), times each round trip, and with MB_PANE_DEMO set logs frames for a video.
@MainActor
final class PaneLiveTests: XCTestCase {
    private let env = ProcessInfo.processInfo.environment

    private func until(_ seconds: Double, _ what: String, _ ok: () -> Bool) async throws {
        let end = Date().addingTimeInterval(seconds)
        while !ok() {
            guard Date() < end else { throw NSError(domain: "PaneLive", code: 1, userInfo: [NSLocalizedDescriptionKey: "timed out waiting for \(what)"]) }
            try await Task.sleep(for: .milliseconds(5))
        }
    }

    func testRealPanes() async throws {
        guard let server = env["MB_PANES_SERVER"].flatMap(URL.init(string:)), let token = env["MB_PANES_TOKEN"] else {
            throw XCTSkip("MB_PANES_SERVER and MB_PANES_TOKEN not set")
        }
        let model = AppModel(api: API(baseURL: server, token: token))
        let hub = try XCTUnwrap(model.paneHub)
        let machine = env["MB_PANES_MACHINE"]
        func ms(_ t: CFTimeInterval) -> String { String(format: "%.0f", (CACurrentMediaTime() - t) * 1000) }

        // the counter: open, its content, taps that come back as patches
        var t = CACurrentMediaTime()
        let slot = try await hub.open(PaneRequest(ext: "panes", open: "counter", target: .object(["start": .number(2)]), machine: machine))
        let counter = try XCTUnwrap(hub.session(slot))
        try await until(10, "the counter's content") { counter.phase == .live && counter.content != nil }
        let opened = ms(t)
        try await until(3, "its title") { counter.title == "Counter from 2" }

        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 520, height: 420), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        let view = NSHostingView(rootView: PaneView(pane: counter, connected: true).environment(model)
            .background(Color(nsColor: .windowBackgroundColor)).frame(width: 520, height: 420))
        window.contentView = view
        window.orderFront(nil)
        defer { window.orderOut(nil) }
        var frame = 0
        func shoot(_ seconds: Double) async {
            guard env["MB_PANE_DEMO"] != nil else { return }
            let end = Date().addingTimeInterval(seconds)
            repeat {
                try? await Task.sleep(for: .milliseconds(40))
                view.layoutSubtreeIfNeeded()
                guard let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return }
                view.cacheDisplay(in: view.bounds, to: rep)
                if let jpg = rep.representation(using: .jpeg, properties: [.compressionFactor: 0.85]) {
                    logPNG("live-\(String(format: "%05d", frame))", jpg)
                }
                frame += 1
            } while Date() < end
        }
        await shoot(0.6)

        var taps: [String] = []
        for _ in 0..<3 {
            let before = counter.revision
            t = CACurrentMediaTime()
            counter.send(.tap(block: "plus", value: .string("plus")))
            try await until(3, "a tap's patch") { counter.revision > before }
            taps.append(ms(t))
            await shoot(0.4)
        }
        guard case .array(let blocks)? = counter.content else { return XCTFail("blocks") }
        XCTAssertTrue("\(blocks)".contains("number(5.0)"), "2 and three taps: \(blocks)")

        t = CACurrentMediaTime()
        counter.send(.tap(block: "seen"))
        try await until(3, "the refusal") { counter.refusal != nil }
        let refused = ms(t)
        XCTAssertEqual(counter.refusal, "only + works here")
        await shoot(0.8)

        t = CACurrentMediaTime()
        hub.context(PaneContext(thread: "thr_4159"))
        try await until(3, "the context's patch") { "\(counter.content ?? .null)".contains("Looking at thr_4159") }
        let context = ms(t)
        await shoot(0.6)

        // the board: a move that settles where the tool put it, one the tool refuses
        let b = try await hub.open(PaneRequest(ext: "panes", open: "board", target: .object([:]), machine: machine))
        let board = try XCTUnwrap(hub.session(b))
        try await until(10, "the board's content") { board.phase == .live && board.content != nil }
        var before = board.revision
        t = CACurrentMediaTime()
        board.send(.move(item: "lin_1", to: "Done"))
        try await until(3, "the move's patch") { board.revision > before }
        let moved = ms(t)
        XCTAssertTrue("\(board.content ?? .null)".contains("Done"))
        before = board.revision
        board.send(.move(item: "lin_parent", to: "Done"))
        try await until(3, "the board's refusal") { board.refusal != nil }
        XCTAssertEqual(board.refusal, "Linear decides when parents close")

        hub.close(b)
        hub.close(slot)
        print("PANE LIVE open \(opened) ms · taps \(taps.joined(separator: ", ")) ms · refused \(refused) ms · context \(context) ms · board move \(moved) ms · \(frame) frames")
    }

    /// The Mac's tiles saved as a layout in a real core and read back the same; a save made on an old
    /// version is a 409, and LayoutSync puts this Mac's on top of the newer one.
    func testLayoutsInARealCore() async throws {
        guard let server = env["MB_PANES_SERVER"].flatMap(URL.init(string:)), let token = env["MB_PANES_TOKEN"] else {
            throw XCTSkip("MB_PANES_SERVER and MB_PANES_TOKEN not set")
        }
        let api = API(baseURL: server, token: token)
        let tiles: PanelNode = .split(axis: .h, ratio: 0.6,
            first: .leaf(Panel(content: .thread(4159))),
            second: .split(axis: .v, ratio: 0.5,
                           first: .leaf(Panel(content: PanelContent(kind: .inbox))),
                           second: .split(axis: .h, ratio: 0.5,
                                          first: .leaf(Panel(content: PanelContent(kind: .file, asset: 1392, version: 2, title: "a.png"))),
                                          second: .leaf(Panel(content: PanelContent(kind: .pane, pane: .ext("panes", open: "counter",
                                                                                                             target: .object(["start": .number(2)]))))))))
        var mine = try await api.paneLayout()
        mine.front.root = PanelLayoutBridge.node(tiles)
        guard case .saved(let saved) = try await api.savePaneLayout(mine) else { return XCTFail("saved") }
        XCTAssertEqual(saved.version, mine.version + 1)
        let read = try await api.paneLayout()
        XCTAssertEqual(read.front.root, mine.front.root, "core keeps what the Mac saved")
        XCTAssertEqual(PanelLayoutBridge.tree(read.front.root, reusing: tiles), tiles, "and the same tiles come back")

        // a save on the version before is refused, with the newer one
        guard case .newer(let current) = try await api.savePaneLayout(mine) else { return XCTFail("an old version is a 409") }
        XCTAssertEqual(current.version, saved.version)

        // LayoutSync on a Mac whose idea of core is behind: its save lands on top of the newer one
        let panels = Panels()
        panels.adopt(.leaf(Panel(content: .thread(1))))
        let model = AppModel(api: api)
        model.me = Member(id: 1, handle: "james", name: "James", kind: "human", description: nil, lastSeen: nil, wake: nil)
        model.paneLayout = mine                                   // one version behind: your other device saved since
        let sync = LayoutSync(panels: panels, model: model)
        await sync.save()
        let after = try await api.paneLayout()
        XCTAssertEqual(after.version, saved.version + 1)
        XCTAssertEqual(after.front.root, .pane(.thread("thr_1")))
        XCTAssertEqual(model.paneLayout?.version, after.version)
    }

    /// A page pane's files over the pane's own frames: the first file, and a 4 MB one in parts.
    func testAPagesFiles() async throws {
        guard let server = env["MB_PANES_SERVER"].flatMap(URL.init(string:)), let token = env["MB_PANES_TOKEN"] else {
            throw XCTSkip("MB_PANES_SERVER and MB_PANES_TOKEN not set")
        }
        let model = AppModel(api: API(baseURL: server, token: token))
        let hub = try XCTUnwrap(model.paneHub)
        let slot = try await hub.open(PaneRequest(ext: "panes", open: "page", target: .object([:]), machine: env["MB_PANES_MACHINE"]))
        let page = try XCTUnwrap(hub.session(slot))
        try await until(10, "the page's path") { page.pagePath != nil }
        XCTAssertEqual(page.format, .page)
        var t = CACurrentMediaTime()
        let first = try await page.get(try XCTUnwrap(page.pagePath))
        let firstMs = (CACurrentMediaTime() - t) * 1000
        XCTAssertEqual(first.status, 200)
        XCTAssertTrue(first.type.hasPrefix("text/html"), first.type)
        XCTAssertTrue(String(decoding: first.data, as: UTF8.self).contains("Hi from the node"))
        if let size = env["MB_PANES_BIG"].flatMap(Int.init) {                  // a file over 1 MiB comes in parts
            t = CACurrentMediaTime()
            let big = try await page.get("pages/big.bin")
            XCTAssertEqual(big.status, 200)
            XCTAssertEqual(big.data.count, size)
            print("PANE PAGE big \(size) bytes in \(String(format: "%.0f", (CACurrentMediaTime() - t) * 1000)) ms")
        }
        // the page itself in a web view: loaded through the pane, with no way out to the network
        let web = PaneWebView(pane: page, start: try XCTUnwrap(PanePageSandbox.url(pane: page.id, path: page.pagePath!))) { _ in }
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 400, height: 300), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        window.contentView = NSHostingView(rootView: web.frame(width: 400, height: 300))
        window.orderFront(nil)
        defer { window.orderOut(nil) }
        try await until(5, "the web view") {
            window.contentView?.layoutSubtreeIfNeeded()
            return window.contentView?.firstDescendant(of: WKWebView.self) != nil
        }
        let view = try XCTUnwrap(window.contentView?.firstDescendant(of: WKWebView.self))
        try await until(10, "the page to load") { !view.isLoading && view.url != nil }
        try await Task.sleep(for: .milliseconds(300))
        let text = try await view.evaluateJavaScript("document.getElementById('hi') && document.getElementById('hi').textContent") as? String
        XCTAssertEqual(text, "Hi from the node")
        let out = try await view.callAsyncJavaScript("try { await fetch('https://example.com/'); return 'reached' } catch (e) { return 'blocked' }",
                                                     contentWorld: .page) as? String
        XCTAssertEqual(out, "blocked", "the page has no network beyond its pane")
        let missing = try await page.get("pages/none.html")
        XCTAssertEqual(missing.status, 404)
        print("PANE PAGE first file \(String(format: "%.0f", firstMs)) ms")
        hub.close(slot)
    }
}

private extension NSView {
    func firstDescendant<T: NSView>(of type: T.Type) -> T? {
        for sub in subviews {
            if let hit = sub as? T { return hit }
            if let hit = sub.firstDescendant(of: type) { return hit }
        }
        return nil
    }
}
