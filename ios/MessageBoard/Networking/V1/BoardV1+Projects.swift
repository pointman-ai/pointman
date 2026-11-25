import Foundation
import OpenAPIRuntime

// Projects on the typed API (docs/dev/projects.md, docs/dev/types.md): initiatives, projects, epics and tasks, each
// level with its own type and calls (GetTask, GetEpic…); moves (the only way an item's state changes, each one logged
// and undoable), the manual order, sprints and milestones. The apps keep every level as one `Item`, keyed as /v1 keyed
// them (`item_412`: the levels share one number), and each call names it at its level (`task_412`) or by its ref
// (`MB-14`). Shared with the Mac.

extension BoardV1 {
    /// An initiative, project, epic or task, as the boards, cards and charts draw any of them: typed /v1 answers each level
    /// as its own type (Task, Epic, Project, Initiative, each with its Work), read into this one. What it names is kept
    /// as ItemRefs (ItemRefs.swift), from the summaries its answer linked.
    struct Item: Hashable, Sendable, Codable {
        /// `item_412`: the app's key for it at any level (the levels share one number); each call names it at its level
        var id: String
        /// task, epic, project or initiative
        var level: String
        /// task, bug, feature, or one of the workspace's own
        var kind: String
        var title: String
        /// its state's name ("In review"), and the category it's in (review)
        var state: String
        var category: String
        /// MB-12; a project's key (MB); none for an initiative
        var ref: String? = nil
        var body: String? = nil
        /// how it was closed: completed, not_planned or duplicate
        var outcome: String? = nil
        /// its place in the one manual order
        var rank: String = ""
        /// changes are taken only at the revision they were made from
        var revision: Int = 0
        /// open, not held, and nothing it needs is open
        var ready: Bool = false
        var held: String? = nil
        var why: String? = nil
        var hill: String? = nil
        var appetite: String? = nil
        var slug: String? = nil
        /// a project's or an initiative's
        var goal: String? = nil
        /// a project's: whose sprints its tasks are planned in
        var team: String? = nil
        /// a project's auto mode (MB-526)
        var auto: Bool? = nil
        var priority: String? = nil
        var estimate: Double? = nil
        /// posts about it outside the channels for it (MB-618)
        var postCount: Int? = nil
        /// evidence that closes it by itself: pr.merged
        var doneWhen: [String]? = nil
        /// what needs a look: held, blocked, waiting, stale, working
        var attention: [String]? = nil
        /// its days, `2026-10-05`
        var start: String? = nil
        var target: String? = nil
        var deadline: String? = nil
        var createdAt: Date? = nil
        var updatedAt: Date? = nil
        var closedAt: Date? = nil
        var startedAt: Date? = nil
        /// a project's, while it's archived (MB-537)
        var archivedAt: Date? = nil
        /// an epic's, a project's or an initiative's tasks by category (`done`: 3)
        var progress: [String: Int]? = nil
        var ownerRef: ItemRef? = nil
        /// a project's
        var leadRef: ItemRef? = nil
        /// the item it's under: a task's parent task or epic, an epic's epic, a project's initiative
        var parentRef: ItemRef? = nil
        var projectRef: ItemRef? = nil
        var sprintRef: ItemRef? = nil
        var milestoneRef: ItemRef? = nil
        /// its own channel, what Discuss opens (`Work.channel`)
        var channelRef: ItemRef? = nil
        var doerRefs: [ItemRef] = []
        var reviewerRefs: [ItemRef] = []
        var workingRefs: [ItemRef] = []
        var needRefs: [ItemRef] = []
        var relateRefs: [ItemRef] = []
        /// a task closed as a duplicate: its original
        var duplicateRefs: [ItemRef] = []
        var linkRefs: [ItemRef] = []
        var labelRefs: [ItemRef] = []
        /// TYPES-11: typed /v1 has no `waiting_on` (its attention and needs say it), so this stays empty
        var waitingOnRefs: [ItemRef] = []
    }

    /// A change to an item's state, by someone or on evidence, with why. Undo takes it back.
    struct Move: Hashable, Identifiable, Sendable {
        let id: String
        /// the item's key, `item_412`
        var item: String
        /// who moved it (a handle); nil: on evidence
        var by: String? = nil
        var fromState: String? = nil
        var toState: String
        var toCategory: String
        var reason: String? = nil
        /// what made it: pr.merged, deploy.succeeded; nil when someone did
        var event: String? = nil
        /// what shows it: a commit, a PR or a post, as a link
        var evidence: String? = nil
        var at: Date? = nil
        /// the move this one took back
        var undoOf: String? = nil
        var undoneAt: Date? = nil
        /// a move to another project (MB-625): the ref it had there (MB-12), and its ref now (VOICE-7), else that
        /// project's key when its answer didn't link the task
        var fromRef: String? = nil
        var toRef: String? = nil
    }

    /// A team's dated stretch of work: its first and last days, `2026-10-05`.
    struct Sprint: Hashable, Identifiable, Sendable {
        let id: String
        var name: String
        var start: String
        var finish: String
        var team: String
    }

