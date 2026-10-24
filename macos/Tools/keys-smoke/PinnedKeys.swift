import AppKit
import SwiftUI

// Pinned posts and side threads on the Mac (MB-624; James, thread 649 [19387]: "it retains a different message color in
// chats, and is added to ... a new "Pinned" panel"). On a selected post ⇧P pins it at once (its tint's edge on its
// leading side, Undo in the toast) and then core; ⇧P again unpins it; Undo puts it back, core told after the pin;
// ⌥⇧P pins a side thread's root with its side thread, and says what to press on a post that isn't one. A post's
// right-click has Pin, then Unpin. The Pinned panel lists core's pins newest first; J/K move, Return opens a pin (a
// side pin's side thread beside its thread), ⌫ unpins the selected one, the selection on to the next; pin.added and
// pin.removed from another device show in it at once. A core of its own: thread 7600 of 10 posts, 7605 with a side
// thread. `KEYS_SMOKE_ONLY=pinned` runs just these; with KEYS_SMOKE_SHOTS set, mac-pinned-thread, mac-pinned-panel and
// mac-pinned-undo, by day and by night.

/// The stand-in core's pins, and each act asked of it ("PUT /v1/workspaces/ws_1/pins/post_7603 {"side":false}").
enum PinnedCore {
    static let acts = Locked<[String]>([])
    /// post → side, newest pin last
    static let pins = Locked<[(post: Int, side: Bool)]>([])

    static func pin(_ post: Int, side: Bool, minute: Int = 40) -> String {
        func ref(_ kind: String, _ id: String, _ label: String, _ url: String) -> String {
            #"{"kind": "\#(kind)", "id": "\#(id)", "label": "\#(label)", "url": "\#(url)", "state": "open"}"#
        }
        let by = post % 2 == 0 ? ref("person", "mem_9", "@james", "pointman://member/james") : ref("agent", "mem_5", "@configurate", "pointman://member/configurate")
        return #"{"post": \#(ref("post", "post_\(post)", "[\(post)] in Pins", "pointman://thread/7600?post=\(post)")), "thread": \#(ref("thread", "thr_7600", "Pins", "pointman://thread/7600")), "channel": \#(ref("channel", "ch_3", "#c3", "pointman://channel/3")), "side": \#(side), "pinned_at": "2026-10-24T06:\#(String(format: "%02d", minute)):00Z", "author": \#(by), "excerpt": "\#(PinnedCore.text(post))"}"#
    }

    static func text(_ id: Int) -> String { id >= 7700 ? "Reply \(id) in the side thread." : "Post \(id) of the pinned thread." }
}

