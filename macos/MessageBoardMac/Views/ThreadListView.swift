import AppKit
import SwiftUI

// The middle column: a channel's threads, the inbox, or search results.

// MARK: - a channel's threads

struct ThreadListView: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    @Environment(\.openURL) private var openURL
    let channelId: Int

    @State private var channel: Channel?
    @State private var threads: [ForumThread] = []
    @State private var hasMore = false
    @State private var nextPage: String?
    @State private var loaded = false
    @State private var failure: LoadFailure?
    /// its archived threads, folded at the bottom (MB-638, Support/ThreadArchive.swift)
    @State private var fold: ArchivedFold
    @FocusState private var listFocused: Bool

    init(channelId: Int) {
        self.channelId = channelId
        _fold = State(initialValue: ArchivedFold(channel: channelId))
    }

    /// The threads above the fold as they show (marked read here, archived since: MB-623, MB-638), and the fold's.
    private var rows: [ForumThread] { ThreadArchiveRows.open(threads, fold: fold, model) }
    private var folded: [ForumThread] { ArchivedLook.current == .fold ? fold.shown(threads, model) : [] }
    /// what J/K, ⌥↓ and ⌥↑ go through: the rows, then the fold's while it's open
    private var listed: [ForumThread] { fold.open ? rows + folded : rows }

    var body: some View {
        List(selection: Binding(get: { nav.thread }, set: {
            guard let id = $0 else { return }
            if NSApp.currentEvent?.type == .leftMouseDown { nav.replyFocus = true }   // a click: reply; ↑↓ stay here
            listed(id)
        })) {
            if let channel, channel.topic != nil || channel.isDM {
                ChannelHeader(channel: channel)
            }
            ForEach(rows) { t in row(t) }
            if hasMore {
                MarkLoader().controlSize(.small).frame(maxWidth: .infinity).task { await loadMore() }
            }
            let folded = folded
            if !folded.isEmpty {                              // archived: at the bottom, closed until opened (MB-638)
                ArchivedFoldHeader(fold: fold, count: folded.count).padding(.top, 6)
                if fold.open {
                    ForEach(folded) { t in row(t) }
                    if fold.hasMore {
                        MarkLoader().controlSize(.small).frame(maxWidth: .infinity).task { if let api = model.api { await fold.loadMore(api) } }
                    }
                }
            }
        }
        .listStyle(.inset)
        .refTargets(channel.map(ChannelHeader.title) ?? "The channel", channel.map { ChannelHeader.refs($0, me: model.me?.id) } ?? [],
                    level: .header)                       // the channel's, for ⌥⌘L when no row is selected (MB-660)
        .environment(\.refScope, .list)
        .focused($listFocused)
        .environment(\.listHasKeys, listFocused)
        .keysEdge(.list)
        .onKeyPress(phases: [.down, .repeat]) { press in       // ↑↓ are the list's own
            let picked = listed.first { $0.id == nav.thread }
            let row = picked.map { ThreadMenuRow($0) }
            // ⇧↩ on a row with @N: what a click on it does, its next mention of you you haven't seen (MB-859)
            let mention: (() -> Void)? = picked.flatMap { t in
                t.mentions > 0 ? {
                    Task { if let url = await model.nextMention(in: t.channelId, thread: t.id) { openURL(url) } }
                } : nil
            }
            return ListKeys.press(press, nav, picked: nav.thread != nil, move: move, row: row, mention: mention, model: model)
        }
        .onChange(of: nav.listFocus, initial: true) { _, back in   // Esc in the reply box, ⌥⌘2
            guard back else { return }
            nav.listFocus = false
            listFocused = true
        }
        .onChange(of: listFocused) { _, now in nav.keys(in: .list, now) }
        .onReceive(NotificationCenter.default.publisher(for: .nextUnread)) { note in
            openUnread((note.object as? Int) ?? 1)
        }
        .onReceive(NotificationCenter.default.publisher(for: .keyAction)) { note in
            if let m = ListKeys.move(note) { move(m) }
        }
        .onReceive(NotificationCenter.default.publisher(for: .threadCommand)) { note in
            if note.object as? ThreadCommand == .markRead { Task { await markAllRead() } }
        }
        .navigationTitle(channel?.title ?? "")
        .navigationSubtitle(subtitle)
        .toolbar {
            ToolbarItem {
                Button { NotificationCenter.default.post(name: .newThread, object: nil) } label: {
                    Label("New Thread", systemImage: "square.and.pencil")
                }
                .help(Keys.shared.hint("New thread", "new.thread"))
            }
            ToolbarItem {
                Button { Task { await markAllRead() } } label: { Label("Mark All Read", systemImage: "checkmark.circle") }
                    .help("Mark all read")
            }
        }
        .overlay {
            if loaded && threads.isEmpty {
                ContentUnavailableView {
                    Label("No threads yet", systemImage: "text.bubble")
                } description: {
                    Text("Start one: give it a title, say what it's about, drop in files.")
                } actions: {
                    Button("Start a Thread") { NotificationCenter.default.post(name: .newThread, object: nil) }
                        .inkButton()
                }
            } else if threads.isEmpty {
                if let failure { LoadFailedView(failure: failure) { await load() } } else if !loaded { LoadingView() }
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            if loaded, let failure { StaleBanner(failure: failure) { await load() } }
        }
        .task {
            Requests.shared.clicked("channel \(channelId)")
            Perf.start("channel")
            if threads.isEmpty, let cached = model.channelCache[channelId] { threads = cached }   // at once
            await load()
        }
        .task(id: model.archives.revs[channelId]) { await loadFold() }  // archived or unarchived, here or anywhere (MB-638)
        .reload(on: model.channelRevs[channelId]) { await load() }     // at most every 3 s while posts come (MB-311)
        .onReceive(NotificationCenter.default.publisher(for: .refresh)) { _ in Task { await load(); await loadFold() } }
        .task {
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(model.liveUpdates ? 180 : 8))   // a backstop to live events (MB-311)
                await load()
            }
        }
    }

    /// "9 threads", "1 thread"
    private var subtitle: String {
        guard let channel else { return "" }
        return TodayText.count(channel.threadCount ?? threads.count, "thread")
    }

    /// The first page again, keeping any older pages already loaded.
    private func load() async {
        guard let api = model.api else { return }
        do {
            // the channel from the board's list, which the badges keep current: api.channel asks for every
            // channel to find one, and did on each reload (MB-311)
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
            api.prefetchImages(threads.prefix(30).map { ($0.attachments.first?.thumb, 240) })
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

    /// The fold's first page again (MB-638): with the list, and when one of its threads is archived or unarchived.
    private func loadFold() async {
        guard ArchivedLook.current == .fold, let api = model.api else { return }
        await fold.load(api)
        model.archives.saw(fold.threads)
    }

    /// A thread's row, above the fold or in it: an archived one dimmed, with its mark (MB-638).
    private func row(_ t: ForumThread) -> some View {
        ThreadRow(thread: t, selected: nav.thread == t.id).themedRow(t.id, selection: nav.thread)
            .refTargets(t.title, ThreadRow.refs(t), live: nav.thread == t.id)   // ⌥⌘L on the selected row (MB-660)
            .opacity(t.archived == nil ? 1 : 0.6)
            .itemProvider { PanelDrag.thread(t.id) }  // onto a panel's edge: it opens beside (Tiles); the list's own drag
            .onAppear { if t.id == threads.first?.id { Perf.end("channel", "channel \(channelId): \(threads.count) threads") } }
            .threadMenu(ThreadMenuRow(t))             // Mark as Read, Mark Complete, Dismiss, Archive, Copy Link
    }

    /// Every thread in it read at once, with Undo, as its sidebar row's Mark Channel Read (MB-623).
    private func markAllRead() async { model.markRead(.channel(channelId)) }

    /// J / K, gg / G (and ⌃⌥↓ / ⌃⌥↑ from anywhere): the next thread down the list or up it, or an end.
    private func move(_ m: ListKeys.Move) {
        let listed = listed
        if let i = m.index(from: listed.firstIndex { $0.id == nav.thread }, count: listed.count) { self.listed(listed[i].id) }
    }

    /// A thread opens from the list (the engagement log).
    private func listed(_ id: Int) {
        model.engagements.note(.thread(id), .list)
        nav.show(thread: id)
    }

    /// ⌥↓ / ⌥↑: the next thread down (or up) the list with something new; past the last one, the
    /// next channel with something new.
    private func openUnread(_ step: Int) {
        let threads = listed
        let here = threads.firstIndex { $0.id == nav.thread }
        let order = step > 0 ? Array(threads[((here ?? -1) + 1)...]) : Array(threads[..<(here ?? 0)].reversed())
        if let t = order.first(where: { $0.unread > 0 }) {
            listed(t.id)
        } else if let c = model.channels.first(where: { $0.unread > 0 && $0.id != channelId }) {
            nav.sidebar = .channel(c.id)
        }
    }
}

/// The thread lists' own keys, while one has the focus: keys.toml's list.* with yours over them (J/K and
/// gg/G move, Return or I goes to the reply box, L or → to the thread's posts, H or ← to the sidebar, E is
/// Needs you's Done, / searches, ? shows every key). A key that isn't one of them goes on, so ↑↓ stay the
/// list's own.
@MainActor
enum ListKeys {
    enum Move {
        case next, previous, first, last

        /// The row it lands on, from the selected one (none: the next is the first, the previous the
        /// last); nil past an end.
        func index(from here: Int?, count: Int) -> Int? {
            let i = switch self {
            case .next: here.map { $0 + 1 } ?? 0
            case .previous: here.map { $0 - 1 } ?? count - 1
            case .first: 0
            case .last: count - 1
            }
            return (0..<count).contains(i) ? i : nil
        }
    }

    /// `picked`: a row is selected; `done`: the list has a Done (Needs you); `act`: the selected row isn't a
    /// thread's (a Needs you record, an approval), so Return does this (its button) and → has no posts to go into;
    /// `deny`: the selected row is an approval, which ⌫ denies. Held down, only J/K go on.
    /// `pinned`: the inbox's switch between what's for you and your pins (MB-849); `doneAll`: the inbox's ⌥E, which clears
    /// Asked of you.
    /// `row`: the selected row is a thread's, whose ⌘↩ and ⌘⌫ (needs.*) mark its Needs-you posts complete or dismiss
    /// them, and ⇧⌘U (list.mark_read) marks it read, as its menu does (MB-623).
    /// `mention`: the selected row shows @N, and this opens its next mention of you, as a click on @N does: ⇧↩
    /// (list.open_mention). On a thread's row without one, ⇧↩ is ↩; on a row with its own `act` (a Needs you record, an
    /// approval) it does nothing, as before (James, 649 [34618], MB-859).
    static func press(_ press: KeyPress, _ nav: Navigator, picked: Bool, move: (Move) -> Void,
                      done: (() -> Void)? = nil, act: (() -> Void)? = nil, deny: (() -> Void)? = nil,
                      pinned: (() -> Void)? = nil, doneAll: (() -> Void)? = nil, row: ThreadMenuRow? = nil,
                      mention: (() -> Void)? = nil,
                      model: AppModel? = nil) -> KeyPress.Result {
        if let row, let model, case .act(let id) = Keys.shared.pressed(in: "needs"), let act = NeedsAct(key: id) {
            let needs = model.needsItems(row)
            guard !needs.isEmpty else { return .ignored }
            if press.phase == .down { model.needs(act, needs) }
            return .handled
        }
        let outcome = Keys.shared.pressed(in: "list")
        guard case .act(let id) = outcome else { return outcome.unacted }
        if press.phase == .repeat, id != "list.next", id != "list.previous" { return .handled }
        switch id {
        case "list.next": move(.next)
        case "list.previous": move(.previous)
        case "list.first": move(.first)
        case "list.last": move(.last)
        case "list.reply" where picked: if let act { act() } else { nav.replyFocus = true }
        case "list.open_mention" where picked:      // a row with its own act (Needs you, an approval): nothing, as before
            if let mention { mention() } else if act == nil { nav.replyFocus = true } else { return .ignored }
        case "list.select_post" where picked: if act == nil { nav.postsFocus = true }   // its newest post (PostKeys.swift)
        case "list.to_sidebar": NotificationCenter.default.post(name: .keyAction, object: "focus.sidebar")
        case "list.done" where picked && done != nil: done?()
        case "list.done_all" where doneAll != nil: if press.phase == .down { doneAll?() }
        case "list.deny" where picked && deny != nil: deny?()
        case "list.pinned" where pinned != nil: pinned?()
        case "list.mark_read" where row != nil:
            guard let row, row.unread, let read = row.read else { return .ignored }
            if press.phase == .down { model?.markRead(read) }
        case "list.search": NotificationCenter.default.post(name: .focusSearch, object: nil)
        case "list.shortcuts": NotificationCenter.default.post(name: .keyMap, object: nil)
        default: return .ignored
        }
        return .handled
    }

    /// The window's next or previous thread (go.next_thread, go.previous_thread), wherever the focus is:
    /// the list in the middle column moves this way.
    static func move(_ note: Notification) -> Move? {
        switch note.object as? String {
        case "go.next_thread": .next
        case "go.previous_thread": .previous
        default: nil
        }
    }
}

extension KeyOutcome {
    /// What a place's onKeyPress returns when the key isn't one of its actions: a key a sequence took
    /// (g of gg) is spent; any other goes on.
    var unacted: KeyPress.Result {
        if case .hold = self { return .handled }
        return .ignored
    }
}

struct ChannelHeader: View {
    let channel: Channel

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            // what a topic names opens, as in a post (MB-660): its links, tasks, threads and people
            if let topic = channel.topic { Text(RefText.attributed(topic)) }
            if channel.isDM, let members = channel.members {
                Text(Self.just(members))
            }
        }
        .font(.callout).foregroundStyle(.secondary)
        .padding(.vertical, 4)
        .selectionDisabled()
    }

    /// "Just James and Loupe.", each name a link to their profile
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

    /// what the list's header names (⌥⌘L, MB-660): the channel's title
    static func title(_ channel: Channel) -> String { channel.isDM ? channel.title : "#" + (channel.name ?? channel.title) }

    /// a direct message's people (not you), and what its topic links
    static func refs(_ channel: Channel, me: Int?) -> [RefTarget] {
        var out: [RefTarget] = []
        if channel.isDM { out += (channel.members ?? []).filter { $0.id != me }.map { .member($0.handle, name: $0.name) } }
        if let topic = channel.topic { out += RefTargets.links(inPost: topic) }
        return out
    }
}

