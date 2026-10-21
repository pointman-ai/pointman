import SwiftUI

// One item of a project, as its task card (design: thread 2141; James picked the mix, [2182], [2183],
// [2185]). Like Linear's, what it is comes first: its state (a menu that moves it), its words, its
// people and fields, what "done" waits for, what it needs, and its links and PRs. Its own thread
// follows as the comments, with every move among the posts at its time and Undo on the latest. The
// first comment makes the thread. Shared with the Mac.

struct ProjectItemView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    let id: String
    @State private var moves: [BoardV1.Move] = []
    @State private var failed: String?
    /// the first comment, before the item has a thread
    @State private var text = ""
    @State private var pending: [PendingUpload] = []
    @State private var starting = false
    @State private var openingIssue = false
    /// why Open on GitHub didn't work, in core's words
    @State private var issueProblem: String?
    /// the bottom of a card with no comments yet is on screen (its visit's read to the end)
    @State private var endShown = false
    #if os(iOS)
    /// the Board's tabs are under a pane's card (PaneStackView): the card's off screen too
    @Environment(\.underCards) private var underCards
    #else
    private let underCards = false
    @Environment(Navigator.self) private var nav: Navigator?
    /// opened by T on a post (Navigator.cardKeys): its Posts take the keys
    @State private var postsKeys = false
    @Environment(\.panelFocused) private var panelFocused
    /// beside its board in a Project panel, whose selected card the task keys follow instead
    @Environment(\.besideBoard) private var besideBoard
    #endif

    /// `id` is its id, or its ref when a link opened it (`pointman://item/MB-12`, a post's task chip)
    private var item: BoardV1.Item? { model.projects.item(id) }
    /// its id, once it's loaded: what moves and undos name
    private var key: String { item?.id ?? id }

    /// where the posts' avatars sit, so a move lines up with them (MessageRow, OutgoingRow)
    #if os(macOS)
    private static let inset: CGFloat = 16, avatar: CGFloat = 34
    #else
    private static let inset: CGFloat = 12, avatar: CGFloat = 36
    #endif

    var body: some View {
        Group {
            if model.projects.deleted.contains(key) {
                deletedNote
            } else if let item {
                if let n = Self.number(item.thread) {
                    ThreadView(threadId: n, lead: AnyView(card(item)), events: events, title: item.ref ?? item.title)
                } else {
                    noThreadYet(item)
                }
            } else if let failed {
                LoadFailedView(failure: LoadFailure(message: failed, offline: false)) { await load() }
                    .background { SkyBackground() }
            } else {
                LoadingView()
            }
        }
        .task(id: id) {
            await load()
            while !Task.isCancelled {                 // moves on evidence (a PR, a deploy) show while it's open
                try? await Task.sleep(for: .seconds(20))
                await model.untilBack()
                if !Task.isCancelled { await load() }
            }
        }
        .refreshable { await load() }
        #if os(macOS)
        .onAppear { if nav?.cardKeys == true { nav?.cardKeys = false; postsKeys = true } }
        // a card open on its own: the Mac's task keys act on it while its panel has the focus (MB-576)
        .onChange(of: keyed, initial: true) { was, now in
            let projects = model.projects
            if let now { projects.keyTask = now } else if let was, projects.keyTask == was { projects.keyTask = nil }
        }
        .onDisappear { if model.projects.keyTask == key { model.projects.keyTask = nil } }
        #endif
        .keepsDraft($text, place: "item-\(id)")             // the first comment, before its thread exists
        .keepsDraftFiles($pending, place: "item-\(id)")
        .engagement(id, onScreen: !underCards)          // a visit for the engagement log; its thread says where its end is
    }

    #if os(macOS)
    /// what the Mac's task keys act on from here: this task, alone in the focused panel
    private var keyed: String? { panelFocused && !besideBoard && item?.level == "task" ? key : nil }
    #endif

    /// A task deleted here (MB-576): it says so where it was.
    private var deletedNote: some View {
        VStack(spacing: Space.s) {
            Image(systemName: "trash").font(.title2).foregroundStyle(.secondary)
            Text("\(item?.ref ?? (id.hasPrefix("item_") ? "This task" : id)) was deleted").font(.headline)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background { SkyBackground() }
        .accessibilityIdentifier("task-deleted")
    }

    // MARK: the card

    /// What it is, above its comments.
    private func card(_ item: BoardV1.Item) -> some View {
        VStack(alignment: .leading, spacing: Space.l) {
            header(item)
            words(item)
            fields(item)
            if let rules = item.doneWhen, !rules.isEmpty { doneWhen(item, rules) }
            if let needs = item.needs, !needs.isEmpty { section("Needs") { list(needs) } }
            if !(item.links ?? []).isEmpty || Self.canOpenIssue(item) {
                section("Links and PRs") { linkList(item.links ?? [], openIssue: Self.canOpenIssue(item)) }
            }
            if (item.postCount ?? 0) > 0 {               // posts about it in other threads (MB-526)
                #if os(macOS)
                TaskPostsSection(item: item, takesKeys: postsKeys)
                #else
                TaskPostsSection(item: item)
                #endif
            }
            VStack(alignment: .leading, spacing: Space.s) {
                Text("Activity").font(.footnote.weight(.semibold)).foregroundStyle(.secondary).textCase(.uppercase)
                    .accessibilityAddTraits(.isHeader)
                Rectangle().fill(.quaternary).frame(height: 1)
            }
            .padding(.top, Space.s)
        }
        .padding(.horizontal, Self.inset).padding(.top, Space.l).padding(.bottom, Space.xs)
        .frame(maxWidth: 720, alignment: .leading)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func header(_ item: BoardV1.Item) -> some View {
        VStack(alignment: .leading, spacing: Space.s) {
            HStack(spacing: Space.s) {
                KindMark(kind: item.kind)
                if let ref = item.ref { Text(ref).font(.caption.weight(.semibold)).monospacedDigit().foregroundStyle(.secondary) }
            }
            Text(item.title).font(.title2.weight(.bold)).textSelection(.enabled)
            HStack(spacing: Space.s) {
                Menu {
                    ForEach(ProjectColumn.allCases.filter { $0.rawValue != item.category }) { column in
                        Button(column.title) { move(to: column.rawValue) }
                    }
                } label: {
                    HStack(spacing: 6) {
                        if let column = ProjectColumn(rawValue: item.category) { ColumnDot(column: column) }
                        Text(item.state)
                        Image(systemName: "chevron.down").imageScale(.small)
                    }
                    .font(.subheadline.weight(.semibold))
                    .padding(.horizontal, Space.m).frame(minHeight: 36)
                    .foregroundStyle(Tone.new)
                    .background(Tone.new.opacity(Fill.chip), in: Capsule())
                }
                .menuStyle(.button).buttonStyle(.plain)
                .accessibilityLabel("State: \(item.state). Move it")
                OutcomeChip(item: item)
                if let status = CardStatus.of(item, me: model.me?.handle) { StatusChip(status: status) }
                if item.level == "task" { more(item) }
            }
            if let failed { Text(failed).font(.footnote).foregroundStyle(Tone.needsYou) }
        }
    }

    /// Its ⋯: Close as and Delete… (MB-576), and its ref to copy.
    private func more(_ item: BoardV1.Item) -> some View {
        Menu {
            TaskCloseItems(item: item)
            if let ref = item.ref {
                Divider()
                Button("Copy \(ref)") { copy(ref) }
            }
        } label: {
            Image(systemName: "ellipsis").font(.subheadline.weight(.semibold))
                .frame(width: 36, height: 36)
                .foregroundStyle(.secondary)
                .background(Color.secondary.opacity(Fill.chip), in: Circle())
                .contentShape(Circle())
        }
        .menuStyle(.button).buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        #if os(macOS)
        .help("Close or delete \(item.ref ?? "this task")")
        #endif
        .accessibilityLabel("More for \(item.ref ?? "this task")")
        .accessibilityIdentifier("task-more")
    }

    private func copy(_ text: String) {
        #if os(macOS)
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        #else
        UIPasteboard.general.string = text
        #endif
    }

    /// Its description, drawn as a post's words are (links, PR pills).
    @ViewBuilder private func words(_ item: BoardV1.Item) -> some View {
        if let body = item.body?.trimmingCharacters(in: .whitespacesAndNewlines), !body.isEmpty {
            MessageText(text: body).frame(maxWidth: .infinity, alignment: .leading)
        } else {
            Text("No description").font(.subheadline).foregroundStyle(.tertiary)
        }
    }

    private func fields(_ item: BoardV1.Item) -> some View {
        VStack(spacing: 0) {
            if let owner = item.owner { row("Owner") { person(owner) } }
            if let doers = item.doers, !doers.isEmpty { row("Doing it") { HStack { ForEach(doers, id: \.self) { person($0) } } } }
            if let reviewers = item.reviewers, !reviewers.isEmpty { row("Reviewers") { HStack { ForEach(reviewers, id: \.self) { person($0) } } } }
            if let parent = item.parent, let up = model.projects.items[parent] { row("Under") { Text(up.title).lineLimit(1) } }
            if let sprint = item.sprint { row("Sprint") { Text(sprint) } }
            if let milestone = item.milestone { row("Milestone") { Text(milestone) } }
            if let priority = item.priority { row("Priority") { Text(priority.capitalized) } }
            if let target = item.deadline ?? item.target { row(item.deadline == nil ? "Target" : "Deadline") { Text(target) } }
            if let labels = item.labels, !labels.isEmpty { row("Labels") { Text(labels.joined(separator: ", ")).lineLimit(2) } }
        }
        .card()
    }

    /// C's checklist: the evidence that closes it, each step ticked once a move it made still stands.
    private func doneWhen(_ item: BoardV1.Item, _ rules: [String]) -> some View {
        let left = rules.count - rules.filter { Self.met($0, item: item, moves: moves) }.count
        return VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("Done when").font(.subheadline.weight(.semibold))
                Spacer(minLength: 0)
                Text(left == 0 ? "All met" : left == 1 ? "1 step left" : "\(left) steps left")
                    .font(.caption).foregroundStyle(.secondary)
            }
            .padding(.horizontal, Space.m).frame(minHeight: 40)
            ForEach(rules, id: \.self) { rule in
                let ok = Self.met(rule, item: item, moves: moves)
                HStack(spacing: Space.s) {
                    Image(systemName: ok ? "checkmark.circle.fill" : "circle")
                        .foregroundStyle(ok ? AnyShapeStyle(Tone.done) : AnyShapeStyle(.secondary))
                    Text(Self.sentence(Self.words(rule))).font(.subheadline)
                        .foregroundStyle(ok ? .secondary : .primary)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, Space.m).frame(minHeight: 34)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("\(Self.words(rule)): \(ok ? "done" : "not yet")")
            }
        }
        .padding(.bottom, Space.xs)
        .card()
    }

    private func row(_ name: String, @ViewBuilder _ value: () -> some View) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: Space.m) {
            Text(name).font(.subheadline).foregroundStyle(.secondary).frame(width: 96, alignment: .leading)
            value().font(.subheadline)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, Space.m).frame(minHeight: 40)
        .overlay(alignment: .bottom) { Divider().padding(.leading, Space.m) }
    }

    private func person(_ handle: String) -> some View {
        HStack(spacing: 6) {
            Avatar(member: model.members.first { $0.handle == handle }, size: 22)
            Text(handle)
        }
    }

    private func section(_ title: String, @ViewBuilder _ content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: Space.s) {
            Text(title).font(.footnote.weight(.semibold)).foregroundStyle(.secondary).textCase(.uppercase)
                .padding(.horizontal, Space.xs)
                .accessibilityAddTraits(.isHeader)
            content()
        }
    }

    private func list(_ refs: [String]) -> some View {
        VStack(spacing: 0) {
            ForEach(refs, id: \.self) { ref in
                let other = model.projects.items.values.first { $0.ref == ref || $0.id == ref }
                HStack(spacing: Space.s) {
                    if let other, let column = ProjectColumn(rawValue: other.category) { ColumnDot(column: column) }
                    Text(ref).font(.subheadline.weight(.semibold)).monospacedDigit().foregroundStyle(.secondary)
                    Text(other?.title ?? "").font(.subheadline).lineLimit(1)
                    Spacer(minLength: 0)
                    if let other { Text(other.state).font(.caption).foregroundStyle(.secondary) }
                }
                .padding(.horizontal, Space.m).frame(minHeight: 40)
            }
        }
        .card()
    }

    private func linkList(_ links: [String], openIssue: Bool) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            if openIssue {                           // gone once an issue is linked
                Button { openOnGitHub() } label: {
                    HStack(spacing: Space.s) {
                        if openingIssue { MarkLoader().controlSize(.small) }
                        else { Image(systemName: "arrow.up.forward.square").foregroundStyle(Tone.new) }
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Open on GitHub").font(.subheadline.weight(.semibold)).foregroundStyle(Tone.new)
                            Text(issueProblem ?? "An issue in the project's repo, closed when this is")
                                .font(.caption).foregroundStyle(issueProblem == nil ? Color.secondary : Tone.needsYou)
                        }
                        Spacer(minLength: 0)
                    }
                    .padding(.horizontal, Space.m).padding(.vertical, Space.s).frame(minHeight: 44)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .disabled(openingIssue)
                .hoverTarget()
                .accessibilityIdentifier("open-on-github")
            }
            ForEach(links, id: \.self) { link in
                Button { if let url = URL(string: link) { openURL(url) } } label: {
                    HStack(spacing: Space.s) {
                        Image(systemName: link.contains("/pull/") ? "arrow.triangle.pull" : link.contains("/issues/") ? "smallcircle.filled.circle" : "link").foregroundStyle(.secondary)
                        Text(Self.short(link)).font(.subheadline).lineLimit(1).truncationMode(.middle)
                        Spacer(minLength: 0)
                    }
                    .padding(.horizontal, Space.m).frame(minHeight: 40)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .hoverTarget()
            }
        }
        .card()
    }

    // MARK: the comments

    /// Before anyone has commented: the card and its moves, and a reply box whose first comment
    /// makes the thread (opening the card doesn't post anything).
    private func noThreadYet(_ item: BoardV1.Item) -> some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 0) {
                card(item)
                ForEach(events.sorted { $0.at < $1.at }) { $0.view }
                Text("No comments yet").font(.subheadline).foregroundStyle(.secondary)
                    .padding(.horizontal, Self.inset).padding(.vertical, Space.m)
                Color.clear.frame(height: 1)
                    .onAppear { endShown = true }
                    .onDisappear { endShown = false }
            }
        }
        .readToEnd(endShown)
        .background { SkyBackground() }
        .navigationTitle(item.ref ?? item.title)
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .safeAreaInset(edge: .bottom, spacing: 0) {
            #if os(macOS)
            Composer(text: $text, pending: $pending, placeholder: "Comment on \(item.ref ?? "it")", sending: starting) { startThread() }
            #else
            Composer(text: $text, pending: $pending, placeholder: "Comment", sending: starting) { startThread() }
            #endif
        }
    }

    /// The moves, for the thread to put among its posts (newest first here: Undo is on the first).
    /// An undo isn't a row of its own: the move it took back is struck through, saying who did.
    private var events: [ThreadEvent] {
        var undoneBy: [String: String] = [:]
        for m in moves { if let of = m.undoOf { undoneBy[of] = m.by ?? "someone" } }
        var out: [ThreadEvent] = []
        for (i, m) in moves.enumerated() where m.undoOf == nil {
            guard let at = Self.date(m.at) else { continue }
            let row = moveRow(m, latest: i == 0, undoneBy: undoneBy[m.id])
            out.append(ThreadEvent(id: m.id, at: at, view: AnyView(row)))
        }
        return out
    }

    private func moveRow(_ m: BoardV1.Move, latest: Bool, undoneBy: String?) -> some View {
        HStack(alignment: .center, spacing: 10) {
            Image(systemName: Self.icon(m)).font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                .frame(width: 26, height: 26).background(.quaternary.opacity(0.5), in: Circle())
                .frame(width: Self.avatar)
            VStack(alignment: .leading, spacing: 1) {
                Self.headline(m).font(.subheadline).strikethrough(m.undoneAt != nil)
                Text(Self.why(m, undoneBy: undoneBy)).font(.caption).foregroundStyle(.secondary)
            }
            Spacer(minLength: 0)
            if latest, m.undoneAt == nil {
                Button("Undo") { undo(m) }.font(.subheadline.weight(.semibold)).foregroundStyle(Tone.new)
                    .buttonStyle(.plain).frame(minHeight: 44).hoverTarget()
            }
        }
        .padding(.horizontal, Self.inset).padding(.vertical, Space.xs)
        .frame(minHeight: 44)
    }

    // MARK: words

    /// "PR merged", "deploy succeeded"
    static func words(_ rule: String) -> String {
        switch rule {
        case "pr.merged": "PR merged"
        case "pr.opened": "PR opened"
        case "deploy.succeeded": "deploy succeeded"
        case "children.closed": "everything under it closed"
        case "version.approved": "a version approved"
        default: rule.replacingOccurrences(of: ".", with: " ")
        }
    }

    /// "deploy succeeded" → "Deploy succeeded" (a PR stays a PR)
    static func sentence(_ words: String) -> String {
        words.prefix(1).uppercased() + words.dropFirst()
    }

    /// A rule is met once the item's closed, or while a move its evidence made still stands.
    static func met(_ rule: String, item: BoardV1.Item, moves: [BoardV1.Move]) -> Bool {
        if item.category == "done" { return true }
        for m in moves where m.undoneAt == nil && m.undoOf == nil {
            if m.evidence?.additionalProperties.value["event"] as? String == rule { return true }
        }
        return false
    }

    /// "github.com/jamescalam/message-board/pull/4" → "message-board #4"
    static func short(_ link: String) -> String {
        if let m = link.wholeMatch(of: /https:\/\/github\.com\/[^\/]+\/([^\/]+)\/(pull|issues)\/(\d+).*/) { return "\(m.1) #\(m.3)" }
        return link.replacingOccurrences(of: "https://", with: "")
    }

    static func icon(_ m: BoardV1.Move) -> String {
        if m.undoneAt != nil { return "arrow.uturn.backward" }
        if m.by == nil { return "bolt.fill" }               // on evidence
        return "arrow.right"
    }

    /// "pm moved it to In review", "Moved to Done on evidence"
    static func headline(_ m: BoardV1.Move) -> Text {
        let to = Text(m.toState).fontWeight(.semibold)
        if let by = m.by { return Text("\(Text(by).fontWeight(.semibold)) moved it to \(to)") }
        return Text("Moved to \(to) on evidence")
    }

    /// Where from, why (or the evidence), when, and who took it back.
    static func why(_ m: BoardV1.Move, undoneBy: String? = nil) -> String {
        var parts: [String] = []
        if let from = m.fromState { parts.append("from \(from)") }
        if let reason = m.reason, !reason.isEmpty {
            parts.append(reason)
        } else if let event = m.evidence?.additionalProperties.value["event"] as? String {
            parts.append(words(event))
        }
        if let at = date(m.at) { parts.append(at.formatted(.relative(presentation: .named))) }
        if m.undoneAt != nil { parts.append(undoneBy.map { "undone by \($0)" } ?? "undone") }
        return parts.joined(separator: " · ")
    }

    /// core's times (they have fractions of a second)
    static func date(_ s: String) -> Date? {
        (try? Date(s, strategy: Date.ISO8601FormatStyle(includingFractionalSeconds: true)))
            ?? (try? Date(s, strategy: .iso8601))
    }

    /// `thr_868` → 868
    static func number(_ thread: String?) -> Int? {
        thread.flatMap { Int($0.replacingOccurrences(of: "thr_", with: "")) }
    }

    // MARK: doing

    private func session() async -> (API, String)? {
        guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return nil }
        return (api, ws)
    }

    private func load() async {
        guard !model.projects.deleted.contains(key), let (api, ws) = await session() else { return }
        do {
            let v1 = BoardV1(api)
            async let got = v1.item(id, in: ws)
            async let log = v1.moves(of: id, in: ws)
            model.projects.took(try await got)
            let fresh = try await log
            if fresh != moves { moves = fresh }
            failed = nil
        } catch {
            if item == nil { failed = LoadFailure(error).message }
        }
    }

    private func move(to target: String) {
        Task {
            guard let (api, ws) = await session() else { return }
            do {
                try await model.projects.move(key, to: target, api: api, ws: ws)
                failed = nil
                await load()
            } catch { failed = LoadFailure(error).message }
        }
    }

    /// Only a task gets its own issue, and only one: the button goes once an issue is linked.
    static func canOpenIssue(_ item: BoardV1.Item) -> Bool {
        item.level == "task" && !(item.links ?? []).contains { $0.contains("github.com/") && $0.contains("/issues/") }
    }

    /// Makes the task's issue, then opens it. Core says why when it can't (the App isn't installed,
    /// it's linked already), and that shows under the button.
    private func openOnGitHub() {
        openingIssue = true
        issueProblem = nil
        Task {
            defer { openingIssue = false }
            guard let (api, ws) = await session() else { return }
            do {
                let url = try await BoardV1(api).openOnGitHub(id, in: ws)
                await load()
                if let url { openURL(url) }
            } catch {
                let words = LoadFailure(error).message
                issueProblem = words.prefix(1).uppercased() + words.dropFirst()
            }
        }
    }

    /// The first comment: makes the item's thread (in its project's channel, titled with its ref)
    /// and posts in it; the card then shows the thread.
    private func startThread() {
        let body = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let files = pending.compactMap { p in p.result.map { ($0.id, Optional($0.versionId)) } }
        guard !body.isEmpty || !files.isEmpty else { return }
        starting = true
        Task {
            defer { starting = false }
            guard let (api, ws) = await session() else { return }
            do {
                guard let n = Self.number(try await BoardV1(api).thread(of: id, in: ws)) else { return }
                _ = try await api.reply(in: n, body: body, attachments: files)
                text = ""
                pending = []
                failed = nil
                await load()
            } catch { failed = LoadFailure(error).message }
        }
    }

    private func undo(_ m: BoardV1.Move) {
        Task {
            guard let (api, ws) = await session() else { return }
            do {
                try await model.projects.undo(ShownMove(id: m.id, item: key, ref: item?.ref, from: m.fromState ?? "", to: m.toState), api: api, ws: ws)
                failed = nil
                await load()
            } catch { failed = LoadFailure(error).message }
        }
    }
}

