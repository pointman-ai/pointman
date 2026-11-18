import AppKit
import HTTPTypes
import OpenAPIRuntime
import SwiftUI

// What a post and the sidebar name opens it, by keys too (MB-610; James, thread 2141 [18715]: "every reference item (in
// general everywhere) should be clickable to open that referenced object", and [18716]: "we have notification alerts,
// these refer to a specific message but I can't click to go straight to the notified messages"). Against a core of its
// own: c3 with @2, the two posts in its thread Relay that mention James listed by core (MB-611), a reply quoting one and
// one about a task. @ on c3's row opens the first mention at its post, @ again the next; on a selected post P opens
// its author's profile, U goes to the post it answers, T its task, W the workflow it links (MB-657). `KEYS_SMOKE_ONLY=refposts` runs just these; with
// KEYS_SMOKE_SHOTS set, the window with the first mention open is kept as refposts-badge-day.png and -night.png, and
// with the workflow's post selected as refposts-workflow-day.png and -night.png.

@MainActor func refPostsChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("refposts: an API", false); return }
    let sent = Locked<[String]>([]), bodies = Locked<[String]>([])
    // thread 160 as the typed GetThread answers it (TYPES-11): its posts, what's around them (whom their words name) and Linked
    func post(_ id: Int, _ text: String, by: Int, extra: [String: Any] = [:]) -> [String: Any] {
        let at = ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: 1_792_500_000 + Double(id % 100) * 60))
        var p: [String: Any] = ["id": "post_\(id)", "thread": ["id": "thr_160"], "author": ["id": "mem_\(by)"],
                                "createdAt": at, "blocks": [["text": ["markdown": text]]]]
        p.merge(extra) { _, new in new }
        return p
    }
    func names(_ id: Int) -> [String: Any] {   // "@james" at the start of its words
        ["post": ["id": "post_\(id)"], "refs": [["start": 0, "end": 6, "written": "@james", "object": ["member": ["id": "mem_9"]]]]]
    }
    let asked = "@james the relay is up in Singapore: can you look before I switch the board to it?"
    let head: [String: Any] = [
        "thread": ["id": "thr_160", "channel": ["id": "ch_3"], "title": "Relay", "createdAt": "2026-10-23T01:00:00Z", "replies": 5],
        "posts": [post(1600, "The relay's plan, for the board's traffic in Asia.", by: 9),
                  post(1601, asked, by: 6),
                  post(1602, "Looking now.", by: 9, extra: ["replyTo": ["id": "post_1601"]]),
                  post(1603, "@james its numbers are in: 38 ms from Singapore, 41 from Tokyo.", by: 6,
                       extra: ["tasks": [["id": "task_12"], ["id": "task_13"]]]),    // and names PFE-13 (MB-618; `tasks` since EXT-83)
                  post(1604, "Thanks, switching it over.", by: 9),
                  post(1605, "The canary flow_12 failed again: pointman://workflow/flow_12?run=flowrun_3", by: 6)],   // MB-657
        "activity": [names(1601), names(1603)],
        "linked": ["members": [["id": "mem_9", "handle": "james", "name": "James Briggs", "kind": "KIND_PERSON"],
                               ["id": "mem_6", "handle": "loupe", "name": "Loupe", "kind": "KIND_AGENT"]],
                   "threads": [["id": "thr_160", "channel": ["id": "ch_3"], "title": "Relay"]],
                   "posts": [["id": "post_1601", "thread": ["id": "thr_160"], "author": ["id": "mem_6"], "preview": asked]],
                   "tasks": [["id": "task_12", "ref": "PFE-12", "title": "Ship the relay",
                              "state": ["name": "In progress", "category": "CATEGORY_ACTIVE"]],
                             ["id": "task_13", "ref": "PFE-13", "title": "Relay numbers",
                              "state": ["name": "Done", "category": "CATEGORY_DONE"]]],
                   // the workflow 1605 names, as core's MB-657 links it
                   "workflows": [["id": "flow_12", "name": "canary", "title": "Canary", "on": true,
                                  "lastRun": "STATE_FAILED", "lastRunAt": "2026-10-26T14:00:00Z"]],
                   "workflowRuns": [["id": "flowrun_3", "workflow": ["id": "flow_12"], "state": "STATE_FAILED",
                                     "at": "2026-10-26T14:00:00Z"]]]]
    let json = { (o: [String: Any]) in (try? JSONSerialization.data(withJSONObject: o)) ?? Data() }
    BoardV1.answer(api, with: TaskSmokeStub(sent: sent, bodies: bodies) { method, path in
        if path.hasSuffix("/me") {
            return (200, Data(#"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
        }
        if method == "GET", path.contains("/channels/ch_3/mentions") {           // core's list of them (MB-611)
            return (200, json(["unreadMentions": [["post": ["id": "post_1601"], "thread": ["id": "thr_160"]],
                                                  ["post": ["id": "post_1603"], "thread": ["id": "thr_160"]]]]))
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
    model.adoptConfig(AppConfig(version: 970, values: [AppConfig.vimKey: .bool(false)]))
    let channelsBefore = model.channels
    if let i = model.channels.firstIndex(where: { $0.id == 3 }) {
        model.channels[i].mentions = 2
        model.channels[i].unread = 1
    }
    if nav.panels.zoomed != nil { nav.panels.toggleZoom() }
    if let main = nav.panels.tree.leaves.first(where: { $0.content?.isMainThread == true }) { nav.panels.focus(main.id) }
    nav.closeRoutes()
    nav.show(thread: 100)                                       // another thread open, c3's row the sidebar's
    nav.sidebar = .channel(3)
    window.makeFirstResponder(nil)
    await settle(1.0)

    // @ on c3's row: its first mention of you that you haven't seen, at the post; @ again, the next
    nav.sidebarFocus = true
    await settle(0.5)
    await press("shift+2", window: window)
    for _ in 0..<24 where nav.focus != 1601 { await settle(0.25) }
    let first = (nav.thread, nav.focus)
    let fetched = sent.withLock { $0 }.filter { $0.contains("/channels/ch_3/") }
    await settle(1.2)
    await shootRefPosts("refposts-badge", window)
    nav.sidebarFocus = true
    await settle(0.5)
    await press("shift+2", window: window)
    for _ in 0..<24 where nav.focus != 1603 { await settle(0.25) }
    let second = (nav.thread, nav.focus)
    check("@ on a channel's row opens its first mention of you that you haven't seen, at the post; @ again the next, as its @N does",
          first.0 == 160 && first.1 == 1601 && second.0 == 160 && second.1 == 1603
            && fetched.contains { $0.hasPrefix("GET") && $0.contains("/channels/ch_3/mentions") },
          "first \(String(describing: first)), then \(String(describing: second)), asked \(fetched), notice \(model.notice ?? "none")")

    /// the thread's posts with the keys, from its first down `down` posts
    @MainActor func onPost(_ down: Int) async {
        nav.closeRoutes()
        model.notice = nil
        await settle(0.5)
        nav.postsFocus = true
        await settle(0.5)
        await press("g", "g", window: window, gap: 0.2)
        for _ in 0..<down { await press("j", window: window) }
        await settle(0.3)
    }
    // the post keys on Relay, open whatever the @ checks did
    nav.closeRoutes()
    nav.show(thread: 160)
    window.makeFirstResponder(nil)
    await settle(1.0)
    // P on a post: its author's profile, over the thread, as a click on their name or face opens it
    await onPost(1)                                             // 1601, Loupe's
    await press("p", window: window)
    for _ in 0..<12 where nav.lastRoute != .profile("loupe") { await settle(0.25) }
    check("P on a selected post opens its author's profile, as their name and face do",
          nav.lastRoute == .profile("loupe") && nav.thread == 160, "path \(nav.routes), thread \(String(describing: nav.thread))")

    // U on a reply: the post it answers (its quote's), so P there opens that post's author, not the reply's. U picks
    // that post only once its jump has placed itself (go(to:) → land: 0.3 s for a first jump, then two 0.3 s passes),
    // so P waits past that; a slow Mac gets a longer wait, each from the reply again. The smoke can't read the thread's
    // selection, so the detail says which wait it took: a slip from 1.2 s towards 3 s is a slower U, seen in the log
    var up = nav.lastRoute
    var landedBy: Double?
    for wait in [1.2, 2.0, 3.0] {
        await onPost(2)                                         // 1602, James's, quoting 1601
        await press("u", window: window, gap: wait)
        await press("p", window: window)
        for _ in 0..<12 where nav.lastRoute == nil { await settle(0.25) }
        up = nav.lastRoute
        if up == .profile("loupe") { landedBy = wait; break }
    }
    await onPost(4)                                             // 1604: answers none
    await press("u", window: window, gap: 0.6)
    check("U on a reply goes to the post it answers, as its quote does; on one that answers none, it says so",
          up == .profile("loupe") && model.notice == "That post doesn't answer another",
          "U landed by \(landedBy.map { "\($0) s" } ?? "none of 1.2, 2, 3 s"), P after U \(String(describing: up)), "
            + "notice \(model.notice ?? "none")")

    // T on a post about a task: its task's card, as its chip opens it
    await onPost(3)                                             // 1603, about PFE-12
    await press("t", window: window)
    for _ in 0..<12 where nav.lastRoute != .item("PFE-12") { await settle(0.25) }
    check("T on a selected post opens the task its first chip names (of two: MB-618)", nav.lastRoute == .item("PFE-12"), "path \(nav.routes)")

    // W on a post that links a workflow (MB-657): the Workflows panel, its editor on the workflow, as its pill opens it;
    // on one that links none, it says so
    nav.closeRoutes()
    nav.cardKeys = false
    let panelsBefore = nav.panels.count
    await onPost(5)                                             // 1605: flow_12, and its run 3
    await shootRefPosts("refposts-workflow", window)            // its pills, by day and night
    await press("w", window: window)
    for _ in 0..<16 where window.attachedSheet == nil { await settle(0.25) }
    let workflowPanel = nav.panels.tree.leaves.contains { $0.content == .list(.workflows) }
    let sheet = window.attachedSheet != nil
    window.attachedSheet.map { window.endSheet($0) }
    await settle(0.6)
    if let wf = nav.panels.tree.leaves.first(where: { $0.content == .list(.workflows) }), nav.panels.count > panelsBefore {
        nav.panels.close(wf.id)
    }
    nav.show(thread: 160)
    await onPost(4)                                             // 1604: no workflow
    await press("w", window: window, gap: 0.6)
    check("W on a selected post opens the workflow it links in the Workflows panel, its editor on it, as its pill does; "
          + "on one that links none, it says so",
          workflowPanel && sheet && WorkflowStates.shared.asked == nil && model.notice == "That post doesn't link a workflow",
          "panel \(workflowPanel), sheet \(sheet), ask left \(String(describing: WorkflowStates.shared.asked)), notice \(model.notice ?? "none")")

    nav.closeRoutes()
    nav.cardKeys = false
    model.notice = nil
    model.channels = channelsBefore
    nav.show(thread: 100)
    await settle(0.6)
}

/// The window by day and by night, into KEYS_SMOKE_SHOTS.
@MainActor private func shootRefPosts(_ name: String, _ window: NSWindow) async {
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