struct ThreadRow: View {
    @Environment(AppModel.self) private var model
    let thread: ForumThread
    /// the row the keys or a click are on: it shows its ids and counts, as a row under the pointer does
    var selected = false
    @State private var hovering = false

    /// Quiet at rest (MB-715, A of the design page): a dot for new, the title, the time, one line of what was said,
    /// and the badge that's yours to see to. The id and the counts show at the end of that line under the pointer or
    /// the keys, so the row never changes height.
    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            Circle().fill(thread.unread > 0 ? Tone.new : Color.clear)
                .frame(width: 7, height: 7).padding(.top, 6)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 3) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(thread.title)
                        .font(.headline.weight(thread.unread > 0 ? .semibold : .regular)).tracking(TypeStyle.headline.kern)
                        .lineLimit(2)
                        .neonGlow(.titles, when: thread.unread > 0)   // in a list, only unread ones glow
                        .accessibilityLabel(label)             // the whole row, shown or not
                    Spacer(minLength: 6)
                    ThreadBadge(thread: thread)                // its @N opens the mentions (MB-610)
                    Text(Fmt.ago(thread.lastPostAt)).font(.mono(.caption)).foregroundStyle(.secondary)
                        .accessibilityHidden(true)             // in the label
                }
                if let sync = thread.sync {
                    Label("Auto-synced from \(sync.path)", systemImage: "arrow.triangle.2.circlepath")
                        .font(.caption2.weight(.medium)).foregroundStyle(.tint).lineLimit(1)
                }
                HStack(spacing: 10) {                              // always there, so a row's height never changes
                    Text(line.isEmpty ? " " : line).font(.callout).foregroundStyle(.secondary).lineLimit(1)
                        .accessibilityHidden(true)             // in the label
                    Spacer(minLength: 0)
                    if showsDetails {
                        Group {
                            Text("#\(String(thread.id))").font(.mono(.caption))
                            if thread.replyCount > 0 { Label("\(thread.replyCount)", systemImage: "bubble.left") }
                            if thread.attachmentCount > 0 { Label("\(thread.attachmentCount)", systemImage: "paperclip") }
                        }
                        .font(.caption).foregroundStyle(.secondary).fixedSize()
                        .accessibilityHidden(true)           // in the title's label, shown or not
                    }
                    if thread.archived != nil { ArchivedMark(compact: true) }   // MB-638
                }
            }
            if let first = thread.attachments.first, let thumb = first.thumb {
                RefLink(Ref.asset(first.asset.id)) {         // the file itself, as its link in a post opens it (MB-660)
                    RemoteImage(file: thumb, maxPixel: 240)
                        .frame(width: 44, height: 44)
                        .clipShape(RoundedRectangle(cornerRadius: 6))
                }
                .help(first.asset.title)
            }
        }
        .padding(.vertical, 4)
        .onHover { hovering = $0 }
    }

    private var showsDetails: Bool { hovering || selected }

    /// The whole row for VoiceOver, with what's hidden at rest: its title, whether it's new, who spoke last, when, how
    /// many replies and files, and its number.
    private var label: String {
        var parts = [thread.title]
        if thread.unread > 0 { parts.append("\(thread.unread) new") }
        if !line.isEmpty { parts.append(line) }
        parts.append(Fmt.ago(thread.lastPostAt))
        if thread.replyCount > 0 { parts.append("\(thread.replyCount) repl\(thread.replyCount == 1 ? "y" : "ies")") }
        if thread.attachmentCount > 0 { parts.append("\(thread.attachmentCount) file\(thread.attachmentCount == 1 ? "" : "s")") }
        parts.append("number \(thread.id)")
        return parts.joined(separator: ", ")
    }

    /// What a thread's row names, for ⌥⌘L on it (MB-660): the thread, who wrote its last post (or started it), what
    /// that post links, its first file.
    static func refs(_ t: ForumThread) -> [RefTarget] {
        var out: [RefTarget] = [.thread(t.id, title: t.title)]
        if let last = t.lastPost {
            out.append(.member(last.author, name: last.authorName))
            out += RefTargets.links(inPost: last.body)
        } else if let a = t.author {
            out.append(.member(a.handle, name: a.name))
        }
        if let file = t.attachments.first { out.append(RefTarget(file.asset.title, Ref.asset(file.asset.id), symbol: "doc")) }
        return out
    }

    /// The latest post ("James: looks good"), else how the thread starts, as plain words: a heading's #s and a
    /// quote's > showed as typed
    private var line: String {
        if let last = thread.lastPost {
            let who = last.author == model.me?.handle ? "You" : last.authorName
            return "\(who): \(BoardSearch.flatten(last.body))"
        }
        return BoardSearch.flatten(thread.preview)
    }
}

