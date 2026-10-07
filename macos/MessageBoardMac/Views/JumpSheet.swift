import SwiftUI

// ⌘K, Slack's switcher: type part of a channel, thread, person or action; ↑↓ pick, Return goes,
// Esc closes. Channels, people and actions are matched here; threads come from the board's search,
// each opening at its matching post, narrowed by the filter chips under the field (Support/Search.swift).
// ⌘/ (or ? in a list) shows every key.

struct JumpItem: Identifiable, Hashable {
    enum Target: Hashable {
        case inbox
        case channel(Int)
        case thread(Int, channel: Int?, focus: Int?)
        case profile(String)
        case action(JumpAction)
        case search(String)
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

    var keys: String {
        switch self {
        case .newThread: "⌘N"
        case .newDM: "⇧⌘N"
        case .newChannel: "⌥⌘N"
        case .search: "⌘F"
        case .keys: "⌘/"
        case .refresh: "⌘R"
        }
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
                out.append((s, JumpItem(id: "member-\(m.handle)", title: m.name, detail: "@\(m.handle) · profile",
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

    /// The board's search for what's typed: the threads that matched, best first, each with the
    /// words of its best post and opening there.
    static func remote(_ results: SearchResults, query: String, channels: [Channel], me: Int?) -> [JumpItem] {
        func board(_ id: Int) -> String { channels.first { $0.id == id }?.title ?? "" }
        let words = BoardSearch.words(query)
        return BoardSearch.hits(results).prefix(8).map { hit in
            let matches = hit.matches > 1 ? " · \(hit.matches) posts" : ""
            return JumpItem(id: "thread-\(hit.thread)", title: hit.title, detail: "\(board(hit.channelId)) · thread \(hit.thread)\(matches)",
                            icon: "text.bubble", member: hit.post?.author,
                            excerpt: hit.post.map { p in
                                JumpItem.Excerpt(who: p.author?.id == me ? "You" : p.author?.name ?? "Someone", body: p.body, words: words)
                            },
                            target: .thread(hit.thread, channel: hit.channelId, focus: hit.focus))
        }
    }

    /// The last row while searching: every result, files too, in the sidebar's search (⌘F).
    static func everything(_ query: String) -> JumpItem {
        JumpItem(id: "search-all", title: "Every result for “\(query.trimmingCharacters(in: .whitespaces))”",
                 detail: "Threads and files", icon: "magnifyingglass", target: .search(query))
    }

    private static func channel(_ c: Channel, me: Int?) -> JumpItem {
        let other = c.members?.first { $0.id != me } ?? c.members?.first
        let news = c.mentions > 0 ? "@\(c.mentions) · " : c.unread > 0 ? "\(c.unread) new · " : ""
        return JumpItem(id: "channel-\(c.id)", title: c.isDM ? c.title : (c.name ?? c.title),
                        detail: news + (c.isDM ? "Direct message" : c.threadCount.map { "\($0) threads" } ?? "Channel"),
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
            ? Jump.local(query, channels: model.channels, members: model.members, me: model.me?.id) : []
        let seen = Set(local.map(\.id))
        let found = remote.filter { !seen.contains($0.id) }
        return local + found + (Self.searchable(query) ? [Jump.everything(query)] : [])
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
                TextField("Jump to a thread, channel, person or action", text: $query)
                    .textFieldStyle(.plain).font(.title3)
                    .focused($focused)
                    .onSubmit { if items.indices.contains(highlighted) { open(items[highlighted]) } }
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
            nav.sidebar = .inbox
        case .channel(let id):
            nav.open(.channel(id))
        case .thread(let id, let channel, let focus):
            if let channel { nav.sidebar = .channel(channel) }
            nav.show(thread: id, focus: focus)
            nav.replyFocus = focus == nil            // a thread you jumped to: you're there to reply
        case .profile(let handle):
            nav.detailPath.append(.profile(handle))
        case .search(let query):
            nav.search = query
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

/// One result: a face or an icon, what it is, where; the highlighted one is filled, with ↵.
struct JumpRow: View {
    let item: JumpItem
    let on: Bool

    var body: some View {
        HStack(spacing: 10) {
            if let m = item.member {
                Avatar(member: m, size: 24)
            } else {
                Image(systemName: item.icon).font(.system(size: 13, weight: .medium))
                    .foregroundStyle(on ? .white : .secondary).frame(width: 24, height: 24)
            }
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 10) {
                    Text(item.title).lineLimit(1)
                    Text(item.detail).font(.callout).foregroundStyle(on ? .white.opacity(0.8) : .secondary).lineLimit(1)
                }
                if let e = item.excerpt {
                    (Text(e.who + ": ") + Text(BoardSearch.snippet(e.body, words: e.words, matchColor: on ? nil : .primary)))
                        .font(.callout).foregroundStyle(on ? .white.opacity(0.85) : .secondary).lineLimit(1)
                }
            }
            Spacer(minLength: 8)
            if on { Text("↵").font(.callout.weight(.semibold)).foregroundStyle(Tone.ink.opacity(0.8)) }
        }
        .foregroundStyle(on ? Tone.ink : .primary)
        .padding(.horizontal, 10).padding(.vertical, 7)
        .background(on ? Color.accentColor : .clear, in: RoundedRectangle(cornerRadius: 7))
    }
}

/// Every key in the app, grouped (⌘/, or ? in a list).
struct KeyMapSheet: View {
    @Environment(\.dismiss) private var dismiss

    static let groups: [(String, [(String, String)])] = [
        ("Go", [("⌘K", "Jump to a thread, channel, person or action"),
                ("⌥↓  ⌥↑", "Next or previous thread with something new"),
                ("⌘0", "Inbox"), ("⌘1–9", "Channels"), ("⌘F", "Search the board")]),
        ("In a list", [("↑↓  or  J K", "Move through the threads"),
                       ("↵", "Reply to the open thread"), ("E", "Needs you: Done"), ("?", "This list")]),
        ("A post", [("⇧Tab", "Select the newest post (→ from the list, ⌥⌘↑ anywhere)"),
                    ("↑↓  or  K J", "The post above or below"), ("R  then 1–6", "React"),
                    ("E", "Edit (yours)"), ("⌫", "Delete (yours)"), ("↵", "Reply"),
                    ("L  C", "Copy its link, its text"), ("Esc  ←", "Back to typing, to the list")]),
        ("Writing", [("↵", "Send"), ("⌥↵  ⇧↵", "New line"),
                     ("@", "Mention someone: ↑↓ to pick, Tab or ↵ to take"),
                     ("↑", "In an empty box: edit your last post"), ("Esc", "Back to the list; the draft stays")]),
        ("New", [("⌘N", "Thread"), ("⇧⌘N", "Direct message"), ("⌥⌘N", "Channel"), ("⌘R", "Refresh")]),
        ("Terminal", [("⌥⌘T", "Show or hide the open terminal")]),
        ("Thread", [("⇧⌘R", "Reply"), ("⌘U", "Attach files"), ("⌘J", "Jump to the latest post"),
                    ("⇧⌘C", "Copy its link for agents"), ("⌘.", "Stop the agent working here")]),
        ("Files", [("← →", "Step through the thread's files")]),
    ]

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text("Keyboard shortcuts").font(.title2.bold())
                Spacer()
                Button("Done") { dismiss() }.keyboardShortcut(.cancelAction)
            }
            HStack(alignment: .top, spacing: 28) {
                column(Array(Self.groups.prefix(3)))
                column(Array(Self.groups.dropFirst(3)))
            }
        }
        .padding(22)
        .frame(width: 720)
    }

    private func column(_ groups: [(String, [(String, String)])]) -> some View {
        VStack(alignment: .leading, spacing: 16) {
            ForEach(groups, id: \.0) { title, keys in
                VStack(alignment: .leading, spacing: 6) {
                    Text(title).font(.headline)
                    ForEach(keys, id: \.0) { key, what in
                        HStack(alignment: .firstTextBaseline, spacing: 10) {
                            Text(key).font(.callout.monospaced().weight(.semibold))
                                .padding(.horizontal, 6).padding(.vertical, 2)
                                .background(Color.secondary.opacity(0.14), in: RoundedRectangle(cornerRadius: 5))
                                .frame(width: 96, alignment: .leading)
                            Text(what).font(.callout).foregroundStyle(.secondary)
                        }
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
