import SwiftUI

// ⌘K, Slack's switcher: type part of a channel, thread, person or action, or a task's ref; ↑↓ pick, Return goes,
// Esc closes. Channels, people and actions are matched here; tasks and threads come from the board's search, a task
// opening its card and a thread at its matching post, narrowed by the filter chips under the field (Support/Search.swift).
// A ref typed whole (AGC-16) puts its task first of all (loupe, thread 9495 [16850]).
// ⌘/ (or ? in a list) shows every key.

struct JumpItem: Identifiable, Hashable {
    enum Target: Hashable {
        case inbox
        case channel(Int)
        case thread(Int, channel: Int?, focus: Int?)
        case task(PostTask)
        case profile(String)
        case action(JumpAction)
        case search(String)
        /// a board object with its own address (MB-660): a project's board, a machine
        case link(URL)
    }
    /// A matching post's words, under a thread from the search.
    struct Excerpt: Hashable {
        let who: String
        let body: String
        let words: [String]
    }
    let id: String
    let title: String
    var detail = ""
    var icon = "number"
    var member: Member? = nil
    var excerpt: Excerpt? = nil
    /// a task from the search: drawn as its chip says it (its state's dot, its ref, its state)
    var task: PostTask? = nil
    let target: Target
}

enum JumpAction: String, CaseIterable, Hashable {
    case newThread = "New Thread"
    case newDM = "New Direct Message"
    case newChannel = "New Channel"
    case search = "Search the Board"
    case keys = "Keyboard Shortcuts"
    case refresh = "Refresh"

    var icon: String {
        switch self {
        case .newThread: "square.and.pencil"
        case .newDM: "bubble.left.and.bubble.right"
        case .newChannel: "number"
        case .search: "magnifyingglass"
        case .keys: "keyboard"
        case .refresh: "arrow.clockwise"
        }
    }

    /// its keys as they are now (yours, Keys.swift)
    var keys: String {
        let id = switch self {
        case .newThread: "new.thread"
        case .newDM: "new.dm"
        case .newChannel: "new.channel"
        case .search: "go.search"
        case .keys: "view.shortcuts"
        case .refresh: "view.refresh"
        }
        return Keys.shared.symbols(id)
    }
}

enum Jump {
    /// How well `text` matches what's typed: the start of it, then the start of a word, then
    /// anywhere in it. Nil when it doesn't.
    static func score(_ text: String, _ query: String) -> Int? {
        let t = text.lowercased(), q = query.lowercased()
        if q.isEmpty { return 0 }
        if t.hasPrefix(q) { return 3 }
        if t.split(whereSeparator: { !$0.isLetter && !$0.isNumber }).contains(where: { $0.hasPrefix(q) }) { return 2 }
        return t.contains(q) ? 1 : nil
    }

    private static let threadNumber = try! NSRegularExpression(pattern: #"^\s*(?:thread\s*|#)?(\d+)\s*$"#,
                                                               options: .caseInsensitive)

    /// What the Mac has already, for what's typed: a thread number, channels and DMs, people and
    /// actions, best match first. With nothing typed: the inbox, then channels with something new.
    static func local(_ query: String, channels: [Channel], members: [Member], me: Int?) -> [JumpItem] {
        let q = query.trimmingCharacters(in: .whitespaces)
        if q.isEmpty {
            let fresh = channels.filter { $0.unread > 0 }.sorted { $0.activity > $1.activity }
            let rest = channels.filter { $0.unread == 0 }.sorted { $0.activity > $1.activity }
            return [JumpItem(id: "inbox", title: "Inbox", detail: "Mentions, DMs and replies", icon: "tray", target: .inbox)]
                + (fresh + rest).prefix(9).map { channel($0, me: me) }
        }
        var out: [(Int, JumpItem)] = []
        let ns = q as NSString
        if let m = threadNumber.firstMatch(in: q, range: NSRange(location: 0, length: ns.length)),
           let n = Int(ns.substring(with: m.range(at: 1))) {
            out.append((9, JumpItem(id: "thread-\(n)", title: "Thread \(n)", detail: "Open it", icon: "text.bubble",
                                    target: .thread(n, channel: nil, focus: nil))))
        }
        if let s = score("Inbox", q), s >= 2 {
            out.append((s, JumpItem(id: "inbox", title: "Inbox", detail: "Mentions, DMs and replies", icon: "tray", target: .inbox)))
        }
        for c in channels {
            if let s = score(c.isDM ? c.title : (c.name ?? c.title), q) { out.append((s, channel(c, me: me))) }
        }
        let dmWith = Dictionary(channels.filter { $0.isDM && ($0.members?.count ?? 0) <= 2 }.compactMap { c in
            c.members?.first { $0.id != me }.map { ($0.id, c.id) }
        }, uniquingKeysWith: { a, _ in a })
        for m in members where m.id != me && !m.isSession && dmWith[m.id] == nil {
            if let s = [score(m.name, q), score(m.handle, q)].compactMap({ $0 }).max() {
                out.append((s, JumpItem(id: "member-\(m.handle)", title: m.name, detail: "@\(m.handle) · \(m.isRobot ? "robot" : "profile")",
                                        member: m, target: .profile(m.handle))))
            }
        }
        for a in JumpAction.allCases {        // by the start of a word only: "board" isn't Keyboard Shortcuts
            if let s = score(a.rawValue, q), s >= 2 {
                out.append((s - 1, JumpItem(id: "action-\(a)", title: a.rawValue, detail: a.keys, icon: a.icon,
                                            target: .action(a))))
            }
        }
        return out.enumerated().sorted { ($0.element.0, -$0.offset) > ($1.element.0, -$1.offset) }
            .map(\.element.1).prefix(8).map { $0 }
    }

