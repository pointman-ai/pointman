import PhotosUI
import SwiftUI

// The board is a forum: channels (categories) hold threads; each thread has a title and posts.

// MARK: - categories

struct BoardView: View {
    @Environment(AppModel.self) private var model
    @State private var newChannel = false
    @State private var newDM = false
    @State private var newThread = false
    @State private var query = ""

    private var channels: [Channel] { model.channels.filter { !$0.isDM } }
    private var dms: [Channel] { model.channels.filter(\.isDM) }

    var body: some View {
        List {
            Section("Channels") {
                if channels.isEmpty, let error = model.boardError {     // a row here, not over the list
                    LoadFailedRow(failure: error) { await model.refreshBoard() }
                } else if channels.isEmpty && model.me == nil {
                    LoadingRow()
                }
                ForEach(channels) { c in
                    NavigationLink(value: Route.channel(c.id)) { ChannelRow(channel: c) }
                        .channelReadMenu(c) { ChannelRow.refs(c, me: model.me) }   // MB-623; what it names (MB-660)
                }
            }
            Section {
                ForEach(dms) { c in
                    NavigationLink(value: Route.channel(c.id)) { ChannelRow(channel: c) }
                        .channelReadMenu(c) { ChannelRow.refs(c, me: model.me) }   // MB-623; what it names (MB-660)
                }
                Button { newDM = true } label: { Label("Message someone", systemImage: "square.and.pencil") }
            } header: {
                Text("Direct messages")
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {    // what's here may be out of date
            if !model.channels.isEmpty, let error = model.boardError {
                StaleBanner(failure: error) { await model.refreshBoard() }
            }
        }
        .listStyle(.insetGrouped)
        .lookSky()
        .overlay { BoardSearchView(query: $query) }  // while searching: the results, over the channels
        .navigationTitle("Board")
        .searchable(text: $query, prompt: "Search the board")
        .refreshable { await model.refreshBoard() }
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Menu {
                    Button { newThread = true } label: { Label("New thread", systemImage: "square.and.pencil") }
                    Button { newChannel = true } label: { Label("New channel", systemImage: "number") }
                    Button { newDM = true } label: { Label("New message", systemImage: "person.crop.circle.badge.plus") }
                    Divider()
                    NewPaneMenu()
                } label: { Image(systemName: "plus") }
                .accessibilityIdentifier("board-add")
                .accessibilityLabel("New thread, channel, message or pane")
            }
            ToolbarItem(placement: .topBarTrailing) { SettingsButton() }
        }
        .sheet(isPresented: $newChannel) { NewChannelSheet() }
        .sheet(isPresented: $newDM) { NewDMSheet() }
        .sheet(isPresented: $newThread) { NewThreadSheet(channelId: channels.first?.id) }
        .task { _ = await model.launchAnswer() }        // the board as the launch brought it; events keep it current
    }
}

/// The board's search, while the search field is in use: filter chips, the tasks that matched (a ref typed whole first,
/// each opening its card), then the threads that matched, best first, each opening at its matching post (Mail's search),
/// and files by name.
struct BoardSearchView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.isSearching) private var isSearching
    @Binding var query: String
    @State private var results: SearchResults?
    @State private var shownFor = ""
    @State private var failure: LoadFailure?
    @State private var slow = false

    private var asked: String { query.trimmingCharacters(in: .whitespaces) }

    var body: some View {
        if isSearching || !asked.isEmpty {
            let hits = results.map(BoardSearch.hits) ?? []
            let tasks = results?.tasks ?? []
            let words = BoardSearch.words(shownFor)
            List {
                SearchChips(query: $query, members: model.members, channels: model.channels, me: model.me)
                    .listRowInsets(EdgeInsets()).listRowSeparator(.hidden)
                if asked.isEmpty {
                    Text("Posts, thread titles, files and tasks (a ref like MB-12 finds its task). Narrow it with a chip, or type a filter: from:@name, in:#channel, after:2026-10-01.")
                        .font(.subheadline).foregroundStyle(.secondary)
                        .listRowSeparator(.hidden)
                } else if let failure, results == nil {
                    LoadFailedView(failure: failure) { await search(asked) }
                        .listRowSeparator(.hidden)
                } else {
                    if !tasks.isEmpty {
                        Section {
                            ForEach(tasks, id: \.self) { task in       // in core's order: a ref typed whole, its task first
                                RouteLink(route: task.route, from: .search, query: shownFor) {      // its card, as a tapped ref
                                    SearchTaskRow(task: task, words: words)
                                }
                                .listRowBackground(Color.clear)
                            }
                        } header: {
                            Text(tasks.count == 1 ? "1 task" : "\(tasks.count) tasks")
                        }
                    }
                    if !hits.isEmpty {
                        Section {
                            ForEach(hits, id: \.self) { hit in          // by value: thread 1 and file 1 were one row (as on the Mac)
                                RouteLink(route: .thread(hit.thread, focus: hit.focus), from: .search, query: shownFor) {
                                    SearchHitRow(hit: hit, words: words, channel: channel(hit.channelId), me: model.me)
                                }
                                .listRowBackground(Color.clear)
                                .threadMenu(ThreadMenuRow(hit, known: model.known(hit))) {   // MB-623
                                    SearchHitRow.refs(hit, channel: channel(hit.channelId))   // what it names (MB-660)
                                }
                            }
                        } header: {
                            Text(hits.count == 1 ? "1 thread" : "\(hits.count) threads")
                        }
                    }
                    if let assets = results?.assets, !assets.isEmpty {
                        Section("Files") {
                            ForEach(assets, id: \.self) { a in
                                RouteLink(route: .asset(a.id)) { SearchFileRow(asset: a) }
                                    .listRowBackground(Color.clear)
                            }
                        }
                    }
                }
            }
            .listStyle(.plain)
            .scrollDismissesKeyboard(.immediately)
            .lookSky()
            .overlay {
                if !asked.isEmpty, failure == nil, let results, results.messages.isEmpty, results.assets.isEmpty,
                   (results.tasks ?? []).isEmpty, shownFor == asked {
                    ContentUnavailableView.search(text: BoardSearch.text(asked).isEmpty ? asked : BoardSearch.text(asked))
                } else if !asked.isEmpty, results == nil, failure == nil, slow {
                    LoadingView()
                }
            }
            .safeAreaInset(edge: .top, spacing: 0) {    // results for an earlier query, and why
                if let failure, results != nil, !asked.isEmpty {
                    StaleBanner(failure: failure) { await search(asked) }
                }
            }
            .task(id: asked) {
                guard !asked.isEmpty else { results = nil; failure = nil; shownFor = ""; return }
                try? await Task.sleep(for: .milliseconds(250))      // wait for typing to pause
                guard !Task.isCancelled else { return }
                await search(asked)
            }
        }
    }

    private func search(_ q: String) async {
        guard let api = model.api else { return }
        slow = false
        let progress = Task { try? await Task.sleep(for: .milliseconds(400)); if !Task.isCancelled { slow = true } }
        defer { progress.cancel() }
        do {
            let found = try await api.search(q, limit: 60)
            guard q == asked else { return }
            results = found
            shownFor = q
            failure = nil
        } catch is CancellationError {
        } catch {
            if (error as? URLError)?.code == .cancelled { return }
            failure = LoadFailure(error)
        }
    }

    private func channel(_ id: Int) -> String {
        guard let c = model.channels.first(where: { $0.id == id }) else { return "" }
        return c.isDM ? c.title : "#\(c.name ?? c.title)"
    }
}

/// A file found by its name.
struct SearchFileRow: View {
    let asset: Asset

    var body: some View {
        HStack(spacing: Space.m) {
            RemoteImage(file: asset.latest?.thumb, maxPixel: 160)
                .frame(width: 44, height: 44).clipShape(RoundedRectangle(cornerRadius: Radius.control))
            VStack(alignment: .leading, spacing: 2) {
                Text(asset.title).font(.body).lineLimit(1)
                Text(asset.path).font(.caption).foregroundStyle(.secondary).lineLimit(1)
            }
        }
    }
}

struct ChannelRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dynamicTypeSize) private var typeSize
    let channel: Channel

    var body: some View {
        HStack(spacing: 12) {
            if channel.isDM {
                let other = channel.members?.first { $0.id != model.me?.id } ?? channel.members?.first
                if let other {
                    RefLink(Ref.member(other.handle)) { Avatar(member: other, size: 34) }     // their profile (MB-660)
                        .accessibilityLabel("\(other.name)'s profile")
                } else {
                    Avatar(member: other, size: 34)
                }
            } else {
                Image(systemName: "number")
                    .font(.system(size: 15, weight: .semibold))
                    .frame(width: 34, height: 34)
                    .background(Color.secondary.opacity(0.14), in: RoundedRectangle(cornerRadius: 9))
            }
            VStack(alignment: .leading, spacing: 2) {
                let when = (channel.lastMessage?.createdAt ?? channel.lastMessageAt).map { Fmt.ago($0) }
                HStack {
                    Text(channel.isDM ? channel.title : (channel.name ?? channel.title))
                        .font(.body.weight(channel.unread > 0 ? .semibold : .regular))
                        .lineLimit(typeSize.isAccessibilitySize ? 3 : 1)
                    Spacer()
                    if let when, !typeSize.isAccessibilitySize {
                        Text(when).font(.caption).foregroundStyle(.secondary)
                    }
                }
                if let when, typeSize.isAccessibilitySize {    // the largest sizes: under the name
                    Text(when).font(.caption).foregroundStyle(.secondary)
                }
                HStack(spacing: 6) {
                    Text(subtitle).font(.subheadline).foregroundStyle(.secondary)
                        .lineLimit(typeSize.isAccessibilitySize ? 3 : 1)
                    Spacer(minLength: 0)
                    ChannelBadge(channel: channel)    // its @N opens the mentions (MB-610)
                }
            }
        }
        .padding(.vertical, 2)
    }

    /// What the row names besides the channel it opens (MB-660), for its menu: a DM's person, the latest thread.
    static func refs(_ c: Channel, me: Member?) -> [RefTarget] {
        var out: [RefTarget] = []
        if c.isDM { out += (c.members ?? []).filter { $0.id != me?.id }.map { .member($0.handle, name: $0.name) } }
        if let latest = c.latestThread { out.append(.thread(latest.id, title: latest.title)) }
        return out
    }

    /// "12 threads · Loft lighting", the latest thread, or the channel's topic.
    private var subtitle: String {
        let count = channel.threadCount.map { "\($0) thread\($0 == 1 ? "" : "s")" }
        if let latest = channel.latestThread?.title {
            return [count, latest].compactMap { $0 }.joined(separator: " · ")
        }
        return channel.topic ?? count ?? ""
    }
}

// MARK: - a channel: its threads

struct CategoryView: View {
    @Environment(AppModel.self) private var model
    let channelId: Int
    var focus: Int?

    @State private var channel: Channel?
    @State private var threads: [ForumThread] = []
    @State private var hasMore = false
    @State private var nextPage: String?
    @State private var loaded = false
    @State private var failure: LoadFailure?
    @State private var newThread = false
    @State private var onScreen = false
    /// its archived threads, folded at the bottom (MB-638, Support/ThreadArchive.swift)
    @State private var fold: ArchivedFold

    init(channelId: Int, focus: Int? = nil) {
        self.channelId = channelId
        self.focus = focus
        _fold = State(initialValue: ArchivedFold(channel: channelId))
    }