    /// A dated goal in a project (its key), named in its file by its slug.
    struct Milestone: Hashable, Identifiable, Sendable {
        let id: String
        var project: String
        var slug: String
        var title: String
        var target: String? = nil
        var deadline: String? = nil
        var why: String? = nil
        var body: String? = nil
    }

    /// What to list: any mix of these (`mine`: what you own or do).
    struct ItemFilter: Hashable {
        var project: String?
        var level: String?
        var category: String?
        var mine: Bool?
    }

    // MARK: naming an item at its level

    /// Each level's id prefix (`task_412`, `init_3`).
    static func idPrefix(_ level: String) -> String? {
        switch level {
        case "task": Components.Schemas.TaskRef.prefix
        case "epic": Components.Schemas.EpicRef.prefix
        case "project": Components.Schemas.ProjectRef.prefix
        case "initiative": Components.Schemas.InitiativeRef.prefix
        default: nil
        }
    }

    /// An item as typed /v1 takes it at `level` (a path's {task}, a query's task=): its key or any level's id as that
    /// level's id (`item_412` -> `task_412`), a ref or a key (MB-12, MB) as it is.
    static func named(_ item: String, _ level: String) -> String {
        guard let n = idNumber(item), let prefix = idPrefix(level) else { return item }
        return "\(prefix)_\(n)"
    }

    /// The app's key for an item, from any level's id (`task_412` -> `item_412`).
    static func itemKey(_ id: (any TypedRef)?) -> String? { id?.number.map { "item_\($0)" } }

    /// The item a move or a need names, whichever level it is.
    static func itemKey(_ r: Components.Schemas.ItemRef?) -> String? { r?.id.flatMap(idNumber).map { "item_\($0)" } }

    /// The levels an item's name can be: a key (MB) a project's, a ref (MB-12) a task's or an epic's, a typed id its
    /// own, and the app's key (`item_412`) any.
    static func levels(of item: String) -> [String] {
        if item.wholeMatch(of: /[A-Z][A-Z0-9]{1,9}/) != nil { return ["project"] }
        if item.wholeMatch(of: /[A-Z][A-Z0-9]{0,9}-[0-9]+/) != nil { return ["task", "epic"] }
        for level in ["task", "epic", "project", "initiative"] where item.hasPrefix((idPrefix(level) ?? level) + "_") {
            return [level]
        }
        return ["task", "epic", "project", "initiative"]
    }

    /// An item by its id (any level's, or the app's key) or its ref, as a request's TaskRef, EpicRef or ProjectRef.
    static func taskRef(_ item: String) -> Components.Schemas.TaskRef {
        if let n = idNumber(item) { return Components.Schemas.TaskRef(n) }
        return Components.Schemas.TaskRef(name: item)
    }

    static func epicRef(_ item: String) -> Components.Schemas.EpicRef {
        if let n = idNumber(item) { return Components.Schemas.EpicRef(n) }
        return Components.Schemas.EpicRef(name: item)
    }

    static func projectRef(_ item: String) -> Components.Schemas.ProjectRef {
        if let n = idNumber(item) { return Components.Schemas.ProjectRef(n) }
        return Components.Schemas.ProjectRef(name: item)
    }

    static func initiativeId(_ item: String) -> Components.Schemas.InitiativeRef {
        if let n = idNumber(item) { return Components.Schemas.InitiativeRef(n) }
        return Components.Schemas.InitiativeRef(name: item)
    }

    /// core's number in an id (`item_412`, `task_412`); a ref (MB-12) or a key has none
    static func idNumber(_ item: String) -> Int? {
        guard item.contains("_"), let digits = item.split(separator: "_").last else { return nil }
        return Int(digits)
    }

    // MARK: reading

