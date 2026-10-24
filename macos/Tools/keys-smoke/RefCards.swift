import AppKit
import HTTPTypes
import OpenAPIRuntime
import SwiftUI

// What a task refers to, by keyboard on the Mac (MB-610; James, thread 2141 [18715]: every reference opens its object;
// keyboard-only, 5179 [5994]): on a board's selected card, ⌥⌘L shows its references (what it needs, what it's under, the
// refs in its words, its people and its links), Esc backs out opening nothing, typing narrows them and Return opens the
// one picked as its link does: a task's card, one core hasn't for you too (which says so), or a profile. The same from
// its card beside the board. `KEYS_SMOKE_ONLY=refcards` runs just these; with KEYS_SMOKE_SHOTS set, each step by day and
// by night as refcards-*.png.

/// The stand-in core's tasks for these checks, as the typed calls answer them (TYPES-11): PFE-12 needs PFE-13 (open)
/// and PFE-11 (done), is under the epic PFE-20, names PFE-14 and PFE-99 (not there) in its words, is configurate's and
/// reviewed by loupe, and links a PR. What was asked of it is kept.
enum RefCardsCore {
    struct Card { let n: Int; let title: String; let state: String; let category: String; let rank: String; var level = "task"
        var work: [String: Any] = [:]; var extra: [String: Any] = [:] }

    static let asked = Locked<[String]>([])

    static let cards = [
        Card(n: 12, title: "Relay costs on the dashboard", state: "Todo", category: "todo", rank: "a",
             work: ["needs": [["task": TypedJSON.id("task", 13)], ["task": TypedJSON.id("task", 11)]],
                    "reviewers": [TypedJSON.id("mem", 6)], "attention": ["ATTENTION_BLOCKED"],
                    "body": "Its numbers come from PFE-14's meter; PFE-99 had the old ones.",
                    "links": ["https://github.com/pointman-ai/pointman/pull/42"]],
             extra: ["epic": TypedJSON.id("epic", 20)]),
        Card(n: 13, title: "Cost guard for stuck streams", state: "Todo", category: "todo", rank: "b"),
        Card(n: 14, title: "Meter each relay's bytes", state: "In progress", category: "active", rank: "c"),
        Card(n: 11, title: "Relays for the editors' Macs", state: "Done", category: "done", rank: "d"),
        Card(n: 20, title: "Relays near the editors", state: "In progress", category: "active", rank: "e", level: "epic"),
    ]

    static func typed(_ c: Card) -> [String: Any] {
        let work = c.work.merging(["owner": TypedJSON.id("mem", 5), "ready": true]) { a, _ in a }
        if c.level == "epic" { return TypedJSON.epic(c.n, c.title, c.state, c.category, rank: c.rank, work: work) }
        return TypedJSON.task(c.n, c.title, c.state, c.category, rank: c.rank, work: work, extra: c.extra)
    }

    /// What its answers link: the people, PFE, and each card's summary (the needs' and the parent's among them).
    static var linked: [String: Any] {
        TypedJSON.linked(tasks: cards.filter { $0.level == "task" }.map { TypedJSON.taskSummary($0.n, $0.title, $0.state, $0.category) },
                         epics: cards.filter { $0.level == "epic" }.map { TypedJSON.epicSummary($0.n, $0.title, $0.state, $0.category) },
                         projects: [TypedJSON.projectSummary(1, key: "PFE", title: "Pointman for Editors")])
    }

