import Foundation
import Observation
import SwiftUI

// Projects in the apps (docs/dev/projects.md; design options: channel 2141): the projects you can see,
// and each one's board, its items in the fixed categories every kind maps onto. A card moves by a
// transition (logged and undoable), never by editing its state, and the board shows the
// move at once and takes it back if core says no. Shared with the Mac.

/// The fixed categories a board's columns are made of, in order. Dropped items aren't shown.
enum ProjectColumn: String, CaseIterable, Identifiable {
    case triage, backlog, todo, active, review, done

    var id: String { rawValue }

    var title: String {
        switch self {
        case .triage: "Triage"
        case .backlog: "Backlog"
        case .todo: "Todo"
        case .active: "In progress"
        case .review: "In review"
        case .done: "Done"
        }
    }

    /// the column after this one (⌘→ on the Mac, a swipe on the iPhone)
    var next: ProjectColumn? {
        let all = Self.allCases
        guard let i = all.firstIndex(of: self), i + 1 < all.count else { return nil }
        return all[i + 1]
    }
}

/// One move on screen: what it was, so Undo can take it back.
struct ShownMove: Identifiable, Equatable {
    let id: String
    let item: String
    let ref: String?
    let from: String
    let to: String
    /// how it was closed, when it was (MB-576)
    var closed: TaskClose? = nil

    /// the Undo toast's words: "MB-12 moved to Done", "MB-12 closed: not needed"
    var text: String {
        guard let closed else { return "\(ref ?? "It") moved to \(to)" }
        return "\(ref ?? "It") closed: \(closed.words)"
    }
}

/// How a task is closed (MB-576; James, channel 2141 [17201]): done, not needed, or as a duplicate of another (its
/// original, by ref). Each is a move to the done category with core's outcome.
enum TaskClose: Hashable {
    case done, notNeeded
    case duplicate(of: String)

    /// core's `outcome`
    var outcome: String {
        switch self {
        case .done: "completed"
        case .notNeeded: "not_planned"
        case .duplicate: "duplicate"
        }
    }

    /// core's `duplicate_of`: the original
    var original: String? { if case .duplicate(let of) = self { of } else { nil } }

    /// after "closed:"
    var words: String {
        switch self {
        case .done: "done"
        case .notNeeded: "not needed"
        case .duplicate(let of): "duplicate of \(of)"
        }
    }
}

@MainActor
@Observable
final class ProjectsModel {
    /// projects, by key (`MB`), in their manual order
    private(set) var projects: [BoardV1.Item] = []
    /// every item loaded so far, by id
    private(set) var items: [String: BoardV1.Item] = [:]
    /// each project's items (ids), by key
    private(set) var boards: [String: [String]] = [:]
    private(set) var failure: LoadFailure?
    /// whether the projects have been asked for once (to tell "loading" from "none")
    private(set) var loadedOnce = false
    /// the last move made here, for the Undo toast
    var lastMove: ShownMove?
    /// the last bar end dragged to a new day (Gantt.swift), for its Undo toast
    var lastReplan: ShownReplan?
    /// items deleted here (MB-576), by id and by ref: a card open on one says so, and puts itself away
    private(set) var deleted: Set<String> = []
    /// refs and ids core said aren't there for you (deleted, or not yours to see), looked up for a task's references
    /// (MB-610): its card still links them, and says so
    private(set) var missing: Set<String> = []
    /// refs items had before they moved to another project (MB-627: MB-12, now VOICE-7), by ref: links and text written
    /// with the old one still open it
    private(set) var formerRefs: [String: String] = [:]
    /// the card the Mac's task keys act on (keys.toml's task.*): the focused Project panel's selected card, or a task's
    /// card open on its own in the focused panel
    @ObservationIgnored var keyTask: String?
    /// what the Gantt charts mark: sprints as bands, milestones as diamonds, and the initiatives the
    /// Roadmap groups projects under
    private(set) var sprints: [BoardV1.Sprint] = []
    private(set) var milestones: [BoardV1.Milestone] = []
    private(set) var initiatives: [BoardV1.Item] = []

    /// The projects in this workspace (level project), refreshed underneath what's shown.
    func loadProjects(_ api: API, ws: String) async {
        do {
            projects = try await BoardV1(api).allItems(.init(level: "project"), in: ws)
                .filter { $0.category != "dropped" }
            TaskRefs.learn(Set(projects.compactMap(\.ref)))      // a project's ref is its key, MB
            failure = nil
        } catch {
            failure = LoadFailure(error)
        }
        loadedOnce = true
    }