    /// Every item that matches, in the one manual order, following the pages. typed /v1 lists each level on its own: a
    /// project's board is its epics' and its tasks' lists together. Closed ones come too, as /v1 listed them.
    func allItems(_ filter: ItemFilter, in ws: String) async throws -> [Item] {
        let member = filter.mine == true ? try await myHandle() : nil
        let category = filter.category.map { BoardV1.enumValue($0, "CATEGORY_") }
        var all: [Item] = []
        if filter.level == "project" { all = try await projects(in: ws) }
        if filter.level == "initiative" {
            all = try await every { (after: String?) -> ([Item], String?) in
                switch try await client.listInitiatives(path: .init(workspace_id: ws), query: .init(
                    member: member, category: category, closed: true, after: after, limit: 200)) {
                case .ok(let ok):
                    let page = try ok.body.json
                    let linked = Linked(page.linked)
                    return ((page.initiatives ?? []).compactMap { Item($0, linked: linked) }, page.page?.next)
                case .undocumented(let status, let payload): throw await Failure(status, payload)
                }
            }
        }
        if filter.level == nil || filter.level == "epic" {
            all += try await every { (after: String?) -> ([Item], String?) in
                switch try await client.listEpics(path: .init(workspace_id: ws), query: .init(
                    project: filter.project, member: member, category: category, closed: true, after: after, limit: 200)) {
                case .ok(let ok):
                    let page = try ok.body.json
                    let epics = page.epics ?? []
                    let names = await self.plans(epics.map(\.sprint), epics.map(\.milestone), in: ws)
                    return (epics.compactMap { Item($0, linked: Linked(page.linked), plans: names) }, page.page?.next)
                case .undocumented(let status, let payload): throw await Failure(status, payload)
                }
            }
        }
        if filter.level == nil || filter.level == "task" {
            all += try await every { (after: String?) -> ([Item], String?) in
                switch try await client.listTasks(path: .init(workspace_id: ws), query: .init(
                    project: filter.project, member: member, category: category, closed: true, after: after, limit: 200)) {
                case .ok(let ok):
                    let page = try ok.body.json
                    let tasks = page.tasks ?? []
                    let names = await self.plans(tasks.map(\.sprint), tasks.map(\.milestone), in: ws)
                    return (tasks.compactMap { Item($0, linked: Linked(page.linked), plans: names) }, page.page?.next)
                case .undocumented(let status, let payload): throw await Failure(status, payload)
                }
            }
        }
        return all.sorted { ($0.rank, Self.idNumber($0.id) ?? 0) < ($1.rank, Self.idNumber($1.id) ?? 0) }
    }

    /// The live projects (or the archived ones), in the manual order, with where each one's board comes from.
    func projects(archived: Bool = false, in ws: String) async throws -> [Item] {
        try await typedProjects(archived: archived, in: ws).items
    }

