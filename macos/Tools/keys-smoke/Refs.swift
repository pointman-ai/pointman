import AppKit
import HTTPTypes
import OpenAPIRuntime
import SwiftUI

// Open a Reference… on whatever has the keys (MB-660; James, thread 22216 [22626]: "every place in the ui that references
// an object … should be clickable to go to that thing", and he drives the Mac by keys alone). Not a Tab stop per chip
// (loupe, thread 22629 [22787]): ⌥⌘L lists what the selection names, type to find one, Return opens it. One surface of
// each kind: a thread-list row (its thread), the sidebar's row (you, from its foot), a selected post (its task, its
// machine, its author), the open thread's header with no post selected (its channel). `KEYS_SMOKE_ONLY=refs` runs just
// these; with KEYS_SMOKE_SHOTS set, the picker on a post is kept as refs-picker-day.png and -night.png.

@MainActor func refsChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("refs: an API", false); return }
    let act = MacActions(model: model, nav: nav)
    func asked() -> RefSelection.Entry? { RefSelection.shared.asked }
    var fieldWaits = 0                                          // the last picker's, for each check's line
    func said() -> String {
        "asked \(asked().map { "\($0.title): \($0.targets.map(\.title))" } ?? "none"), keys in \(String(describing: nav.keysIn)), "
            + "path \(nav.detailPath), thread \(String(describing: nav.thread)), sidebar \(String(describing: nav.sidebar)), "
            + "notice \(model.notice ?? "none"), posts focus asked \(nav.postsFocus), "
            + "first responder \(window.firstResponder.map { String(describing: type(of: $0)) } ?? "none"), "
            + "sheet \(window.attachedSheet.map { "up, its keys in \($0.firstResponder.map { String(describing: type(of: $0)) } ?? "none")" } ?? "none"), "
            + "picker's field took the keys after \(fieldWaits) waits of 0.25 s"
    }
    /// keys into the sheet when one's up (the picker's field), else the window
    @MainActor func send(_ keys: String..., gap: Double = 0.3) async {
        for k in keys { await press(k, window: window.attachedSheet ?? window, gap: gap) }
    }
    /// ⌥⌘L: whether its picker came up, and for what. Up means its field has the keys, as a person sees its cursor: the
    /// field takes them a beat after the sheet shows (KeyPicker's onAppear and task), and a Return sent before that can go
    /// nowhere: likely why the header step failed now and then (MB-702: main and ddc83b8f failed it, 0969296b passed)
    @MainActor func openPicker() async -> RefSelection.Entry? {
        await press("opt+cmd+l", window: window, gap: 0.9)
        func typing() -> Bool { window.attachedSheet?.firstResponder is NSTextView }
        fieldWaits = 0
        for _ in 0..<12 where !typing() { await settle(0.25); fieldWaits += 1 }
        return typing() ? asked() : nil
    }
    @MainActor func backOut() async {
        if window.attachedSheet != nil { await send("escape", gap: 0.6) }
        window.attachedSheet.map { window.endSheet($0) }
        RefSelection.shared.asked = nil
        nav.detailPath = []
        model.notice = nil
        await settle(0.4)
    }

    // 1. a thread-list row: the keys in the list on the open channel's threads, its first selected; ⌥⌘L, Return on its
    // first reference, the thread itself
    nav.detailPath = []
    if nav.panels.zoomed != nil { nav.panels.toggleZoom() }
    nav.sidebar = .channel(3)
    await settle(1.2)
    nav.listFocus = true
    await settle(0.5)
    await press("g", "g", window: window, gap: 0.2)
    await settle(0.6)
    let rowThread = nav.thread
    nav.listFocus = true                                        // a row picked opens its thread; the keys stay in the list
    await settle(0.5)
    let row = await openPicker()
    let rowNames = row?.targets.first?.url == rowThread.map(Ref.thread)
    await send("enter", gap: 0.9)
    check("⌥⌘L on a thread-list row lists what it names, its thread first; Return opens it",
          nav.keysIn != .sidebar && rowThread != nil && row != nil && rowNames && nav.thread == rowThread && window.attachedSheet == nil,
          "row thread \(String(describing: rowThread)); \(said())")
    await backOut()

    // 2. the sidebar's row: you, from its foot, wherever its keys are; typing "you" and Return opens your profile
    nav.sidebarFocus = true
    await settle(0.6)
    let side = await openPicker()
    await send("y", "o", "u")
    await send("enter", gap: 0.9)
    for _ in 0..<12 where nav.detailPath.last == nil { await settle(0.25) }
    let me = model.me?.handle ?? "james"
    check("⌥⌘L in the sidebar lists its row's references and you; typing you and Return opens your profile",
          side?.scope == .sidebar && side?.targets.contains { $0.url == Ref.member(me) } == true && nav.detailPath.last == .profile(me),
          said())
    await backOut()

    // the thread Relay, as the typed GetThread answers it: Loupe's post from the machine studio, about PFE-12 and PFE-13
    func post(_ id: Int, _ text: String, by: Int, extra: [String: Any] = [:]) -> [String: Any] {
        let at = ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: 1_792_500_000 + Double(id % 100) * 60))
        var p: [String: Any] = ["id": "post_\(id)", "thread": ["id": "thr_160"], "author": ["id": "mem_\(by)"],
                                "createdAt": at, "blocks": [["text": ["markdown": text]]]]
        p.merge(extra) { _, new in new }
        return p
    }
    let head: [String: Any] = [
        "thread": ["id": "thr_160", "channel": ["id": "ch_3"], "title": "Relay", "createdAt": "2026-10-23T01:00:00Z", "replies": 2],
        "posts": [post(1600, "The relay's plan, for the board's traffic in Asia.", by: 9),
                  post(1601, "Its numbers are in: 38 ms from Singapore, 41 from Tokyo.", by: 6,
                       extra: ["machine": ["name": "studio"], "tasks": [["id": "task_12"], ["id": "task_13"]]]),
                  post(1602, "Thanks, switching it over.", by: 9)],
        "linked": ["members": [["id": "mem_9", "handle": "james", "name": "James Briggs", "kind": "KIND_PERSON"],
                               ["id": "mem_6", "handle": "loupe", "name": "Loupe", "kind": "KIND_AGENT"]],
                   "threads": [["id": "thr_160", "channel": ["id": "ch_3"], "title": "Relay"]],
                   "tasks": [["id": "task_12", "ref": "PFE-12", "title": "Ship the relay",
                              "state": ["name": "In progress", "category": "CATEGORY_ACTIVE"]],
                             ["id": "task_13", "ref": "PFE-13", "title": "Relay numbers",
                              "state": ["name": "Done", "category": "CATEGORY_DONE"]]]]]
    let json = { (o: [String: Any]) in (try? JSONSerialization.data(withJSONObject: o)) ?? Data() }
    let sent = Locked<[String]>([]), bodies = Locked<[String]>([])
    BoardV1.answer(api, with: TaskSmokeStub(sent: sent, bodies: bodies) { method, path in
        if path.hasSuffix("/me") {
            return (200, Data(#"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
        }
        if method == "GET", path.contains("/threads/thr_160"), !path.contains("/threads/thr_160/") { return (200, json(head)) }
        if method == "GET", path.contains("/follows") { return (200, Data("{}".utf8)) }
        if method == "PATCH", path.hasSuffix("/readState") { return (200, Data("{}".utf8)) }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
    _ = try? await model.workspaceID(BoardV1(api))
    nav.placeOf = { [weak model] in await model?.place(of: $0, thread: $1) }      // as the app sets it (MessageBoardMacApp)
    if let h = try? BoardV1.decode(Components.Schemas.GetThreadResponse.self, from: json(head)) {
        model.threadCache[160] = V1Models.detail(h)
    }
    model.adoptConfig(AppConfig(version: 971, values: [AppConfig.vimKey: .bool(false)]))
    nav.detailPath = []
    nav.show(thread: 160)
    window.makeFirstResponder(nil)
    await settle(1.2)

    /// the thread's posts with the keys, from its first down `down` posts
    @MainActor func onPost(_ down: Int) async {
        nav.detailPath = []
        await settle(0.4)
        nav.postsFocus = true
        await settle(0.5)
        await press("g", "g", window: window, gap: 0.2)
        for _ in 0..<down { await press("j", window: window) }
        await settle(0.4)
    }

    // 3. a selected post's machine: the Machines panel, at it. Before the card step, which leaves nothing in the window
    // holding the keys (an app gap: a card opened from the picker over the posts; the posts can't take the keys back)
    nav.detailPath = []
    nav.show(thread: 160)
    window.makeFirstResponder(nil)
    await settle(1.0)
    await onPost(1)
    _ = await openPicker()
    await send("s", "t", "u", "d", "i", "o")
    await send("enter", gap: 1.0)
    for _ in 0..<12 where !nav.panels.tree.leaves.contains(where: { $0.content == .list(.machines) }) { await settle(0.25) }
    let machines = nav.panels.tree.leaves.first { $0.content == .list(.machines) }
    check("typing its machine's name and Return opens the Machines panel at it", machines != nil, said())
    if let machines { nav.panels.close(machines.id) }
    await backOut()

    // 4. the same post: its author, its machine, its tasks; typing num (PFE-13's "Relay numbers") and Return opens its
    // card. Letters first: a digit with nothing typed picks that row
    await onPost(1)                                             // 1601, Loupe's
    let can = act.can("task.references")
    let onPostAsked = await openPicker()
    await shootRefs("refs-picker", window)
    let postNames = onPostAsked.map { e in
        [Ref.member("loupe"), Ref.machine("studio"), URL(string: "pointman://item/PFE-12")!, URL(string: "pointman://item/PFE-13")!]
            .allSatisfy { u in e.targets.contains { $0.url == u } }
    } ?? false
    await send("n", "u", "m")
    await send("enter", gap: 0.9)
    for _ in 0..<12 where nav.detailPath.last != .item("PFE-13") { await settle(0.25) }
    check("⌥⌘L on a selected post lists its author, its machine and its tasks; typing num and Return opens PFE-13's card",
          can && onPostAsked?.title == "Loupe's post" && postNames && nav.detailPath.last == .item("PFE-13"), said())
    await backOut()

    // 5. no post selected, the reply box with the keys: the thread's header, its channel first; Return opens the channel
    nav.show(thread: 160)
    await settle(0.6)
    nav.replyFocus = true
    await settle(0.6)
    let header = await openPicker()
    await send("enter", gap: 0.9)
    for _ in 0..<12 where nav.thread != nil { await settle(0.25) }
    check("⌥⌘L with no post selected lists the thread's header, its channel first; Return opens the channel",
          header?.title == "Relay" && header?.level == .header && header?.targets.first?.url == Ref.channel(3)
            && nav.sidebar == .channel(3) && nav.thread == nil, said())
    await backOut()

    nav.show(thread: 100)
    await settle(0.6)
}

/// The window with the picker up, by day and by night, into KEYS_SMOKE_SHOTS.
@MainActor private func shootRefs(_ name: String, _ window: NSWindow) async {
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
