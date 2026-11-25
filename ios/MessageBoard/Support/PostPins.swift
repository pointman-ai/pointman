import SwiftUI

// Pinned posts and threads (MB-624; James, channel 649 [19387]: "it retains a different message color in chats, and
// is added to a "Pinned" section which can be added to the user's Today tab and a new "Pinned" panel"). Yours alone,
// like bookmarks (docs/dev/pins.md): a post, or a thread's root with its thread. Pin and Unpin are on a post's
// menu (right-click, a long press) and on the Mac's selected post (keys.toml's post.pin and post.pin_side). Each goes to
// core at once, with Undo for 5 s; if core doesn't take it, it's back as it was, with core's words. A pinned post is
// drawn in the theme's pinned tint (hues.pinned) with a pin over it, in channels and threads. The Pinned list,
// newest first: the Mac's panel, the iPad's tile, the iPhone's tab or its sheet, and pointman://pinned. Core's
// pin.added and pin.removed keep your devices in step. AppModel.pins keeps them; these are its words and views. Shared
// with the Mac.

/// How a post is pinned: alone, or with its thread (PostOut.pinned).
enum PinKind: String, Codable, Hashable, Sendable {
    case post
    case thread
}

/// One of your pins, as core lists it (PostPin, with what its answer links): what its row shows, and where it opens.
struct PostPin: Identifiable, Hashable, Sendable {
    let post: Int
    let channel: Int
    let oldChannel: Int?
    let thread: Bool
    /// when you pinned it
    let pinnedAt: Double
    /// who wrote it: their handle (nil: someone who's gone), and how core names them
    let author: String?
    let authorLabel: String
    /// its text on one line, at most 200 characters; empty once it's deleted
    let excerpt: String
    /// its thread's title and its channel ("#board-eng", "a DM"), as core names them for you
    let channelTitle: String
    let oldChannelName: String
    /// deleted since (or its thread or channel is): its row says so, and it's still yours to unpin
    let missing: Bool
    /// its newest activity, its thread's newest reply else the post's own time (core's active_at, MB-849); nil from
    /// a core before it
    var activeAt: Double? = nil
    /// replies by others in its thread past where you've read it (core's unread, MB-849)
    var unread = 0

    var id: Int { post }
    var kind: PinKind { thread ? .thread : .post }

    /// what the Inbox's Pinned tab sorts by, newest first: its activity, else when you pinned it
    var active: Double { activeAt ?? pinnedAt }

    /// The Inbox's Pinned tab's title for it (MB-849): its channel's title, else its words.
    var title: String {
        if !channelTitle.isEmpty { return channelTitle }
        return missing ? "Deleted post" : excerpt
    }

    /// Under the title in the Inbox's Pinned tab: what it is, where, and when it was last active ("thread ·
    /// #board-eng · 4 min. ago").
    var meta: String {
        [missing ? "deleted post" : thread ? "side thread" : "post", oldChannelName, Fmt.ago(active)]
            .filter { !$0.isEmpty }.joined(separator: " · ")
    }

    /// For VoiceOver in the Inbox's Pinned tab: its title, how many are new, what it is, by whom, where and when.
    var spokenInInbox: String {
        var parts = [title]
        if unread > 0 { parts.append("\(unread) new") }
        parts.append(missing ? "deleted post" : "\(thread ? "pinned side thread" : "pinned post") by \(authorName): \(excerpt)")
        if !oldChannelName.isEmpty { parts.append("in \(oldChannelName)") }
        parts.append("active \(Fmt.ago(active))")
        return parts.joined(separator: ", ")
    }

    /// Pins by their newest activity, newest first (the Inbox's Pinned tab, MB-849); the same activity keeps the
    /// newest pin first, as core lists them.
    static func byActivity(_ pins: [PostPin]) -> [PostPin] {
        pins.enumerated().sorted { a, b in
            a.element.active != b.element.active ? a.element.active > b.element.active : a.offset < b.offset
        }.map(\.element)
    }

