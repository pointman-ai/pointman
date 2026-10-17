import XCTest
import SwiftUI
@testable import Message_Board

/// The panels' pickers as the keyboard sees them (James, 5179 [5994]): the field, the highlighted row, the
/// numbers. Drawn off screen and logged as PNGs (macos/Tools/render-from-log.py).
@MainActor
final class KeyPickerRenderTests: XCTestCase {
    private func render<V: View>(_ name: String, _ view: V, size: CGSize) async throws {
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: size.width, height: size.height), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        let host = NSHostingView(rootView: view.padding(Space.xl).frame(width: size.width, height: size.height)
            .background(Color(nsColor: .windowBackgroundColor)))
        window.contentView = host
        window.orderFront(nil)
        defer { window.orderOut(nil) }
        try await Task.sleep(for: .milliseconds(600))
        host.layoutSubtreeIfNeeded()
        let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: rep)
        logPNG(name, try XCTUnwrap(rep.representation(using: .png, properties: [:])))
    }

    func testThePickers() async throws {
        let projects = [ConnectedProject(key: "MB", name: "Message Board", source: .native),
                        ConnectedProject(key: "SR", name: "semantic-router", source: .native),
                        ConnectedProject(key: "SSE", name: "Spacesheep: search engineering", source: .native),
                        ConnectedProject(key: "ALA", name: "Acmestudio", source: .ext(name: "linear", open: "board", target: .object([:])))]
        try await render("keys-which-project", KeyPicker(title: "Which project?", prompt: "Find a project",
                                                         rows: ProjectChooser.rows(projects), focusWhen: false, pick: { _, _ in }),
                         size: CGSize(width: 460, height: 380))
        let kinds: [PanelKind] = [.thread, .project, .accounts, .terminal, .file, .artifact, .inbox, .extensions]
        let rows = kinds.map { KeyPick(id: $0.rawValue, title: $0.title, mark: .symbol($0.symbol),
                                       unavailable: [.file, .artifact].contains($0) ? "from a post's file" : nil) }
        try await render("keys-what-goes-here", KeyPicker(title: "What goes here?", prompt: "Find what goes here", rows: rows,
                                                          numbered: true, focusWhen: false, pick: { _, _ in }),
                         size: CGSize(width: 460, height: 420))
    }
}
