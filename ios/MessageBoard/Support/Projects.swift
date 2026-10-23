import Foundation
import Observation
import SwiftUI

// Projects in the apps (docs/dev/projects.md; design options: thread 2141): the projects you can see,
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

/// How a task is closed (MB-576; James, thread 2141 [17201]): done, not needed, or as a duplicate of another (its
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

    /// A project's cards for a column, in the manual order (tasks only: epics are what they sit under).
    func cards(_ key: String, in column: ProjectColumn) -> [BoardV1.Item] {
        (boards[key] ?? []).compactMap { items[$0] }
            .filter { $0.level == "task" && $0.category == column.rawValue }
            .sorted { $0.rank < $1.rank }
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
            KeyPick(id: t.ref ?? t.id, title: t.title, detail: "\(t.ref ?? "") · \(t.state)", also: t.ref ?? "")
        }
    }

    /// Puts a card just before another in its column's order.
    func place(_ id: String, before other: String, api: API, ws: String) async throws {
        let placed = try await BoardV1(api).rank(id, level: items[id]?.level ?? "task", before: other, in: ws)
        items[id] = placed
    }

    /// An item by its id, or by its ref (`MB-12`: a link to it, a post's task chip).
    func item(_ idOrRef: String) -> BoardV1.Item? {
        items[idOrRef] ?? items.values.first { $0.ref == idOrRef }
    }

    /// The tasks a card refers to that aren't loaded (its Needs and its parent, often on another board), each fetched
    /// once: what it is and where it stands then shows beside its link, and one core hasn't for you is `missing`.
    func lookUp(_ refs: [String], api: API, ws: String) async {
        let v1 = BoardV1(api)
        for ref in Set(refs) where item(ref) == nil && !missing.contains(ref) {
            do {
                took(try await v1.item(ref, in: ws))
            } catch let failure as BoardV1.Failure where failure.status == 404 || failure.status == 403 {
                missing.insert(ref)
            } catch {}                              // offline: it's looked up again next time
        }
    }

    /// An item changed on the board (an `item.*` event, or a fetch): keep the newest copy.
    func took(_ item: BoardV1.Item) {
        if let known = items[item.id], known.revision > item.revision { return }
        items[item.id] = item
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

/// Duplicate of…, Delete… or Open a Reference… asked on a task: its picker or its confirm shows while this is set
/// (AppModel.taskAsked).
struct TaskAsk: Identifiable, Equatable {
    enum Kind { case duplicate, delete, references }
    let kind: Kind
    /// the task's id
    let item: String
    let ref: String?
    let title: String
    /// asked in a card's sheet (CardSheet, iOS): the sheet shows it, as the window can't over a sheet
    var inSheet = false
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

/// Duplicate of…'s picker and Delete…'s confirm, asked anywhere (a task's menus, the Mac's keys): on the window's root,
/// in both apps, and in a card's sheet on iOS for the asks made in it (`sheet`). The picker's Return picks and Esc backs
/// out; the confirm's Return deletes and Esc cancels.
struct TaskCloseAsks: ViewModifier {
    @Environment(AppModel.self) private var model
    var sheet = false

    private var asked: TaskAsk? { model.taskAsked?.inSheet == sheet ? model.taskAsked : nil }
    private var deleting: TaskAsk? { asked?.kind == .delete ? asked : nil }
    private var duplicating: TaskAsk? { asked?.kind == .duplicate ? asked : nil }
    private var referring: TaskAsk? { asked?.kind == .references ? asked : nil }

    func body(content: Content) -> some View {
        content
            .sheet(item: Binding(get: { duplicating }, set: { if $0 == nil, duplicating != nil { model.taskAsked = nil } })) { ask in
                DuplicatePicker(ask: ask)
            }
            .sheet(item: Binding(get: { referring }, set: { if $0 == nil, referring != nil { model.taskAsked = nil } })) { ask in
                ReferencePicker(ask: ask)       // Open a Reference… (MB-610)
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
                  }, back: { dismiss() })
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
            toggle.toggleStyle(.switch).help("Auto mode (Space)")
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