    var body: some View {
        List {
            if let channel, channel.topic != nil || channel.isDM {
                Section { ChannelHeader(channel: channel).listRowInsets(EdgeInsets()) }
                    .listRowBackground(Color.clear)
            }
            ForEach(ThreadArchiveRows.open(threads, fold: fold, model)) { t in row(t) }   // marked read, archived since
            if hasMore {
                MarkLoader().frame(maxWidth: .infinity).task { await loadMore() }
            }
            let folded = ArchivedLook.current == .fold ? fold.shown(threads, model) : []
            if !folded.isEmpty {                                  // archived: at the bottom, closed until opened (MB-638)
                ArchivedFoldHeader(fold: fold, count: folded.count).listRowBackground(Color.clear)
                if fold.open {
                    ForEach(folded) { t in row(t) }
                    if fold.hasMore {
                        MarkLoader().frame(maxWidth: .infinity).task { if let api = model.api { await fold.loadMore(api) } }
                    }
                }
            }
        }
        .listStyle(.plain)
        .timesScrolling("channel \(channelId)")
        .lookSky()
        .navigationTitle(channel?.title ?? "")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Button { newThread = true } label: { Image(systemName: "square.and.pencil") }
                    .accessibilityIdentifier("new-thread")
                    .accessibilityLabel("New thread")
            }
            ToolbarItem(placement: .topBarTrailing) {
                Menu {
                    Button { Task { await markAllRead() } } label: { Label("Mark all read", systemImage: "checkmark.circle") }
                } label: { Image(systemName: "ellipsis.circle") }
                .accessibilityLabel("Channel options")
            }
        }
        .overlay {
            if loaded && threads.isEmpty {
                ContentUnavailableView {
                    Label("No threads yet", systemImage: "text.bubble")
                } description: {
                    Text("Start one: give it a title, say what it's about, attach photos or videos.")
                } actions: {
                    Button("Start a thread") { newThread = true }.inkButton()
                }
            } else if threads.isEmpty {
                if let failure { LoadFailedView(failure: failure) { await load() } } else if !loaded { LoadingView() }
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            if loaded, let failure { StaleBanner(failure: failure) { await load() } }
        }
        .sheet(isPresented: $newThread) { NewThreadSheet(channelId: channelId) }
        .refreshable { await load() }
        .task {
            Perf.start("channel")
            Requests.shared.clicked("channel \(channelId)")
            if threads.isEmpty, let cached = model.channelCache[channelId] { threads = cached }   // at once
            await load()
        }
        // core's events say when its list changes, at most every 3 s while posts come (as on the Mac), and a
        // gap in them when to load it whole: no timer
        .reload(on: model.channelRevs[channelId]) { if onScreen { await load() } }
        .task(id: model.archives.revs[channelId]) { await loadFold() }  // archived or unarchived, here or anywhere (MB-638)
        .onChange(of: model.gaps) { _, _ in if onScreen { Task { await load(); await loadFold() } } }
        .onAppear { if loaded { Task { await load() } }; onScreen = true }
        .onDisappear { onScreen = false }
    }

    /// A thread's row, above the fold or in it: an archived one dimmed, with its mark (MB-638).
    private func row(_ t: ForumThread) -> some View {
        RouteLink(route: .thread(t.id), from: .list) { ThreadRow(thread: t).opacity(t.archived == nil ? 1 : 0.6) }
            .listRowBackground(model.isOpen(.thread(t.id)) ? Tone.highlight.opacity(Fill.chip)
                               : t.id == focus ? Tone.highlight.opacity(0.08) : Color.clear)
            .threadMenu(ThreadMenuRow(t)) { ThreadRow.refs(t) }   // Mark as Read, …, what it names (MB-660), Copy Link
            .onAppear { if t.id == threads.first?.id { Perf.end("channel", "\(threads.count) threads") } }
    }

    /// The fold's first page again (MB-638): with the list, and when one of its threads is archived or unarchived.
    private func loadFold() async {
        guard ArchivedLook.current == .fold, let api = model.api else { return }
        await fold.load(api)
        model.archives.saw(fold.threads)
    }

    /// The first page again, keeping any older pages already loaded.
    private func load() async {
        guard let api = model.api else { return }
        do {
            // the channel from the board's list, not every channel again to find it (MB-311)
            if let known = model.channels.first(where: { $0.id == channelId }) { channel = known }
            else { channel = try await api.channel(channelId) }
            let p = try await api.threads(in: channelId, archived: ArchivedLook.current.listed)
            model.archives.saw(p.threads)
            let fresh = Set(p.threads.map(\.id))
            let older = threads.filter { !fresh.contains($0.id) && $0.lastPostAt < (p.threads.last?.lastPostAt ?? 0) }
            let merged = p.threads + older
            if merged != threads { threads = merged }
            model.channelCache[channelId] = merged
            model.prefetch(threads: (merged.filter { $0.unread > 0 } + merged.filter { $0.unread == 0 }.prefix(AppModel.prefetchInView))
                .prefix(AppModel.prefetchInView).map { ($0.id, $0.lastPostAt) })      // the unread, then the newest read
            if !loaded { hasMore = p.hasMore; nextPage = p.next }
            loaded = true
            failure = nil
        } catch { failure = LoadFailure(error) }
    }

    private func loadMore() async {
        guard let api = model.api, let after = nextPage else { return }
        if let page = try? await api.threads(in: channelId, after: after, archived: ArchivedLook.current.listed) {
            model.archives.saw(page.threads)
            threads += page.threads.filter { t in !threads.contains { $0.id == t.id } }
            hasMore = page.hasMore
            nextPage = page.next
        } else {
            hasMore = false
        }
    }

    /// Every thread in it read at once, with Undo, as its row's long press on the board (MB-623).
    private func markAllRead() async { model.markRead(.channel(channelId)) }
}

struct ThreadRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dynamicTypeSize) private var typeSize
    let thread: ForumThread

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            if let face {
                RefLink(Ref.member(face.handle)) { Avatar(member: face, size: 34) }     // who wrote that line (MB-660)
                    .accessibilityLabel("\(face.name)'s profile")
            } else {
                Avatar(member: face, size: 34)
            }
            VStack(alignment: .leading, spacing: 3) {
                HStack(alignment: .firstTextBaseline) {
                    Text(thread.title)
                        .font(.headline.weight(thread.unread > 0 ? .semibold : .regular)).tracking(TypeStyle.headline.kern)
                        .lineLimit(typeSize.isAccessibilitySize ? 4 : 2)
                        .neonGlow(.titles, when: thread.unread > 0)   // in a list, only unread ones glow
                    Spacer(minLength: 6)
                    if !typeSize.isAccessibilitySize {
                        Text(Fmt.ago(thread.lastPostAt)).font(.mono(.caption)).foregroundStyle(.secondary)
                    }
                }
                if typeSize.isAccessibilitySize {             // the largest sizes: under the title
                    Text(Fmt.ago(thread.lastPostAt)).font(.mono(.caption)).foregroundStyle(.secondary)
                }
                if let sync = thread.sync {
                    Label("Auto-synced from \(sync.path)", systemImage: "arrow.triangle.2.circlepath")
                        .font(.caption2.weight(.medium)).foregroundStyle(.tint).lineLimit(1)
                        .accessibilityIdentifier("synced-thread")
                }
                if !line.isEmpty {
                    Text(line).font(.subheadline).foregroundStyle(.secondary).lineLimit(2)
                }
                let counts = Group {
                    Text("#\(String(thread.id))").font(.mono(.caption)).accessibilityIdentifier("thread-number").fixedSize()
                    if thread.replyCount > 0 {
                        Label("\(thread.replyCount)", systemImage: "bubble.left").labelStyle(.titleAndIcon).fixedSize()
                            .accessibilityLabel("\(thread.replyCount) repl\(thread.replyCount == 1 ? "y" : "ies")")
                    }
                    if thread.attachmentCount > 0 {
                        Label("\(thread.attachmentCount)", systemImage: "paperclip").fixedSize()
                            .accessibilityLabel("\(thread.attachmentCount) file\(thread.attachmentCount == 1 ? "" : "s")")
                    }
                    if thread.archived != nil { ArchivedMark(compact: true) }   // MB-638
                }
                Group {
                    if typeSize.isAccessibilitySize {         // the largest sizes: whole pieces, wrapping
                        FlowRow(spacing: 10) {
                            counts
                            ThreadBadge(thread: thread)        // its @N opens the mentions (MB-610)
                        }
                    } else {
                        HStack(spacing: 10) {
                            counts
                            Spacer(minLength: 0)
                            ThreadBadge(thread: thread)        // its @N opens the mentions (MB-610)
                        }
                    }
                }
                .font(.caption).foregroundStyle(.secondary)
            }
            if let first = thread.attachments.first, let thumb = first.thumb {
                RefLink(Ref.asset(first.asset.id)) {                                   // the file itself (MB-660)
                    RemoteImage(file: thumb, maxPixel: 240)
                        .frame(width: 54, height: 54)
                        .clipShape(RoundedRectangle(cornerRadius: 8))
                }
                .accessibilityLabel("Open \(first.asset.title)")
            }
        }
        .padding(.vertical, 4)
    }

    /// What the row names besides its thread (MB-660), for its menu: who wrote the latest post (and who started it), that
    /// post, its files, and the tasks, people and links in the line it shows.
    static func refs(_ t: ForumThread) -> [RefTarget] {
        var out: [RefTarget] = []
        if let last = t.lastPost { out.append(.member(last.author, name: last.authorName)) }
        if let author = t.author { out.append(.member(author.handle, name: author.name)) }
        if let post = t.lastPostId, post != t.id {
            out.append(RefTarget("the latest post", Ref.post(post, thread: t.id), symbol: "text.bubble"))
        }
        out += t.attachments.prefix(3).map { RefTarget($0.asset.title, Ref.asset($0.asset.id), symbol: "doc") }
        return out + RefTargets.links(inPost: t.lastPost?.body ?? t.preview)
    }

    /// The latest post ("James: looks good"), else how the thread starts.
    private var line: String {
        if let last = thread.lastPost {
            let who = last.author == model.me?.handle ? "You" : last.authorName
            return "\(who): \(PostLinks.shorten(last.body))"
        }
        return PostLinks.shorten(thread.preview)
    }

    /// The face beside that line is whoever wrote it: the last poster, else who started the thread.
    private var face: Member? {
        guard let last = thread.lastPost else { return thread.author }
        return model.members.first { $0.handle == last.author }
            ?? Member(id: 0, handle: last.author, name: last.authorName, kind: "", description: nil, lastSeen: nil, wake: nil)
    }
}

struct ChannelHeader: View {
    let channel: Channel

    /// "Just James and Scene.", each name a link to their profile (MB-660)
    static func just(_ members: [Member]) -> AttributedString {
        var out = AttributedString("Just ")
        for (i, m) in members.enumerated() {
            if i > 0 { out += AttributedString(" and ") }
            var name = AttributedString(m.name)
            name.link = Ref.member(m.handle)
            out += name
        }
        return out + AttributedString(".")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let topic = channel.topic { Text(topic).font(.subheadline).foregroundStyle(.secondary) }
            if channel.isDM, let members = channel.members {
                Text(Self.just(members)).font(.subheadline).foregroundStyle(.secondary).tint(Tone.new)
            }
        }
        .padding(.horizontal, 16).padding(.vertical, 10)
    }
}

/// A post in a thread with what goes above it: a day divider, the new-posts line, what happened just
/// before it. Drawn again only when what it shows changes: the thread's body runs whenever its scroll
/// state changes (at the newest post, near the top, scrolled), and the actions each row is given are
/// new closures every time, so SwiftUI drew every row on screen again as you scrolled (iothread, thread 7376).
private struct ThreadPostRow: View, Equatable {
    let row: PostEntry
    let happened: [ThreadEvent]
    let newCount: Int
    let highlighted: Bool
    let expanded: Bool
    /// the post a jump landed on (PostJump), and its flash as it lands
    let landed: Bool
    let pulse: Bool
    /// the task the thread is about: its replies about it leave their chip off
    let threadTask: String?
    let onQuote: (Int) -> Void
    let onSide: () -> Void
    let onReply: () -> Void
    let onQuoteInThread: () -> Void
    let onReact: (String) -> Void
    let onEdit: () -> Void
    let onDelete: () -> Void

    /// The actions call back into the thread's own state, which they reach the same way whichever body made them.
    static func == (a: Self, b: Self) -> Bool {
        a.row.message == b.row.message && a.row.newDay == b.row.newDay && a.row.firstUnread == b.row.firstUnread
            && a.row.showHeader == b.row.showHeader && a.newCount == b.newCount && a.highlighted == b.highlighted
            && a.expanded == b.expanded && a.landed == b.landed && a.pulse == b.pulse && a.threadTask == b.threadTask
            && a.happened.map(\.id) == b.happened.map(\.id)
    }

    var body: some View {
        let m = row.message
        VStack(alignment: .leading, spacing: 0) {
            if row.newDay { DayDivider(date: m.date) }
            if row.firstUnread { NewPostsDivider(count: newCount) }
            if !happened.isEmpty { ThreadEventRows(happened: happened) }
            MessageRow(message: m, showHeader: row.showHeader, inThread: true, highlighted: highlighted, expanded: expanded,
                       quote: m.replyQuote, onQuote: onQuote, onSide: onSide, onReply: onReply,
                       onQuoteInThread: m.sideOf == nil ? onQuoteInThread : nil,
                       onReact: onReact, onEdit: onEdit, onDelete: onDelete, threadTask: threadTask)
                .landedMark(landed, pulse: pulse)
        }
    }
}

