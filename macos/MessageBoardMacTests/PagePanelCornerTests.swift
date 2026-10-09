import XCTest
import SwiftUI
import WebKit
@testable import Message_Board

/// A page in a panel has the panel's corners (James, 5966 [5967]): its bar's top two (unless the panel's
/// strip is above it) and the web view's bottom two, which its host's layer clips, since the web view draws
/// in its own process. Drawn off screen beside the panel's rounded border, logged as PNGs.
@MainActor
final class PagePanelCornerTests: XCTestCase {
    private func hosts(in view: NSView) -> [PageHost] {
        ((view as? PageHost).map { [$0] } ?? []) + view.subviews.flatMap(hosts)
    }

    private func render(bar: AppConfig.Bar, inPanel: Bool, name: String) async throws -> PageHost {
        let shape = RoundedRectangle(cornerRadius: Radius.card, style: .continuous)
        let url = URL(string: "data:text/html,%3Cbody%20style%3D%22margin%3A0%3Bbackground%3A%23f2f2f2%22%3E%3Ch1%3EA%20page%3C%2Fh1%3E")!
        let page = PagePane(thread: 1, open: OpenPage(url: url), inPanel: inPanel)
            .environment(\.panelBar, bar)
            .background { PaneBackdrop(style: .sky).clipShape(shape) }
            .overlay { shape.strokeBorder(LookEdge(), lineWidth: 1).allowsHitTesting(false) }
            .padding(24)
            .background(Color(nsColor: .windowBackgroundColor))
            .environment(Navigator())
            .frame(width: 520, height: 360)
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 520, height: 360), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        let host = NSHostingView(rootView: page)
        window.contentView = host
        window.orderFront(nil)
        defer { window.orderOut(nil) }
        try await Task.sleep(for: .seconds(2))
        host.layoutSubtreeIfNeeded()
        let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: rep)
        logPNG(name, try XCTUnwrap(rep.representation(using: .png, properties: [:])))
        return try XCTUnwrap(hosts(in: host).first)
    }

    func testAPagePanelHasThePanelsCorners() async throws {
        let inPanel = try await render(bar: .hidden, inPanel: true, name: "page-panel-corners")
        XCTAssertEqual(inPanel.layer?.cornerRadius, Radius.card)
        XCTAssertEqual(inPanel.layer?.masksToBounds, true)
        XCTAssertEqual(inPanel.layer?.maskedCorners, [.layerMinXMinYCorner, .layerMaxXMinYCorner])
        _ = try await render(bar: .always, inPanel: true, name: "page-panel-corners-strip")
        // above the thread, not in a panel: square, as before
        let above = try await render(bar: .hidden, inPanel: false, name: "page-above-thread")
        XCTAssertEqual(above.layer?.masksToBounds ?? false, false)
    }
}
