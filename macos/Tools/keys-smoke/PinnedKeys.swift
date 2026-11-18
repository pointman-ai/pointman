import AppKit
import SwiftUI

// Pinned posts and side threads on the Mac (MB-624; James, thread 649 [19387]: "it retains a different message color in
// chats, and is added to ... a new "Pinned" panel"). On a selected post ⇧P pins it at once (its tint's edge on its
// leading side, Undo in the toast) and then core; ⇧P again unpins it; Undo puts it back, core told after the pin;
// ⌥⇧P pins a side thread's root with its side thread, and says what to press on a post that isn't one. A post's
// right-click has Pin, then Unpin. The Pinned panel lists core's pins newest first; J/K move, Return opens a pin (a
// side pin's side thread beside its thread), ⌫ unpins the selected one, the selection on to the next; pin.added and
// pin.removed from another device show in it at once. A core of its own: thread 7600 of 10 posts, 7605 with a side
// thread. Its strip and its drag label say Pinned (MB-654). `KEYS_SMOKE_ONLY=pinned` runs just these; with KEYS_SMOKE_SHOTS
// set, mac-pinned-thread, mac-pinned-panel, mac-pinned-moving and mac-pinned-undo, by day and by night.

/// The stand-in core's pins, on the typed calls, and each act asked of it
/// ("POST /v1/workspaces/ws_1/posts/post_7603:pin {"side":false}", "POST …/posts/post_7603:unpin").
enum PinnedCore {
    static let acts = Locked<[String]>([])
    /// post → side, newest pin last
    static let pins = Locked<[(post: Int, side: Bool)]>([])

    /// One of core's pins (PostPin): its author James for an even post, Configurate for an odd one.
    static func pin(_ post: Int, side: Bool, minute: Int = 40) -> [String: Any] {
        var p: [String: Any] = ["post": TypedJSON.id("post", post), "thread": TypedJSON.id("thr", 7600), "channel": TypedJSON.id("ch", 3),
                                "pinnedAt": "2026-10-24T06:\(String(format: "%02d", minute)):00Z",
                                "author": TypedJSON.id("mem", post % 2 == 0 ? 9 : 5), "excerpt": PinnedCore.text(post)]
        if side { p["side"] = true }
        return p
    }

    /// what the answers link: James and Configurate, thread 7600 "Pins" in #c3
    static let linked: [String: Any] = ["members": [TypedJSON.james, TypedJSON.configurate],
                                        "threads": [TypedJSON.threadSummary(7600, channel: 3, title: "Pins")],
                                        "channels": [["id": "ch_\(3)", "name": "c3", "kind": "KIND_CHANNEL"]]]

    static func text(_ id: Int) -> String { id >= 7700 ? "Reply \(id) in the side thread." : "Post \(id) of the pinned thread." }
}