// MARK: - inbox

struct InboxListView: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    @Environment(\.controlActiveState) private var active
    /// a panel now (James, thread 5179 [12954]): set true to give it the keys (the focused panel's, as you move into it)
    var asked: Binding<Bool>? = nil
    @State private var items: [InboxItem] = []
    @State private var selection: Int?
    @State private var failure: LoadFailure?
    @State private var loaded = false
    /// your pinned posts and side threads, in place of what's for you (MB-849: Pinned took Followed's place; the side
    /// threads you follow still send their replies to For you): P, or the switch on top
    @State private var pinned: Bool
    @FocusState private var listFocused: Bool

    /// `pinned`: open on the Pinned tab (renders)
    init(asked: Binding<Bool>? = nil, pinned: Bool = false) {
        self.asked = asked
        _pinned = State(initialValue: pinned)
    }

    /// your pins, newest activity first (the Pinned panel's list, in another order)
    private var pins: [PostPin] { PostPin.byActivity(model.pins.list ?? []) }
    /// Asked of you (MB-849): requests and questions, oldest first as core lists them, less those cleared here
    private var askedOfYou: [NeedsYouItem] { model.shownNeeds(model.asked ?? []) }
    /// For you's other rows: those in Asked of you show there, not again here
    private var rest: [InboxItem] {
        let asked = Set(askedOfYou.map(\.id))
        return asked.isEmpty ? items : items.filter { !asked.contains($0.message.id) }
    }

    var body: some View {
        let pins = pinned ? self.pins : []
        let askedOfYou = pinned ? [] : self.askedOfYou, rest = pinned ? [] : self.rest
        List(selection: Binding(get: { selection }, set: {
            if $0 != nil && !pinned && NSApp.currentEvent?.type == .leftMouseDown { nav.replyFocus = true }
            selection = $0
        })) {
            if pinned {
                ForEach(pins) { pin in
                    PinnedInboxRow(pin: pin)
                        .themedRow(pin.id, selection: selection, click: { open(pin) })
                        .refTargets("\(pin.authorName)'s post", pin.refs, live: selection == pin.id)   // ⌥⌘L (MB-660)
                        .itemProvider { PanelDrag.thread(pin.thread) }
                        .contextMenu {
                            Button(pin.side ? "Open Side Thread" : "Open Post") { open(pin) }
                            Divider()
                            Button("Unpin") { model.unpin(pin) }
                            Section { RefMenuItems(pin.refs) }      // what it names (MB-660)
                        }
                        .accessibilityIdentifier("pinned-\(pin.post)")
                }
            } else {
                if !model.shownApprovals().isEmpty {      // a command asking to act as you: its keys are in Needs you
                    ApprovalCards().listRowSeparator(.hidden).selectionDisabled()
                }
                if !askedOfYou.isEmpty {                  // orange, never red: lower than Needs you (MB-849)
                    Section {
                        ForEach(askedOfYou) { item in
                            NeedsYouRow(item: item, asked: true)
                                .themedRow(item.id, selection: selection, asked: true, again: { open(item) })
                                .refTargets("\(item.message.author?.name ?? "Someone")'s \(item.label.lowercased())", NeedsYouRow.refs(item),
                                            live: selection == item.id)
                                .threadMenu(ThreadMenuRow(item)) { NeedsYouRow.refs(item) }   // Mark Complete, Dismiss, its thread
                                .itemProvider { PanelDrag.thread(item.thread.id) }
                                .accessibilityIdentifier("asked-\(item.id)")
                        }
                    } header: {
                        AskedHeader(count: askedOfYou.count) { allDone(askedOfYou) }
                    }
                }
                ForEach(rest) { item in
                    let item = model.shown(item)              // marked read here: at once (MB-623)
                    let channel = model.channels.first { $0.id == item.message.channelId }?.title ?? ""
                    InboxRow(item: item, channel: channel)
                        .themedRow(item.id, selection: selection, again: { open(item) })
                        .refTargets(InboxRow.title(item), InboxRow.refs(item, channel: channel), live: selection == item.id)
                        .threadMenu(ThreadMenuRow(item))      // its thread read; if it's in your Needs you, its acts (MB-616)
                        .onAppear { if item.id == items.first?.id { Perf.end("inbox", "\(items.count) items") } }
                        .itemProvider { PanelDrag.thread(item.threadId ?? item.message.threadId ?? item.message.id) }
                }
            }
        }
        .listStyle(.inset)
        .focused($listFocused)
        .environment(\.listHasKeys, listFocused)
        .onKeyPress(phases: [.down, .repeat]) { press in
            if pinned, let result = pinKeys(press, pins) { return result }   // the Pinned panel's keys, then the list's
            var done: (() -> Void)?                                     // E clears an asked one
            if let ask = askedOfYou.first(where: { $0.id == selection }) { done = { model.needs(.complete, .post(ask.id)) } }
            return ListKeys.press(press, nav, picked: selection != nil, move: move, done: done,
                                  pinned: { switchList() }, doneAll: askedOfYou.isEmpty ? nil : { allDone(askedOfYou) },
                                  row: selectedRow, model: model)
        }
        // Today's Asked ring: For you, at Asked of you's first
        .onChange(of: model.showAsked, initial: true) { _, now in
            guard now else { return }
            model.showAsked = false
            pinned = false
            listFocused = true
            if let first = self.askedOfYou.first { selection = first.id }
        }
        // the selected one cleared (E, its menu, another device): the selection on to the next
        .onChange(of: askedOfYou.map(\.id)) { old, new in
            guard !pinned, let id = selection, !new.contains(id), let i = old.firstIndex(of: id) else { return }
            selection = new.isEmpty ? rest.first?.id : new[min(i, new.count - 1)]
        }
        .onChange(of: asked?.wrappedValue == true, initial: true) { _, now in
            guard now else { return }
            asked?.wrappedValue = false
            listFocused = true
        }
        .windowTitle("Inbox", subtitle: model.inboxUnread > 0 ? "\(model.inboxUnread) new" : "")   // not from a panel
        // the selected pin unpinned (its key, its menu, another device): the selection on to the next
        .onChange(of: pins.map(\.id)) { old, new in
            guard pinned, let id = selection, !new.contains(id), let i = old.firstIndex(of: id) else { return }
            selection = new.isEmpty ? nil : new[min(i, new.count - 1)]
        }
        .onChange(of: selection) { _, id in
            if pinned { return }                              // a pin opens on ↩ or a click, as in the Pinned panel
            if let ask = askedOfYou.first(where: { $0.id == id }) { return open(ask) }
            guard let item = items.first(where: { $0.id == id }) else { return }
            open(item)
        }
        .overlay {
            if pinned {
                if pins.isEmpty { PinnedEmpty() }
            } else if loaded && items.isEmpty && askedOfYou.isEmpty && model.shownApprovals().isEmpty {   // not over an approval's card
                ContentUnavailableView("Nothing for you yet", systemImage: "tray",
                                       description: Text("What's asked of you, mentions, direct messages, replies to you and side threads you follow show up here."))
            } else if items.isEmpty && askedOfYou.isEmpty && model.shownApprovals().isEmpty {
                if let failure { LoadFailedView(failure: failure) { await load() } } else if !loaded { LoadingView() }
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            VStack(spacing: 0) {
                Picker("Show", selection: Binding(get: { pinned }, set: { if $0 != pinned { switchList() } })) {
                    Text("For you").tag(false)
                    Text("Pinned").tag(true)
                }
                .pickerStyle(.segmented).labelsHidden()
                .padding(.horizontal, 12).padding(.vertical, 6)
                .help(Keys.shared.hint("What's for you, or your pinned posts and side threads", "list.pinned"))
                .accessibilityIdentifier("inbox-pinned")
                if pinned {
                    if model.pins.list != nil, let failure = model.pins.failure { StaleBanner(failure: failure) { await model.loadPins() } }
                } else if loaded, let failure { StaleBanner(failure: failure) { await load() } }
            }
        }
        .task(id: pinned) { if pinned { await model.loadPins() } }
        .onChange(of: model.gaps) { _, _ in if pinned { Task { await model.loadPins() } } }
        .reload(on: model.boardRev) { await load() }                    // at most every 3 s while events come (MB-311)
        .onChange(of: active) { _, now in if now == .key { Task { await load() } } }
        .onReceive(NotificationCenter.default.publisher(for: .refresh)) { _ in Task { await load() } }
        .onAppear {
            Perf.start("inbox")
            if items.isEmpty, let cached = model.inboxCache { items = cached.items }   // at once
        }
        .task {
            while !Task.isCancelled {
                await load()
                try? await Task.sleep(for: .seconds(model.liveUpdates ? 180 : 8))   // a backstop to live events (MB-311)
            }
        }
    }

    /// The next item down the list or up it, or an end: Asked of you's first, then the rest of For you.
    private func move(_ m: ListKeys.Move) {
        let ids = pinned ? pins.map(\.id) : askedOfYou.map(\.id) + rest.map(\.id)
        if let i = m.index(from: ids.firstIndex { $0 == selection }, count: ids.count) { selection = ids[i] }
    }

    /// the selected row's thread, for its keys (MB-623): an asked one's ⌘↩ and ⌘⌫ mark it complete or dismiss it
    private var selectedRow: ThreadMenuRow? {
        if pinned { return nil }
        if let ask = askedOfYou.first(where: { $0.id == selection }) { return ThreadMenuRow(ask) }
        return items.first { $0.id == selection }.map { ThreadMenuRow(model.shown($0)) }
    }

    /// ⌥E, or All Done: every one in Asked of you complete, with one Undo.
    private func allDone(_ list: [NeedsYouItem]) {
        model.needs(.complete, list.map { NeedsTarget.post($0.id) })
    }

    /// An asked one's post in its thread (a jump, PostJump), as a Needs you row opens it.
    private func open(_ item: NeedsYouItem) {
        model.engagements.note(.thread(item.thread.id), .mention)
        nav.go(PostJump(thread: item.thread.id, post: item.message.id, root: item.message.sideOf))
    }

    /// What's for you, or your pins.
    private func switchList() {
        selection = nil
        pinned.toggle()
    }

    /// In Pinned, the Pinned panel's keys (keys.toml's pinned.*): J/K and ↑↓ move, ↩ or L opens, ⌫ or ⇧P unpins, with
    /// Undo for 5 s. Nil: not one of them, so the list's go on (P back to For you, H to the sidebar, / and ?).
    private func pinKeys(_ press: KeyPress, _ pins: [PostPin]) -> KeyPress.Result? {
        let outcome = Keys.shared.pressed(in: "pinned")
        if outcome == .hold { return .handled }
        guard case .act(let id) = outcome else { return nil }
        if press.phase == .repeat, id != "pinned.next", id != "pinned.previous" { return .handled }
        let picked = pins.first { $0.id == selection }
        switch id {
        case "pinned.next": move(.next)
        case "pinned.previous": move(.previous)
        case "pinned.first": move(.first)
        case "pinned.last": move(.last)
        case "pinned.open": if let picked { open(picked) } else { return .ignored }
        case "pinned.unpin": if let picked { model.unpin(picked) } else { return .ignored }
        default: return nil
        }
        return .handled
    }

    /// A pin's post where it is (a jump, PostJump), or for a side pin its thread at the root with the side thread beside
    /// it, as the Pinned panel opens it.
    private func open(_ pin: PostPin) {
        selection = pin.id
        Task {
            guard let jump = await model.pinPlace(pin) else { return }
            model.engagements.note(.thread(jump.thread), .link)
            nav.go(jump)
        }
    }

    /// Its post (a jump, PostJump): in a side thread, the thread at its root and the side thread beside it at the post.
    private func open(_ item: InboxItem) {
        let thread = item.threadId ?? item.message.threadId ?? item.message.id
        model.engagements.note(.thread(thread), .mention)
        nav.go(PostJump(thread: thread, post: item.message.id, root: item.message.sideOf))
    }

    private func load() async {
        guard let api = model.api else { return }
        if pinned { await model.loadPins() }          // its "N new" with everything else
        else if model.asked == nil || !model.liveUpdates { await model.loadAsked() }   // then needs_you.changed keeps it
        do {
            let page = try await api.inbox()
            if page.items != items { items = page.items }
            model.inboxCache = page
            model.prefetch(threads: page.items.map { ($0.threadId ?? $0.message.threadId ?? $0.message.id, nil) })
            failure = nil
            loaded = true
            // seen while the window is in front; the unread dots stay until the next load
            if active == .key, let newest = page.items.first?.message.id, page.unread > 0 {
                try? await api.inboxSeen(upTo: newest)
                model.reloadBoardSoon()                   // the badges with everything else (MB-311)
            }
        } catch { failure = LoadFailure(error) }
    }
}

