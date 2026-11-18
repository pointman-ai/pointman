import AppKit
import SwiftUI

// Link to Task… on a post, on the Mac (MB-536; James, thread 2141 [15655]): on a selected post ⇧T asks which task (core's
// suggestions with why; Esc backs out and links nothing); typing "rel" searches the board's tasks (debounced) under the suggestions
// that match, and Return links the first: one LinkPost, the post's chip shows at once and the notice says so. The post's
// menu then has Link to Task… and Unlink MB-1, and Unlink takes it off (one UnlinkPost); a post whose words name a task has
// no Unlink for it. A stand-in core of its own: thread 7800 of 4 posts. `KEYS_SMOKE_ONLY=linktask` runs just these; with
// KEYS_SMOKE_SHOTS set, linktask-picker and linktask-search, by day and by night.

/// The stand-in core's links, on the typed calls, and each call asked of it ("POST /v1/workspaces/ws_1/posts/post_7801:link
/// {"post":{"id":"post_7801"},"task":{"name":"MB-1"}}", "POST …/tasks:suggest {…}", "POST …/posts:search {…}").
enum LinkTaskCore {
    static let acts = Locked<[String]>([])
    /// post → the tasks it was given, by ref
    static let given = Locked<[Int: [String]]>([:])
    static let titles = ["MB-1": "Ship the relay", "MB-2": "Watch the relay", "MB-3": "Relay logs", "MB-4": "Relay costs on the dashboard"]

    static func summary(_ ref: String) -> [String: Any] {
        let n = Int(ref.dropFirst(3)) ?? 0
        return ["id": "task_\(n)", "ref": ref, "title": titles[ref] ?? "", "state": TypedJSON.state("Todo", "todo")]
    }

    static var linked: [String: Any] {
        ["members": [TypedJSON.james], "threads": [TypedJSON.threadSummary(7800, channel: 3, title: "Links")],
         "channels": [["id": "ch_\(3)", "name": "c3", "kind": "KIND_CHANNEL"]], "tasks": titles.keys.sorted().map(summary)]
    }

    static func text(_ id: Int) -> String { id == 7802 ? "Waiting on MB-2 for this." : "Post \(id) about the relay." }

    @Sendable static func post(_ id: Int) -> [String: Any] {
        let at = ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: 1_792_500_000 + Double(id % 1000) * 60))
        let named = id == 7802 ? ["MB-2"] : id == 7803 ? ["MB-3"] : id == 7804 ? ["MB-4"] : []
        let refs = (given.withLock { $0[id] } ?? []) + named
        var extra: [String: Any] = refs.isEmpty ? [:] : ["tasks": refs.map { ["id": "task_\($0.dropFirst(3))"] }]
        // the words that name a task further in: a second text block (7803), or after a heading that comes first (7804)
        if id == 7803 { extra["blocks"] = [["id": "block_\(id * 100 + 1)", "text": ["markdown": "Done."]], ["id": "block_\(id * 100 + 2)", "text": ["markdown": "MB-3 is live"]]] }
        if id == 7804 {
            extra["blocks"] = [["id": "block_\(id * 100 + 1)", "text": ["markdown": "Status", "heading": ["level": 2]]],
                               ["id": "block_\(id * 100 + 2)", "text": ["markdown": "MB-4 is blocked"]]]
        }
        return TypedJSON.post(id, thread: 7800, by: 9, text(id), at: at, extra: extra)
    }

    /// core's own references for the posts that write a task in a later block (what makes a task "named")
    static var activity: [[String: Any]] {
        [(7803, "MB-3", 3, 7803 * 100 + 2), (7804, "MB-4", 4, 7804 * 100 + 2)].map { id, ref, task, block in
            ["post": ["id": "post_\(id)"],
             "refs": [["block": ["id": "block_\(block)"], "start": 0, "end": ref.count, "written": ref,
                       "object": ["task": ["id": "task_\(task)"]], "state": "STATE_OPEN"]]]
        }
    }
}