    /// Its author's name, as the app knows them, else as core wrote them (`@loupe`).
    var authorName: String { author.flatMap { Directory.shared.member($0)?.name } ?? authorLabel }

    /// Under its text: its thread and channel, and that it's pinned with its thread.
    var place: String {
        ([channelTitle, oldChannelName].filter { !$0.isEmpty }.joined(separator: " · ")) + (thread ? " · with its side thread" : "")
    }

    /// What it names, for its row's menu and the selection's references (MB-660): its author, its thread, its channel
    /// and the links in its text.
    @MainActor
    var refs: [RefTarget] {
        var out: [RefTarget] = []
        if let author { out.append(.member(author, name: authorName)) }
        out.append(.channel(channel, title: channelTitle))
        if let oldChannel { out.append(.oldChannel(oldChannel, name: oldChannelName)) }
        return out + (missing ? [] : RefTargets.links(inPost: excerpt))
    }

    /// For VoiceOver: what it is, by whom and where.
    var spoken: String {
        "\(missing ? "Deleted post" : excerpt), by \(authorName), in \(place), pinned \(Fmt.ago(pinnedAt))"
    }

    init(post: Int, channel: Int, oldChannel: Int?, thread: Bool, pinnedAt: Double, author: String?, authorLabel: String,
         excerpt: String, channelTitle: String, oldChannelName: String, missing: Bool) {
        self.post = post
        self.channel = channel
        self.oldChannel = oldChannel
        self.thread = thread
        self.pinnedAt = pinnedAt
        self.author = author
        self.authorLabel = authorLabel
        self.excerpt = excerpt
        self.channelTitle = channelTitle
        self.oldChannelName = oldChannelName
        self.missing = missing
    }

    /// Core's pin, its author, thread and channel named from `linked`; nil without a post and a thread it can be opened
    /// by. Someone who's gone isn't in `linked`; a deleted post's pin is `missing`, its excerpt empty.
    init?(_ p: Components.Schemas.PostPin, linked: Linked) {
        guard let post = p.post?.number, let channel = p.channel?.number else { return nil }
        let author = linked.member(p.author)?.handle
        let oldChannel = linked.oldChannel(p.oldChannel)
        self.init(post: post, channel: channel, oldChannel: p.oldChannel?.number, thread: p.thread ?? false,
                  pinnedAt: BoardV1.seconds(p.pinnedAt) ?? 0,
                  author: author, authorLabel: author.map { "@\($0)" } ?? "someone who's gone", excerpt: p.excerpt ?? "",
                  channelTitle: linked.channel(p.channel)?.title ?? "",
                  oldChannelName: oldChannel.map { BoardV1.word($0.kind, "KIND_") == "dm" ? "a DM" : "#\($0.name ?? "")" } ?? "",
                  missing: p.missing ?? false)
        activeAt = BoardV1.seconds(p.activeAt)            // the Inbox's Pinned tab's order and "N new" (MB-849)
        unread = Int(p.unread ?? 0)
    }

    /// The row a pin made here shows until core's comes back: from the post, its thread and channel as the app has them.
    @MainActor init(_ m: Message, thread: Bool, model: AppModel) {
        let channel = m.channelId ?? m.id
        let oldChannel = model.oldChannels.first { $0.id == m.oldChannelId } ?? Directory.shared.oldChannel(m.oldChannelId)
        self.init(post: m.id, channel: channel, oldChannel: m.oldChannelId, thread: thread, pinnedAt: Date().timeIntervalSince1970,
                  author: m.author?.handle, authorLabel: m.author.map { "@\($0.handle)" } ?? "someone who's gone",
                  excerpt: Self.excerpt(m.body), channelTitle: model.knownChannel(channel)?.title ?? m.title ?? "",
                  oldChannelName: oldChannel.map { $0.isDM ? "a DM" : "#\($0.name ?? $0.title)" } ?? "", missing: m.deleted)
    }