    /// A project archived (MB-537): out of the list at once, as core's lists leave it out. Its board stays loaded, so
    /// a panel open on it still shows it, read-only.
    func forget(project key: String) {
        if projects.contains(where: { $0.ref == key }) { projects.removeAll { $0.ref == key } }
    }

    /// A project's items in the manual order (epics and tasks; dropped ones are left out).
    func loadBoard(_ key: String, api: API, ws: String) async {
        do {
            let got = try await BoardV1(api).allItems(.init(project: key), in: ws)
                .filter { $0.level != "project" && $0.category != "dropped" }
            for it in got { items[it.id] = it }
            boards[key] = got.map(\.id)
            failure = nil
        } catch {
            failure = LoadFailure(error)
        }
    }

    /// A project's cards for a column, in the manual order (tasks only: epics are what they sit under), only those in
    /// its filter while it has one.
    func cards(_ key: String, in column: ProjectColumn, filter: ProjectFilter? = nil) -> [BoardV1.Item] {
        (boards[key] ?? []).compactMap { items[$0] }
            .filter { it in it.level == "task" && it.category == column.rawValue && (filter.map { holds(it, $0) } ?? true) }
            .sorted { $0.rank < $1.rank }
    }

    /// Whether an item is in a filter: aimed at its milestone (its own, else its epic's, as the Timeline aims it), in its
    /// sprint, and labelled with its label, for each it names. An item holds its sprint's name and its milestone's slug
    /// (BoardV1.Plans), or the id while that isn't known yet: either matches.
    func holds(_ item: BoardV1.Item, _ filter: ProjectFilter) -> Bool {
        if let m = filter.milestone {
            let slug = milestones.first { $0.id == m }?.slug
            let aim = item.milestoneRef ?? item.parentKey.flatMap { self.item($0)?.milestoneRef }
            guard let aim, aim.id == m || aim.id == slug else { return false }
        }
        if let s = filter.sprint {
            let name = sprints.first { $0.id == s }?.name
            guard let own = item.sprintRef, own.id == s || own.id == name else { return false }
        }
        if let label = filter.label, !item.labelNames.contains(where: { $0.caseInsensitiveCompare(label) == .orderedSame }) {
            return false
        }
        return true
    }

    /// Moves a card to a column (its kind's first state there) or to a state by name. The card moves
    /// at once; if core refuses, it goes back and the reason shows.
    func move(_ id: String, to target: String, api: API, ws: String) async throws {
        guard var it = items[id] else { return }
        let before = it
        if let column = ProjectColumn(rawValue: target) { it.category = column.rawValue; it.state = column.title }
        items[id] = it
        do {
            let m = try await BoardV1(api).move(id, level: it.level, to: target, in: ws)
            it.state = m.toState
            it.category = m.toCategory
            items[id] = it
            lastMove = ShownMove(id: m.id, item: id, ref: it.ref, from: m.fromState ?? "", to: m.toState)
        } catch {
            items[id] = before
            throw error
        }
    }

    /// Takes the last move back.
    func undo(_ shown: ShownMove, api: API, ws: String) async throws {
        let m = try await BoardV1(api).undo(shown.id, in: ws)
        if var it = items[shown.item] {
            it.state = m.toState
            it.category = m.toCategory
            if !Self.closed(m.toCategory) { it.outcome = nil }      // open again: core clears it too
            items[shown.item] = it
        }
        if lastMove == shown { lastMove = nil }
    }

    // MARK: closing and deleting a task (MB-576)

    nonisolated static func closed(_ category: String) -> Bool { category == "done" || category == "dropped" }

    /// Closes a task as done, not needed or a duplicate (a transition to done, with the outcome and, for a duplicate,
    /// `duplicate_of`). It shows closed at once; if core refuses, it goes back and core's sentence is thrown. Core's copy
    /// follows, with the duplicate's link to its original.
    func close(_ id: String, as close: TaskClose, api: API, ws: String) async throws {
        guard var it = items[id] else { return }
        let before = it
        it.category = ProjectColumn.done.rawValue
        it.state = ProjectColumn.done.title
        it.outcome = close.outcome
        if let original = close.original { it.duplicateRefs = [ItemRef(original)] }
        items[id] = it
        let v1 = BoardV1(api)
        do {
            let m = try await v1.move(id, level: it.level, to: ProjectColumn.done.rawValue, outcome: close.outcome,
                                      duplicateOf: close.original, in: ws)
            it.state = m.toState
            it.category = m.toCategory
            items[id] = it
            lastMove = ShownMove(id: m.id, item: id, ref: it.ref, from: m.fromState ?? "", to: m.toState, closed: close)
        } catch {
            items[id] = before
            throw error
        }
        if let fresh = try? await v1.item(id, level: it.level, in: ws) { took(fresh) }
    }