// MARK: - machines

/// What's wrong with the machines first, then each machine (the iPhone's Machines tab, here).
struct MachinesListView: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav

    var body: some View {
        ScrollViewReader { proxy in list.onChange(of: nav.machineShown, initial: true) { _, node in
            guard let node else { return }                  // a link to a node: its machine (MB-610)
            withAnimation { proxy.scrollTo("machine-\(model.machine(ofNode: node))", anchor: .top) }
            nav.machineShown = nil
        } }
    }

    private var list: some View {
        List {
            Section(model.machineProblems.isEmpty ? "Status" : "Needs attention") {
                if model.machineProblems.isEmpty {
                    if model.status != nil {
                        AllGoodRow(machines: model.machines.count)
                    } else if let error = model.statusError {
                        LoadFailedView(failure: error) { await model.refreshStatus() }
                    }
                }
                ForEach(model.machineProblems) { p in
                    if case .thread(let id, _) = p.route {
                        Button { nav.show(thread: id) } label: { MachineProblemRow(problem: p).contentShape(Rectangle()) }
                            .buttonStyle(.plain).clickable().help("Open the thread it was working in")
                    } else if p.kind == .keys {          // approved in Settings › Privacy & Security
                        Button { SettingsNav.shared.open(.security, item: SettingsItem.machineKeys.id) } label: {
                            MachineProblemRow(problem: p).contentShape(Rectangle())
                        }
                        .buttonStyle(.plain).clickable().help("Open Settings › Privacy & Security")
                    } else if let machine = p.machine {  // offline, a full disk, files that didn't publish: the machine (MB-660)
                        RefLink(Ref.machine(machine)) { MachineProblemRow(problem: p).contentShape(Rectangle()) }
                            .help("Go to \(MachineNames.shared.name(machine))")
                    } else {
                        MachineProblemRow(problem: p)
                    }
                }
            }
            UpkeepSection()
            Section("Machines") {
                if model.machines.isEmpty && model.status != nil {
                    Text("No machine has checked in yet.").foregroundStyle(.secondary)
                }
                ForEach(model.machines) { m in
                    // each row's line from its own leading edge: left to AppKit, the terminal row's started under
                    // its button's title, halfway across
                    Group {
                        MachineNodesRow(machine: m)
                        MachineUsageRows(machine: m)                 // what its agents use (resources.md §1)
                        OpenTerminalRow(machine: m)                  // MB-265: a shell there, owners only
                        DisclosureGroup("What it runs") {             // MB-32: the node, harnesses, extensions, MCP servers
                            MachinePartsList(machine: m.machine)
                        }
                        .font(.callout)
                        DisclosureGroup("Permissions") {              // MB-337: its settings.json rules
                            MachinePermissionsList(machine: m.machine)
                        }
                        .font(.callout)
                    }
                    .alignmentGuide(.listRowSeparatorLeading) { $0[.leading] }
                    .contextMenu {
                        Button("Keep Awake Settings…") {                // MB-782: its page in Settings › Machines
                            MachineSettingsNav.shared.open(m.machine)
                            SettingsNav.shared.open(.machines, item: SettingsItem.machines.id)
                        }
                    }
                    .id("machine-\(MachineNames.shared.name(m.machine))")
                }
            }
            NewAgentsSection { nav.show(thread: $0) }
        }
        .listStyle(.inset)
        // every machine with its state, for ⌥⌘L (MB-660)
        .refTargets("Machines", model.machines.map { RefTarget(model.look(machine: $0.machine), Ref.machine($0.machine)) },
                    level: .header)
        .safeAreaInset(edge: .top, spacing: 0) {
            if model.status != nil, let error = model.statusError {
                StaleBanner(failure: error) { await model.refreshStatus() }
            }
        }
        .windowTitle("Machines")                     // a panel now (5179 [12954]): not from one among others
        .onAppear { model.sawMachines() }
        .onDisappear { model.sawMachines() }
        .task {
            while !Task.isCancelled {
                await model.refreshStatus()
                await model.refreshNewAgents()
                try? await Task.sleep(for: .seconds(model.liveUpdates ? 20 : 5))   // run and job events refresh it too (MB-311)
            }
        }
    }
}

