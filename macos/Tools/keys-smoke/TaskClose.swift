import AppKit
import HTTPTypes
import OpenAPIRuntime
import SwiftUI

// Closing and deleting a task on the Mac (MB-576; James, thread 2141 [17201]; keyboard-only, 5179 [5994]): on a board's
// selected card, ⌥⌘X closes it as not needed and ⌥⌘↩ as done; ⌥⌘O asks which task it duplicates (the board's others,
// itself left out), Esc backs out, typing its number and Return closes it as a duplicate of that one; ⌥⌘⌫ asks once,
// naming it, Esc leaves it and Return deletes it; core's refusal shows in its words, the card left where it was. A
// card's ⋯ has Close as › Done / Not needed / Duplicate of… and Delete…. `KEYS_SMOKE_ONLY=taskclose` runs just these;
// with KEYS_SMOKE_SHOTS set, each step by day and by night as taskclose-*.png.

/// The stand-in core's tasks for these checks: PFE's cards as they are now (moved, closed, deleted), and each change
/// asked of it with its body, as the typed calls send them (TYPES-11).
final class TaskCloseCore: @unchecked Sendable {
    struct Card { var n: Int; var title: String; var state: String; var category: String; var rank: String
        var outcome: String? = nil; var duplicateOf: Int? = nil; var revision = 1 }

    static let cards = Locked<[Card]>([])
    /// "POST /v1/workspaces/ws_1/tasks/task_13:transition {"outcome":"OUTCOME_NOT_PLANNED",…}"
    static let changes = Locked<[String]>([])
    static let refusal = "PFE-15 has items under it: move or delete those first"

    static func reset() {
        cards.withLock {
            $0 = [Card(n: 13, title: "Relay costs on the dashboard", state: "Todo", category: "todo", rank: "b"),
                  Card(n: 14, title: "Cost guard for stuck streams", state: "Todo", category: "todo", rank: "c"),
                  Card(n: 12, title: "Ship the Singapore relay", state: "In progress", category: "active", rank: "a"),
                  Card(n: 15, title: "Relay registry picks by latency", state: "In review", category: "review", rank: "d"),
                  Card(n: 11, title: "Relays for the editors' Macs", state: "Done", category: "done", rank: "e", outcome: "OUTCOME_COMPLETED")]
        }
        changes.withLock { $0 = [] }
    }

    static func task(_ c: Card) -> [String: Any] {
        var work: [String: Any] = ["owner": TypedJSON.id("mem", 5), "ready": true]
        if let outcome = c.outcome { work["outcome"] = outcome }
        return TypedJSON.task(c.n, c.title, c.state, c.category, rank: c.rank, revision: c.revision, work: work,
                              extra: c.duplicateOf.map { ["duplicateOf": TypedJSON.id("task", $0)] } ?? [:])
    }

    /// What its answers link: the people, PFE, and every card's summary (a duplicate's original among them).
    static func linked() -> [String: Any] {
        TypedJSON.linked(tasks: cards.withLock { $0 }.map { TypedJSON.taskSummary($0.n, $0.title, $0.state, $0.category) },
                         projects: [TypedJSON.projectSummary(1, key: "PFE", title: "Pointman for Editors")])
    }