    /// The projects and machines whose names match what's typed (MB-660: Jump To found none of them), each opening as
    /// its link does, with its state.
    @MainActor
    static func objects(_ query: String, model: AppModel) -> [JumpItem] {
        let q = query.trimmingCharacters(in: .whitespaces)
        guard !q.isEmpty else { return [] }
        var out: [(Int, JumpItem)] = []
        for p in model.connectedProjects.list {
            if let s = [score(p.name, q), score(p.key, q)].compactMap({ $0 }).max() {
                out.append((s, JumpItem(id: "project-\(p.key)", title: p.name, detail: "\(p.key) · project", icon: "folder",
                                        target: .link(Ref.project(p.key)))))
            }
        }
        for m in model.machines {
            if let s = score(m.machine, q) {
                let look = model.look(machine: m.machine)
                out.append((s, JumpItem(id: "machine-\(MachineNames.shared.name(m.machine))", title: m.machine,
                                        detail: ["machine", look.says ? look.state : nil].compactMap { $0 }.joined(separator: " · "),
                                        icon: "desktopcomputer", target: .link(Ref.machine(m.machine)))))
            }
        }
        return out.enumerated().sorted { ($0.element.0, -$0.offset) > ($1.element.0, -$1.offset) }.map(\.element.1).prefix(4).map { $0 }
    }

    /// The board's search for what's typed: the tasks that matched, in core's order, each opening its card, then the
    /// threads, best first, each with the words of its best post and opening there.
    static func remote(_ results: SearchResults, query: String, channels: [Channel], me: Int?) -> [JumpItem] {
        func board(_ id: Int) -> String { channels.first { $0.id == id }?.title ?? "" }
        let words = BoardSearch.words(query)
        let tasks = (results.tasks ?? []).map { t in
            JumpItem(id: "task-\(t.id)", title: t.title, detail: t.state, icon: "checklist", task: t, target: .task(t))
        }
        return tasks + BoardSearch.hits(results).prefix(8).map { hit in
            let matches = hit.matches > 1 ? " · \(hit.matches) posts" : ""
            return JumpItem(id: "thread-\(hit.thread)", title: hit.title, detail: "\(board(hit.channelId)) · thread \(hit.thread)\(matches)",
                            icon: "text.bubble", member: hit.post?.author,
                            excerpt: hit.post.map { p in
                                JumpItem.Excerpt(who: p.author?.id == me ? "You" : p.author?.name ?? "Someone", body: p.body, words: words)
                            },
                            target: .thread(hit.thread, channel: hit.channelId, focus: hit.focus))
        }
    }

    /// What the sheet lists: what the Mac has, then the board's tasks and threads as search has them; a task whose ref is
    /// what's typed, whole (AGC-16, any case), comes first of all (loupe, thread 9495 [16850]).
    static func merged(_ local: [JumpItem], _ remote: [JumpItem], query: String) -> [JumpItem] {
        let seen = Set(local.map(\.id))
        let found = remote.filter { !seen.contains($0.id) }
        let typed = query.trimmingCharacters(in: .whitespaces)
        let named = found.filter { $0.task?.ref?.caseInsensitiveCompare(typed) == .orderedSame }
        return named + local + found.filter { !named.contains($0) }
    }