    /// Deletes a task for good (DeleteTask). It leaves the board once core says it's gone; if core refuses (items under
    /// it, not an owner), it stays as it is and core's sentence is thrown.
    func delete(_ id: String, api: API, ws: String) async throws {
        try await BoardV1(api).deleteItem(id, level: items[id]?.level ?? "task", in: ws)
        let gone = items[id]
        items[id] = nil
        if let project = gone?.projectKey { boards[project]?.removeAll { $0 == id } }
        deleted.formUnion([id] + [gone?.ref].compactMap { $0 })
        if lastMove?.item == id { lastMove = nil }
        if keyTask == id { keyTask = nil }
    }

    /// What a closed task's card says of how it closed: "Not needed", "Duplicate of MB-123"; nil while it's open or
    /// simply done.
    nonisolated static func outcome(of item: BoardV1.Item) -> String? {
        switch item.outcome {
        case "not_planned": return "Not needed"
        case "duplicate": return original(of: item).map { "Duplicate of \($0)" } ?? "Duplicate"
        default: return nil
        }
    }

    /// A duplicate's original, by ref (core's `duplicates`: refs, else ids)
    nonisolated static func original(of item: BoardV1.Item) -> String? { item.duplicateKeys.first }

    /// Duplicate of…'s rows (MB-576): the board's other tasks, the open ones first in the board's order, then the
    /// closed; typing finds one by its title or its ref (`123`, `MB-123`).
    func duplicateRows(for id: String) -> [KeyPick] {
        guard let item = items[id], let key = item.projectKey else { return [] }
        let tasks = (boards[key] ?? []).compactMap { items[$0] }.filter { $0.level == "task" && $0.id != id && $0.ref != nil }
        let open = ProjectColumn.allCases.filter { $0 != .done }.flatMap { c in tasks.filter { $0.category == c.rawValue }.sorted { $0.rank < $1.rank } }
        let shut = tasks.filter { Self.closed($0.category) }.sorted { ($0.closedAt ?? .distantPast) > ($1.closedAt ?? .distantPast) }
        return (open + shut).map { t in
            KeyPick(id: t.ref ?? t.id, title: t.title, detail: "\(t.ref ?? "") · \(t.state)", also: t.ref ?? "", link: t.ref.map(Ref.item))
        }
    }

    /// Puts a card just before another in its column's order.
    func place(_ id: String, before other: String, api: API, ws: String) async throws {
        let placed = try await BoardV1(api).rank(id, level: items[id]?.level ?? "task", before: other, in: ws)
        items[id] = placed
    }

    /// An item by its id, or by its ref (`MB-12`: a link to it, a post's task chip), or by a ref it had before it moved
    /// to another project (MB-627): a live ref wins, as in core.
    func item(_ idOrRef: String) -> BoardV1.Item? {
        items[idOrRef] ?? items.values.first { $0.ref == idOrRef } ?? formerRefs[idOrRef].flatMap { items[$0] }
    }

    /// The tasks a card refers to that aren't loaded (its Needs and its parent, often on another board), each fetched
    /// once: what it is and where it stands then shows beside its link, and one core hasn't for you is `missing`.
    func lookUp(_ refs: [String], api: API, ws: String) async {
        let v1 = BoardV1(api)
        for ref in Set(refs) where item(ref) == nil && !missing.contains(ref) {
            do {
                took(try await v1.item(ref, in: ws), asked: ref)     // a ref it had before it moved still finds it (MB-627)
            } catch let failure as BoardV1.Failure where failure.status == 404 || failure.status == 403 {
                missing.insert(ref)
            } catch {}                              // offline: it's looked up again next time
        }
    }

    /// An item changed on the board (an `item.*` event, or a fetch): keep the newest copy. `asked`, the ref it was
    /// fetched by: one it had before (MB-12, now VOICE-7) still finds it. Moved to another project, it leaves the old
    /// board and joins the new one, if that's loaded.
    func took(_ item: BoardV1.Item, asked: String? = nil) {
        if let asked, asked != item.id, asked != item.ref, !asked.hasPrefix("item_") { formerRefs[asked] = item.id }
        if let known = items[item.id], known.revision > item.revision { return }
        let was = items[item.id]?.projectKey
        items[item.id] = item
        if let was, was != item.projectKey { boards[was]?.removeAll { $0 == item.id } }
        if let key = item.projectKey, var ids = boards[key], !ids.contains(item.id), item.level != "project" {
            ids.append(item.id)
            boards[key] = ids
        }
    }

