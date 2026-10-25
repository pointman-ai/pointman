import AppKit
import HTTPTypes
import OpenAPIRuntime
import SwiftUI

// Moving a task to another project on the Mac (MB-627; James, thread 5918 [19407]; keyboard-only, 5179 [5994]): on a
// board's selected card, ⌥⌘P asks which project (the others, its own left out) and Esc closes it asking nothing; typing
// "voi" and Return shows VOICE's epics, None first, under what the move changes, and Esc goes back to the projects; ↓ and
// Return sends one MoveTask (to, epic, its revision): the card and its subtasks leave the board, the notice
// says "PFE-12 is now VOICE-7", and its old ref still opens its card. An item.moved from elsewhere takes PFE-14 off the
// board; a refused move shows core's words, the card left where it was; the task's menu starts with Move to Project….
// `KEYS_SMOKE_ONLY=movetask` runs just these; with KEYS_SMOKE_SHOTS set, each step by day and by night as movetask-*.png.

/// The stand-in core's items for these checks, on the typed calls, changed as core changes them on a move (MB-625), and
/// each MoveTask asked of it with its body.
final class MoveTaskCore: @unchecked Sendable {
    struct Card { var n: Int; var ref: String; var title: String; var project = "PFE"; var level = "task"; var state = "Todo"
        var category = "todo"; var rank: String; var parent: String? = nil; var sprint: Int? = nil; var milestone: Int? = nil
        var revision = 1; var former: [String] = [] }

    static let cards = Locked<[Card]>([])
    static let next = Locked<[String: Int]>([:])
    /// "POST /v1/workspaces/ws_1/tasks/task_12:move {"epic":{"ref":"VOICE-3"},"revision":2,"task":{"id":{"value":"task_12"}},"to":{"key":"VOICE"}}"
    static let changes = Locked<[String]>([])
    /// the projects list: PFE alone until its board is open, so the sidebar's walk to it is taskclose's
    static let listsAll = Locked(false)
    static let refusal = "GTM is archived: restore it first"
    static let projects = [(1, "PFE", "Pointman for Editors"), (2, "VOICE", "Voice calls"), (3, "GTM", "Go to market")]

    static func reset() {
        cards.withLock {
            $0 = [Card(n: 12, ref: "PFE-12", title: "Ship the Singapore relay", state: "In progress", category: "active", rank: "a",
                       sprint: 9, milestone: 1, revision: 2),
                  Card(n: 13, ref: "PFE-13", title: "Relay costs on the dashboard", rank: "b"),
                  Card(n: 16, ref: "PFE-16", title: "Relay health checks", rank: "c", parent: "item_12"),
                  Card(n: 17, ref: "PFE-17", title: "Page on a dead relay", rank: "d", parent: "item_16"),
                  Card(n: 14, ref: "PFE-14", title: "Relay registry picks by latency", state: "In review", category: "review", rank: "e"),
                  Card(n: 30, ref: "VOICE-3", title: "Voice calls with agents", project: "VOICE", level: "epic", state: "In progress",
                       category: "active", rank: "a"),
                  Card(n: 32, ref: "VOICE-5", title: "Who's speaking", project: "VOICE", rank: "b")]
        }
        next.withLock { $0 = ["PFE": 18, "VOICE": 7, "GTM": 1] }
        changes.withLock { $0 = [] }
        listsAll.withLock { $0 = false }
    }

    /// what every answer links: the projects, and these tasks' summaries
    static func linked(tasks: [[String: Any]] = []) -> [String: Any] {
        TypedJSON.linked(tasks: tasks, projects: projects.map { TypedJSON.projectSummary($0.0, key: $0.1, title: $0.2) })
    }