// MARK: its posts elsewhere

extension EnvironmentValues {
    /// A card shown in a sheet (CardSheet): what puts the sheet away, before a post opened from its Posts shows.
    @Entry var closeCardSheet: (() -> Void)? = nil
    /// A card open beside its board (a Project panel on the Mac): the board's selected card is what the task keys act on.
    @Entry var besideBoard = false
}

/// A task's posts in other threads (MB-526: posts that name it with task_id), newest first, a page at a time. Its own
/// thread's are left out (`elsewhere`): the card shows them below as its comments.
@MainActor @Observable final class TaskPosts {
    /// A post and where it is: its thread's title for the row, and its place for the jump (jumpto's PostJump).
    struct Entry: Identifiable, Equatable {
        let message: Message
        let thread: Int
        let threadTitle: String
        var id: Int { message.id }
        var jump: PostJump { PostJump(thread: thread, post: message.id, root: message.sideOf) }
    }

    private(set) var entries: [Entry] = []
    /// the next page's cursor; nil at the end
    private(set) var next: String?
    private(set) var loading = false
    private(set) var failed: String?
    /// core has no task posts (a core without MB-528 answers their route 404): the card leaves Posts out, with no error
    private(set) var missing = false
    static let page = 10

    /// The newest page, with what's newer than the pages already shown on top of them; `more`, the page after them.
    func load(_ v1: BoardV1, item: String, ws: String, more: Bool = false) async {
        guard !more || next != nil else { return }
        loading = true
        defer { loading = false }
        do {
            let got = try await v1.posts(of: item, in: ws, after: more ? next : nil, limit: Self.page)
            let fresh = got.posts.compactMap(Self.entry)
            if more {
                let known = Set(entries.map(\.id))
                entries += fresh.filter { !known.contains($0.id) }
                next = got.next
            } else if entries.count > fresh.count, let oldest = fresh.last {   // more pages shown: keep them below
                entries = fresh + entries.filter { $0.id < oldest.id }
            } else {
                entries = fresh
                next = got.next
            }
            failed = nil
        } catch let failure as BoardV1.Failure where failure.status == 404 {
            missing = true
            failed = nil
        } catch {
            failed = LoadFailure(error).message
        }
    }

