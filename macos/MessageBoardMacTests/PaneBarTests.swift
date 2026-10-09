import XCTest
import SwiftUI
import CryptoKit
@testable import Message_Board

/// James, 4841 [5719]: a terminal panel is the terminal, with no live box, and the panels' bar follows
/// `app.panes.bar`. Drawn off screen, an Inbox panel beside a terminal one, with the bar always there
/// and on hover (the pointer elsewhere); the renders go to the log (logPNG).
@MainActor
final class PaneBarTests: XCTestCase {
    override func setUp() { UserDefaults.standard.removeObject(forKey: Panels.key) }
    override func tearDown() { UserDefaults.standard.removeObject(forKey: Panels.key) }

    private func render(_ bar: AppConfig.Bar) async throws {
        let model = AppModel()
        model.config = AppConfig(version: 1, values: [AppConfig.barKey: .string(bar.rawValue)])
        let session = TerminalSession(.shell(on: "nixos", in: nil), cipher: TermCipher(key: SymmetricKey(data: Data(0..<32))))
        model.terminals = [session]
        let nav = Navigator()
        nav.panels.set(nav.panels.tree.leaves[0].id, content: PanelContent(kind: .inbox))
        nav.panels.split(.h, content: PanelContent(kind: .terminal, session: session.id.uuidString))
        XCTAssertEqual(nav.panels.count, 2)

        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 900, height: 480), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        let host = NSHostingView(rootView: PanelsView().environment(model).environment(nav)
            .background(Color(nsColor: .windowBackgroundColor)).frame(width: 900, height: 480))
        window.contentView = host
        window.orderFront(nil)
        defer { window.orderOut(nil) }
        for _ in 0..<20 {
            try await Task.sleep(for: .milliseconds(50))
            host.layoutSubtreeIfNeeded()
        }
        if let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds) {
            host.cacheDisplay(in: host.bounds, to: rep)
            if let jpg = rep.representation(using: .jpeg, properties: [.compressionFactor: 0.85]) { logPNG("panebar-\(bar.rawValue)", jpg) }
        }
    }

    func testTheBarAlwaysThere() async throws { try await render(.always) }

    func testTheBarOnHoverWithThePointerAway() async throws { try await render(.hover) }
}
