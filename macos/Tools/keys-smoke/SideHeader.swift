import AppKit
import HTTPTypes
import OpenAPIRuntime
import SwiftUI

// A side thread's header stays put while its replies scroll (James, thread 649 [17184]: "the side thread header should be
// sticky - so even when scrolling it still remains clear that this is a side thread"; MB-573). Against a core of its own:
// the side thread of a post with 20 replies, more than its panel shows. It opens at its newest reply; its header (Follow
// on its right) is at the top of the panel there, after a scroll to its root, and back at the newest, at 100% and 150%.
// `KEYS_SMOKE_ONLY=sideheader` runs just these; with KEYS_SMOKE_SHOTS set, the panel at its newest reply is kept as
// sideheader-<zoom>-<light|dark>.png.

@MainActor func sideHeaderChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("side header: an API", false); return }
    let now = Date().timeIntervalSince1970
    let james = member(9, "james", "James Briggs", kind: "human"), loupe = member(6, "loupe", "Loupe")
    let rootText = "the side thread header should be sticky - so even when scrolling it still remains clear that this is a side thread"
    let thread = decode(ForumThread.self, ["id": 109, "channel_id": 3, "title": "UI/UX", "author": james,
                                           "created_at": now - 86_400, "kind": "thread", "last_post_at": now, "reply_count": 1,
                                           "unread": 0, "mentions": 0, "preview": "", "attachments": [], "attachment_count": 0])
    let root = decode(Message.self, ["id": 1900, "channel_id": 3, "thread_id": 109, "author": james, "body": rootText, "kind": "message",
                                     "meta": [:], "created_at": now - 3_600, "deleted": false, "reply_count": 0, "attachments": [],
                                     "attachment_count": 0, "reactions": [], "mentions": [],
                                     "side": ["count": 20, "last_at": now - 60, "last_id": 1920, "people": ["loupe", "james"], "unread": 0]])
    model.threadCache[109] = ThreadDetail(thread: thread, posts: [root])
    @Sendable func out(_ id: Int) -> [String: Any] {
        let mine = id % 2 == 0
        let by: [String: Any] = mine ? ["id": "mem_9", "handle": "james", "name": "James Briggs", "kind": "human"]
            : ["id": "mem_6", "handle": "loupe", "name": "Loupe", "kind": "agent"]
        var p: [String: Any] = ["id": "post_\(id)", "thread": "thr_109", "channel": "ch_3", "author": by,
                                "text": id == 1900 ? rootText : "Reply \(id - 1900) in the side thread, one line of it.",
                                "created_at": ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: now - 3_600 + Double(id - 1900) * 60))]
        if id != 1900 { p["side_of"] = "post_1900"; p["reply_to"] = "post_1900" }
        return p
    }
    @Sendable func json(_ value: Any) -> Data { (try? JSONSerialization.data(withJSONObject: value)) ?? Data() }
    BoardV1.answer(api, with: SideLongStub(delay: .zero, sent: Locked([])) { method, path, _ in
        if path.hasSuffix("/me") {
            return (200, Data(#"{"id": "mem_9", "handle": "james", "name": "James", "kind": "human", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#.utf8))
        }
        if method == "GET", path.contains("/threads/thr_109/posts"), path.contains("side_of=post_1900") {
            return (200, json(["items": (1900...1920).map(out)]))
        }
        if method == "GET", path.contains("/threads/thr_109/posts") { return (200, Data(#"{"items": []}"#.utf8)) }
        if method == "GET", path.contains("/threads/thr_109") {
            var head = out(1900)
            head["side"] = ["count": 20, "last_at": "2026-10-21T08:57:00Z", "last_id": "post_1920", "people": ["loupe", "james"], "unread": 0]
            return (200, json(["id": "thr_109", "channel": "ch_3", "title": "UI/UX", "created_at": "2026-10-21T06:00:00Z", "replies": 0,
                               "posts": [head]]))
        }
        if method == "GET", path.contains("/follows") { return (200, Data("[]".utf8)) }
        if method == "POST", path.hasSuffix("/read") { return (204, Data()) }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
    _ = try? await model.workspaceID(BoardV1(api))

    if nav.panels.zoomed != nil { nav.panels.toggleZoom() }
    if let main = nav.panels.tree.leaves.first(where: { $0.content?.isMainThread == true }) { nav.panels.focus(main.id) }
    for p in nav.panels.tree.leaves where p.id != nav.panels.focused { nav.panels.close(p.id) }
    nav.show(thread: 109)
    window.makeFirstResponder(nil)
    await settle(1.2)
    // in a panel of its own, as side threads opened when this was written (now ⇧⌘O's way; MB-592): Follow on its header's right
    SideThreads.open(SideRef(thread: 109, root: 1900))
    for _ in 0..<24 where nav.panels.focusedSide != SideRef(thread: 109, root: 1900) { await settle(0.25) }
    nav.panels.moveSideOut()
    for _ in 0..<24 where nav.panels.focusedPanel?.content != .side(109, root: 1900) { await settle(0.25) }
    nav.replyFocus = true                                           // its reply box typing in its own panel, as it opened
    await settle(1.5)

    func all(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(all) }
    /// the side thread's posts: the panel scroll view over its reply box (the field with the keys)
    @MainActor func sideScroll() -> NSScrollView? {
        guard let box = textView(window), box.isFieldEditor else { return nil }
        let x = box.convert(box.bounds, to: nil).midX
        return all(window.contentView!).compactMap { $0 as? NSScrollView }
            .filter { $0.superview?.enclosingScrollView == nil && $0.frame.height > 200 && $0.window != nil }
            .first { let f = $0.convert($0.bounds, to: nil); return f.minX <= x && x <= f.maxX }
    }
    /// Follow, where it's drawn in the window: a control (KeyViewProxy) wider than tall at the top right of the panel, in sight
    @MainActor func follow(_ scroll: NSScrollView) -> NSRect? {
        let panel = scroll.convert(scroll.bounds, to: nil)
        // not clipped away by a scroll view (a header that scrolled off is drawn nowhere), near the panel's top either side
        // of its scroll view's edge (an inset may sit over the scroll view or above it)
        return all(window.contentView!).filter { "\(type(of: $0))" == "KeyViewProxy" && !$0.visibleRect.isEmpty }
            .map { $0.convert($0.bounds, to: nil) }
            .filter { $0.width > $0.height * 1.6 && $0.height >= 14 && $0.maxX > panel.maxX - 70 && $0.maxX <= panel.maxX + 1
                && $0.maxY <= panel.maxY + 140 && $0.minY >= panel.maxY - 110 }
            .max { $0.maxY < $1.maxY }
    }
    let shots = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"]
    @MainActor func shoot(_ name: String, _ scroll: NSScrollView) async {
        guard let shots, let root = window.contentView?.superview else { return }
        let look = UserDefaults.standard.string(forKey: Look.key)
        UserDefaults.standard.removeObject(forKey: Look.key)
        for (scheme, appearance) in [("light", NSAppearance.Name.aqua), ("dark", .darkAqua)] {
            NSApp.appearance = NSAppearance(named: appearance)
            window.appearance = NSAppearance(named: appearance)
            ActiveLook.shared.reload()
            await settle(1.0)
            let panel = scroll.convert(scroll.bounds, to: nil)
            guard let image = capture(window) else { continue }
            let scale = Double(image.width) / root.bounds.width
            if let part = image.cropping(to: CGRect(x: panel.minX * scale, y: 0, width: panel.width * scale, height: Double(image.height))),
               let png = NSBitmapImageRep(cgImage: part).representation(using: .png, properties: [:]) {
                try? png.write(to: URL(fileURLWithPath: shots).appendingPathComponent("sideheader-\(name)-\(scheme).png"))
            }
        }
        NSApp.appearance = nil
        window.appearance = nil
        if let look { UserDefaults.standard.set(look, forKey: Look.key) }
        ActiveLook.shared.reload()
        await settle(0.6)
    }

    for zoom in [1.0, 1.5] {
        if zoom != 1 { UserDefaults.standard.set(zoom, forKey: AppZoom.key) } else { UserDefaults.standard.removeObject(forKey: AppZoom.key) }
        await settle(1.5)
        guard let scroll = sideScroll(), let doc = scroll.documentView else {
            check("side header at \(Int(zoom * 100))%: its side thread opens beside the thread, typing", false,
                  "focused \(String(describing: nav.panels.focusedPanel?.content)), first responder \(String(describing: window.firstResponder.map { type(of: $0) }))")
            continue
        }
        @MainActor func to(_ y: CGFloat) async {
            scroll.contentView.scroll(to: NSPoint(x: 0, y: y))
            scroll.reflectScrolledClipView(scroll.contentView)
            await settle(0.8)
        }
        let room = scroll.contentView.bounds.height
        await to(max(0, doc.frame.height - room))                   // its newest reply
        let atNewest = follow(scroll), newestTop = scroll.contentView.bounds.minY
        await shoot("\(Int(zoom * 100))", scroll)
        await to(0)                                                  // up to its root
        let atRoot = follow(scroll), rootTop = scroll.contentView.bounds.minY
        await to(max(0, doc.frame.height - room) / 2)                // half way
        let halfWay = follow(scroll)
        let scrolls = doc.frame.height > room + 200 && abs(newestTop - rootTop) > 200
        let still = [atNewest, atRoot, halfWay].allSatisfy { $0 != nil && abs($0!.maxY - atNewest!.maxY) <= 1 }
        check("side header at \(Int(zoom * 100))%: it stays at the top of its panel while its replies scroll, Follow in sight",
              scrolls && still,
              "posts \(Int(doc.frame.height)) tall in \(Int(room)), scrolled \(Int(newestTop)) → \(Int(rootTop)); Follow at the newest "
                + "\(atNewest.map { "\(Int($0.maxY))" } ?? "out of sight"), at the root \(atRoot.map { "\(Int($0.maxY))" } ?? "out of sight"), "
                + "half way \(halfWay.map { "\(Int($0.maxY))" } ?? "out of sight")")
    }
    UserDefaults.standard.removeObject(forKey: AppZoom.key)
    await settle(1.0)
    if let side = nav.panels.tree.leaves.first(where: { $0.content?.root != nil }) { nav.panels.close(side.id) }
    await settle(0.5)
}
