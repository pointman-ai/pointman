import SwiftUI

// Link to Task… on a post (MB-536; James, channel 2141 [15655]: link a message to a project task, recommending the most
// likely ones): a post is given a task after it's written, and the task's chip shows on it. The picker (KeyPicker) opens
// with core's suggestions, each with its reason; typing searches the board's tasks below them. Return links, Esc backs
// out. Unlink MB-12 takes a task off that the post was given, but not one its words name: core refuses that, and the
// menu doesn't offer it. Shared with the Mac.

/// A task core suggests for a post, with why.
struct TaskSuggestion: Hashable {
    let task: PostTask
    let score: Double
    let why: String
}

/// Link to Task… asked on a post: its picker shows while this is set (AppModel.linkAsked).
struct LinkTaskAsk: Identifiable, Equatable {
    /// the post, as it was when asked
    let message: Message
    /// asked in a card's sheet (CardSheet, iOS): the sheet shows it, as the window can't over a sheet
    var inSheet = false
    var id: Int { message.id }
    var post: Int { message.id }
    /// the ids of the tasks it has already
    var linked: [String] { message.tasks.map(\.id) }

    static func == (a: Self, b: Self) -> Bool { a.id == b.id && a.inSheet == b.inSheet }
}

extension AppModel {
    /// Whether a post can be given a task: one that's there and not deleted (its callers leave an archived channel's out).
    func canLinkTask(_ post: Message) -> Bool { !post.deleted && post.id > 0 }

    /// Link to Task…: the picker for this post.
    func askLinkTask(_ post: Message, inSheet: Bool = false) {
        guard canLinkTask(post) else { return }
        linkAsked = LinkTaskAsk(message: post, inSheet: inSheet)
    }

    /// The tasks a post was given: those it has that its words don't name (core refuses to unlink the others, so the menu
    /// leaves Unlink out for them). Named is core's own list for every text block of the post, with the first block's
    /// words read here as well: more than core counts is fine, as hiding an Unlink that would work is, offering one that 409s isn't.
    func unlinkable(_ post: Message) -> [PostTask] {
        guard !post.deleted else { return [] }
        var named = Set(post.named ?? [])
        named.formUnion(post.body.matches(of: /\b[A-Z][A-Z0-9]*-\d+\b/).map { String($0.0) })
        return post.tasks.filter { t in t.ref.map { !named.contains($0) } ?? true }
    }

    /// Gives the post the task: its chip shows at once, from core's answer. Core's sentence where it happened if it refuses.
    func link(_ post: Message, to task: PostTask) async {
        let name = task.ref ?? task.title
        await change(post, "Couldn't link to \(name)", said: "Linked to \(name)") { v1, ws in
            try await v1.linkPost("post_\(post.id)", to: task.ref ?? task.id, in: ws)
        }
    }

    /// Takes the task off the post it was given.
    func unlink(_ post: Message, from task: PostTask) async {
        let name = task.ref ?? task.title
        await change(post, "Couldn't unlink \(name)", said: "Unlinked \(name)") { v1, ws in
            try await v1.unlinkPost("post_\(post.id)", from: task.ref ?? task.id, in: ws)
        }
    }

    private func change(_ post: Message, _ failed: String, said: String,
                        _ call: (BoardV1, String) async throws -> Message) async {
        guard let api else { return }
        do {
            guard let ws = try await workspaceID(BoardV1(api)) else { return }
            put(try await call(BoardV1(api), ws), was: post)
            notice = said
        } catch {
            notice = LoadFailure.line(failed, error)
        }
    }

    /// A post with the tasks core now gives it, in the channel cache and in the open channel (as an edit's event leaves it).
    /// Core's answer to link and unlink has the post and its tasks but no activity, so what it doesn't carry (reactions,
    /// mentions, named, a first post's reply count) stays as the cached post has it: only `task` and `items` are taken.
    func put(_ answered: Message, was post: Message) {
        let cached = (answered.channelId ?? post.channelId ?? answered.id).flatMap { channelCache[$0]?.posts.first { $0.id == answered.id } }
        var m = cached ?? post
        m.task = answered.task
        m.items = answered.items
        let channel = m.channelId ?? post.channelId ?? m.id        // a channel's first post has no threadId: its channel is its own id
        if let kept = channelCache[channel], let i = kept.posts.firstIndex(where: { $0.id == m.id }) {
            var posts = kept.posts
            posts[i] = m
            remember(ChannelDetail(channel: kept.channel, posts: posts, present: kept.present, status: kept.status, earlier: kept.earlier))
        }
        var list = edited[channel] ?? []
        list.removeAll { $0.id == m.id }
        list.append(m)
        edited[channel] = Array(list.suffix(LivePosts.keep))
    }
}

