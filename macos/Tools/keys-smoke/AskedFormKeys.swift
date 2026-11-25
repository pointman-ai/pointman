import AppKit
import SwiftUI

// An agent's form on the Mac (MB-935), as it's used from the keyboard: ↩ on the selected post opens it under its card, the
// cursor in its first field; Tab goes on, ⌘↩ is Done, which stops at the first empty required field; one that can't be
// stored keeps what's typed, and so does Esc. A window of its own, one thread's panel, no core to store it.
// `KEYS_SMOKE_ONLY=askedform` runs just these; with KEYS_SMOKE_SHOTS set, mac-askedform-open, -needed and -failed.

@MainActor func askedFormChecks(model main: AppModel) async {
    let model = AppModel(api: API(baseURL: URL(string: "http://127.0.0.1:9")!, token: "keys-smoke-asked"))
    model.me = main.me
    model.members = main.members
    model.channels = main.channels
    let now = Date().timeIntervalSince1970
    let agent = member(31, "event-planner", "Event Planner")
    let thread = decode(ForumThread.self, ["id": 121, "channel_id": 3, "title": "Zoom for the meetup", "author": agent,
                                           "created_at": now - 3_600, "kind": "thread", "last_post_at": now - 600, "reply_count": 0,
                                           "unread": 0, "mentions": 0, "preview": "", "attachments": [], "attachment_count": 0])
    var post = decode(Message.self, ["id": 1210, "channel_id": 3, "thread_id": 121, "author": agent,
                                     "body": "I'll open a card form so you can add the card you want for Zoom.",
                                     "kind": "message", "meta": [:], "created_at": now - 600, "deleted": false, "reply_count": 0,
                                     "attachments": [], "attachment_count": 0, "reactions": [], "mentions": []])
    post.secretRequest = SecretRequest(name: "browser.zoom", why: "To buy Zoom Pro for the meetup.", by: "event-planner", status: "open",
                                       fields: [CredentialField(name: "NUMBER", title: "Card number"),
                                                CredentialField(name: "EXPIRY", title: "Expiry (MM/YY)", plain: true)],
                                       title: "Card for Zoom Pro")
    model.threadCache[121] = ThreadDetail(thread: thread, posts: [post])

    let nav = Navigator()
    nav.sidebar = .channel(3)
    while nav.panels.count > 1, let other = nav.panels.tree.leaves.last { nav.panels.close(other.id) }
    nav.show(thread: 121)
    let rect = NSRect(x: -9000, y: 200, width: 1000, height: 820)
    let window = SmokeWindow(contentRect: rect, styleMask: [.titled, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
    window.identifier = NSUserInterfaceItemIdentifier("askedform-smoke")    // not "main": PanelKeys leaves its keys alone
    window.isReleasedWhenClosed = false
    window.contentView = NSHostingView(rootView: PanelsView().paneBackdrop(.sky).environment(model).environment(nav).lookScheme())
    window.setFrame(rect, display: true)
    window.orderFrontRegardless()
    window.makeKey()
    defer { window.orderOut(nil) }
    await settle(2.0)

    @MainActor func until(_ seconds: Double, _ done: () -> Bool) async {
        for _ in 0..<Int(seconds * 4) where !done() { await settle(0.25) }
    }
    @MainActor func typeText(_ text: String) async {
        for c in text { await press(String(c), window: window, gap: 0.05) }
    }
    @MainActor func all(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(all) }
    @MainActor func hidden() -> [NSSecureTextField] { window.contentView.map(all)?.compactMap { $0 as? NSSecureTextField }.filter { $0.isEditable } ?? [] }
    var form: AskedDraft? { model.askedForms[1210] }
    @MainActor func state() -> String {
        "hidden fields \(hidden().count), values \(form?.fields.map(\.value.count) ?? []), needed \(form?.needed ?? "-"), "
            + "failure \(form?.failure ?? "-"), saving \(form?.saving ?? false), notice \(model.notice ?? "-")"
    }

    nav.postsFocus = true
    await settle(0.6)
    await press("shift+g", window: window, gap: 0.4)                // the newest post: the form's
    await press("enter", window: window)
    await until(4) { !hidden().isEmpty }
    await settle(0.6)
    await shots("askedform-open", window)
    await typeText("4242")
    check("askedform: ↩ on the selected post opens its form, and the first field takes the typing",
          hidden().count == 1 && form?.fields.first?.value == "4242", state())

    await press("cmd+enter", window: window, gap: 0.6)
    await shots("askedform-needed", window)
    let needed = form?.needed
    await typeText("08")
    check("askedform: ⌘↩ with a required field empty says Needed there, and the cursor goes to it",
          needed == "EXPIRY" && form?.fields.last?.value == "08" && form?.needed == nil, "needed \(needed ?? "-"); \(state())")

    await press("shift+tab", window: window, gap: 0.4)
    await press("right", window: window, gap: 0.2)
    await typeText("1")
    await press("tab", window: window, gap: 0.4)
    await press("right", window: window, gap: 0.2)
    await typeText("9")
    await press("tab", window: window, gap: 0.4)
    await typeText("events")
    check("askedform: ⇧Tab goes back a field, Tab on to the next and to When to use",
          form?.fields.map(\.value) == ["42421", "089"] && form?.note == "events", "\(state()), note \(form?.note ?? "-")")

    await press("cmd+enter", window: window)
    await until(8) { form?.failure != nil }
    await settle(0.4)
    await shots("askedform-failed", window)
    check("askedform: one that can't be stored says so in the form, the values kept",
          form?.failure?.hasPrefix("Not stored: ") == true && hidden().count == 1 && form?.fields.first?.value == "42421", state())

    if let field = hidden().first { window.makeFirstResponder(field) }
    await settle(0.3)
    await press("escape", window: window, gap: 0.8)
    let closed = hidden().isEmpty
    nav.postsFocus = true
    await settle(0.6)
    await press("shift+g", window: window, gap: 0.4)
    await press("enter", window: window)
    await until(4) { !hidden().isEmpty }
    check("askedform: Esc closes it, and it opens again with what was typed",
          closed && hidden().first?.stringValue.count == 5, "closed \(closed); \(state())")
    model.askedForms = [:]
}
