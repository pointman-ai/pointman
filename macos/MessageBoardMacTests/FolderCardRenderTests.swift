import XCTest
import SwiftUI
@testable import Message_Board

/// The folder card in each state, drawn off screen and logged as PNGs (macos/Tools/render-from-log.py).
@MainActor
final class FolderCardRenderTests: XCTestCase {
    func testTheCardsStates() async throws {
        let model = AppModel(api: API(baseURL: URL(string: "https://fold-\(UUID().uuidString).example")!, token: "mb_test"))
        let message = Message(id: 9, channelId: 1, threadId: 1, author: nil, body: "", kind: "folder", meta: [:],
                              createdAt: 0, editedAt: nil, deleted: false, replyCount: 0, lastReplyAt: nil,
                              attachments: [], attachmentCount: 0, reactions: [], mentions: [])
        var open = FolderCardTests.card
        open.deadline = Date().timeIntervalSince1970 + 161
        var expired = FolderCardTests.card
        expired.state = "expired"
        expired.result = "No owner answered in 3 minutes."
        var added = FolderCardTests.card
        added.state = "added"
        added.decidedBy = "james"
        let view = VStack(alignment: .leading, spacing: 12) {
            FolderCard(message: message, folder: open)
            FolderCard(message: message, folder: added)
            FolderCard(message: message, folder: expired)
        }
        .padding(16)
        .frame(width: 560, height: 480, alignment: .topLeading)
        .environment(model)
        .background(Color(nsColor: .windowBackgroundColor))
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 560, height: 480), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        let host = NSHostingView(rootView: view)
        window.contentView = host
        window.orderFront(nil)
        defer { window.orderOut(nil) }
        try await Task.sleep(for: .milliseconds(800))
        host.layoutSubtreeIfNeeded()
        let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: rep)
        logPNG("folder-cards", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
    }
}
