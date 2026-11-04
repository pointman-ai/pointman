import AppKit
import HTTPTypes
import ImageIO
import OpenAPIRuntime
import SwiftUI

// James's way through the board by keys, as the Mac's defaults (MB-682; thread 5179 [23634]: "ESC then k or up arrow to move
// into thread area … ENTER to open subthread … h/l to cycle through items on post … shift+ENTER … quote reply"; [23645]:
// "make our standard nav keys able to move into the side bars from the panels"). Against a core of its own: thread 170 of
// four posts, the second Loupe's, about PFE-12, linking a page and naming @james and a sheet, with a side thread of one reply
// by James naming @loupe. ⌥⌘← from the leftmost panel's posts goes into the list, then the sidebar, and ⌥⌘→ back; Esc in the
// reply box goes up to the posts with none picked, k or ↑ the newest; ↩ on a post opens its side thread to read, or starts
// one; ⇧↩ quotes it; h/l ring its items, ↩ opening the ringed one, Esc letting it go; the same in a side thread.
// `KEYS_SMOKE_ONLY=navkeys` runs just these; with KEYS_SMOKE_SHOTS set, the window's frames while h/l ring the items go there
// (navkeys-ring-0001.jpg …), for a recording.

@MainActor func navKeysChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("navkeys: an API", false); return }
    let sent = Locked<[String]>([]), bodies = Locked<[String]>([])
    @Sendable func at(_ id: Int) -> String {
        ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: 1_792_600_000 + Double(id % 1000) * 60))
    }
    let relay = "The relay is up in Singapore: @james can you look before I switch? Its numbers are in [the sheet](https://example.com/relay)"
    @Sendable func postOut(_ id: Int) -> [String: Any] {
        switch id {
        case 1701:
            return TypedJSON.post(1701, thread: 170, by: 6, relay, at: at(1701),
                                  extra: ["tasks": [TypedJSON.id("task", 12)], "links": ["https://example.org/docs/setup"]])
        case 1711: return TypedJSON.post(1711, thread: 170, by: 9, "Looks good from here: @loupe go ahead", at: at(1711), sideOf: 1701)
        case 1780: return TypedJSON.post(1780, thread: 170, by: 9, "quoted", at: at(1780))
        default:
            let words = [1700: "Navigation, by keys.", 1702: "Looking now.", 1703: "Switched over."]
            return TypedJSON.post(id, thread: 170, by: id == 1703 ? 6 : 9, words[id] ?? "", at: at(id))
        }
    }
    let linked: [String: Any] = [
        "members": [TypedJSON.james, TypedJSON.loupe], "threads": [TypedJSON.threadSummary(170, title: "Navigation")],
        "tasks": [["id": "task_12", "ref": "PFE-12", "title": "Ship the relay",
                   "state": ["name": "In progress", "category": "CATEGORY_ACTIVE"]]]]
    let head = TypedJSON.data([
        // ids as strings, as core sends them: {"id": …} here was an object where the thread's id goes, so the thread
        // never decoded, opened with no posts, and nothing could pick one (11 of 13 failed, 1018 [36138])
        "thread": ["id": "thr_170", "channel": TypedJSON.id("ch", 3), "title": "Navigation", "createdAt": at(170),
                   "replies": 3, "lastPostAt": at(1703)],
        "posts": (1700...1703).map(postOut),
        "activity": [TypedJSON.side(of: 1701, count: 1, lastAt: at(1711), last: 1711, people: [9])],
        // who to suggest after "@": opening a thread asks for them with it, and the reply box keeps them 5 minutes, so with
        // none here its @ list was empty and never asked /available (1018 [36256])
        "available": [["member": TypedJSON.id("mem", 6)], ["member": TypedJSON.id("mem", 9)]],
        "linked": linked])
    BoardV1.answer(api, with: ReplySmokeStub(sent: sent, bodies: bodies) { method, path in
        if path.hasSuffix("/me") { return (200, TypedJSON.data(TypedJSON.me)) }
        if method == "GET", path.contains("/posts?"), path.contains("side_of=post_1701") {
            return (200, TypedJSON.data(["posts": [postOut(1701), postOut(1711)], "linked": linked]))
        }
        if method == "GET", path.contains("/posts?"), path.contains("side_of=post_1703") {
            return (200, TypedJSON.data(["posts": [postOut(1703)], "linked": linked]))
        }
        if method == "GET", path.contains("/posts?"), path.contains("thread=thr_170") { return (200, Data("{}".utf8)) }
        if method == "GET", path.contains("/threads/thr_170") { return (200, head) }
        if method == "POST", path.hasSuffix(TypedJSON.path("/posts")) {
            return (201, TypedJSON.data(["post": postOut(1780), "linked": linked]))
        }
        if method == "GET", path.contains("/follows") { return (200, Data("{}".utf8)) }
        // who the reply box's @ list offers here (its candidates come from core, not from the app's directory)
        if method == "GET", path.contains("/available") {
            return (200, TypedJSON.data(["available": [["member": TypedJSON.id("mem", 6)], ["member": TypedJSON.id("mem", 9)]],
                                         "linked": linked]))
        }
        if method == "PATCH", path.hasSuffix("/readState") { return (200, Data("{}".utf8)) }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
    _ = try? await model.workspaceID(BoardV1(api))
    nav.placeOf = { [weak model] in await model?.place(of: $0, thread: $1) }      // as the app's window sets it
    // @loupe and @james in a post are someone (each links its profile, so the ring has it): learn() replaces the whole
    // directory, so the run's members go in with loupe, or @james in 1701 is plain words (1018 [36229])
    Directory.shared.learn(members: model.members + [decode(Member.self, member(6, "loupe", "Loupe"))])
    model.adoptConfig(AppConfig(version: 980, values: [AppConfig.vimKey: .bool(false)]))   // Return sends
    model.threadCache[170] = nil
    copyToOwnPasteboard()
    PostKeys.noting = true

    // one panel, on Navigation, beside channel 3's list
    if nav.panels.zoomed != nil { nav.panels.toggleZoom() }
    if let main = nav.panels.tree.leaves.first(where: { $0.content?.isMainThread == true }) { nav.panels.focus(main.id) }
    for p in nav.panels.tree.leaves where p.id != nav.panels.focused { nav.panels.close(p.id) }
    _ = nav.panels.closeSide()
    let sidebarBefore = nav.sidebar
    nav.sidebar = .channel(3)
    nav.closeRoutes()
    nav.show(thread: 170)
    window.makeFirstResponder(nil)
    await settle(2.0)

    @MainActor func until(_ seconds: Double, _ ok: () -> Bool) async {
        for _ in 0..<Int(seconds / 0.25) where !ok() { await settle(0.25) }
    }
    @MainActor func typing() -> Bool { textView(window)?.isFieldEditor == true }
    /// the picked post's link, as ⇧Y (post.copy_link) copies it
    @MainActor func pickedLink() async -> String {
        copied.clearContents()
        await press("shift+y", window: window)
        await settle(0.3)
        return copied.string(forType: .string) ?? ""
    }
    /// what the reply box holds, put there as typing would, so its binding has it
    @MainActor func refill(_ text: String) {
        guard let box = textView(window), box.isFieldEditor else { return }
        box.selectAll(nil)
        box.insertText(text, replacementRange: box.selectedRange())
    }
    @MainActor func type(_ text: String) async {
        for c in text { await press(c == " " ? "space" : c == "@" ? "shift+2" : String(c), window: window, gap: 0.05) }
    }
    /// the thread's posts with the keys (no side thread open), on the post `n` after the first (1700 + n): gg, then j n times.
    /// `n`, not the post's id: 0..<(id - 1700) with onPost(3) was a range ending below its start, which stopped the run
    /// before its first check, so it printed nothing (ipadxl, 1018 [36021])
    @MainActor func onPost(_ n: Int) async {
        _ = nav.panels.closeSide()
        window.makeFirstResponder(nil)
        nav.closeRoutes()
        model.notice = nil
        // a profile or a card ↩ opened goes first: gg sent while the panels were still closing went nowhere, the pick stayed
        // on 1701, and j landed on 1702 (1018 [36256])
        await until(2) { nav.routes.isEmpty && nav.panels.count == 1 }
        for _ in 0..<3 {                                         // on the first post, checked, before stepping down
            nav.postsFocus = true
            await settle(0.5)
            await press("g", "g", window: window, gap: 0.2)
            if await pickedLink().hasSuffix("post=1700") { break }
            window.makeFirstResponder(nil)
            await settle(0.3)
        }
        for _ in 0..<n { await press("j", window: window, gap: 0.15) }
        await settle(0.3)
    }
    func said() -> String {
        "keys in \(nav.keysIn.map { "\($0)" } ?? "a panel"), side \(nav.panels.focusedSide.map { "\($0.root)" } ?? "none"), typing \(typing()), "
            + "routes \(nav.routes), said \(PostRing.said.suffix(4)), last key \(PostKeys.last.map { "\($0.thread) \($0.action)" } ?? "-"), "
            + "notice \(model.notice ?? "-")"
    }

    // 1. the panel keys go on past the leftmost panel: into the list, then the sidebar; and back into the panel (James, [23645])
    await onPost(3)
    await press("opt+cmd+left", window: window)
    await until(2) { nav.keysIn == .list }
    let toList = nav.keysIn == .list
    await press("opt+cmd+left", window: window)
    await until(2) { nav.keysIn == .sidebar }
    let toSidebar = nav.keysIn == .sidebar
    await press("opt+cmd+right", window: window)
    await until(2) { nav.keysIn == .list }
    let backToList = nav.keysIn == .list
    await press("opt+cmd+right", window: window)
    await until(2) { nav.keysIn == nil }
    await settle(0.4)
    PostKeys.last = nil
    await press("k", window: window)
    let inPosts = PostKeys.last?.thread == 170 && PostKeys.last?.action == "post.previous"
    check("navkeys: ⌥⌘← from a thread's posts, one panel open, moves the keys into the thread list, then the sidebar; ⌥⌘→ back to the list, then the panel's posts",
          toList && toSidebar && backToList && inPosts, "list \(toList), sidebar \(toSidebar), back \(backToList), posts \(inPosts); \(said())")
    await press("ctrl+w", "h", window: window)
    await until(2) { nav.keysIn == .list }
    let wToList = nav.keysIn == .list
    await press("ctrl+w", "l", window: window)
    await until(2) { nav.keysIn == nil }
    check("navkeys: ⌃W h and ⌃W l do the same", wToList && nav.keysIn == nil, "list \(wToList); \(said())")

    let left = nav.panels.focused
    nav.panels.split(.h)
    await settle(0.4)
    nav.show(thread: 102)
    await settle(1.2)
    let right = nav.panels.focused
    nav.postsFocus = true
    await settle(0.5)
    await press("opt+cmd+left", window: window)
    await until(2) { nav.panels.focused == left }
    let toLeft = nav.panels.focused == left && nav.keysIn == nil
    await press("opt+cmd+left", window: window)
    await until(2) { nav.keysIn == .list }
    let pastLeft = nav.keysIn == .list
    await press("opt+cmd+right", window: window)
    await until(2) { nav.keysIn == nil }
    let intoLeft = nav.keysIn == nil && nav.panels.focused == left
    check("navkeys: with two panels, ⌥⌘← from the right one goes to the left one, then past it into the list; ⌥⌘→ back into the left one",
          right != left && toLeft && pastLeft && intoLeft, "left \(toLeft), list \(pastLeft), back \(intoLeft); \(said())")
    if right != left { nav.panels.close(right) }
    if let main = nav.panels.tree.leaves.first(where: { $0.content == .thread(170) }) { nav.panels.focus(main.id) }
    await settle(0.6)

    // 2. Esc in the reply box: up to the posts with none picked (the one picked before isn't), the draft kept; k or ↑ then
    //    picks the newest; with the @ list showing, Esc closes it first
    @MainActor func escFromBox(then key: String) async -> (left: Bool, link: String) {
        await onPost(1)                                        // a post picked, so k from it would be 1700
        window.makeFirstResponder(nil)
        nav.replyFocus = true
        await until(2) { typing() }
        refill("")
        await type("draft")
        await press("escape", window: window)
        await settle(0.6)
        let left = !typing() && nav.keysIn == nil
        await press(key, window: window)
        return (left, await pickedLink())
    }
    let k = await escFromBox(then: "k"), up = await escFromBox(then: "up")
    window.makeFirstResponder(nil)
    nav.replyFocus = true
    await until(2) { typing() }
    let draft = textView(window)?.string ?? "-"
    await type(" @lo")                                       // someone else: the list leaves you out
    await press("escape", window: window)
    await settle(0.4)
    let stillTyping = typing()
    await press("escape", window: window)
    await settle(0.6)
    check("navkeys: Esc in the reply box goes up to the posts with none picked, the draft kept; k then picks the newest, and so does ↑",
          k.left && up.left && k.link.hasSuffix("post=1703") && up.link.hasSuffix("post=1703") && draft == "draft",
          "left \(k.left) \(up.left), k \(k.link), ↑ \(up.link), draft \(draft.debugDescription); \(said())")
    check("navkeys: with the @ list showing, Esc closes it first; Esc again leaves the box", stillTyping && !typing(), said())
    nav.replyFocus = true
    await until(2) { typing() }
    refill("")
    window.makeFirstResponder(nil)

    // 3. ↩ on a post with a side thread opens it beside the thread to read, its newest reply picked; ↩ there answers in its
    //    box (no side thread of a side thread); on a post with none, one starts, its box typing
    let side = SideRef(thread: 170, root: 1701)
    await onPost(1)
    await press("enter", window: window)
    await until(4) { nav.panels.focusedSide == side }
    await settle(0.8)
    let readLink = await pickedLink()
    let reading = nav.panels.focusedSide == side && !typing() && readLink.hasSuffix("post=1711")
    let panels = nav.panels.count
    await press("enter", window: window)
    await until(2) { typing() }
    let answers = typing() && nav.panels.focusedSide == side && nav.panels.count == panels
    check("navkeys: ↩ on a post with a side thread opens it beside the thread to read, its newest reply picked; ↩ on that reply answers it in the side thread's box",
          reading && answers, "picked \(readLink), reading \(reading), answers \(answers); \(said())")
    await press("escape", window: window)
    await settle(0.6)
    await press("k", window: window)
    let sideUp = await pickedLink()
    check("navkeys: Esc in a side thread's reply box goes up to its posts, k the newest", !typing() && sideUp.hasSuffix("post=1711"),
          "picked \(sideUp); \(said())")
    await onPost(3)
    await press("enter", window: window)
    await until(4) { nav.panels.focusedSide == SideRef(thread: 170, root: 1703) && typing() }
    check("navkeys: ↩ on a post with no side thread starts one, its reply box typing",
          nav.panels.focusedSide == SideRef(thread: 170, root: 1703) && typing(), said())
    window.makeFirstResponder(nil)

    // 4. ⇧↩ on a post quotes it in the thread itself
    await onPost(2)
    await press("shift+enter", window: window)
    await until(2) { typing() }
    refill("")
    await type("quoted")
    await press("enter", window: window)
    await until(5) { bodies.withLock { $0.contains { $0.contains("quoted") } } }
    let quote = bodies.withLock { $0.first { $0.contains("quoted") } } ?? ""
    check("navkeys: ⇧↩ on a post answers it in the thread itself, its quote over the reply box",
          quote.contains(#""replyTo":{"id":"post_1702"}"#) && !quote.contains("sideOf"), "body \(quote); \(said())")
    window.makeFirstResponder(nil)

    // 5. h/l ring the post's items: its face, its chips (the task, the page), then what its words name, round to the face; ↩
    //    opens the ringed one as a click does; Esc lets it go, and ↩ is the post's again
    let frames = NavFrames()
    await onPost(1)
    await settle(0.6)
    frames.start(window, "navkeys-ring")
    PostRing.said = []
    for _ in 0..<6 { await press("l", window: window, gap: 0.8) }
    await press("h", window: window, gap: 0.8)
    let rung = PostRing.said
    check("navkeys: l rings a post's items one at a time, saying each: its author's face, its task's and page's chips, then the mention and the link in its words, round to the face; h goes back",
          rung == ["Loupe's profile, 1 of 5", "Task PFE-12, In progress: Ship the relay, 2 of 5", "Link: example.org/docs/setup, 3 of 5",
                   "@james, 4 of 5", "the sheet, 5 of 5", "Loupe's profile, 1 of 5", "the sheet, 5 of 5"], "said \(rung)")
    await press("h", window: window, gap: 0.8)                 // @james
    await press("enter", window: window)
    await until(3) { nav.lastRoute == .profile("james") }
    await settle(0.8)
    frames.stop()
    let profile = nav.lastRoute == .profile("james")
    await onPost(1)
    await press("l", "l", window: window, gap: 0.4)
    await press("enter", window: window)
    await until(3) { nav.lastRoute == .item("PFE-12") }
    let card = nav.lastRoute == .item("PFE-12")
    check("navkeys: ↩ opens the ringed item as a click does: @james's profile, PFE-12's card", profile && card,
          "profile \(profile), card \(card); \(said())")
    nav.cardKeys = false
    await onPost(1)
    await press("l", window: window, gap: 0.4)
    PostRing.said = []
    await press("escape", window: window, gap: 0.4)
    let backToPost = PostRing.said == ["Back to the post"] && !typing()
    await press("enter", window: window)
    await until(4) { nav.panels.focusedSide == side }
    check("navkeys: Esc lets the ring go, back to the post, and ↩ is the post's again (its side thread)",
          backToPost && nav.panels.focusedSide == side, said())

    // 6. in a side thread, the same: on its newest reply (James's), l its face, then the mention in its words; ↩ opens it
    await settle(0.8)
    PostRing.said = []
    await press("l", "l", window: window, gap: 0.5)
    let sideRung = PostRing.said
    await press("enter", window: window)
    await until(3) { nav.lastRoute == .profile("loupe") }
    check("navkeys: in a side thread the same: l rings a reply's face, then the mention in its words; ↩ opens it",
          sideRung == ["James Briggs's profile, 1 of 2", "@loupe, 2 of 2"] && nav.lastRoute == .profile("loupe"),
          "said \(sideRung); \(said())")

    nav.closeRoutes()
    _ = nav.panels.closeSide()
    PostKeys.noting = false
    model.notice = nil
    nav.sidebar = sidebarBefore
    nav.show(thread: 100)
    Directory.shared.learn(members: model.members)                // as the sets after this one had it
    window.makeFirstResponder(nil)
    await settle(0.6)
}

/// With KEYS_SMOKE_SHOTS set, the window's frames about ten a second between start and stop, as <name>-0001.jpg …, for a
/// recording (ffmpeg -framerate 10 -i <name>-%04d.jpg).
@MainActor final class NavFrames {
    private var task: Task<Void, Never>?

    func start(_ window: NSWindow, _ name: String) {
        guard let shots = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] else { return }
        task = Task { @MainActor in
            var n = 0
            while !Task.isCancelled {
                n += 1
                let url = URL(fileURLWithPath: shots).appendingPathComponent(String(format: "%@-%04d.jpg", name, n))
                if let image = capture(window), let dest = CGImageDestinationCreateWithURL(url as CFURL, "public.jpeg" as CFString, 1, nil) {
                    CGImageDestinationAddImage(dest, image, [kCGImageDestinationLossyCompressionQuality: 0.9] as CFDictionary)
                    CGImageDestinationFinalize(dest)
                }
                try? await Task.sleep(for: .milliseconds(100))
            }
        }
    }

    func stop() {
        task?.cancel()
        task = nil
    }
}
