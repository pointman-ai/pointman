import AppKit
import HTTPTypes
import OpenAPIRuntime
import SwiftUI

// A thread row's menu in a channel's thread list (MB-623; James, thread 649 [19295]: right-clicking "Bug reports" with its
// @2 gave only Copy Link): a row with mentions and Needs-you posts of yours offers Mark as Read, Mark Complete, Dismiss,
// then Archive (MB-638) and Copy Link; a read row only Archive and Copy Link. Mark as Read clears its @N and its channel's badge at once, with Undo, then
// reads the thread; core's list after has it read. ⇧⌘U does it on the selected row, ⌘⌫ and ⌘↩ dismiss or complete all of
// the selected thread's Needs-you posts. Its own window, model and stand-in core. `KEYS_SMOKE_ONLY=threadmenu` runs just
// these; with KEYS_SMOKE_SHOTS set, the menu on Bug reports and the Undo toast, by day and by night, as threadmenu-*.png.

/// The stand-in core for these checks: #board-eng's threads (read once core has had their read), and each act.
enum ThreadMenuCore {
    /// "PATCH /v1/workspaces/ws_1/threads/thr_1018/readState {"thread":{"value":"thr_1018"}}" (the typed calls, TYPES-11)
    static let acts = Locked<[String]>([])
    /// the threads core has had a read of
    static let read = Locked<Set<Int>>([])

    static let threads: [(id: Int, title: String, unread: Int, mentions: Int, ago: Double)] = [
        (17032, "MB-541 · voice calls with agents: the calls", 0, 0, 26 * 60),
        (1018, "Bug reports", 3, 2, 39 * 60),
        (7945, "Todos", 1, 1, 21 * 3600),
    ]

    static func answer(_ method: String, _ path: String, _ body: String) -> (Int, String) {
        if path.hasSuffix("/me") {
            return (200, #"{"me": {"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#)
        }
        if (method == "PATCH" && path.hasSuffix("/readState")) || path.hasSuffix("/needsYou:clear") || path.hasSuffix("/needRecords:dismiss") {
            acts.withLock { $0.append("\(method) \(path) \(body)".trimmingCharacters(in: .whitespaces)) }
            if path.hasSuffix("/readState"), let n = path.split(separator: "/").first(where: { $0.hasPrefix("thr_") }).flatMap({ Int($0.dropFirst(4)) }) {
                read.withLock { _ = $0.insert(n) }
            }
            return (200, "{}")
        }
        if method == "GET", path.hasSuffix(TypedJSON.path("/threads")) {   // ListThreads in #3 (its query cut off)
            let done = read.withLock { $0 }
            let now = Date().timeIntervalSince1970
            let items = threads.map { t -> String in
                let at = ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: now - t.ago))
                let unread = done.contains(t.id) ? 0 : t.unread, mentions = done.contains(t.id) ? 0 : t.mentions
                return #"{"id": {"value": "thr_\#(t.id)"}, "channel": {"value": "ch_3"}, "title": "\#(t.title)", "createdAt": "\#(at)", "lastPostAt": "\#(at)", "replies": 146, "startedBy": {"value": "mem_6"}, "preview": "Done: mac-m4 and nixos both run release 48's node", "unread": \#(unread), "mentions": \#(mentions)}"#
            }
            return (200, #"{"threads": [\#(items.joined(separator: ", "))], "linked": {"members": [{"id": {"value": "mem_6"}, "handle": "shipwright", "name": "Shipwright", "kind": "KIND_AGENT"}]}}"#)
        }
        return (503, #"{"error": {"code": "unavailable", "message": "core is resting"}}"#)
    }
}

private struct ThreadMenuTransport: ClientTransport {
    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        var sent = ""
        if let body, let data = try? await Data(collecting: body, upTo: 1 << 16),
           let value = try? JSONSerialization.jsonObject(with: data),
           let sorted = try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys]) {
            sent = String(decoding: sorted, as: UTF8.self)
        }
        let path = (baseURL.path + (request.path ?? "")).split(separator: "?", maxSplits: 1).first.map(String.init) ?? ""
        let (status, text) = ThreadMenuCore.answer(request.method.rawValue, path, sent)   // the list's GET has ?limit=
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(text))
    }
}

