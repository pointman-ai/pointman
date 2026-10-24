import XCTest
import SwiftUI
@testable import Message_Board

/// A board pane's card in full, and the board with the tool's people on its cards, drawn off screen and
/// logged as PNGs (macos/Tools/render-from-log.py).
@MainActor
final class PaneCardRenderTests: XCTestCase {
    private func render<V: View>(_ name: String, _ view: V, model: AppModel, size: CGSize) async throws {
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: size.width, height: size.height), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        let host = NSHostingView(rootView: view.environment(model).frame(width: size.width, height: size.height)
            .background(Color(nsColor: .windowBackgroundColor)))
        window.contentView = host
        window.orderFront(nil)
        defer { window.orderOut(nil) }
        try await Task.sleep(for: .milliseconds(800))
        host.layoutSubtreeIfNeeded()
        let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: rep)
        logPNG(name, try XCTUnwrap(rep.representation(using: .png, properties: [:])))
    }

    func testTheCardAndTheBoard() async throws {
        let model = AppModel(api: API(baseURL: URL(string: "https://card-\(UUID().uuidString).example")!, token: "mb_test"))
        let link = PaneBoardTests.Sent()
        let (pane, source) = PaneBoardTests().live(link, board: PaneCardTests.board())
        // the node's answer to the card's open: lin_2 put again with its body and comments
        var item = try XCTUnwrap((PaneCardTests.board()["items"] as? [[String: Any]])?.first { $0["id"] as? String == "lin_2" })
        item["body"] = "Imports **every** issue from the old tracker, with its comments.\n\nThen retires the old one."
        item["comments"] = [["author": "ana", "body": "On it: the first half is in.", "at": "2026-10-09T10:00:00Z"]]
        pane.receive(PaneFrames.edit("pane_14", seq: 1, [["putItems": ["items": [["board": item]]]]]))
        XCTAssertFalse(pane.stale)
        source.comment("lin_2", "Great, ship it today")
        try await render("card-detail", PaneCardView(source: source, id: "lin_2") {}, model: model, size: CGSize(width: 440, height: 760))
        try await render("card-board", PaneBoardView(pane: pane), model: model, size: CGSize(width: 1100, height: 520))
    }
}