@MainActor func pinnedChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("pinned: an API", false); return }
    PinnedCore.acts.withLock { $0 = [] }
    PinnedCore.pins.withLock { $0 = [] }
    @Sendable func at(_ id: Int) -> String {
        ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: 1_792_400_000 + Double(id % 1000) * 60))
    }
    // the typed calls' answers: posts by their ids (a side thread's replies answering its root), the root's side thread
    // in its activity, the people and the thread in Linked
    @Sendable func post(_ id: Int) -> [String: Any] {
        TypedJSON.post(id, thread: 7600, by: id % 2 == 0 ? 9 : 5, PinnedCore.text(id), at: at(id), sideOf: id >= 7700 ? 7605 : nil)
    }
    let rootSide = TypedJSON.side(of: 7605, count: 2, lastAt: at(7701), last: 7701, people: [5])
    @Sendable func json(_ value: Any) -> Data { TypedJSON.data(value) }
    let head: [String: Any] = ["thread": ["id": "thr_\(7600)", "channel": TypedJSON.id("ch", 3), "title": "Pins",
                                          "createdAt": at(7600), "replies": 9, "lastPostAt": at(7609), "startedBy": TypedJSON.id("mem", 9)],
                               "posts": (7600...7609).map(post), "activity": [rootSide], "linked": PinnedCore.linked]
    BoardV1.answer(api, with: SideLongStub(delay: .zero, sent: Locked([])) { method, path, body in
        if path.hasSuffix("/me") { return (200, json(TypedJSON.me)) }
        if method == "POST", path.contains("/posts/post_"), let verb = path.split(separator: ":").last, verb == "pin" || verb == "unpin" {
            let post = Int(path.split(separator: ":").first?.split(separator: "_").last ?? "") ?? 0
            let side = body?["side"] as? Bool ?? false
            PinnedCore.acts.withLock { $0.append(verb == "pin" ? "POST \(path) {\"side\":\(side)}" : "POST \(path)") }
            if verb == "unpin" {
                let had = PinnedCore.pins.withLock { pins in
                    defer { pins.removeAll { $0.post == post } }
                    return pins.contains { $0.post == post }
                }
                return had ? (200, json([String: Any]())) : (404, Data(#"{"error": {"code": "not_found", "message": "no such pin of yours"}}"#.utf8))
            }
            PinnedCore.pins.withLock { pins in
                if let i = pins.firstIndex(where: { $0.post == post }) { pins[i].side = side } else { pins.append((post, side)) }
            }
            return (200, json(["pin": PinnedCore.pin(post, side: side), "linked": PinnedCore.linked]))
        }
        if method == "GET", path.split(separator: "?").first.map(String.init) == TypedJSON.path("/pins") {   // ListPostPins
            let items = PinnedCore.pins.withLock { $0 }.enumerated().reversed()
                .map { PinnedCore.pin($0.element.post, side: $0.element.side, minute: 10 + $0.offset) }
            return (200, json(["postPins": Array(items), "linked": PinnedCore.linked]))
        }
        if method == "GET", path.contains("/posts?"), path.contains("thread=thr_7600"), path.contains("side_of=post_7605") {
            return (200, json(["posts": [post(7605), post(7700), post(7701)], "activity": [rootSide], "linked": PinnedCore.linked]))
        }
        if method == "GET", path.contains("/posts?"), path.contains("thread=thr_7600") { return (200, json([String: Any]())) }   // nothing newer
        if method == "GET", path.contains("/threads/thr_7600/") { return (200, json([String: Any]())) }   // its files, pins, watches: none
        if method == "GET", path.contains("/threads/thr_7600") { return (200, json(head)) }
        if method == "GET", path.contains("/follows") { return (200, json([String: Any]())) }
        if method == "PATCH", path.hasSuffix("/readState") { return (200, json([String: Any]())) }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
    _ = try? await model.workspaceID(BoardV1(api))
    nav.placeOf = { [weak model] in await model?.place(of: $0, thread: $1) }      // as the app's window sets it
    model.threadCache[7600] = nil
    model.pins.forget()
    model.pins.undoFor = .seconds(4)

    // one panel, on the pinned thread
    if nav.panels.zoomed != nil { nav.panels.toggleZoom() }
    if let main = nav.panels.tree.leaves.first(where: { $0.content?.isMainThread == true }) { nav.panels.focus(main.id) }
    for p in nav.panels.tree.leaves where p.id != nav.panels.focused { nav.panels.close(p.id) }
    window.makeFirstResponder(nil)
    await settle(0.5)

    func acts() -> [String] { PinnedCore.acts.withLock { $0 } }
    @MainActor func field(_ text: String) -> NSTextField? { selectableTexts(window.contentView!).first { $0.stringValue.contains(text) } }
    @MainActor func until(_ seconds: Double, _ ok: () -> Bool) async {
        for _ in 0..<Int(seconds / 0.2) where !ok() { await settle(0.2) }
    }
    /// how far apart two posts' leading edges are (0 to 3): a pin's edge on one and not the other, over 0.3
    @MainActor func apart(_ a: String, _ b: String) -> Double? {
        guard let x = leadingEdge(a, window), let y = leadingEdge(b, window) else { return nil }
        return abs(x.r - y.r) + abs(x.g - y.g) + abs(x.b - y.b)
    }
    @MainActor func says(_ v: Double?) -> String { v.map { String(format: "%.2f", $0) } ?? "-" }
    func kind(_ post: Int) -> String { model.pins.mark(post).map { $0.kind?.rawValue ?? "unpinned" } ?? "-" }
    func said() -> String {
        "acts \(acts()), marks 7603 \(kind(7603)) 7605 \(kind(7605)), undo \(model.pins.undo?.said ?? "-"), list \(model.pins.list?.map(\.post) ?? []), notice \(model.notice ?? "-")"
    }
    /// the posts' keys, on post `id` (gg, then J down to it)
    @MainActor func select(_ id: Int) async {
        nav.postsFocus = true
        await settle(0.4)
        await press("g", "g", window: window, gap: 0.2)
        for _ in 0..<(id - 7600) { await press("j", window: window, gap: 0.15) }
        await settle(0.3)
    }

    nav.show(thread: 7600)
    await until(6) { field("Post 7609 of") != nil }
    await settle(1.2)

    // 1. ⇧P on a selected post: tinted at once with Undo, then core's PinPost {side: false}; its edge, once the selection's
    //    moved on, apart from an unpinned one's
    await select(7603)
    await press("shift+p", window: window, gap: 0.3)
    let atOnce = kind(7603) == "post" && model.pins.undo?.said == "Pinned"
    await until(3) { acts().count == 1 }
    await press("j", window: window, gap: 0.4)                      // the selection's bar off it
    await settle(0.6)
    let edge = apart("Post 7603 of", "Post 7602 of")
    check("pinned: ⇧P on a selected post pins it at once, its edge tinted, with Undo, then PinPost {side: false}",
          atOnce && acts() == [#"POST \#(TypedJSON.path("/posts/post_7603:pin")) {"side":false}"#] && (edge ?? 0) > 0.3,
          "\(said()), edge apart \(says(edge))")
    await shots("pinned-thread", window)

    // 2. ⇧P again: unpinned, UnpinPost; its edge back as its neighbour's
    await press("k", window: window, gap: 0.3)
    await press("shift+p", window: window, gap: 0.3)
    await until(3) { acts().count == 2 }
    await press("j", window: window, gap: 0.4)
    await settle(0.6)
    let after = apart("Post 7603 of", "Post 7602 of")
    check("pinned: ⇧P on a pinned post unpins it: UnpinPost, and its edge is its neighbour's again",
          kind(7603) == "unpinned" && acts().last == "POST \(TypedJSON.path("/posts/post_7603:unpin"))" && (after ?? 1) < 0.1,
          "\(said()), edge apart \(says(after))")

    // 3. Undo in the toast: back as it was, core told after the pin (PinPost, then UnpinPost)
    await press("k", window: window, gap: 0.3)
    await press("shift+p", window: window, gap: 0.3)
    await projectShoot("pinned-undo", window)
    if let u = model.pins.undo { model.undoPin(u) }
    await until(3) { acts().count == 4 }
    check("pinned: Undo unpins it again at once, and core hears the pin first, then the unpin",
          kind(7603) == "unpinned" && Array(acts().suffix(2)) == [#"POST \#(TypedJSON.path("/posts/post_7603:pin")) {"side":false}"#,
                                                                  "POST \(TypedJSON.path("/posts/post_7603:unpin"))"]
          && model.pins.undo == nil, said())

    // 4. ⌥⇧P: a post with no side thread says what to press; the side thread's root pins with it
    await press("opt+shift+p", window: window, gap: 0.4)
    let told = model.notice?.hasPrefix("Only a side thread's first post pins with it") == true && acts().count == 4
    await select(7605)
    await press("opt+shift+p", window: window, gap: 0.3)
    await until(3) { acts().count == 5 }
    check("pinned: ⌥⇧P pins a side thread's root with its side thread, and on another post says what to press",
          told && kind(7605) == "side" && acts().last == #"POST \#(TypedJSON.path("/posts/post_7605:pin")) {"side":true}"#
          && model.pins.undo?.said == "Pinned with its side thread", said())

    // 5. a post's right-click: Unpin on the pinned root, Pin on another
    let rootMenu = await rightClickPost("Post 7605 of", window: window)
    let otherMenu = await rightClickPost("Post 7602 of", window: window)
    check("pinned: a post's right-click has Unpin when it's pinned, Pin and no side-thread pin on one without a side thread",
          rootMenu.contains("Unpin") && !rootMenu.contains("Pin") && otherMenu.contains("Pin") && !otherMenu.contains("Unpin")
          && !otherMenu.contains("Pin with Side Thread"),
          "root's \(rootMenu), another's \(otherMenu)")

    // 6. the Pinned panel: core's pins, newest first; J and Return open the side pin's side thread beside its thread
    await press("j", window: window, gap: 0.2)
    await press("shift+p", window: window, gap: 0.3)              // 7606 pinned too: two in the list, 7606 the newest
    await until(3) { acts().count == 6 }
    window.makeFirstResponder(nil)
    nav.openList(.pinned)
    await until(6) { model.pins.list?.map(\.post) == [7606, 7605] && nav.panels.focusedPanel?.content?.shownList == .pinned }
    await settle(1.2)
    let rows = model.pins.list?.map(\.post) ?? []
    await shots("pinned-panel", window)

    // 6b. its strip and its drag label say Pinned, not Inbox (MB-654), the window's title as it was: held by its strip
    // over the thread's left half, the bar shown
    let pinnedPanel = nav.panels.focused, configBefore = model.config
    model.config = AppConfig(values: [AppConfig.barKey: .string("always")])
    await settle(0.8)
    let pinnedContent = nav.panels.tree.panel(pinnedPanel)?.content
    var lit: PanelDirection?
    if let from = nav.panels.moving.frames[pinnedPanel],
       let other = nav.panels.tree.leaves.first(where: { $0.id != pinnedPanel && $0.content?.kind == .thread }),
       let to = nav.panels.moving.frames[other.id] {
        let start = CGPoint(x: from.minX + 60, y: from.minY + 12), end = CGPoint(x: to.minX + to.width * 0.25, y: to.midY)
        for step in 0...12 {
            let t = CGFloat(step) / 12
            nav.panels.moving.drag(pinnedPanel, from: start, to: CGPoint(x: start.x + (end.x - start.x) * t, y: start.y + (end.y - start.y) * t))
            await settle(0.016)
        }
        await settle(0.4)
        lit = nav.panels.moving.landing?.side
        await shots("pinned-moving", window)
        nav.panels.moving.cancel()
        nav.panels.moving.end()
    }
    model.config = configBefore
    await settle(0.6)
    check("pinned: the Pinned panel's strip and its drag label say Pinned, not Inbox (MB-654), the window's title as it was",
          PanelTitles.label(pinnedContent, model: model) == "Pinned" && PanelTitles.title(pinnedContent, model: model) == "Inbox" && lit == .left,
          "label \(PanelTitles.label(pinnedContent, model: model)), window's \(PanelTitles.title(pinnedContent, model: model)), held over \(lit.map { "\($0)" } ?? "nothing")")
    nav.panels.focus(pinnedPanel)
    nav.enterPanel()                                                // its list has the keys again, as openList left it
    await settle(0.6)
    await press("j", window: window, gap: 0.3)
    await press("enter", window: window, gap: 0.3)
    await until(6) { nav.panels.focusedSide == SideRef(thread: 7600, root: 7605) }
    check("pinned: the Pinned panel lists your pins newest first; J and Return open a side pin's side thread beside its thread",
          rows == [7606, 7605] && nav.panels.focusedSide == SideRef(thread: 7600, root: 7605),
          "rows \(rows), side \(String(describing: nav.panels.focusedSide)), panels \(nav.panels.tree.leaves.map { $0.content?.label ?? "-" })")

    // 7. ⌫ in Pinned unpins the selected one, the selection on to the next
    window.makeFirstResponder(nil)
    nav.openList(.pinned)
    await settle(1.0)
    await press("k", window: window, gap: 0.3)                     // the newest, 7606
    await press("delete", window: window, gap: 0.3)
    await until(3) { acts().count == 7 }
    check("pinned: ⌫ in Pinned unpins the selected one at once, then UnpinPost",
          model.pins.list?.map(\.post) == [7605] && acts().last == "POST \(TypedJSON.path("/posts/post_7606:unpin"))", said())

    // 8. another device's pin.added and pin.removed: in the list at once, and out
    func event(_ type: String, _ post: Int) -> BoardEvent {
        var payload: [String: Any] = ["post": TypedJSON.id("post", post)]
        if type == "pin.added" { payload["pin"] = PinnedCore.pin(post, side: false, minute: 55) }
        guard let e = TypedJSON.event("ev_\(post)", type, payload, channel: 3, thread: 7600, linked: PinnedCore.linked) else {
            stop("pinned: an event wouldn't decode")
        }
        return e
    }
    model.apply([event("pin.added", 7608)])
    await settle(0.6)
    let added = model.pins.list?.map(\.post) ?? []
    model.apply([event("pin.removed", 7605)])
    await settle(0.6)
    check("pinned: pin.added and pin.removed from another device show in Pinned at once",
          added == [7608, 7605] && model.pins.list?.map(\.post) == [7608] && kind(7605) == "unpinned" && acts().count == 7,
          "after pin.added \(added), \(said())")
    model.pins.undoFor = .seconds(5)
    window.makeFirstResponder(nil)
}

/// What the menu observer sees while it tracks (its closure is @Sendable: no captured vars).
@MainActor private final class PinnedSeenMenu { var menu: NSMenu?; var ended = false }

/// A right-click on the post whose text has `text`: its menu's items, read while it tracks and closed at once. It returns once the
/// menu has stopped tracking (3 s at most): a right-click sent while the last menu is still closing starts tracking nothing.
@MainActor func rightClickPost(_ text: String, window: NSWindow) async -> [String] {
    guard let f = selectableTexts(window.contentView!).first(where: { $0.stringValue.contains(text) }) else { return ["no post"] }
    let at = f.convert(NSPoint(x: f.bounds.minX + 20, y: f.bounds.midY), to: nil)
    let seen = PinnedSeenMenu()
    let began = NotificationCenter.default.addObserver(forName: NSMenu.didBeginTrackingNotification, object: nil, queue: nil) { note in
        MainActor.assumeIsolated {
            guard seen.menu == nil, let menu = note.object as? NSMenu, menu.supermenu == nil else { return }
            seen.menu = menu
            RunLoop.main.add(Timer(timeInterval: 0.4, repeats: false) { _ in MainActor.assumeIsolated { menu.cancelTracking() } },
                             forMode: .eventTracking)
        }
    }
    let ended = NotificationCenter.default.addObserver(forName: NSMenu.didEndTrackingNotification, object: nil, queue: nil) { note in
        MainActor.assumeIsolated { if let menu = note.object as? NSMenu, menu === seen.menu { seen.ended = true } }
    }
    defer {
        NotificationCenter.default.removeObserver(began)
        NotificationCenter.default.removeObserver(ended)
    }
    for type in [NSEvent.EventType.rightMouseDown, .rightMouseUp] {
        if let e = NSEvent.mouseEvent(with: type, location: at, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                      windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1) {
            NSApp.postEvent(e, atStart: false)
        }
    }
    for _ in 0..<20 where seen.menu == nil { await settle(0.15) }
    await settle(0.6)
    for _ in 0..<20 where seen.menu != nil && !seen.ended { await settle(0.15) }
    return (seen.menu?.items ?? []).filter { !$0.isSeparatorItem }.map(\.title)
}