    static func answer(_ method: String, _ path: String, _ body: String) -> (Int, Data) {
        let bare = path.split(separator: "?").first.map(String.init) ?? path
        // the tasks' changes only: a pane's layout and the app's timings go through the typed client too now
        if method != "GET", bare.hasPrefix(TypedJSON.path("/tasks")) {
            changes.withLock { $0.append("\(method) \(path) \(body)".trimmingCharacters(in: .whitespaces)) }
        }
        let named = bare.hasPrefix(TypedJSON.path("/tasks/")) ? String(bare.dropFirst(TypedJSON.path("/tasks/").count)) : nil
        let verb = named?.split(separator: ":").dropFirst().first.map(String.init)
        let n = named.flatMap { Int($0.split(separator: ":")[0].replacingOccurrences(of: "task_", with: "").replacingOccurrences(of: "PFE-", with: "")) }
        let notFound = (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        if path.hasSuffix("/me") {
            return (200, Data(#"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "example", "name": "Example", "role": "ROLE_OWNER"}]}}"#.utf8))
        }
        switch (method, verb) {
        case ("GET", nil) where bare == TypedJSON.path("/projects") && path.contains("archived=true"):
            return (200, Data("{}".utf8))                    // none archived: ListProjects takes the archived ones by its query
        case ("GET", nil) where bare == TypedJSON.path("/projects"):
            return (200, TypedJSON.data(["projects": [TypedJSON.project(1, key: "PFE", title: "Pointman for Editors")]]))
        case ("GET", nil) where bare == TypedJSON.path("/tasks"):
            return (200, TypedJSON.data(["tasks": cards.withLock { $0 }.map(task), "linked": linked()]))
        case ("GET", nil) where named != nil:
            guard let n, let c = cards.withLock({ $0.first { $0.n == n } }) else { return notFound }
            return (200, TypedJSON.data(["task": task(c), "linked": linked()]))
        case ("GET", _) where bare.hasPrefix(TypedJSON.path("/tasks")) || bare.contains("/follows")
                || ["/posts", "/moves", "/epics", "/sprints", "/milestones"].contains(where: { bare == TypedJSON.path($0) }):
            return (200, Data("{}".utf8))           // the epics, a task's posts and moves, the sprints and milestones: none
        // the app's other reads (its channels, inbox, threads) aren't answered empty: a refresh that lands after this
        // stand-in took over would leave the sidebar without channel 3, and the open channel gone opens Today (MB-729)
        case ("POST", "transition"?):
            let o = (try? JSONSerialization.jsonObject(with: Data(body.utf8))) as? [String: Any] ?? [:]
            guard let n, let i = cards.withLock({ $0.firstIndex { $0.n == n } }) else { return notFound }
            let from = cards.withLock { $0[i] }
            let original = ((o["duplicateOf"] as? [String: Any])?["name"] as? String).flatMap { Int($0.replacingOccurrences(of: "PFE-", with: "")) }
            cards.withLock {
                $0[i].state = "Done"; $0[i].category = "done"; $0[i].outcome = o["outcome"] as? String ?? "OUTCOME_COMPLETED"
                if let original { $0[i].duplicateOf = original }
                $0[i].revision += 1
            }
            let moved = cards.withLock { $0[i] }
            return (200, TypedJSON.data(["task": task(moved), "linked": linked(),
                                         "move": TypedJSON.move(n, task: n, from: (from.state, from.category), to: ("Done", "done"))]))
        case ("DELETE", nil) where named != nil:
            if n == 15 { return (409, Data(#"{"error": {"code": "conflict", "message": "\#(refusal)"}}"#.utf8)) }
            cards.withLock { $0.removeAll { $0.n == n } }
            return (200, Data("{}".utf8))
        default:
            return notFound
        }
    }
}

/// Core's answers from TaskCloseCore, each request's body as one line, its keys sorted.
private struct TaskCloseTransport: ClientTransport {
    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        var sent = ""
        if let body, let data = try? await Data(collecting: body, upTo: 1 << 16),
           let value = try? JSONSerialization.jsonObject(with: data),
           let sorted = try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys]) {
            sent = String(decoding: sorted, as: UTF8.self)
        }
        let (status, data) = TaskCloseCore.answer(request.method.rawValue, baseURL.path + (request.path ?? ""), sent)
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(data))
    }
}

@MainActor func taskCloseChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("taskclose: an API", false); return }
    let configBefore = model.config
    TaskCloseCore.reset()
    BoardV1.answer(api, with: TaskCloseTransport())
    _ = try? await model.workspaceID(BoardV1(api))
    var own = configBefore ?? AppConfig()
    own.values[SidebarLayout.itemsKey] = .array([.string("today"), .string("projects"), .string("board")])
    model.config = own
    await model.projects.loadProjects(api, ws: "ws_1")
    UserDefaults.standard.set(ProjectView.board.rawValue, forKey: "projectView")
    while nav.panels.count > 1, let other = nav.panels.tree.leaves.last { nav.panels.close(other.id) }
    nav.sidebar = .channel(3)
    nav.show(thread: 100)
    window.makeFirstResponder(nil)
    await settle(1.0)
    let projects = model.projects
    func changes() -> [String] { TaskCloseCore.changes.withLock { $0 } }
    func card(_ n: Int) -> BoardV1.Item? { projects.items["item_\(n)"] }
    func said() -> String {
        let cards = (projects.boards["PFE"] ?? []).compactMap { projects.items[$0] }
            .map { "\($0.ref ?? "?") \($0.category)\($0.outcome.map { "/\($0)" } ?? "")" }
        return "key task \(projects.keyTask ?? "-"), asked \(model.taskAsked.map { "\($0.kind) \($0.name)" } ?? "-"), "
            + "sheet \(window.attachedSheet.map { "\(type(of: $0))" } ?? "none"), notice \(model.notice ?? "-"), cards \(cards), changes \(changes())"
    }
    @MainActor func toSidebar() async {
        for _ in 0..<3 {
            await press("opt+cmd+1", window: window, gap: 0.6)
            for _ in 0..<8 where nav.keysIn != .sidebar { await settle(0.25) }
            if nav.keysIn == .sidebar { return }
        }
    }
    @MainActor func shoot(_ name: String) async {
        await projectShoot("taskclose-\(name)", window)
        if let sheet = window.attachedSheet { await projectShoot("taskclose-\(name)-sheet", sheet) }
    }
    /// the arrows on the board until the keys' card is `n`
    @MainActor func select(_ n: Int, by keys: [String]) async {
        for k in keys where projects.keyTask != "item_\(n)" { await press(k, window: window, gap: 0.35) }
    }
    /// keys into the sheet when one's up (the picker's field, the confirm), else the window
    @MainActor func send(_ keys: String..., gap: Double = 0.3) async {
        for k in keys { await press(k, window: window.attachedSheet ?? window, gap: gap) }
    }

