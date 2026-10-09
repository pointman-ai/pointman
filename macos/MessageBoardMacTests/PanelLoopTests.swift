import XCTest
import SwiftUI
@testable import Message_Board

/// James's layout at launch (5966/1018 [6007]: the corner fix froze the Mac and crashed it with "more Update
/// Constraints in Window passes than there are views"): a thread panel and two page panels, the strip hidden.
/// It must settle: no exception, and the main thread not stuck laying out. Local only, from a copy of a
/// thread's disk cache at /tmp/loupe-649.json.
@MainActor
final class PanelLoopTests: XCTestCase {
    override func tearDown() { UserDefaults.standard.removeObject(forKey: Panels.key) }

    func testAThreadBesidePagePanelsSettles() throws {
        guard let a = FileManager.default.contents(atPath: "/tmp/loupe-649.json") else { throw XCTSkip("no thread cache") }
        let detail = try JSONDecoder().decode(ThreadDetail.self, from: a)
        UserDefaults.standard.removeObject(forKey: Panels.key)
        let model = AppModel(api: API(baseURL: URL(string: "https://loop-\(UUID().uuidString).example")!, token: "mb_test"))
        model.threadCache[detail.thread.id] = detail
        model.config = AppConfig(values: [AppConfig.barKey: .string("hidden")])
        let nav = Navigator()
        nav.sidebar = .channel(1)
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 2678, height: 1050), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        window.orderFront(nil)
        defer { window.orderOut(nil); window.contentView = nil }
        let host = NSHostingView(rootView: NavigationStack { PanelsView() }.environment(model).environment(nav)
            .frame(width: 2678, height: 1050))
        window.contentView = host
        nav.show(thread: detail.thread.id)
        RunLoop.main.run(until: Date().addingTimeInterval(0.5))
        nav.panels.openPage(URL(string: "data:text/html,<body style='background:%23eee'>page one</body>")!, from: detail.thread.id)
        RunLoop.main.run(until: Date().addingTimeInterval(0.5))
        nav.panels.split(.h, content: PanelContent(kind: .page, thread: detail.thread.id, url: "data:text/html,<body>page two</body>"))
        // a few seconds of the app's life: scrolls, layout, the web views loading
        var spins = 0
        let end = Date().addingTimeInterval(4)
        while Date() < end {
            let t = Date()
            RunLoop.main.run(until: Date().addingTimeInterval(0.05))
            if Date().timeIntervalSince(t) > 1 { spins += 1 }       // the main thread held over a second: stuck
        }
        print("LOOP panels: \(nav.panels.count), stuck turns: \(spins)")
        XCTAssertEqual(spins, 0)
        XCTAssertGreaterThanOrEqual(nav.panels.count, 3)
    }

    /// Two thread panels on the column's sky, the strip hidden: outside each panel's rounded corners the
    /// sky shows, not the thread's square title bar or reply box (James, 5966 [5967], 6216 [6442]).
    func testThreadPanelsHaveRoundCorners() throws {
        guard let a = FileManager.default.contents(atPath: "/tmp/loupe-649.json") else { throw XCTSkip("no thread cache") }
        let detail = try JSONDecoder().decode(ThreadDetail.self, from: a)
        UserDefaults.standard.removeObject(forKey: Panels.key)
        let model = AppModel(api: API(baseURL: URL(string: "https://corners-\(UUID().uuidString).example")!, token: "mb_test"))
        model.threadCache[detail.thread.id] = detail
        model.config = AppConfig(values: [AppConfig.barKey: .string("hidden")])
        let nav = Navigator()
        nav.sidebar = .channel(1)
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 900, height: 600), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        window.orderFront(nil)
        defer { window.orderOut(nil); window.contentView = nil }
        let host = NSHostingView(rootView: NavigationStack { PanelsView() }.paneBackdrop(.sky).environment(model).environment(nav)
            .frame(width: 900, height: 600))
        window.contentView = host
        nav.show(thread: detail.thread.id)
        RunLoop.main.run(until: Date().addingTimeInterval(0.5))
        nav.panels.split(.v, content: PanelContent(kind: .thread, thread: detail.thread.id))
        var spins = 0
        let end = Date().addingTimeInterval(3)
        while Date() < end {
            let t = Date()
            RunLoop.main.run(until: Date().addingTimeInterval(0.05))
            if Date().timeIntervalSince(t) > 1 { spins += 1 }
        }
        XCTAssertEqual(spins, 0, "the corners don't loop the layout")
        XCTAssertEqual(nav.panels.count, 2)
        host.layoutSubtreeIfNeeded()
        let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: rep)
        logPNG("thread-panel-corners", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
    }
}