private struct ThreadEventRows: View {
    let happened: [ThreadEvent]
    var body: some View {
        VStack(alignment: .leading, spacing: 0) { ForEach(happened) { $0.view } }
    }
}

struct DayDivider: View {
    let date: Date
    var body: some View {
        HStack {
            Rectangle().fill(.quaternary).frame(height: 1)
            Text(Fmt.day(date)).font(.caption.weight(.semibold)).foregroundStyle(.secondary).fixedSize()
            Rectangle().fill(.quaternary).frame(height: 1)
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
    }
}

// MARK: - a thread

struct ThreadView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.dynamicTypeSize) private var typeSize
    let threadId: Int
    var focus: Int?
    /// what the thread is about, above its posts in place of its title: an item's task card (thread
    /// 2141). The thread then opens at the top, and its first post (the item's words) isn't repeated.
    var lead: AnyView? = nil
    /// what happened to it, among the posts at their times (the item's moves)
    var events: [ThreadEvent] = []
    var title: String? = nil
    @State private var thread: ForumThread?
    @State private var posts: [Message] = []
    @State private var appeared = false
    /// the Board's tabs are under a pane's card (PaneStackView): a thread there is off screen too
    @Environment(\.underCards) private var underCards
    private var onScreen: Bool { appeared && !underCards }
    @State private var text = ""
    @State private var pending: [PendingUpload] = []
    @State private var failure: LoadFailure?
    @State private var runs: [AgentRun] = []
    @State private var present: [Presence] = []
    /// what's going on here, from core (Support/ThreadStatus.swift)
    @State private var status: [StatusLine] = []
    /// where its posts came from as it opened: cache, prefetched or cold (Perf, MB-199)
    @State private var opening: String?
    @State private var renaming = false
    @State private var newTitle = ""
    /// the Call button's picker (VOICE-16): its tap, and Start a Call… in the ⋯ menu
    @State private var callPicking = false
    @State private var editing: Message?
    @State private var editText = ""
    @State private var deleting: Message?
    /// bumped to put the cursor in the reply box (Reply on a post)
    @State private var replyFocus = 0
    /// Quote in thread: the post the next reply answers, its quote over the box (Support/Replies.swift); and a side
    /// thread pushed in (the iPhone: the iPad opens it in a tile)
    @State private var answer: PostAnswer?
    @State private var sidePushed: SideRef?
    /// a jump here (PostJumps, a quote's tap, the post it opened at): the post and the ask, the post it landed on (marked
    /// until you scroll it away or reply) and its flash, and the last ask whose post wasn't in the main stream
    @State private var landing = JumpLanding()
    @State private var landed: Int?
    @State private var landedAt = Date.distantPast
    @State private var pulse = false
    @State private var lookedFor = 0
    /// the ask that made the mark: only that landing goes with it, not one that has started since
    @State private var landedAsk = 0
    /// opening it (ThreadOpens, James 649 [17099]): the last ask to open it by you, whether where it opened is marked, and
    /// coming back to it (another tab, a screen pushed on it, the panes) the newest post it had read
    @State private var openAsk: ThreadOpen?
    @State private var openMarked = false
    @State private var comeBack: Int?
    /// posts that just arrived (they glow for a moment), whether you're at the newest post, and
    /// a tick per post you send (a light tap)
    @State private var arrived: Set<Int> = []
    @State private var atBottom = true
    @State private var sent = 0
    /// the newest post of core's first answer (nil before it): until you scroll, the end is held while its posts are
    /// drawn, and a post newer than it from someone else lets go (holdsEnd)
    @State private var heldThrough: Int?
    @State private var readUpTo = 0
    /// where you'd read up to when the thread opened: the first post after it, and how many came after
    @State private var firstUnread: Int?
    @State private var newCount = 0
    /// the keyboard is coming up while you're at the newest post: it mustn't cover it
    @State private var keyboardAtBottom = false
    /// a long thread opens on its newest posts (MB-200, ThreadPages.swift): the cursor for the ones
    /// before what's loaded (nil: it starts at the thread's first post), whether they're on their
    /// way, whether you've scrolled near the top of what's loaded, and whether you've scrolled at all
    @State private var earlier: String?
    @State private var loadingEarlier = false
    @State private var nearTop = false
    @State private var scrolled = false
    @State private var scroll = ThreadScroll()
    @State private var position = ScrollPosition(idType: Int.self)
    /// the newest post core gave (not ones sent from here or drawn from events): a new post's reload
    /// asks only for what's after it; and a tick per run change, for one fetch of the runs after a burst
    @State private var loadedThrough: Int?
    @State private var runsChanged = 0
    /// it has been on screen before (onAppear's reload is for coming back to it)
    @State private var appearedBefore = false
    /// the read mark waiting for a burst of posts to pass (markRead)
    @State private var readMark: Task<Void, Never>?
    /// the bottom of the posts is on screen (the visit's read to the end, Support/Engagements.swift)
    @State private var endShown = false

    private var mine: Bool { thread?.author?.id == model.me?.id }
    /// archived (MB-638): it reads as before, but takes no posts, edits, reactions or new title until it's unarchived
    private var archive: ThreadArchive? { thread.flatMap { model.archives.state($0) } }

    var body: some View {
        ScrollViewReader { proxy in
            livePosts
            .environment(\.threadArchived, archive != nil)   // its posts without react, reply or edit (MB-638)
            .scrollDismissesKeyboard(.interactively)        // drag the thread down to put the keyboard away (Messages),
            .simultaneousGesture(TapGesture().onEnded {     // or tap it (WhatsApp)
                UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
            })
            .task(id: landingLoaded) {           // a jump: to its post once it's loaded, centred, then marked
                guard let post = landingLoaded.post else { return }
                let opening = landingLoaded.ask <= 1
                try? await Task.sleep(for: .milliseconds(opening ? 400 : 50))
                if !opening { withAnimation(reduceMotion ? nil : .snappy) { proxy.scrollTo(post, anchor: .center) } }
                for _ in 0..<3 {                 // a lazy stack places far posts by estimate: each pass draws
                    try? await Task.sleep(for: .milliseconds(opening ? 0 : 250))      // the ones around it, and lands nearer
                    proxy.scrollTo(post, anchor: .center)
                    if opening { try? await Task.sleep(for: .milliseconds(250)) }
                }
                if !Task.isCancelled { land(post) }
            }
            .onChange(of: PostJumps.shared.latest) { _, jump in      // a link, Needs you, the inbox: here, at its post
                if let jump, jump.thread == threadId { go(to: jump.inThread) }
            }
            .onChange(of: ThreadOpens.shared.latest) { _, open in    // opened again while it's open (the iPad's list)
                if let open, open.thread == threadId, open.root == nil { reopened(open) }
            }
            .task(id: firstUnread) {             // open where you left off, not at the bottom
                if focus == nil, firstUnread != nil, lead == nil {
                    try? await Task.sleep(for: .milliseconds(400))
                    if let firstUnread { proxy.scrollTo(firstUnread, anchor: .top) }   // its row starts with the new-posts line
                }
            }
            .jumpToLatest(posts: posts, proxy: proxy)
            .onScrollGeometryChange(for: Bool.self) { g in    // at the newest post (as JumpToLatest measures)
                g.contentSize.height + g.contentInsets.bottom - g.visibleRect.maxY < 120
            } action: { _, now in atBottom = now }
            // The keyboard takes room from below without moving the posts, so at the newest post the last
            // ones went behind it (thread 1018): while it comes up, keep the newest in view (Messages).
            .onScrollGeometryChange(for: CGFloat.self) { g in g.contentInsets.bottom } action: { old, new in
                guard keyboardAtBottom, new > old + 1 else { return }
                proxy.scrollTo("bottom", anchor: .bottom)
            }
            .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillShowNotification)) { _ in
                keyboardAtBottom = atBottom                  // before the room it takes reaches the layout
                Task { try? await Task.sleep(for: .seconds(1)); keyboardAtBottom = false }   // it's up by then
            }
            .keepsNewestInViewOnOpen(posts: lead == nil ? posts : [], focus: focus, firstUnread: firstUnread, proxy: proxy)   // a task card opens at its top
            // at the bottom, follow your own post down. Someone else's never moves the view (MB-854, James, thread 649
            // [34401]: "my current scroll position should never change"): it lands below, and Jump to Latest counts it
            .onChange(of: posts.last?.id) { old, _ in
                guard old != nil, atBottom, newestMine else { return }
                withAnimation(reduceMotion ? nil : .snappy) { proxy.scrollTo("bottom", anchor: .bottom) }
            }
            .sensoryFeedback(.impact(weight: .light), trigger: sent)
            .safeAreaInset(edge: .bottom, spacing: 0) {
                VStack(spacing: 0) {
                    let atWork = ThreadStatusSet(status: status, runs: runs)
                    if !atWork.isEmpty {              // agents at work, waiting, late, stuck: one row, or one pill for more
                        ThreadStatusFold(set: atWork, posts: posts, here: threadId) { run in Task { await stop(run) } }
                            .padding(.top, 8)
                            .frame(maxWidth: .infinity)
                            .background(.bar)
                    }
                    if let archive, let thread {               // where the reply box was, until it's unarchived (MB-638)
                        ArchivedBar(thread: threadId, channel: thread.channelId, archive: archive)
                    } else {
                        if answer != nil {
                            AnswerBar(answer: $answer).padding(.horizontal, 12).padding(.top, 8).background(.bar)
                        }
                        Composer(text: $text, pending: $pending, placeholder: lead == nil ? "Reply" : "Comment",
                                 mentions: MentionContext(thread: threadId, channel: thread?.channelId), sending: false,
                                 focusTrigger: replyFocus,
                                 onFocus: { withAnimation(reduceMotion ? nil : .snappy(duration: 0.2)) { StatusPills.shared.fold(threadId) } },
                                 sendsWhileUploading: true) {
                            var queued: UUID?
                            withAnimation(reduceMotion ? nil : .snappy(duration: 0.25)) { queued = send() }
                            guard let id = queued else { return }
                            sent += 1
                            unland()
                            Task {
                                try? await Task.sleep(for: .milliseconds(50))
                                withAnimation { proxy.scrollTo("bottom") }
                                await deliver(id)
                            }
                        }
                    }
                }
            }
        }
        .background { SkyBackground() }
        .navigationTitle(title ?? thread?.title ?? "Thread")
        .navigationBarTitleDisplayMode(.inline)
        .navigationDestination(item: $sidePushed) { ref in SideThreadView(thread: ref.thread, root: ref.root) }
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                // a call here (VOICE-16, CallStart.swift), labelled: Call and its picker, Join, or the call's time; not in an
                // archived one
                if archive == nil || CallButtonState(thread: threadId, calls: model.callPlace) != .start {
                    CallButton(thread: threadId, posts: posts, picking: $callPicking)
                        .labelStyle(.titleAndIcon)
                }
            }
            ToolbarItem(placement: .topBarTrailing) {
                Menu {
                    Button {
                        UIPasteboard.general.string = PostActions.thread(threadId)
                    } label: { Label("Copy link", systemImage: "link") }
                    if archive == nil || model.callPlace?.mine != nil {      // Start a Call…, Join or Leave (VOICE-16)
                        Button { CallToggle.run(thread: threadId, model: model) { callPicking = true } } label: {
                            Label(CallToggle.title(thread: threadId, calls: model.callPlace), systemImage: "phone")
                        }
                    }
                    if mine && lead == nil && archive == nil {     // an item's thread keeps its ref and title
                        Button { newTitle = thread?.title ?? ""; renaming = true } label: {
                            Label("Rename", systemImage: "pencil")
                        }
                    }
                    if let thread, lead == nil {                    // MB-638
                        ArchiveItem(thread: threadId, channel: thread.channelId, archived: archive != nil)
                    }
                    if let sync = thread?.sync {
                        Button(role: .destructive) { Task { await stopSync(sync) } } label: {
                            Label("Stop auto-sync", systemImage: "arrow.triangle.2.circlepath")
                        }
                    }
                } label: { Image(systemName: "ellipsis.circle") }
                .accessibilityLabel("Thread options")
            }
        }
        .overlay {
            if thread == nil {
                if let failure { LoadFailedView(failure: failure) { await load() } } else { LoadingView() }
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {    // posts on screen, but the last refresh failed
            if thread != nil, let failure { StaleBanner(failure: failure) { await load() } }
        }
        .alert("Rename thread", isPresented: $renaming) {
            TextField("Title", text: $newTitle)
            Button("Save") { Task { await rename() } }
            Button("Cancel", role: .cancel) {}
        }
        .sheet(item: $editing) { m in                 // the whole post, every line of it
            EditPostSheet(text: $editText, original: m.body, place: "edit-\(m.id)") { Task { await save(m) } }
        }
        .confirmationDialog("Delete this post?", isPresented: Binding(get: { deleting != nil },
                                                                     set: { if !$0 { deleting = nil } }),
                            titleVisibility: .visible, presenting: deleting) { m in
            Button("Delete", role: .destructive) { Task { await remove(m) } }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("It can't be undone.")
        }
        // what the app has, in the first frame rather than after it (the Mac's MB-309/310): in .task it came a
        // frame late, after the empty thread had drawn, and its timing missed that frame (sprint, thread 6216)
        .onAppear {
            Perf.start("thread"); Requests.shared.clicked("thread \(threadId)"); opening = model.openingFrom(threadId); showCached()
            if landing.ask == 0, let focus { landing = JumpLanding(post: focus, ask: 1) }      // it opened at a post
            if openAsk == nil, focus == nil { openAsk = ThreadOpens.shared.fresh(thread: threadId) ?? pushed }   // you opened it
        }
        .task { await load() }
        .keepsDraft($text, place: "thread-\(threadId)")      // what you were writing, back when you return (649 [2420])
        .keepsDraftFiles($pending, place: "thread-\(threadId)")
        .onChange(of: model.arrived[threadId]) { _, arrived in      // shown at once; the reload fills in the rest
            if let arrived, let merged = LivePosts.merged(posts, with: arrived) {
                show(merged)
                Perf.mark("thread shows post \(merged.last?.id ?? 0) from events")
            }
        }
        .modifier(LiveThreadState(thread: threadId, status: $status, present: $present))
        // back to it (from a post's sheet, a pushed screen): loaded again; its first time, .task loads it
        .onAppear { if appearedBefore { comeBack = readUpTo; Task { await load() } }; appearedBefore = true; appeared = true }
        .onDisappear { appeared = false }
        .onChange(of: underCards) { _, under in if !under && appeared { comeBack = readUpTo; Task { await load() } } }   // back from the panes
        // a visit for the engagement log, read to the end once its newest post from core was on screen; a task's
        // thread is its item's visit (ProjectItemView)
        .readToEnd(endShown && loadedThrough != nil)
        .engagement(lead == nil ? "thr_\(threadId)" : nil, onScreen: !underCards)
        // and no timer: core's events say what changes here, a gap in them when to load it all (livePosts)
    }

    /// The posts kept current from events (MB-200; patchbay, 1018 [3055]): only what happens to them
    /// reloads the thread, and then only what's after its newest; status and faces change in place
    /// (LiveThreadState), and so do edits, reactions and deletions. Only while on screen: loading marks
    /// it read, which a covered thread mustn't do.
    private var livePosts: some View {
        postsScroll
            .onChange(of: model.threadRevs[threadId]) { _, _ in if onScreen { Task { await loadNewer() } } }
            .onChange(of: model.gaps) { _, _ in if onScreen { Task { await load() } } }
            .onChange(of: model.edited[threadId]) { _, now in
                if let changed = ThreadPages.changed(posts, edited: now ?? [], removed: []) { posts = changed }
                if now?.contains(where: { $0.id == threadId }) == true, onScreen { Task { await loadNewer() } }   // a new title?
            }
            .onChange(of: model.removed[threadId]) { _, now in
                if let changed = ThreadPages.changed(posts, edited: [], removed: now ?? []) { withAnimation { posts = changed } }
            }
            .onChange(of: model.sides) { _, sides in        // a root's side-thread line, as side.updated says
                if let changed = Replies.applying(sides, to: posts) { posts = changed }
            }
            .onChange(of: model.runRevs[threadId]) { _, _ in runsChanged += 1 }
            .onChange(of: model.liveRuns[threadId]) { old, new in          // the runs as their events say
                let now = LiveRuns.merged(runs, with: LiveRuns.changed(old, new))
                if now != runs { runs = now }
            }
            // your post came in on the stream before core answered the send: shown once (MB-310)
            .onChange(of: posts.last?.id) { _, _ in model.settleOutbox(threadId, with: posts.suffix(8)) }
            .task(id: runsChanged) {
                guard runsChanged > 0 else { return }
                try? await Task.sleep(for: .seconds(1))
                if !Task.isCancelled, onScreen { await loadRuns() }
            }
    }

    /// Whether the end stays in view as the posts grow (the scroll view's .sizeChanges anchor): your own post newest, or
    /// the thread opening at its end and not scrolled yet with nothing newer from anyone else. Worked out from the posts in
    /// the same update, so a post from someone else lets go before it's laid out, not an update after.
    private var holdsEnd: Bool {
        guard focus == nil, lead == nil else { return false }
        guard let last = posts.last else { return true }
        if newestMine { return atBottom }               // only at the end: up the thread, what's below changing moves nothing
        return firstUnread == nil && !scrolled && last.id <= (heldThrough ?? .max)
    }

    /// The newest post is yours (not before you're known: nil is no one).
    private var newestMine: Bool { model.me != nil && posts.last?.author?.id == model.me?.id }

    /// The post a jump asked for, once it's loaded (it can be further back than the newest page), and the ask.
    private var landingLoaded: JumpLanding {
        guard let post = landing.post, posts.contains(where: { $0.id == post }) else { return JumpLanding(ask: landing.ask) }
        return landing
    }

    /// The posts in their scroll view, with what brings in earlier ones as you near the top (MB-200);
    /// `body` adds what scrolls it and keeps it current (apart, so it type-checks in time).
    private var postsScroll: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 0) {
                if let lead {
                    lead
                } else if let thread {
                    header(thread)
                }
                if earlier != nil {
                    EarlierPostsRow(loading: loadingEarlier) { scrolled = true; Task { await loadEarlier() } }
                }
                let shown = shownPosts
                let placed = ThreadEvent.place(events, among: shown)
                // one view per post, dividers inside it (PostEntry): a lazy stack otherwise walks the whole thread
                ForEach(PostEntry.rows(shown, firstUnread: firstUnread)) { row in
                    postRow(row, after: placed.before[row.id] ?? [])
                }
                if !placed.after.isEmpty { eventRows(placed.after) }
                ForEach((model.outbox[threadId] ?? []).filter { Replies.inMainStream($0.answer) }) { post in
                    OutgoingRow(post: post, me: model.me,
                                onRetry: { Task { await deliver(post.id) } },
                                onEdit: { edit(post) },
                                onDelete: { model.discard(post.id, in: threadId) })
                        .transition(reduceMotion ? .opacity : .move(edge: .bottom).combined(with: .opacity))
                }
                Color.clear.frame(height: 9).id("bottom")     // the margin below the posts: scrolling to it is the very end
                    .onAppear { endShown = true }
                    .onDisappear { endShown = false }
            }
        }
        .defaultScrollAnchor(focus == nil && lead == nil ? .bottom : .top, for: .initialOffset)
        .defaultScrollAnchor(focus == nil && lead == nil ? .bottom : .top, for: .alignment)
        // at the end, a .bottom anchor keeps it there as the content grows: a new post from someone else moved what you
        // were reading up (MB-854), so it holds only as it opens and for your own post
        .defaultScrollAnchor(holdsEnd ? .bottom : .top, for: .sizeChanges)
        .scrollPosition($position)
        // earlier posts put in above leave the ones on screen where they were (MB-200, ThreadScroll)
        .onScrollGeometryChange(for: ThreadScroll.Seen.self) { g in
            ThreadScroll.Seen(top: g.contentOffset.y + g.contentInsets.top, height: g.contentSize.height)
        } action: { _, now in
            if let y = scroll.moved(to: now) {     // after this update: one made during it is lost
                Task { @MainActor in position.scrollTo(point: CGPoint(x: 0, y: y)) }
            }
        }
        // within a screen of the top of what's loaded, the posts before it come in (MB-200)
        .onScrollGeometryChange(for: Bool.self) { g in
            g.visibleRect.minY < max(600, g.containerSize.height)
        } action: { _, now in
            nearTop = now
            if now { Task { await loadEarlier() } }
        }
        .onScrollPhaseChange { _, phase in          // you scrolled (not the thread placing itself as it opens)
            scroll.moving = phase != .idle
            if phase == .idle { ScrollFrames.shared.stop() } else { ScrollFrames.shared.start("thread \(threadId)") }
            guard [.tracking, .interacting, .decelerating].contains(phase) else { return }
            scrolled = true
            if landing.post != nil { landing.post = nil }       // a jump still placing itself stops: you're scrolling
            if nearTop { Task { await loadEarlier() } }
        }
    }

    /// One post, with what goes above it: a day divider, the new-posts line, what happened just before it.
    private func postRow(_ row: PostEntry, after happened: [ThreadEvent]) -> some View {
        let m = row.message
        return ThreadPostRow(row: row, happened: happened, newCount: newCount,
                             highlighted: m.id == landed || arrived.contains(m.id), expanded: m.id == landed,
                             landed: m.id == landed, pulse: pulse && m.id == landed, threadTask: thread?.task?.id,
                             onQuote: { id in go(to: id) },
                             onSide: { openSide(m, typing: false) },
                             onReply: { openSide(m, typing: true) },
                             onQuoteInThread: { quoteInThread(m) },
                             onReact: { e in Task { await react(m, e) } },
                             onEdit: { editing = m; editText = Drafts.text("edit-\(m.id)").isEmpty ? m.body : Drafts.text("edit-\(m.id)") },
                             onDelete: { deleting = m })
        .equatable()
        .id(m.id)
        .onAppear { if m.id == posts.last?.id { Perf.end("thread", PerfDrawn.thread(threadId, posts), from: opening) } }
        .onDisappear {                       // scrolled out of view once it had landed: its mark goes
            if m.id == landed, Date().timeIntervalSince(landedAt) > 1 { unland() }
        }
        .transition(.opacity)
    }

    private func eventRows(_ happened: [ThreadEvent]) -> some View {
        ThreadEventRows(happened: happened)
    }

    /// The posts drawn: under a task card, all but the first (the item's words, which the card shows).
    private var shownPosts: [Message] {
        guard lead != nil else { return posts }
        var shown: [Message] = []
        for m in posts where m.id != threadId { shown.append(m) }
        return shown
    }

    private func header(_ t: ForumThread) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(t.title).font(.title3.bold()).tracking(TypeStyle.title3.kern).textSelection(.enabled)
                .neonGlow(.titles)
                .accessibilityIdentifier("thread-title")
            let meta = Group {
                RefLink(Ref.channel(t.channelId)) {                // its channel (MB-660)
                    Text(model.channels.first { $0.id == t.channelId }?.title ?? "").foregroundStyle(Tone.new)
                }
                Text("·")
                Text("Thread \(String(t.id))").monospacedDigit().accessibilityIdentifier("thread-number")     // not "2.255" (MB-241)
                Text("·")
                Text("\(t.replyCount) repl\(t.replyCount == 1 ? "y" : "ies")")
            }
            Group {
                if typeSize.isAccessibilitySize {     // the largest sizes: whole pieces, wrapping (they broke mid-word; iobugs, thread 7376)
                    FlowRow(spacing: 6) { meta }
                } else {
                    HStack(spacing: 6) { meta }
                }
            }
            .font(.caption).foregroundStyle(.secondary)
            if archive != nil { ArchivedMark() }       // MB-638
            PinnedLinks(pins: t.pins ?? []) { pin in Task { await unpin(pin) } }
            PresenceRow(present: present)
            if let sync = t.sync {
                HStack(spacing: 8) {
                    Image(systemName: "arrow.triangle.2.circlepath").foregroundStyle(.tint)
                    VStack(alignment: .leading, spacing: 1) {
                        Text("Auto-synced from the Mac").font(.caption.weight(.semibold))
                        Text(sync.path).font(.mono(.caption)).foregroundStyle(.secondary).lineLimit(1)
                    }
                    Spacer()
                    Button("Stop") { Task { await stopSync(sync) } }.font(.caption).buttonStyle(.bordered)
                }
                .padding(10)
                .statusCard(Tone.working)
            }
            Rectangle().fill(.quaternary).frame(height: 1).padding(.top, 2)
        }
        .padding(.horizontal, 16).padding(.top, 12).padding(.bottom, 4)
    }

    /// What this thread showed last, or was fetched ahead, on screen at once (ScreenCache.swift);
    /// load() refreshes it underneath.
    private func showCached() {
        guard posts.isEmpty, let t = model.threadCache[threadId] else { return }
        firstUnread = ReadPlace.firstUnread(in: t.posts, unread: t.thread.unread, me: model.me?.id)
        newCount = t.thread.unread
        thread = t.thread
        posts = t.posts
        earlier = t.earlier
        present = t.present ?? []
        status = t.status ?? []
    }

    /// The thread's newest posts after the earlier ones already loaded, and further back first when a
    /// post that must show isn't in them (the one you were sent to, the first unread; ThreadPages.swift).
    private func load() async {
        guard let api = model.api else { return }
        do {
            let knownBefore = posts.last?.id   // what came after it while core answered stays (your post, say)
            let runEvents = model.liveRuns[threadId]   // and runs that started or ended meanwhile (LiveRuns)
            // the thread, its newest posts, pins and runs in one request (MB-313), as on the Mac: in
            // parts, it was four
            let (t, screenRuns) = try await api.threadScreen(threadId)
            let opening = readUpTo == 0        // before this load marks it read
            var page = ThreadPages.merged(.init(posts: posts, earlier: earlier), newest: .init(posts: t.posts, earlier: t.earlier),
                                          knownBefore: knownBefore)
            let want = landing
            page = try await api.reachBack(in: t.thread, page, focus: want.post, unread: opening ? t.thread.unread : 0,
                                           me: model.me?.id, whole: lead != nil)
            if opening {
                firstUnread = ReadPlace.firstUnread(in: page.posts, unread: t.thread.unread, me: model.me?.id)
                newCount = t.thread.unread
                heldThrough = page.posts.last?.id    // what came since the cache is part of opening it (holdsEnd)
            }
            if t.thread != thread { thread = t.thread }
            model.archives.saw([t.thread])
            if page.earlier != earlier { earlier = page.earlier }
            loadedThrough = t.posts.last?.id
            if let post = want.post, want.ask > lookedFor, !page.posts.contains(where: { $0.id == post }) {
                lookedFor = want.ask                  // not in the main stream: in a side thread, elsewhere, or gone
                Task { await notHere(post) }
            }
            if let shown = posts.first?.id, let first = page.posts.first?.id, first < shown { scroll.prepend() }
            if page.posts != posts {
                if let last = page.posts.last?.id, !posts.contains(where: { $0.id == last }) {
                    Perf.mark("thread shows post \(last) from the reload")
                }
                show(page.posts)
                let media = ThreadMedia.from(page.posts)
                if media.count > (model.threadMedia[threadId]?.count ?? -1) { model.threadMedia[threadId] = media }
                prefetch(page.posts)
            }
            if (t.present ?? []) != present { present = t.present ?? [] }
            if (t.status ?? []) != status { status = t.status ?? [] }
            let current = LiveRuns.merged(screenRuns, with: LiveRuns.changed(runEvents, model.liveRuns[threadId]))
            if current != runs { runs = current }
            failure = nil
            if opening { markOpening() } else if let since = comeBack { cameBack(since) }   // before this load marks it read
            comeBack = nil
            var seen = ThreadDetail(thread: t.thread, posts: page.posts, present: t.present, status: t.status,
                                    earlier: page.earlier)     // kept for next time, as read, with what's loaded
            seen.thread.unread = 0
            seen.thread.mentions = 0
            model.remember(seen)
            if onScreen || readUpTo == 0, let last = page.posts.last?.id, last > readUpTo {
                readUpTo = last
                markRead(last)
            }
        } catch { failure = LoadFailure(error) }
    }

    /// Read up to `post`, once a burst of posts has passed. Its thread.read event carries the badges, so
    /// the board isn't asked for them again (a whole board refresh after each read was 4-6 requests).
    private func markRead(_ post: Int) {
        readMark?.cancel()
        readMark = Task {
            try? await Task.sleep(for: .milliseconds(1500))
            guard !Task.isCancelled, let api = model.api else { return }
            try? await api.markThreadRead(threadId, upTo: post)
        }
    }

    /// What's new since the newest post core gave, when one arrives: the thread's head and pins, and
    /// the posts after it, rather than the thread again (MB-200; patchbay, 1018 [3055]).
    private func loadNewer() async {
        guard let api = model.api, let through = loadedThrough, thread != nil else { return await load() }
        do {
            let (t, more) = try await api.forumThread(threadId, after: through)
            if more { return await load() }              // over a page since: from the newest page
            if t.thread != thread { thread = t.thread }
            loadedThrough = max(loadedThrough ?? 0, t.posts.last?.id ?? 0)
            let all = ThreadPages.appended(t.posts, to: posts)
            if all != posts {
                if let last = all.last?.id, !posts.contains(where: { $0.id == last }) {
                    Perf.mark("thread shows post \(last) from the reload")
                }
                show(all)
                prefetch(t.posts)
            }
            if (t.present ?? []) != present { present = t.present ?? [] }
            if (t.status ?? []) != status { status = t.status ?? [] }
            failure = nil
            var seen = ThreadDetail(thread: t.thread, posts: all, present: t.present, status: t.status, earlier: earlier)
            seen.thread.unread = 0
            seen.thread.mentions = 0
            model.remember(seen)
            if onScreen, let last = all.last?.id, last > readUpTo {
                readUpTo = last
                markRead(last)
            }
        } catch { failure = LoadFailure(error) }
    }

    /// The agents at work here, after their runs change: the thread's own, in its head's answer (MB-313).
    private func loadRuns() async {
        let runEvents = model.liveRuns[threadId]
        guard let api = model.api, let active = try? await api.threadRuns(threadId) else { return }
        let current = LiveRuns.merged(active, with: LiveRuns.changed(runEvents, model.liveRuns[threadId]))
        if current != runs { runs = current }
    }

    /// The posts before the earliest loaded, put above it, while you're near the top of what's
    /// loaded. The scroll view keeps its place from the bottom, so the posts on screen stay put.
    private func loadEarlier() async {
        // only when there's something to fetch: each call flipped loadingEarlier twice, and each flip drew the
        // thread again, on every scroll near the top of a thread that was all loaded (iothread, thread 7376)
        guard !loadingEarlier, scrolled, nearTop, earlier != nil, let api = model.api, let thread else { return }
        loadingEarlier = true
        defer { loadingEarlier = false }
        while scrolled, nearTop, let cursor = earlier {
            do {
                let page = try await api.earlierPosts(in: thread, before: cursor)
                guard await ThreadScroll.wait(until: { !scroll.moving }, while: { appeared }) else { return }
                guard earlier == cursor else { return }        // a reload started over meanwhile
                let all = ThreadPages.prepended(page, to: posts)
                if all.posts.count > posts.count {             // none new: nothing to move the scroll view, or wait for
                    scroll.prepend()
                    posts = all.posts
                }
                earlier = all.earlier
                Perf.mark("thread \(threadId) loads \(page.posts.count) earlier posts")
            } catch {
                model.notice = LoadFailure.line("Couldn't load earlier posts", error)
                return
            }
            guard await ThreadScroll.wait(until: { scroll.prepending == nil }, while: { appeared }) else { return }
            try? await Task.sleep(for: .milliseconds(100))      // moved down by them: still near the top?
        }
    }

    /// Pictures for the posts before they scroll into view, and the latest images at screen size,
    /// so opening one shows it straight away.
    private func prefetch(_ posts: [Message]) {
        guard let api = model.api else { return }
        var wanted: [(FileRef?, CGFloat?)] = []
        for m in posts.suffix(30).reversed() {
            let px: CGFloat = m.attachments.count == 1 ? 900 : 400
            for a in m.attachments.prefix(6) {
                wanted.append((a.asset.kind == "audio" ? a.version?.file("waveform") : a.thumb, px))
            }
        }
        let images = ThreadMedia.from(posts).reversed().filter { $0.asset.kind == "image" }.prefix(6)
        wanted += images.map { ($0.version?.file("image"), AssetDetailView.imagePixels) }
        api.prefetchImages(wanted)
    }

    /// Takes a pinned link off, as a post (`/unpin <link>`), so the thread shows who did.
    private func unpin(_ pin: ThreadPin) async {
        await attempt("Couldn't unpin") { _ = try await $0.reply(in: threadId, body: "/unpin \(pin.url)") }
        await load()
    }

    /// Puts the reply in the thread at once (greyed) and empties the box; `deliver` sends it.
    private func send() -> UUID? {
        let body = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let files = pending.compactMap { p in
            p.result.map { OutgoingFile(name: p.name, kind: p.kind, assetId: $0.id, versionId: $0.versionId) }
        }
        let uploads = pending.filter { $0.result == nil }       // still uploading: it goes once they're in (MB-242)
        guard !body.isEmpty || !files.isEmpty || !uploads.isEmpty else { return nil }
        text = ""
        pending = []
        defer { answer = nil }
        return model.queue(body, files: files, uploads: uploads, answer: answer, in: threadId)
    }

    private func deliver(_ id: UUID) async {
        guard let m = await model.deliver(id, in: threadId) else {
            // archived meanwhile (MB-638): core's words said, and the post back in the reply box for when it's unarchived
            if let post = model.outbox[threadId]?.first(where: { $0.id == id }), post.archived {
                edit(post)
                await load()
            }
            return
        }
        withAnimation(.easeOut(duration: 0.2)) {          // the greyed post becomes the board's
            _ = model.unqueue(id, in: threadId)
            if !posts.contains(where: { $0.id == m.id }) { posts.append(m) }
        }
        readUpTo = max(readUpTo, m.id)
    }

    /// A post that wasn't sent, back in the reply box (after anything already typed there).
    private func edit(_ post: OutgoingPost) {
        guard let post = model.unqueue(post.id, in: threadId) else { return }
        text = text.isEmpty ? post.body : text + "\n" + post.body
        pending += post.files.map { f in
            let p = PendingUpload(name: f.name, kind: f.kind)
            p.progress = 1
            p.result = CreatedAttachment(id: f.assetId, versionId: f.versionId)
            return p
        } + post.uploads
    }

    /// The board's posts on screen. Posts from others since what was showing come in with a fade
    /// and a moment's glow. (Written plainly: a filter/map version crashed the Release optimiser, Xcode's CopyPropagation.)
    private func show(_ fresh: [Message]) {
        var new: [Int] = []
        if !posts.isEmpty {
            let known = Set(posts.map { $0.id })
            let me = model.me?.id
            for m in fresh where !known.contains(m.id) && m.author?.id != me { new.append(m.id) }
        }
        if new.isEmpty || reduceMotion {
            posts = fresh
        } else {
            withAnimation(.snappy(duration: 0.3)) { posts = fresh }
            glow(new)
        }
    }

    /// New posts glow for a moment, then settle.
    private func glow(_ ids: [Int]) {
        arrived.formUnion(ids)
        Task {
            try? await Task.sleep(for: .seconds(1.5))
            withAnimation(.easeOut(duration: 0.8)) { arrived.subtract(ids) }
        }
    }

    /// Reply to a post: into the reply box, starting with its author's @handle (unless it's yours).
    // MARK: replies (Support/Replies.swift)

    /// A post's side thread: a tile beside the thread on the iPad, pushed in on the iPhone. `typing` (Reply, the swipe),
    /// its reply box ready; opened to read (the line under a root), the keyboard stays down (SideThreads.ready).
    private func openSide(_ m: Message, typing: Bool) {
        let ref = SideRef(thread: threadId, root: Replies.root(of: m))
        if model.columns { SideThreads.open(ref, typing: typing) } else { SideThreads.ready(ref, typing: typing); sidePushed = ref }
    }

    /// Quote in thread: the reply box answers the post in the main stream, its quote over the box.
    private func quoteInThread(_ m: Message) {
        answer = Replies.quoteInThread(m)
        replyFocus += 1
    }

    // MARK: jumps (PostJump)

    /// A jump to a post here (PostJumps, a quote's tap): there, centred and marked, loading back to it first when it's
    /// further back than what's loaded. A new ask each time, so it goes there again after you've scrolled away.
    private func go(to post: Int) {
        landing = JumpLanding(post: post, ask: landing.ask + 1)
        if !posts.contains(where: { $0.id == post }) { Task { await load() } }
    }

    /// Landed: marked, with a flash (none under Reduce Motion).
    private func land(_ post: Int) {
        landed = post
        landedAt = Date()
        landedAsk = landing.ask
        guard !reduceMotion else { return }
        withAnimation(Landed.rise) { pulse = true }
        Task {
            try? await Task.sleep(for: Landed.held)
            withAnimation(Landed.fall) { pulse = false }
        }
    }

    /// Moved on from it (scrolled it away, replied): its mark fades.
    private func unland() {
        if landing.ask == landedAsk { landing.post = nil }   // nor kept drawn, nor loaded back to: a newer jump stays
        guard landed != nil else { return }
        withAnimation(reduceMotion ? nil : Landed.fade) { landed = nil; pulse = false }
    }

    /// On the iPhone a thread is pushed in by you (a list's row, search, a link): an open, as an ask is on the iPad. Its
    /// tiles are the iPad's own panes, made again as its layout changes, so there only an ask is (AppModel.show).
    private var pushed: ThreadOpen? { model.columns ? nil : ThreadOpen(thread: threadId) }

    /// Where it opened, marked as a jump's post is (James, thread 649 [17099]), once core's posts are in: the first post you
    /// hadn't read, else, opened by you, the newest. It's placed itself there already (the first unread's scroll, the
    /// bottom anchor), so only the mark comes. Once; not for a thread opened at a post (its jump marks that), nor a task
    /// card's.
    private func markOpening() {
        guard !openMarked else { return }
        openMarked = true
        guard focus == nil, lead == nil, landing.post == nil,
              let post = OpenMark.post(in: posts, seen: nil, firstUnread: firstUnread, me: model.me?.id, opened: openAsk != nil)
        else { return }
        let open = openAsk
        Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(550))      // after the first unread's scroll (400 ms)
            guard landing.post == nil else { return }           // a jump since: it marks its own post
            if let open { ThreadOpens.shared.landed(open) }
            land(post)
        }
    }

    /// Opened again by you while it's open (the iPad's list, its tile focused): to the first post newer than it had read,
    /// else the newest, and marked, as a jump goes. Before its first load, that load marks it.
    private func reopened(_ open: ThreadOpen) {
        guard open.n > (openAsk?.n ?? 0) else { return }
        openAsk = open
        guard openMarked, let post = OpenMark.post(in: posts, seen: readUpTo > 0 ? readUpTo : nil, firstUnread: nil,
                                                   me: model.me?.id, opened: true) else { return }
        ThreadOpens.shared.landed(open)
        go(to: post)
    }

    /// Back to it (another tab, a screen pushed on it, the panes): the first post that came meanwhile, marked as a jump's,
    /// if one did; nothing if none did.
    private func cameBack(_ since: Int) {
        guard lead == nil, landing.post == nil, since > 0,
              let post = OpenMark.post(in: posts, seen: since, firstUnread: nil, me: model.me?.id, opened: false) else { return }
        go(to: post)
    }

    /// A jump to a post that isn't in the main stream, after reaching back for it: in a side thread (its root here, the
    /// side thread beside it at the post) or another thread, as core says, or gone, which `place` says in a line.
    private func notHere(_ post: Int) async {
        guard let jump = await model.place(of: post) else { return }
        if jump.thread == threadId, jump.root == nil {
            model.notice = "Post \(post) isn't in this thread any more"
        } else {
            model.show(jump)
        }
    }

    /// Runs one of your actions on the board; if it fails, says so (nothing you do fails quietly).
    private func attempt(_ what: String, _ action: (API) async throws -> Void) async {
        guard let api = model.api else { return }
        do { try await action(api) } catch { model.notice = LoadFailure.line(what, error) }
    }

    private func react(_ m: Message, _ emoji: String) async {
        await attempt("Couldn't react") { api in
            let r = try await api.react(to: m, emoji: emoji)
            if let i = posts.firstIndex(where: { $0.id == m.id }) { posts[i] = r.message }
        }
    }

    private func save(_ m: Message) async {
        await attempt("Couldn't save the edit") { api in
            let updated = try await api.edit(message: m.id, body: editText)
            if let i = posts.firstIndex(where: { $0.id == m.id }) { posts[i] = updated }
        }
        editing = nil
    }

    private func remove(_ m: Message) async {
        await attempt("Couldn't delete") { api in
            try await api.deleteMessage(m.id)
            posts.removeAll { $0.id == m.id }        // an earlier post's gone too, not only the newest page's
        }
        await load()
    }

    private func rename() async {
        guard !newTitle.trimmingCharacters(in: .whitespaces).isEmpty else { return }
        await attempt("Couldn't rename") { thread = try await $0.renameThread(threadId, title: newTitle) }
    }

    private func stop(_ run: AgentRun) async {
        await attempt("Couldn't stop it") { _ = try await $0.cancelRun(run.id) }
        await load()
    }

    private func stopSync(_ sync: SyncRef) async {
        await attempt("Couldn't stop the sync") { try await $0.deleteSync(sync.id) }
        await load()
    }
}

