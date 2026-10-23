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
/// asked of it with its body.
final class TaskCloseCore: @unchecked Sendable {
    struct Card { var n: Int; var title: String; var state: String; var category: String; var rank: String
        var outcome: String? = nil; var duplicates: [String] = []; var revision = 1 }

    static let cards = Locked<[Card]>([])
    /// "POST /v1/workspaces/ws_1/items/item_13/moves {"outcome":"not_planned","to":"done"}"
    static let changes = Locked<[String]>([])
    static let refusal = "PFE-15 has items under it: move or delete those first"

    static func reset() {
        cards.withLock {
            $0 = [Card(n: 13, title: "Relay costs on the dashboard", state: "Todo", category: "todo", rank: "b"),
                  Card(n: 14, title: "Cost guard for stuck streams", state: "Todo", category: "todo", rank: "c"),
                  Card(n: 12, title: "Ship the Singapore relay", state: "In progress", category: "active", rank: "a"),
                  Card(n: 15, title: "Relay registry picks by latency", state: "In review", category: "review", rank: "d"),
                  Card(n: 11, title: "Relays for the editors' Macs", state: "Done", category: "done", rank: "e", outcome: "completed")]
        }
        changes.withLock { $0 = [] }
    }

    static func json(_ c: Card) -> String {
        let outcome = c.outcome.map { "\"\($0)\"" } ?? "null"
        let dups = c.duplicates.map { "\"\($0)\"" }.joined(separator: ", ")
        return #"{"id": "item_\#(c.n)", "ref": "PFE-\#(c.n)", "level": "task", "kind": "feature", "project": "PFE", "title": "\#(c.title)", "state": "\#(c.state)", "category": "\#(c.category)", "outcome": \#(outcome), "duplicates": [\#(dups)], "owner": "configurate", "rank": "\#(c.rank)", "ready": true, "revision": \#(c.revision), "created_at": "2026-10-19T14:00:00Z", "updated_at": "2026-10-19T14:00:00Z"}"#
    }

    static func answer(_ method: String, _ path: String, _ body: String) -> (Int, String) {
        if method != "GET" { changes.withLock { $0.append("\(method) \(path) \(body)".trimmingCharacters(in: .whitespaces)) } }
        let project = #"{"id": "item_1", "ref": "PFE", "level": "project", "kind": "project", "title": "Pointman for Editors", "state": "Active", "category": "active", "rank": "a", "ready": true, "revision": 1, "created_at": "2026-10-19T14:00:00Z", "updated_at": "2026-10-19T14:00:00Z", "auto": false}"#
        let bare = path.split(separator: "?").first.map(String.init) ?? path
        let parts = bare.split(separator: "/").map(String.init)            // v1 workspaces ws_1 items item_13 [moves]
        let n = parts.count >= 5 && parts[3] == "items" ? Int(parts[4].replacingOccurrences(of: "item_", with: "")
            .replacingOccurrences(of: "PFE-", with: "")) : nil
        let notFound = (404, #"{"error": {"code": "not_found", "message": "Not Found"}}"#)
        if path.hasSuffix("/me") {
            return (200, #"{"id": "mem_9", "handle": "james", "name": "James", "kind": "human", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#)
        }
        switch (method, parts.count) {
        case ("GET", 4) where parts[3] == "items":
            if path.contains("level=project") { return (200, #"{"items": [\#(project)]}"#) }
            return (200, #"{"items": [\#(cards.withLock { $0 }.map(json).joined(separator: ", "))]}"#)
        case ("GET", 5):
            guard let n, let c = cards.withLock({ $0.first { $0.n == n } }) else { return notFound }
            return (200, json(c))
        case ("GET", _) where path.contains("/posts"): return (200, #"{"items": []}"#)
        case ("GET", _) where path.contains("/evidence") || path.contains("/sprints") || path.contains("/milestones"): return (200, "[]")
        case ("POST", 6) where parts[5] == "moves":
            let o = (try? JSONSerialization.jsonObject(with: Data(body.utf8))) as? [String: Any] ?? [:]
            guard let n, let i = cards.withLock({ $0.firstIndex { $0.n == n } }) else { return notFound }
            let from = cards.withLock { $0[i] }
            cards.withLock {
                $0[i].state = "Done"; $0[i].category = "done"; $0[i].outcome = o["outcome"] as? String ?? "completed"
                if let original = o["duplicate_of"] as? String { $0[i].duplicates = [original] }
                $0[i].revision += 1
            }
            return (201, #"{"id": "move_\#(n)", "item": "item_\#(n)", "from_state": "\#(from.state)", "to_state": "Done", "from_category": "\#(from.category)", "to_category": "done", "by": "james", "at": "2026-10-21T09:30:00Z"}"#)
        case ("DELETE", 5):
            if n == 15 { return (409, #"{"error": {"code": "conflict", "message": "\#(refusal)"}}"#) }
            cards.withLock { $0.removeAll { $0.n == n } }
            return (204, "")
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
        let (status, text) = TaskCloseCore.answer(request.method.rawValue, baseURL.path + (request.path ?? ""), sent)
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(text))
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
          changes() == [#"POST /v1/workspaces/ws_1/items/item_13/moves {"outcome":"not_planned","to":"done"}"#]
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
          changes().last == #"POST /v1/workspaces/ws_1/items/item_14/moves {"duplicate_of":"PFE-12","outcome":"duplicate","to":"done"}"#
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
          changes().filter { $0.hasPrefix("DELETE") } == ["DELETE /v1/workspaces/ws_1/items/item_12"] && card(12) == nil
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
          changes().last == #"POST /v1/workspaces/ws_1/items/item_15/moves {"outcome":"completed","to":"done"}"#
          && card(15)?.category == "done", said())
    await shoot("done")

    await press("escape", window: window, gap: 0.4)
    model.notice = nil
    while nav.panels.count > 1, let other = nav.panels.tree.leaves.first(where: { $0.content?.kind != .thread }) { nav.panels.close(other.id) }
    if nav.panels.focusedPanel?.content?.kind == .project { nav.show(thread: 100) }
    model.config = configBefore
    await settle(0.6)
}