    static func entry(_ p: BoardV1.PostInThread) -> Entry? {
        guard let m = V1Models.message(p), let thread = BoardV1.number(p.thread.id) else { return nil }
        return Entry(message: m, thread: thread, threadTitle: p.thread.title ?? "Thread \(thread)")
    }

    /// "Posts · 12"
    static func title(_ count: Int) -> String { count > 0 ? "Posts · \(count)" : "Posts" }
}

/// The card's Posts: who said what about the task in other threads, each opening its post in its thread, marked, as a
/// link to it does (Navigator.go on the Mac, AppModel.show on the iPhone and iPad). On the Mac it takes the keys (from T
/// on a post, or Tab): ↑↓ or J/K pick one, Return or L opens it.
struct TaskPostsSection: View {
    @Environment(AppModel.self) private var model
    let item: BoardV1.Item
    #if os(macOS)
    /// the card opened by T on a post: the posts take the keys once they're here
    var takesKeys = false
    @Environment(Navigator.self) private var nav: Navigator?
    @FocusState private var keys: Bool
    @State private var selected: Int?
    #else
    /// the sheet the card is in, if it's in one (CardSheet): it goes before the post shows
    @Environment(\.closeCardSheet) private var closeSheet
    #endif
    @State private var posts = TaskPosts()