    /// A card as ListTasks, GetTask and MoveTask answer it (an epic as ListEpics does): what it's under, its sprint and
    /// milestone by their ids, the refs it had.
    static func json(_ c: Card) -> [String: Any] {
        let pn = projects.first { $0.1 == c.project }?.0 ?? 1
        guard c.level == "task" else {
            var e = TypedJSON.epic(c.n, c.title, c.state, c.category, key: c.project, project: pn, rank: c.rank)
            e["ref"] = c.ref
            return e
        }
        var extra: [String: Any] = ["ref": c.ref]
        if let parent = c.parent, let p = BoardV1.idNumber(parent) {
            let epic = cards.withLock { all in all.first { "item_\($0.n)" == parent }?.level == "epic" }
            extra[epic ? "epic" : "parentTask"] = TypedJSON.id(epic ? "epic" : "task", p)
        }
        if let s = c.sprint { extra["sprint"] = TypedJSON.id("sprint", s) }
        if let m = c.milestone { extra["milestone"] = TypedJSON.id("milestone", m) }
        if !c.former.isEmpty { extra["pastRefs"] = c.former }
        return TypedJSON.task(c.n, c.title, c.state, c.category, key: c.project, project: pn, rank: c.rank, revision: c.revision,
                              work: ["owner": TypedJSON.id("mem", 5)], extra: extra)
    }

    /// a card by its typed id (`task_12`, `epic_30`), its ref, or a ref it had
    static func find(_ name: String, level: String = "task") -> Card? {
        cards.withLock { all in
            let mine = all.filter { $0.level == level }
            return mine.first { "\(level)_\($0.n)" == name || "item_\($0.n)" == name || $0.ref == name } ?? mine.first { $0.former.contains(name) }
        }
    }

    /// core's transfer: it and what's under it get the next refs there, sprint and milestone cleared
    static func move(_ id: String, to key: String, parent: String?) {
        var queue = [id], first = true
        while !queue.isEmpty {
            let at = queue.removeFirst()
            let n = next.withLock { n in defer { n[key, default: 1] += 1 }; return n[key, default: 1] }
            cards.withLock { all in
                guard let i = all.firstIndex(where: { "item_\($0.n)" == at }) else { return }
                all[i].former.append(all[i].ref)
                all[i].ref = "\(key)-\(n)"
                all[i].project = key
                all[i].sprint = nil
                all[i].milestone = nil
                all[i].revision += 1
                if first { all[i].parent = parent.flatMap { p in all.first { $0.ref == p }.map { "item_\($0.n)" } } }
                queue += all.filter { $0.parent == at }.map { "item_\($0.n)" }
            }
            first = false
        }
    }

    static func answer(_ method: String, _ path: String, _ body: String) -> (Int, Any) {
        let notFound = (404, ["error": ["code": "not_found", "message": "Not Found"]])
        let bare = path.split(separator: "?").first.map(String.init) ?? path
        let query = path.contains("?") ? String(path.split(separator: "?", maxSplits: 1)[1]) : ""
        let project = query.split(separator: "&").first { $0.hasPrefix("project=") }.map { String($0.dropFirst("project=".count)) }
        switch (method, bare) {
        case ("GET", TypedJSON.v1("/me")):
            return (200, TypedJSON.me)
        case ("GET", TypedJSON.path("/projects")):
            let listed = listsAll.withLock { $0 } ? projects : Array(projects.prefix(1))
            return (200, ["projects": listed.map { TypedJSON.project($0.0, key: $0.1, title: $0.2, rank: "\($0.0)") }])
        case ("GET", TypedJSON.path("/tasks")), ("GET", TypedJSON.path("/epics")):
            let level = bare.hasSuffix("/epics") ? "epic" : "task"
            let listed = cards.withLock { $0 }.filter { $0.project == project && $0.level == level }
            return (200, [level == "epic" ? "epics" : "tasks": listed.map(json), "linked": linked()])
        case ("GET", TypedJSON.path("/sprints")):
            return (200, ["sprints": [["id": TypedJSON.id("sprint", 9), "name": "Sprint 9", "team": "editors"]]])
        case ("GET", TypedJSON.path("/milestones")):
            return (200, ["milestones": [["id": TypedJSON.id("milestone", 1), "project": TypedJSON.id("project", 1), "slug": "beta",
                                          "title": "Beta"]]])
        case ("GET", TypedJSON.path("/posts")): return (200, ["posts": [Any]()])
        case ("GET", TypedJSON.path("/moves")): return (200, ["moves": [Any]()])
        case ("GET", TypedJSON.path("/threads")): return (200, ["threads": [Any]()])
        default: break
        }
        let parts = bare.dropFirst(TypedJSON.path("").count).split(separator: "/").map(String.init)   // tasks task_12|PFE-12[:move]
        guard parts.count == 2, ["tasks", "epics"].contains(parts[0]) else { return notFound }
        let level = parts[0] == "tasks" ? "task" : "epic"
        let segment = parts[1].split(separator: ":").map(String.init)
        guard let c = find(segment[0], level: level) else { return notFound }
        switch (method, segment.count > 1 ? segment[1] : nil) {
        case ("GET", nil):
            return (200, [level: json(c), "linked": linked()])
        case ("POST", "move"?):
            changes.withLock { $0.append("POST \(bare) \(body)") }
            let o = (try? JSONSerialization.jsonObject(with: Data(body.utf8))) as? [String: Any] ?? [:]
            guard let key = (o["to"] as? [String: Any])?["key"] as? String else {
                return (400, ["error": ["code": "invalid_request", "message": "to: a project"]])
            }
            if key == "GTM" { return (400, ["error": ["code": "invalid_request", "message": refusal]]) }
            if let sent = o["revision"] as? Int, sent != c.revision {
                return (409, ["error": ["code": "conflict", "message": "changed since revision \(sent): it's at \(c.revision) (revision \(c.revision))"]])
            }
            move("item_\(c.n)", to: key, parent: (o["epic"] as? [String: Any])?["ref"] as? String)
            return find("item_\(c.n)").map { (200, ["task": json($0), "linked": linked()]) } ?? notFound
        default:
            return notFound
        }
    }
}

