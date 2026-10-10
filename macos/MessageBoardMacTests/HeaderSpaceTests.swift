import XCTest
import SwiftUI
@testable import Message_Board

/// The window's header over several panels (James, 5827 [6509]): it was 52 pt of sky above them. The panels
/// go up into it, the window's title (which spanned the header and took its clicks) gives way, and a click
/// there is the panel's. The real split view in an off-screen window; the render goes to the log. (Clicks sent
/// to a test window don't reach SwiftUI's gestures while the test host is in the background, so a drag in the
/// header is left to the app.)
@MainActor
final class HeaderSpaceTests: XCTestCase {
    override func tearDown() { UserDefaults.standard.removeObject(forKey: Panels.key) }

    func testPanelsUseTheHeader() throws {
        guard let a = FileManager.default.contents(atPath: "/tmp/loupe-649.json") else { throw XCTSkip("no thread cache") }
        let detail = try JSONDecoder().decode(ThreadDetail.self, from: a)
        UserDefaults.standard.removeObject(forKey: Panels.key)
        let model = AppModel(api: API(baseURL: URL(string: "https://header-\(UUID().uuidString).example")!, token: "mb_test"))
        model.threadCache[detail.thread.id] = detail
        model.config = AppConfig(values: [AppConfig.barKey: .string("hidden")])
        let nav = Navigator()
        nav.sidebar = .channel(1)
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 1400, height: 800),
                              styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
                              backing: .buffered, defer: false)
        let host = NSHostingController(rootView: BoardSplitView().environment(model).environment(nav))
        host.sceneBridgingOptions = [.toolbars, .title]
        window.contentViewController = host
        window.setContentSize(NSSize(width: 1400, height: 800))
        window.setFrameOrigin(NSPoint(x: -6000, y: 0))
        window.orderFront(nil)
        defer { window.orderOut(nil); window.contentViewController = nil }
        func settle(_ turns: Int = 20) { for _ in 0..<turns { RunLoop.main.run(until: Date().addingTimeInterval(0.05)); window.layoutIfNeeded() } }
        let frame = try XCTUnwrap(window.contentView?.superview)
        let header = window.frame.height - window.contentLayoutRect.height
        XCTAssertGreaterThan(header, 30, "the window has its toolbar")

        nav.show(thread: detail.thread.id)
        settle()
        let alone = try XCTUnwrap(PanelKeys.frames.values.first)
        XCTAssertGreaterThanOrEqual(alone.minY, header, "one panel is the thread as it was, under the header")

        nav.panels.split(.h, content: PanelContent(kind: .thread, thread: detail.thread.id))
        settle(30)
        XCTAssertEqual(nav.panels.count, 2)
        let panels = Array(PanelKeys.frames.values)
        print("HEADER band \(header), panels:", panels.map(\.integral))
        for f in panels { XCTAssertEqual(f.minY, PanelsView.gap, accuracy: 1, "the panel goes up into the header") }

        // the window's buttons (the sidebar's, the list's) stay over the sidebar and the list, clear of the panels
        for item in window.toolbar?.items ?? [] {
            guard let view = item.view, view.window != nil, !item.isHidden else { continue }
            let r = view.convert(view.bounds, to: nil)
            let top = CGRect(x: r.minX, y: window.frame.height - r.maxY, width: r.width, height: r.height)
            for f in panels { XCTAssertFalse(top.intersects(f), "\(item.itemIdentifier.rawValue) at \(top) is over a panel") }
        }
        // a point in the header over each panel's title is the panel's, not the title bar's
        func inTitleBar(_ v: NSView?) -> Bool {
            var at = v
            while let view = at {
                if String(describing: type(of: view)).hasPrefix("NSTitlebar") { return true }
                at = view.superview
            }
            return false
        }
        for f in panels {
            for dy in [8.0, 24, 44] {
                let p = frame.convert(NSPoint(x: f.minX + 60, y: window.frame.height - f.minY - dy), from: nil)
                XCTAssertFalse(inTitleBar(frame.hitTest(p)), "\(Int(dy)) pt into the panel at \(f.integral) is the title bar's")
            }
        }

        let rep = try XCTUnwrap(frame.bitmapImageRepForCachingDisplay(in: frame.bounds))
        frame.cacheDisplay(in: frame.bounds, to: rep)
        logPNG("header-space", try XCTUnwrap(rep.representation(using: .png, properties: [:])))

        // back to one panel: the thread under the header again, with its title in it
        nav.panels.close()
        settle()
        XCTAssertEqual(nav.panels.count, 1)
        XCTAssertGreaterThanOrEqual(PanelKeys.frames.values.first?.minY ?? 0, header)
    }

    /// Up in the header a thread's scroll view reaches the window's top, over the gap above its panel: the sky
    /// covers the strip above each panel in the top row, and nothing between panels.
    func testTheSkyCoversTheStripAboveTopPanels() {
        let top = CGRect(x: 6, y: 6, width: 400, height: 300), below = CGRect(x: 6, y: 312, width: 400, height: 300)
        let room = CGRect(x: 0, y: 0, width: 412, height: 618)
        let up = PanelCorners(frames: [top, below], radius: 12, above: 6).path(in: room)
        XCTAssertTrue(up.contains(CGPoint(x: 200, y: 3)), "the strip over the top panel")
        XCTAssertFalse(up.contains(CGPoint(x: 200, y: 309)), "not the gap between the two")
        XCTAssertFalse(up.contains(CGPoint(x: 200, y: 100)), "not inside a panel")
        XCTAssertTrue(up.contains(CGPoint(x: 7, y: 7)), "the corners as before")
        let down = PanelCorners(frames: [top, below], radius: 12).path(in: room)
        XCTAssertFalse(down.contains(CGPoint(x: 200, y: 3)), "under the header, no strip")
    }
}
