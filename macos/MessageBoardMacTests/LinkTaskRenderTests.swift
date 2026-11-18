import XCTest
import SwiftUI
@testable import Message_Board

/// Link to Task… (MB-536) as the Mac draws it, light and dark: core's suggestions, then "relay" typed, the search under
/// the suggestions that match. Drawn off screen and logged as PNGs (macos/Tools/render-from-log.py).
@MainActor
final class LinkTaskRenderTests: XCTestCase {
    private let suggestions = [
        TaskSuggestion(task: PostTask(id: "item_1", ref: "MB-536", title: "Apps: Link to task… on a post", state: "In progress", category: "active"),
                       score: 0.9, why: "names the picker"),
        TaskSuggestion(task: PostTask(id: "item_2", ref: "MB-535", title: "Core: link a post to a task", state: "Done", category: "done"),
                       score: 0.6, why: "same thread"),
        TaskSuggestion(task: PostTask(id: "item_3", ref: "VOICE-12", title: "Relay for calls", state: "Todo", category: "todo"),
                       score: 0.3, why: "you wrote it in #board-eng"),
    ]
    private let found = [PostTask(id: "item_4", ref: "MB-801", title: "Relay logs in the node", state: "Todo", category: "todo"),
                         PostTask(id: "item_5", ref: "SR-44", title: "Relay timeouts", state: "In progress", category: "active")]

    func testThePicker() async throws {
        for (name, typed) in [("suggestions", ""), ("searching", "relay")] {
            let rows = LinkTaskPicker.rows(suggestions: suggestions, found: typed.isEmpty ? [] : found, query: typed, linked: [])
            for scheme in [ColorScheme.light, .dark] {
                let view = KeyPicker(title: "Link to task", prompt: "Find a task", rows: [], focusWhen: false, typed: { _ in rows },
                                     pick: { _, _ in }, startWith: typed)
                    .padding(Space.xl).frame(width: 560, height: 340)
                    .background(Color(nsColor: scheme == .dark ? .black : .white))
                    .environment(\.colorScheme, scheme)
                let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 560, height: 340), styleMask: [.borderless],
                                      backing: .buffered, defer: false)
                window.appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
                let host = NSHostingView(rootView: view)
                window.contentView = host
                window.orderFront(nil)
                try await Task.sleep(for: .milliseconds(700))
                host.layoutSubtreeIfNeeded()
                let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
                host.cacheDisplay(in: host.bounds, to: rep)
                window.orderOut(nil)
                logPNG("linktask-mac-\(name)-\(scheme == .dark ? "dark" : "light")", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
            }
        }
    }
}
