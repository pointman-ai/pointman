import Foundation
import OpenAPIRuntime

// Projects on API v1 (docs/dev/projects.md): items at four levels (initiative, project, epic, task),
// moves (the only way an item's state changes, each one logged and undoable), the manual order,
// sprints and milestones. Ids are /v1's (`item_412`); an item can also be named by its ref (`MB-14`).
// Shared with the Mac.

extension BoardV1 {
    typealias Item = Components.Schemas.ItemOut
    typealias Move = Components.Schemas.MoveOut
    typealias Sprint = Components.Schemas.SprintOut
    typealias Milestone = Components.Schemas.MilestoneOut

    /// What to list: any mix of these, as core's filters (`mine`: what you own or do).
    struct ItemFilter: Hashable {
        var project: String?
        var level: String?
        var category: String?
        var owner: String?
        var sprint: String?
        var milestone: String?
        var parent: String?
        var mine: Bool?
    }

    /// One page of items in their manual order (`after`: the last page's `next`).
    func items(_ filter: ItemFilter, in ws: String, after: String? = nil, limit: Int = 200) async throws -> (items: [Item], next: String?) {
        let query = Operations.ListItems.Input.Query(
            project: filter.project, level: filter.level, category: filter.category, owner: filter.owner,
            sprint: filter.sprint, milestone: filter.milestone, parent: filter.parent, mine: filter.mine,
            after: after, limit: limit)
        switch try await client.listItems(path: .init(ws: ws), query: query) {
        case .ok(let ok):
            let page = try ok.body.json
            return (page.items, page.next)
        case .unprocessableContent: throw Failure.invalid("Core couldn't read that filter.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Every item that matches, following the pages.
    func allItems(_ filter: ItemFilter, in ws: String) async throws -> [Item] {
        var all: [Item] = []
        var after: String?
        repeat {
            let page = try await items(filter, in: ws, after: after)
            all += page.items
            after = page.next
        } while after != nil
        return all
    }

    func item(_ item: String, in ws: String) async throws -> Item {
        switch try await client.getItem(path: .init(item: item, ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't an item's id or ref.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Moves an item to a state of its kind ("In review"), with why. Undo it with `undo(_:)`. Closing it as a duplicate
    /// (`outcome` duplicate) names its original, `duplicateOf` (MB-12): core links them in the same step (MB-576).
    func move(_ item: String, to state: String, reason: String? = nil, outcome: String? = nil, duplicateOf: String? = nil,
              in ws: String, key: String = UUID().uuidString) async throws -> Move {
        switch try await client.moveItem(path: .init(item: item, ws: ws), headers: .init(idempotencyKey: key),
                                         body: .json(.init(duplicateOf: duplicateOf, outcome: outcome, reason: reason, to: state))) {
        case .created(let created): return try created.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't make that move.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Deletes an item for good, its moves, evidence and links with it (MB-576): the workspace's owners and admins, from
    /// an app. Core refuses while items sit under it, and says so.
    func deleteItem(_ item: String, in ws: String) async throws {
        switch try await client.deleteItem(path: .init(item: item, ws: ws)) {
        case .noContent: return
        case .unprocessableContent: throw Failure.invalid("That isn't an item's id or ref.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Takes a move back: the item returns to where it was, and the undo is logged too.
    func undo(_ move: String, in ws: String) async throws -> Move {
        switch try await client.undoMove(path: .init(move: move, ws: ws)) {
        case .created(let created): return try created.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a move's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Puts an item just before or just after another in the manual order.
    func rank(_ item: String, before: String? = nil, after: String? = nil, in ws: String) async throws -> Item {
        switch try await client.rankItem(path: .init(item: item, ws: ws), body: .json(.init(after: after, before: before))) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't place it there.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// An item's moves, newest first: by hand or on evidence (a PR, a deploy, a run), each with why.
    func moves(of item: String, in ws: String) async throws -> [Move] {
        switch try await client.evidence(path: .init(item: item, ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't an item's id or ref.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The posts linked to an item (MB-526), newest first, with their threads: `elsewhere` leaves out its own thread's,
    /// which its card shows as the comments. `after`: the last page's `next`.
    func posts(of item: String, in ws: String, elsewhere: Bool = true, after: String? = nil,
               limit: Int = 20) async throws -> (posts: [PostInThread], next: String?) {
        switch try await client.itemPosts(path: .init(item: item, ws: ws),
                                          query: .init(after: after, limit: limit, elsewhere: elsewhere)) {
        case .ok(let ok):
            let page = try ok.body.json
            return (page.items, page.next)
        case .unprocessableContent: throw Failure.invalid("That isn't an item's id or ref.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A project's auto mode on or off (MB-526): a task whose blockers are all done tells its agent once it's free.
    func setAuto(_ project: String, _ on: Bool, in ws: String) async throws -> Item {
        switch try await client.editItem(path: .init(item: project, ws: ws), body: .json(.init(auto: on))) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't change that project.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Moves a task or an epic to another project (MB-625), with everything under it: under `parent` (an epic there),
    /// else straight under the project, its revision as If-Match. It keeps its id and gets a ref there; core answers
    /// with it as it is now. A stale revision is a 409; an archived project, an epic elsewhere or a guest are refused in
    /// a sentence.
    func transfer(_ item: String, to project: String, under parent: String? = nil, revision: Int, in ws: String) async throws -> Item {
        switch try await client.editItem(path: .init(item: item, ws: ws), headers: .init(ifMatch: "\(revision)"),
                                         body: .json(.init(parent: parent, project: project))) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't move it there.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// An item's own thread (`thr_868`), made the first time it's asked for: in its project's
    /// channel, titled with its ref. Read and reply to it with the thread routes.
    func thread(of item: String, in ws: String) async throws -> String {
        switch try await client.itemThread(path: .init(item: item, ws: ws)) {
        case .ok(let ok): return try ok.body.json.thread
        case .unprocessableContent: throw Failure.invalid("That isn't an item's id or ref.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Open on GitHub: an issue for one task in its project's repo, linked to it, so closing either
    /// closes the other (patchbay, 2065 [2208]). 409: already linked, or the GitHub App isn't installed.
    func openOnGitHub(_ item: String, repo: String? = nil, in ws: String) async throws -> URL? {
        switch try await client.openGithubIssue(path: .init(item: item, ws: ws), body: .json(.init(repo: repo))) {
        case .created(let made): return URL(string: try made.body.json.url)
        case .unprocessableContent: throw Failure.invalid("Core couldn't open that issue.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func sprints(team: String? = nil, in ws: String) async throws -> [Sprint] {
        switch try await client.listSprints(path: .init(ws: ws), query: .init(team: team)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a team.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func milestones(project: String? = nil, in ws: String) async throws -> [Milestone] {
        switch try await client.listMilestones(path: .init(ws: ws), query: .init(project: project)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a project.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }
}
