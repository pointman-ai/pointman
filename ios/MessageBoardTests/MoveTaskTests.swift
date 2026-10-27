import HTTPTypes
import OpenAPIRuntime
import SwiftUI
import XCTest
@testable import MessageBoard

/// Moving a task to another project (MB-627; James, thread 5918 [19407]; core's MB-625): the MoveTask each pick sends,
/// with its revision; a stale one's 409 and core's refusals in its words; the card's new ref at once, both boards following `item.moved`; the old ref still
/// opening it; its own thread kept; and the picker's rows and words.
@MainActor
final class MoveTaskTests: XCTestCase {
    // MARK: the move

    /// Under an epic: MoveTask with `to`, `epic` and its revision. The card has its ref there at once, MB's board drops it
    /// and what's under it, VOICE's gains it, and the old refs still find each one.
    func testMoveSendsTheProjectAndEpicWithItsRevision() async throws {
        let (model, core) = try await board("epic")
        await model.moveTask("item_1", to: "VOICE", under: "VOICE-3")
        XCTAssertEqual(core.moves(), [#"POST \#(Typed.path("/tasks/task_1:move")) {"epic":{"ref":"VOICE-3"},"revision":3,"task":{"id":{"value":"task_1"}},"to":{"key":"VOICE"}}"#])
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

    /// None: only `to`, so core puts it straight under the project.
    func testNoneSendsOnlyTheProject() async throws {
        let (model, core) = try await board("none")
        await model.moveTask("item_2", to: "VOICE", under: nil)
        XCTAssertEqual(core.moves(), [#"POST \#(Typed.path("/tasks/task_2:move")) {"revision":1,"task":{"id":{"value":"task_2"}},"to":{"key":"VOICE"}}"#])
        XCTAssertEqual(model.projects.items["item_2"]?.ref, "VOICE-7")
        XCTAssertEqual(model.notice, "MB-2 is now VOICE-7")
    }

    /// Someone changed it since (core's 409, `conflict`, its words naming revisions): it says so, not in revisions, nothing
    /// moves, and its fresh copy is read, so trying again sends the new revision and works.
    func testAStaleRevisionSaysSoAndTryingAgainWorks() async throws {
        let (model, core) = try await board("stale")
        core.bump("item_1")                                       // changed elsewhere: revision 4 in core, 3 here
        await model.moveTask("item_1", to: "VOICE", under: nil)
        XCTAssertEqual(model.notice, "Couldn't move MB-1: someone changed it just now. Try again.")
        XCTAssertEqual(model.projects.items["item_1"]?.ref, "MB-1")
        XCTAssertEqual(model.projects.items["item_1"]?.revision, 4)
        XCTAssertTrue(model.projects.boards["MB"]?.contains("item_1") ?? false)
        await model.moveTask("item_1", to: "VOICE", under: nil)
        XCTAssertEqual(core.moves(), [#"POST \#(Typed.path("/tasks/task_1:move")) {"revision":3,"task":{"id":{"value":"task_1"}},"to":{"key":"VOICE"}}"#,
                                      #"POST \#(Typed.path("/tasks/task_1:move")) {"revision":4,"task":{"id":{"value":"task_1"}},"to":{"key":"VOICE"}}"#])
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
        let moved = Self.item(2, ref: "VOICE-8", title: "Watch the relay", project: "VOICE", state: "Todo", category: "todo", rank: "e",
                              revision: 2, former: ["MB-2"])
        let toVoice = Typed.move(9, task: 2, from: ("Todo", "todo"), to: ("Todo", "todo"), by: 2, at: "2026-10-23T11:00:00Z",
                                 extra: ["fromProject": Typed.id("project", 100), "toProject": Typed.id("project", 200), "oldRef": "MB-2",
                                         "reason": "Moved from MB to VOICE"])
        model.apply([try Self.event("ev_2", ["task": moved, "move": toVoice], tasks: [Typed.taskSummary(2, "Watch the relay", ref: "VOICE-8")])])
        let projects = model.projects
        XCTAssertFalse(projects.boards["MB"]?.contains("item_2") ?? true)
        XCTAssertTrue(projects.boards["VOICE"]?.contains("item_2") ?? false)
        XCTAssertEqual(projects.cards("VOICE", in: .todo).map(\.ref), ["VOICE-5", "VOICE-8"])
        XCTAssertEqual(projects.item("MB-2")?.ref, "VOICE-8")
        XCTAssertEqual(projects.item("VOICE-8")?.id, "item_2")

        // a move between states is a move as before: nothing leaves a board
        let state = Self.item(1, ref: "MB-1", title: "Ship the relay", project: "MB", state: "In review", category: "review", revision: 4)
        let review = Typed.move(10, task: 1, from: ("In progress", "active"), to: ("In review", "review"), by: nil, at: "2026-10-23T11:01:00Z")
        model.apply([try Self.event("ev_3", ["task": state, "move": review])])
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

    // MARK: a board's filter, and links in the pickers (MB-660)

    /// A link's milestone, sprint or label (ProjectFilter.asked, by key): the Board, the Timeline and the Schedule show only
    /// what's in it, a task under one aiming at the milestone too (as the Timeline aims it); the chip names each as it's
    /// called, its id until that's loaded; a project link carries it.
    func testABoardsFilterShowsOnlyWhatsInIt() async throws {
        ProjectFilter.asked = [:]
        defer { ProjectFilter.asked = [:] }
        let (model, _) = try await board("filter")
        let projects = model.projects
        let api = try XCTUnwrap(model.api)
        let beta = ProjectFilter(milestone: "milestone_2"), sprint = ProjectFilter(sprint: "sprint_4")
        XCTAssertEqual(beta.parts(in: projects).map(\.name), ["milestone_2"], "its id until the milestones are loaded")
        await projects.loadPlans(api, ws: "ws_1")

        func cards(_ f: ProjectFilter?) -> [String] {
            let shown = CoreBoard(projects: projects, key: "MB", opens: { _ in }, drops: { _, _, _ in false }, filter: f)
            return shown.columns.flatMap { shown.cards(in: $0) }.compactMap(\.ref)
        }
        XCTAssertEqual(Set(cards(nil)), ["MB-1", "MB-2", "MB-5", "MB-6"])
        XCTAssertEqual(Set(cards(beta)), ["MB-1", "MB-5"], "MB-5 is under MB-1, which aims at Beta; MB-6 is a level further")
        XCTAssertEqual(Set(cards(sprint)), ["MB-1"])
        XCTAssertEqual(cards(ProjectFilter(milestone: "milestone_2", sprint: "sprint_9")), [], "each it names")
        XCTAssertEqual(cards(ProjectFilter(label: "ios")), [])
        var labelled = try XCTUnwrap(projects.items["item_2"])
        labelled.labelRefs = [ItemRef("iOS")]
        XCTAssertTrue(projects.holds(labelled, ProjectFilter(label: "ios")), "a label by its name, in any case")
        XCTAssertFalse(projects.holds(labelled, ProjectFilter(label: "mac")))

        let today = GanttDay.today
        XCTAssertEqual(GanttRows.timeline("MB", in: projects, today: today, unscheduled: true, filter: beta).compactMap(\.ref), ["MB-1", "MB-5"])
        XCTAssertEqual(GanttRows.timeline("MB", in: projects, today: today, unscheduled: true).compactMap(\.ref).count, 4)
        XCTAssertEqual(ScheduleGroup.of("MB", projects, today: today, filter: sprint).flatMap(\.rows).compactMap(\.item.ref), ["MB-1"])

        XCTAssertEqual(ProjectFilter(milestone: "milestone_2", sprint: "sprint_4", label: "ios").parts(in: projects).map(\.name),
                       ["Beta", "Sprint 4", "ios"])
        XCTAssertEqual(Ref.project("MB", milestone: "milestone_2").absoluteString, "pointman://project/MB?milestone=milestone_2")
        XCTAssertEqual(Ref.project("MB", sprint: "sprint_4").absoluteString, "pointman://project/MB?sprint=sprint_4")
        XCTAssertEqual(Ref.project("MB").absoluteString, "pointman://project/MB")
    }

    /// The Roadmap's initiative heading opens its initiative from its menu, by core's id as a post's link to it has it;
    /// Other projects isn't one, so it has none (loupe, thread 22629 [23054]).
    func testTheRoadmapsInitiativeHeadingHasItsLink() {
        let growth = GanttRow(id: "initiative:item_7", kind: .initiative, title: "Growth")
        XCTAssertEqual(GanttNameRow.initiative(growth), "init_7")
        XCTAssertEqual(ProjectLinkItems(initiative: "init_7", name: "Growth").url, Ref.item("init_7"))
        XCTAssertEqual(ProjectLinkItems(initiative: "init_7", name: "Growth").title, "Open Growth")
        XCTAssertNil(GanttNameRow.initiative(GanttRow(id: "initiative:", kind: .initiative, title: "Other projects")))
        XCTAssertNil(GanttNameRow.initiative(GanttRow(id: "MB", kind: .project, title: "Message Board")))
        XCTAssertEqual(ProjectLinkItems(key: "MB").url, Ref.project("MB"))
    }

    /// The pickers' rows name what they'd pick, so each has its link for its menu (Open, Copy Link): Duplicate of…'s tasks,
    /// Move to Project's projects and epics (None has none), and the project chooser's projects.
    func testThePickersRowsHaveTheirLinks() async throws {
        let (model, _) = try await board("links")
        let projects = model.projects
        XCTAssertEqual(projects.moveProjects(for: "item_1").map(\.link), [Ref.project("VOICE"), Ref.project("GTM")])
        XCTAssertEqual(projects.moveEpics(in: "VOICE").map(\.link), [nil, Ref.item("VOICE-3")])
        let duplicates = projects.duplicateRows(for: "item_1")
        XCTAssertFalse(duplicates.isEmpty)
        XCTAssertEqual(duplicates.map(\.link), duplicates.map { Ref.item($0.id) })
        let chooser = ProjectChooser.rows([ConnectedProject(key: "MB", name: "Message Board", source: .native)])
        XCTAssertEqual(chooser.map(\.link), [Ref.project("MB"), nil], "Add a project board is an action, with nothing to open")
    }

    /// Its card's activity: "james moved it to VOICE", "MB-1 is now VOICE-7", and no Undo (core moves it back instead).
    func testTheMoveInItsActivity() throws {
        let typed = Typed.move(8, task: 1, from: ("In progress", "active"), to: ("In progress", "active"), by: 1, at: "2026-10-23T11:00:00Z",
                               extra: ["fromProject": Typed.id("project", 100), "toProject": Typed.id("project", 200), "oldRef": "MB-1",
                                       "reason": "Moved from MB to VOICE"])
        let linked = try BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json(
            Typed.linkedItems(tasks: [Typed.taskSummary(1, "Ship the relay", "In progress", "active", ref: "VOICE-7")], projects: Self.projects)))
        let m = try XCTUnwrap(BoardV1.Move(try BoardV1.decode(Components.Schemas.Move.self, from: Typed.json(typed)), linked: Linked(linked)))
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

    /// MB, VOICE and GTM, as Linked carries them.
    nonisolated static var projects: [[String: Any]] {
        [Typed.projectSummary(100, key: "MB", title: "Message Board"), Typed.projectSummary(200, key: "VOICE", title: "Voice calls"),
         Typed.projectSummary(300, key: "GTM", title: "Go to market")]
    }

    nonisolated static let projectNumbers = ["MB": 100, "VOICE": 200, "GTM": 300]

    /// A task or an epic as GetTask, ListTasks and MoveTask answer it (a level's own message, its shared fields in its
    /// Work): `parent` an item it's under (a task's `parentTask`, else an epic), its sprint and milestone by their ids,
    /// its own thread, and the refs it had (`pastRefs`).
    nonisolated static func item(_ n: Int, ref: String, title: String, project: String, level: String = "task", state: String = "In progress",
                                 category: String = "active", parent: String? = nil, parentLevel: String = "task", sprint: Int? = nil,
                                 milestone: Int? = nil, thread: Int? = nil, rank: String = "a", revision: Int = 1,
                                 former: [String] = []) -> [String: Any] {
        var work: [String: Any] = [:]
        if let thread { work["thread"] = Typed.id("thr", thread) }
        var extra: [String: Any] = [:]
        if let parent, let p = BoardV1.idNumber(parent) { extra[parentLevel == "epic" ? "epic" : "parentTask"] = Typed.id(parentLevel, p) }
        if let sprint { extra["sprint"] = Typed.id("sprint", sprint) }
        if let milestone { extra["milestone"] = Typed.id("milestone", milestone) }
        if !former.isEmpty { extra["pastRefs"] = former }
        let pn = projectNumbers[project] ?? 1
        return level == "epic"
            ? Typed.epic(n, title, state, category, ref: ref, project: pn, rank: rank, work: work, extra: extra)
            : Typed.task(n, title, state, category, ref: ref, project: pn, rank: rank, revision: revision, work: work, extra: extra)
    }

    private static func tiles() -> TouchTiles {
        let kept = UserDefaults(suiteName: "movetask-render") ?? .standard
        kept.removePersistentDomain(forName: "movetask-render")
        return TouchTiles(defaults: kept, key: "tiles")
    }

    /// An item.moved as AppModel gets it from ListEvents, with the projects (and `tasks`' summaries) linked.
    static func event(_ cursor: String, _ payload: [String: Any], tasks: [[String: Any]] = []) throws -> BoardEvent {
        try Typed.boardEvent(Typed.event(cursor, "item.moved", payload), linked: Typed.linkedItems(tasks: tasks, projects: projects))
    }
}

/// A board behind the sheet in the renders: as a long-press in My work leaves it.
private struct MyWorkSheetBackdrop: View {
    var body: some View {
        NavigationStack { MyWorkView() }
    }
}

/// The stand-in core's items, changed as core changes them on a move (MB-625), and the MoveTasks sent, on the typed calls.
final class MoveCore: @unchecked Sendable {
    struct Item { var n: Int; var ref: String; var title: String; var project: String; var level = "task"; var state = "In progress"
        var category = "active"; var parent: String? = nil; var sprint: Int? = nil; var milestone: Int? = nil
        var thread: Int? = nil; var rank = "a"; var revision = 1; var former: [String] = [] }

    private let state = Locked<(items: [Item], next: [String: Int], moves: [String])>(([], [:], []))
    let role: String

    init(role: String) {
        self.role = role
        state.withLock {
            $0.items = [
                Item(n: 1, ref: "MB-1", title: "Ship the relay", project: "MB", sprint: 4, milestone: 2, thread: 868, rank: "a", revision: 3),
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

    /// the MoveTasks sent: "POST …/tasks/task_1:move {body, its keys sorted}"
    func moves() -> [String] { state.withLock { $0.moves } }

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

    private func json(_ i: Item) -> [String: Any] {
        let parentLevel = state.withLock { s in s.items.first { "item_\($0.n)" == i.parent }?.level } ?? "task"
        return MoveTaskTests.item(i.n, ref: i.ref, title: i.title, project: i.project, level: i.level, state: i.state, category: i.category,
                                  parent: i.parent, parentLevel: parentLevel, sprint: i.sprint, milestone: i.milestone, thread: i.thread,
                                  rank: i.rank, revision: i.revision, former: i.former)
    }

    /// an item by its typed id (`task_1`, `epic_30`), its ref, or a ref it had
    private func find(_ name: String, level: String) -> Item? {
        state.withLock { s in
            let mine = s.items.filter { $0.level == level }
            return mine.first { "\(level)_\($0.n)" == name || $0.ref == name } ?? mine.first { $0.former.contains(name) }
        }
    }

    private var linked: [String: Any] { Typed.linkedItems(projects: MoveTaskTests.projects) }

    func answer(_ method: String, _ path: String, query: String, body: String) -> (Int, Any) {
        let notFound = (404, ["error": ["code": "not_found", "message": "Not Found"]])
        let project = query.split(separator: "&").first { $0.hasPrefix("project=") }.map { String($0.dropFirst("project=".count)) }
        switch (method, path) {
        case ("GET", Typed.mePath):
            return (200, Typed.me(role: role))
        case ("GET", Typed.path("/projects")):
            let projects = [(100, "MB", "Message Board", "a"), (200, "VOICE", "Voice calls", "b"), (300, "GTM", "Go to market", "c")]
            return (200, ["projects": projects.map { Typed.project($0.0, key: $0.1, title: $0.2, rank: $0.3) }])
        case ("GET", Typed.path("/epics")), ("GET", Typed.path("/tasks")):
            let level = path.hasSuffix("/epics") ? "epic" : "task"
            let listed = state.withLock { s in s.items.filter { $0.project == project && $0.level == level } }
            return (200, [level == "epic" ? "epics" : "tasks": listed.map(json), "linked": linked])
        case ("GET", Typed.path("/sprints")):
            return (200, ["sprints": [["id": Typed.id("sprint", 4), "name": "Sprint 4", "team": "apps"]]])
        case ("GET", Typed.path("/milestones")):
            return (200, ["milestones": [["id": Typed.id("milestone", 2), "project": Typed.id("project", 100), "slug": "beta", "title": "Beta"]]])
        case ("GET", Typed.path("/moves")):
            return (200, ["moves": [Any]()])
        case ("GET", Typed.path("/posts")):
            return (200, ["posts": [Any]()])
        default:
            break
        }
        let parts = path.dropFirst(Typed.path("").count).split(separator: "/").map(String.init)   // tasks task_1[:move]
        guard parts.count == 2, ["tasks", "epics"].contains(parts[0]) else { return notFound }
        let level = parts[0] == "tasks" ? "task" : "epic"
        let segment = parts[1].split(separator: ":").map(String.init)
        let name = segment[0], verb: String? = segment.count > 1 ? segment[1] : nil
        guard let found = find(name, level: level) else { return notFound }
        let id = "item_\(found.n)"
        switch (method, verb) {
        case ("GET", nil):
            return (200, [level: json(found), "linked": linked])
        case ("POST", "move"?):
            state.withLock { $0.moves.append("POST \(path) \(body)") }
            if role == "guest" { return (403, ["error": ["code": "forbidden", "message": "guests read projects; members and agents change them"]]) }
            let o = (try? JSONSerialization.jsonObject(with: Data(body.utf8))) as? [String: Any] ?? [:]
            guard let key = (o["to"] as? [String: Any])?["key"] as? String else {
                return (400, ["error": ["code": "invalid_request", "message": "to: a project"]])
            }
            if key == "GTM" { return (400, ["error": ["code": "invalid_request", "message": "GTM is archived: restore it first"]]) }
            if let sent = o["revision"] as? Int, sent != found.revision {     // as core words it (a local core's, 24 Oct)
                return (409, ["error": ["code": "conflict",
                                        "message": "changed since revision \(sent): it's at \(found.revision) (revision \(found.revision))"]])
            }
            move(id, to: key, parent: (o["epic"] as? [String: Any])?["ref"] as? String)
            return (200, ["task": find(name, level: "task").map(json) ?? [:], "linked": linked])
        default:
            return notFound
        }
    }
}

/// Core's answers from MoveCore: each request's path, query and body (one line, its keys sorted).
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
        let (status, answer) = core.answer(request.method.rawValue, path, query: query, body: sent)
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(Typed.json(answer)))
    }
}
