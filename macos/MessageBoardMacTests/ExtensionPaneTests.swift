import XCTest
import SwiftUI
@testable import Message_Board

/// James, 5179 [5500]: the Claude accounts panel shows rota's pane (narrow horizontal meters), and
/// keeps it, greyed, while its node blips; [5635]: that pane only, no chart of the app's own, and where
/// no node runs rota, one line says so. Drawn off screen; the renders go to the log (logPNG).
@MainActor
final class ExtensionPaneTests: XCTestCase {
    final class Quiet: CoreSocket {
        func send(_ frame: Frame) {}
        func receive() async throws -> Frame { try await Task.sleep(for: .seconds(3600)); return Frame() }
        func close() {}
    }

    /// rota 0.10.0's accounts pane (pointman-rota src/view.rs `pane`), two accounts
    static let rota: JSONValue = PaneJSON.value([
        ["type": "heading", "id": "head", "level": 1, "text": "Claude accounts", "subtitle": "New runs start on work · it swaps at 90%"],
        ["type": "stack", "id": "account:work", "axis": "v", "gap": 4, "children": [
            ["type": "heading", "id": "name:work", "level": 3, "text": "work", "subtitle": "runs start here"],
            ["type": "meter", "id": "5h:work", "label": "5-hour", "value": 62.0, "max": 100, "tone": "good", "note": "resets 14:30"],
            ["type": "meter", "id": "week:work", "label": "Weekly", "value": 81.0, "max": 100, "tone": "warn", "note": "resets Fri 09:00"]]],
        ["type": "stack", "id": "account:home", "axis": "v", "gap": 4, "children": [
            ["type": "heading", "id": "name:home", "level": 3, "text": "home", "subtitle": ""],
            ["type": "meter", "id": "5h:home", "label": "5-hour", "value": 12.0, "max": 100, "tone": "good", "note": "resets 16:10"],
            ["type": "meter", "id": "week:home", "label": "Weekly", "value": 40.0, "max": 100, "tone": "good", "note": "resets Mon 09:00"]]],
        ["type": "actions", "id": "actions", "buttons": [["id": "swap", "title": "Swap now"], ["id": "use:home", "title": "Start runs on home"]]]] as [Any])!

    private func model(connect: @escaping () async throws -> CoreSocket = { Quiet() },
                       _ open: @escaping (PaneRequest) async throws -> PaneOpened) -> AppModel {
        let api = API(baseURL: URL(string: "https://accounts-\(UUID().uuidString).example")!, token: "mb_test")
        let model = AppModel(api: api)
        model.paneHubFor = (api.token, PaneHub(connect: connect, open: open))
        return model
    }

    /// What the panel shows: true for rota's pane (live, or as of when its node went), false for the
    /// line saying no node runs it.
    private func render(_ model: AppModel, _ name: String) async throws -> Bool {
        let slot = UUID()
        let view = ExtensionPane(slot: slot, request: .accounts(source: nil))
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 520, height: 520), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        let host = NSHostingView(rootView: view.environment(model).background(Color(nsColor: .windowBackgroundColor))
            .frame(width: 520, height: 520))
        window.contentView = host
        window.orderFront(nil)
        defer { window.orderOut(nil) }
        for _ in 0..<20 {
            try await Task.sleep(for: .milliseconds(50))
            host.layoutSubtreeIfNeeded()
        }
        if let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds) {
            host.cacheDisplay(in: host.bounds, to: rep)
            if let jpg = rep.representation(using: .jpeg, properties: [.compressionFactor: 0.85]) { logPNG("accounts-\(name)", jpg) }
        }
        let pane = try XCTUnwrap(model.paneHub).session(slot)
        return pane.map { !$0.unopened || $0.content != nil } ?? false
    }

    func testTheAccountsShowRotasPane() async throws {
        let live = model { r in
            PaneOpened(id: "pane_1", extension: r.ext, machine: "mac-m4", state: "open", format: .blocks,
                       snapshot: .init(format: .blocks, title: "Claude accounts", blocks: Self.rota))
        }
        let shown = try await render(live, "live")
        XCTAssertTrue(shown, "rota's pane, its meters")
    }

    func testItsNodeAwayShowsThePaneAsOfThen() async throws {
        let away = model { r in
            PaneOpened(extension: r.ext, machine: "mac-m4", state: "away",
                       snapshot: .init(format: .blocks, title: "Claude accounts", asOf: "2026-10-08T23:40:28Z", blocks: Self.rota))
        }
        let shown = try await render(away, "away")
        XCTAssertTrue(shown, "the pane's last content, greyed")
    }

    func testNoNodeRunningItSaysSo() async throws {
        let none = model { _ in throw APIError.http(409, "no node on the stream runs rota with panes now") }
        let shown = try await render(none, "none")
        XCTAssertFalse(shown, "no pane: the line saying no node runs rota")
        XCTAssertTrue(try XCTUnwrap(none.paneHub).isUnavailable("rota"), "asked again in a minute")
    }

    /// Core turned this app's stream down (TYPES-12: an app from before the switch, or one it can't talk to): the
    /// panel says core's words in place of the pane, and doesn't ask again.
    func testARefusedStreamSaysWhy() async throws {
        let words = "Pointman needs an update to talk to this server."
        var opens = 0
        let refused = model(connect: { throw StreamRefused(message: words) }) { r in
            opens += 1
            return PaneOpened(id: "pane_1", extension: r.ext, machine: "mac-m4", state: "open", format: .blocks,
                              snapshot: .init(format: .blocks, title: "Claude accounts", blocks: Self.rota))
        }
        let shown = try await render(refused, "refused")
        XCTAssertFalse(shown, "no pane: core's words")
        XCTAssertEqual(try XCTUnwrap(refused.paneHub).refused, words)
        XCTAssertFalse(try XCTUnwrap(refused.paneHub).isUnavailable("rota"), "not marked as no node running it")
        XCTAssertEqual(opens, 1, "asked once")
    }
}
