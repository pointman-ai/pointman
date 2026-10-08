import XCTest
import SwiftUI
@testable import Message_Board

/// James, 5179 [5500]: the Claude accounts panel shows rota's pane (narrow horizontal meters), not the
/// app's old chart (vertical bars), and comes back to the pane after its node blips. Drawn off screen;
/// the renders go to the log (logPNG).
@MainActor
final class PaneOrNativeTests: XCTestCase {
    final class Quiet: TermSocket {
        func send(_ frame: [String: Any]) {}
        func receive() async throws -> [String: Any] { try await Task.sleep(for: .seconds(3600)); return [:] }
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

    private func model(_ open: @escaping (PaneRequest) async throws -> PaneOpened) -> AppModel {
        let api = API(baseURL: URL(string: "https://accounts-\(UUID().uuidString).example")!, token: "mb_test")
        let model = AppModel(api: api)
        model.paneHubFor = (api.token, PaneHub(connect: { Quiet() }, open: open))
        return model
    }

    /// what the panel shows: the pane, or the app's own view (`native`)
    private func render(_ model: AppModel, _ name: String) async throws -> Bool {
        var native = false
        let slot = UUID()
        let view = PaneOrNative(slot: slot, request: .accounts(source: nil)) {
            Text("the app's own chart").onAppear { native = true }
        }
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
        return native
    }

    func testTheAccountsShowRotasPane() async throws {
        let live = model { r in
            PaneOpened(id: "pane_1", extension: r.ext, machine: "mac-m4", state: "open", format: .blocks,
                       snapshot: .init(format: .blocks, title: "Claude accounts", blocks: Self.rota))
        }
        let shown = try await render(live, "live")
        XCTAssertFalse(shown, "rota's pane, its meters, not the app's chart")
    }

    func testItsNodeAwayShowsThePaneAsOfThen() async throws {
        let away = model { r in
            PaneOpened(extension: r.ext, machine: "mac-m4", state: "away",
                       snapshot: .init(format: .blocks, title: "Claude accounts", asOf: "2026-10-08T23:40:28Z", blocks: Self.rota))
        }
        let shown = try await render(away, "away")
        XCTAssertFalse(shown, "the pane's last content, greyed, rather than switching to the chart")
    }

    func testNoNodeRunningItShowsTheAppsOwn() async throws {
        let none = model { _ in throw APIError.http(409, "no node on the stream runs rota with panes now") }
        let shown = try await render(none, "none")
        XCTAssertTrue(shown, "nothing to show yet: the app's own view")
    }
}