/// Core's answers from MoveTaskCore, each request's body (one line, its keys sorted).
private struct MoveTaskTransport: ClientTransport {
    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        var sent = ""
        if let body, let data = try? await Data(collecting: body, upTo: 1 << 16),
           let value = try? JSONSerialization.jsonObject(with: data),
           let sorted = try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys]) {
            sent = String(decoding: sorted, as: UTF8.self)
        }
        let (status, answer) = MoveTaskCore.answer(request.method.rawValue, baseURL.path + (request.path ?? ""), sent)
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(TypedJSON.data(answer)))
    }
}

@MainActor func moveTaskChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("movetask: an API", false); return }
    let configBefore = model.config
    MoveTaskCore.reset()
    BoardV1.answer(api, with: MoveTaskTransport())
    _ = try? await model.workspaceID(BoardV1(api))
    var own = configBefore ?? AppConfig()
    own.values[SidebarLayout.itemsKey] = .array([.string("today"), .string("projects"), .string("board")])
    model.config = own
    await model.projects.loadProjects(api, ws: "ws_1")
    UserDefaults.standard.set(ProjectView.board.rawValue, forKey: "projectView")
    while nav.panels.count > 1, let other = nav.panels.tree.leaves.last { nav.panels.close(other.id) }
    nav.sidebar = .channel(3)
    nav.show(thread: 100)
    nav.detailPath = []
    model.notice = nil
    window.makeFirstResponder(nil)
    await settle(1.0)
    let projects = model.projects
    func changes() -> [String] { MoveTaskCore.changes.withLock { $0 } }
    func card(_ n: Int) -> BoardV1.Item? { projects.items["item_\(n)"] }
    func onBoard(_ key: String) -> [String] { (projects.boards[key] ?? []).compactMap { projects.items[$0]?.ref } }
    func said() -> String {
        "key task \(projects.keyTask ?? "-"), asked \(model.taskAsked.map { "\($0.kind) \($0.name) \($0.project ?? "-")" } ?? "-"), "
            + "sheet \(window.attachedSheet.map { "\(type(of: $0))" } ?? "none"), notice \(model.notice ?? "-"), PFE \(onBoard("PFE")), "
            + "changes \(changes())"
    }
    @MainActor func toSidebar() async {
        for _ in 0..<3 {
            await press("opt+cmd+1", window: window, gap: 0.6)
            for _ in 0..<8 where nav.keysIn != .sidebar { await settle(0.25) }
            if nav.keysIn == .sidebar { return }
        }
    }
    @MainActor func shoot(_ name: String) async {
        await projectShoot("movetask-\(name)", window)
        if let sheet = window.attachedSheet { await projectShoot("movetask-\(name)-sheet", sheet) }
    }
    /// the arrows on the board until the keys' card is `n`
    @MainActor func select(_ n: Int, by keys: [String]) async {
        for k in keys where projects.keyTask != "item_\(n)" { await press(k, window: window, gap: 0.35) }
    }
    /// keys into the sheet when one's up (the picker's field), else the window
    @MainActor func send(_ keys: String..., gap: Double = 0.3) async {
        for k in keys { await press(k, window: window.attachedSheet ?? window, gap: gap) }
    }

    // PFE's board in the thread's place, the keys on its cards; then every project listed, as core lists them
    await toSidebar()
    await press("k", "k", window: window, gap: 0.4)
    await press("enter", window: window, gap: 0.8)
    for _ in 0..<20 where projects.boards["PFE"] == nil { await settle(0.25) }
    await settle(1.0)
    MoveTaskCore.listsAll.withLock { $0 = true }
    await projects.loadProjects(api, ws: "ws_1")
    await press("down", window: window, gap: 0.5)
    await select(12, by: ["right", "left", "right", "up"])
    let act = MacActions(model: model, nav: nav)
    check("⌥⌘P acts on the board's selected card (PFE-12)", projects.keyTask == "item_12" && act.can("task.move_project"), said())
    await shoot("board-before")

    // ⌥⌘P: which project, its own left out; Esc closes it asking nothing
    await press("opt+cmd+p", window: window, gap: 0.9)
    let rows = projects.moveProjects(for: "item_12").map(\.id)
    let asking = model.taskAsked?.kind == .move && model.taskAsked?.item == "item_12" && model.taskAsked?.project == nil
        && window.attachedSheet != nil && rows == ["VOICE", "GTM"]
    await shoot("projects")
    await send("escape", gap: 0.8)
    check("⌥⌘P asks which project (VOICE, GTM: PFE left out), and Esc closes it asking nothing",
          asking && model.taskAsked == nil && window.attachedSheet == nil && changes().isEmpty, "rows \(rows); \(said())")

    // again: "voi" and Return, VOICE's epics under what changes; Esc goes back to the projects, the sheet still up
    await press("opt+cmd+p", window: window, gap: 0.9)
    await send("v", "o", "i", gap: 0.25)
    await send("enter", gap: 0.8)
    let line = projects.moveLine("item_12", to: "VOICE")
    let epics = model.taskAsked?.project == "VOICE" && window.attachedSheet != nil
        && projects.moveEpics(in: "VOICE").map(\.id) == [MovePicker.none, "VOICE-3"]
        && line == "PFE-12 gets a VOICE ref, its sprint and milestone are cleared, its 2 subtasks move with it"
    await shoot("epics")
    await send("escape", gap: 0.8)
    check("typing voi and Return shows VOICE's epics (None first) under what changes, and Esc goes back to the projects",
          epics && model.taskAsked?.kind == .move && model.taskAsked?.project == nil && window.attachedSheet != nil
          && changes().isEmpty, "line \(line); \(said())")

    // "voi", Return, ↓ to VOICE-3, Return: one MoveTask, and the card and its subtasks are VOICE's
    await send("v", "o", "i", gap: 0.25)
    await send("enter", gap: 0.8)
    await send("down", gap: 0.4)
    await send("enter", gap: 0.8)
    for _ in 0..<20 where card(12)?.ref != "VOICE-7" || card(17)?.ref != "VOICE-9" { await settle(0.25) }
    await settle(0.6)
    check("↓ and Return moves it under VOICE-3: one MoveTask with its revision, \"PFE-12 is now VOICE-7\", it and its subtasks off PFE's board",
          changes() == [#"POST \#(TypedJSON.path("/tasks/task_12:move")) {"epic":{"ref":"VOICE-3"},"revision":2,"task":{"id":{"value":"task_12"}},"to":{"key":"VOICE"}}"#]
          && window.attachedSheet == nil && model.taskAsked == nil && model.notice == "PFE-12 is now VOICE-7"
          && card(12)?.projectKey == "VOICE" && card(12)?.sprintName == nil && card(16)?.ref == "VOICE-8" && card(17)?.ref == "VOICE-9"
          && onBoard("PFE").sorted() == ["PFE-13", "PFE-14"], said())
    await shoot("moved")

    // its old ref still opens its card, as a link to PFE-12 does
    nav.open(.item("PFE-12"))
    await settle(1.2)
    check("PFE-12 still opens its card, now VOICE-7", projects.item("PFE-12")?.ref == "VOICE-7" && nav.detailPath == [.item("PFE-12")],
          "path \(nav.detailPath); \(said())")
    await shoot("old-ref")
    nav.detailPath = []
    await settle(0.6)

    // a move made elsewhere (item.moved to another project): PFE-14 leaves the board
    MoveTaskCore.move("item_14", to: "VOICE", parent: nil)
    if let moved = MoveTaskCore.find("item_14") {
        var move = TypedJSON.move(14, task: 14, from: ("In review", "review"), to: ("In review", "review"), by: 6, at: "2026-10-23T11:00:00Z")
        move["fromProject"] = TypedJSON.id("project", 1)
        move["toProject"] = TypedJSON.id("project", 2)
        move["oldRef"] = "PFE-14"
        let summary: [String: Any] = ["id": TypedJSON.id("task", 14), "ref": moved.ref, "title": moved.title,
                                      "state": TypedJSON.state(moved.state, moved.category)]
        if let event = TypedJSON.event("ev_900", "item.moved", ["task": MoveTaskCore.json(moved), "move": move],
                                       linked: MoveTaskCore.linked(tasks: [summary])) {
            model.apply([event])
        }
    }
    await settle(0.8)
    check("an item.moved from elsewhere takes PFE-14 off PFE's board, and PFE-14 still finds it",
          onBoard("PFE") == ["PFE-13"] && projects.item("PFE-14")?.ref == "VOICE-10", said())
    await shoot("event")

    // a refused move: core's words, the card where it was
    model.notice = nil
    await select(13, by: ["left", "up", "down", "left", "right"])
    await press("opt+cmd+p", window: window, gap: 0.9)
    await send("g", "t", "m", gap: 0.25)
    await send("enter", gap: 0.8)
    await send("enter", gap: 0.8)
    for _ in 0..<20 where model.notice == nil { await settle(0.25) }
    await settle(0.4)
    check("a refused move shows core's words, the card left on PFE's board",
          model.notice == "Couldn't move PFE-13: \(MoveTaskCore.refusal)" && card(13)?.ref == "PFE-13" && onBoard("PFE") == ["PFE-13"]
          && changes().last == #"POST \#(TypedJSON.path("/tasks/task_13:move")) {"revision":1,"task":{"id":{"value":"task_13"}},"to":{"key":"GTM"}}"#, said())
    await shoot("refused")

    // the task's menu (its card's ⋯, a card's menu, My work, the Schedule and Timeline rows): Move to Project… first
    model.notice = nil
    guard let pfe13 = card(13) else { check("movetask: PFE-13 on the board", false, said()); return }
    let menu = NSHostingMenu(rootView: TaskCloseItems(item: pfe13).environment(model))
    menu.update()
    await settle(0.4)
    let titles = menu.items.filter { !$0.isSeparatorItem }.map(\.title)
    if let i = menu.items.firstIndex(where: { $0.title == "Move to Project…" }) { menu.performActionForItem(at: i) }
    await settle(0.9)
    check("a task's menu starts with Move to Project…, which asks which project",
          titles == ["Move to Project…", "Close as", "Delete…"] && model.taskAsked?.kind == .move && model.taskAsked?.item == "item_13"
          && window.attachedSheet != nil, "menu \(titles); \(said())")
    await shoot("menu")
    await send("escape", gap: 0.8)

    await press("escape", window: window, gap: 0.4)
    model.taskAsked = nil
    model.notice = nil
    while nav.panels.count > 1, let other = nav.panels.tree.leaves.first(where: { $0.content?.kind != .thread }) { nav.panels.close(other.id) }
    if nav.panels.focusedPanel?.content?.kind == .project { nav.show(thread: 100) }
    model.config = configBefore
    await settle(0.6)
}
