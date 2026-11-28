import Foundation
import SwiftUI

// The threads you follow (MB-972, docs/dev/flatter-board.md: ListFollows is Slack's Threads view), the newest reply
// first. Core's list is AppModel.follows, kept current by `follow.updated`; a reply in one moves its line
// (AppModel.threads, `thread.updated`), and the list is asked again for the reply's words. This keeps the rest: the list
// as this device had it last, why it couldn't load, each thread's replies' count, and the ones marked done here.

@MainActor @Observable final class FollowedThreads {
    /// the list as this device kept it, until core's comes
    private(set) var kept: [ThreadFollow]?
    /// why the list couldn't be loaded, until it is
    private(set) var failure: LoadFailure?
    /// how many replies each thread has, for those no event has said of
    private(set) var counts: [Int: Int] = [:]
    /// marked done here: off the list at once, while core is told
    private(set) var done: Set<Int> = []
    @ObservationIgnored private var asking: Set<Int> = []
    @ObservationIgnored private var reload: Task<Void, Never>?

    /// The list as it shows: those you're not done with, the newest reply first. Nil until it's known.
    func shown(_ model: AppModel) -> [ThreadFollow]? {
        (model.follows ?? kept).map { Self.shown($0, lines: model.threads, done: done) }
    }

    /// `follows` less the done, each with its line's unread when that's newer, the newest reply first.
    static func shown(_ follows: [ThreadFollow], lines: [Int: ThreadInfo], done: Set<Int> = []) -> [ThreadFollow] {
        follows.filter { !$0.done && !done.contains($0.id) }
            .map { f in
                guard let line = lines[f.id], (line.lastId ?? 0) >= (f.latest?.id ?? 0) else { return f }
                var out = f
                out.unread = line.unread
                return out
            }
            .sorted { (newest($0, lines), $0.id) > (newest($1, lines), $1.id) }
    }

    /// when a thread's newest reply came
    static func newest(_ f: ThreadFollow, _ lines: [Int: ThreadInfo]) -> Double { max(f.newest, lines[f.id]?.lastAt ?? 0) }

    /// How many of them have replies you haven't read: the tab's and the row's count.
    func unread(_ model: AppModel) -> Int { (shown(model) ?? []).count { $0.unread > 0 } }

    /// A thread's replies, if the app knows how many.
    func replies(_ root: Int, _ model: AppModel) -> Int? { model.threads[root]?.count ?? counts[root] }

    /// What this device kept, then core's list.
    func start(_ model: AppModel) async {
        if kept == nil { kept = model.disk?.follows() }
        await load(model)
    }

    /// The list from core.
    func load(_ model: AppModel) async {
        guard let api = model.api else { return }
        do {
            let list = try await api.follows()
            guard model.api?.token == api.token else { return }
            if list != model.follows { model.follows = list }
            failure = nil
        } catch {
            if !Task.isCancelled { failure = LoadFailure(error) }
        }
    }

    /// A thread's line moved (`thread.updated`): when it's one of these and the reply is newer than the list's, the list
    /// again, at most every 2 s.
    func heard(_ root: Int, _ line: ThreadInfo, _ model: AppModel) {
        guard let f = model.follows?.first(where: { $0.id == root }), (line.lastId ?? 0) > (f.latest?.id ?? 0), reload == nil else { return }
        reload = Task {
            try? await Task.sleep(for: .seconds(2))
            reload = nil
            await load(model)
        }
    }

    /// The list on this device, for the next launch.
    func keep(_ list: [ThreadFollow]?, _ model: AppModel) {
        guard let list, list != kept else { return }
        kept = list
        model.disk?.save(follows: list)
    }

    /// How many replies a thread on screen has, asked once when no event has said.
    func count(_ root: Int, _ model: AppModel) async {
        guard replies(root, model) == nil, let api = model.api, asking.insert(root).inserted else { return }
        defer { asking.remove(root) }
        if let n = try? await api.threadLine(root)?.count { counts[root] = n }
    }

    /// Done with a thread: read, and off the list until something new comes in it. Back, with core's words, if core
    /// doesn't take it.
    func finish(_ f: ThreadFollow, _ model: AppModel) async {
        guard let api = model.api, done.insert(f.id).inserted else { return }
        do {
            try await api.completeFollow(f.id)
            if model.api?.token == api.token {
                model.threadRead(f.id)
                if let i = model.follows?.firstIndex(where: { $0.id == f.id }) { model.follows?[i].done = true }
            }
        } catch {
            if model.api?.token == api.token { model.notice = LoadFailure.line("Couldn't mark it done", error) }
        }
        done.remove(f.id)
    }

    /// Another board, or none.
    func forget() {
        kept = nil
        failure = nil
        counts = [:]
        done = []
        reload?.cancel()
        reload = nil
    }
}

extension API {
    /// A thread you follow is done, and read: off your list until something new comes in it.
    func completeFollow(_ root: Int) async throws {
        let v1 = BoardV1(self)
        try await v1.completeFollow("post_\(root)", in: try await v1.workspace().id)
    }

    /// A thread's line: its replies' count, who replied; nil before its first reply.
    func threadLine(_ root: Int) async throws -> ThreadInfo? {
        let v1 = BoardV1(self)
        return try await v1.thread("post_\(root)", in: try await v1.workspace().id)
    }
}

extension BoardV1 {
    func completeFollow(_ post: String, in ws: String) async throws {
        switch try await client.completeFollow(path: .init(workspace_id: ws), body: .json(.init(post: .init(post)))) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }
}

extension View {
    /// The threads you follow, loaded and kept current while the app runs (MainTabs).
    func followsThreads(_ model: AppModel) -> some View {
        task(id: model.api?.token) { await model.followed.start(model) }
            .onChange(of: model.gaps) { _, _ in Task { await model.followed.load(model) } }
            .onChange(of: model.follows) { _, list in model.followed.keep(list, model) }
    }
}