/// The picker's tasks, as they come: core's suggestions at once, and the board's task search as it's typed (debounced).
/// KeyPicker's `typed` is synchronous, so what's found is kept here.
@MainActor @Observable
final class LinkTaskFinder {
    enum Phase: Equatable { case loading, ready, failed(String) }

    private(set) var suggestions: [TaskSuggestion] = []
    private(set) var found: [PostTask] = []
    private(set) var phase = Phase.loading
    /// what was last typed, and whether its search is on its way or has failed
    private(set) var query = ""
    private(set) var searching = false
    private(set) var searchFailed: String?
    /// a call has been on its way for `slowAfter`: only then "Finding tasks…" shows
    private(set) var slow = false

    private let suggest: () async throws -> [TaskSuggestion]
    private let search: (String) async throws -> [PostTask]
    private let debounce: Duration
    private let slowAfter: Duration
    private var searchTask: Task<Void, Never>?
    private var slowTask: Task<Void, Never>?

    init(debounce: Duration = .milliseconds(200), slowAfter: Duration = .milliseconds(400),
         suggest: @escaping () async throws -> [TaskSuggestion], search: @escaping (String) async throws -> [PostTask]) {
        self.debounce = debounce
        self.slowAfter = slowAfter
        self.suggest = suggest
        self.search = search
    }

    var typed: String { query.trimmingCharacters(in: .whitespaces) }

    /// Whether a call is on its way that the list waits for
    var busy: Bool { typed.isEmpty ? phase == .loading : searching }

    func load() async {
        phase = .loading
        watch()
        do {
            suggestions = try await suggest()
            phase = .ready
        } catch is CancellationError {
            return
        } catch {
            phase = .failed(LoadFailure(error).message)
        }
        slow = false
    }

    /// What's typed changed: its search starts after the pause, the one before it dropped.
    func type(_ text: String) {
        query = text
        searchTask?.cancel()
        searchFailed = nil
        guard !typed.isEmpty else { found = []; searching = false; slow = false; return }
        searching = true
        watch()
        let q = typed
        searchTask = Task { [weak self] in
            do { try await Task.sleep(for: self?.debounce ?? .zero) } catch { return }
            await self?.run(q)
        }
    }

    func retry() {
        if typed.isEmpty { Task { await load() } } else { type(query) }
    }

    private func run(_ q: String) async {
        do {
            let got = try await search(q)
            guard !Task.isCancelled, q == typed else { return }
            found = got
        } catch is CancellationError {
            return
        } catch {
            guard !Task.isCancelled, q == typed else { return }
            found = []
            searchFailed = LoadFailure(error).message
        }
        searching = false
        slow = false
    }

    private func watch() {
        slowTask?.cancel()
        slow = false
        slowTask = Task { [weak self] in
            do { try await Task.sleep(for: self?.slowAfter ?? .zero) } catch { return }
            if let self, self.busy { self.slow = true }
        }
    }

    /// The error to show with Retry: the suggestions' while nothing's typed, else the search's.
    var failure: String? {
        if typed.isEmpty { if case .failed(let words) = phase { return words } else { return nil } }
        return searchFailed
    }

    /// The rows: with nothing typed, the suggestions; typed, those of them that match, then what the search found (each
    /// task once; one the post has already is shown, and can't be picked).
    func rows(linked: Set<String> = []) -> [KeyPick] {
        LinkTaskPicker.rows(suggestions: suggestions, found: found, query: query, linked: linked)
    }
}

extension LinkTaskFinder {
    /// the finder for a post, on the board's calls
    static func of(post: Int, model: AppModel) -> LinkTaskFinder {
        LinkTaskFinder(
            suggest: {
                guard let api = model.api, let ws = try await model.workspaceID(BoardV1(api)) else { return [] }
                return try await BoardV1(api).suggestTasks("post_\(post)", limit: 8, in: ws)
            },
            search: { q in
                guard let api = model.api, let ws = try await model.workspaceID(BoardV1(api)) else { return [] }
                return try await BoardV1(api).search(q, in: ws, limit: 12).tasks ?? []
            })
    }
}

