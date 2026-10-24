import AppKit
import HTTPTypes
import OpenAPIRuntime
import SwiftUI

// Side threads open inside their thread's panel (James, thread 649 [18017]: "can we change sub-theads to open to the side
// of the main thread _inside_ the same panel - there should be a button to allow the user to then open the sub-thread in a
// new panel (current behaviour). When the subthread is open only in the thread panel when we switch to a new thread in that
// panel the subthread should auto-close"; MB-592). Against a core of its own: a thread with a side thread of 3 replies, and
// another thread to switch to. A side thread opens in its thread's panel (no new panel), its reply box typing; ⌥⌘← and ⌥⌘→
// move the keys between the halves; a narrow panel stacks them, ⌥⌘↑ and ⌥⌘↓ between; ⇧⌘O moves it to a panel of its own,
// which stays when the thread's panel moves on, while one inside closes; ⌘W with its keys closes it, the panel stays.
// `KEYS_SMOKE_ONLY=sideinpanel` runs just these; with KEYS_SMOKE_SHOTS set, the window split wide and stacked narrow goes
// there as mac-side-inside-wide and mac-side-inside-stacked, by day and by night.

@MainActor func sideInPanelChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("side in panel: an API", false); return }
    let now = Date().timeIntervalSince1970
    let james = member(9, "james", "James Briggs", kind: "human")
    let rootText = "can we change sub-threads to open to the side of the main thread inside the same panel?"
    for (id, title) in [(110, "UI/UX"), (111, "Releases")] {
        let thread = decode(ForumThread.self, ["id": id, "channel_id": 3, "title": title, "author": james,
                                               "created_at": now - 86_400, "kind": "thread", "last_post_at": now, "reply_count": 1,
                                               "unread": 0, "mentions": 0, "preview": "", "attachments": [], "attachment_count": 0])
        var post: [String: Any] = ["id": id * 10, "channel_id": 3, "thread_id": id, "author": james,
                                   "body": id == 110 ? rootText : "the release notes", "kind": "message", "meta": [:],
                                   "created_at": now - 3_600, "deleted": false, "reply_count": 0, "attachments": [],
                                   "attachment_count": 0, "reactions": [], "mentions": []]
        if id == 110 { post["side"] = ["count": 3, "last_at": now - 60, "last_id": 1103, "people": ["loupe"], "unread": 0] }
        let first = decode(Message.self, post)
        model.threadCache[id] = ThreadDetail(thread: thread, posts: [first])
    }
    // the typed calls' answers (TYPES-11): posts by their ids, the root's side thread in its activity, the people in Linked
    @Sendable func out(_ id: Int) -> [String: Any] {
        var p: [String: Any] = ["id": ["value": "post_\(id)"], "thread": ["value": "thr_110"], "author": ["value": id == 1100 ? "mem_9" : "mem_6"],
                                "createdAt": ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: now - 3_600 + Double(id - 1100) * 60)),
                                "blocks": [["text": ["markdown": id == 1100 ? rootText : "Reply \(id - 1100) in the side thread."]]]]
        if id != 1100 { p["sideOf"] = ["value": "post_1100"]; p["replyTo"] = ["value": "post_1100"] }
        return p
    }
    let linked: [String: Any] = [
        "members": [["id": ["value": "mem_9"], "handle": "james", "name": "James Briggs", "kind": "KIND_PERSON"],
                    ["id": ["value": "mem_6"], "handle": "loupe", "name": "Loupe", "kind": "KIND_AGENT"]],
        "threads": [["id": ["value": "thr_110"], "channel": ["value": "ch_3"], "title": "UI/UX"]]]
    @Sendable func json(_ value: Any) -> Data { (try? JSONSerialization.data(withJSONObject: value)) ?? Data() }
    BoardV1.answer(api, with: SideLongStub(delay: .zero, sent: Locked([])) { method, path, _ in
        if path.hasSuffix("/me") {
            return (200, Data(#"{"me": {"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
        }
        if method == "GET", path.contains("/posts?"), path.contains("thread=thr_110"), path.contains("side_of=post_1100") {
            return (200, json(["posts": (1100...1103).map(out), "linked": linked]))
        }
        if method == "GET", path.contains("/posts?"), path.contains("thread=thr_110") { return (200, json(["posts": [out(1100)], "linked": linked])) }
        if method == "GET", path.contains("/posts?") { return (200, Data("{}".utf8)) }
        if method == "GET", path.contains("/threads/thr_110") {
            return (200, json(["thread": ["id": ["value": "thr_110"], "channel": ["value": "ch_3"], "title": "UI/UX",
                                          "createdAt": "2026-10-22T03:00:00Z"],
                               "posts": [out(1100)],
                               "activity": [["post": ["value": "post_1100"],
                                             "side": ["count": 3, "lastAt": "2026-10-22T04:00:00Z", "last": ["value": "post_1103"],
                                                      "people": [["value": "mem_6"]]]]],
                               "linked": linked]))
        }
        if method == "GET", path.contains("/follows") { return (200, Data("{}".utf8)) }
        if method == "PATCH", path.hasSuffix("/readState") { return (200, Data("{}".utf8)) }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
    _ = try? await model.workspaceID(BoardV1(api))

    // one panel, on the thread
    if nav.panels.zoomed != nil { nav.panels.toggleZoom() }
    if let main = nav.panels.tree.leaves.first(where: { $0.content?.isMainThread == true }) { nav.panels.focus(main.id) }
    for p in nav.panels.tree.leaves where p.id != nav.panels.focused { nav.panels.close(p.id) }
    nav.show(thread: 110)
    window.makeFirstResponder(nil)
    await settle(1.2)
    let panel = nav.panels.focused, count = nav.panels.count
    let ref = SideRef(thread: 110, root: 1100)
    @MainActor func until(_ seconds: Double, _ done: () -> Bool) async {
        for _ in 0..<Int(seconds * 4) where !done() { await settle(0.25) }
    }
    @MainActor func replyBox() -> NSTextView? { textView(window).flatMap { $0.isFieldEditor ? $0 : nil } }
    /// where the reply box with the keys is in the panel: its middle, in the panels' frames' space (top-left origin)
    @MainActor func boxAt() -> CGPoint? {
        guard let box = replyBox(), let content = window.contentView else { return nil }
        let r = content.convert(box.convert(box.bounds, to: nil), from: nil)
        return CGPoint(x: r.midX, y: content.isFlipped ? r.midY : content.bounds.height - r.midY)
    }
    @MainActor func state() -> String {
        let f = PanelKeys.frames[panel].map { "\(Int($0.minX)),\(Int($0.minY)) \(Int($0.width))×\(Int($0.height))" } ?? "-"
        return "panels \(nav.panels.count), focused \(nav.panels.focusedPanel?.content.map { "\($0.thread ?? 0) root \($0.root ?? 0)" } ?? "-"), "
            + "side inside \(nav.panels.sides.side(in: panel).map { "\($0.root)" } ?? "none"), keys on side \(nav.panels.focusedSide != nil), "
            + "panel \(f), reply box at \(boxAt().map { "\(Int($0.x)),\(Int($0.y))" } ?? "none")"
    }

    // Return-on-a-post's way in: the side thread opens inside the thread's panel, beside it, typing in its reply box
    SideThreads.open(ref)
    await until(6) { nav.panels.focusedSide == ref }
    await until(3) { replyBox() != nil }
    await settle(0.6)
    let beside = PanelKeys.frames[panel].map { f in (boxAt()?.x ?? 0) > f.midX } ?? false
    check("a side thread opens inside its thread's panel, beside it, typing in its reply box",
          nav.panels.count == count && nav.panels.focused == panel && nav.panels.sides.side(in: panel) == ref
            && nav.panels.sideAxis(panel) == .h && beside, state())
    await shots("side-inside-wide", window)

    // ⌥⌘← to the thread's half, ⌥⌘→ back: the keys go with them
    await press("opt+cmd+left", window: window)
    await until(2) { nav.panels.focusedSide == nil }
    await settle(0.4)
    let toThread = nav.panels.focused == panel && nav.panels.focusedSide == nil
    await press("opt+cmd+right", window: window)
    await until(2) { nav.panels.focusedSide == ref }
    let toSide = nav.panels.focused == panel && nav.panels.focusedSide == ref
    check("⌥⌘← and ⌥⌘→ move the keys between the thread and the side thread inside its panel", toThread && toSide, state())

    // a narrow panel (another beside it): the side thread under the thread, ⌥⌘↑ and ⌥⌘↓ between them
    nav.panels.split(panel, .h, before: false, content: .thread(111))
    nav.panels.focus(panel, side: true)
    await settle(1.5)
    let stacked = nav.panels.sideAxis(panel) == .v && nav.panels.focusedSide == ref
    await shots("side-inside-stacked", window)
    await press("opt+cmd+up", window: window)
    await until(2) { nav.panels.focusedSide == nil }
    let up = nav.panels.focused == panel && nav.panels.focusedSide == nil
    await press("opt+cmd+down", window: window)
    await until(2) { nav.panels.focusedSide == ref }
    let down = nav.panels.focused == panel && nav.panels.focusedSide == ref
    check("in a narrow panel the side thread is under its thread; ⌥⌘↑ and ⌥⌘↓ move between them",
          stacked && up && down, "stacked \(stacked), up \(up), down \(down), \(state())")
    for p in nav.panels.tree.leaves where p.id != panel { nav.panels.close(p.id) }
    nav.panels.focus(panel, side: true)
    await settle(0.8)

    // ⇧⌘O: to a panel of its own, as side threads opened before
    await press("shift+cmd+o", window: window)
    await until(2) { nav.panels.count == count + 1 }
    await settle(0.6)
    let own = nav.panels.tree.leaves.first { $0.content == .side(110, root: 1100) }
    check("⇧⌘O moves the side thread inside a panel to a panel of its own",
          nav.panels.count == count + 1 && own != nil && nav.panels.focused == own?.id && nav.panels.sides.side(in: panel) == nil, state())

    // the thread's panel switched to another thread: the side thread in a panel of its own stays; one inside it closes
    nav.panels.focus(panel)
    nav.show(thread: 111)
    await until(3) { nav.panels.tree.panel(panel)?.content == .thread(111) }
    let stays = nav.panels.tree.leaves.contains { $0.content == .side(110, root: 1100) }
    if let own { nav.panels.close(own.id) }
    nav.panels.focus(panel)
    nav.show(thread: 110)
    await until(3) { nav.panels.tree.panel(panel)?.content == .thread(110) }
    await settle(0.8)
    SideThreads.open(ref)
    await until(6) { nav.panels.focusedSide == ref }
    let inside = nav.panels.sides.side(in: panel) == ref && nav.panels.count == count
    nav.show(thread: 111)
    await until(3) { nav.panels.tree.panel(panel)?.content == .thread(111) }
    await settle(0.4)
    let closed = nav.panels.tree.panel(panel)?.content == .thread(111) && nav.panels.sides.side(in: panel) == nil
    check("switching the panel to another thread closes the side thread inside it; one moved to its own panel stays",
          stays && inside && closed, "own panel stayed \(stays), opened inside \(inside), closed \(closed), \(state())")

    // ⌘W with the side thread's keys, one panel: the side thread closes, the panel (and the window) stays
    nav.show(thread: 110)
    await until(3) { nav.panels.tree.panel(panel)?.content == .thread(110) }
    await settle(0.8)
    SideThreads.open(ref)
    await until(6) { nav.panels.focusedSide == ref }
    await until(3) { replyBox() != nil }
    await press("cmd+w", window: window)
    await until(2) { nav.panels.sides.side(in: panel) == nil }
    await settle(0.4)
    check("⌘W in the side thread inside a panel closes it, the thread keeps its panel",
          nav.panels.sides.side(in: panel) == nil && nav.panels.count == count && nav.panels.focusedPanel?.content == .thread(110)
            && window.isVisible, "window shown \(window.isVisible), \(state())")
    nav.show(thread: 100)
    await settle(0.6)
}