    var body: some View {
        Group {
            if !posts.missing { list }
        }
        .task(id: item.postCount) { await load() }
    }

    private var list: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            Text(TaskPosts.title(item.postCount ?? 0)).font(.footnote.weight(.semibold)).foregroundStyle(.secondary)
                .textCase(.uppercase)
                .padding(.horizontal, Space.xs)
                .accessibilityAddTraits(.isHeader)
            VStack(alignment: .leading, spacing: 0) {
                ForEach(posts.entries) { row($0) }
                if posts.entries.isEmpty, posts.loading {
                    MarkLoader().controlSize(.small).frame(maxWidth: .infinity, minHeight: 44)
                }
                if let failed = posts.failed {
                    Text(failed).font(.caption).foregroundStyle(Tone.needsYou)
                        .padding(.horizontal, Space.m).padding(.vertical, Space.s)
                }
                if posts.next != nil { more }
            }
            .card()
            #if os(macOS)
            .overlay {
                if keys { RoundedRectangle(cornerRadius: Radius.card, style: .continuous).strokeBorder(Tone.new.opacity(0.6)) }
            }
            .focusable()
            .focusEffectDisabled()
            .focused($keys)
            .onKeyPress(phases: .down) { press in key(press) }
            .accessibilityIdentifier("task-posts")
            #endif
        }
        #if os(macOS)
        .onChange(of: posts.entries.first?.id) { _, first in
            if takesKeys, first != nil, selected == nil { selected = first; keys = true }
        }
        #endif
    }

    private func row(_ e: TaskPosts.Entry) -> some View {
        Button { open(e) } label: {
            HStack(alignment: .top, spacing: Space.s) {
                Avatar(member: e.message.author, size: 22)
                VStack(alignment: .leading, spacing: 2) {
                    HStack(alignment: .firstTextBaseline, spacing: 4) {
                        Text(e.message.author?.name ?? "Someone").font(.subheadline.weight(.semibold)).lineLimit(1)
                        Text("in \(e.threadTitle)").font(.caption).foregroundStyle(.secondary).lineLimit(1)
                        Spacer(minLength: Space.xs)
                        Text(Fmt.ago(e.message.createdAt)).font(.caption).foregroundStyle(.tertiary).fixedSize()
                    }
                    Text(Replies.quoteText(Replies.quote(of: e.message))).font(.subheadline).foregroundStyle(.secondary)
                        .lineLimit(2).multilineTextAlignment(.leading)
                }
            }
            .padding(.horizontal, Space.m).padding(.vertical, Space.s)
            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            .background(rowFill(e))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .hoverTarget()
        .overlay(alignment: .bottom) { if e.id != posts.entries.last?.id || posts.next != nil { Divider().padding(.leading, Space.m) } }
        .accessibilityLabel("\(e.message.author?.name ?? "Someone") in \(e.threadTitle), \(Fmt.ago(e.message.createdAt)): \(Replies.quoteText(Replies.quote(of: e.message)))")
        .accessibilityHint("Opens the post in its thread")
        .accessibilityIdentifier("task-post-\(e.id)")
    }

    private func rowFill(_ e: TaskPosts.Entry) -> Color {
        #if os(macOS)
        keys && selected == e.id ? Tone.new.opacity(0.12) : .clear
        #else
        .clear
        #endif
    }

    private var more: some View {
        Button { Task { await load(more: true) } } label: {
            HStack(spacing: Space.s) {
                if posts.loading { MarkLoader().controlSize(.small) }
                Text("Show more").font(.subheadline.weight(.semibold)).foregroundStyle(Tone.new)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, Space.m).frame(minHeight: 40)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .hoverTarget()
        .disabled(posts.loading)
        .accessibilityIdentifier("task-posts-more")
    }

    /// Its post in its thread, marked, as a link to it opens it.
    private func open(_ e: TaskPosts.Entry) {
        model.engagements.note(.thread(e.thread), .list)
        #if os(macOS)
        nav?.go(fromCard: e.jump)
        #else
        closeSheet?()
        model.show(e.jump)
        #endif
    }

    private func load(more: Bool = false) async {
        guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return }
        await posts.load(BoardV1(api), item: item.id, ws: ws, more: more)
    }

    #if os(macOS)
    /// ↑↓ or J/K pick a post, Return or L opens it; past the last, the next page comes in.
    private func key(_ press: KeyPress) -> KeyPress.Result {
        guard press.modifiers.isDisjoint(with: [.command, .option, .control, .shift]) else { return .ignored }
        let ids = posts.entries.map(\.id)
        switch press.key {
        case .downArrow, "j":
            if selected == ids.last, posts.next != nil { Task { await load(more: true) }; return .handled }
            selected = PostKeys.step(ids, from: selected, by: 1)
        case .upArrow, "k":
            selected = selected == nil ? ids.first : PostKeys.step(ids, from: selected, by: -1)
        case .return, "l":
            guard let e = posts.entries.first(where: { $0.id == selected }) ?? posts.entries.first else { return .ignored }
            open(e)
        default:
            return .ignored
        }
        return .handled
    }
    #endif
}

private extension View {
    /// a card on the theme's sky
    func card() -> some View {
        background(LookSurface(), in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: Radius.card, style: .continuous).strokeBorder(LookEdge()))
    }
}