    // MARK: the Gantt view (Gantt.swift)

    /// Everything the Roadmap draws: every project's items, the sprints, milestones and initiatives.
    func loadRoadmap(_ api: API, ws: String) async {
        if projects.isEmpty { await loadProjects(api, ws: ws) }
        async let plans: Void = loadPlans(api, ws: ws)
        for p in projects { await loadBoard(p.ref ?? p.id, api: api, ws: ws) }
        await plans
    }

    /// The sprints, milestones and initiatives the charts mark.
    func loadPlans(_ api: API, ws: String) async {
        let v1 = BoardV1(api)
        async let s = try? v1.sprints(in: ws)
        async let m = try? v1.milestones(in: ws)
        async let i = try? v1.allItems(.init(level: "initiative"), in: ws)
        if let got = await s { sprints = got }
        if let got = await m { milestones = got }
        if let got = await i { initiatives = got.filter { $0.category != "dropped" } }
    }

    /// Moves one end of a bar: its `start` or `target` to a day (nil clears it). The bar moves at
    /// once; if core says no (someone changed it meanwhile, or it isn't yours to change), it goes
    /// back and the reason shows. Undo is the same call with the day it had.
    func replan(_ id: String, _ end: ShownReplan.End, to day: String?, api: API, ws: String, undoing: Bool = false) async throws {
        guard var it = items[id] else { return }
        let before = it
        let from = end == .start ? it.start : it.target
        if end == .start { it.start = day } else { it.target = day }
        items[id] = it
        do {
            let saved = try await BoardV1(api).replan(before, end.rawValue, to: day, in: ws)
            items[id] = saved
            lastReplan = undoing ? nil : ShownReplan(item: id, ref: saved.ref, end: end, from: from, to: day)
        } catch {
            items[id] = before
            throw error
        }
    }
}

// MARK: closing and deleting a task, from anywhere (MB-576)

/// Duplicate of…, Delete…, Open a Reference… or Move to Project… asked on a task: its picker or its confirm shows while
/// this is set (AppModel.taskAsked).
struct TaskAsk: Identifiable, Equatable {
    enum Kind { case duplicate, delete, references, move }
    let kind: Kind
    /// the task's id
    let item: String
    let ref: String?
    let title: String
    /// asked in a card's sheet (CardSheet, iOS): the sheet shows it, as the window can't over a sheet
    var inSheet = false
    /// Move to Project…'s project, once picked: its epics show next (MB-627)
    var project: String? = nil
    var id: String { "\(kind)-\(item)" }

    /// "MB-12", else its title
    var name: String { ref ?? title }
}

extension AppModel {
    /// Whether Delete… shows: core deletes items for a workspace's owners and admins, from an app. Others don't see it.
    var canDeleteTasks: Bool { ["owner", "admin"].contains(workspaceRole ?? "") }

    /// Whether Close as can close it: a task of core's that's still open (core refuses "it's already Done"), on a
    /// board that isn't archived (read-only until it's restored, MB-537).
    func canClose(_ id: String) -> Bool {
        guard let it = projects.items[id] else { return false }
        return it.level == "task" && !ProjectsModel.closed(it.category) && !onArchivedBoard(it)
    }

    /// Whether Delete… shows for this task: you're an owner or an admin, and its board isn't archived.
    func canDelete(_ id: String) -> Bool {
        guard let it = projects.items[id] else { return false }
        return canDeleteTasks && it.level == "task" && !onArchivedBoard(it)
    }

    private func onArchivedBoard(_ it: BoardV1.Item) -> Bool {
        it.projectKey.map { connectedProjects.archivedProject($0) != nil } ?? false
    }

    /// Close as › Done or Not needed (or a duplicate's pick): the board shows it at once with Undo; core's sentence if
    /// it refuses.
    func closeTask(_ id: String, as close: TaskClose) async {
        guard let api else { return }
        do {
            guard let ws = try await workspaceID(BoardV1(api)) else { return }
            try await projects.close(id, as: close, api: api, ws: ws)
        } catch {
            notice = LoadFailure.line("Couldn't close \(projects.items[id]?.ref ?? "it")", error)
        }
    }

    /// Duplicate of…: the board's tasks to pick its original from.
    func askDuplicate(_ id: String, inSheet: Bool = false) { ask(.duplicate, id, inSheet) }

    /// Delete…: "Delete MB-12?", naming it and what goes with it.
    func askDelete(_ id: String, inSheet: Bool = false) { if canDelete(id) { ask(.delete, id, inSheet) } }