@MainActor func threadMenuChecks(model main: AppModel) async {
    ThreadMenuCore.acts.withLock { $0 = [] }
    ThreadMenuCore.read.withLock { $0 = [] }
    let api = API(baseURL: URL(string: "https://threadmenu-smoke.example")!, token: "keys-smoke-threadmenu")
    BoardV1.answer(api, with: ThreadMenuTransport())
    let model = AppModel(api: api)
    model.me = main.me
    model.members = main.members
    model.needsUndoFor = .milliseconds(700)
    _ = try? await model.workspaceID(BoardV1(api))
    model.channels = [decode(Channel.self, ["id": 3, "name": "board-eng", "kind": "channel", "created_at": 1, "unread": 2,
                                            "last_read": 0, "mentions": 3, "title": "board-eng"])]
    let now = Date().timeIntervalSince1970
    func post(_ id: Int, thread: Int, title: String, ago: Double) -> NeedsYouItem {
        let m = decode(Message.self, ["id": id, "channel_id": 3, "thread_id": thread, "author": member(6, "shipwright", "Shipwright"),
                                      "body": "@james which one?", "kind": "message", "meta": [:], "created_at": now - ago,
                                      "deleted": false, "reply_count": 0, "attachments": [], "attachment_count": 0, "reactions": [],
                                      "mentions": ["james"]])
        return NeedsYouItem(kind: "question", message: m, thread: ThreadRef(id: thread, title: title),
                            channel: ChannelBrief(id: 3, name: "board-eng", kind: "channel"))
    }
    model.keepNeedsYou([post(9201, thread: 1018, title: "Bug reports", ago: 40 * 60), post(9202, thread: 1018, title: "Bug reports", ago: 50 * 60),
                        post(9203, thread: 7945, title: "Todos", ago: 22 * 3600)])
    // a run blocked in Bug reports: core's record says its button opens that thread
    model.keepNeedsRecords([NeedRecord(id: "mac-m4/sessions/shipwright/permission", state: "blocked", kind: "permission",
                                       app: "claude-code", title: "Bash", msg: "git push origin main?", version: 5,
                                       updatedAt: now - 35 * 60, thread: 1018)])
    let nav = Navigator()
    let window = SmokeWindow(contentRect: NSRect(x: -9000, y: 300, width: 560, height: 520),
                             styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.contentView = NSHostingView(rootView: ThreadListView(channelId: 3)
        .overlay(alignment: .bottom) { NeedsUndoToast() }
        .animation(.smooth, value: model.readPending)
        .environment(model).environment(nav).lookScheme())
    window.orderFrontRegardless()
    window.makeKey()
    await settle(2.0)
    func all(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(all) }
    var table: NSTableView? { all(window.contentView!).compactMap { $0 as? NSTableView }.first }
    func acts() -> [String] { ThreadMenuCore.acts.withLock { $0 } }
    func shown(_ id: Int) -> ForumThread? { model.channelCache[3]?.first { $0.id == id }.map(model.shown) }
    func badge() -> [Int] { model.channels.first.map { [$0.unread, $0.mentions] } ?? [] }
    func said() -> String {
        let rows = (model.channelCache[3] ?? []).map(model.shown).map { "\($0.id) \($0.unread)/@\($0.mentions)" }
        return "rows \(rows), badge \(badge()), reads \(model.readPending.map { "\($0.target)" }), needs \(model.needsYou), notice \(model.notice ?? "-"), acts \(acts())"
    }
    @MainActor func until(_ done: () -> Bool) async { for _ in 0..<40 where !done() { await settle(0.15) } }
    /// the row selected as a click would, and the list given the keys
    @MainActor func select(_ id: Int) async {
        guard let i = model.channelCache[3]?.firstIndex(where: { $0.id == id }), let table else { return }
        table.selectRowIndexes([i], byExtendingSelection: false)
        nav.show(thread: id)
        window.makeFirstResponder(table)
        await settle(0.5)
    }

    check("threadmenu: the channel's threads, Bug reports with @2, two Needs-you posts of yours and a blocked run",
          table?.numberOfRows == 3 && shown(1018)?.mentions == 2 && model.needsItems(ThreadMenuRow(shown(1018)!)).count == 3,
          "\(said()), table rows \(table?.numberOfRows ?? -1)")

    // 1. the right-click on Bug reports: Mark as Read, Mark Complete, Dismiss, then Copy Link; on a read one, Copy Link
    let theme = UserDefaults.standard.string(forKey: Look.key)
    var bugMenu: OpenedMenu?
    for (look, named) in [("day", NSAppearance.Name.aqua), ("night", .darkAqua)] {
        UserDefaults.standard.set(look, forKey: Look.key)
        ActiveLook.shared.reload()
        window.appearance = NSAppearance(named: named)
        await settle(0.9)
        guard let table else { break }
        let base = capture(window)
        let r = table.rect(ofRow: 1)
        let opened = await rightClick(table, row: 1, window: window)
        bugMenu = bugMenu ?? opened
        if let base { saveShot(withMenu(base, opened, at: table.convert(NSPoint(x: r.minX + 60, y: r.midY), to: nil), in: window), "threadmenu-row-menu-\(look)") }
    }
    UserDefaults.standard.set(theme, forKey: Look.key)
    ActiveLook.shared.reload()
    window.appearance = nil
    await settle(0.4)
    check("a row with an @N and Needs-you posts: Mark as Read, Mark Complete, Dismiss, then Start a Call…, Archive (MB-638) and Copy Link",
          bugMenu?.items.map { $0.title } == ["Mark as Read", "Mark Complete", "Dismiss", "—", "Start a Call…", "Archive", "Copy Link"]
          && bugMenu?.items.allSatisfy { $0.enabled || $0.title == "—" } == true,            // a separator is never enabled
          "items \(bugMenu?.items.map { "\($0.title)\($0.enabled ? "" : " (off)")" } ?? []), drawn \(bugMenu?.image != nil)")
    var readMenu: OpenedMenu?
    if let t = table { readMenu = await rightClick(t, row: 0, window: window) }
    check("a read row with nothing waiting on you: only Start a Call…, Archive and Copy Link",
          readMenu?.items.map { $0.title } == ["Start a Call…", "Archive", "Copy Link"],
          "items \(readMenu?.items.map { $0.title } ?? [])")

    // 2. the menu's Mark as Read: the @2 and its unread go at once, the channel's badge with them, Undo offered; then the
    // thread's read, and core's list after has it read
    model.needsUndoFor = .seconds(20)
    if let t = table {
        let opened = await rightClick(t, row: 1, window: window)
        if let menu = opened.menu, let i = menu.items.firstIndex(where: { $0.title == "Mark as Read" }) { menu.performActionForItem(at: i) }
    }
    await settle(0.4)
    let atOnce = shown(1018).map { [$0.unread, $0.mentions] } == [0, 0] && badge() == [1, 1] && acts().isEmpty
        && model.readPending.count == 1
    await projectShoot("threadmenu-undo", window)
    model.needsUndoFor = .milliseconds(700)
    if let p = model.readPending.first { model.undoRead(p) }
    let undone = shown(1018)?.mentions == 2 && badge() == [2, 3]
    if let t = table {
        let opened = await rightClick(t, row: 1, window: window)
        if let menu = opened.menu, let i = menu.items.firstIndex(where: { $0.title == "Mark as Read" }) { menu.performActionForItem(at: i) }
    }
    await until { !acts().isEmpty && model.readPending.isEmpty }
    NotificationCenter.default.post(name: .refresh, object: nil)             // core's list again, as its thread.read brings it
    await until { model.channelCache[3]?.first { $0.id == 1018 }?.mentions == 0 }
    check("Mark as Read: the @2 and the badge at once, Undo puts them back, then the thread's read and core's list has it so",
          atOnce && undone && acts() == [#"PATCH \#(TypedJSON.path("/threads/thr_1018/readState")) {"thread":{"value":"thr_1018"}}"#] && shown(1018)?.mentions == 0
          && model.channelCache[3]?.first { $0.id == 1018 }?.unread == 0,
          "at once \(atOnce), undone \(undone), \(said())")
    var after: OpenedMenu?
    if let t = table { after = await rightClick(t, row: 1, window: window) }
    check("read now: its menu has no Mark as Read", after?.items.map { $0.title } == ["Mark Complete", "Dismiss", "—", "Start a Call…", "Archive", "Copy Link"],
          "items \(after?.items.map { $0.title } ?? [])")

    // 3. ⌘⌫ on the selected Bug reports: its two Needs-you posts and its blocked run dismissed, one Undo, then each call
    await select(1018)
    await press("cmd+delete", window: window, gap: 0.2)
    let both = model.needsPending.count == 3 && Set(model.needsPending.map(\.batch)).count == 1 && model.needsYou == 1
    await until { acts().count == 4 && model.needsPending.isEmpty }
    check("⌘⌫ on a selected thread: all of its Needs-you posts and records dismissed together, then each one's call",
          both && Set(acts().dropFirst()) == [#"POST \#(TypedJSON.path("/needsYou:clear")) {"post":{"value":"post_9201"},"reason":"REASON_DISMISSED"}"#,
                                              #"POST \#(TypedJSON.path("/needsYou:clear")) {"post":{"value":"post_9202"},"reason":"REASON_DISMISSED"}"#,
                                              #"POST \#(TypedJSON.path("/needRecords:dismiss")) {"record":{"value":"mac-m4\/sessions\/shipwright\/permission"},"version":"5"}"#],
          "together \(both), \(said())")

    // 4. ⇧⌘U on the selected Todos (@1): read at once, then its call; ⌘↩ marks its Needs-you post complete
    await select(7945)
    await press("shift+cmd+u", window: window, gap: 0.3)
    let todosAtOnce = shown(7945)?.mentions == 0 && badge() == [0, 0]
    await press("cmd+enter", window: window, gap: 0.2)
    await until { acts().count == 6 && model.readPending.isEmpty && model.needsPending.isEmpty }
    check("⇧⌘U marks the selected thread read at once, then reads it; ⌘↩ marks its Needs-you post complete",
          todosAtOnce && acts().contains(#"PATCH \#(TypedJSON.path("/threads/thr_7945/readState")) {"thread":{"value":"thr_7945"}}"#)
          && acts().contains(#"POST \#(TypedJSON.path("/needsYou:clear")) {"post":{"value":"post_9203"},"reason":"REASON_COMPLETE"}"#) && model.needsYou == 0,
          "at once \(todosAtOnce), \(said())")
    window.orderOut(nil)
}