    /// A post's text on one line, at most 200 characters, as core's excerpt is.
    static func excerpt(_ body: String) -> String {
        let line = body.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        guard line.count > 200 else { return line }
        return String(line.prefix(199)).trimmingCharacters(in: .whitespaces) + "…"
    }
}

/// Your pins as this app has them: core's list, and what's been pinned or unpinned since, here or on another device.
@MainActor @Observable final class PinStore {
    /// A post pinned (`kind`) or unpinned (nil) here or by an event: over what its post said when it was drawn.
    struct Mark: Equatable {
        let kind: PinKind?
    }

    /// The newest act while its Undo is offered: what it was, and the row to put back.
    struct Undo: Identifiable, Equatable {
        let id = UUID()
        let post: Int
        let was: PinKind?
        let now: PinKind?
        let row: PostPin?

        var said: String {
            switch now {
            case .post?: "Pinned"
            case .thread?: "Pinned with its side thread"
            case nil: "Unpinned"
            }
        }
    }

    /// core's list, newest first, with what's changed since; nil until it's asked for
    private(set) var list: [PostPin]?
    /// the list is every pin of yours (not cut at `API.pins`' most): what isn't in it isn't pinned
    private(set) var whole = false
    private(set) var marks: [Int: Mark] = [:]
    private(set) var undo: Undo?
    var failure: LoadFailure?
    /// this board has no pins (a core before MB-624): the menus leave Pin out
    var missing = false
    /// how long Undo is offered (tests shorten it)
    @ObservationIgnored var undoFor: Duration = .seconds(5)
    /// another board signed in to since: an answer on its way from the last one is dropped
    @ObservationIgnored private(set) var board = 0
    /// each post's calls, one after another: Undo's call goes after the act's, never before it
    @ObservationIgnored var calls: [Int: Task<Void, Never>] = [:]

    /// How it's pinned now: what was done here or came in an event, else your list when it's whole, else its post's
    /// own word (core's `pinned`; nil from a core before MB-624).
    func kind(of m: Message) -> PinKind? {
        if let mark = marks[m.id] { return mark.kind }
        if whole, let list { return list.first { $0.post == m.id }?.kind }
        return m.pinned
    }

    /// what's been done to it here or elsewhere since it was drawn; nil: nothing
    func mark(_ post: Int) -> Mark? { marks[post] }

    func row(_ post: Int) -> PostPin? { list?.first { $0.post == post } }

    /// It's pinned (`kind`, with its row) or unpinned (nil): its tint and the list follow at once.
    func set(_ post: Int, _ kind: PinKind?, row: PostPin?) {
        marks[post] = Mark(kind: kind)
        guard var l = list else { return }
        l.removeAll { $0.post == post }
        if kind != nil, let row {
            l.insert(row, at: l.firstIndex { $0.pinnedAt < row.pinnedAt } ?? l.count)
        }
        if l != list { list = l }
    }

    /// The list as core sent it. What's been done since it was asked stays (`marks`), so an act on its way isn't undone.
    func took(_ pins: [PostPin], whole: Bool) {
        var l = pins
        for (post, mark) in marks {
            guard let kind = mark.kind else { l.removeAll { $0.post == post }; continue }
            guard let mine = row(post), mine.kind == kind else { continue }
            if let i = l.firstIndex(where: { $0.post == post }) {
                if l[i].kind != kind { l[i] = mine }
            } else {
                l.insert(mine, at: l.firstIndex { $0.pinnedAt < mine.pinnedAt } ?? l.count)
            }
        }
        if l != list { list = l }
        self.whole = whole
        failure = nil
    }

    /// Undo offered for this act, for `undoFor`.
    func offer(_ u: Undo) {
        undo = u
        let wait = undoFor
        Task { [weak self] in
            try? await Task.sleep(for: wait)
            if self?.undo?.id == u.id { self?.undo = nil }
        }
    }

