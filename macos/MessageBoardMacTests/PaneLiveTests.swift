import XCTest
import SwiftUI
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
        let saved = try await api.savePaneLayout(mine)
        XCTAssertEqual(saved.version, mine.version + 1)
        let read = try await api.paneLayout()
        XCTAssertEqual(read.front.root, mine.front.root, "core keeps what the Mac saved")
        XCTAssertEqual(PanelLayoutBridge.tree(read.front.root, reusing: tiles), tiles, "and the same tiles come back")

        // a save on the version before is refused
        do {
            _ = try await api.savePaneLayout(mine)
            XCTFail("an old version should be a 409")
        } catch APIError.http(let code, _) {
            XCTAssertEqual(code, 409)
        }

        // LayoutSync on a Mac whose idea of core is behind: its save lands on top of the newer one
        let panels = Panels()
        panels.adopt(.leaf(Panel(content: .thread(1))))
        let model = AppModel(api: api)
        model.paneLayout = mine                                   // one version behind
        let sync = LayoutSync(panels: panels, model: model)
        await sync.save()
        let after = try await api.paneLayout()
        XCTAssertEqual(after.version, saved.version + 1)
        XCTAssertEqual(after.front.root, .pane(.thread("thr_1")))
        XCTAssertEqual(model.paneLayout?.version, after.version)
    }
}
