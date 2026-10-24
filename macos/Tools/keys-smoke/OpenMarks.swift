import AppKit
import SwiftUI

// Where opening a thread lands (MB-572; James, thread 649 [17099]: "when clicking on a thread I sometimes find it hard to
// know where to look, especially with multiple tabs open - could we have it highlight the most recent message similar to
// how we highlight the message of a needs you when we click through to it"). `KEYS_SMOKE_ONLY=opens` runs just these;
// with KEYS_SMOKE_SHOTS set, the thread opened at its newest post, at its first unread one, in a second panel and its
// side thread go there, by day and by night.

/// A thread opened from the list lands on its newest post, marked as a jump's post is (the highlight's bar on its leading
/// edge); one with posts you hadn't read on the first of them, which is then the keys' pick (⇧Y copies its link, K goes on
/// from it). Opened again from the list while it's open in a second panel, that panel is focused at its newest post,
/// marked again. A saved layout switched away from and back marks nothing (the panels coming back), unless a post came
/// meanwhile: that one. A side thread opened by Reply marks its newest reply. A core of its own: thread 7100 of 20 posts
/// (7119 the newest) with a side thread under 7110 (7300, 7301), and thread 7200 of 20, the last 3 others' unread.
@MainActor func openMarkChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("opens: an API", false); return }
    let sent = Locked<[String]>([]), bodies = Locked<[String]>([])
    let readThrough = Locked(7214), newest7200 = Locked(7219)             // thread 7200's read mark, and its newest post
    @Sendable func at(_ id: Int) -> String {
        ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: 1_792_400_000 + Double(id % 1000) * 60))
    }
    // the typed calls' answers (TYPES-11)
    @Sendable func postOut(_ id: Int) -> [String: Any] {
        let thread = id >= 7200 && id < 7300 ? 7200 : 7100, side = id >= 7300 ? 7110 : nil
        return TypedJSON.post(id, thread: thread, by: id % 2 == 0 ? 9 : 5,
                              side == nil ? "Post \(id) of the thread." : "Reply \(id) in the side thread.", at: at(id), sideOf: side)
    }
    let linked: [String: Any] = ["members": [TypedJSON.james, TypedJSON.configurate],
                                 "threads": [TypedJSON.threadSummary(7100, title: "Opens"), TypedJSON.threadSummary(7200, title: "Unread")]]
    @Sendable func head(_ thread: Int) -> Data {
        let last = thread == 7200 ? newest7200.withLock { $0 } : 7119
        let read = readThrough.withLock { $0 }
        let unread = thread == 7200 ? (read + 1...max(read + 1, last)).filter { $0 % 2 == 1 && $0 <= last }.count : 0
        let t: [String: Any] = ["id": TypedJSON.id("thr", thread), "channel": TypedJSON.id("ch", 3), "title": thread == 7200 ? "Unread" : "Opens",
                                "createdAt": at(thread), "replies": last - thread, "unread": unread, "lastPostAt": at(last)]
        var activity: [[String: Any]] = []
        if thread == 7100 { activity = [TypedJSON.side(of: 7110, count: 2, lastAt: at(7301), last: 7301, people: [5])] }
        return TypedJSON.data(["thread": t, "posts": (thread...last).map(postOut), "activity": activity, "linked": linked])
    }
    BoardV1.answer(api, with: ReplySmokeStub(sent: sent, bodies: bodies) { method, path in
        if path.hasSuffix("/me") {
            return (200, Data(#"{"me": {"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
        }
        if method == "GET", path.contains("/posts?"), path.contains("thread=thr_7100"), path.contains("side_of=post_7110") {
            return (200, TypedJSON.data(["posts": [postOut(7110), postOut(7300), postOut(7301)], "linked": linked]))
        }
        if method == "GET", path.contains("/posts?"), path.contains("thread=thr_7100") || path.contains("thread=thr_7200") {
            return (200, Data("{}".utf8))                                    // after the newest: nothing new
        }
        if method == "PATCH", path.contains("thr_7200"), path.hasSuffix("/readState") {
            readThrough.withLock { $0 = newest7200.withLock { $0 } }
            return (200, Data("{}".utf8))
        }
        if method == "GET", path.contains("/threads/thr_7100") { return (200, head(7100)) }
        if method == "GET", path.contains("/threads/thr_7200") { return (200, head(7200)) }
        if method == "GET", path.contains("/follows") { return (200, Data("{}".utf8)) }
        if method == "PATCH", path.hasSuffix("/readState") { return (200, Data("{}".utf8)) }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
    _ = try? await model.workspaceID(BoardV1(api))
    nav.placeOf = { [weak model] in await model?.place(of: $0, thread: $1) }      // as the app's window sets it
    model.threadCache[7100] = nil
    model.threadCache[7200] = nil
    copyToOwnPasteboard()

    // one panel, on Today's thread
    if nav.panels.zoomed != nil { nav.panels.toggleZoom() }
    if let main = nav.panels.tree.leaves.first(where: { $0.content?.isMainThread == true }) { nav.panels.focus(main.id) }
    for p in nav.panels.tree.leaves where p.id != nav.panels.focused { nav.panels.close(p.id) }
    window.makeFirstResponder(nil)
    await settle(0.5)

    @MainActor func field(_ text: String) -> NSTextField? { selectableTexts(window.contentView!).first { $0.stringValue.contains(text) } }
    @MainActor func shown(_ text: String) -> Bool {
        guard let f = field(text), let scroll = f.enclosingScrollView else { return false }
        return scroll.contentView.bounds.insetBy(dx: 0, dy: 12).intersects(f.convert(f.bounds, to: scroll.contentView))
    }
    @MainActor func until(_ seconds: Double, _ ok: () -> Bool) async {
        for _ in 0..<Int(seconds / 0.25) where !ok() { await settle(0.25) }
    }
    /// how far apart two posts' leading edges are (0 to 3): the highlight's bar on one and not the other, over 0.3
    @MainActor func apart(_ a: String, _ b: String) -> Double? {
        guard let x = leadingEdge(a, window), let y = leadingEdge(b, window) else { return nil }
        let dr: Double = abs(x.r - y.r), dg: Double = abs(x.g - y.g), db: Double = abs(x.b - y.b)
        return dr + dg + db
    }
    @MainActor func says(_ v: Double?) -> String { v.map { String(format: "%.2f", $0) } ?? "-" }
    /// the selected post's link, as ⇧Y (post.copy_link) copies it
    @MainActor func pickedLink() async -> String {
        copied.clearContents()
        await press("shift+y", window: window)
        await settle(0.3)
        return copied.string(forType: .string) ?? ""
    }

    // 1. from the list: at its newest post, marked
    nav.show(thread: 7100)                                     // a thread's row in the list (ThreadListView.listed)
    await until(6) { shown("Post 7119 of") }
    await settle(1.5)                                          // marked once core's posts are in
    let newest = apart("Post 7119 of", "Post 7118 of")
    check("open: a thread opened from the list lands on its newest post, marked as a jump's post is",
          shown("Post 7119 of") && (newest ?? 0) > 0.3, "newest's edge apart from the post before \(says(newest))")
    await shots("open-newest", window)

    // 2. posts you hadn't read: at the first of them, marked, not the newest; the keys' pick, K going on from it
    nav.show(thread: 7200)
    await until(6) { shown("Post 7215 of") }
    await settle(1.5)
    let first = apart("Post 7215 of", "Post 7214 of"), last = apart("Post 7219 of", "Post 7218 of")
    check("open: a thread with posts you hadn't read lands on the first of them, marked, and not its newest",
          shown("Post 7215 of") && (first ?? 0) > 0.3 && (last ?? 1) < 0.1, "first unread \(says(first)), newest \(says(last))")
    await shots("open-unread", window)
    nav.postsFocus = true                                      // ⇧Tab from the reply box: the posts take the keys
    await settle(0.5)
    let picked = await pickedLink()
    await press("k", window: window)
    let above = await pickedLink()
    check("open: the post it lands on is the keys' pick: ⇧Y copies its link, K goes on to the one above it",
          picked.hasSuffix("post=7215") && above.hasSuffix("post=7214"), "picked \(picked), then \(above)")
    window.makeFirstResponder(nil)
    await settle(0.4)

    // 3. a second panel: 7100 opens in it (⌘D, then its row), then, its mark gone and the first panel focused, its row
    //    again focuses that panel, at its newest post marked again
    nav.panels.split(.h)
    await settle(0.4)
    nav.show(thread: 7100)
    await until(6) { nav.panels.count == 2 && shown("Post 7119 of") }
    await settle(1.5)
    let inSecond = apart("Post 7119 of", "Post 7118 of")
    nav.postsFocus = true
    await settle(0.4)
    await press("g", "g", window: window)                     // the first post picked: the mark goes
    await settle(0.8)
    window.makeFirstResponder(nil)
    let left = nav.panels.tree.leaves.first { $0.content == .thread(7200) }
    if let left { nav.panels.focus(left.id) }                  // the first panel, by a click on it
    await settle(0.8)
    let gone = !shown("Post 7119 of") || (apart("Post 7119 of", "Post 7118 of") ?? 1) < 0.1   // unmarked, or out of sight
    nav.show(thread: 7100)                                     // its row in the list again
    await until(6) { nav.panels.focusedPanel?.content == .thread(7100) && shown("Post 7119 of") }
    await settle(1.5)
    let again = apart("Post 7119 of", "Post 7118 of")
    check("open: a thread opened in a second panel lands on its newest post, marked; its row again, from the first panel, focuses it there, marked again",
          (inSecond ?? 0) > 0.3 && gone && nav.panels.focusedPanel?.content == .thread(7100) && (again ?? 0) > 0.3,
          "in the second panel \(says(inSecond)), its mark gone \(gone), focused \(String(describing: nav.panels.focusedPanel?.content)), again \(says(again))")
    await shots("open-second-panel", window)

    // 4. a saved layout away and back: its panels come back unmarked, unless a post came meanwhile (that one)
    guard nav.panels.layouts.count < 9 else { check("open: a free slot for a saved layout", false); return }
    nav.panels.save(as: "Opens")
    let two = nav.panels.layouts.count - 1
    nav.panels.use(0)                                          // Chat: one panel
    await settle(1.0)
    nav.panels.use(two)
    await until(6) { nav.panels.count == 2 && shown("Post 7119 of") && shown("Post 7219 of") }
    await settle(1.8)
    let back7100 = apart("Post 7119 of", "Post 7118 of"), back7200 = apart("Post 7219 of", "Post 7218 of")
    check("open: a layout switched away from and back marks nothing, nothing having come",
          (back7100 ?? 1) < 0.1 && (back7200 ?? 1) < 0.1, "7100's newest \(says(back7100)), 7200's \(says(back7200))")
    if let right = nav.panels.tree.leaves.first(where: { $0.content == .thread(7100) }) { nav.panels.focus(right.id) }
    nav.panels.use(0)                                          // Chat again, on 7100: 7200 is only in the saved layout
    await settle(1.0)
    newest7200.withLock { $0 = 7221 }                          // two posts meanwhile, the first of them 7220 (yours), then 7221
    nav.panels.use(two)
    await until(6) { nav.panels.count == 2 && shown("Post 7221 of") }
    await settle(1.8)
    let came = apart("Post 7221 of", "Post 7220 of")
    check("open: a layout switched back to after a post came marks that post", (came ?? 0) > 0.3, "the new post \(says(came))")
    await shots("open-came-back", window)
    nav.panels.use(0)
    nav.panels.deleteLayout(two)
    await settle(0.6)

    // 5. a side thread opened by Reply: at its newest reply, marked
    nav.show(thread: 7100)
    await settle(1.2)
    SideThreads.open(SideRef(thread: 7100, root: 7110))
    await until(6) { nav.panels.focusedSide == SideRef(thread: 7100, root: 7110) && shown("Reply 7301 in") }
    await settle(1.5)
    let reply = apart("Reply 7301 in", "Reply 7300 in")
    check("open: a side thread opened by Reply lands on its newest reply, marked", (reply ?? 0) > 0.3, "newest reply \(says(reply))")
    await shots("open-side", window)
    window.makeFirstResponder(nil)
    if let side = nav.panels.tree.leaves.first(where: { $0.content?.root != nil }) { nav.panels.close(side.id) }
    for p in nav.panels.tree.leaves { nav.panels.closeSide(p.id) }               // one inside its thread's panel too
    await settle(0.5)
}
