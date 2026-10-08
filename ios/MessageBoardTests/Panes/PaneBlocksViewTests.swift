import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Panes (MB-342): a pane with every type of block draws, live and with its node away, and drawing
/// sends nothing but a `more` list's `scroll_end` (and that only while live).
@MainActor
final class PaneBlocksViewTests: XCTestCase {
    func content(selected: String) throws -> [PaneBlock] {
        let ops = PaneFixture.json("""
        [{"op": "replace", "path": "/b/shot/file", "value": "https://example.invalid/shot.png"},
         {"op": "replace", "path": "/b/tabs/selected", "value": "\(selected)"}]
        """)                                                        // a web image: drawing it asks no board
        let content = JSONValue.object(["blocks": try PaneFixture.everyType(Bundle(for: Self.self))])   // as core keeps it
        let (blocks, problems) = PaneBlocks.decode(try PanePatch.apply(ops, to: content))
        XCTAssertEqual(problems, [])
        XCTAssertEqual(blocks.count, 12)
        return blocks
    }

    func testEveryTypeDraws() throws {
        var sent: [PaneInput] = []
        for (tab, enabled) in [("files", true), ("talk", true), ("files", false)] {
            let before = sent.count
            let view = PaneBlocksView(blocks: try content(selected: tab), enabled: enabled, problems: ["x (stat): no value"]) {
                sent.append($0)
            }
            let png = try draw(view.environment(AppModel()), name: "pane-blocks-\(tab)-\(enabled ? "live" : "away")")
            XCTAssertGreaterThan(png.count, 10_000, "it drew something")
            if !enabled { XCTAssertEqual(sent.count, before, "nothing goes out while the node is away") }
        }
        XCTAssertTrue(sent.allSatisfy { $0 == .scrollEnd(block: "commits") }, "\(sent)")
    }

    /// The view drawn in a window off screen, as a PNG (also left in the temporary folder, to look at).
    private func draw(_ view: some View, name: String) throws -> Data {
        #if os(macOS)
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 760, height: 2600),
                              styleMask: [.borderless], backing: .buffered, defer: false)
        window.contentView = NSHostingView(rootView: view.background(Color(nsColor: .windowBackgroundColor)))
        window.setFrameOrigin(NSPoint(x: -6000, y: 0))
        window.orderFront(nil)
        RunLoop.main.run(until: Date().addingTimeInterval(1))
        window.displayIfNeeded()
        let host = try XCTUnwrap(window.contentView)
        let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: rep)
        let png = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
        window.orderOut(nil)
        window.contentView = nil
        #else
        let host = UIHostingController(rootView: view)
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 2600))
        window.rootViewController = host
        window.isHidden = false
        RunLoop.main.run(until: Date().addingTimeInterval(1))
        host.view.layoutIfNeeded()
        let png = UIGraphicsImageRenderer(bounds: host.view.bounds).pngData { _ in
            host.view.drawHierarchy(in: host.view.bounds, afterScreenUpdates: true)
        }
        window.isHidden = true
        #endif
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("\(name).png")
        try? png.write(to: url)
        print("drew \(url.path)")
        return png
    }
}