@MainActor func linkTaskChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("linktask: an API", false); return }
    LinkTaskCore.acts.withLock { $0 = [] }
    LinkTaskCore.given.withLock { $0 = [:] }
    @Sendable func json(_ value: Any) -> Data { TypedJSON.data(value) }
    @Sendable func sent(_ o: [String: Any]?) -> String {
        o.flatMap { try? JSONSerialization.data(withJSONObject: $0, options: [.sortedKeys]) }.map { String(decoding: $0, as: UTF8.self) } ?? ""
    }
    let at = ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: 1_792_500_000))
    BoardV1.answer(api, with: SideLongStub(delay: .zero, sent: Locked([])) { method, path, body in
        if path.hasSuffix("/me") { return (200, json(TypedJSON.me)) }
        let bare = path.split(separator: "?").first.map(String.init) ?? path
        if method == "POST", bare.contains(":link") || bare.contains(":unlink") {
            let post = Int(bare.split(separator: ":").first?.split(separator: "_").last ?? "") ?? 0
            let ref = (body?["task"] as? [String: Any])?["name"] as? String ?? ""
            LinkTaskCore.acts.withLock { $0.append("POST \(bare) \(sent(body))") }
            LinkTaskCore.given.withLock { g in
                if bare.hasSuffix(":link") { if !(g[post] ?? []).contains(ref) { g[post, default: []].append(ref) } }
                else { g[post]?.removeAll { $0 == ref } }
            }
            return (200, json(["post": LinkTaskCore.post(post), "linked": LinkTaskCore.linked]))
        }
        if method == "POST", bare == TypedJSON.path("/tasks:suggest") {
            LinkTaskCore.acts.withLock { $0.append("POST \(bare) \(sent(body))") }
            return (200, json(["suggestions": [["task": ["id": "task_1"], "score": 0.9, "why": "names the relay"],
                                               ["task": ["id": "task_3"], "score": 0.4, "why": "same thread"]],
                               "linked": LinkTaskCore.linked]))
        }
        if method == "POST", bare == TypedJSON.path("/posts:search") {
            LinkTaskCore.acts.withLock { $0.append("POST \(bare) \(sent(body))") }
            return (200, json(["posts": [Any](), "items": [["id": "task_3"], ["id": "task_4"]], "linked": LinkTaskCore.linked]))
        }
        if method == "GET", path.contains("/posts?"), path.contains("thread=thr_7800") { return (200, json([String: Any]())) }
        if method == "GET", path.contains("/threads/thr_7800/") { return (200, json([String: Any]())) }
        if method == "GET", path.contains("/threads/thr_7800") {
            return (200, json(["thread": ["id": "thr_\(7800)", "channel": TypedJSON.id("ch", 3), "title": "Links", "createdAt": at,
                                          "replies": 4, "lastPostAt": at, "startedBy": TypedJSON.id("mem", 9)],
                               "posts": (7800...7804).map(LinkTaskCore.post), "activity": LinkTaskCore.activity, "linked": LinkTaskCore.linked]))
        }
        if method == "GET", path.contains("/follows") { return (200, json([String: Any]())) }
        if method == "PATCH", path.hasSuffix("/readState") { return (200, json([String: Any]())) }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
    _ = try? await model.workspaceID(BoardV1(api))
    nav.placeOf = { [weak model] in await model?.place(of: $0, thread: $1) }
    model.threadCache[7800] = nil
    model.linkAsked = nil
    if nav.panels.zoomed != nil { nav.panels.toggleZoom() }
    if let main = nav.panels.tree.leaves.first(where: { $0.content?.isMainThread == true }) { nav.panels.focus(main.id) }
    for p in nav.panels.tree.leaves where p.id != nav.panels.focused { nav.panels.close(p.id) }
    window.makeFirstResponder(nil)
    model.notice = nil
    await settle(0.5)

    func acts() -> [String] { LinkTaskCore.acts.withLock { $0 } }
    func tasks(_ post: Int) -> [String] { model.threadCache[7800]?.posts.first { $0.id == post }?.tasks.compactMap(\.ref) ?? [] }
    func said() -> String {
        "asked \(model.linkAsked.map { "post \($0.post)" } ?? "-"), sheet \(window.attachedSheet.map { "\(type(of: $0))" } ?? "none"), "
            + "tasks 7801 \(tasks(7801)) 7802 \(tasks(7802)), notice \(model.notice ?? "-"), acts \(acts())"
    }
    @MainActor func until(_ seconds: Double, _ ok: () -> Bool) async { for _ in 0..<Int(seconds / 0.2) where !ok() { await settle(0.2) } }
    @MainActor func select(_ id: Int) async {
        nav.postsFocus = true
        await settle(0.4)
        await press("g", "g", window: window, gap: 0.2)
        for _ in 0..<(id - 7800) { await press("j", window: window, gap: 0.15) }
        await settle(0.3)
    }
    @MainActor func send(_ keys: String..., gap: Double = 0.3) async {
        for k in keys { await press(k, window: window.attachedSheet ?? window, gap: gap) }
    }
    @MainActor func menuTitles(_ id: Int) -> [String] {
        guard let m = model.threadCache[7800]?.posts.first(where: { $0.id == id }) else { return [] }
        let menu = NSHostingMenu(rootView: PostMenuItems(message: m, full: true, mine: false, archived: false, sideRoot: false, onReply: nil,
                                                         onQuoteInThread: nil, onReact: { _ in }, onEdit: {}, onDelete: {}).environment(model))
        menu.update()
        return menu.items.filter { !$0.isSeparatorItem }.map(\.title)
    }

    nav.show(thread: 7800)
    await until(6) { model.threadCache[7800] != nil }
    await settle(1.2)

    // ⇧T on a selected post: the picker for it, core asked for its suggestions; Esc backs out and links nothing
    await select(7801)
    await press("shift+t", window: window, gap: 0.9)
    await until(3) { acts().contains { $0.contains("/tasks:suggest") } }
    await settle(0.5)
    await projectShoot("linktask-picker", window)
    if let sheet = window.attachedSheet { await projectShoot("linktask-picker-sheet", sheet) }
    let asked = model.linkAsked?.post == 7801 && window.attachedSheet != nil
        && acts() == [#"POST \#(TypedJSON.path("/tasks:suggest")) {"limit":8,"post":{"id":"post_7801"}}"#]
    await send("escape", gap: 0.8)
    check("⇧T on a selected post asks for its suggestions, and Esc closes the picker linking nothing",
          asked && model.linkAsked == nil && window.attachedSheet == nil && acts().count == 1, said())

    // ⇧T, "rel": the task search (debounced, one call), then Return links the first row, MB-1
    await press("shift+t", window: window, gap: 0.9)
    await send("r", "e", "l", gap: 0.04)
    await until(3) { acts().contains { $0.contains("/posts:search") } }
    await settle(0.6)
    await projectShoot("linktask-search", window)
    if let sheet = window.attachedSheet { await projectShoot("linktask-search-sheet", sheet) }
    let searches = acts().filter { $0.contains("/posts:search") }
    // the pause before a search is the unit tests' (LinkTaskTests): a slow press may let "r" through, so the last call is what counts
    check("typing rel searches the board's tasks, the last call for rel", searches.last?.contains(#""query":"rel""#) == true && searches.count <= 2, said())
    await send("enter", gap: 0.8)
    await until(3) { tasks(7801) == ["MB-1"] }
    await settle(0.6)
    check("Return links MB-1: one LinkPost, the post's chip shows at once and the notice says so",
          acts().last == #"POST \#(TypedJSON.path("/posts/post_7801:link")) {"post":{"id":"post_7801"},"task":{"name":"MB-1"}}"#
          && tasks(7801) == ["MB-1"] && model.notice == "Linked to MB-1" && window.attachedSheet == nil && model.linkAsked == nil, said())

    // the post's menu: Link to Task… and Unlink MB-1; Unlink takes it off. A task its words name has no Unlink.
    let titles = menuTitles(7801)
    check("the linked post's menu has Link to Task… and Unlink MB-1", titles.contains("Link to Task…") && titles.contains("Unlink MB-1"), "menu \(titles)")
    let named = menuTitles(7802)
    check("a post whose words name MB-2 has Link to Task… but no Unlink MB-2",
          named.contains("Link to Task…") && !named.contains { $0.hasPrefix("Unlink") } && tasks(7802) == ["MB-2"], "menu \(named); \(said())")
    // core counts a ref in any text block as written, so no Unlink for it (a second block's, and one after a heading)
    for (id, ref) in [(7803, "MB-3"), (7804, "MB-4")] {
        let t = menuTitles(id)
        check("a post that writes \(ref) in a later text block has Link to Task\u{2026} but no Unlink \(ref)",
              t.contains("Link to Task\u{2026}") && !t.contains { $0.hasPrefix("Unlink") } && tasks(id) == [ref], "menu \(t); tasks \(tasks(id))")
    }
    if let m = model.threadCache[7800]?.posts.first(where: { $0.id == 7801 }) {
        let menu = NSHostingMenu(rootView: PostMenuItems(message: m, full: true, mine: false, archived: false, sideRoot: false, onReply: nil,
                                                         onQuoteInThread: nil, onReact: { _ in }, onEdit: {}, onDelete: {}).environment(model))
        menu.update()
        if let i = menu.items.firstIndex(where: { $0.title == "Unlink MB-1" }) { menu.performActionForItem(at: i) }
    }
    await until(3) { tasks(7801).isEmpty }
    await settle(0.4)
    check("Unlink MB-1 takes it off: one UnlinkPost, the chip's gone",
          acts().last == #"POST \#(TypedJSON.path("/posts/post_7801:unlink")) {"post":{"id":"post_7801"},"task":{"name":"MB-1"}}"#
          && tasks(7801).isEmpty && model.notice == "Unlinked MB-1", said())

    model.linkAsked = nil
    model.notice = nil
    model.threadCache[7800] = nil
    await press("escape", window: window, gap: 0.4)
    await settle(0.4)
}
