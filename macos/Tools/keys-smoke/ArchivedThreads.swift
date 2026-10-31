import AppKit
import SwiftUI

// Archived threads (MB-638; James, thread 649 [21265]: "when a thread is archived it cannot be posted in unless unarchived.
// An archived thread can still be read however"). In a channel's list of its own (window and model on a stand-in core):
// the open threads above, an Archived fold at the bottom, closed, each paged on its own; a row's Archive moves it into
// the fold at once, then core's asked; open, the fold's rows offer Unarchive; thread.archived and thread.restored move
// rows at once. In the main window: ⌃⌘E (keys.toml's thread.archive) archives the open thread, its reply box giving way to
// "Archived by you · Unarchive" and the Thread menu saying Unarchive Thread; a selected post's R says to unarchive it
// first; ⌃⌘E again opens it; a post core refused because someone archived the thread meanwhile comes back to the reply
// box with core's words. `KEYS_SMOKE_ONLY=threadarchive` runs just these; with KEYS_SMOKE_SHOTS set, mac-threadarchive-list
// (the fold open) and mac-threadarchive-thread (the bar), by day and by night.

/// The stand-in core: each thread's title, how long ago its last post was, and who archived it (nil: open); what was
/// asked of it.
enum ArchivedThreadsCore {
    struct Thread { let title: String; let ago: Double; var archivedBy: Int? }

    static let threads = Locked<[Int: Thread]>([:])
    /// "POST /v1/workspaces/ws_1/threads/thr_1018:archive", "GET …/threads?channel=ch_3&limit=40&archived=false"
    static let asked = Locked<[String]>([])
    static let refusal = "Archived by Loupe: nothing more can be posted in it until it's unarchived."
    static let linked: [String: Any] = ["members": [TypedJSON.james, TypedJSON.loupe]]

    static func typed(_ id: Int, _ t: Thread) -> [String: Any] {
        let at = ISO8601DateFormatter().string(from: Date(timeIntervalSinceNow: -t.ago))
        var out: [String: Any] = ["id": "thr_\(id)", "channel": TypedJSON.id("ch", 3), "title": t.title, "createdAt": at,
                                  "lastPostAt": at, "replies": 12, "startedBy": TypedJSON.id("mem", 9),
                                  "preview": "Where the reply box was: who archived it, and Unarchive"]
        if let by = t.archivedBy {
            out["archivedAt"] = "2026-10-25T08:30:00Z"
            out["archivedBy"] = TypedJSON.id("mem", by)
        }
        return out
    }

    static func answer(_ method: String, _ path: String) -> (Int, Data) {
        asked.withLock { $0.append("\(method) \(path)") }
        let base = path.split(separator: "?", maxSplits: 1).first.map(String.init) ?? path
        if path.hasSuffix("/me") { return (200, TypedJSON.data(TypedJSON.me)) }
        if method == "GET", base.hasSuffix(TypedJSON.path("/threads")) {                       // ListThreads, either half
            let archived = path.contains("archived=true"), open = path.contains("archived=false")
            let list = threads.withLock { $0 }.filter { (archived && $0.value.archivedBy != nil) || (open && $0.value.archivedBy == nil) || (!archived && !open) }
                .sorted { $0.value.ago < $1.value.ago }.map { typed($0.key, $0.value) }
            return (200, TypedJSON.data(["threads": list, "linked": linked]))
        }
        if let n = number(base), method == "POST", base.hasSuffix(":archive") || base.hasSuffix(":restore") {
            let t: Thread? = threads.withLock { all in
                guard var t = all[n] else { return nil }
                t.archivedBy = base.hasSuffix(":archive") ? (t.archivedBy ?? 9) : nil
                all[n] = t
                return t
            }
            guard let t else { return (404, TypedJSON.data(["error": ["code": "not_found", "message": "no such thread"]])) }
            return (200, TypedJSON.data(["thread": typed(n, t), "linked": linked]))
        }
        if let n = number(base), method == "GET", base.hasSuffix("/thr_\(n)") {                 // GetThread: it and its post
            guard let t = threads.withLock({ $0[n] }) else { return (404, TypedJSON.data(["error": ["code": "not_found", "message": "no such thread"]])) }
            let post = TypedJSON.post(n * 10, thread: n, by: 6, "The plan for \(t.title), as it stands.", at: "2026-10-25T08:00:00Z")
            return (200, TypedJSON.data(["thread": typed(n, t), "posts": [post], "linked": linked]))
        }
        if method == "POST", base.hasSuffix(TypedJSON.path("/posts")) {                         // CreatePost: archived meanwhile
            return (409, TypedJSON.data(["error": ["code": "conflict", "field": "thread", "message": refusal]]))
        }
        if method == "PATCH", base.hasSuffix("/readState") { return (200, Data("{}".utf8)) }
        return (404, TypedJSON.data(["error": ["code": "not_found", "message": "Not Found"]]))
    }