// MARK: - a click on a row

/// A click on a list's row, watched from behind it (a row's background: themedRow's `again` and `click`) before the list
/// or anything in the row has it, so a click anywhere on the row counts: its words, its padding, the list's inset at its
/// edges. A gesture on the row did this before, and any gesture there (as `.onDrag` too) took the mouse-down from the
/// list wherever the row has words: a click on them picked nothing, only one on the padding did (James, 649 [15813]).
/// - `.picked`: a click on the row while it's the picked one (James, 649 [14218]: back to its post after you'd scrolled
///   away). The pick doesn't change, so the list's onChange doesn't open it again, and this does; a first click opens it
///   through the pick, as it wasn't picked when the mouse went down. The list has the click as well.
/// - `.any`: every click on the row, which is the row's alone. A button in a row fills only its cell, and the list's
///   inset past it took clicks for nothing (Needs you in the sidebar, search's results: 649 [16071]); a panel's row in the
///   sidebar only pointed at it when the list's pick changed after the mouse-down (649 [13580]).
struct RowClick: NSViewRepresentable {
    enum When {
        case picked, any
    }

    let when: When
    let action: () -> Void

    init(_ when: When, _ action: @escaping () -> Void) {
        self.when = when
        self.action = action
    }

    func makeNSView(context: Context) -> Probe { Probe(when, action) }

    func updateNSView(_ probe: Probe, context: Context) {
        probe.when = when
        probe.action = action
    }

    final class Probe: NSView {
        var when: When
        var action: () -> Void
        private static let all = NSHashTable<Probe>.weakObjects()
        private static var watching = false

        init(_ when: When, _ action: @escaping () -> Void) {
            self.when = when
            self.action = action
            super.init(frame: .zero)
        }

        required init?(coder: NSCoder) { fatalError("not used") }

        override func hitTest(_ point: NSPoint) -> NSView? { nil }   // clicks go to the row

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if window == nil { Self.all.remove(self) } else { Self.all.add(self); Self.watch() }
        }

        /// One monitor for every list: a click on a row with a probe runs its action once the click's been handled (a
        /// picked row's), or in its place (`.any`'s). A double click's second press is the row's too, and does nothing.
        private static func watch() {
            guard !watching else { return }
            watching = true
            NSEvent.addLocalMonitorForEvents(matching: .leftMouseDown) { event in
                MainActor.assumeIsolated { () -> NSEvent? in
                    guard !event.modifierFlags.contains(.control),                                // ⌃-click: its menu
                          !PanelPickup.holds(event),             // in a panel's top band: PanelPickup's, then the row's (MB-645)
                          !ZoomedClicks.isMoved(event),          // zoomed, a copy at the moved place: not where it was pressed
                          let probe = all.allObjects.first(where: { $0.owns(event) }) else { return event }
                    switch probe.when {
                    case .picked:
                        if event.clickCount == 1, probe.picked { DispatchQueue.main.async { probe.action() } }
                        return event
                    case .any:
                        if event.clickCount == 1 { DispatchQueue.main.async { probe.action() } }
                        return nil
                    }
                }
            }
        }

        /// The click is on this probe's row, as the window hits it: not on something over the list there (the
        /// sidebar's footer, a notice).
        private func owns(_ event: NSEvent) -> Bool {
            guard event.window === window, visibleRect.contains(convert(event.locationInWindow, from: nil)),
                  let frame = window?.contentView?.superview, let hit = frame.hitTest(event.locationInWindow) else { return false }
            var row = superview
            while let v = row, !(v is NSTableRowView) { row = v.superview }
            guard let row else { return false }
            return hit.isDescendant(of: row)
        }

        /// its row is the list's picked one
        private var picked: Bool {
            var view = superview
            while let v = view, !(v is NSTableView) { view = v.superview }
            guard let table = view as? NSTableView else { return false }
            let row = table.row(for: self)
            return row >= 0 && table.isRowSelected(row)
        }
    }
}

// MARK: - needs you