// MARK: - a new thread

struct NewThreadSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State var channelId: Int?
    @State private var title = ""
    @State private var text = ""
    @State private var pending: [PendingUpload] = []
    @State private var picks: [PhotosPickerItem] = []
    @State private var posting = false
    @State private var error: String?
    @FocusState private var titleFocused: Bool

    private var uploading: Bool { pending.contains { $0.result == nil && $0.error == nil } }
    private var canPost: Bool {
        channelId != nil && !title.trimmingCharacters(in: .whitespaces).isEmpty && !uploading && !posting
    }

    var body: some View {
        NavigationStack {
            Form {
                if let error {                      // at the top, where you're looking (not under the keyboard)
                    Section {
                        Label(error, systemImage: "exclamationmark.triangle.fill")
                            .foregroundStyle(Tone.needsYou)
                            .accessibilityIdentifier("thread-error")
                    }
                }
                Section {
                    TextField("Title", text: $title, axis: .vertical)
                        .font(.headline).lineLimit(1...3)
                        .focused($titleFocused)
                        .accessibilityIdentifier("thread-title-field")
                    VStack(alignment: .leading, spacing: 6) {
                        CommandSuggestions(text: $text)
                        MentionSuggestions(text: $text, context: MentionContext(channel: channelId))
                        TextField("What's it about? @mention people or agents", text: $text, axis: .vertical)
                            .lineLimit(4...12)
                            .accessibilityIdentifier("thread-body-field")
                    }
                }
                Section {
                    if !pending.isEmpty {
                        ScrollView(.horizontal, showsIndicators: false) {
                            HStack(spacing: 8) {
                                ForEach(pending) { p in PendingChip(upload: p) { p.cancel(); pending.removeAll { $0.id == p.id } } }
                            }
                        }
                    }
                    PhotosPicker(selection: $picks, maxSelectionCount: 12, matching: .any(of: [.images, .videos])) {
                        Label("Add photos or videos", systemImage: "photo.on.rectangle.angled")
                    }
                }
                Section("Post in") {
                    Picker("Channel", selection: $channelId) {
                        ForEach(model.channels) { c in Text(c.title).tag(Optional(c.id)) }
                    }
                }
            }
            .animation(.snappy(duration: 0.2), value: error)
            .navigationTitle(posting ? "Posting…" : "New thread")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    if posting {
                        MarkLoader().accessibilityLabel("Posting")
                    } else {
                        Button("Post") { Task { await post() } }.disabled(!canPost)
                            .accessibilityIdentifier("thread-post")
                    }
                }
            }
            .onChange(of: picks) { _, items in
                guard !items.isEmpty, let api = model.api else { return }
                picks = []
                for item in items { Uploader.start(item, api: api, into: $pending) }
            }
            .onAppear { titleFocused = true }
            .keepsDraft($title, place: "new-thread-title")
            .keepsDraft($text, place: "new-thread-text")
            .keepsDraftFiles($pending, place: "new-thread-text")
            .onChange(of: title) { _, _ in error = nil }
            .onChange(of: text) { _, _ in error = nil }
        }
    }

    private func post() async {
        guard let api = model.api, let channelId else { return }
        posting = true
        error = nil
        defer { posting = false }
        do {
            let atts = pending.compactMap { $0.result }.map { ($0.id, Optional($0.versionId)) }
            let t = try await api.startThread(in: channelId, title: title.trimmingCharacters(in: .whitespacesAndNewlines),
                                              body: text.trimmingCharacters(in: .whitespacesAndNewlines), attachments: atts)
            title = ""                                        // posted: its drafts go
            text = ""
            pending = []
            await model.refreshBoard()
            dismiss()
            model.open(.thread(t.id), in: .board)
        } catch {
            self.error = LoadFailure(error).message           // core's reason, or "This device is offline."
            UINotificationFeedbackGenerator().notificationOccurred(.error)
        }
    }
}