    /// thr_1018 in `…/threads/thr_1018:archive` or `…/threads/thr_1018`
    static func number(_ path: String) -> Int? {
        path.split(separator: "/").last.flatMap { $0.hasPrefix("thr_") ? Int($0.dropFirst(4).split(separator: ":").first ?? "") : nil }
    }

    /// what was asked to change: the threads' and posts' writes (not the app's own timings and engagements)
    static func posts() -> [String] {
        asked.withLock { $0 }.filter { $0.hasPrefix("POST") && ($0.contains("/threads") || $0.contains("/posts")) }
    }
}

@MainActor func threadArchiveChecks(model main: AppModel, nav mainNav: Navigator, window mainWindow: SmokeWindow) async {
    await archivedListChecks(main: main)
    await archivedThreadChecks(model: main, nav: mainNav, window: mainWindow)
    await threadMoreChecks(model: main, nav: mainNav, window: mainWindow)   // the toolbar's More menu (ThreadMore.swift, VEL-2)
}

/// A channel's list in its own window: the fold, Archive and Unarchive on its rows, and the events.
@MainActor private func archivedListChecks(main: AppModel) async {
    ArchivedThreadsCore.threads.withLock {
        $0 = [17032: .init(title: "MB-541 · voice calls with agents", ago: 26 * 60), 1018: .init(title: "Bug reports", ago: 39 * 60),
              7945: .init(title: "Todos", ago: 21 * 3600), 2141: .init(title: "The old roadmap", ago: 9 * 86_400, archivedBy: 6)]
    }
    ArchivedThreadsCore.asked.withLock { $0 = [] }
    ArchivedFold.opened = []
    let api = API(baseURL: URL(string: "https://threadarchive-smoke.example")!, token: "keys-smoke-threadarchive")
    BoardV1.answer(api, with: StubTransport { method, path, _ in ArchivedThreadsCore.answer(method, path) })
    let model = AppModel(api: api)
    model.me = main.me
    model.members = main.members
    _ = try? await model.workspaceID(BoardV1(api))                          // an owner's: Archive is theirs
    model.channels = [decode(Channel.self, ["id": 3, "name": "board-eng", "kind": "channel", "created_at": 1, "unread": 0,
                                            "last_read": 0, "mentions": 0, "title": "board-eng"])]
    let nav = Navigator()
    let window = SmokeWindow(contentRect: NSRect(x: -9000, y: 300, width: 560, height: 520),
                             styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    @MainActor func host() {
        window.contentView = NSHostingView(rootView: ThreadListView(channelId: 3).environment(model).environment(nav).lookScheme())
    }
    host()
    window.orderFrontRegardless()
    window.makeKey()
    await settle(2.0)
    func all(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(all) }
    var table: NSTableView? { all(window.contentView!).compactMap { $0 as? NSTableView }.first }
    func gets() -> [String] { ArchivedThreadsCore.asked.withLock { $0 }.filter { $0.hasPrefix("GET") && $0.contains("/threads?") } }
    func rows() -> Int { table?.numberOfRows ?? -1 }
    func said() -> String {
        "rows \(rows()), marks \(model.archives.marks.mapValues { $0.archive?.by?.handle ?? "open" }), posts \(ArchivedThreadsCore.posts()), "
            + "notice \(model.notice ?? "-"), lists \(gets().count)"
    }
    @MainActor func until(_ done: () -> Bool) async { for _ in 0..<40 where !done() { await settle(0.15) } }
    @MainActor func menu(row: Int) async -> OpenedMenu? {
        guard let table else { return nil }
        return await rightClick(table, row: row, window: window)
    }
    /// the item's action, from the row's menu: right after another menu closed a right-click can open none, so again
    @MainActor func pick(_ title: String, row: Int) async {
        var opened: OpenedMenu?
        for _ in 0..<3 where opened?.menu?.items.contains(where: { $0.title == title }) != true {
            await settle(0.5)
            opened = await menu(row: row)
        }
        if let m = opened?.menu, let i = m.items.firstIndex(where: { $0.title == title }) {
            m.performActionForItem(at: i)
            print("threadarchive: picked \(title) of \(opened?.items.map { $0.title } ?? []) at \(i), action \(String(describing: m.items[i].action)), target \(String(describing: m.items[i].target.map { type(of: $0) }))")
        } else {
            print("threadarchive: no \(title) in \(opened?.items.map { $0.title } ?? [])")
        }
        await settle(0.4)
        print("threadarchive: after \(title): \(said()), going \(model.archives.going)")
    }

    // 1. the open threads above, the fold at the bottom, closed: each half asked for on its own
    let asks = gets()
    check("threadarchive: a channel's open threads above, an Archived fold at the bottom, closed; each asked of core on its own",
          rows() == 4 && asks.contains { $0.contains("archived=false") } && asks.contains { $0.contains("archived=true") },
          "\(said()), asks \(asks)")

    // 2. a row's Archive: into the fold at once, then core's asked; its menu had Archive before Copy Link
    let rowMenu = await menu(row: 1)
    await pick("Archive", row: 1)
    let atOnce = rows() == 3 && model.archives.state(of: 1018)?.by?.handle == "james"
    await until { !model.archives.isGoing(1018) }
    check("a row's menu: Archive, then Copy Link; Archive takes it into the fold at once, then asks core once",
          rowMenu?.items.map { $0.title } == ["Start a Call…", "Archive", "Copy Link"] && atOnce   // a live thread's row offers a call first (VOICE-16)
          && ArchivedThreadsCore.posts() == ["POST \(TypedJSON.path("/threads/thr_1018:archive"))"],
          "menu \(rowMenu?.items.map { $0.title } ?? []), at once \(atOnce), \(said())")

    // 3. open, the fold's rows (newest first) offer Unarchive, which brings one back up at once
    ArchivedFold.opened = [3]
    host()
    await settle(1.6)
    let opened = rows()
    // by day and by night, as the threadmenu checks' window: the theme's own looks (its window follows them, not NSApp's)
    let theme = UserDefaults.standard.string(forKey: Look.key)
    for (look, named, scheme) in [("day", NSAppearance.Name.aqua, "light"), ("night", .darkAqua, "dark")] {
        UserDefaults.standard.set(look, forKey: Look.key)
        ActiveLook.shared.reload()
        window.appearance = NSAppearance(named: named)
        await settle(1.0)
        saveShot(capture(window), "mac-threadarchive-list-\(scheme)")
    }
    UserDefaults.standard.set(theme, forKey: Look.key)
    ActiveLook.shared.reload()
    window.appearance = nil
    await settle(0.4)
    let foldMenu = await menu(row: 3)
    await pick("Unarchive", row: 3)
    let back = model.archives.state(of: 1018) == nil
    await until { !model.archives.isGoing(1018) }
    await settle(0.6)
    check("open, the fold lists its threads newest first; theirs is Unarchive, which brings one back above at once",
          opened == 5 && foldMenu?.items.map { $0.title } == ["Unarchive", "Copy Link"] && back && rows() == 5
          && ArchivedThreadsCore.posts().last == "POST \(TypedJSON.path("/threads/thr_1018:restore"))",
          "opened \(opened), menu \(foldMenu?.items.map { $0.title } ?? []), back \(back), \(said())")

    // 4. live: thread.archived from elsewhere moves its row into the fold at once, thread.restored back
    let todos = ArchivedThreadsCore.typed(7945, .init(title: "Todos", ago: 21 * 3600, archivedBy: 6))
    if let e = TypedJSON.event("evt_1", "thread.archived", ["thread": todos], linked: ArchivedThreadsCore.linked) { model.apply([e]) }
    await settle(0.5)
    let moved = rows() == 5 && model.archives.state(of: 7945)?.by?.handle == "loupe"
    let open = ArchivedThreadsCore.typed(7945, .init(title: "Todos", ago: 21 * 3600))
    if let e = TypedJSON.event("evt_2", "thread.restored", ["thread": open], linked: ArchivedThreadsCore.linked) { model.apply([e]) }
    await settle(0.5)
    check("thread.archived from another device moves its row into the fold at once; thread.restored brings it back",
          moved && model.archives.state(of: 7945) == nil && rows() == 5,
          "moved \(moved), \(said())")
    ArchivedFold.opened = []
    window.orderOut(nil)
}

/// The main window's thread: ⌃⌘E both ways, the bar, a post's R, and a post refused.
@MainActor private func archivedThreadChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("threadarchive: an API", false); return }
    ArchivedThreadsCore.threads.withLock {
        $0 = Dictionary(uniqueKeysWithValues: (0..<6).map { (100 + $0, ArchivedThreadsCore.Thread(title: "Thread \($0)", ago: Double($0 * 60))) })
    }
    ArchivedThreadsCore.asked.withLock { $0 = [] }
    BoardV1.answer(api, with: StubTransport { method, path, _ in ArchivedThreadsCore.answer(method, path) })
    _ = try? await model.workspaceID(BoardV1(api))
    while nav.panels.count > 1, let other = nav.panels.tree.leaves.last { nav.panels.close(other.id) }
    nav.sidebar = .channel(3)
    nav.show(thread: 100)
    nav.detailPath = []
    model.notice = nil
    window.makeFirstResponder(nil)
    await settle(1.5)
    let act = MacActions(model: model, nav: nav)
    /// the reply box, given the typing; nil where there's none (the archived bar)
    @MainActor func replyBox() async -> NSTextView? {
        nav.replyFocus = true
        for _ in 0..<6 where textView(window)?.isFieldEditor != true { await settle(0.2) }
        return textView(window).flatMap { $0.isFieldEditor ? $0 : nil }
    }
    @MainActor func until(_ done: () -> Bool) async { for _ in 0..<40 where !done() { await settle(0.15) } }
    func said() -> String {
        "state \(model.archives.state(of: nav.thread ?? 0)?.line(me: 9) ?? "open"), title \(BoardCommands.archiveTitle(model, nav)), "
            + "can \(act.can("thread.archive")), notice \(model.notice ?? "-"), posts \(ArchivedThreadsCore.posts()), "
            + "first responder \(String(describing: window.firstResponder.map { type(of: $0) }))"
    }

    // 1. ⌃⌘E archives the open thread: its reply box gives way to the bar, the Thread menu says Unarchive Thread
    NotificationCenter.default.post(name: .refresh, object: nil)            // the open thread from this core
    await until { model.archives.knows(100) }
    print("threadarchive: thread 100 known \(model.archives.knows(100)), can \(act.can("thread.archive"))")
    let hadBox = await replyBox() != nil
    let before = BoardCommands.archiveTitle(model, nav)
    window.makeFirstResponder(nil)
    print("threadarchive: before ⌃⌘E: \(said())")
    await press("ctrl+cmd+e", window: window, gap: 0.6)
    print("threadarchive: after ⌃⌘E: \(said())")
    await until { !model.archives.isGoing(100) }
    await settle(0.8)
    let noBox = await replyBox() == nil
    check("⌃⌘E archives the open thread: the reply box gives way to \"Archived by you · Unarchive\", the Thread menu says Unarchive Thread",
          hadBox && before == "Archive Thread" && noBox && model.archives.state(of: 100)?.line(me: 9) == "Archived by you"
          && BoardCommands.archiveTitle(model, nav) == "Unarchive Thread"
          && ArchivedThreadsCore.posts() == ["POST \(TypedJSON.path("/threads/thr_100:archive"))"],
          "had a box \(hadBox), before \(before), no box \(noBox), \(said())")
    window.makeFirstResponder(nil)
    await shots("threadarchive-thread", window)

    // 2. a selected post's R (react) says to unarchive it first, and nothing goes
    model.notice = nil
    nav.postsFocus = true
    await settle(0.5)
    await press("r", window: window, gap: 0.4)
    check("in an archived thread a selected post's R says to unarchive it first",
          model.notice == "Archived by you: unarchive it first" && ArchivedThreadsCore.posts().count == 1, said())
    await press("escape", window: window, gap: 0.3)

    // 3. ⌃⌘E again: open, the reply box back
    model.notice = nil
    window.makeFirstResponder(nil)
    await press("ctrl+cmd+e", window: window, gap: 0.6)
    await until { !model.archives.isGoing(100) }
    await settle(0.8)
    let boxBack = await replyBox() != nil
    check("⌃⌘E on an archived thread unarchives it: the reply box is back",
          model.archives.state(of: 100) == nil && boxBack && BoardCommands.archiveTitle(model, nav) == "Archive Thread"
          && ArchivedThreadsCore.posts().last == "POST \(TypedJSON.path("/threads/thr_100:restore"))", said())

    // 4. archived by someone else meanwhile: the post core refused comes back to the reply box, with core's words, and the
    // thread shows who did it
    nav.show(thread: 101)
    await settle(1.5)
    model.notice = nil
    if let box = await replyBox() {
        box.string = ""
        for c in "one more" { await press(c == " " ? "space" : String(c), window: window, gap: 0.05) }
    }
    ArchivedThreadsCore.threads.withLock { $0[101]?.archivedBy = 6 }       // Loupe archives it on another device
    await press("enter", window: window, gap: 0.4)
    await until { model.archives.state(of: 101)?.by?.handle == "loupe" }
    await settle(0.6)
    let refused = model.notice == ArchivedThreadsCore.refusal && (model.outbox[101] ?? []).isEmpty
        && model.archives.state(of: 101)?.line(me: 9) == "Archived by Loupe"
    let barred = await replyBox() == nil
    window.makeFirstResponder(nil)
    await press("ctrl+cmd+e", window: window, gap: 0.6)
    await until { !model.archives.isGoing(101) }
    await settle(0.8)
    let draft = await replyBox()?.string ?? "-"
    check("a post core refused because the thread was archived meanwhile: core's words, the thread shows who, and once it's unarchived the post is back in the reply box",
          refused && barred && draft == "one more", "refused \(refused), barred \(barred), draft \(draft.debugDescription), \(said())")
    if let box = await replyBox() { box.string = "" }
    window.makeFirstResponder(nil)
    model.archives.forget()
    model.notice = nil
    nav.show(thread: 100)
    await settle(0.6)
}
