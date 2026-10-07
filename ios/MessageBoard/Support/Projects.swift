import Foundation
import Observation
import SwiftUI

// Projects in the apps (docs/dev/projects.md; design options: thread 2141): the projects you can see,
// and each one's board, its items in the fixed categories every kind maps onto. A card moves by a
// move (POST …/moves, logged and undoable), never by editing its state, and the board shows the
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
            let m = try await BoardV1(api).move(id, to: target, in: ws)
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
            items[shown.item] = it
        }
        if lastMove == shown { lastMove = nil }
    }

    /// Puts a card just before another in its column's order.
    func place(_ id: String, before other: String, api: API, ws: String) async throws {
        let placed = try await BoardV1(api).rank(id, before: other, in: ws)
        items[id] = placed
    }

    /// An item changed on the board (an `item.*` event, or a fetch): keep the newest copy.
    func took(_ item: BoardV1.Item) {
        if let known = items[item.id], known.revision > item.revision { return }
        items[item.id] = item
        if let key = item.project, var ids = boards[key], !ids.contains(item.id), item.level != "project" {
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
            let saved = try await BoardV1.replan(id, [end.rawValue: day], revision: before.revision, api: api, in: ws)
            items[id] = saved
            lastReplan = undoing ? nil : ShownReplan(item: id, ref: saved.ref, end: end, from: from, to: day)
        } catch {
            items[id] = before
            throw error
        }
    }
}