    func dropUndo(_ u: Undo? = nil, post: Int? = nil) {
        guard let now = undo else { return }
        if u == nil && post == nil || now.id == u?.id || now.post == post { undo = nil }
    }

    /// Too far behind on the events (a gap): what was marked may have moved; the list is asked again.
    func gap() {
        marks = [:]
        whole = false
    }

    /// Another board, or none.
    func forget() {
        board += 1
        list = nil
        whole = false
        marks = [:]
        undo = nil
        failure = nil
        missing = false
        calls = [:]
    }
}

extension AppModel {
    /// Your pins from core: all of them (at most `API.pins`' most), newest first.
    func loadPins() async {
        guard let api else { return }
        let board = pins.board
        do {
            let got = try await api.pins()
            guard board == pins.board else { return }
            pins.took(got.pins, whole: got.all)
        } catch {
            guard board == pins.board else { return }
            if let e = error as? BoardV1.Failure, Self.noRoute(e) { pins.missing = true }
            pins.failure = LoadFailure(error)
        }
    }

    /// Pins the post (`.side`: with its thread) or unpins it (nil): at once here, then core, with Undo for 5 s
    /// (`undo` false: Undo's own call).
    func pin(_ m: Message, _ kind: PinKind?, undo: Bool = true) {
        pin(post: m.id, kind, was: pins.kind(of: m), row: kind.map { PostPin(m, thread: $0 == .thread, model: self) }, undo: undo)
    }

    /// Unpins one of the list's.
    func unpin(_ p: PostPin) {
        pin(post: p.post, nil, was: pins.mark(p.post).map(\.kind) ?? p.kind, row: nil, undo: true)
    }

    private func pin(post: Int, _ kind: PinKind?, was: PinKind?, row: PostPin?, undo: Bool) {
        guard api != nil, kind != was else { return }
        let old = pins.row(post)
        pins.set(post, kind, row: row)
        if undo { pins.offer(PinStore.Undo(post: post, was: was, now: kind, row: old)) } else { pins.dropUndo(post: post) }
        let before = pins.calls[post], board = pins.board
        pins.calls[post] = Task { [weak self] in
            await before?.value
            await self?.sendPin(post, kind, was: was, row: old, board: board)
        }
    }

    /// Undo, while it's offered: back as it was, and core told so (after the act's own call).
    func undoPin(_ u: PinStore.Undo) {
        pins.dropUndo(u)
        pin(post: u.post, u.was, was: u.now, row: u.row, undo: false)
    }

    /// The call. Core took it: a pin's row is core's now. An unpin core says wasn't pinned: unpinned all the same.
    /// Anything else: back as it was, unless it was changed again since, saying why in core's words.
    private func sendPin(_ post: Int, _ kind: PinKind?, was: PinKind?, row: PostPin?, board: Int) async {
        guard let api, board == pins.board else { return }
        do {
            if let kind {
                let pin = try await api.pin(post, thread: kind == .thread)
                guard board == pins.board, pins.mark(post)?.kind == kind else { return }
                if let pin { pins.set(post, kind, row: pin) }
            } else {
                try await api.unpin(post)
            }
        } catch let e as BoardV1.Failure where kind == nil && e.status == 404 && !Self.noRoute(e) {
            return
        } catch {
            guard board == pins.board, pins.mark(post)?.kind == kind else { return }
            pins.set(post, was, row: row)
            pins.dropUndo(post: post)
            if let e = error as? BoardV1.Failure, Self.noRoute(e) {
                pins.missing = true
                notice = "This board can't pin posts yet: it needs updating."
            } else {
                notice = LoadFailure.line(kind == nil ? "Couldn't unpin it" : "Couldn't pin it", error)
            }
        }
    }

