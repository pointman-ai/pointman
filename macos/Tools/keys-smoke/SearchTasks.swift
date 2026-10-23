import AppKit
import SwiftUI

// Tasks in the board's search, by keys (James, thread 9495 [16508]; keyboard-only, 5179 [5994]): AGC-16 typed into the
// search field and Return opens that task's card over the thread, as a tapped ref does; ↓ in the field gives the results
// the keys, ↓ goes on from Tasks to Threads and ↑ back, Return opens the picked row; an older core's answer (no `items`)
// has no Tasks, and Return opens its top thread. ⌘K's Jump sheet lists the tasks too (jumpTaskChecks). With
// KEYS_SMOKE_SHOTS set, the results and the sheet by day and by night. KEYS_SMOKE_ONLY=search runs these alone.

/// A stand-in core for "AGC-16": search answers that task alone (as core 9c8b402a does) and thread 160 that names it, or
/// with `older` no `items`; the task's card and thread 160 open.
@MainActor func answerSearchTasks(_ api: API, sent: Locked<[String]>, older: Locked<Bool>) {
    let bodies = Locked<[String]>([])
    let james = #"{"id": "mem_9", "handle": "james", "name": "James Briggs", "kind": "human"}"#
    let task = #"{"id": "item_16", "ref": "AGC-16", "level": "task", "kind": "task", "title": "Node: one ClientSpec per client", "state": "In progress", "category": "active", "project": "AGC", "rank": "a", "ready": true, "revision": 2, "created_at": "2026-10-20T14:00:00Z", "updated_at": "2026-10-21T03:13:00Z", "post_count": 1}"#
    // SearchPosts and GetThread as the typed calls answer them (TYPES-11)
    let post = TypedJSON.post(1601, thread: 160, by: 9, "AGC-16 is in release 18, with AGC-21.", at: "2026-10-21T03:13:00Z")
    let linked: [String: Any] = [
        "members": [TypedJSON.james], "threads": [TypedJSON.threadSummary(160, title: "Release 18")],
        "tasks": [["id": TypedJSON.id("task", 16), "ref": "AGC-16", "title": "Node: one ClientSpec per client",
                   "state": ["name": "In progress", "category": "CATEGORY_ACTIVE"]]]]
    let thread: [String: Any] = ["id": TypedJSON.id("thr", 160), "channel": TypedJSON.id("ch", 3), "title": "Release 18",
                                 "createdAt": "2026-10-21T03:00:00Z", "replies": 1]
    let head = TypedJSON.data(["thread": thread, "linked": linked,
                               "posts": [TypedJSON.post(1600, thread: 160, by: 9, "Release 18 is out.", at: "2026-10-21T03:00:00Z"), post]])
    let project = #"{"id": "item_1", "ref": "AGC", "level": "project", "kind": "project", "title": "Agent clients", "state": "Active", "category": "active", "rank": "a", "ready": true, "revision": 1, "created_at": "2026-10-20T14:00:00Z", "updated_at": "2026-10-20T14:00:00Z"}"#
    BoardV1.answer(api, with: TaskSmokeStub(sent: sent, bodies: bodies) { method, path in
        if path.hasSuffix("/me") {
            return (200, Data(#"{"id": "mem_9", "handle": "james", "name": "James", "kind": "human", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#.utf8))
        }
        if method == "POST", path.hasSuffix("/posts:search") {           // as core answers "AGC-16": that task alone
            var found: [String: Any] = ["posts": [post], "threads": [thread], "linked": linked]
            if !older.withLock({ $0 }) { found["items"] = [["task": TypedJSON.id("task", 16)]] }
            return (200, TypedJSON.data(found))
        }
        if method == "GET", path.contains("/threads/thr_160") { return (200, head) }
        if method == "GET", path.contains("/items/item_16/posts") { return (200, Data(#"{"items": []}"#.utf8)) }
        if method == "GET", path.contains("/evidence") { return (200, Data("[]".utf8)) }
        if method == "GET", path.contains("/items/AGC-16") || path.contains("/items/item_16") { return (200, Data(task.utf8)) }
        if method == "GET", path.contains("/items"), path.contains("level=project") { return (200, Data(#"{"items": [\#(project)]}"#.utf8)) }
        if method == "GET", path.contains("/items") { return (200, Data(#"{"items": [\#(task)]}"#.utf8)) }
        if method == "GET", path.contains("/follows") { return (200, Data("{}".utf8)) }
        if method == "GET", path.contains("/sprints") || path.contains("/milestones") { return (200, Data("[]".utf8)) }
        if method == "PATCH", path.hasSuffix("/readState") { return (200, Data("{}".utf8)) }
        if method == "POST" { return (204, Data()) }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
}

@MainActor func searchTaskChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("search tasks: an API", false); return }
    let sent = Locked<[String]>([])
    let older = Locked(false)                                                   // a core before `items`
    answerSearchTasks(api, sent: sent, older: older)
    _ = try? await model.workspaceID(BoardV1(api))
    let sidebarBefore = nav.sidebar
    defer {
        nav.search = ""
        nav.detailPath = []
        nav.sidebar = sidebarBefore
    }
    nav.sidebar = .today
    nav.search = ""
    nav.detailPath = []
    if nav.panels.zoomed != nil { nav.panels.toggleZoom() }
    window.makeFirstResponder(nil)
    await settle(0.8)
    // the results' list: the new one furthest left (a task's card over the thread can have a list of its own)
    let before = tables(in: window.contentView!)
    func results() -> NSTableView? {
        tables(in: window.contentView!, besides: before).min { $0.convert($0.bounds, to: nil).minX < $1.convert($1.bounds, to: nil).minX }
    }
    func inField() -> Bool {
        guard let editor = window.firstResponder as? NSTextView else { return false }
        return editor.isFieldEditor && editor.delegate is NSSearchField
    }
    func searched() -> Bool { sent.withLock { $0 }.contains { $0.hasPrefix("POST") && $0.contains("/posts:search") && $0.contains(#""query":"AGC-16""#) } }
    func card() -> Bool { nav.detailPath.last == .item("AGC-16") }
    func said() -> String {
        let responder = String(describing: window.firstResponder.map { type(of: $0) })
        return "search \(nav.search.debugDescription), path \(nav.detailPath), thread \(nav.thread.map(String.init) ?? "none"), keys in \(String(describing: nav.keysIn)), rows \(results()?.numberOfRows ?? -1), first responder \(responder)"
    }
    let agc16 = ["shift+a", "shift+g", "shift+c", "-", "1", "6"]

    // ⌘F, AGC-16 and Return at once, before core has answered: once it does, the task's card over the thread
    await press("cmd+f", window: window)
    for _ in 0..<12 where !inField() { await settle(0.25) }
    check("⌘F puts the keys in the board's search field", inField(), said())
    for key in agc16 { await press(key, window: window, gap: 0.05) }
    await press("enter", window: window)
    for _ in 0..<24 where !card() { await settle(0.25) }
    check("AGC-16 typed into search and Return opens that task's card over the thread once core answers, the keys in the results",
          nav.search == "AGC-16" && searched() && card() && nav.keysIn == .list, said())
    for _ in 0..<12 where !sent.withLock({ $0 }).contains(where: { $0.contains("/items/AGC-16") }) { await settle(0.25) }
    check("the card is the task's, asked of core by its ref as a tapped ref asks", sent.withLock { $0 }.contains { $0.contains("/items/AGC-16") },
          "asked \(sent.withLock { $0 }.filter { $0.contains("/items") })")
    // Return again in the field, the same answer shown: the keys go to the results again, and the card on top isn't put
    // there twice
    await press("cmd+f", window: window)
    for _ in 0..<12 where !inField() { await settle(0.25) }
    let typing = inField()
    await press("enter", window: window)
    for _ in 0..<12 where nav.keysIn != .list { await settle(0.25) }
    check("Return again in the field, its card on top: the keys go to the results, and no second card",
          typing && nav.keysIn == .list && nav.detailPath.filter { $0 == .item("AGC-16") }.count == 1, "typing \(typing), \(said())")

    // ↓ in the field: the results take the keys with the task picked; ↓ on to the thread, Return opens it; ↑ back, Return
    nav.detailPath = []
    await settle(0.8)
    check("the results are 1 task above 1 thread: two headers, two rows", results()?.numberOfRows == 4, said())
    await searchShots(window)
    await press("cmd+f", window: window)
    for _ in 0..<12 where !inField() { await settle(0.25) }
    await press("down", window: window)
    for _ in 0..<12 where nav.keysIn != .list { await settle(0.25) }
    check("↓ in the search field gives the results the keys", nav.keysIn == .list && !inField(), said())
    await press("down", window: window)
    await press("enter", window: window)
    for _ in 0..<20 where nav.thread != 160 { await settle(0.25) }
    check("↓ there goes on from Tasks to Threads, and Return opens the thread", nav.thread == 160 && nav.detailPath.isEmpty, said())
    await settle(0.6)
    await press("up", window: window)
    await press("enter", window: window)
    for _ in 0..<20 where !card() { await settle(0.25) }
    check("↑ back to the task, and Return opens its card", card() && nav.keysIn == .list, said())

    // ⌥⌘2 from nowhere in particular gives the results the keys too, J and K moving
    nav.detailPath = []
    window.makeFirstResponder(nil)
    await settle(0.6)
    await press("opt+cmd+2", window: window)
    for _ in 0..<12 where nav.keysIn != .list { await settle(0.25) }
    await press("j", window: window)
    await press("k", window: window)
    await press("enter", window: window)
    for _ in 0..<20 where !card() { await settle(0.25) }
    check("⌥⌘2 gives search's results the keys; J, K and Return open the task", card(), said())

    // an older core, no `items`: no Tasks section, and Return in the field opens its top thread
    older.withLock { $0 = true }
    nav.detailPath = []
    nav.thread = nil
    nav.search = ""
    window.makeFirstResponder(nil)
    await settle(0.8)
    await press("cmd+f", window: window)
    for _ in 0..<12 where !inField() { await settle(0.25) }
    for key in agc16 { await press(key, window: window, gap: 0.05) }
    for _ in 0..<20 where results()?.numberOfRows != 2 { await settle(0.25) }
    await press("enter", window: window)
    for _ in 0..<20 where nav.thread != 160 { await settle(0.25) }
    check("from an older core with no tasks: no Tasks section, and Return opens the top thread",
          results()?.numberOfRows == 2 && nav.thread == 160 && nav.detailPath.isEmpty, said())
    older.withLock { $0 = false }
    await leaveSearch(nav, window)
}

/// Nothing of the search checks left for the checks after them (loupe, 9495 [17109]): no search, no card, no keys held.
@MainActor func leaveSearch(_ nav: Navigator, _ window: NSWindow) async {
    nav.search = ""
    nav.detailPath = []
    window.makeFirstResponder(nil)
    await settle(0.8)
}

/// A window by day and by night (the results with AGC-16's task above its thread, ⌘K's sheet), into
/// KEYS_SMOKE_SHOTS/<name>-{day,night}.png.
@MainActor func searchShots(_ window: NSWindow, _ name: String = "search-tasks") async {
    guard let shots = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] else { return }
    let theme = UserDefaults.standard.string(forKey: Look.key), appearance = window.appearance
    for (look, named) in [("day", NSAppearance.Name.aqua), ("night", .darkAqua)] {
        UserDefaults.standard.set(look, forKey: Look.key)
        ActiveLook.shared.reload()
        window.appearance = NSAppearance(named: named)
        await settle(0.9)
        if let image = capture(window), let dest = CGImageDestinationCreateWithURL(
            URL(fileURLWithPath: shots).appendingPathComponent("\(name)-\(look).png") as CFURL, "public.png" as CFString, 1, nil) {
            CGImageDestinationAddImage(dest, image, nil)
            CGImageDestinationFinalize(dest)
        }
    }
    UserDefaults.standard.set(theme, forKey: Look.key)
    ActiveLook.shared.reload()
    window.appearance = appearance
    await settle(0.4)
}

/// ⌘K with tasks (MB-551; loupe, thread 9495 [16850]): the order the sheet makes (a ref typed whole first of all, words
/// after what the Mac has, tasks above threads); AGC-16 typed into the sheet and Return opens that task's card over the
/// thread, and ⌘F still finds the search field after; an older core's answer has no task, and Return opens its thread.
@MainActor func jumpTaskChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("jump tasks: an API", false); return }
    let sent = Locked<[String]>([]), older = Locked(false)
    answerSearchTasks(api, sent: sent, older: older)
    _ = try? await model.workspaceID(BoardV1(api))
    let sidebarBefore = nav.sidebar
    defer {
        nav.search = ""
        nav.detailPath = []
        nav.sidebar = sidebarBefore
    }

    // the order, as the sheet makes it
    let named = PostTask(id: "item_16", ref: "AGC-16", title: "Node: one ClientSpec per client", state: "In progress", category: "active")
    let other = PostTask(id: "item_17", ref: "AGC-17", title: "ClientSpec manifest v2 in core", state: "Todo", category: "todo")
    let found = SearchResults(messages: [], threads: [SearchThread(id: 160, title: "Release 18", channelId: 3, postIds: [])], assets: [],
                              tasks: [named, other])
    let local = [JumpItem(id: "channel-3", title: "agc", target: .channel(3))]
    let remote = Jump.remote(found, query: "AGC-16", channels: model.channels, me: nil)
    let whole = Jump.merged(local, remote, query: " agc-16 ").map(\.id), words = Jump.merged(local, remote, query: "clientspec").map(\.id)
    check("⌘K's order: a ref typed whole (any case) puts its task first of all, then what the Mac has, the other tasks, the threads",
          whole == ["task-item_16", "channel-3", "task-item_17", "thread-160"], "\(whole)")
    check("⌘K's order for words: what the Mac has, then the tasks in core's order, then the threads",
          words == ["channel-3", "task-item_16", "task-item_17", "thread-160"], "\(words)")

    func searched() -> Bool { sent.withLock { $0 }.contains { $0.hasPrefix("POST") && $0.contains("/posts:search") && $0.contains(#""query":"AGC-16""#) } }
    func card() -> Bool { nav.detailPath.last == .item("AGC-16") }
    func said() -> String {
        "path \(nav.detailPath), thread \(nav.thread.map(String.init) ?? "none"), search \(nav.search.debugDescription), sheet \(window.attachedSheet != nil), searched \(searched())"
    }
    let agc16 = ["shift+a", "shift+g", "shift+c", "-", "1", "6"]
    @MainActor func jump(_ shots: String?) async -> Bool {
        sent.withLock { $0 = [] }
        nav.search = ""
        nav.detailPath = []
        window.makeFirstResponder(nil)
        await settle(0.6)
        await press("cmd+k", window: window)
        for _ in 0..<20 where window.attachedSheet == nil { await settle(0.25) }
        guard let sheet = window.attachedSheet else { return false }
        await settle(0.4)
        for key in agc16 { await press(key, window: sheet, gap: 0.05) }
        for _ in 0..<20 where !searched() { await settle(0.25) }
        await settle(1.0)                                                       // core's answer drawn
        if let shots { await searchShots(sheet, shots) }
        await press("enter", window: sheet)
        return true
    }

    let opened = await jump("jump-tasks")
    for _ in 0..<20 where !card() { await settle(0.25) }
    check("⌘K, AGC-16 and Return: its task is first, and its card opens over the thread", opened && card() && window.attachedSheet == nil, said())
    await settle(0.6)
    await press("cmd+f", window: window)
    var typing = false
    for _ in 0..<12 where !typing {
        await settle(0.25)
        typing = ((window.firstResponder as? NSTextView)?.delegate as? NSSearchField) != nil
    }
    check("after a card from ⌘K, ⌘F still puts the keys in the search field", typing,
          "first responder \(String(describing: window.firstResponder.map { type(of: $0) }))")

    older.withLock { $0 = true }
    nav.thread = nil
    let thread = await jump(nil)
    for _ in 0..<20 where nav.thread != 160 { await settle(0.25) }
    check("⌘K from an older core with no tasks: AGC-16 and Return open the thread that names it",
          thread && nav.thread == 160 && nav.detailPath.isEmpty && window.attachedSheet == nil, said())
    older.withLock { $0 = false }
    if let sheet = window.attachedSheet { window.endSheet(sheet) }
    await leaveSearch(nav, window)
}