// MARK: - inbox

struct InboxView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    @State private var items: [InboxItem] = []
    @State private var needs: [NeedsYouItem] = []
    @State private var failure: LoadFailure?
    @State private var loaded = false
    @State private var onScreen = false
    /// your pinned posts and side threads, in place of what's for you (MB-849: Pinned took Followed's place; the side
    /// threads you follow still send their replies to For you)
    @State private var pinned: Bool

    init(pinned: Bool = false) { _pinned = State(initialValue: pinned) }

    /// Asked of you (MB-849): requests and questions, oldest first as core lists them, less those cleared here
    private var askedOfYou: [NeedsYouItem] { model.shownNeeds(model.asked ?? []) }

    var body: some View {
        ScrollViewReader { proxy in
            list
                // Today's Asked ring: For you, at Asked of you's top
                .onChange(of: model.showAsked, initial: true) { _, now in
                    guard now else { return }
                    model.showAsked = false
                    pinned = false
                    guard let first = askedOfYou.first?.id else { return }
                    Task {
                        try? await Task.sleep(for: .milliseconds(100))       // For you drawn first, if Pinned was showing
                        withAnimation { proxy.scrollTo(first, anchor: .top) }
                    }
                }
        }
    }

    private var list: some View {
        List {
            if pinned { pinnedRows } else { forYou }
        }
        .listStyle(.plain)
        .timesScrolling("inbox")
        .lookSky()
        .overlay {
            if pinned {
                if model.pins.list?.isEmpty != false { PinnedEmpty() }
            } else if loaded && items.isEmpty && needs.isEmpty && askedOfYou.isEmpty && model.needsRecords.isEmpty
                        && model.shownApprovals().isEmpty {
                ContentUnavailableView("Nothing for you yet", systemImage: "tray",
                                       description: Text("What's asked of you, mentions, direct messages, replies to you and side threads you follow show up here."))
            } else if items.isEmpty && needs.isEmpty && askedOfYou.isEmpty && model.needsRecords.isEmpty && model.shownApprovals().isEmpty {
                if let failure { LoadFailedView(failure: failure) { await load() } } else if !loaded { LoadingView() }
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            VStack(spacing: 0) {
                Picker("Show", selection: $pinned) {
                    Text("For you").tag(false)
                    Text("Pinned").tag(true)
                }
                .pickerStyle(.segmented).labelsHidden()
                .padding(.horizontal, 12).padding(.vertical, 6)
                .accessibilityIdentifier("inbox-pinned")
                if pinned {
                    if model.pins.list != nil, let failure = model.pins.failure { StaleBanner(failure: failure) { await model.loadPins() } }
                } else if loaded, let failure { StaleBanner(failure: failure) { await load() } }
            }
        }
        .task(id: pinned) { if pinned { await model.loadPins() } }
        .navigationTitle("Inbox")
        .toolbar {                                  // the iPad's sidebar has it already
            if !model.columns { ToolbarItem(placement: .topBarTrailing) { SettingsButton() } }
        }
        .refreshable {
            async let records: Void = model.loadNeedsRecords()      // asked for only here: the events bring them
            async let approvals: Void = model.loadApprovals()       // and these
            async let pins: Void = model.loadPins()
            await load()
            await records
            await approvals
            await pins
        }
        // only while on screen: loading marks the inbox seen (a covered inbox would eat new badges). Only
        // the events that can change it, not every page of events (a run's step, someone's status), and no
        // timer: a gap in the events says when to load it whole
        .reload(on: model.inboxRev) { if onScreen { await load() } }
        .onChange(of: model.gaps) { _, _ in if onScreen { Task { await load() } } }
        // a reply in a pinned side thread: its "N new" (a reply where you follow is an inbox event too)
        .reload(on: model.boardRev) { if onScreen && pinned { await model.loadPins() } }
        .onAppear {
            onScreen = true
            Perf.start("inbox")
            Requests.shared.clicked("inbox")
            if items.isEmpty && needs.isEmpty, let cached = model.inboxCache {   // at once
                items = cached.items
                needs = model.needsYouCache ?? []
            }
        }
        .onDisappear { onScreen = false }
        .task { await load() }
    }

    /// Your pins, newest activity first, as the Pinned list has them (MB-849): a tap opens one, a swipe or the long press
    /// unpins it, with Undo.
    @ViewBuilder private var pinnedRows: some View {
        ForEach(PostPin.byActivity(model.pins.list ?? [])) { pin in
            Button { open(pin) } label: { PinnedInboxRow(pin: pin) }
                .buttonStyle(.plain)
                .listRowBackground(model.isOpen(.thread(pin.thread)) ? Tone.highlight.opacity(Fill.chip) : Color.clear)
                .swipeActions(edge: .trailing, allowsFullSwipe: true) {
                    Button { model.unpin(pin) } label: { Label("Unpin", systemImage: "pin.slash") }.tint(.gray)
                }
                .contextMenu {
                    Button { open(pin) } label: { Label(pin.side ? "Open side thread" : "Open post", systemImage: "arrow.up.right") }
                    Button { model.unpin(pin) } label: { Label("Unpin", systemImage: "pin.slash") }
                    Section { RefMenuItems(pin.refs) }      // what it names (MB-660)
                }
                .accessibilityAction(named: "Unpin") { model.unpin(pin) }
                .accessibilityIdentifier("pinned-\(pin.post)")
        }
    }

    /// What's for you: what needs you, then mentions, DMs, replies to you and your side threads' posts.
    @ViewBuilder private var forYou: some View {
        if !model.waitingDevices.isEmpty {        // one of your devices waiting to be let in (N3)
            Section { DeviceWaitingCards().listRowBackground(Color.clear) }
        }
        if !model.shownApprovals().isEmpty {      // a command on one of your machines asking to act as you
            Section { ApprovalCards().listRowBackground(Color.clear) }
        }
        // what's waiting on you, until you answer or mark it Done, and the records (a program blocked in a shell,
        // a session waiting for permission, a failed or done build), newest first
        // less those marked complete or dismissed here (MB-616): a swipe or a long press for either
        let waiting = model.shownNeeds(NeedsEntry.merge(posts: needs, records: model.needsRecords))
        if !waiting.isEmpty {
            Section {
                ForEach(waiting) { entry in
                    switch entry {
                    case .post(let item):
                        Button { open(item) } label: { NeedsYouRow(item: item) }
                            .buttonStyle(.plain)
                            .listRowBackground(NeedsYouRowBackground(open: model.isOpen(.thread(item.thread.id))))
                            .needsSwipe(.post(item.id))
                            .contextMenu {
                                NeedsMenuItems(target: .post(item.id))
                                Section { RefMenuItems(model.withStates(NeedsYouRow.refs(item))) }     // what it names (MB-660)
                            }
                    case .record(let record):
                        NeedsRecordRow(record: record) { openURL($0) }
                            .listRowBackground(Color.clear)
                            .needsSwipe(.record(record))
                            .contextMenu {
                                NeedsMenuItems(target: .record(record))
                                Section { RefMenuItems(model.withStates(NeedsRecordRow.refs(record))) }
                            }
                    }
                }
            } header: {
                Text("Needs you").lineLimit(1).minimumScaleFactor(0.5)   // a narrow tile at the largest sizes broke it mid-word
                    .accessibilityIdentifier("needs-you")
            }
        }
        // what's been asked of you (MB-849): requests and questions, oldest first, in orange, never red; a swipe or a
        // long press clears one, All done clears them all
        let asked = askedOfYou
        if !asked.isEmpty {
            Section {
                ForEach(asked) { item in
                    Button { open(item) } label: { NeedsYouRow(item: item, asked: true) }
                        .buttonStyle(.plain)
                        .listRowBackground(AskedRowBackground(open: model.isOpen(.thread(item.thread.id))))
                        .needsSwipe(.post(item.id))
                        .contextMenu {
                            NeedsMenuItems(target: .post(item.id))
                            Section { RefMenuItems(model.withStates(NeedsYouRow.refs(item))) }     // what it names (MB-660)
                        }
                        .accessibilityAction(named: NeedsAct.complete.short) { model.needs(.complete, .post(item.id)) }
                        .accessibilityIdentifier("asked-\(item.id)")
                }
            } header: {
                AskedHeader(count: asked.count) { model.needs(.complete, asked.map { NeedsTarget.post($0.id) }) }
            }
        }
        let shownAsked = Set(asked.map(\.id))
        Section {
            ForEach(shownAsked.isEmpty ? items : items.filter { !shownAsked.contains($0.message.id) }) { item in
                let item = model.shown(item)                      // marked read here: at once (MB-623)
                Button { open(item) } label: { InboxRow(item: item, channel: channelTitle(item.message.channelId)) }
                    .buttonStyle(.plain)
                    .listRowBackground(model.isOpen(.thread(threadId(item))) ? Tone.highlight.opacity(Fill.chip) : Color.clear)
                    .threadMenu(ThreadMenuRow(item)) {    // its thread read; if it's in your Needs you, its acts (MB-616)
                        InboxRow.refs(item, in: model.channels)                    // and what it names (MB-660)
                    }
                    .onAppear { if item.id == items.first?.id { Perf.end("inbox", "\(items.count) items") } }
            }
        } header: {
            if !waiting.isEmpty || !asked.isEmpty { Text("Everything else").lineLimit(1).minimumScaleFactor(0.5) }
        }
    }

    private func channelTitle(_ id: Int) -> String {
        model.channels.first { $0.id == id }?.title ?? ""
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            async let waiting = try? api.needsYou()
            let page = try await api.inbox()
            if page.items != items { items = page.items }        // the same 100 rows set again drew each one again
            if let n = await waiting, n != needs { needs = n }
            // Asked of you once, then needs_you.changed keeps it (no live events: asked each time)
            if model.asked == nil || !model.liveUpdates { await model.loadAsked() }
            model.inboxCache = page
            model.needsYouCache = needs
            model.prefetch(threads: (needs.map(\.thread.id) + page.items.map { $0.threadId ?? $0.message.threadId ?? $0.message.id })
                .reduce(into: [Int]()) { if !$0.contains($1) { $0.append($1) } }.map { ($0, nil) })
            failure = nil
            loaded = true
            if let newest = page.items.first?.message.id, page.unread > 0 {
                // seen once they're on screen; the unread dots stay until the next load. Core answers with
                // the badge, so the board isn't asked for it again
                if let unread = try? await api.inboxSeen(upTo: newest) { model.inboxUnread = unread }
            }
        } catch { failure = LoadFailure(error) }
    }

    private func threadId(_ item: InboxItem) -> Int { item.threadId ?? item.message.threadId ?? item.message.id }

    /// Its post (a jump, PostJump): in a side thread, its thread at the root and the side thread beside it at the post.
    private func open(_ item: InboxItem) {
        model.engagements.note(.thread(threadId(item)), .mention)
        model.show(PostJump(thread: threadId(item), post: item.message.id, root: item.message.sideOf), in: .inbox)
    }

    /// A pin's post where it is, or a side pin's side thread, as the Pinned list opens it.
    private func open(_ pin: PostPin) {
        Task {
            guard let jump = await model.pinPlace(pin) else { return }
            model.engagements.note(.thread(jump.thread), .link)
            model.show(jump, in: .inbox)
        }
    }

    private func open(_ item: NeedsYouItem) {
        model.engagements.note(.thread(item.thread.id), .mention)
        model.show(PostJump(thread: item.thread.id, post: item.message.id, root: item.message.sideOf), in: .inbox)
    }

}