    /// The last row while searching: every result, files too, in the sidebar's search (⌘F).
    static func everything(_ query: String) -> JumpItem {
        JumpItem(id: "search-all", title: "Every result for “\(query.trimmingCharacters(in: .whitespaces))”",
                 detail: "Tasks, threads and files", icon: "magnifyingglass", target: .search(query))
    }

    private static func channel(_ c: Channel, me: Int?) -> JumpItem {
        let other = c.members?.first { $0.id != me } ?? c.members?.first
        let news = c.mentions > 0 ? "@\(c.mentions) · " : c.unread > 0 ? "\(c.unread) new · " : ""
        return JumpItem(id: "channel-\(c.id)", title: c.isDM ? c.title : (c.name ?? c.title),
                        detail: news + (c.isDM ? "Direct message" : c.threadCount.map { TodayText.count($0, "thread") } ?? "Channel"),
                        icon: "number", member: c.isDM ? other : nil, target: .channel(c.id))
    }
}

struct JumpSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""
    @State private var remote: [JumpItem] = []
    @State private var highlighted = 0
    @FocusState private var focused: Bool

    private var items: [JumpItem] {
        // with a filter it's a search: the board's results only
        let local = BoardSearch.filters(query).isEmpty
            ? Jump.local(query, channels: model.channels, members: model.members, me: model.me?.id) + Jump.objects(query, model: model) : []
        return Jump.merged(local, remote, query: query) + (Self.searchable(query) ? [Jump.everything(query)] : [])
    }

    /// Enough to ask the board: two letters, or a filter.
    private static func searchable(_ query: String) -> Bool {
        let q = query.trimmingCharacters(in: .whitespaces)
        return q.count >= 2 || !BoardSearch.filters(q).isEmpty
    }

    var body: some View {
        let items = items
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Image(systemName: "magnifyingglass").font(.title3).foregroundStyle(.secondary)
                TextField("Jump to a task, thread, channel, person or action", text: $query)
                    .textFieldStyle(.plain).font(.title3)
                    .focused($focused)
                    .onSubmit {                       // the rows as they are now, the board's answer in, not as last drawn
                        let items = self.items
                        if items.indices.contains(highlighted) { open(items[highlighted]) }
                    }
                    .onKeyPress(.downArrow) { move(1, in: items) }
                    .onKeyPress(.upArrow) { move(-1, in: items) }
                    .onKeyPress(.escape) { dismiss(); return .handled }
            }
            .padding(14)
            SearchChips(query: $query, members: model.members, channels: model.channels, me: model.me, inset: 14)
                .padding(.top, -6).padding(.bottom, Space.s)
            Divider()
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(spacing: 2) {
                        ForEach(Array(items.enumerated()), id: \.element.id) { i, item in
                            JumpRow(item: item, on: i == highlighted).id(item.id)
                                .contentShape(Rectangle())
                                .onTapGesture { open(item) }
                                .clickable()
                        }
                    }
                    .padding(6)
                }
                .onChange(of: highlighted) { _, i in if items.indices.contains(i) { proxy.scrollTo(items[i].id) } }
            }
            .frame(height: 420)
            .overlay {
                if items.isEmpty { Text("Nothing matches “\(query)”").foregroundStyle(.secondary) }
            }
            Divider()
            HStack(spacing: 14) {
                Text("↑↓ move")
                Text("↵ open")
                Text("esc close")
                Spacer()
                Text("⌘/ every key")
            }
            .font(.caption).foregroundStyle(.secondary)
            .padding(.horizontal, 14).padding(.vertical, 8)
        }
        .frame(width: 620)
        .onAppear { focused = true }
        .onChange(of: query) { _, _ in highlighted = 0; focused = true }
        .task(id: query.trimmingCharacters(in: .whitespaces)) {
            let q = query.trimmingCharacters(in: .whitespaces)
            guard Self.searchable(q), let api = model.api else { remote = []; return }
            try? await Task.sleep(for: .milliseconds(200))       // wait for typing to pause
            guard !Task.isCancelled, let results = try? await api.search(q), !Task.isCancelled else { return }
            remote = Jump.remote(results, query: q, channels: model.channels, me: model.me?.id)
        }
    }

    private func move(_ step: Int, in items: [JumpItem]) -> KeyPress.Result {
        guard !items.isEmpty else { return .ignored }
        highlighted = min(max(highlighted + step, 0), items.count - 1)
        return .handled
    }

    private func open(_ item: JumpItem) {
        dismiss()
        switch item.target {
        case .inbox:
            nav.openList(.inbox)                        // its panel (James, thread 5179 [12954])
        case .channel(let id):
            nav.open(.channel(id))
        case .thread(let id, let channel, let focus):
            if let channel { nav.sidebar = .channel(channel) }
            model.engagements.note(.thread(id), .search, query: query)     // found by its words
            nav.show(thread: id, focus: focus)
            nav.replyFocus = focus == nil            // a thread you jumped to: you're there to reply
        case .task(let task):                        // its card over the thread, as a tapped ref (pointman://item/AGC-16)
            model.engagements.note(task.route, .search, query: query)
            DispatchQueue.main.async {                // once this sheet has gone, as the actions are
                if nav.detailPath.last != task.route { nav.open(task.route) }
            }
        case .profile(let handle):
            nav.detailPath.append(.profile(handle))
        case .search(let query):
            nav.search = query
        case .link(let url):                         // once this sheet has gone, as a link to it opens (MB-660)
            DispatchQueue.main.async { _ = nav.handle(url, links: (model.config ?? AppConfig()).linksOpen) }
        case .action(let action):
            DispatchQueue.main.async {                // once this sheet has gone
                switch action {
                case .newThread: NotificationCenter.default.post(name: .newThread, object: nil)
                case .newDM: NotificationCenter.default.post(name: .newDM, object: nil)
                case .newChannel: NotificationCenter.default.post(name: .newChannel, object: nil)
                case .search: NotificationCenter.default.post(name: .focusSearch, object: nil)
                case .keys: NotificationCenter.default.post(name: .keyMap, object: nil)
                case .refresh: NotificationCenter.default.post(name: .refresh, object: nil)
                }
            }
        }
    }
}