    private func ask(_ kind: TaskAsk.Kind, _ id: String, _ inSheet: Bool) {
        guard let it = projects.items[id] else { return }
        taskAsked = TaskAsk(kind: kind, item: id, ref: it.ref, title: it.title, inSheet: inSheet)
    }

    /// After you said yes: gone from the board, and the notice says so; core's sentence if it refuses (items under it),
    /// the card left as it is.
    func deleteTask(_ id: String) async {
        guard let api else { return }
        let name = projects.items[id]?.ref ?? "it"
        do {
            guard let ws = try await workspaceID(BoardV1(api)) else { return }
            try await projects.delete(id, api: api, ws: ws)
            notice = "Deleted \(name)"
        } catch {
            notice = LoadFailure.line("Couldn't delete \(name)", error)
        }
    }
}

/// Duplicate of…'s picker, Delete…'s confirm and Move to Project…'s picker, asked anywhere (a task's menus, the Mac's keys):
/// on the window's root, in both apps, and in a card's sheet on iOS for the asks made in it (`sheet`). The pickers' Return
/// picks and Esc backs out; the confirm's Return deletes and Esc cancels.
struct TaskCloseAsks: ViewModifier {
    @Environment(AppModel.self) private var model
    var sheet = false

    private var asked: TaskAsk? { model.taskAsked?.inSheet == sheet ? model.taskAsked : nil }
    private var deleting: TaskAsk? { asked?.kind == .delete ? asked : nil }
    private var duplicating: TaskAsk? { asked?.kind == .duplicate ? asked : nil }
    private var referring: TaskAsk? { asked?.kind == .references ? asked : nil }
    private var moving: TaskAsk? { asked?.kind == .move ? asked : nil }

    func body(content: Content) -> some View {
        content
            .sheet(item: Binding(get: { duplicating }, set: { if $0 == nil, duplicating != nil { model.taskAsked = nil } })) { ask in
                DuplicatePicker(ask: ask)
            }
            .sheet(item: Binding(get: { referring }, set: { if $0 == nil, referring != nil { model.taskAsked = nil } })) { ask in
                ReferencePicker(ask: ask)       // Open a Reference… (MB-610)
            }
            .sheet(item: Binding(get: { moving }, set: { if $0 == nil, moving != nil { model.taskAsked = nil } })) { ask in
                MovePicker(ask: ask)            // Move to Project… (MB-627)
            }
            .alert(deleting.map { "Delete \($0.name)?" } ?? "",
                   isPresented: Binding(get: { deleting != nil }, set: { if !$0, deleting != nil { model.taskAsked = nil } }),
                   presenting: deleting) { ask in
                Button("Delete", role: .destructive) { Task { await model.deleteTask(ask.item) } }.keyboardShortcut(.defaultAction)
                Button("Cancel", role: .cancel) {}
            } message: { ask in
                Text(Self.deleteLine(ask))
            }
    }

    /// what Delete…'s confirm says under its title
    static func deleteLine(_ ask: TaskAsk) -> String {
        "“\(ask.title)” goes for good, with its moves, evidence and links. This can't be undone."
    }
}

/// Duplicate of…: the board's other tasks, by keyboard (KeyPicker): type to find one by its title or ref, Return picks
/// it as the original, Esc backs out.
struct DuplicatePicker: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    #if os(iOS)
    @Environment(\.closeCardSheet) private var closeCardSheet
    #else
    private let closeCardSheet: (() -> Void)? = nil
    #endif
    let ask: TaskAsk

    var body: some View {
        #if os(macOS)
        picker
            .padding(Space.xl)
            .frame(width: 460)
        #else
        NavigationStack {
            picker
                .padding(.horizontal, Space.l)
                .navigationTitle("Duplicate of…")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
        }
        #endif
    }

    private var picker: some View {
        KeyPicker(title: Self.title(ask), prompt: "Find a task", rows: model.projects.duplicateRows(for: ask.item),
                  pick: { row, _ in
                      dismiss()
                      Task { await model.closeTask(ask.item, as: .duplicate(of: row.id)) }
                  }, back: { dismiss() },
                  open: { url in dismiss(); KeyPicks.open(url, model: model, openURL: openURL, closeCardSheet: closeCardSheet) })
            .accessibilityIdentifier("duplicate-picker")
            .task { await loadBoard() }
    }

    /// "MB-12 is a duplicate of…"
    static func title(_ ask: TaskAsk) -> String { "\(ask.name) is a duplicate of…" }

    /// the board, when it isn't loaded here yet (a card opened from a link)
    private func loadBoard() async {
        guard let key = model.projects.items[ask.item]?.projectKey, model.projects.boards[key] == nil, let api = model.api,
              let ws = try? await model.workspaceID(BoardV1(api)) else { return }
        await model.projects.loadBoard(key, api: api, ws: ws)
    }
}