/// Needs you on its own (James, thread 9921 [12928]): a device waiting to be let in and the approvals asking to act as
/// you, then decisions for you, agents' questions you haven't answered and the records (a program blocked in one of
/// your shells, a session waiting for permission, a failed or done build), newest first, until you answer or mark them
/// Done. The Inbox's top, as a list of its own: the iPhone's tab, the iPad's middle column.
struct NeedsYouView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    @State private var needs: [NeedsYouItem] = []
    @State private var failure: LoadFailure?
    @State private var loaded = false
    @State private var onScreen = false

    private var empty: Bool {
        model.shownNeeds(needs).isEmpty && model.shownNeeds(model.needsRecords).isEmpty && model.shownApprovals().isEmpty
            && model.waitingDevices.isEmpty
    }

    var body: some View {
        List {
            if !model.waitingDevices.isEmpty {        // one of your devices waiting to be let in (N3)
                Section { DeviceWaitingCards().listRowBackground(Color.clear) }
            }
            if !model.shownApprovals().isEmpty {      // a command on one of your machines asking to act as you
                Section { ApprovalCards().listRowBackground(Color.clear) }
            }
            // less those marked complete or dismissed here (MB-616): a swipe or a long press for either
            ForEach(model.shownNeeds(NeedsEntry.merge(posts: needs, records: model.needsRecords))) { entry in
                switch entry {
                case .post(let item):
                    Button { open(item) } label: { NeedsYouRow(item: item) }
                        .buttonStyle(.plain)
                        .listRowBackground(NeedsYouRowBackground(open: model.isOpen(.thread(item.thread.id))))
                        .needsSwipe(.post(item.id))
                        .contextMenu {
                            NeedsMenuItems(target: .post(item.id))
                            Section { RefMenuItems(model.withStates(NeedsYouRow.refs(item))) }     // what it names (MB-660)
                        }
                case .record(let record):
                    NeedsRecordRow(record: record) { openURL($0) }
                        .listRowBackground(Color.clear)
                        .needsSwipe(.record(record))
                        .contextMenu {
                            NeedsMenuItems(target: .record(record))
                            Section { RefMenuItems(model.withStates(NeedsRecordRow.refs(record))) }
                        }
                }
            }
        }
        .listStyle(.plain)
        .lookSky()
        .overlay {
            if loaded && empty {
                ContentUnavailableView("Nothing needs you", systemImage: "checkmark.circle",
                                       description: Text("Decisions for you, agents' questions you haven't answered, and what's blocked or failed on your machines show up here."))
            } else if empty {
                if let failure { LoadFailedView(failure: failure) { await load() } } else if !loaded { LoadingView() }
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            if loaded, let failure { StaleBanner(failure: failure) { await load() } }
        }
        .navigationTitle("Needs you")
        .toolbar {                                  // the iPad's sidebar has it already
            if !model.columns { ToolbarItem(placement: .topBarTrailing) { SettingsButton() } }
        }
        .refreshable {
            async let records: Void = model.loadNeedsRecords()      // asked for only here and in the Inbox: the events bring them
            async let approvals: Void = model.loadApprovals()       // and these
            await load()
            await records
            await approvals
        }
        // while on screen, on the events that can change it (a decision or question answered, a post gone); a gap in
        // the events says when to load it whole. Needs you as core sent it elsewhere (the launch, Today) shows at once
        .reload(on: model.inboxRev) { if onScreen { await load() } }
        .onChange(of: model.needsYouRev) { _, _ in if let kept = model.needsYouCache, kept != needs { needs = kept } }
        .onChange(of: model.gaps) { _, _ in if onScreen { Task { await load() } } }
        .onAppear {
            onScreen = true
            if needs.isEmpty, let cached = model.needsYouCache { needs = cached }   // at once
        }
        .onDisappear { onScreen = false }
        .task { await load() }
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            let fresh = try await api.needsYou()
            if fresh != needs { needs = fresh }
            model.keepNeedsYou(fresh)
            model.prefetch(threads: fresh.map { ($0.thread.id, nil) })
            failure = nil
            loaded = true
        } catch { failure = LoadFailure(error) }
    }

    private func open(_ item: NeedsYouItem) {
        model.engagements.note(.thread(item.thread.id), .mention)
        model.show(PostJump(thread: item.thread.id, post: item.message.id, root: item.message.sideOf), in: .needsYou)
    }

}