    /// The projects as typed /v1 answers them (their sources too: ConnectedProject reads those), and as items.
    func typedProjects(archived: Bool = false, in ws: String) async throws
        -> (projects: [Components.Schemas.Project], items: [Item]) {
        switch try await client.listProjects(path: .init(workspace_id: ws), query: .init(archived: archived ? true : nil)) {
        case .ok(let ok):
            let page = try ok.body.json
            let linked = Linked(page.linked)
            let projects = (page.projects ?? []).sorted { ($0.rank ?? "") < ($1.rank ?? "") }
            return (projects, projects.compactMap { Item($0, linked: linked) })
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Connects a project (owners and admins): a new one of core's own, or what an extension's board opens by its
    /// target. A key that's taken is a 409.
    func connectProject(key: String, name: String, source: ConnectedProject.Source, in ws: String) async throws -> ConnectedProject {
        var project = Components.Schemas.Project(key: key, work: .init(title: name))
        if case .ext(let ext, let open, let target) = source {
            project.source = .init(_extension: .init(ext), open: open, target: V1Models.decoded(target, as: OpenAPIObjectContainer.self))
        }
        switch try await client.createProject(path: .init(workspace_id: ws), body: .json(.init(project: project))) {
        case .created(let made):
            return try made.body.json.project.flatMap(ConnectedProject.init) ?? ConnectedProject(key: key, name: name, source: source)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Archives a project (out of the lists, task search and auto mode, until it's restored), or restores one: its
    /// key's board as it is now.
    func archive(project key: String, restore: Bool = false, in ws: String) async throws -> ConnectedProject {
        let ref = Self.projectRef(key)
        let got: Components.Schemas.Project?
        if restore {
            switch try await client.restoreProject(path: .init(workspace_id: ws, project_id: key), body: .json(.init(project: ref))) {
            case .ok(let ok): got = try ok.body.json.project
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        } else {
            switch try await client.archiveProject(path: .init(workspace_id: ws, project_id: key), body: .json(.init(project: ref))) {
            case .ok(let ok): got = try ok.body.json.project
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
        guard let p = got.flatMap(ConnectedProject.init) else { throw Failure.answer("project") }
        return p
    }

    /// An item's whole set of channels, by its key or ref (MB, MB-12): those linked to it or to anything under it, and
    /// those with a post about one of them, every page.
    func channels(of item: String, in ws: String) async throws -> [Int] {
        try await Self.everyPage { after in
            switch try await client.listChannels(path: .init(workspace_id: ws), query: .init(after: after, limit: Self.most, item: item)) {
            case .ok(let ok):
                let page = try ok.body.json
                return ((page.channels ?? []).compactMap { BoardV1.number($0.id) }, page.page?.next)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
    }

    /// One item by its id or ref, at its level. Not knowing it (a link's `MB-12`, an `item_412` not loaded): the task
    /// of that name, then the epic, the project, the initiative, as a level's call doesn't find another level's item.
    func item(_ item: String, level: String? = nil, in ws: String) async throws -> Item {
        let levels = level.map { [$0] } ?? Self.levels(of: item)
        var missed: Error?
        for level in levels {
            do {
                return try await one(item, level: level, in: ws)
            } catch let failure as Failure where failure.status == 404 && levels.count > 1 {
                missed = failure
            }
        }
        throw missed ?? Failure.invalid("That isn't an item's id or ref.")
    }

    private func one(_ item: String, level: String, in ws: String) async throws -> Item {
        let name = Self.named(item, level)
        switch level {
        case "task":
            switch try await client.getTask(path: .init(workspace_id: ws, task_id: name)) {
            case .ok(let ok): let r = try ok.body.json; return try await took(task: r.task, r.linked, in: ws)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        case "epic":
            switch try await client.getEpic(path: .init(workspace_id: ws, epic_id: name)) {
            case .ok(let ok): let r = try ok.body.json; return try await took(epic: r.epic, r.linked, in: ws)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        case "project":
            switch try await client.getProject(path: .init(workspace_id: ws, project_id: name)) {
            case .ok(let ok): let r = try ok.body.json; return try took(project: r.project, r.linked)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        default:
            switch try await client.getInitiative(path: .init(workspace_id: ws, initiative_id: name)) {
            case .ok(let ok): let r = try ok.body.json; return try took(initiative: r.initiative, r.linked)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
    }

    /// An item's moves, newest first: by hand or on evidence (a PR, a deploy, a run), each with why.
    func moves(of item: String, level: String, in ws: String) async throws -> [Move] {
        let name = Self.named(item, level)
        let query = Operations.ListMoves.Input.Query(task: level == "task" ? name : nil, epic: level == "epic" ? name : nil,
                                                     project: level == "project" ? name : nil,
                                                     initiative: level == "initiative" ? name : nil)
        switch try await client.listMoves(path: .init(workspace_id: ws), query: query) {
        case .ok(let ok):
            let r = try ok.body.json
            let linked = Linked(r.linked)
            return (r.moves ?? []).compactMap { Move($0, linked: linked) }
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The posts about a task (MB-526), newest first, each with its channel: `elsewhere` leaves out those in channels for
    /// it, which its card shows as the comments. `after`: the last page's `next`. (the old /v1 answered an epic's too; the typed
    /// ListPosts takes a task.)
    func posts(of item: String, in ws: String, elsewhere: Bool = true, after: String? = nil,
               limit: Int = 20) async throws -> (posts: [TaskPosts.Entry], next: String?) {
        let query = Operations.ListPosts.Input.Query(task: Self.named(item, "task"), after: after, limit: Int32(limit),
                                                     elsewhere: elsewhere ? true : nil)
        switch try await client.listPosts(path: .init(workspace_id: ws), query: query) {
        case .ok(let ok):
            let page = try ok.body.json
            return (TaskPosts.entries(page), page.page?.next)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The sprints, earliest first (a team's, given one).
    func sprints(team: String? = nil, in ws: String) async throws -> [Sprint] {
        switch try await client.listSprints(path: .init(workspace_id: ws), query: .init(team: team)) {
        case .ok(let ok):
            let got = (try ok.body.json.sprints ?? []).compactMap { Sprint($0) }
            BoardV1.planNames.withLock { $0[ws, default: Plans()].sprints.merge(got.map { ($0.id, $0.name) }) { _, new in new } }
            return got
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The milestones, by target date (a project's, given its key).
    func milestones(project: String? = nil, in ws: String) async throws -> [Milestone] {
        switch try await client.listMilestones(path: .init(workspace_id: ws), query: .init(project: project)) {
        case .ok(let ok):
            let r = try ok.body.json
            let linked = Linked(r.linked)
            let got = (r.milestones ?? []).compactMap { Milestone($0, linked: linked) }
            BoardV1.planNames.withLock { $0[ws, default: Plans()].milestones.merge(got.map { ($0.id, $0.slug) }) { _, new in new } }
            return got
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: changing

    /// Moves an item to a state of its kind ("In review") or a category, with why. Undo it with `undo(_:)`. Closing it
    /// as a duplicate (`outcome` duplicate) names its original, `duplicateOf` (MB-12): core links them in the same step
    /// (MB-576).
    func move(_ item: String, level: String, to state: String, reason: String? = nil, outcome: String? = nil,
              duplicateOf: String? = nil, in ws: String) async throws -> Move {
        let name = Self.named(item, level)
        let outcome = outcome.map { BoardV1.enumValue($0, "OUTCOME_") }
        let answer: (Components.Schemas.Move?, Components.Schemas.Linked?)
        switch level {
        case "task":
            switch try await client.transitionTask(path: .init(workspace_id: ws, task_id: name), body: .json(.init(
                duplicateOf: duplicateOf.map(Self.taskRef), outcome: outcome, reason: reason, task: Self.taskRef(name), to: state))) {
            case .ok(let ok): let r = try ok.body.json; answer = (r.move, r.linked)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        case "epic":
            switch try await client.transitionEpic(path: .init(workspace_id: ws, epic_id: name), body: .json(.init(
                duplicateOf: duplicateOf.map(Self.epicRef), epic: Self.epicRef(name), outcome: outcome, reason: reason, to: state))) {
            case .ok(let ok): let r = try ok.body.json; answer = (r.move, r.linked)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        case "project":
            switch try await client.transitionProject(path: .init(workspace_id: ws, project_id: name), body: .json(.init(
                outcome: outcome, project: Self.projectRef(name), reason: reason, to: state))) {
            case .ok(let ok): let r = try ok.body.json; answer = (r.move, r.linked)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        default:
            switch try await client.transitionInitiative(path: .init(workspace_id: ws, initiative_id: name), body: .json(.init(
                initiative: Self.initiativeId(name), outcome: outcome, reason: reason, to: state))) {
            case .ok(let ok): let r = try ok.body.json; answer = (r.move, r.linked)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
        guard let m = answer.0.flatMap({ Move($0, linked: Linked(answer.1)) }) else { throw Failure.answer("move") }
        return m
    }

    /// Moves a task to another project (MB-625, MoveTask), with everything under it: under `epic` there (its ref or
    /// id), else straight under the project, only if it's still at `revision`. It keeps its id and gets a ref there;
    /// core answers with it as it is now. A stale revision is a 409; an archived project, an epic elsewhere or a guest
    /// are refused in a sentence.
    func transfer(_ item: String, to project: String, under epic: String? = nil, revision: Int, in ws: String) async throws -> Item {
        let name = Self.named(item, "task")
        switch try await client.moveTask(path: .init(workspace_id: ws, task_id: name), body: .json(.init(
            epic: epic.map(Self.epicRef), revision: Int32(revision), task: Self.taskRef(name), to: Self.projectRef(project)))) {
        case .ok(let ok): let r = try ok.body.json; return try await took(task: r.task, r.linked, in: ws)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Takes a move back: the item returns to where it was, and the undo is logged too.
    func undo(_ move: String, in ws: String) async throws -> Move {
        switch try await client.undoMove(path: .init(workspace_id: ws, move_id: move), body: .json(.init(move: .init(move)))) {
        case .ok(let ok):
            let r = try ok.body.json
            guard let m = r.move.flatMap({ Move($0, linked: Linked(r.linked)) }) else { throw Failure.answer("move") }
            return m
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Deletes a task for good, its moves, evidence and links with it (MB-576): the workspace's owners and admins, from
    /// an app. Core refuses while items sit under it, and says so.
    func deleteItem(_ item: String, level: String, in ws: String) async throws {
        let name = Self.named(item, level)
        switch level {
        case "task":
            switch try await client.deleteTask(path: .init(workspace_id: ws, task_id: name)) {
            case .ok: return
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        case "epic":
            switch try await client.deleteEpic(path: .init(workspace_id: ws, epic_id: name)) {
            case .ok: return
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        default:
            throw Failure.invalid("Only a task or an epic is deleted here.")
        }
    }

    /// Puts an item just before or just after another of its level in the manual order.
    func rank(_ item: String, level: String, before: String? = nil, after: String? = nil, in ws: String) async throws -> Item {
        let name = Self.named(item, level)
        switch level {
        case "task":
            switch try await client.rankTask(path: .init(workspace_id: ws, task_id: name), body: .json(.init(
                after: after.map(Self.taskRef), before: before.map(Self.taskRef), task: Self.taskRef(name)))) {
            case .ok(let ok): let r = try ok.body.json; return try await took(task: r.task, r.linked, in: ws)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        case "epic":
            switch try await client.rankEpic(path: .init(workspace_id: ws, epic_id: name), body: .json(.init(
                after: after.map(Self.epicRef), before: before.map(Self.epicRef), epic: Self.epicRef(name)))) {
            case .ok(let ok): let r = try ok.body.json; return try await took(epic: r.epic, r.linked, in: ws)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        case "project":
            switch try await client.rankProject(path: .init(workspace_id: ws, project_id: name), body: .json(.init(
                after: after.map(Self.projectRef), before: before.map(Self.projectRef), project: Self.projectRef(name)))) {
            case .ok(let ok): let r = try ok.body.json; return try took(project: r.project, r.linked)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        default:
            switch try await client.rankInitiative(path: .init(workspace_id: ws, initiative_id: name), body: .json(.init(
                after: after.map(Self.initiativeId), before: before.map(Self.initiativeId), initiative: Self.initiativeId(name)))) {
            case .ok(let ok): let r = try ok.body.json; return try took(initiative: r.initiative, r.linked)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
    }

    /// A project's auto mode on or off (MB-526): a task whose blockers are all done tells its agent once it's free.
    func setAuto(_ project: String, _ on: Bool, in ws: String) async throws -> Item {
        let name = Self.named(project, "project")
        // named in the mask: standard JSON leaves a false out, which would change nothing
        switch try await client.updateProject(path: .init(workspace_id: ws, project_id: name), body: .json(.init(
            changes: .init(auto: on), project: Self.projectRef(name), updateMask: "auto"))) {
        case .ok(let ok): let r = try ok.body.json; return try took(project: r.project, r.linked)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Moves an item's `start` or `target` (`2026-10-05`; nil clears it), only if it's still at `revision`: someone's
    /// change since is a 409, said in words.
    func replan(_ item: Item, _ end: String, to day: String?, in ws: String) async throws -> Item {
        let name = Self.named(item.id, item.level)
        let work = Components.Schemas.Work(start: end == "start" ? BoardV1.day(day) : nil,
                                           target: end == "target" ? BoardV1.day(day) : nil)
        let mask = "work.\(end)", revision = Int32(item.revision)
        do {
            switch item.level {
            case "task":
                switch try await client.updateTask(path: .init(workspace_id: ws, task_id: name), body: .json(.init(
                    changes: .init(work: work), revision: revision, task: Self.taskRef(name), updateMask: mask))) {
                case .ok(let ok): let r = try ok.body.json; return try await took(task: r.task, r.linked, in: ws)
                case .undocumented(let status, let payload): throw await Failure(status, payload)
                }
            case "epic":
                switch try await client.updateEpic(path: .init(workspace_id: ws, epic_id: name), body: .json(.init(
                    changes: .init(work: work), epic: Self.epicRef(name), revision: revision, updateMask: mask))) {
                case .ok(let ok): let r = try ok.body.json; return try await took(epic: r.epic, r.linked, in: ws)
                case .undocumented(let status, let payload): throw await Failure(status, payload)
                }
            case "project":
                switch try await client.updateProject(path: .init(workspace_id: ws, project_id: name), body: .json(.init(
                    changes: .init(work: work), project: Self.projectRef(name), revision: revision, updateMask: mask))) {
                case .ok(let ok): let r = try ok.body.json; return try took(project: r.project, r.linked)
                case .undocumented(let status, let payload): throw await Failure(status, payload)
                }
            default:
                switch try await client.updateInitiative(path: .init(workspace_id: ws, initiative_id: name), body: .json(.init(
                    changes: .init(work: work), initiative: Self.initiativeId(name), revision: revision, updateMask: mask))) {
                case .ok(let ok): let r = try ok.body.json; return try took(initiative: r.initiative, r.linked)
                case .undocumented(let status, let payload): throw await Failure(status, payload)
                }
            }
        } catch let failure as Failure where failure.status == 409 {
            throw Failure(status: 409, code: failure.code, message: "Someone changed it just now. Try again.")
        }
    }

    /// An item's own channel (`ch_868`), made the first time it's asked for, named with its ref. Read and post in it with
    /// the channel routes.
    func channel(of item: String, level: String, in ws: String) async throws -> String {
        let name = Self.named(item, level)
        let work: Components.Schemas.Work?
        switch level {
        case "task":
            switch try await client.discussTask(path: .init(workspace_id: ws, task_id: name), body: .json(.init(task: Self.taskRef(name)))) {
            case .ok(let ok): work = try ok.body.json.task?.work
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        case "epic":
            switch try await client.discussEpic(path: .init(workspace_id: ws, epic_id: name), body: .json(.init(epic: Self.epicRef(name)))) {
            case .ok(let ok): work = try ok.body.json.epic?.work
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        case "project":
            switch try await client.discussProject(path: .init(workspace_id: ws, project_id: name), body: .json(.init(
                project: Self.projectRef(name)))) {
            case .ok(let ok): work = try ok.body.json.project?.work
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        default:
            switch try await client.discussInitiative(path: .init(workspace_id: ws, initiative_id: name), body: .json(.init(
                initiative: Self.initiativeId(name)))) {
            case .ok(let ok): work = try ok.body.json.initiative?.work
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
        guard let channel = work?.channel?.id else { throw Failure.answer("channel") }
        return channel
    }

    /// Open on GitHub: an issue for one task in its project's repo, linked to it, so closing either
    /// closes the other (patchbay, 2065 [2208]). 409: already linked, or the GitHub App isn't installed.
    func openOnGitHub(_ item: String, repo: String? = nil, in ws: String) async throws -> URL? {
        let name = Self.named(item, "task")
        switch try await client.createGithubIssue(path: .init(workspace_id: ws, task_id: name), body: .json(.init(
            repo: repo, task: Self.taskRef(name)))) {
        case .created(let made): return try made.body.json.issue?.url.flatMap(URL.init(string:))
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: what an answer's item becomes

    private func took(task t: Components.Schemas.Task?, _ linked: Components.Schemas.Linked?, in ws: String) async throws -> Item {
        let names = await self.plans([t?.sprint], [t?.milestone], in: ws)
        guard let t, let item = Item(t, linked: Linked(linked), plans: names) else { throw Failure.answer("task") }
        return item
    }

    private func took(epic e: Components.Schemas.Epic?, _ linked: Components.Schemas.Linked?, in ws: String) async throws -> Item {
        let names = await self.plans([e?.sprint], [e?.milestone], in: ws)
        guard let e, let item = Item(e, linked: Linked(linked), plans: names) else { throw Failure.answer("epic") }
        return item
    }

    private func took(project p: Components.Schemas.Project?, _ linked: Components.Schemas.Linked?) throws -> Item {
        guard let p, let item = Item(p, linked: Linked(linked)) else { throw Failure.answer("project") }
        return item
    }

    private func took(initiative i: Components.Schemas.Initiative?, _ linked: Components.Schemas.Linked?) throws -> Item {
        guard let i, let item = Item(i, linked: Linked(linked)) else { throw Failure.answer("initiative") }
        return item
    }

    /// Your handle, for the lists of what's yours (core's `member`)
    private func myHandle() async throws -> String {
        if let me = Directory.shared.me { return me }
        return try await me().handle
    }

    // MARK: sprints' and milestones' names

    /// The names the old /v1 gave an item's sprint and milestone (its sprint's name, its milestone's slug), by their ids: typed /v1
    /// names them by id, and its Linked has no summaries for either (TYPES-11, listed for shipwright). Each workspace's
    /// are kept as `sprints` and `milestones` read them, and read again when an item names one not known yet.
    struct Plans: Sendable {
        var sprints: [String: String] = [:]
        var milestones: [String: String] = [:]

        func sprint(_ id: Components.Schemas.SprintRef?) -> ItemRef? {
            id?.id.map { sprints[$0].map(ItemRef.init) ?? ItemRef($0) }
        }

        func milestone(_ id: Components.Schemas.MilestoneRef?) -> ItemRef? {
            id?.id.map { milestones[$0].map(ItemRef.init) ?? ItemRef($0) }
        }
    }

    private static let planNames = Locked<[String: Plans]>([:])

    /// The names for these sprints and milestones: read once more when one isn't known (a sprint made since).
    private func plans(_ sprints: [Components.Schemas.SprintRef?], _ milestones: [Components.Schemas.MilestoneRef?],
                       in ws: String) async -> Plans {
        let known = BoardV1.planNames.withLock { $0[ws] } ?? Plans()
        if sprints.contains(where: { $0?.id.map { known.sprints[$0] == nil } ?? false }) { _ = try? await self.sprints(in: ws) }
        if milestones.contains(where: { $0?.id.map { known.milestones[$0] == nil } ?? false }) {
            _ = try? await self.milestones(in: ws)
        }
        return BoardV1.planNames.withLock { $0[ws] } ?? Plans()
    }
}

extension BoardV1.Failure {
    /// Core answered, but without what the call is for.
    static func answer(_ what: String) -> Self {
        Self(status: 502, code: "bad_answer", message: "Core's answer had no \(what).")
    }
}

// MARK: each level as an Item

extension BoardV1.Item {
    init?(_ t: Components.Schemas.Task, linked: Linked, plans: BoardV1.Plans = .init()) {
        guard let n = BoardV1.number(t.id) else { return nil }
        self.init(n, level: "task", work: t.work, linked: linked)
        ref = t.ref
        rank = t.rank ?? ""
        projectRef = Self.project(t.project, linked)
        parentRef = t.parentTask.map { ItemRef(task: $0, linked) } ?? t.epic.map { ItemRef(epic: $0, linked) }
        sprintRef = plans.sprint(t.sprint)
        milestoneRef = plans.milestone(t.milestone)
        plansLink(sprint: t.sprint?.id, milestone: t.milestone?.id)
        duplicateRefs = t.duplicateOf.map { [ItemRef(task: $0, linked)] } ?? []
        priority = BoardV1.word(t.priority, "PRIORITY_")
        estimate = t.estimate
    }

    init?(_ e: Components.Schemas.Epic, linked: Linked, plans: BoardV1.Plans = .init()) {
        guard let n = BoardV1.number(e.id) else { return nil }
        self.init(n, level: "epic", work: e.work, linked: linked)
        ref = e.ref
        rank = e.rank ?? ""
        projectRef = Self.project(e.project, linked)
        parentRef = e.parentEpic.map { ItemRef(epic: $0, linked) }
        sprintRef = plans.sprint(e.sprint)
        milestoneRef = plans.milestone(e.milestone)
        plansLink(sprint: e.sprint?.id, milestone: e.milestone?.id)
        priority = BoardV1.word(e.priority, "PRIORITY_")
        estimate = e.estimate
        progress = Self.counts(e.progress)
    }

    init?(_ p: Components.Schemas.Project, linked: Linked) {
        guard let n = BoardV1.number(p.id) else { return nil }
        self.init(n, level: "project", work: p.work, linked: linked)
        ref = p.key
        rank = p.rank ?? ""
        leadRef = p.lead.map { ItemRef(member: $0, linked) }
        parentRef = p.initiative?.number.map { ItemRef("item_\($0)") }
        goal = p.goal
        team = p.team
        auto = p.auto ?? false              // every typed core has auto mode; standard JSON leaves a false out
        priority = BoardV1.word(p.priority, "PRIORITY_")
        progress = Self.counts(p.progress)
        archivedAt = p.archivedAt
    }

    init?(_ i: Components.Schemas.Initiative, linked: Linked) {
        guard let n = BoardV1.number(i.id) else { return nil }
        self.init(n, level: "initiative", work: i.work, linked: linked)
        rank = i.rank ?? ""
        goal = i.goal
        priority = BoardV1.word(i.priority, "PRIORITY_")
        progress = Self.counts(i.progress)
    }

    /// What every level shares: its Work.
    private init(_ n: Int, level: String, work w: Components.Schemas.Work?, linked: Linked) {
        self.init(id: "item_\(n)", level: level, kind: w?.kind ?? level, title: w?.title ?? "", state: w?.state?.name ?? "",
                  category: BoardV1.word(w?.state?.category, "CATEGORY_") ?? "")
        body = w?.body
        outcome = BoardV1.word(w?.outcome, "OUTCOME_")
        revision = Int(w?.revision ?? 0)
        ready = w?.ready ?? false
        held = w?.held
        why = w?.why
        hill = BoardV1.word(w?.hill, "HILL_")
        appetite = w?.appetite
        slug = w?.slug
        postCount = w?.postCount.map { Int($0) }
        doneWhen = w?.doneWhen
        attention = w?.attention?.compactMap { BoardV1.word($0, "ATTENTION_") }
        start = BoardV1.day(w?.start)
        target = BoardV1.day(w?.target)
        deadline = BoardV1.day(w?.deadline)
        createdAt = w?.createdAt
        updatedAt = w?.updatedAt
        closedAt = w?.closedAt
        startedAt = w?.startedAt
        ownerRef = w?.owner.map { ItemRef(member: $0, linked) }
        doerRefs = (w?.doers ?? []).map { ItemRef(member: $0, linked) }
        reviewerRefs = (w?.reviewers ?? []).map { ItemRef(member: $0, linked) }
        workingRefs = (w?.working ?? []).map { ItemRef(member: $0, linked) }
        needRefs = (w?.needs ?? []).compactMap { ItemRef(item: $0, linked) }
        relateRefs = (w?.relates ?? []).compactMap { ItemRef(item: $0, linked) }
        linkRefs = (w?.links ?? []).map(ItemRef.init)
        labelRefs = (w?.labels ?? []).map(ItemRef.init)
        channelRef = w?.channel?.id.map(ItemRef.init)
    }

    /// the project it's in, by its key (MB), as the boards key them
    /// Its sprint's and milestone's links: its project's board filtered to them (MB-660, ProjectFilter).
    private mutating func plansLink(sprint: String?, milestone: String?) {
        guard let key = projectKey else { return }
        if let sprint { sprintRef?.url = Ref.project(key, sprint: sprint) }
        if let milestone { milestoneRef?.url = Ref.project(key, milestone: milestone) }
    }

    private static func project(_ id: Components.Schemas.ProjectRef?, _ linked: Linked) -> ItemRef? {
        guard let id else { return nil }
        return (linked.project(id)?.key ?? id.name ?? id.id).map(ItemRef.init)
    }

    /// core's `progress`, by category: those with none left out, as standard JSON leaves them
    static func counts(_ p: Components.Schemas.Progress?) -> [String: Int]? {
        guard let p else { return nil }
        let all: [(String, Int32?)] = [("triage", p.triage), ("backlog", p.backlog), ("todo", p.todo), ("active", p.active),
                                       ("review", p.review), ("done", p.done), ("dropped", p.dropped)]
        return Dictionary(uniqueKeysWithValues: all.compactMap { name, n in n.map { (name, Int($0)) } })
    }
}

extension BoardV1.Move {
    /// A typed move, its mover by handle. A move to another project (MB-625) has no state: it says the project's key.
    init?(_ m: Components.Schemas.Move, linked: Linked) {
        guard let id = m.id, let item = BoardV1.itemKey(m.item) else { return nil }
        let toKey = linked.project(m.toProject)?.key
        self.init(id: id, item: item, by: m.by.map { linked.member($0)?.handle ?? $0.name ?? $0.id ?? "" },
                  fromState: m.fromState?.name, toState: m.toState?.name ?? toKey ?? "",
                  toCategory: BoardV1.word(m.toState?.category, "CATEGORY_") ?? "", reason: m.reason, event: m.event,
                  evidence: m.evidence, at: m.at, undoOf: m.undoOf?.id, undoneAt: m.undoneAt,
                  fromRef: m.toProject == nil ? nil : m.oldRef,
                  toRef: m.toProject == nil ? nil : linked.task(m.item)?.ref ?? toKey ?? m.toProject?.id)
    }
}

extension BoardV1.Sprint {
    init?(_ s: Components.Schemas.Sprint) {
        guard let id = s.id else { return nil }
        self.init(id: id, name: s.name ?? "", start: BoardV1.day(s.start) ?? "", finish: BoardV1.day(s.finish) ?? "",
                  team: s.team ?? "")
    }
}

extension BoardV1.Milestone {
    init?(_ m: Components.Schemas.Milestone, linked: Linked) {
        guard let id = m.id else { return nil }
        self.init(id: id, project: linked.project(m.project)?.key ?? m.project?.id ?? "", slug: m.slug ?? "",
                  title: m.title ?? "", target: BoardV1.day(m.target), deadline: BoardV1.day(m.deadline), why: m.why,
                  body: m.body)
    }
}