// MARK: moving a task to another project (MB-627)

extension ProjectsModel {
    /// What's under a task or an epic, as loaded (its subtasks, and theirs): core moves them with it.
    func under(_ id: String) -> [BoardV1.Item] {
        var out: [BoardV1.Item] = [], next = [id], seen: Set<String> = [id]
        while let parent = next.popLast() {
            let ref = items[parent]?.ref
            for it in items.values where !seen.contains(it.id) && it.parentKey != nil && (it.parentKey == parent || it.parentKey == ref) {
                seen.insert(it.id)
                out.append(it)
                next.append(it.id)
            }
        }
        return out
    }

    /// Move to Project…'s projects: every live one but its own, in their order; typing finds one by its name or key.
    func moveProjects(for id: String) -> [KeyPick] {
        let own = items[id]?.projectKey
        return projects.compactMap { p in
            guard let key = p.ref, key != own else { return nil }
            return KeyPick(id: key, title: p.title, mark: .key(key), also: key, link: Ref.project(key))
        }
    }

    /// Then where in it: None (straight under the project) first, then its open epics in their order.
    func moveEpics(in key: String) -> [KeyPick] {
        let epics = (boards[key] ?? []).compactMap { items[$0] }
            .filter { $0.level == "epic" && !Self.closed($0.category) }
            .sorted { $0.rank < $1.rank }
        return [KeyPick(id: MovePicker.none, title: "None", detail: "straight under \(key)")]
            + epics.map { KeyPick(id: $0.ref ?? $0.id, title: $0.title, detail: $0.ref, also: $0.ref ?? "", link: $0.ref.map(Ref.item)) }
    }

    /// What the move changes, said before it's made: "MB-12 gets a VOICE ref, its sprint and milestone are cleared, its 3
    /// subtasks move with it". Its number there is core's to give; a sprint, a milestone or subtasks it hasn't go unsaid.
    func moveLine(_ id: String, to key: String) -> String {
        guard let it = items[id] else { return "" }
        var parts = ["\(it.ref ?? "It") gets a \(key) ref"]
        switch (it.sprintName != nil, it.milestoneName != nil) {
        case (true, true): parts.append("its sprint and milestone are cleared")
        case (true, false): parts.append("its sprint is cleared")
        case (false, true): parts.append("its milestone is cleared")
        case (false, false): break
        }
        let n = under(id).count
        if n == 1 { parts.append("its subtask moves with it") } else if n > 1 { parts.append("its \(n) subtasks move with it") }
        return parts.joined(separator: ", ")
    }

    /// Moves a task, with everything under it, to another project, under one of its epics or none (MoveTask, with the
    /// revision it was read at). It keeps its id, and so its own channel, posts and links: the card shows its ref there
    /// at once, the old board drops it and the new one gains it. What was under it is read again, each with its ref
    /// there. Core's refusal, or a stale revision's 409, is thrown with nothing changed here.
    func transfer(_ id: String, to key: String, under epic: String?, api: API, ws: String) async throws {
        guard let it = items[id] else { return }
        let below = under(id)
        let v1 = BoardV1(api)
        transferred(try await v1.transfer(id, to: key, under: epic, revision: it.revision, in: ws), from: it.ref)
        for child in below {
            if let old = child.projectKey { boards[old]?.removeAll { $0 == child.id } }
            if let fresh = try? await v1.item(child.id, in: ws) { transferred(fresh, from: child.ref) }
        }
    }

    /// A task moved to another project (its MoveTask here, or `item.moved` to another project from anywhere): core's
    /// copy, and its old ref kept, so links and text written with it still open it.
    func transferred(_ item: BoardV1.Item, from ref: String?) {
        if let ref, ref != item.ref { formerRefs[ref] = item.id }
        took(item)
    }
}

extension AppModel {
    /// Whether Move to Project… can move it: a task of core's, on a board that isn't archived (read-only until it's
    /// restored). Core refuses the rest in a sentence (guests, a project there that's archived).
    func canMove(_ id: String) -> Bool {
        guard let it = projects.items[id] else { return false }
        return it.level == "task" && !onArchivedBoard(it)
    }