    /// pin.added and pin.removed: a pin of yours made or taken off on another device (or this one's, again).
    func applyPin(_ e: BoardEvent) {
        switch e.type {
        case "pin.added":
            guard let p = e.pin else { return }                                   // unpinned since: its pin.removed follows
            pins.set(p.post, p.kind, row: p)
        case "pin.removed":
            guard let post = e.postId else { return }
            pins.set(post, nil, row: nil)
        default:
            break
        }
    }

    /// A pin's post, from its row: its thread for one pinned with it (its root on top), else the post where it
    /// is (core says, for one in a thread). A deleted one's channel, if that's still there.
    func pinPlace(_ p: PostPin) async -> PostJump? {
        if p.thread && !p.missing { return PostJump(channel: p.channel, post: p.post, root: p.post) }
        if p.missing { return p.channelTitle.isEmpty ? nil : PostJump(channel: p.channel, post: p.channel) }
        return await place(of: p.post, channel: p.channel)
    }
}

/// pointman://pinned: the Pinned list (Today's "All pinned", a post's link).
enum PinnedLink {
    static func matches(_ url: URL) -> Bool { AppModel.schemes.contains(url.scheme ?? "") && url.host == "pinned" }
}

/// Pin, Unpin and Pin with Side Channel, for a post's menu (right-click, a long press): Pin with Side Channel on a side
/// channel's root, as long as it isn't pinned with it already.
struct PinMenuItems: View {
    @Environment(AppModel.self) private var model
    let message: Message
    /// it's the root on top of its own thread (which may not say it has one yet)
    var threadRoot = false

    var body: some View {
        if !message.deleted && !model.pins.missing {
            let kind = model.pins.kind(of: message)
            if kind != nil {
                Button { model.pin(message, nil) } label: { Label("Unpin", systemImage: "pin.slash") }
            } else {
                Button { model.pin(message, .post) } label: { Label("Pin", systemImage: "pin") }
            }
            if message.thread != nil || threadRoot, message.inThread == nil, kind != .thread {
                Button { model.pin(message, .thread) } label: { Label(Self.withThread, systemImage: "pin.circle") }
            }
        }
    }

    #if os(macOS)
    static let withThread = "Pin with Side Thread"
    #else
    static let withThread = "Pin with side thread"
    #endif
}

/// The Mac's keys on a selected post (keys.toml's post.pin, ⇧P, and post.pin_side, ⌥⇧P): pin it, or unpin it if it's
/// pinned that way already; with its thread only on a thread's root. True: it was one of them.
enum PinKeys {
    @MainActor static func press(_ id: String, _ m: Message, threadRoot: Bool = false, model: AppModel) -> Bool {
        guard id == "post.pin" || id == "post.pin_side" else { return false }
        if model.pins.missing {
            model.notice = "This board can't pin posts yet: it needs updating."
        } else if m.deleted {
            model.notice = "A deleted post can't be pinned"
        } else if id == "post.pin" {
            model.pin(m, model.pins.kind(of: m) == nil ? .post : nil)
        } else if (m.thread != nil || threadRoot) && m.inThread == nil {
            model.pin(m, model.pins.kind(of: m) == .thread ? nil : .thread)
        } else {
            let key = Keys.shared.symbols("post.pin")
            model.notice = "Only a side thread's first post pins with it" + (key.isEmpty ? "" : ": \(key) pins this one")
        }
        return true
    }
}

/// Over a pinned post: its pin, and whether its thread is pinned with it.
struct PinMark: View {
    let kind: PinKind

    var body: some View {
        HStack(spacing: Space.xs) {
            Image(systemName: "pin.fill").foregroundStyle(Tone.pinned)
            Text(kind == .thread ? "Pinned with its side thread" : "Pinned").foregroundStyle(.secondary)
        }
        .font(.caption.weight(.medium))
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("pin-mark")
    }
}