struct InboxRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    /// who you are: a mention of you in the post is red, as in the thread
    @Environment(AppModel.self) private var model: AppModel?
    let item: InboxItem
    let channel: String

    var body: some View {
        let m = item.message
        HStack(alignment: .top, spacing: 10) {
            if let author = m.author {
                RefLink(Ref.member(author.handle)) { Avatar(member: author, size: 34) }     // their profile (MB-660)
                    .accessibilityLabel("\(author.name)'s profile")
            } else {
                Avatar(member: nil, size: 34)
            }
            VStack(alignment: .leading, spacing: Space.xs) {
                if typeSize.isAccessibilitySize {     // the largest sizes: why on one line, when on the next
                    (Text(Image(systemName: icon)).foregroundStyle(InboxWhy.tone(item.why)) + Text(" " + label))
                        .font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                    HStack(spacing: 5) {
                        Text(Fmt.ago(m.createdAt)).font(.mono(.caption)).foregroundStyle(.secondary)
                        if item.unread { UnreadDot() }
                    }
                } else {
                    HStack(spacing: 5) {
                        Image(systemName: icon).font(.caption2).foregroundStyle(InboxWhy.tone(item.why))
                        Text(label).font(.caption.weight(.semibold)).foregroundStyle(.secondary).lineLimit(1)
                        Spacer()
                        Text(Fmt.ago(m.createdAt)).font(.mono(.caption)).foregroundStyle(.secondary)
                        if item.unread { UnreadDot() }
                    }
                }
                if let title = item.threadTitle {
                    (Text(title) + Text(" ") + Text("#\(item.threadId ?? m.threadId ?? m.id)").font(.mono(.body).weight(.semibold)).foregroundStyle(.secondary))
                        .font(.body.weight(.semibold)).lineLimit(typeSize.isAccessibilitySize ? 2 : 1)
                }
                // one run of text, so a long name doesn't get squeezed into a column
                (Text(m.author?.name ?? "Someone").fontWeight(.medium).foregroundStyle(.primary)
                 + Text(m.body.isEmpty ? "" : "  ") + Text(TextMemo.attributed(m.body, me: model?.me?.handle)).foregroundStyle(.secondary))
                    .font(.subheadline).lineLimit(typeSize.isAccessibilitySize ? 4 : 2)
                if m.attachmentCount > 0 {
                    Label("\(m.attachmentCount) attachment\(m.attachmentCount == 1 ? "" : "s")", systemImage: "paperclip")
                        .font(.caption).foregroundStyle(.secondary)
                }
            }
        }
        .padding(.vertical, 4)
        .contentShape(Rectangle())
    }

    private var icon: String { InboxWhy.icon(item.why) }

    /// What the row names besides the post it opens (MB-660), for its menu: who wrote it, its channel, its files, and the
    /// tasks, people and links in its text (drawn inside the row's button, so a tap on one opens the post).
    static func refs(_ item: InboxItem, in channels: [Channel]) -> [RefTarget] {
        let m = item.message
        var out: [RefTarget] = []
        if let a = m.author { out.append(.member(a.handle, name: a.name)) }
        let c = channels.first { $0.id == m.channelId }
        out.append(.channel(m.channelId, name: c.map { $0.isDM ? $0.title : "#\($0.name ?? $0.title)" } ?? ""))
        out += m.attachments.prefix(3).map { RefTarget($0.asset.title, Ref.asset($0.asset.id), symbol: "doc") }
        return out + RefTargets.links(inPost: m.body)
    }

    /// why it's here (Support/Replies.swift), where, and a side thread's post says so
    private var label: String {
        var why = InboxWhy.label(item.why)
        if item.message.sideOf != nil && item.why != "side" { why += " in a side thread" }
        return InboxWhy.showsChannel(item.why) ? "\(why) in \(channel)" : why
    }
}