    // PFE's board in the thread's place, the keys on its cards: ↓ is PFE-13, the first in Todo
    await toSidebar()
    await press("k", "k", window: window, gap: 0.4)
    await press("enter", window: window, gap: 0.8)
    for _ in 0..<20 where projects.boards["PFE"] == nil { await settle(0.25) }
    await settle(1.0)
    await press("down", window: window, gap: 0.5)
    let onFirst = projects.keyTask == "item_13" && MacActions(model: model, nav: nav).can("task.close_not_needed")
    check("the task keys act on the board's selected card (PFE-13 after ↓)", onFirst, said())
    await shoot("board-before")

    // ⌥⌘X: closed as not needed, at once, with the card saying so
    await press("opt+cmd+x", window: window, gap: 0.6)
    for _ in 0..<20 where card(13)?.category != "done" || changes().isEmpty { await settle(0.25) }
    await settle(0.6)
    check("⌥⌘X closes the selected card as not needed: one move to done, outcome not_planned, \"Not needed\" on its card",
          changes() == [#"POST \#(TypedJSON.path("/tasks/task_13:transition")) {"outcome":"OUTCOME_NOT_PLANNED","task":{"id":"task_13"},"to":"done"}"#]
          && card(13).flatMap(ProjectsModel.outcome) == "Not needed" && projects.lastMove?.text == "PFE-13 closed: not needed"
          && !MacActions(model: model, nav: nav).can("task.close_not_needed"), said())
    await shoot("not-needed")

    // ⌥⌘O on PFE-14: the picker, the board's other tasks, itself left out; Esc backs out, asking nothing
    await select(14, by: ["left", "left", "left", "down", "up", "left"])
    await press("opt+cmd+o", window: window, gap: 0.9)
    let rows = projects.duplicateRows(for: "item_14").map(\.id)
    let picking = projects.keyTask == "item_14" && model.taskAsked?.kind == .duplicate && window.attachedSheet != nil
        && !rows.contains("PFE-14") && rows.contains("PFE-12") && rows.contains("PFE-13")
    await shoot("picker")
    await send("escape", gap: 0.8)
    let backedOut = model.taskAsked == nil && window.attachedSheet == nil && changes().count == 1
    check("⌥⌘O asks which task it duplicates (the board's others, itself left out), and Esc backs out asking nothing",
          picking && backedOut, "rows \(rows); \(said())")

    // again: typing 12 finds PFE-12, Return closes PFE-14 as its duplicate, the card linking it
    await press("opt+cmd+o", window: window, gap: 0.9)
    await send("1", "2", gap: 0.3)
    await shoot("picker-typed")
    await send("enter", gap: 0.8)
    for _ in 0..<20 where card(14)?.category != "done" { await settle(0.25) }
    await settle(0.8)
    check("typing 12 and Return closes it as a duplicate of PFE-12: duplicate_of sent, \"Duplicate of PFE-12\" on its card",
          changes().last == #"POST \#(TypedJSON.path("/tasks/task_14:transition")) {"duplicateOf":{"name":"PFE-12"},"outcome":"OUTCOME_DUPLICATE","task":{"id":"task_14"},"to":"done"}"#
          && card(14)?.duplicateKeys == ["PFE-12"] && card(14).flatMap(ProjectsModel.outcome) == "Duplicate of PFE-12"
          && window.attachedSheet == nil, said())
    await shoot("duplicate")

    // ⌥⌘⌫ on PFE-12: one confirm naming it; Esc leaves it
    await select(12, by: ["left", "up", "left", "left", "down", "right", "right"])
    let onPFE12 = projects.keyTask == "item_12"
    await press("opt+cmd+delete", window: window, gap: 0.9)
    let asked = model.taskAsked?.kind == .delete && model.taskAsked?.name == "PFE-12" && window.attachedSheet != nil
    await shoot("delete-confirm")
    await send("escape", gap: 0.8)
    check("⌥⌘⌫ asks once (\"Delete PFE-12?\"), and Esc leaves it", onPFE12 && asked && model.taskAsked == nil
          && window.attachedSheet == nil && !changes().contains { $0.hasPrefix("DELETE") } && card(12) != nil, said())

    // again and Return: DELETE, off the board at once, the notice says so
    await press("opt+cmd+delete", window: window, gap: 0.9)
    await send("enter", gap: 0.8)
    for _ in 0..<20 where card(12) != nil { await settle(0.25) }
    await settle(0.6)
    check("Return deletes it: DELETE sent once, the card off the board, \"Deleted PFE-12\"",
          changes().filter { $0.hasPrefix("DELETE") } == ["DELETE \(TypedJSON.path("/tasks/task_12"))"] && card(12) == nil
          && !(projects.boards["PFE"] ?? []).contains("item_12") && model.notice == "Deleted PFE-12", said())
    await shoot("deleted")

    // PFE-15 has items under it: core's words, the card where it was
    model.notice = nil
    await select(15, by: ["right", "up", "down", "right", "left"])
    await press("opt+cmd+delete", window: window, gap: 0.9)
    await send("enter", gap: 0.8)
    for _ in 0..<20 where model.notice == nil { await settle(0.25) }
    await settle(0.4)
    check("a refused delete shows core's words and leaves the card", projects.keyTask == "item_15"
          && model.notice == "Couldn't delete PFE-15: \(TaskCloseCore.refusal)" && card(15)?.category == "review", said())
    await shoot("refused")

    // the card's ⋯ (beside its state) and the cards' menus are one menu, TaskCloseItems: built as AppKit builds it
    // (NSHostingMenu), it has Move to Project… (MB-627, MoveTaskKeys.swift), Close as › Done / Not needed / Duplicate of…,
    // then Delete… for an owner; Done there closes it
    model.notice = nil
    await press("enter", window: window, gap: 1.2)                       // PFE-15's card beside the board, its ⋯ drawn
    guard let pfe15 = card(15) else { check("taskclose: PFE-15 on the board", false, said()); return }
    let menu = NSHostingMenu(rootView: TaskCloseItems(item: pfe15).environment(model))
    menu.update()
    await settle(0.4)
    let titles = menu.items.filter { !$0.isSeparatorItem }.map(\.title)
    let closeAs = menu.items.first { $0.title == "Close as" }?.submenu
    closeAs?.update()
    await settle(0.2)
    let closeTitles = closeAs?.items.map(\.title) ?? []
    check("a task's menu (its card's ⋯, a card's long-press) has Move to Project…, Close as › Done / Not needed / Duplicate of…, then Delete…",
          titles == ["Move to Project…", "Close as", "Delete…"] && closeTitles == ["Done", "Not needed", "Duplicate of…"],
          "menu \(titles), Close as \(closeTitles); \(said())")
    await shoot("card-more")
    if let closeAs, let done = closeAs.items.firstIndex(where: { $0.title == "Done" }) {
        closeAs.performActionForItem(at: done)
    }
    for _ in 0..<20 where card(15)?.category != "done" { await settle(0.25) }
    await settle(0.6)
    check("its Close as › Done closes it as done (outcome completed)",
          changes().last == #"POST \#(TypedJSON.path("/tasks/task_15:transition")) {"outcome":"OUTCOME_COMPLETED","task":{"id":"task_15"},"to":"done"}"#
          && card(15)?.category == "done", said())
    await shoot("done")

    await press("escape", window: window, gap: 0.4)
    model.notice = nil
    while nav.panels.count > 1, let other = nav.panels.tree.leaves.first(where: { $0.content?.kind != .thread }) { nav.panels.close(other.id) }
    if nav.panels.focusedPanel?.content?.kind == .project { nav.show(thread: 100) }
    model.config = configBefore
    await settle(0.6)
}