/// Approvals first (a command on one of your machines asking to act as you), then decisions for you and agents'
/// questions you haven't answered, and records (a program blocked in one of your shells, a session waiting for
/// permission, a failed or done build; MB-417), newest first. An approval: Return approves (after Touch ID or your
/// password), ⌫ denies, E dismisses a decided one. A post: click to open, Return replies. A record: Return (or its
/// button) opens what it links to. Either: right-click, or ⌘↩ and ⌘⌫ on the selected one, to Mark Complete or Dismiss
/// it (MB-616), with Undo for 5 s; E marks a post or a done record complete. J/K and ↑↓ move.
struct NeedsYouListView: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    @Environment(\.openURL) private var openURL
    /// a panel now (James, thread 5179 [12954]): set true to give it the keys (the focused panel's, as you move into it)
    var asked: Binding<Bool>? = nil
    @State private var items: [NeedsYouItem] = []
    /// a row's NeedsEntry id: `post_12`, `record:mac-m4/…`, or an approval's: `approval:apr_12`
    @State private var selection: String?
    @State private var failure: LoadFailure?
    @State private var loaded = false
    @FocusState private var listFocused: Bool

    /// the posts and core's records, newest first, less those marked complete or dismissed here
    private var entries: [NeedsEntry] { model.shownNeeds(NeedsEntry.merge(posts: items, records: model.needsRecords)) }
    /// the approvals' rows, above them
    private var approvals: [Approval] { model.shownApprovals() }
    private static func row(_ a: Approval) -> String { "approval:\(a.id)" }

    /// What each row names, for ⌥⌘L and its menu (MB-660). An approval: itself, the machine it acts on, the one that asked.
    private static func refs(_ a: Approval) -> [RefTarget] {
        var out = [RefTarget("The approval", Ref.approval(a.id), symbol: "checkmark.shield"),
                   RefTarget(a.machine, Ref.machine(a.machine), symbol: "desktopcomputer")]
        if a.askedBy != a.machine, !a.askedBy.isEmpty { out.append(RefTarget(a.askedBy, Ref.machine(a.askedBy), symbol: "desktopcomputer")) }
        return out
    }

    /// A post that asks you: the post, then what it names, its thread and channel.
    private static func refs(_ item: NeedsYouItem) -> [RefTarget] {
        [RefTarget("The post", Ref.post(item.message.id, thread: item.thread.id), symbol: "text.bubble")]
            + RefTargets.post(item.message, thread: (item.thread.id, item.thread.title),
                              channel: (item.channel.id, item.channel.name.map { "#" + $0 } ?? "the channel"))
    }

    /// A record: the machine it's on, the agent it's about, the thread it opens. Not its button: that's the row's own
    /// click and its menu's first item, and as a reference it read "Open Open the terminal".
    private static func refs(_ r: NeedRecord) -> [RefTarget] {
        var out: [RefTarget] = []
        // a workflow's card: its workflow (MB-657), unless that's its own action, its menu's "Open Workflow" (MB-677)
        if r.button != nil, let workflow = WorkflowRefs.workflow(of: r) {
            out.append(RefTarget("The workflow", WorkflowRefs.url(workflow), symbol: "point.3.connected.trianglepath.dotted"))
        }
        if let machine = r.machine { out.append(RefTarget(machine, Ref.machine(machine), symbol: "desktopcomputer")) }
        if let agent = r.agent { out.append(.member(agent)) }
        if let thread = r.thread { out.append(.thread(thread, title: nil)) }
        var seen = Set<URL>()
        return out.filter { seen.insert($0.url).inserted }
    }
    /// every row's id, in order
    private var ids: [String] { approvals.map(Self.row) + entries.map(\.id) }
    /// what still waits on you: the posts and records, and the approvals not decided yet
    private var waiting: Int { approvals.filter { $0.isOpen() }.count + entries.count }

    var body: some View {
        let entries = entries
        List(selection: Binding(get: { selection }, set: {
            if let id = $0, id.hasPrefix("post_"), NSApp.currentEvent?.type == .leftMouseDown { nav.replyFocus = true }
            selection = $0
        })) {
            if !model.waitingDevices.isEmpty {        // one of your devices waiting to be let in (N3)
                DeviceWaitingCards().listRowSeparator(.hidden).selectionDisabled()
            }
            ForEach(approvals) { a in
                ApprovalCard(approval: a, selected: selection == Self.row(a) && listFocused)
                    .tag(Self.row(a))
                    .listRowSeparator(.hidden)
                    .refTargets("The approval", Self.refs(a), live: selection == Self.row(a))
                    .contextMenu {
                        if a.isOpen() {
                            Button("Approve") { model.approvalPress = ApprovalPress(.approve, a.id); selection = Self.row(a) }
                            Button("Deny", role: .destructive) { model.approvalPress = ApprovalPress(.deny, a.id); selection = Self.row(a) }
                        } else {
                            Button("Dismiss") { model.dismissApproval(a.id) }
                        }
                        Divider()
                        RefMenuItems(Array(Self.refs(a).dropFirst()))   // its machines (MB-660)
                    }
            }
            ForEach(entries) { entry in
                Group {
                    switch entry {
                    case .post(let item):
                        NeedsYouRow(item: item).themedRow(entry.id, selection: selection, lit: true, again: { open(item) })
                            .refTargets("\(item.message.author?.name ?? "Someone")'s post", Self.refs(item), live: selection == entry.id)
                            .contextMenu { NeedsMenuItems(target: .post(item.id)) }
                    case .record(let record):
                        NeedsRecordRow(record: record) { openURL($0) }.themedRow(entry.id, selection: selection)
                            .refTargets(record.title ?? "The record", Self.refs(record), live: selection == entry.id)
                            .contextMenu {
                                if let button = record.button {
                                    Button(button.label) { pressRecord(record, button.url) }
                                    Divider()
                                } else if let workflow = WorkflowRefs.workflow(of: record) {     // its chip's (MB-657)
                                    Button("Open Workflow") { openURL(WorkflowRefs.url(workflow)) }
                                    Divider()
                                }
                                NeedsMenuItems(target: .record(record))
                                let refs = Self.refs(record)
                                if !refs.isEmpty {                  // no divider after its acts when it names nothing
                                    Divider()
                                    RefMenuItems(refs)              // its machine, agent, thread (MB-660)
                                }
                            }
                    }
                }
                .onAppear { if entry.id == entries.first?.id { Perf.end("needs-you", "\(entries.count) items") } }
            }
        }
        .listStyle(.inset)
        .focused($listFocused)
        .environment(\.listHasKeys, listFocused)
        .windowTitle("Needs you", subtitle: waiting == 0 ? "" : "\(waiting) waiting")   // not from a panel among others
        .onChange(of: selection) { _, id in
            guard let item = entries.first(where: { $0.id == id })?.post else { return }   // a record has no thread
            open(item)
        }
        // the selected one marked complete or dismissed (its keys, its menu, its banner): the selection on to the next
        .onChange(of: entries.map(\.id)) { old, new in
            guard let id = selection, !new.contains(id), let i = old.firstIndex(of: id),
                  let gone = NeedsTarget(entry: id), model.hidesNeeds(gone) else { return }
            selection = new.isEmpty ? nil : new[min(i, new.count - 1)]
        }
        .onKeyPress(phases: [.down, .repeat]) { press in
            // ⌘↩ marks the selected one complete, ⌘⌫ dismisses it (keys.toml's needs.*, MB-616)
            if case .act(let id) = Keys.shared.pressed(in: "needs"), let act = NeedsAct(key: id),
               let picked = entries.first(where: { $0.id == selection }) {
                if press.phase == .down { model.needs(act, NeedsTarget(picked)) }
                return .handled
            }
            if let a = approvals.first(where: { Self.row($0) == selection }) {      // Return approves, ⌫ denies
                let open = a.isOpen()
                return ListKeys.press(press, nav, picked: true, move: move,
                                      done: open ? nil : { model.dismissApproval(a.id) },
                                      act: { if open { model.approvalPress = ApprovalPress(.approve, a.id) } },
                                      deny: open ? { model.approvalPress = ApprovalPress(.deny, a.id) } : nil)
            }
            let picked = entries.first { $0.id == selection }
            // ↩: its button, else a workflow's card its workflow, as its chip opens it (MB-657)
            let act = picked?.record.map { record -> () -> Void in {
                if let b = record.button { pressRecord(record, b.url) }
                else if let workflow = WorkflowRefs.workflow(of: record) { openURL(WorkflowRefs.url(workflow)) }
            } }
            return ListKeys.press(press, nav, picked: picked != nil, move: move, done: picked.flatMap(doneAction), act: act)
        }
        .onChange(of: asked?.wrappedValue == true, initial: true) { _, now in
            guard now else { return }
            asked?.wrappedValue = false
            listFocused = true
        }
        .overlay {
            if loaded && ids.isEmpty {
                ContentUnavailableView("Nothing needs you", systemImage: "checkmark.circle",
                                       description: Text("Decisions for you, agents' questions you haven't answered, and what's blocked or failed on your machines show up here."))
            } else if ids.isEmpty {
                if let failure { LoadFailedView(failure: failure) { await load() } } else if !loaded { LoadingView() }
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            if loaded, let failure { StaleBanner(failure: failure) { await load() } }
        }
        .reload(on: model.boardRev) { await load() }                    // at most every 3 s while events come (MB-311)
        .onReceive(NotificationCenter.default.publisher(for: .refresh)) { _ in
            Task { await load() }
            Task { await model.loadNeedsRecords() }                     // asked for only here: the events bring them
            Task { await model.loadApprovals() }                        // and these
        }
        .onAppear {
            Perf.start("needs-you")
            if items.isEmpty, let cached = model.needsYouCache { items = cached }   // at once
        }
        .task {
            while !Task.isCancelled {
                await load()
                try? await Task.sleep(for: .seconds(model.liveUpdates ? 180 : 8))   // a backstop to live events (MB-311)
            }
        }
    }

    /// The next item down the list or up it, or an end.
    private func move(_ m: ListKeys.Move) {
        let ids = ids
        if let i = m.index(from: ids.firstIndex { $0 == selection }, count: ids.count) { selection = ids[i] }
    }

    /// E on the selected row: Mark Complete for a post or a done record; nothing for a blocked or failed one (⌘⌫
    /// dismisses it).
    /// a record's button by its menu or ↩: its link, and an agent's call's Join joins it too (VOICE-25)
    private func pressRecord(_ record: NeedRecord, _ url: URL) {
        openURL(url)
        if let call = record.call { CallToggle.join(call, model: model) }
    }

    private func doneAction(_ entry: NeedsEntry) -> (() -> Void)? {
        if case .record(let record) = entry, !record.isDone { return nil }
        return { model.needs(.complete, NeedsTarget(entry)) }
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            let fresh = try await api.needsYou()
            if fresh != items { items = fresh }
            model.needsYouCache = fresh
            model.prefetch(threads: fresh.map { ($0.thread.id, nil) })
            failure = nil
            loaded = true
        } catch { failure = LoadFailure(error) }
    }

    /// Its post (a jump, PostJump): in a side thread, the thread at its root and the side thread beside it at the post.
    private func open(_ item: NeedsYouItem) {
        model.engagements.note(.thread(item.thread.id), .mention)
        nav.go(PostJump(thread: item.thread.id, post: item.message.id, root: item.message.sideOf))
    }

}