/// One result: a face or an icon, what it is, where; the highlighted one is filled, with ↵. Filled in the theme's
/// accent with its ink throughout: on the system accent a sheet gets (graphite here), Night's near-black ink title was
/// dark on grey, with the rest in white.
struct JumpRow: View {
    let item: JumpItem
    let on: Bool

    var body: some View {
        HStack(spacing: 10) {
            if let m = item.member {
                Avatar(member: m, size: 24)
            } else if let column = item.task.flatMap({ ProjectColumn(rawValue: $0.category) }) {
                ColumnDot(column: column, size: 10).frame(width: 24, height: 24)
            } else {
                Image(systemName: item.icon).font(.system(size: 13, weight: .medium))
                    .foregroundStyle(on ? Tone.ink : .secondary).frame(width: 24, height: 24)
            }
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 10) {
                    if let task = item.task {                 // its ref first, as its chip says it (MB-527)
                        (Text(task.ref ?? "Task").fontWeight(.semibold).monospacedDigit() + Text("  ") + Text(item.title)).lineLimit(1)
                    } else {
                        Text(item.title).lineLimit(1)
                    }
                    Text(item.detail).font(.callout).foregroundStyle(on ? Tone.ink.opacity(0.8) : .secondary).lineLimit(1)
                }
                if let e = item.excerpt {
                    (Text(e.who + ": ") + Text(BoardSearch.snippet(e.body, words: e.words, matchColor: on ? nil : .primary)))
                        .font(.callout).foregroundStyle(on ? Tone.ink.opacity(0.85) : .secondary).lineLimit(1)
                }
            }
            Spacer(minLength: 8)
            if on { Text("↵").font(.callout.weight(.semibold)).foregroundStyle(Tone.ink.opacity(0.8)) }
        }
        .foregroundStyle(on ? Tone.ink : .primary)
        .padding(.horizontal, 10).padding(.vertical, 7)
        .background(on ? Tone.new : .clear, in: RoundedRectangle(cornerRadius: 7))
    }
}