extension View {
    /// A pinned post's tint, behind it in channels and threads: the theme's pinned, and its edge on the leading side.
    func pinTint(_ kind: PinKind?) -> some View {
        background { if kind != nil { Tone.pinned.opacity(Fill.pinned) } }
            .overlay(alignment: .leading) {
                if kind != nil { Rectangle().fill(Tone.pinned).frame(width: 3).accessibilityHidden(true) }
            }
    }
}

/// "Pinned · Undo" for 5 s after a pin or an unpin: at the foot of the Mac's window and of the iPhone's and iPad's
/// screens, beside Needs you's.
struct PinsUndoToast: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        if let u = model.pins.undo {
            MoveToast(text: u.said, tone: Tone.pinned, action: ("Undo", { withAnimation(.snappy) { model.undoPin(u) } })) {}
                .id(u.id)
                .accessibilityIdentifier("pins-undo")
        }
    }
}

/// A pin's row: its author, its text (or "Deleted post"), its thread and channel, and when you pinned it.
struct PinnedRow: View {
    let pin: PostPin

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            author { Avatar(member: pin.author.flatMap(Directory.shared.member), size: 30) }
            VStack(alignment: .leading, spacing: Space.xs) {
                HStack(alignment: .firstTextBaseline, spacing: 5) {
                    Image(systemName: pin.thread ? "pin.circle.fill" : "pin.fill").font(.caption2).foregroundStyle(Tone.pinned)
                    author { Text(pin.authorName).font(.subheadline.weight(.semibold)).lineLimit(1) }
                    Spacer(minLength: 4)
                    Text(Fmt.ago(pin.pinnedAt)).font(.mono(.caption)).foregroundStyle(.secondary).fixedSize()
                }
                if pin.missing {
                    Text("Deleted post").italic().foregroundStyle(.secondary)
                } else {
                    Text(MessageText.attributed(BoardSearch.flatten(pin.excerpt))).lineLimit(3)
                }
                if !pin.place.isEmpty {
                    place.font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
            }
        }
        .padding(.vertical, 2)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityLabel(pin.spoken)
    }

    /// its author's face or name, opening their profile with a tap of its own inside the row's (MB-660)
    @ViewBuilder private func author(@ViewBuilder _ label: () -> some View) -> some View {
        if let handle = pin.author {
            RefLink(Ref.member(handle)) { label() }
                #if os(macOS)
                .help("Open \(pin.authorName)'s profile")
                #endif
        } else {
            label()
        }
    }

    /// its thread (the row opens it), then its channel, which opens on its own
    @ViewBuilder private var place: some View {
        if let oldChannel = pin.oldChannel, !pin.oldChannelName.isEmpty {
            HStack(spacing: 0) {
                if !pin.channelTitle.isEmpty { Text(pin.channelTitle + " · ") }
                RefLink(RefTarget.oldChannel(oldChannel, name: pin.oldChannelName).url) { Text(pin.oldChannelName) }
                    #if os(macOS)
                    .help("Open \(pin.oldChannelName)")
                    #endif
                if pin.thread { Text(" · with its side thread") }
            }
        } else {
            Text(pin.place)
        }
    }
}