/// Link to Task… (MB-536), by keyboard (KeyPicker): core's suggestions to start with, the board's tasks as you type,
/// Return links the one it's on, Esc backs out.
struct LinkTaskPicker: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    #if os(iOS)
    @Environment(\.closeCardSheet) private var closeCardSheet
    #else
    private let closeCardSheet: (() -> Void)? = nil
    #endif
    let ask: LinkTaskAsk
    /// typed on showing (the renders')
    var startWith = ""
    @State private var finder: LinkTaskFinder?

    var body: some View {
        #if os(macOS)
        picker
            .padding(Space.xl)
            .frame(width: 560)
        #else
        NavigationStack {
            picker
                .padding(.horizontal, Space.l)
                .frame(maxHeight: .infinity, alignment: .top)       // under its title, not mid-sheet
                .navigationTitle("Link to task")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
        }
        #endif
    }

    @ViewBuilder private var picker: some View {
        if let finder {
            KeyPicker(title: Self.pickerTitle, prompt: "Find a task", rows: [], typed: { _ in finder.rows(linked: Set(ask.linked)) },
                      pick: { row, _ in
                          guard let task = finder.task(row.id) else { return }
                          dismiss()
                          Task { await model.link(ask.message, to: task) }
                      }, back: { dismiss() },
                      open: { url in dismiss(); KeyPicks.open(url, model: model, openURL: openURL, closeCardSheet: closeCardSheet) },
                      onQuery: { finder.type($0) }, startWith: startWith)
                .overlay(alignment: .bottom) { state(finder) }
                .accessibilityIdentifier("link-task-picker")
        } else {
            Color.clear.frame(height: 120).task {
                let f = LinkTaskFinder.of(post: ask.post, model: model)
                finder = f
                await f.load()
            }
        }
    }

    /// what the list says when it has no rows, or is waiting: nothing until a call has taken 400 ms
    @ViewBuilder private func state(_ finder: LinkTaskFinder) -> some View {
        let empty = finder.rows(linked: Set(ask.linked)).isEmpty
        if let words = finder.failure {
            VStack(spacing: Space.s) {
                Text(words).font(.callout).foregroundStyle(.secondary).multilineTextAlignment(.center)
                Button("Retry") { finder.retry() }
            }
            .padding(Space.m)
            .accessibilityIdentifier("link-task-error")
        } else if finder.busy && finder.slow && empty {
            Text("Finding tasks…").foregroundStyle(.secondary).accessibilityIdentifier("link-task-finding")
        } else if empty && !finder.busy {
            Text(finder.typed.isEmpty ? "No suggestions: type to find a task" : "No task matches").foregroundStyle(.secondary)
                .accessibilityIdentifier("link-task-empty")
        }
    }

    /// the sheet's navigation bar says it on the iPhone
    private static var pickerTitle: String? {
        #if os(iOS)
        nil
        #else
        "Link to task"
        #endif
    }

    /// A task's row: "MB-12 · Title", core's reason beside it (a found one's state), its project's key as the mark.
    static func row(_ task: PostTask, detail: String?, linked: Bool = false) -> KeyPick {
        let name = task.ref ?? task.id
        return KeyPick(id: task.id, title: task.ref.map { "\($0) · \(task.title)" } ?? task.title, detail: linked ? nil : detail,
                       mark: Self.project(of: task).map { .key($0) } ?? .symbol("checklist"), also: name,
                       unavailable: linked ? "Already linked" : nil, link: task.link, titleFirst: true)
    }

    /// "MB" of MB-12
    static func project(of task: PostTask) -> String? {
        task.ref.flatMap { r in r.firstIndex(of: "-").map { String(r[..<$0]) } }
    }

    /// The picker's rows: with nothing typed, the suggestions; typed, those that match it, then what the task search
    /// found, each task once, in that order. A task the post has already shows greyed.
    static func rows(suggestions: [TaskSuggestion], found: [PostTask], query: String, linked: Set<String>) -> [KeyPick] {
        let top = suggestions.map { row($0.task, detail: $0.why, linked: linked.contains($0.task.id)) }
        guard !query.trimmingCharacters(in: .whitespaces).isEmpty else { return top }
        var seen = Set<String>()
        let matching = KeyPicks.filtered(top, query).filter { seen.insert($0.id).inserted }
        return matching + found.compactMap { t in
            seen.insert(t.id).inserted ? row(t, detail: t.state.isEmpty ? nil : t.state, linked: linked.contains(t.id)) : nil
        }
    }
}

extension LinkTaskFinder {
    /// the task a row stands for
    func task(_ id: String) -> PostTask? {
        suggestions.first { $0.task.id == id }?.task ?? found.first { $0.id == id }
    }
}

/// Link to Task…'s picker, asked anywhere (a post's menus, the Mac's ⇧T): on the window's root in both apps, and in a
/// card's sheet on iOS for an ask made in it (`sheet`).
struct LinkTaskAsks: ViewModifier {
    @Environment(AppModel.self) private var model
    var sheet = false

    private var asked: LinkTaskAsk? { model.linkAsked?.inSheet == sheet ? model.linkAsked : nil }

    func body(content: Content) -> some View {
        content
            .sheet(item: Binding(get: { asked }, set: { if $0 == nil, asked != nil { model.linkAsked = nil } })) { ask in
                LinkTaskPicker(ask: ask)
            }
    }
}
