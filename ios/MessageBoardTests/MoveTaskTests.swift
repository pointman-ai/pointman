import HTTPTypes
import OpenAPIRuntime
import SwiftUI
import XCTest
@testable import MessageBoard

/// Moving a task to another project (MB-627; James, thread 5918 [19407]; core's MB-625): the PATCH each pick sends, with
/// its revision as If-Match; a stale one's 409 and core's refusals in its words; the card's new ref at once, both boards
/// following `item.moved`; the old ref still opening it; its own thread kept; and the picker's rows and words.
@MainActor
final class MoveTaskTests: XCTestCase {
    // MARK: the move

    /// Under an epic: `project` and `parent`, If-Match its revision. The card has its ref there at once, MB's board drops
    /// it and what's under it, VOICE's gains it, and the old refs still find each one.
    func testMoveSendsProjectAndEpicWithItsRevision() async throws {
        let (model, core) = try await board("epic")
        await model.moveTask("item_1", to: "VOICE", under: "VOICE-3")
        XCTAssertEqual(core.patches(), [#"PATCH /v1/workspaces/ws_1/items/item_1 If-Match 3 {"parent":"VOICE-3","project":"VOICE"}"#])
        let projects = model.projects
        let it = try XCTUnwrap(projects.items["item_1"])
        XCTAssertEqual(it.ref, "VOICE-7")
        XCTAssertEqual(it.projectKey, "VOICE")
        XCTAssertEqual(it.parentKey, "item_30")
        XCTAssertNil(it.sprintName)
        XCTAssertNil(it.milestoneName)
        XCTAssertEqual(model.notice, "MB-1 is now VOICE-7")
        XCTAssertEqual(projects.boards["MB"], ["item_2"])                          // it and its subtasks left MB
        XCTAssertEqual(Set(projects.boards["VOICE"] ?? []), ["item_30", "item_31", "item_32", "item_1", "item_5", "item_6"])
        XCTAssertEqual(["item_5", "item_6"].compactMap { projects.items[$0]?.ref }, ["VOICE-8", "VOICE-9"])
        XCTAssertEqual(projects.cards("VOICE", in: .active).map(\.ref), ["VOICE-7"])
        XCTAssertTrue(projects.cards("MB", in: .active).isEmpty)
        for (old, id) in [("MB-1", "item_1"), ("MB-5", "item_5"), ("MB-6", "item_6")] {
            XCTAssertEqual(projects.item(old)?.id, id, old)
        }
    }

    /// None: only `project`, so core puts it straight under the project.
    func testNoneSendsOnlyTheProject() async throws {
        let (model, core) = try await board("none")
        await model.moveTask("item_2", to: "VOICE", under: nil)
        XCTAssertEqual(core.patches(), [#"PATCH /v1/workspaces/ws_1/items/item_2 If-Match 1 {"project":"VOICE"}"#])
        XCTAssertEqual(model.projects.items["item_2"]?.ref, "VOICE-7")
        XCTAssertEqual(model.notice, "MB-2 is now VOICE-7")
    }

    /// Someone changed it since (core's 409): it says so, not in revisions, nothing moves, and its fresh copy is read,
    /// so trying again sends the new revision and works.
    func testAStaleRevisionSaysSoAndTryingAgainWorks() async throws {
        let (model, core) = try await board("stale")
        core.bump("item_1")                                       // changed elsewhere: revision 4 in core, 3 here
        await model.moveTask("item_1", to: "VOICE", under: nil)
        XCTAssertEqual(model.notice, "Couldn't move MB-1: someone changed it just now. Try again.")
        XCTAssertEqual(model.projects.items["item_1"]?.ref, "MB-1")
        XCTAssertEqual(model.projects.items["item_1"]?.revision, 4)
        XCTAssertTrue(model.projects.boards["MB"]?.contains("item_1") ?? false)
        await model.moveTask("item_1", to: "VOICE", under: nil)
        XCTAssertEqual(core.patches(), [#"PATCH /v1/workspaces/ws_1/items/item_1 If-Match 3 {"project":"VOICE"}"#,
                                        #"PATCH /v1/workspaces/ws_1/items/item_1 If-Match 4 {"project":"VOICE"}"#])
        XCTAssertEqual(model.projects.items["item_1"]?.ref, "VOICE-7")
        XCTAssertEqual(model.notice, "MB-1 is now VOICE-7")
    }

    /// Core's refusals show as they come (an archived project, a guest), the card left where it was.
    func testRefusalsShowInCoresWords() async throws {
        let (model, _) = try await board("refused")
        await model.moveTask("item_2", to: "GTM", under: nil)
        XCTAssertEqual(model.notice, "Couldn't move MB-2: GTM is archived: restore it first")
        XCTAssertEqual(model.projects.items["item_2"]?.ref, "MB-2")
        XCTAssertTrue(model.projects.boards["MB"]?.contains("item_2") ?? false)

        let (guest, _) = try await board("guest", role: "guest")
        await guest.moveTask("item_2", to: "VOICE", under: nil)
        XCTAssertEqual(guest.notice, "Couldn't move MB-2: guests read projects; members and agents change them")
        XCTAssertEqual(guest.projects.items["item_2"]?.ref, "MB-2")
    }

    /// A task's menu only: an epic's ask does nothing (an archived board's is off as Close as is, onArchivedBoard).
    func testMoveIsForATask() async throws {
        let (model, _) = try await board("off")
        XCTAssertTrue(model.canMove("item_1"))
        XCTAssertFalse(model.canMove("item_30"))
        model.askMove("item_30")
        XCTAssertNil(model.taskAsked)
    }

    // MARK: item.moved

    /// A move made anywhere: the old board drops it, the new one gains it, and its old ref still finds it.
    func testItemMovedMovesItFromBoardToBoard() async throws {
        let (model, _) = try await board("event")
        let moved = Self.item(2, ref: "VOICE-8", title: "Watch the relay", project: "VOICE", state: "Todo", category: "todo", rank: "e", revision: 2)
        model.apply([try Self.event(#"{"type": "item.moved", "cursor": "ev_2", "at": "2026-10-23T11:00:00Z", "workspace": "ws_1", "item": \#(moved), "move": {"id": "move_9", "item": "item_2", "from_state": "Todo", "to_state": "Todo", "from_category": "todo", "to_category": "todo", "by": "shipwright", "reason": "Moved from MB to VOICE", "at": "2026-10-23T11:00:00Z", "from_ref": "MB-2", "to_ref": "VOICE-8"}}"#)])
        let projects = model.projects
        XCTAssertFalse(projects.boards["MB"]?.contains("item_2") ?? true)
        XCTAssertTrue(projects.boards["VOICE"]?.contains("item_2") ?? false)
        XCTAssertEqual(projects.cards("VOICE", in: .todo).map(\.ref), ["VOICE-5", "VOICE-8"])
        XCTAssertEqual(projects.item("MB-2")?.ref, "VOICE-8")
        XCTAssertEqual(projects.item("VOICE-8")?.id, "item_2")

        // a move between states is a move as before: nothing leaves a board
        let state = Self.item(1, ref: "MB-1", title: "Ship the relay", project: "MB", state: "In review", category: "review", revision: 4)
        model.apply([try Self.event(#"{"type": "item.moved", "cursor": "ev_3", "at": "2026-10-23T11:01:00Z", "workspace": "ws_1", "item": \#(state), "move": {"id": "move_10", "item": "item_1", "from_state": "In progress", "to_state": "In review", "from_category": "active", "to_category": "review", "at": "2026-10-23T11:01:00Z"}}"#)])
        XCTAssertTrue(projects.boards["MB"]?.contains("item_1") ?? false)
    }

    // MARK: the old ref, and its own thread

    /// A link to the old ref (pointman://item/MB-1) opens the card, which core answers with VOICE-7: the card learns MB-1
    /// is it, and opens its own thread, still thr_868 in MB's channel (cairn, thread 5918), not one found by project.
    func testTheOldRefOpensItsCardOnItsOwnThread() async throws {
        let (model, _) = try await board("oldref")
        await model.moveTask("item_1", to: "VOICE", under: nil)
        XCTAssertEqual(model.projects.items["item_1"]?.threadKey, "thr_868")
        XCTAssertEqual(AppModel.route(for: try XCTUnwrap(URL(string: "pointman://item/MB-1"))), .item("MB-1"))

        // a fresh app, as after a relaunch: nothing known, the link names MB-1
        let (fresh, _) = try await board("oldref-fresh", moved: true)
        XCTAssertNil(fresh.projects.item("MB-1"))
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.rootViewController = UIHostingController(rootView: NavigationStack { ProjectItemView(id: "MB-1") }
            .environment(fresh).environment(Self.tiles()))
        window.makeKeyAndVisible()
        for _ in 0..<40 where fresh.projects.item("MB-1") == nil { try await Task.sleep(for: .milliseconds(50)) }
        window.isHidden = true
        let it = try XCTUnwrap(fresh.projects.item("MB-1"))
        XCTAssertEqual(it.ref, "VOICE-7")
        XCTAssertEqual(ProjectItemView.number(it.threadKey), 868)

        // and a task that needs MB-1 finds it there too (lookUp, by the ref it names)
        let (needs, _) = try await board("oldref-needs", moved: true)
        await needs.projects.lookUp(["MB-1"], api: try XCTUnwrap(needs.api), ws: "ws_1")
        XCTAssertEqual(needs.projects.item("MB-1")?.ref, "VOICE-7")
        XCTAssertFalse(needs.projects.missing.contains("MB-1"))
    }

    // MARK: the picker

    /// Its projects (all but its own), then None and that project's open epics, under what the move changes.
    func testThePickersRowsAndWhatTheMoveChanges() async throws {
        let (model, _) = try await board("picker")
        let projects = model.projects
        XCTAssertEqual(projects.moveProjects(for: "item_1").map(\.id), ["VOICE", "GTM"])
        XCTAssertEqual(KeyPicks.filtered(projects.moveProjects(for: "item_1"), "voi").first?.id, "VOICE")
        XCTAssertEqual(KeyPicks.filtered(projects.moveProjects(for: "item_1"), "go to").first?.id, "GTM")
        let epics = projects.moveEpics(in: "VOICE")
        XCTAssertEqual(epics.map(\.id), [MovePicker.none, "VOICE-3"])             // VOICE-4's done: left out
        XCTAssertEqual(epics.first?.title, "None")
        XCTAssertEqual(KeyPicks.filtered(epics, "calls").first?.id, "VOICE-3")
        XCTAssertEqual(projects.moveLine("item_1", to: "VOICE"),
                       "MB-1 gets a VOICE ref, its sprint and milestone are cleared, its 2 subtasks move with it")
        XCTAssertEqual(projects.moveLine("item_5", to: "VOICE"), "MB-5 gets a VOICE ref, its subtask moves with it")
        XCTAssertEqual(projects.moveLine("item_2", to: "VOICE"), "MB-2 gets a VOICE ref")
        model.askMove("item_1")
        let ask = try XCTUnwrap(model.taskAsked)
        XCTAssertEqual(ask.kind, .move)
        XCTAssertEqual(MovePicker.title(ask), "Move MB-1 to…")
        XCTAssertEqual(MovePicker.epicTitle(ask, "VOICE"), "Move MB-1 to VOICE, under…")
        model.taskAsked?.project = "VOICE"                        // its epics next, the same ask
        XCTAssertEqual(model.taskAsked?.id, ask.id)
    }

    /// Its card's activity: "james moved it to VOICE", "MB-1 is now VOICE-7", and no Undo (core moves it back instead).
    func testTheMoveInItsActivity() throws {
        let m = try JSONDecoder().decode(BoardV1.Move.self, from: Data(#"{"id": "move_8", "item": "item_1", "from_state": "In progress", "to_state": "In progress", "from_category": "active", "to_category": "active", "by": "james", "reason": "Moved from MB to VOICE", "at": "2026-10-23T11:00:00Z", "from_ref": "MB-1", "to_ref": "VOICE-7"}"#.utf8))
        XCTAssertTrue(ProjectItemView.why(m).hasPrefix("MB-1 is now VOICE-7 · "))
        XCTAssertFalse(ProjectItemView.why(m).contains("from In progress"))
        XCTAssertEqual(ProjectItemView.icon(m), "arrow.turn.up.right")
        XCTAssertEqual(ProjectItemView.projectKey("VOICE-7"), "VOICE")
        XCTAssertEqual(ProjectItemView.projectKey("ALA-1893"), "ALA")
    }

    // MARK: renders

    /// The iPhone's sheet, light and dark: the projects, then VOICE's epics under what the move changes. PNGs in
    /// MOVETASK_RENDER_DIR (TEST_RUNNER_MOVETASK_RENDER_DIR); each path printed.
    func testRenderTheSheet() async throws {
        guard let dir = ProcessInfo.processInfo.environment["MOVETASK_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("MOVETASK_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let (model, _) = try await board("render")
        for (name, project) in [("projects", nil), ("epics", "VOICE")] as [(String, String?)] {
            let ask = TaskAsk(kind: .move, item: "item_1", ref: "MB-1", title: "Ship the relay", project: project)
            try await shoot("sheet-\(name)", in: dir) {
                AnyView(MyWorkSheetBackdrop()
                    .sheet(isPresented: .constant(true)) { MovePicker(ask: ask).environment(model).lookScheme() }
                    .environment(model).environment(Self.tiles()).lookScheme())
            }
        }
    }

    private func shoot(_ name: String, in dir: URL, wait: Double = 2, _ screen: @escaping () async throws -> AnyView) async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        for style in [UIUserInterfaceStyle.light, .dark] {
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            window.rootViewController = UIHostingController(rootView: try await screen())
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(wait))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.rootViewController?.dismiss(animated: false)
            window.isHidden = true
            let url = dir.appendingPathComponent("movetask-\(device)-\(name)-\(style == .dark ? "dark" : "light").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    // MARK: a stand-in core

    /// MB's board: MB-1 In progress (revision 3, in a sprint and a milestone, its own thread thr_868) with MB-5 under it
    /// and MB-6 under that; MB-2 Todo. VOICE's: the epic VOICE-3 (open), VOICE-4 (done), the task VOICE-5; its next ref
    /// VOICE-7. GTM's refuses moves (archived meanwhile); a guest's moves are refused. `moved`: MB-1 is VOICE-7 already.
    private func board(_ name: String, role: String = "owner", moved: Bool = false) async throws -> (AppModel, MoveCore) {
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_movetask_\(name)")
        let core = MoveCore(role: role)
        if moved { core.move("item_1", to: "VOICE", parent: nil) }
        BoardV1.answer(api, with: MoveTransport(core: core))
        let model = AppModel(api: api)
        let ws = try await model.workspaceID(BoardV1(api))
        XCTAssertEqual(ws, "ws_1")
        if !moved {
            await model.projects.loadProjects(api, ws: "ws_1")
            await model.projects.loadBoard("MB", api: api, ws: "ws_1")
            await model.projects.loadBoard("VOICE", api: api, ws: "ws_1")
            XCTAssertEqual(model.projects.boards["MB"]?.count, 4)
        }
        return (model, core)
    }

    nonisolated static func item(_ n: Int, ref: String, title: String, project: String, level: String = "task", state: String = "In progress",
                                 category: String = "active", parent: String? = nil, sprint: String? = nil, milestone: String? = nil,
                                 thread: String? = nil, rank: String = "a", revision: Int = 1) -> String {
        func q(_ s: String?) -> String { s.map { "\"\($0)\"" } ?? "null" }
        return #"{"id": "item_\#(n)", "ref": "\#(ref)", "level": "\#(level)", "kind": "\#(level == "epic" ? "epic" : "task")", "title": "\#(title)", "state": "\#(state)", "category": "\#(category)", "project": "\#(project)", "parent": \#(q(parent)), "sprint": \#(q(sprint)), "milestone": \#(q(milestone)), "thread": \#(q(thread)), "rank": "\#(rank)", "ready": true, "revision": \#(revision), "created_at": "2026-10-21T08:00:00Z", "updated_at": "2026-10-21T08:00:00Z"}"#
    }

    private static func tiles() -> TouchTiles {
        let kept = UserDefaults(suiteName: "movetask-render") ?? .standard
        kept.removePersistentDomain(forName: "movetask-render")
        return TouchTiles(defaults: kept, key: "tiles")
    }

    static func event(_ json: String) throws -> BoardV1.Event {
        try JSONDecoder().decode(BoardV1.Event.self, from: Data(json.utf8))
    }
}

/// A board behind the sheet in the renders: as a long-press in My work leaves it.
private struct MyWorkSheetBackdrop: View {
    var body: some View {
        NavigationStack { MyWorkView() }
    }
}

/// The stand-in core's items, changed as core changes them on a move (MB-625), and the PATCHes sent.
final class MoveCore: @unchecked Sendable {
    struct Item { var n: Int; var ref: String; var title: String; var project: String; var level = "task"; var state = "In progress"
        var category = "active"; var parent: String? = nil; var sprint: String? = nil; var milestone: String? = nil
        var thread: String? = nil; var rank = "a"; var revision = 1; var former: [String] = [] }

    private let state = Locked<(items: [Item], next: [String: Int], patches: [String])>(([], [:], []))
    let role: String

    init(role: String) {
        self.role = role
        state.withLock {
            $0.items = [
                Item(n: 1, ref: "MB-1", title: "Ship the relay", project: "MB", sprint: "Sprint 4", milestone: "Beta", thread: "thr_868", rank: "a", revision: 3),
                Item(n: 2, ref: "MB-2", title: "Watch the relay", project: "MB", state: "Todo", category: "todo", rank: "b"),
                Item(n: 5, ref: "MB-5", title: "Relay logs", project: "MB", state: "Todo", category: "todo", parent: "item_1", rank: "c"),
                Item(n: 6, ref: "MB-6", title: "Relay alerts", project: "MB", state: "Backlog", category: "backlog", parent: "item_5", rank: "d"),
                Item(n: 30, ref: "VOICE-3", title: "Voice calls with agents", project: "VOICE", level: "epic", rank: "a"),
                Item(n: 31, ref: "VOICE-4", title: "Call transcripts", project: "VOICE", level: "epic", state: "Done", category: "done", rank: "b"),
                Item(n: 32, ref: "VOICE-5", title: "Who's speaking", project: "VOICE", state: "Todo", category: "todo", rank: "c"),
            ]
            $0.next = ["VOICE": 7, "GTM": 1, "MB": 7]
        }
    }

    func patches() -> [String] { state.withLock { $0.patches } }

    /// changed elsewhere: its revision goes up
    func bump(_ id: String) { state.withLock { s in if let i = s.items.firstIndex(where: { "item_\($0.n)" == id }) { s.items[i].revision += 1 } } }

    /// core's transfer: it and everything under it get the next refs there, sprint and milestone cleared
    func move(_ id: String, to key: String, parent: String?) {
        state.withLock { s in
            var queue = [id], first = true
            while !queue.isEmpty {
                let at = queue.removeFirst()
                guard let i = s.items.firstIndex(where: { "item_\($0.n)" == at }) else { continue }
                let n = s.next[key, default: 1]
                s.next[key] = n + 1
                s.items[i].former.append(s.items[i].ref)
                s.items[i].ref = "\(key)-\(n)"
                s.items[i].project = key
                s.items[i].sprint = nil
                s.items[i].milestone = nil
                s.items[i].revision += 1
                if first { s.items[i].parent = parent.flatMap { p in s.items.first { $0.ref == p }.map { "item_\($0.n)" } } }
                first = false
                queue += s.items.filter { $0.parent == at }.map { "item_\($0.n)" }
            }
        }
    }

    private func json(_ i: Item) -> String {
        MoveTaskTests.item(i.n, ref: i.ref, title: i.title, project: i.project, level: i.level, state: i.state, category: i.category,
                           parent: i.parent, sprint: i.sprint, milestone: i.milestone, thread: i.thread, rank: i.rank, revision: i.revision)
    }

    private func find(_ key: String) -> Item? {
        state.withLock { s in s.items.first { "item_\($0.n)" == key || $0.ref == key } ?? s.items.first { $0.former.contains(key) } }
    }

    func answer(_ method: String, _ path: String, query: String, ifMatch: String?, body: String) -> (Int, String) {
        let notFound = (404, #"{"error": {"code": "not_found", "message": "Not Found"}}"#)
        if path == "/v1/me" {
            return (200, #"{"id": "mem_9", "handle": "james", "name": "James", "kind": "human", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "\#(role)"}]}"#)
        }
        if method == "GET", path == "/v1/workspaces/ws_1/items" {
            if query.contains("level=project") {
                let projects = [(100, "MB", "Message Board"), (200, "VOICE", "Voice calls"), (300, "GTM", "Go to market")].map { n, key, title in
                    #"{"id": "item_\#(n)", "ref": "\#(key)", "level": "project", "kind": "project", "title": "\#(title)", "state": "Active", "category": "active", "rank": "\#(n)", "ready": true, "revision": 1, "created_at": "2026-10-19T14:00:00Z", "updated_at": "2026-10-19T14:00:00Z"}"#
                }
                return (200, #"{"items": [\#(projects.joined(separator: ", "))], "next": null}"#)
            }
            let key = query.split(separator: "&").first { $0.hasPrefix("project=") }.map { String($0.dropFirst("project=".count)) }
            let listed = state.withLock { s in s.items.filter { $0.project == key } }
            return (200, #"{"items": [\#(listed.map(json).joined(separator: ", "))], "next": null}"#)
        }
        if path.hasSuffix("/evidence") { return (200, "[]") }
        if path.hasSuffix("/posts") { return (200, #"{"items": [], "next": null}"#) }
        let parts = path.split(separator: "/").map(String.init)                // v1 workspaces ws_1 items item_1
        guard parts.count == 5, parts[3] == "items", let found = find(parts[4]) else { return notFound }
        let id = "item_\(found.n)"
        switch method {
        case "GET":
            return (200, json(found))
        case "PATCH":
            state.withLock { $0.patches.append("PATCH \(path) If-Match \(ifMatch ?? "-") \(body)") }
            if role == "guest" { return (403, #"{"error": {"code": "forbidden", "message": "guests read projects; members and agents change them"}}"#) }
            if let ifMatch, ifMatch != "\(found.revision)" {
                return (409, #"{"error": {"code": "conflict", "message": "changed since revision \#(ifMatch): it's at \#(found.revision) (revision \#(found.revision))"}}"#)
            }
            let o = (try? JSONSerialization.jsonObject(with: Data(body.utf8))) as? [String: Any] ?? [:]
            guard let key = o["project"] as? String else { return (400, #"{"error": {"code": "invalid_request", "message": "nothing to change"}}"#) }
            if key == "GTM" { return (400, #"{"error": {"code": "invalid_request", "message": "GTM is archived: restore it first"}}"#) }
            move(id, to: key, parent: o["parent"] as? String)
            return (200, find(id).map(json) ?? "{}")
        default:
            return notFound
        }
    }
}

/// Core's answers from MoveCore: each request's path, query, If-Match and body (one line, its keys sorted).
private struct MoveTransport: ClientTransport {
    let core: MoveCore

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        var sent = ""
        if let body {
            let data = try await Data(collecting: body, upTo: 1 << 20)
            if let value = try? JSONSerialization.jsonObject(with: data, options: .fragmentsAllowed) {
                sent = String(decoding: try JSONSerialization.data(withJSONObject: value, options: [.sortedKeys, .fragmentsAllowed]), as: UTF8.self)
            }
        }
        let base = baseURL.path.trimmingCharacters(in: CharacterSet(charactersIn: "/")).isEmpty ? "" : baseURL.path
        let full = base + (request.path ?? "")
        let path = full.components(separatedBy: "?").first ?? full
        let query = full.contains("?") ? String(full.split(separator: "?", maxSplits: 1)[1]) : ""
        let (status, text) = core.answer(request.method.rawValue, path, query: query, ifMatch: request.headerFields[.ifMatch], body: sent)
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(text))
    }
}