/// A pin in the Inbox's Pinned tab (MB-849, the design page's): its pin in the theme's pinned colour, its channel's title
/// with how many replies are new, and what it is, where and when it was last active. Its words are VoiceOver's, and on
/// the Mac its tooltip.
struct PinnedInboxRow: View {
    let pin: PostPin
    @Environment(\.dynamicTypeSize) private var typeSize
    @ScaledMetric(relativeTo: .body) private var chip: CGFloat = 28

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: pin.thread ? "pin.circle.fill" : "pin.fill")
                .font(.callout).foregroundStyle(Tone.pinned)
                .frame(width: min(chip, 44), height: min(chip, 44))
                .background(Tone.pinned.opacity(Fill.chip), in: RoundedRectangle(cornerRadius: Radius.control))
            VStack(alignment: .leading, spacing: 2) {
                // the count beside the title, under it at the largest sizes, where the title needs the whole width
                let layout = typeSize.isAccessibilitySize
                    ? AnyLayout(VStackLayout(alignment: .leading, spacing: Space.xs))
                    : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: 6))
                layout {
                    Text(pin.title)
                        .font(.headline.weight(pin.unread > 0 ? .semibold : .regular)).tracking(TypeStyle.headline.kern)
                        .italic(pin.missing && pin.channelTitle.isEmpty)
                        .lineLimit(typeSize.isAccessibilitySize ? 4 : 2)
                    if pin.unread > 0 {
                        Text("\(pin.unread) new").font(.caption2.weight(.bold)).monospacedDigit()
                            .foregroundStyle(Tone.ink)
                            .padding(.horizontal, 6).padding(.vertical, 1)
                            .background(Tone.new, in: Capsule())
                            .fixedSize()
                    }
                }
                Text(pin.meta).font(.caption).foregroundStyle(.secondary)
                    .lineLimit(typeSize.isAccessibilitySize ? 3 : 1)
            }
            Spacer(minLength: 0)
        }
        .padding(.vertical, 2)
        .contentShape(Rectangle())
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(pin.spokenInInbox)
        #if os(macOS)
        .help(pin.missing ? "Deleted post" : "\(pin.authorName): \(pin.excerpt)")
        #endif
    }
}

/// Nothing pinned yet, or the list couldn't load: what the list shows instead.
struct PinnedEmpty: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        if model.pins.missing {
            ContentUnavailableView("Pins need an update", systemImage: "pin.slash",
                                   description: Text("This board can't pin posts yet: it needs updating."))
        } else if model.pins.list?.isEmpty == true {
            ContentUnavailableView("Nothing pinned yet", systemImage: "pin",
                                   description: Text("Pin a post or a side thread from its menu: it keeps its tint in the thread, and shows up here."))
        } else if model.pins.list == nil, let failure = model.pins.failure {
            LoadFailedView(failure: failure) { await model.loadPins() }
        } else if model.pins.list == nil {
            LoadingView()
        }
    }
}

#if os(iOS)
/// The Pinned list (MB-624): the iPhone's tab (or its sheet when it isn't one of yours) and the iPad's tile. A tap opens
/// the post, or a side pin's thread; a swipe or the long press unpins it, with Undo.
struct PinnedView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        List {
            ForEach(model.pins.list ?? []) { pin in
                Button { open(pin) } label: { PinnedRow(pin: pin) }
                    .buttonStyle(.plain)
                    .listRowBackground(Color.clear)
                    .swipeActions(edge: .trailing, allowsFullSwipe: true) {
                        Button { model.unpin(pin) } label: { Label("Unpin", systemImage: "pin.slash") }.tint(.gray)
                    }
                    .contextMenu {
                        Button { open(pin) } label: { Label(pin.thread ? "Open side thread" : "Open post", systemImage: "arrow.up.right") }
                        Button { model.unpin(pin) } label: { Label("Unpin", systemImage: "pin.slash") }
                        Section { RefMenuItems(pin.refs) }      // what it names (MB-660)
                    }
                    .accessibilityIdentifier("pinned-\(pin.post)")
            }
        }
        .listStyle(.plain)
        .lookSky()
        .overlay { PinnedEmpty() }
        .navigationTitle("Pinned")
        .toolbar {                                  // the iPad's sidebar has it already
            if !model.columns { ToolbarItem(placement: .topBarTrailing) { SettingsButton() } }
        }
        .refreshable { await model.loadPins() }
        .onChange(of: model.gaps) { _, _ in Task { await model.loadPins() } }
        .task { await model.loadPins() }
    }

    private func open(_ pin: PostPin) {
        Task {
            guard let jump = await model.pinPlace(pin) else { return }
            model.engagements.note(.channel(jump.channel), .link)
            model.show(jump, in: .pinned)
        }
    }
}
#endif