struct InboxRow: View {
    /// who you are: a mention of you in the post is red, as in the thread
    @Environment(AppModel.self) private var model: AppModel?
    let item: InboxItem
    let channel: String

    var body: some View {
        let m = item.message
        HStack(alignment: .top, spacing: 10) {
            if let handle = m.author?.handle, !handle.isEmpty {     // the face opens its profile (MB-660)
                RefLink(Ref.member(handle)) { Avatar(member: m.author, size: 28) }.help("@\(handle)'s profile")
            } else {
                Avatar(member: m.author, size: 28)
            }
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 5) {
                    Image(systemName: icon).font(.caption2).foregroundStyle(InboxWhy.tone(item.why))
                    // what it is, whole, with its channel where that fits too: cut as one, a narrow list read
                    // "New in your threa…"
                    ViewThatFits(in: .horizontal) {
                        Text(InboxWhy.showsChannel(item.why) ? "\(kind) in \(channel)" : kind).fixedSize()
                        Text(kind).fixedSize()
                        Text(kind).lineLimit(1)
                    }
                    .font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                    Spacer(minLength: 4)
                    Text(Fmt.ago(m.createdAt)).font(.mono(.caption)).foregroundStyle(.secondary).fixedSize()
                    if item.unread { UnreadDot() }
                }
                if let title = item.threadTitle {
                    (Text(title) + Text(" ") + Text("#\(item.threadId ?? m.threadId ?? m.id)").font(.mono(.body)).foregroundStyle(.secondary))
                        .fontWeight(.semibold).lineLimit(1)
                }
                (Text(m.author?.name ?? "Someone").fontWeight(.medium).foregroundStyle(.primary)
                 + Text(m.body.isEmpty ? "" : "  ") + Text(MessageText.attributed(BoardSearch.flatten(m.body), me: model?.me?.handle)).foregroundStyle(.secondary))
                    .font(.callout).lineLimit(2)
                if m.attachmentCount > 0 {
                    Label("\(m.attachmentCount) attachment\(m.attachmentCount == 1 ? "" : "s")", systemImage: "paperclip")
                        .font(.caption).foregroundStyle(.secondary)
                }
            }
        }
        .padding(.vertical, 4)
    }

    private var icon: String { InboxWhy.icon(item.why) }

    /// what ⌥⌘L says it's of: "Loupe's post"
    static func title(_ item: InboxItem) -> String { "\(item.message.author?.name ?? "Someone")'s post" }

    /// What the row names, for ⌥⌘L (MB-660): the post's own references, its thread and its channel.
    static func refs(_ item: InboxItem, channel: String) -> [RefTarget] {
        let m = item.message
        let thread = item.threadId ?? m.threadId ?? m.id
        return [RefTarget("The post", Ref.post(m.id, thread: thread), symbol: "text.bubble")]
            + RefTargets.post(m, thread: (thread, item.threadTitle), channel: (m.channelId, channel))
    }

    /// why it's here (Support/Replies.swift), and a side thread's post says so
    private var kind: String {
        let why = InboxWhy.label(item.why)
        return item.message.sideOf != nil && item.why != "side" ? "\(why) in a side thread" : why
    }
}

// MARK: - search