    /// Move to Project…: the projects to pick from, then an epic there.
    func askMove(_ id: String, inSheet: Bool = false) { if canMove(id) { ask(.move, id, inSheet) } }

    /// After the picks: the card shows its ref there and the notice says so; core's sentence if it refuses. A stale
    /// revision (someone changed it meanwhile) reads it again, so trying again works.
    func moveTask(_ id: String, to key: String, under epic: String?) async {
        guard let api else { return }
        let name = projects.items[id]?.ref ?? "it"
        do {
            guard let ws = try await workspaceID(BoardV1(api)) else { return }
            do {
                try await projects.transfer(id, to: key, under: epic, api: api, ws: ws)
                notice = "\(name) is now \(projects.items[id]?.ref ?? key)"
            } catch let failure as BoardV1.Failure where failure.status == 409 {
                if let fresh = try? await BoardV1(api).item(id, in: ws) { projects.took(fresh) }
                notice = "Couldn't move \(name): \(Self.staleMove)"
            }
        } catch {
            notice = LoadFailure.line("Couldn't move \(name)", error)
        }
    }

    /// what a 409 says: core's words name revisions
    static let staleMove = "someone changed it just now. Try again."
}

/// Move to Project… (MB-627; James, channel 5918 [19407]), by keyboard (KeyPicker): type to find a project by its name or
/// key, Return; then an epic there, None first, under a line saying what the move changes; Return moves it, Esc goes
/// back a step, and from the projects closes it.
struct MovePicker: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    #if os(iOS)
    @Environment(\.closeCardSheet) private var closeCardSheet
    #else
    private let closeCardSheet: (() -> Void)? = nil
    #endif
    let ask: TaskAsk

    /// the project picked: its epics show next
    private var project: String? { ask.project }

    /// None's row: straight under the project
    static let none = "none"

    var body: some View {
        #if os(macOS)
        picker
            .padding(Space.xl)
            .frame(width: 460)
        #else
        NavigationStack {
            picker                                          // at the top, under the sheet's bar, as the keyboard leaves it room
                .padding(.horizontal, Space.l).padding(.top, Space.s)
                .frame(maxHeight: .infinity, alignment: .top)
                .navigationTitle(project == nil ? "Move to Project" : "Under an Epic")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        if project == nil { Button("Cancel") { dismiss() } } else { Button("Back") { step(to: nil) } }
                    }
                }
        }
        #endif
    }

    @ViewBuilder private var picker: some View {
        if let project {
            VStack(spacing: Space.s) {
                if Self.titled { Text(Self.epicTitle(ask, project)).font(.headline) }
                Text(model.projects.moveLine(ask.item, to: project))
                    .font(.subheadline).foregroundStyle(.secondary)
                    .multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("move-line")
                KeyPicker(title: nil, prompt: "Find an epic", rows: model.projects.moveEpics(in: project),
                          pick: { row, _ in
                              dismiss()
                              Task { await model.moveTask(ask.item, to: project, under: row.id == Self.none ? nil : row.id) }
                          }, back: { step(to: nil) }, open: opens)
                    .padding(.top, Space.xs)
            }
            .id(project)                                    // a new picker, with the keys
            .accessibilityIdentifier("move-epic-picker")
            .task(id: project) { await load(project) }
        } else {
            KeyPicker(title: Self.titled ? Self.title(ask) : nil, prompt: "Find a project",
                      rows: model.projects.moveProjects(for: ask.item), pick: { row, _ in step(to: row.id) }, back: { dismiss() },
                      open: opens)
                .overlay {
                    if model.projects.projects.count < 2 && model.projects.loadedOnce {
                        Text("There's no other project").foregroundStyle(.secondary)
                    }
                }
                .accessibilityIdentifier("move-picker")
                .task { await loadOwn() }
        }
    }

    /// a row's link opened from its menu (a project's board, an epic's card): the move put off (MB-660)
    private func opens(_ url: URL) {
        dismiss()
        KeyPicks.open(url, model: model, openURL: openURL, closeCardSheet: closeCardSheet)
    }

    /// to the epics of the project picked, or back to the projects (nil)
    private func step(to project: String?) {
        if model.taskAsked?.id == ask.id { model.taskAsked?.project = project }
    }

    /// Its words over the picker: the Mac's sheet has no bar to say it; the iPhone's bar says it already, and the change
    /// line under it names the task and the project.
    #if os(macOS)
    private static let titled = true
    #else
    private static let titled = false
    #endif

    /// "Move MB-12 to…"
    static func title(_ ask: TaskAsk) -> String { "Move \(ask.name) to…" }

    /// "Move MB-12 to VOICE, under…"
    static func epicTitle(_ ask: TaskAsk, _ project: String) -> String { "Move \(ask.name) to \(project), under…" }

    /// the projects, and the task's own board (what's under it), when they aren't loaded here yet (My work, a link)
    private func loadOwn() async {
        guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return }
        if model.projects.projects.isEmpty { await model.projects.loadProjects(api, ws: ws) }
        if let key = model.projects.items[ask.item]?.projectKey, model.projects.boards[key] == nil {
            await model.projects.loadBoard(key, api: api, ws: ws)
        }
    }

    /// the project picked, for its epics
    private func load(_ key: String) async {
        guard model.projects.boards[key] == nil, let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return }
        await model.projects.loadBoard(key, api: api, ws: ws)
    }
}