/// Every key in the app, grouped (⌘/, or ? in a list): yours as they are now (Keys.swift), and the few
/// that aren't yours to change (writing, the list's own ↑↓).
struct KeyMapSheet: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openSettings) private var openSettings
    /// what the window leaves it: at 1240 × 860 it was wider than a narrow window, and at 150% cut off on both sides,
    /// its Done out of sight, so it takes what's there, in 4, 3 or 2 columns
    var room = CGSize(width: 1240, height: 860)

    private var width: CGFloat { min(1240, max(600, room.width)) }
    private var count: Int { width >= 1180 ? 4 : width >= 900 ? 3 : 2 }

    /// the keys that aren't actions of keys.toml's, by the group they go with
    static let fixed: [String: [Keys.Line]] = [
        "sidebar": [Keys.Line(id: "sidebar.arrows", keys: ["↑↓"], what: "Move through it")],
        "list": [Keys.Line(id: "list.arrows", keys: ["↑↓"], what: "Move through the threads")],
        "post": [Keys.Line(id: "post.tab", keys: ["⇧⇥"], what: "From the reply box: select the newest post")],
    ]
    static let writing: [Keys.Line] = [
        Keys.Line(id: "send", keys: ["↩"], what: "Send"), Keys.Line(id: "newline", keys: ["⌥↩", "⇧↩"], what: "New line"),
        Keys.Line(id: "mention", keys: ["@"], what: "Mention someone: ↑↓ to pick, ⇥ or ↩ to take"),
        Keys.Line(id: "edit", keys: ["↑"], what: "In an empty box: edit your last post"),
        Keys.Line(id: "back", keys: ["⎋"], what: "Back to the list; the draft stays"),
    ]

    /// Each group's lines, in keys.toml's order, with Writing after the posts' keys.
    static func groups(_ keys: Keys = .shared) -> [(String, [Keys.Line])] {
        var out: [(String, [Keys.Line])] = []
        for group in keys.groups() {
            let id = group.actions[0].group
            var lines = (fixed[id] ?? []) + keys.lines(id)
            if let i = lines.firstIndex(where: { $0.id == "post.react" }) {     // its number picks the reaction
                lines[i] = Keys.Line(id: lines[i].id, keys: lines[i].keys, what: "\(lines[i].what), then 1–6")
            }
            if !lines.isEmpty { out.append((group.name, lines)) }
            if id == "post" { out.append(("Writing", writing)) }
        }
        return out
    }

    /// The groups in `count` columns of about the same length, in order.
    static func columns(_ groups: [(String, [Keys.Line])], _ count: Int) -> [[(String, [Keys.Line])]] {
        let total = groups.reduce(0) { $0 + $1.1.count + 2 }
        var out: [[(String, [Keys.Line])]] = [[]], rows = 0
        for g in groups {
            if rows >= (total + count - 1) / count * out.count, out.count < count { out.append([]) }
            out[out.count - 1].append(g)
            rows += g.1.count + 2
        }
        return out
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text("Keyboard shortcuts").font(.title2.bold())
                Spacer()
                Button("Done") { dismiss() }.keyboardShortcut(.cancelAction)
            }
            ScrollView {
                HStack(alignment: .top, spacing: 28) {
                    ForEach(Array(Self.columns(Self.groups(), count).enumerated()), id: \.offset) { _, groups in column(groups) }
                }
            }
            HStack {
                Text("Every one of these is yours to change, in Settings › Keys.").font(.callout).foregroundStyle(.secondary)
                Spacer()
                Button("Change Keys…") {
                    dismiss()
                    SettingsNav.shared.page = .keys
                    openSettings()
                    DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) {     // once Settings is open
                        NotificationCenter.default.post(name: .settingsKeys, object: nil)
                    }
                }
                .keyboardShortcut(.defaultAction)
            }
        }
        .padding(22)
        .frame(width: width)
        .frame(maxHeight: min(860, max(360, room.height)))
    }

    private func column(_ groups: [(String, [Keys.Line])]) -> some View {
        VStack(alignment: .leading, spacing: 16) {
            ForEach(groups, id: \.0) { title, lines in
                VStack(alignment: .leading, spacing: 6) {
                    Text(title).font(.headline)
                    ForEach(lines) { line in
                        HStack(alignment: .firstTextBaseline, spacing: 10) {
                            // each way of pressing it a cap, side by side while they fit, else one under another
                            ViewThatFits(in: .horizontal) {
                                HStack(spacing: 4) { caps(line.keys) }
                                VStack(alignment: .leading, spacing: 3) { caps(line.keys) }
                            }
                            .frame(width: 118, alignment: .leading)
                            Text(line.what).font(.callout).foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func caps(_ keys: [String]) -> some View {
        ForEach(keys, id: \.self) { key in
            Text(key).font(.callout.monospaced().weight(.semibold))
                .padding(.horizontal, 6).padding(.vertical, 2)
                .background(Color.secondary.opacity(0.14), in: RoundedRectangle(cornerRadius: 5))
                .fixedSize()
        }
    }
}