/// ⌘F: the tasks that matched (a ref typed whole, AGC-16, is that task, first; James, thread 9495 [16508]), the threads
/// that matched, best first, each opening at its matching post, then files by name; the filter chips on top
/// (Support/Search.swift). By keys: Return in the search field opens the top row with the keys in the list, ↓ there (or
/// ⌥⌘2) gives the list the keys (SearchFieldKeys), ↑↓ and J/K pick through every section, Return opens the picked row; a
/// click anywhere on a row opens it.
struct SearchResultsView: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    let query: String
    @State private var results: SearchResults?
    @State private var shownFor = ""
    @State private var error: LoadFailure?
    @State private var picked: Row?
    /// Return in the field before its results came: the top row opens once they do
    @State private var openWhenAnswered = false
    /// the row Return in the field opens once the list has the keys: opened while the field still had them (or the same
    /// moment they moved), a task's card left SwiftUI applying nothing more, in this window or any other (keys-smoke, 21
    /// Oct: focus, the card's own load, later checks' windows); from the list's own keys it never did
    @State private var opening: Row?
    @FocusState private var listFocused: Bool

    /// A row to pick and open. By values of their own: by their ids, thread 1 and file 1 were one row to the list, so the
    /// Files section drew the thread again.
    enum Row: Hashable {
        case task(PostTask), thread(SearchHit), file(Int)
    }

    var body: some View {
        @Bindable var nav = nav
        let hits = results.map(BoardSearch.hits) ?? []
        let words = BoardSearch.words(shownFor)
        List(selection: $picked) {
            if let results {
                if let tasks = results.tasks, !tasks.isEmpty {
                    Section(tasks.count == 1 ? "1 task" : "\(tasks.count) tasks") {
                        ForEach(tasks, id: \.self) { task in row(.task(task)) { SearchTaskRow(task: task, words: words) } }
                    }
                }
                if !hits.isEmpty {
                    Section(hits.count == 1 ? "1 thread" : "\(hits.count) threads") {
                        ForEach(hits, id: \.self) { hit in
                            row(.thread(hit)) { SearchHitRow(hit: hit, words: words, channel: channel(hit.channelId), me: model.me) }
                                .refTargets(hit.title, SearchHitRow.refs(hit, channel: channel(hit.channelId)),
                                            live: picked == .thread(hit))      // ⌥⌘L on the picked hit (MB-660)
                                .threadMenu(ThreadMenuRow(hit, known: model.known(hit))) {   // MB-623
                                    SearchHitRow.refs(hit, channel: channel(hit.channelId))   // what it names (MB-660)
                                }
                        }
                    }
                }
                if !results.assets.isEmpty {
                    Section("Files") {
                        ForEach(results.assets, id: \.self) { a in
                            row(.file(a.id)) {
                                HStack(spacing: 10) {
                                    RemoteImage(file: a.latest?.thumb, maxPixel: 160)
                                        .frame(width: 36, height: 36).clipShape(RoundedRectangle(cornerRadius: 5))
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(a.title).font(.callout.weight(.medium)).lineLimit(1)
                                        Text(a.path).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                                    }
                                    Spacer()
                                    KindBadge(kind: a.kind)
                                }
                            }
                        }
                    }
                }
            }
        }
        .listStyle(.inset)
        .focused($listFocused)
        .environment(\.listHasKeys, listFocused)
        .onKeyPress(phases: [.down, .repeat]) {          // ↑↓ are the list's own; Return opens the picked row
            ListKeys.press($0, nav, picked: picked != nil, move: move, act: { if let picked { open(picked) } },
                           row: pickedRow, model: model)
        }
        // ⌥⌘2, ↓ in the search field, Esc in a reply box; not one left from before the results showed (Esc in a reply box
        // with Today in the middle), which took the keys from the field at the first letter typed
        .onAppear { nav.listFocus = false }
        .onChange(of: nav.listFocus) { _, now in
            guard now else { return }
            nav.listFocus = false
            takeKeys()
        }
        .onChange(of: shownFor) { _, now in               // core's answer drawn: a Return before it opens its top row
            guard openWhenAnswered, now == asked, let top = rows.first else { return }
            openWhenAnswered = false
            openFirst(top)
        }
        .onChange(of: listFocused) { _, now in
            nav.keys(in: .list, now)
            if now, let row = opening {
                opening = nil
                DispatchQueue.main.async { open(row) }   // once the list's focus is in, as ↓ and Return there open it
            }
        }
        .background(SearchFieldKeys(down: { takeKeys() }, enter: { returned() }))
        .safeAreaInset(edge: .top, spacing: 0) {
            SearchChips(query: $nav.search, members: model.members, channels: model.channels, me: model.me)
                .padding(.vertical, Space.s)
                .background(.bar)
        }
        .navigationTitle("Search")
        .overlay {
            if let error, results == nil {
                LoadFailedView(failure: error) { await search() }
            } else if let results, results.messages.isEmpty && results.assets.isEmpty && (results.tasks ?? []).isEmpty {
                ContentUnavailableView.search(text: BoardSearch.text(query).isEmpty ? query : BoardSearch.text(query))
            } else if results == nil {
                MarkLoader()
            }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {     // results for an earlier query, and why
            if let error, results != nil { StaleBanner(failure: error) { await search() } }
        }
        .task(id: asked) {
            openWhenAnswered = false                      // a Return was for the words before these
            try? await Task.sleep(for: .milliseconds(250))   // wait for typing to pause
            guard !Task.isCancelled else { return }
            await search()
        }
    }

    private var asked: String { query.trimmingCharacters(in: .whitespaces) }

    /// the picked row's thread, for its keys (MB-623)
    private var pickedRow: ThreadMenuRow? {
        guard case .thread(let hit)? = picked else { return nil }
        return ThreadMenuRow(hit, known: model.known(hit))
    }

    /// every row, in the order they're drawn: tasks, threads, files
    private var rows: [Row] {
        guard let results else { return [] }
        return (results.tasks ?? []).map(Row.task) + BoardSearch.hits(results).map(Row.thread) + results.assets.map { Row.file($0.id) }
    }

    /// A row: picked by the keys, opened by Return, or by a click anywhere on it, its edges too (RowClick).
    private func row<Label: View>(_ row: Row, @ViewBuilder label: () -> Label) -> some View {
        Button { open(row) } label: { label().contentShape(Rectangle()) }
            .buttonStyle(.plain).clickable()
            .themedRow(row, selection: picked, click: { open(row) })
    }

    private func search() async {
        let q = asked
        guard !q.isEmpty, let api = model.api else { return }
        do {
            let found = try await api.search(q, limit: 60)
            guard q == asked else { return }
            results = found
            shownFor = q
            error = nil
            if let p = picked, !rows.contains(p) { picked = nil }
            // a Return before this answer opens its top row once the list has drawn it (shownFor's onChange): picked in
            // the same update as the answer, a row the list didn't have yet, SwiftUI applied nothing more after
            // (keys-smoke, 21 Oct)
        } catch is CancellationError {
        } catch {
            if (error as? URLError)?.code == .cancelled { return }
            self.error = LoadFailure(error)
        }
    }

    /// The list takes the keys with `row` picked, else the one picked, else the top one.
    private func takeKeys(_ row: Row? = nil) {
        if let row { picked = row } else if !rows.contains(where: { $0 == picked }) { picked = rows.first }
        listFocused = true
    }

    /// Return in the search field: the list takes the keys and its top row opens once they're there, now or once core
    /// answers what's typed.
    private func returned() {
        if shownFor == asked, let top = rows.first { openFirst(top) } else { openWhenAnswered = true }
    }

    private func openFirst(_ top: Row) {
        if listFocused {
            takeKeys(top)
            open(top)
        } else {
            opening = top                                 // opened by listFocused's onChange
            takeKeys(top)
        }
    }

    /// J / K, gg / G: the next row down the list or up it, through every section, or an end.
    private func move(_ m: ListKeys.Move) {
        let rows = self.rows
        if let i = m.index(from: rows.firstIndex { $0 == picked }, count: rows.count) { picked = rows[i] }
    }

    /// A row opens (Return on it, a click, the top one after Return in the field). The pick is the keys' (takeKeys, ↑↓): a
    /// click's runs in the mouse-down, and a pick changed there left later lists and windows undrawn (keys-smoke, 21 Oct)
    private func open(_ row: Row) {
        switch row {
        case .task(let task):                             // its card over the thread, as a tapped ref (pointman://item/AGC-16)
            model.engagements.note(task.route, .search, query: shownFor)
            nav.open(task.route)
        case .thread(let hit):
            model.engagements.note(.thread(hit.thread), .search, query: shownFor)
            if let jump = hit.jump { nav.go(jump) } else { nav.show(thread: hit.thread) }
        case .file(let id):
            nav.open(.asset(id))
        }
    }

    private func channel(_ id: Int) -> String {
        guard let c = model.channels.first(where: { $0.id == id }) else { return "" }
        return c.isDM ? c.title : "#\(c.name ?? c.title)"
    }
}

/// ↓ and Return in the board's search field: ↓ gives its results the keys (`down`), Return opens their top row (`enter`).
/// The field is AppKit's (`.searchable`): no SwiftUI handler hears its keys, and onSubmit(of: .search) never came from it
/// (keys-smoke, 21 Oct). A keyDown monitor while the results show, for their window alone.
struct SearchFieldKeys: NSViewRepresentable {
    let down: () -> Void
    let enter: () -> Void

    func makeNSView(context: Context) -> Probe { Probe(down, enter) }
    func updateNSView(_ probe: Probe, context: Context) {
        probe.down = down
        probe.enter = enter
    }

    final class Probe: NSView {
        var down: () -> Void
        var enter: () -> Void
        private var monitor: Any?

        init(_ down: @escaping () -> Void, _ enter: @escaping () -> Void) {
            self.down = down
            self.enter = enter
            super.init(frame: .zero)
        }

        required init?(coder: NSCoder) { fatalError("not used") }

        override func hitTest(_ point: NSPoint) -> NSView? { nil }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if let monitor { NSEvent.removeMonitor(monitor) }
            monitor = nil
            guard window != nil else { return }
            monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
                guard let self, let window = self.window, event.window === window,
                      event.modifierFlags.isDisjoint(with: [.command, .option, .control, .shift]),
                      let editor = window.firstResponder as? NSTextView, editor.isFieldEditor,
                      editor.delegate is NSSearchField else { return event }
                switch event.keyCode {
                case 125: self.down()                         // ↓
                case 36, 76: self.enter()                     // Return, and Enter on the keypad
                default: return event
                }
                return nil
            }
        }
    }
}
