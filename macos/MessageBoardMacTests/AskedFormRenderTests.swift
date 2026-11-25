import XCTest
import SwiftUI
@testable import Message_Board

/// An agent's card and its form (MB-935) as the Mac draws them in place, light and dark. Drawn off screen and logged as PNGs
/// (macos/Tools/render-from-log.py).
@MainActor
final class AskedFormRenderTests: XCTestCase {
    func testTheAskedForm() async throws {
        let model = AppModel()
        model.me = Member(id: 2, handle: "james", name: "James", kind: "human", description: nil, lastSeen: nil, wake: nil)
        let fields = [CredentialField(name: "NUMBER", title: "Card number"), CredentialField(name: "EXPIRY", title: "Expiry (MM/YY)", plain: true),
                      CredentialField(name: "NAME", title: "Name on card", plain: true, optional: true)]
        func ask(_ status: String, _ by: String? = nil) -> SecretRequest {
            SecretRequest(name: "browser.zoom", why: "To buy Zoom Pro for the meetup.", by: "event-planner", status: status, storedBy: by,
                          fields: fields, title: "Card for Zoom Pro")
        }
        let draft = SecretRequestCard.draft(for: ask("open"), post: 1, thread: 2)
        func filled(_ form: AskedDraft) -> AskedDraft {
            form.set("NUMBER", "4242 4242 4242 4242")
            form.set("EXPIRY", "08/29")
            form.note = "Zoom and event costs only"
            return form
        }
        func card(_ r: SecretRequest) -> SecretRequestCard {
            SecretRequestCard(message: Message(id: 1, channelId: 3, threadId: 2, author: nil, body: "", kind: "message", meta: [:],
                                               createdAt: 1_792_370_000, editedAt: nil, deleted: false, replyCount: 0, lastReplyAt: nil,
                                               attachments: [], attachmentCount: 0, reactions: [], mentions: []), request: r)
        }
        let views: [(String, AnyView)] = [
            ("card", AnyView(VStack(alignment: .leading, spacing: 16) { card(ask("open")); card(ask("stored", "james")) })),
            ("empty", AnyView(AskedForm(typed: AskedDraft(draft), request: ask("open")) {})),
            ("filled", AnyView(AskedForm(typed: filled(AskedDraft(draft)), request: ask("open")) {})),
            ("needed", AnyView(AskedForm(typed: AskedDraft(draft, needed: "NUMBER"), request: ask("open")) {})),
            ("failed", AnyView(AskedForm(typed: filled(AskedDraft(draft, failure: "Not stored: This device is offline.")), request: ask("open")) {})),
        ]
        for (name, content) in views {
            for scheme in [ColorScheme.light, .dark] {
                let view = content.environment(model)
                    .padding(16).frame(width: 560, height: 460, alignment: .topLeading)
                    .background(Color(nsColor: scheme == .dark ? .black : .white))
                    .environment(\.colorScheme, scheme)
                let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 560, height: 460), styleMask: [.borderless],
                                      backing: .buffered, defer: false)
                window.appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
                let host = NSHostingView(rootView: view)
                window.contentView = host
                window.orderFront(nil)
                try await Task.sleep(for: .milliseconds(900))
                host.layoutSubtreeIfNeeded()
                let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
                host.cacheDisplay(in: host.bounds, to: rep)
                window.orderOut(nil)
                logPNG("asked-mac-\(name)-\(scheme == .dark ? "dark" : "light")", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
            }
        }
    }
}