    static func answer(_ method: String, _ path: String) -> (Int, Data) {
        asked.withLock { $0.append("\(method) \(path)") }
        let bare = path.split(separator: "?").first.map(String.init) ?? path
        let notFound = (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        if path.hasSuffix("/me") {
            return (200, Data(#"{"me": {"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
        }
        guard method == "GET" else { return notFound }
        if bare == TypedJSON.path("/projects") {
            if path.contains("archived=true") { return (200, Data("{}".utf8)) }      // none archived (ListProjects' query)
            return (200, TypedJSON.data(["projects": [TypedJSON.project(1, key: "PFE", title: "Pointman for Editors")]]))
        }
        for level in ["task", "epic"] {
            let list = cards.filter { $0.level == level }
            if bare == TypedJSON.path("/\(level)s") { return (200, TypedJSON.data(["\(level)s": list.map(typed), "linked": linked])) }
            if bare.hasPrefix(TypedJSON.path("/\(level)s/")) {
                let name = String(bare.dropFirst(TypedJSON.path("/\(level)s/").count))
                guard let c = list.first(where: { "\(level)_\($0.n)" == name || "PFE-\($0.n)" == name }) else { return notFound }
                return (200, TypedJSON.data([level: typed(c), "linked": linked]))
            }
        }
        if ["/posts", "/moves", "/sprints", "/milestones"].contains(where: { bare == TypedJSON.path($0) }) { return (200, Data("{}".utf8)) }
        return notFound
    }
}

private struct RefCardsTransport: ClientTransport {
    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        let (status, data) = RefCardsCore.answer(request.method.rawValue, baseURL.path + (request.path ?? ""))
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(data))
    }
}

@MainActor func refCardsChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("refcards: an API", false); return }
    let configBefore = model.config
    RefCardsCore.asked.withLock { $0 = [] }
    BoardV1.answer(api, with: RefCardsTransport())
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
    window.makeFirstResponder(nil)
    await settle(1.0)
    let projects = model.projects
    let act = MacActions(model: model, nav: nav)
    func said() -> String {
        "key task \(projects.keyTask ?? "-"), asked \(model.taskAsked.map { "\($0.kind) \($0.name)" } ?? "-"), "
            + "sheet \(window.attachedSheet.map { "\(type(of: $0))" } ?? "none"), path \(nav.detailPath), notice \(model.notice ?? "-")"
    }
    @MainActor func toSidebar() async {
        for _ in 0..<3 {
            await press("opt+cmd+1", window: window, gap: 0.6)
            for _ in 0..<8 where nav.keysIn != .sidebar { await settle(0.25) }
            if nav.keysIn == .sidebar { return }
        }
    }
    @MainActor func shoot(_ name: String) async {
        await projectShoot("refcards-\(name)", window)
        if let sheet = window.attachedSheet { await projectShoot("refcards-\(name)-sheet", sheet) }
    }
    /// keys into the sheet when one's up (the picker's field), else the window
    @MainActor func send(_ keys: String..., gap: Double = 0.3) async {
        for k in keys { await press(k, window: window.attachedSheet ?? window, gap: gap) }
    }
    /// PFE's board in the thread's place, the keys on its cards, PFE-12 (the first in Todo) selected
    @MainActor func onTheBoard() async {
        nav.detailPath = []
        await settle(0.4)
        if projects.keyTask != "item_12" {
            await toSidebar()
            await press("k", "k", window: window, gap: 0.4)
            await press("enter", window: window, gap: 0.8)
            for _ in 0..<20 where projects.boards["PFE"] == nil { await settle(0.25) }
            await settle(0.8)
            await press("down", window: window, gap: 0.5)
        }
        for k in ["up", "left", "left"] where projects.keyTask != "item_12" { await press(k, window: window, gap: 0.35) }
    }
    /// ⌥⌘L, then what's typed and Return: what it opened
    @MainActor func pick(_ typed: String...) async {
        await press("opt+cmd+l", window: window, gap: 0.9)
        for k in typed { await send(k, gap: 0.25) }
        await send("enter", gap: 0.9)
    }

    // ⌥⌘L on the board's selected card: every reference, in its card's order; Esc backs out opening nothing
    await onTheBoard()
    let can = act.can("task.references")
    await press("opt+cmd+l", window: window, gap: 0.9)
    let names = model.references(of: "item_12").map(\.name)
    let picking = model.taskAsked?.kind == .references && model.taskAsked?.item == "item_12" && window.attachedSheet != nil
    await shoot("board-picker")
    await send("escape", gap: 0.8)
    check("⌥⌘L on the selected card lists its references: Needs, Under, its words' refs, its people and its links",
          can && picking && names == ["PFE-13", "PFE-11", "PFE-20", "PFE-14", "PFE-99", "@configurate", "@loupe", "pointman #42"],
          "names \(names); \(said())")
    check("Esc backs out of it, opening nothing", model.taskAsked == nil && window.attachedSheet == nil && nav.detailPath.isEmpty, said())

    // typing 99 and Return: PFE-99 isn't there for you, and still opens (its card says so, once core has said it's no
    // task and no epic)
    await pick("9", "9")
    for _ in 0..<12 where nav.detailPath.isEmpty { await settle(0.25) }
    @Sendable func askedFor99() -> Bool {
        let asked = RefCardsCore.asked.withLock { $0 }
        return asked.contains("GET \(TypedJSON.path("/tasks/PFE-99"))") && asked.contains("GET \(TypedJSON.path("/epics/PFE-99"))")
    }
    for _ in 0..<12 where !askedFor99() { await settle(0.25) }
    await settle(1.0)
    check("typing 99 and Return opens PFE-99, which core hasn't for you, as its link does (asked as a task, then an epic)",
          nav.detailPath == [.item("PFE-99")] && window.attachedSheet == nil && askedFor99(), said())
    await shoot("not-there")

    // a person: typing loupe and Return opens their profile
    await onTheBoard()
    await pick("l", "o", "u", "p", "e")
    for _ in 0..<12 where nav.detailPath.isEmpty { await settle(0.25) }
    check("typing loupe and Return opens loupe's profile", nav.detailPath == [.profile("loupe")], said())

    // its card beside the board: ⌥⌘L there too (the board's selected card), and Return on the first opens PFE-13's card.
    // The keys back on the board first, as at the start: the picker and the pages opened since took them, and a Return
    // with them elsewhere opened nothing (⌥⌘L still acted on the selected card, from anywhere)
    nav.detailPath = []
    nav.sidebar = .channel(3)
    nav.show(thread: 100)
    projects.keyTask = nil                                          // so onTheBoard opens the board and selects again
    await settle(0.8)
    await onTheBoard()
    await press("enter", window: window, gap: 1.4)                  // PFE-12's card beside the board
    await settle(0.6)
    await shoot("card")
    await press("opt+cmd+l", window: window, gap: 0.9)
    let fromCard = model.taskAsked?.kind == .references && model.taskAsked?.item == "item_12" && window.attachedSheet != nil
    await shoot("card-picker")
    await send("enter", gap: 0.9)
    for _ in 0..<12 where nav.detailPath.isEmpty { await settle(0.25) }
    check("from its card beside the board, ⌥⌘L lists the same and Return opens the first, PFE-13",
          fromCard && nav.detailPath == [.item("PFE-13")], said())
    await settle(1.0)
    await shoot("opened")

    model.taskAsked = nil
    nav.detailPath = []
    await press("escape", window: window, gap: 0.4)
    model.notice = nil
    while nav.panels.count > 1, let other = nav.panels.tree.leaves.first(where: { $0.content?.kind != .thread }) { nav.panels.close(other.id) }
    if nav.panels.focusedPanel?.content?.kind == .project { nav.show(thread: 100) }
    model.config = configBefore
    await settle(0.6)
}