// MARK: - every attachment of one message

struct MessageAttachmentsView: View {
    @Environment(AppModel.self) private var model
    let messageId: Int
    @State private var message: Message?
    private let columns = [GridItem(.adaptive(minimum: 104), spacing: 8)]

    var body: some View {
        ScrollView {
            if let message {
                VStack(alignment: .leading, spacing: 12) {
                    if !message.body.isEmpty { MessageText(text: message.body, attachments: message.attachments, channel: message.channelId) }
                    LazyVGrid(columns: columns, spacing: 8) {
                        ForEach(Array(message.attachments.enumerated()), id: \.offset) { _, att in
                            NavigationLink(value: att.route(in: message)) {
                                VStack(alignment: .leading, spacing: 4) {
                                    AttachmentTile(attachment: att).clipShape(RoundedRectangle(cornerRadius: 8))
                                    Text(att.asset.title).font(.caption2).lineLimit(1)
                                }
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
                .padding()
            } else {
                MarkLoader().padding(.top, 80)
            }
        }
        .navigationTitle("\(message?.attachmentCount ?? 0) files")
        .navigationBarTitleDisplayMode(.inline)
        .task { message = try? await model.api?.message(messageId) }
    }
}

// MARK: - new channel / DM

struct NewChannelSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var topic = ""
    @State private var error: String?

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("name, e.g. thumbnails", text: $name)
                        .textInputAutocapitalization(.never).autocorrectionDisabled()
                    TextField("What it's for (optional)", text: $topic)
                }
                if let error { Section { Text(error).foregroundStyle(.red) } }
            }
            .navigationTitle("New channel")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Create") {
                        Task {
                            do {
                                let c = try await model.api!.createChannel(name: name, topic: topic.isEmpty ? nil : topic)
                                await model.refreshBoard()
                                dismiss()
                                model.open(.channel(c.id), in: .board)
                            } catch { self.error = LoadFailure(error).message }
                        }
                    }
                    .disabled(name.trimmingCharacters(in: .whitespaces).isEmpty)
                }
            }
        }
        .presentationDetents([.medium])
    }
}

struct NewDMSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        let others = model.members.filter { $0.id != model.me?.id }
        NavigationStack {
            List {
                ForEach(others.filter { !$0.isRobot }) { row($0) }
                let robots = others.filter(\.isRobot)       // apart from agents (EXT-83): automated, a message wakes none
                if !robots.isEmpty {
                    Section("Robots") { ForEach(robots) { row($0) } }
                }
            }
            .navigationTitle("Message someone")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
            .task { model.members = (try? await model.api?.members()) ?? model.members }
        }
    }

    private func row(_ m: Member) -> some View {
        Button {
            Task {
                if let c = try? await model.api?.openDM(with: m.handle) {
                    await model.refreshBoard()
                    dismiss()
                    model.open(.channel(c.id), in: .board)
                }
            }
        } label: {
            HStack(spacing: 12) {
                Avatar(member: m, size: 34)
                VStack(alignment: .leading, spacing: 2) {
                    HStack(alignment: .firstTextBaseline, spacing: 4) {
                        Text(m.name).font(.body.weight(.medium))
                        if m.isRobot { RobotMark(member: m) }
                    }
                    Text(m.description ?? "@\(m.handle)").font(.caption).foregroundStyle(.secondary).lineLimit(2)
                    if m.wakes {
                        Label("Starts working when you message it", systemImage: "bolt.fill")
                            .font(.caption2).foregroundStyle(.tint)
                    }
                }
            }
        }
        .buttonStyle(.plain)
        .contextMenu { RefMenuItems([.member(m.handle, name: m.name)]) }     // their profile, not a DM (MB-660)
    }
}

// MARK: - choosing a thread (share a file, sync a folder)

/// A channel, then one of its threads or a new one (with a title).
struct ThreadPicker: View {
    @Environment(AppModel.self) private var model
    @Binding var channelId: Int?
    @Binding var threadId: Int?
    @Binding var newTitle: String
    @State private var threads: [ForumThread] = []

    var body: some View {
        Section("Channel") {
            Picker("Channel", selection: $channelId) {
                ForEach(model.channels) { c in Text(c.title).tag(Optional(c.id)) }
            }
        }
        Section("Thread") {
            Button { threadId = nil } label: {
                HStack {
                    Label("New thread", systemImage: "plus.bubble")
                    Spacer()
                    if threadId == nil { Image(systemName: "checkmark").foregroundStyle(.tint) }
                }
            }
            .foregroundStyle(.primary)
            if threadId == nil {
                TextField("Title", text: $newTitle).accessibilityIdentifier("picker-title")
            }
            ForEach(threads.prefix(15)) { t in
                Button { threadId = t.id } label: {
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(t.title).lineLimit(1)
                            Text("#\(String(t.id)) · \(Fmt.ago(t.lastPostAt))").font(.mono(.caption2)).foregroundStyle(.secondary)
                        }
                        Spacer()
                        if threadId == t.id { Image(systemName: "checkmark").foregroundStyle(.tint) }
                    }
                }
                .foregroundStyle(.primary)
            }
        }
        .task(id: channelId) {
            guard let channelId, let api = model.api else { threads = []; return }
            threads = (try? await api.threads(in: channelId, limit: 15))?.threads ?? []
            if let threadId, !threads.contains(where: { $0.id == threadId }) { self.threadId = nil }
        }
    }
}

/// Post a file into a thread: a file already on the board (asset), or one on the Mac (path).
struct ShareToThreadSheet: View {
    enum Item {
        case asset(Asset, versionId: Int?)
        case macFile(path: String, name: String)
    }

    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let item: Item
    @State private var channelId: Int?
    @State private var threadId: Int?
    @State private var newTitle = ""
    @State private var text = ""
    @State private var error: String?
    @State private var posting = false

    private var name: String {
        switch item {
        case .asset(let a, _): return a.title
        case .macFile(_, let n): return n
        }
    }

    var body: some View {
        NavigationStack {
            Form {
                Section("Say something (optional)") {
                    TextField("e.g. @scene can you fix the halo here?", text: $text, axis: .vertical).lineLimit(2...5)
                }
                ThreadPicker(channelId: $channelId, threadId: $threadId, newTitle: $newTitle)
                if let error { Section { Text(error).foregroundStyle(.red) } }
            }
            .navigationTitle("Share \(name)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Post") { Task { await post() } }
                        .disabled(channelId == nil || (threadId == nil && newTitle.trimmingCharacters(in: .whitespaces).isEmpty)
                                  || posting)
                }
            }
            .onAppear {
                if newTitle.isEmpty { newTitle = name }
                if case .asset(let a, _) = item {
                    channelId = model.channels.first { $0.projectSlug == a.project.slug }?.id
                }
                channelId = channelId ?? model.channels.first { !$0.isDM }?.id
            }
        }
    }

    private func post() async {
        guard let api = model.api, let channelId else { return }
        posting = true
        defer { posting = false }
        do {
            switch item {
            case .asset(let a, let versionId):
                if let threadId {
                    _ = try await api.reply(in: threadId, body: text, attachments: [(a.id, versionId)])
                    dismiss()
                    model.open(.thread(threadId), in: .board)
                } else {
                    let t = try await api.startThread(in: channelId, title: newTitle, body: text, attachments: [(a.id, versionId)])
                    dismiss()
                    model.open(.thread(t.id), in: .board)
                }
            case .macFile(let path, _):
                // the Mac makes the phone-friendly version, then posts it as you
                var params: [String: JSONValue] = ["path": .string(path), "channel_id": .number(Double(channelId))]
                if let threadId { params["thread_id"] = .number(Double(threadId)) } else { params["title"] = .string(newTitle) }
                if !text.isEmpty { params["text"] = .string(text) }
                _ = try await api.createRequest("publish", params: params)
                dismiss()
            }
        } catch { self.error = LoadFailure(error).message }
    }
}

/// Auto-publish a folder or file on the Mac into a thread.
struct SyncSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let path: String
    var isFolder = true
    @State private var channelId: Int?
    @State private var threadId: Int?
    @State private var newTitle = ""
    @State private var includeExisting = false
    @State private var error: String?

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Label(path, systemImage: isFolder ? "folder" : "doc").font(.mono(.subheadline))
                    Toggle("Also post what's there now", isOn: $includeExisting)
                } footer: {
                    Text("New and changed \(isFolder ? "files in this folder are" : "versions of this file are") posted into the thread as they're saved, marked ↻ auto-synced. Stop it from the thread's ⋯ menu.")
                }
                ThreadPicker(channelId: $channelId, threadId: $threadId, newTitle: $newTitle)
                if let error { Section { Text(error).foregroundStyle(.red) } }
            }
            .navigationTitle("Auto-sync")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Sync") { Task { await create() } }
                        .disabled(channelId == nil || (threadId == nil && newTitle.trimmingCharacters(in: .whitespaces).isEmpty))
                        .accessibilityIdentifier("sync-create")
                }
            }
            .onAppear {
                if newTitle.isEmpty { newTitle = "\(path.split(separator: "/").last.map(String.init) ?? path) (auto-synced)" }
                let project = path.split(separator: "/").first.map(String.init)
                channelId = model.channels.first { $0.projectSlug == project }?.id ?? model.channels.first { !$0.isDM }?.id
            }
        }
    }

    private func create() async {
        guard let api = model.api else { return }
        do {
            let s = try await api.createSync(path: path, channel: threadId == nil ? channelId : nil, thread: threadId,
                                             title: threadId == nil ? newTitle : nil, includeExisting: includeExisting)
            dismiss()
            model.open(.thread(s.threadId), in: .board)
        } catch { self.error = LoadFailure(error).message }
    }
}