// MARK: a project's own settings

extension ProjectsModel {
    /// A project's auto mode on or off (MB-526): it changes at once, and goes back if core says no.
    func setAuto(_ key: String, _ on: Bool, api: API, ws: String) async throws {
        guard let i = projects.firstIndex(where: { ($0.ref ?? $0.id) == key }) else { return }
        let before = projects[i]
        projects[i].auto = on
        do {
            let saved = try await BoardV1(api).setAuto(before.id, on, in: ws)
            if let j = projects.firstIndex(where: { $0.id == saved.id }) { projects[j] = saved }
        } catch {
            if let j = projects.firstIndex(where: { $0.id == before.id }) { projects[j].auto = before.auto }
            throw error
        }
    }
}

/// A project's settings (its board's gear, ⌘I on the Mac): Auto mode, core's `auto` (MB-526), with what it does
/// under it. Space flips it on the Mac, Return or Esc closes.
struct ProjectSettingsView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let key: String
    @State private var failed: String?

    /// what Auto mode does, under its switch
    static let autoLine = "When all of a task's blockers are done, its agent is told to start it as soon as it has nothing else in progress here."
    /// under it, disabled, where core has no auto mode
    static let olderCore = "This board's core doesn't have auto mode yet"

    /// Whether core has auto mode (MB-528): its projects then always say `auto`, and a core without it leaves it out.
    static func hasAutoMode(_ project: BoardV1.Item?) -> Bool { project?.auto != nil }

    private var project: BoardV1.Item? { model.projects.projects.first { ($0.ref ?? $0.id) == key } }

    var body: some View {
        #if os(macOS)
        VStack(alignment: .leading, spacing: Space.l) {
            Text("\(project?.title ?? key) Settings").font(.title3.weight(.semibold))
            form
            HStack {
                Spacer()
                Button("Done") { dismiss() }.keyboardShortcut(.defaultAction)
            }
        }
        .padding(Space.xl)
        .frame(width: 440)
        .background {                                   // Space flips it, wherever the keys are in the sheet
            Button("") { flip() }.keyboardShortcut(.space, modifiers: []).opacity(0).accessibilityHidden(true)
            Button("") { dismiss() }.keyboardShortcut(.cancelAction).opacity(0).accessibilityHidden(true)
        }
        #else
        NavigationStack {
            Form { form }
                .navigationTitle(project?.title ?? key)
                .navigationBarTitleDisplayMode(.inline)
                .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        #endif
    }

    @ViewBuilder private var form: some View {
        #if os(macOS)
        VStack(alignment: .leading, spacing: Space.s) {
            toggle.toggleStyle(.switch).inAccent(Tone.new).help("Auto mode (Space)")     // in the accent (AccentToggle, MB-803)
            if let failed { Text(failed).font(.footnote).foregroundStyle(Tone.needsYou) }
        }
        #else
        Section {
            toggle
        } footer: {
            if let failed { Text(failed).font(.footnote).foregroundStyle(Tone.needsYou) }
        }
        #endif
    }

    private var toggle: some View {
        Toggle(isOn: Binding(get: { project?.auto ?? false }, set: { set($0) })) {
            VStack(alignment: .leading, spacing: 3) {
                Text("Auto mode")
                Text(Self.hasAutoMode(project) || project == nil ? Self.autoLine : Self.olderCore)
                    .font(.footnote).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        }
        .disabled(!Self.hasAutoMode(project))
        .accessibilityIdentifier("project-auto")
    }

    private func flip() { if Self.hasAutoMode(project) { set(!(project?.auto ?? false)) } }

    private func set(_ on: Bool) {
        Task {
            guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return }
            do {
                try await model.projects.setAuto(key, on, api: api, ws: ws)
                failed = nil
            } catch {
                failed = LoadFailure(error).message
            }
        }
    }
}