@MainActor func pinnedChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("pinned: an API", false); return }
    PinnedCore.acts.withLock { $0 = [] }
    PinnedCore.pins.withLock { $0 = [] }
    @Sendable func at(_ id: Int) -> String {
        ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: 1_792_400_000 + Double(id % 1000) * 60))
    }
    @Sendable func postOut(_ id: Int) -> String {
        let side = id >= 7700 ? 7605 : nil
        let by = id % 2 == 0 ? #"{"id": "mem_9", "handle": "james", "name": "James Briggs", "kind": "human"}"#
            : #"{"id": "mem_5", "handle": "configurate", "name": "Configurate", "kind": "agent"}"#
        var extra = side.map { #", "side_of": "post_\#($0)", "reply_to": "post_\#($0)""# } ?? ""
        if id == 7605 { extra = #", "side": {"count": 2, "last_at": "\#(at(7701))", "last_id": "post_7701", "people": ["configurate"], "unread": 0}"# }
        return #"{"id": "post_\#(id)", "thread": "thr_7600", "channel": "ch_3", "author": \#(by), "text": "\#(PinnedCore.text(id))", "created_at": "\#(at(id))"\#(extra)}"#
    }
    let head = #"{"id": "thr_7600", "channel": "ch_3", "title": "Pins", "created_at": "\#(at(7600))", "replies": 9, "unread": 0, "last_post_at": "\#(at(7609))", "posts": [\#((7600...7609).map(postOut).joined(separator: ", "))]}"#
    BoardV1.answer(api, with: SideLongStub(delay: .zero, sent: Locked([])) { method, path, body in
        if path.hasSuffix("/me") {
            return (200, Data(#"{"id": "mem_9", "handle": "james", "name": "James", "kind": "human", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#.utf8))
        }
        if path.contains("/pins/post_") {
            let post = Int(path.split(separator: "_").last ?? "") ?? 0
            let side = body?["side"] as? Bool ?? false
            PinnedCore.acts.withLock { $0.append(method == "PUT" ? "PUT \(path) {\"side\":\(side)}" : "\(method) \(path)") }
            if method == "DELETE" {
                let had = PinnedCore.pins.withLock { pins in
                    defer { pins.removeAll { $0.post == post } }
                    return pins.contains { $0.post == post }
                }
                return had ? (204, Data()) : (404, Data(#"{"error": {"code": "not_found", "message": "no such pin of yours"}}"#.utf8))
            }
            PinnedCore.pins.withLock { pins in
                if let i = pins.firstIndex(where: { $0.post == post }) { pins[i].side = side } else { pins.append((post, side)) }
            }
            return (200, Data(PinnedCore.pin(post, side: side).utf8))
        }
        if method == "GET", path.contains("/pins") {
            let items = PinnedCore.pins.withLock { $0 }.enumerated().reversed()
                .map { PinnedCore.pin($0.element.post, side: $0.element.side, minute: 10 + $0.offset) }
            return (200, Data(#"{"items": [\#(items.joined(separator: ", "))], "next": null}"#.utf8))
        }
        if method == "GET", path.contains("/threads/thr_7600/posts"), path.contains("side_of=post_7605") {
            return (200, Data(#"{"items": [\#(postOut(7605)), \#(postOut(7700)), \#(postOut(7701))]}"#.utf8))
        }
        if method == "GET", path.contains("/threads/thr_7600/posts") { return (200, Data(#"{"items": []}"#.utf8)) }
        if method == "GET", path.contains("/threads/thr_7600") { return (200, Data(head.utf8)) }
        if method == "GET", path.contains("/follows") { return (200, Data("[]".utf8)) }
        if method == "POST", path.hasSuffix("/read") { return (204, Data()) }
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

    // 1. ⇧P on a selected post: tinted at once with Undo, then core's PUT {side: false}; its edge, once the selection's
    //    moved on, apart from an unpinned one's
    await select(7603)
    await press("shift+p", window: window, gap: 0.3)
    let atOnce = kind(7603) == "post" && model.pins.undo?.said == "Pinned"
    await until(3) { acts().count == 1 }
    await press("j", window: window, gap: 0.4)                      // the selection's bar off it
    await settle(0.6)
    let edge = apart("Post 7603 of", "Post 7602 of")
    check("pinned: ⇧P on a selected post pins it at once, its edge tinted, with Undo, then PUT {side: false}",
          atOnce && acts() == [#"PUT /v1/workspaces/ws_1/pins/post_7603 {"side":false}"#] && (edge ?? 0) > 0.3,
          "\(said()), edge apart \(says(edge))")
    await shots("pinned-thread", window)

    // 2. ⇧P again: unpinned, DELETE; its edge back as its neighbour's
    await press("k", window: window, gap: 0.3)
    await press("shift+p", window: window, gap: 0.3)
    await until(3) { acts().count == 2 }
    await press("j", window: window, gap: 0.4)
    await settle(0.6)
    let after = apart("Post 7603 of", "Post 7602 of")
    check("pinned: ⇧P on a pinned post unpins it: DELETE, and its edge is its neighbour's again",
          kind(7603) == "unpinned" && acts().last == "DELETE /v1/workspaces/ws_1/pins/post_7603" && (after ?? 1) < 0.1,
          "\(said()), edge apart \(says(after))")

    // 3. Undo in the toast: back as it was, core told after the pin (PUT, then DELETE)
    await press("k", window: window, gap: 0.3)
    await press("shift+p", window: window, gap: 0.3)
    await projectShoot("pinned-undo", window)
    if let u = model.pins.undo { model.undoPin(u) }
    await until(3) { acts().count == 4 }
    check("pinned: Undo unpins it again at once, and core hears the pin first, then the unpin",
          kind(7603) == "unpinned" && Array(acts().suffix(2)) == [#"PUT /v1/workspaces/ws_1/pins/post_7603 {"side":false}"#,
                                                                  "DELETE /v1/workspaces/ws_1/pins/post_7603"]
          && model.pins.undo == nil, said())

    // 4. ⌥⇧P: a post with no side thread says what to press; the side thread's root pins with it
    await press("opt+shift+p", window: window, gap: 0.4)
    let told = model.notice?.hasPrefix("Only a side thread's first post pins with it") == true && acts().count == 4
    await select(7605)
    await press("opt+shift+p", window: window, gap: 0.3)
    await until(3) { acts().count == 5 }
    check("pinned: ⌥⇧P pins a side thread's root with its side thread, and on another post says what to press",
          told && kind(7605) == "side" && acts().last == #"PUT /v1/workspaces/ws_1/pins/post_7605 {"side":true}"#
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
    check("pinned: ⌫ in Pinned unpins the selected one at once, then DELETE",
          model.pins.list?.map(\.post) == [7605] && acts().last == "DELETE /v1/workspaces/ws_1/pins/post_7606", said())

    // 8. another device's pin.added and pin.removed: in the list at once, and out
    func event(_ type: String, _ post: Int) -> BoardV1.Event {
        var e: [String: Any] = ["type": type, "at": "2026-10-24T06:50:00Z", "cursor": "ev_\(post)", "workspace": "ws_1",
                                "post_id": "post_\(post)", "thread": "thr_7600"]
        if type == "pin.added" { e["pin"] = (try? JSONSerialization.jsonObject(with: Data(PinnedCore.pin(post, side: false, minute: 55).utf8))) ?? [String: Any]() }
        guard let data = try? JSONSerialization.data(withJSONObject: e),
              let decoded = try? JSONDecoder().decode(BoardV1.Event.self, from: data) else { stop("pinned: an event wouldn't decode") }
        return decoded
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
@MainActor private final class PinnedSeenMenu { var menu: NSMenu? }

/// A right-click on the post whose text has `text`: its menu's items, read while it tracks and closed at once.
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
    defer { NotificationCenter.default.removeObserver(began) }
    for type in [NSEvent.EventType.rightMouseDown, .rightMouseUp] {
        if let e = NSEvent.mouseEvent(with: type, location: at, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                      windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1) {
            NSApp.postEvent(e, atStart: false)
        }
    }
    for _ in 0..<20 where seen.menu == nil { await settle(0.15) }
    await settle(0.6)
    return (seen.menu?.items ?? []).filter { !$0.isSeparatorItem }.map(\.title)
}
