import SwiftUI

// A thread (docs/dev/replies.md): its root, then its replies in time order with their quotes, and a reply
// box that answers in it, with "Also show in channel", and Follow. It opens beside its channel inside the channel's
// own panel on the Mac and tile on the iPad (InPanelSides, SideSplit; James, channel 649 [18017]), and moves to a panel
// of its own from there (the channel panel kind with a `root`); it's pushed in on the iPhone. Shared with the Mac;
// the rows and the reply box are each app's own.

/// A thread to open: its channel and its root.
struct ThreadRef: Codable, Hashable {
    let channel: Int
    let root: Int
}

/// Threads open inside their channel's panel, beside its main stream (James, channel 649 [18017]; MB-592), by panel,
/// and which half of each has the keys. The Mac's Panels and the iPad's TouchTiles keep them, outside core's layout: a
/// panel's thread goes when the panel shows anything else (another channel, a layout), and one moved to a panel of
/// its own is that panel's content instead. Plain values, so the tests run it on its own (SideSplitTests).
struct InPanelThreads: Codable, Hashable {
    /// each split panel's thread
    private(set) var open: [UUID: ThreadRef] = [:]
    /// the split panels whose thread has the keys; the rest, their main stream
    private(set) var keyed: Set<UUID> = []

    var isEmpty: Bool { open.isEmpty }
    func thread(in panel: UUID) -> ThreadRef? { open[panel] }
    /// whether `panel`'s thread has its keys
    func onThread(_ panel: UUID) -> Bool { keyed.contains(panel) && open[panel] != nil }

    /// `ref` beside `panel`'s main stream (in place of the one there), with the keys.
    mutating func show(_ ref: ThreadRef, in panel: UUID) {
        open[panel] = ref
        keyed.insert(panel)
    }

    /// `panel`'s thread closed: its main stream has the whole panel and the keys. False if it had none.
    @discardableResult mutating func close(_ panel: UUID) -> Bool {
        keyed.remove(panel)
        return open.removeValue(forKey: panel) != nil
    }

    /// The keys to `panel`'s thread (`side`) or its main stream.
    mutating func setKeys(_ panel: UUID, thread: Bool) {
        if thread && open[panel] != nil { keyed.insert(panel) } else { keyed.remove(panel) }
    }

    /// Only the threads whose panel still shows their channel's main stream: a panel switched to another channel,
    /// or closed, closes the one inside it (James: "when we switch to a new channel in that panel the subthread should
    /// auto-close").
    mutating func keep(in tree: PanelNode) {
        guard !open.isEmpty else { return }
        var shown: [UUID: PanelContent] = [:]
        for p in tree.leaves { shown[p.id] = p.content }
        let kept = open.filter { id, ref in shown[id]?.isChannel(ref.channel) == true }
        if kept.count != open.count {
            open = kept
            keyed = keyed.filter { kept[$0] != nil }
        }
    }
}

/// How a panel holds its channel and the thread open in it: side by side where it's wide enough for two channels,
/// else the thread under the channel (James, channel 649 [18017]: "a narrow panel stacks them").
enum ThreadSplit {
    /// the least width for the two side by side
    static let wide: CGFloat = 660

    static func axis(_ size: CGSize) -> PanelAxis { size.width >= wide ? .h : .v }

    /// the channel's share of the panel, side by side and stacked, as the line between them was last left (SideSplitView)
    static let shareH = "sideSplit.h"
    static let shareV = "sideSplit.v"
    static let shareStart: (h: Double, v: Double) = (0.5, 0.45)
    static func share(_ axis: PanelAxis, _ defaults: UserDefaults = .standard) -> Double {
        if axis == .h { return defaults.object(forKey: shareH) as? Double ?? shareStart.h }
        return defaults.object(forKey: shareV) as? Double ?? shareStart.v
    }

    /// The two halves of a panel's `room`, the channel's first, with `share` of it (a 1 pt line between them).
    static func halves(_ room: CGRect, share: Double) -> (main: CGRect, thread: CGRect) {
        let s = min(0.8, max(0.2, share))
        if axis(room.size) == .h {
            let w = (room.width * s).rounded()
            return (CGRect(x: room.minX, y: room.minY, width: w, height: room.height),
                    CGRect(x: room.minX + w + 1, y: room.minY, width: max(0, room.width - w - 1), height: room.height))
        }
        let h = (room.height * s).rounded()
        return (CGRect(x: room.minX, y: room.minY, width: room.width, height: h),
                CGRect(x: room.minX, y: room.minY + h + 1, width: room.width, height: max(0, room.height - h - 1)))
    }

    /// From a split panel's half, the way to its other half (left or right, up or down as they're laid out); nil any
    /// other way, which goes on to the panels beside it.
    static func across(_ d: PanelDirection, onThread: Bool, axis: PanelAxis) -> Bool {
        guard d.axis == axis else { return false }
        return onThread ? !d.forward : d.forward
    }
}

/// A channel's panel with a thread open in it (InPanelSides): the channel and the thread beside it, or under
/// it in a narrow panel, split where you drag the line between them. The channel stays the same view as the side
/// channel comes and goes, and as the two go from side by side to one over the other, so its draft and place stay.
struct ThreadSplitView<Main: View>: View {
    let thread: ThreadRef?
    /// the thread's buttons: to a panel of its own, and closed
    let moveOut: () -> Void
    let close: () -> Void
    /// a touch or click in a half: the keys to it (true: the thread's)
    var keys: (Bool) -> Void = { _ in }
    @ViewBuilder var main: Main
    @AppStorage(ThreadSplit.shareH) private var shareH = ThreadSplit.shareStart.h
    @AppStorage(ThreadSplit.shareV) private var shareV = ThreadSplit.shareStart.v
    @State private var dragFrom: Double?

    var body: some View {
        GeometryReader { geo in
            let axis = ThreadSplit.axis(geo.size)
            let halves = ThreadSplit.halves(CGRect(origin: .zero, size: geo.size), share: axis == .h ? shareH : shareV)
            let layout = axis == .h ? AnyLayout(HStackLayout(spacing: 0)) : AnyLayout(VStackLayout(spacing: 0))
            layout {
                main
                    .frame(width: thread == nil ? geo.size.width : halves.main.width,
                           height: thread == nil ? geo.size.height : halves.main.height)
                    #if os(iOS)
                    // a finger down in a half gives it the keys, as one in a tile focuses the tile (TilePanel)
                    .simultaneousGesture(DragGesture(minimumDistance: 0).onChanged { _ in keys(false) },
                                         including: thread == nil ? .subviews : .all)
                    #endif
                if let thread {
                    divider(axis, geo.size)
                    ThreadView(channel: thread.channel, root: thread.root, inPanel: InPanelThread(moveOut: moveOut, close: close))
                        .id(thread.root)
                        .frame(width: halves.thread.width, height: halves.thread.height)
                        #if os(iOS)
                        .simultaneousGesture(DragGesture(minimumDistance: 0).onChanged { _ in keys(true) })
                        #endif
                        .transition(.move(edge: axis == .h ? .trailing : .bottom).combined(with: .opacity))
                }
            }
        }
    }

    /// the line between them: drag it to share the panel differently, double-click (double-tap) to halve it
    private func divider(_ axis: PanelAxis, _ size: CGSize) -> some View {
        let length = axis == .h ? size.width : size.height
        return Rectangle().fill(.separator)
            .frame(width: axis == .h ? 1 : nil, height: axis == .v ? 1 : nil)
            .overlay {
                Color.clear
                    .frame(width: axis == .h ? 9 : nil, height: axis == .v ? 9 : nil)
                    .contentShape(Rectangle())
                    #if os(macOS)
                    .pointerStyle(axis == .h ? .columnResize : .rowResize)
                    #endif
                    .gesture(DragGesture(minimumDistance: 1, coordinateSpace: .global)
                        .onChanged { drag in
                            let from = dragFrom ?? (axis == .h ? shareH : shareV)
                            dragFrom = from
                            let moved = (axis == .h ? drag.translation.width : drag.translation.height) / max(length, 1)
                            let now = min(0.8, max(0.2, from + moved))
                            if axis == .h { shareH = now } else { shareV = now }
                        }
                        .onEnded { _ in dragFrom = nil })
                    .onTapGesture(count: 2) { if axis == .h { shareH = ThreadSplit.shareStart.h } else { shareV = ThreadSplit.shareStart.v } }
            }
            .zIndex(1)
            .accessibilityHidden(true)
    }
}

/// A thread open inside its channel's panel: its header's buttons move it to a panel of its own, or close it.
struct InPanelThread {
    let moveOut: () -> Void
    let close: () -> Void
}

extension Notification.Name {
    /// Open a thread beside its channel (object: SideRef): the Mac's panels and the iPad's tiles take it.
    static let openThread = Notification.Name("openSideThread")
    /// Quote a post in its channel's main stream (object: Message): that channel's reply box takes it.
    static let quoteInChannel = Notification.Name("quoteInThread")
}

enum Threads {
    /// The thread whose reply box takes the keys as it opens (Reply, Return on a post): once.
    @MainActor static var typingIn: Int?
    /// The thread whose posts take the keys as it opens, its newest picked (the Mac's Return on a post that has one:
    /// MB-682, James, channel 5179 [23634]): once.
    @MainActor static var readingIn: Int?

    /// Opens a thread beside its channel; `typing` (Reply, Return on a post), with the reply box ready to type in;
    /// `reading`, its posts with the keys.
    @MainActor static func open(_ ref: ThreadRef, typing: Bool = true, reading: Bool = false) {
        ready(ref, typing: typing)
        readingIn = reading ? ref.root : nil
        NotificationCenter.default.post(name: .openThread, object: ref)
    }

    /// Whether `ref`'s reply box takes the keys as it opens: only when it's opened to reply. Opened to read (its line under
    /// a post), the keyboard stays down: on a phone it took half the screen (James, channel 649 [20276]).
    @MainActor static func ready(_ ref: ThreadRef, typing: Bool) {
        typingIn = typing ? ref.root : nil
    }

    /// Whether the reply box shows "Also show in channel" on the iPhone and iPad: while you write a reply (the cursor in
    /// the box, or something in it), or with it on. The rest of the time the posts have its row (James, channel 649 [20276]).
    static func showsAlso(typing: Bool, text: String, files: Bool, on: Bool) -> Bool {
        typing || on || files || !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    /// A thread opening beside its channel (what takes `.openSideThread`): an open by you, so it marks its newest reply
    /// (ThreadOpens), unless a jump to one of its posts opened it, whose post is marked instead.
    @MainActor static func opening(_ ref: ThreadRef) {
        if PostJumps.shared.fresh(channel: ref.channel, root: ref.root) == nil { ChannelOpens.shared.ask(channel: ref.channel, root: ref.root) }
    }
}

/// A thread's posts' room, as its scroll view has it: how tall what shows of them is, and how far their end is
/// below it.
struct ThreadRoom: Equatable {
    var shown: CGFloat
    var fromEnd: CGFloat

    /// The room shrank from below (the keyboard came up, the row and the box over it grew) while their end was in view:
    /// it stays in view, as the channel keeps its newest post over the keyboard. Read where you'd scrolled to, it's left.
    static func keepsEnd(_ old: ThreadRoom, _ new: ThreadRoom) -> Bool {
        new.shown < old.shown - 1 && old.fromEnd < 120
    }
}

struct ThreadView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    #if os(macOS)
    @Environment(Navigator.self) private var nav: Navigator?
    @Environment(\.openURL) private var openURL
    #else
    @Environment(\.dismiss) private var dismiss
    #endif
    let channel: Int
    let root: Int
    /// open inside its channel's panel (SideSplitView): its buttons to a panel of its own and closed; nil, a panel's own
    var inPanel: InPanelThread? = nil

    /// the root, then its replies
    @State private var posts: [Message] = []
    @State private var loaded = false
    /// where its first posts came from, for its line: warmed (read ahead), memory, disk, root (its root alone, from its
    /// channel) or cold
    @State private var opening = "cold"
    @State private var failure: LoadFailure?
    @State private var text = ""
    @State private var pending: [PendingUpload] = []
    /// the reply in it you're answering (Reply on one), drawn as its quote over the box; nil: the root
    @State private var answer: PostAnswer?
    @State private var alsoInChannel = false
    @State private var editing: Message?
    @State private var editText = ""
    @State private var deleting: Message?
    @State private var selected: Int?
    @State private var reacting = false
    #if os(macOS)
    /// the item h/l have ringed on the selected post (PostItems, MB-682); and its posts to take the keys once they're in,
    /// opened to read (SideThreads.readingIn)
    @State private var ringed: String?
    @State private var readsKeys = false
    #endif
    @State private var typeTrigger = 0
    /// the posts' room in the panel, over the reply box: a short thread fills it
    @State private var room: CGFloat = 0
    /// a jump to one of its posts (PostJumps): the post and the ask, the post it landed on (marked until you move on)
    /// and its flash
    @State private var landing = JumpLanding()
    @State private var landed: Int?
    @State private var landedAt = Date.distantPast
    @State private var pulse = false
    /// the ask that made the mark: only that landing goes with it
    @State private var landedAsk = 0
    /// opening it (ThreadOpens, James 649 [17099]): the ask by you that opened it, and whether where it opened is marked
    @State private var openAsk: ChannelOpen?
    @State private var openMarked = false
    /// on screen, not under a screen pushed on it (the iPhone's: a jump back to its channel steps back only from the top)
    @State private var onTop = false
    #if os(macOS)
    @FocusState private var postsFocused: Bool
    #else
    /// the cursor's in the reply box (Also show in channel shows while you write)
    @State private var typing = false
    #endif

    private var rootPost: Message? { posts.first { $0.id == root } }
    private var replies: [Message] { posts.filter { $0.id != root } }
    private var outgoing: [OutgoingPost] { (model.outbox[channel] ?? []).filter { $0.answer?.inThread == root } }
    private var channelTitle: String? { model.knownChannel(channel)?.title ?? model.channelCache[channel]?.channel.title }
    /// "Thread · @loupe's post" (Replies.sideTitle), as its panel's strip says it
    private var title: String { rootPost.map { Replies.threadTitle(by: $0.author?.handle) } ?? model.threadTitle(channel: channel, root: root) }
    /// "Thread · @loupe's post", the @handle opening their profile (MB-660)
    private var linkedTitle: AttributedString {
        var out = AttributedString(title)
        if let handle = rootPost?.author?.handle, let r = out.range(of: "@" + handle) { out[r].link = Ref.member(handle) }
        return out
    }

    /// "in <its channel's title>", the title opening the channel
    private func linkedChannel(_ title: String) -> AttributedString {
        var name = AttributedString(title)
        name.link = Ref.channel(channel)
        return AttributedString("in ") + name
    }

    /// its name over it, but on the iPhone, whose bar has it
    private var showsTitle: Bool {
        #if os(macOS)
        true
        #else
        model.columns
        #endif
    }
    /// the key to its root's post, beside its line (the Mac's)
    private var rootKeys: String {
        #if os(macOS)
        Keys.shared.symbols("thread.side_root")
        #else
        ""
        #endif
    }
    /// The post a jump asked for, once it's loaded, and the ask.
    private var landingLoaded: JumpLanding {
        guard let post = landing.post, posts.contains(where: { $0.id == post }) else { return JumpLanding(ask: landing.ask) }
        return landing
    }

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if let r = rootPost {
                        row(r, proxy).id(r.id)
                            .onAppear { opened() }
                        HStack(spacing: Space.s) {
                            Text(replies.count == 1 ? "1 reply" : "\(replies.count) replies")
                                .font(.footnote.weight(.semibold)).foregroundStyle(.secondary)
                            Rectangle().fill(.separator).frame(height: 1)
                        }
                        .padding(.horizontal, Space.l).padding(.vertical, Space.s)
                        .accessibilityIdentifier("side-count")
                    }
                    ForEach(replies) { m in row(m, proxy).id(m.id).onAppear { opened() } }
                    ForEach(outgoing) { post in
                        OutgoingRow(post: post, me: model.me,
                                    onRetry: { Task { await deliver(post.id) } },
                                    onEdit: { back(post) },
                                    onDelete: { model.discard(post.id, in: channel) })
                    }
                    Color.clear.frame(height: 9).id("bottom")
                }
                // a short thread sits at the bottom as tall as its room, so it's clicked where it's drawn: put there
                // by the scroll view's alignment anchor, it was drawn at the bottom but hit-tested at the top, and a
                // click on the root's Show more did nothing (James, channel 649 [13552]; the channel's own, 1018 [10811])
                .frame(minHeight: room, alignment: .bottom)
            }
            .onScrollGeometryChange(for: CGFloat.self) { g in
                max(0, g.containerSize.height - g.contentInsets.top - g.contentInsets.bottom).rounded(.down)
            } action: { _, now in room = now }
            // it opens at its newest reply; Show more then opens a post downwards, as in the channel, rather than
            // keeping the bottom where it was and pushing what you were reading up out of sight
            .defaultScrollAnchor(.bottom, for: .initialOffset)
            .overlay {
                if posts.isEmpty {
                    if let failure { LoadFailedView(failure: failure) { await load() } } else if !loaded { LoadingView() }
                }
            }
            #if os(iOS)
            // the keyboard put away as in the channel (James, channel 649 [20276]): drag the posts down (Messages), or tap them
            .scrollDismissesKeyboard(.interactively)
            .simultaneousGesture(TapGesture().onEnded {
                UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
            })
            // the keyboard (and the row and box over it) takes room from below without moving the posts, so at the newest
            // reply the newest went behind it: when the posts' room shrinks at their end, they keep their end in view
            .onScrollGeometryChange(for: ThreadRoom.self) { g in
                ThreadRoom(shown: (g.containerSize.height - g.contentInsets.top - g.contentInsets.bottom).rounded(),
                         fromEnd: (g.contentSize.height + g.contentInsets.bottom - g.visibleRect.maxY).rounded())
            } action: { old, new in
                if ThreadRoom.keepsEnd(old, new) { proxy.scrollTo("bottom", anchor: .bottom) }
            }
            #endif
            #if os(macOS)
            .background {                              // the posts' keys, once you move to them (PostKeys.swift)
                Color.clear.frame(width: 1, height: 1)
                    .focusable()
                    .focusEffectDisabled()
                    .focused($postsFocused)
                    .onKeyPress(phases: .down) { press in postKey(press, proxy) }
                    .accessibilityHidden(true)
            }
            .onChange(of: nav?.postsFocus) { _, now in
                guard now == true, let nav, nav.panels.focusedThread == ThreadRef(channel: channel, root: root), !posts.isEmpty else { return }
                nav.postsFocus = false
                if selected == nil || !posts.contains(where: { $0.id == selected }) { selected = posts.last?.id }
                postsFocused = true
                if let selected { withAnimation(.snappy) { proxy.scrollTo(selected) } }
            }
            .onChange(of: postsFocused) { _, now in if !now { reacting = false; ringed = nil } }
            .onChange(of: selected) { _, _ in ringed = nil }        // the ring is the picked post's
            .overlay(alignment: .bottom) { if reacting && postsFocused { ReactKeysHint().padding(.bottom, Space.s) } }
            .task(id: readsKeys && !posts.isEmpty) {     // opened to read: its posts take the keys once drawn, the newest picked
                guard readsKeys, !posts.isEmpty else { return }
                try? await Task.sleep(for: .milliseconds(150))
                guard !Task.isCancelled else { return }
                readsKeys = false
                selected = posts.last?.id
                postsFocused = true
                if let selected { withAnimation(.snappy) { proxy.scrollTo(selected) } }
            }
            #endif
            .jumpToLatest(posts: posts, proxy: proxy)       // above the reply box: the replies that came while you read
            // over its posts, as a channel's title is, and staying put while they scroll, so it's always clear it's a
            // thread (James, channel 649 [17184])
            .safeAreaInset(edge: .top, spacing: 0) { header }
            .safeAreaInset(edge: .bottom, spacing: 0) {
                if let archive = model.archives.state(of: channel) {     // its channel is archived (MB-638): readable, no replies
                    ArchivedBar(channel: channel, archive: archive)
                } else {
                    replyBox(proxy)
                }
            }
            .environment(\.channelArchived, model.archives.state(of: channel) != nil)
            .onChange(of: posts.last?.id) { old, _ in
                model.settleOutbox(channel, with: posts.suffix(8))
                // to the newest as it opens, and to your own reply; someone else's never moves where you're reading
                // (MB-854, James, channel 649 [34401]): Jump to Latest counts it. A jump's post stays in view.
                guard landing.post == nil, old == nil || (model.me != nil && posts.last?.author?.id == model.me?.id) else { return }
                withAnimation { proxy.scrollTo("bottom") }
            }
            .task(id: landingLoaded) {           // a jump: to its post once it's loaded, centred, then marked
                guard let post = landingLoaded.post else { return }
                try? await Task.sleep(for: .milliseconds(landingLoaded.ask <= 1 ? 300 : 50))
                withAnimation(reduceMotion ? nil : .default) { proxy.scrollTo(post, anchor: .center) }
                for _ in 0..<2 {
                    try? await Task.sleep(for: .milliseconds(250))
                    proxy.scrollTo(post, anchor: .center)
                }
                if !Task.isCancelled { land(post) }
            }
            .onChange(of: PostJumps.shared.latest) { _, jump in      // a link to one of its posts: there
                guard let jump, jump.channel == channel else { return }
                if jump.root == root { landing = JumpLanding(post: jump.post, ask: landing.ask + 1) }
                #if os(iOS)
                // to a post in its channel's main stream, on the iPhone: back to the channel it's pushed in on, which goes there
                if jump.root == nil, !model.columns, onTop { dismiss() }
                #endif
            }
            #if os(macOS)
            .onChange(of: selected) { _, now in if landed != nil, now != landed { unland() } }   // you picked another
            #endif
        }
        #if os(iOS)
        .navigationTitle(title)
        .navigationBarTitleDisplayMode(.inline)
        .background { SkyBackground() }
        .sheet(item: $editing) { m in
            EditPostSheet(text: $editText, original: m.editable, place: "edit-\(m.id)") { Task { await save(m, editText) } }
        }
        #else
        .sheet(item: $editing) { m in
            EditPostSheet(original: m.editable, place: "edit-\(m.id)") { body in Task { await save(m, body) } }
        }
        #endif
        .alert("Delete this post?", isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } })) {
            Button("Delete", role: .destructive) { if let m = deleting { Task { await remove(m) } } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("It can't be undone.")
        }
        .task(id: root) { await load() }
        .task { if model.follows == nil { await model.loadFollows() } }
        .onAppear {                              // opened by a jump to one of its posts: it lands there
            onTop = true
            if posts.isEmpty { Perf.start("thread-\(root)"); showHeld() }      // until its newest post is drawn ("PERF thread")
            if let jump = PostJumps.shared.fresh(channel: channel, root: root) { landing = JumpLanding(post: jump.post, ask: 1) }
            if openAsk == nil { openAsk = ChannelOpens.shared.fresh(channel: channel, root: root) ?? pushed }   // you opened it
        }
        .onChange(of: ChannelOpens.shared.latest) { _, open in      // opened again while it's open (Reply, its line): its newest
            if let open, open.channel == channel, open.root == root { reopened(open) }
            #if os(macOS)
            if Threads.readingIn == root { Threads.readingIn = nil; readsKeys = true }
            #endif
        }
        .onDisappear { onTop = false; if loaded { model.hold(posts, channel: channel, root: root) } }   // with what events brought
        .onAppear {
            #if os(macOS)
            if Threads.readingIn == root { Threads.readingIn = nil; readsKeys = true }
            #endif
            guard Threads.typingIn == root else { return }
            Threads.typingIn = nil
            typeTrigger += 1
            #if os(macOS)
            Task { try? await Task.sleep(for: .milliseconds(150)); nav?.replyFocus = true }
            #endif
        }
        // others' posts as they arrive; one events couldn't draw whole (files) reloads it. Marked read only once loaded:
        // over a held copy, the load marks where it opens (its first unread) first, then reads it
        .onChange(of: model.threadArrived[root]) { _, arrived in
            if let arrived, let merged = Replies.merged(posts, with: arrived) { posts = merged; if loaded { markRead() } }
        }
        .reload(on: model.threadRevs[root], every: .milliseconds(1500)) { await load() }
        .onChange(of: model.edited[channel]) { _, now in
            if let changed = ChannelPages.changed(posts, edited: now ?? [], removed: []) { posts = changed }
        }
        .onChange(of: model.removed[channel]) { _, now in
            if let changed = ChannelPages.changed(posts, edited: [], removed: now ?? []) { posts = changed }
        }
        .onChange(of: model.gaps) { _, _ in Task { await load() } }
    }

    /// Over its posts, pinned: what it is, whose post it's on and the channel it's in, and Follow; then that post as a
    /// quote's line, which goes to it in the channel (James, channel 649 [14224]).
    private var header: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            HStack(spacing: Space.s) {
                Image(systemName: Replies.threadSymbol).foregroundStyle(.secondary)
                VStack(alignment: .leading, spacing: 1) {
                    if showsTitle {
                        Text(linkedTitle).font(.headline).lineLimit(1)
                            .accessibilityIdentifier("side-title")
                    }
                    if let channelTitle { Text(linkedChannel(channelTitle)).font(.caption).foregroundStyle(.secondary).lineLimit(1) }
                }
                Spacer(minLength: Space.s)
                followButton
                if let inPanel { panelButtons(inPanel) }
            }
            if let r = rootPost { ThreadRootLine(root: r, keys: rootKeys) { goToRoot() } }
        }
        .padding(.horizontal, Space.l).padding(.top, Space.m).padding(.bottom, Space.s)
        .frame(maxWidth: .infinity)
        .skyEdgeBackground(top: true)
        .overlay(alignment: .bottom) { Rectangle().fill(.separator).frame(height: 1).padding(.horizontal, Space.l) }
    }

    @ViewBuilder private var followButton: some View {
        let on = model.following(root)
        Button {
            Task { await toggleFollow() }
        } label: {
            Label(on == true ? "Following" : "Follow", systemImage: on == true ? "bell.fill" : "bell")
                .font(.footnote.weight(.semibold))
        }
        .buttonStyle(.bordered).controlSize(.small)
        .disabled(on == nil)
        #if os(macOS)
        .help(Keys.shared.hint(on == true ? "Stop following: its replies leave your inbox" : "Follow: its replies come to your inbox",
                               "post.follow"))
        #endif
        .accessibilityIdentifier("side-follow")
    }

    /// Inside its channel's panel: to a panel of its own, as threads opened before (James, channel 649 [18017]), and
    /// closed, the channel taking the whole panel again.
    private func panelButtons(_ inPanel: InPanelThread) -> some View {
        Group {
            Button { inPanel.moveOut() } label: {
                Image(systemName: "rectangle.portrait.and.arrow.right")
                    #if os(iOS)
                    .frame(width: 36, height: 36)
                    #endif
            }
            #if os(macOS)
            .help(Keys.shared.hint("Open in its own panel", "panels.side_out"))
            #endif
            .accessibilityLabel("Open in its own panel")
            .accessibilityIdentifier("side-move-out")
            Button { inPanel.close() } label: {
                Image(systemName: "xmark")
                    #if os(iOS)
                    .frame(width: 36, height: 36)
                    #endif
            }
            #if os(macOS)
            .help(Keys.shared.hint("Close the thread", "panels.close"))
            #endif
            .accessibilityLabel("Close the thread")
            .accessibilityIdentifier("side-close")
        }
        .buttonStyle(.borderless)
        .foregroundStyle(.secondary)
    }

    /// "Also show in channel" over the reply box: always on the Mac; on the iPhone and iPad while you write a reply, so
    /// the rest of the time the posts have its row (SideThreads.showsAlso).
    private var showsAlso: Bool {
        #if os(macOS)
        true
        #else
        Threads.showsAlso(typing: typing, text: text, files: !pending.isEmpty, on: alsoInChannel)
        #endif
    }

    /// The reply box: what it answers, "Also show in channel", and the box itself.
    private func replyBox(_ proxy: ScrollViewProxy) -> some View {
        let over = showsAlso || answer?.quote != nil
        return VStack(alignment: .leading, spacing: Space.xs) {
            if over {
                AnswerBar(answer: $answer, alsoInChannel: showsAlso ? $alsoInChannel : nil)
                    .padding(.horizontal, Space.l)
            }
            #if os(macOS)
            Composer(text: $text, pending: $pending, placeholder: "Reply in the thread", sending: false,
                     mentions: MentionContext(channel: channel), thread: root,
                     onEscape: posts.isEmpty ? nil : { toPostsUnpicked() }, sendsWhileUploading: true) { sent(proxy) }
                .keepsDraft($text, place: Drafts.place(thread: root),
                            also: Drafts.before(thread: root, in: channel, dm: model.knownChannel(channel)?.isDM == true))
            #else
            Composer(text: $text, pending: $pending, placeholder: "Reply in the thread",
                     mentions: MentionContext(channel: channel), sending: false,
                     focusTrigger: typeTrigger, typing: $typing, sendsWhileUploading: true) { sent(proxy) }
                .keepsDraft($text, place: Drafts.place(thread: root),
                            also: Drafts.before(thread: root, in: channel, dm: model.knownChannel(channel)?.isDM == true))
            #endif
        }
        .padding(.top, over ? Space.s : 0)
        .frame(maxWidth: .infinity)
        .skyEdgeBackground(top: false)
        .animation(reduceMotion ? nil : .snappy(duration: 0.2), value: over)
    }

    @ViewBuilder private func row(_ m: Message, _ proxy: ScrollViewProxy) -> some View {
        // in a thread every reply answers its root: only a reply to another reply shows its quote
        let quote = m.replyTo != nil && m.replyTo != root ? m.replyQuote : nil
        let on = m.id == landed
        let task = m.id == root ? nil : rootPost?.task?.id      // the root's task: its replies about it leave their chip off
        Group {
            #if os(macOS)
            MessageRow(message: m, highlighted: on, selected: postsFocused && m.id == selected, quote: quote,
                       onQuote: { id in jump(to: id, proxy) }, onReply: { answerPost(m) },
                       onReact: { e in Task { await react(m, e) } }, onEdit: { editing = m }, onDelete: { deleting = m },
                       channelTask: task, threadRoot: m.id == root, ring: postsFocused && m.id == selected ? ringed : nil)
                .landedMark(on && !(postsFocused && m.id == selected), pulse: pulse && on)
            #else
            MessageRow(message: m, inChannel: true, highlighted: on, quote: quote, onQuote: { id in jump(to: id, proxy) },
                       onReply: { answerPost(m) }, onReact: { e in Task { await react(m, e) } },
                       onEdit: { editText = m.editable; editing = m }, onDelete: { deleting = m }, channelTask: task,
                       threadRoot: m.id == root)
                .landedMark(on, pulse: pulse && on)
            #endif
        }
        .onDisappear { if on, Date().timeIntervalSince(landedAt) > 1 { unland() } }    // scrolled out of view
    }

    /// Reply on a post in it: the box answers that post (the root needs no quote: everything here answers it).
    private func answerPost(_ m: Message) {
        answer = m.id == root ? nil : PostAnswer(replyTo: m.id, inThread: root, quote: Replies.quote(of: m))
        typeTrigger += 1
        #if os(macOS)
        postsFocused = false
        nav?.replyFocus = true
        #endif
    }

    /// A quote's tap: to that post (a quote here is of a post here), as a jump lands.
    private func jump(to id: Int, _ proxy: ScrollViewProxy) {
        landing = JumpLanding(post: id, ask: landing.ask + 1)
    }

    /// Landed: marked, with a flash (none under Reduce Motion); on the Mac the keyboard's pick too, so J and K go on from it.
    private func land(_ post: Int) {
        selected = post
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

    /// Moved on from it (scrolled it away, picked another, replied): its mark fades, and new replies are followed again.
    private func unland() {
        if landing.ask == landedAsk { landing.post = nil }   // nor kept drawn, nor loaded back to: a newer jump stays
        guard landed != nil else { return }
        withAnimation(reduceMotion ? nil : Landed.fade) { landed = nil; pulse = false }
    }

    /// The post it's on, in the channel itself (its line at the top; on the Mac channel.side_root's key): a jump there, its
    /// channel's panel focused or opened, the post marked. On the iPhone, back to the channel it was pushed in on.
    private func goToRoot() {
        let jump = PostJump(channel: channel, post: root)
        #if os(macOS)
        nav?.go(jump)
        #else
        model.show(jump)
        #endif
    }

    /// Its first posts are drawn, wherever it opens (its newest, its first unread, a jump's post: waiting for the newest
    /// alone kept the clock running until a scroll down, as the channel's did): "PERF thread <ms> from
    /// <memory|disk|root|cold> thread <root>: <n> posts". The root alone from its channel isn't the thread yet: its line
    /// ends once the read has drawn the rest.
    private func opened() {
        guard opening != "root" || loaded else { return }
        Perf.end("thread-\(root)", "thread \(root): \(posts.count) posts", from: opening, as: "thread")
    }

    /// What it showed last, at once (MB-1125), while the read brings what's new: from memory, else its root from its
    /// channel meanwhile and its copy from disk once read (off the main thread). Only until the read lands.
    private func showHeld() {
        if let kept = model.heldThread(root) {
            posts = kept.posts
            opening = model.warmedRoots.remove(root) != nil ? "warmed" : "memory"
            return
        }
        if let r = model.channelCache[channel]?.posts.first(where: { $0.id == root }) { posts = [r]; opening = "root" }
        model.diskThread(root, channel: channel) { kept in
            guard let kept, !loaded, posts.count <= 1 else { return }
            posts = kept.posts
            opening = "disk"
        }
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            let got = AppModel.landed(try await api.thread(root), edited: model.edited[channel], removed: model.removed[channel])
            if got != posts { posts = got }
            model.hold(got, channel: channel, root: root)
            if let handle = got.first(where: { $0.id == root })?.author?.handle, model.threadRoots[root] != handle {
                model.threadRoots[root] = handle            // its panel's name, before its channel has loaded
            }
            failure = nil
            if !loaded { markOpening() }          // its replies and what's unread, before this load marks them read
            loaded = true
            if got.count == 1 { opened() }        // the root alone, drawn before it landed
            markRead()
        } catch {
            failure = LoadFailure(error)
            if !loaded { posts = [] }              // a copy shows only while its read is on its way: this one failed
        }
    }

    /// On the iPhone a thread is pushed in by you (Reply, its line, a link): an open, as an ask is elsewhere.
    private var pushed: ChannelOpen? {
        #if os(iOS)
        model.columns ? nil : ChannelOpen(channel: channel, root: root)
        #else
        nil
        #endif
    }

    /// Where it opened, marked as a jump's post is (James, channel 649 [17099]): the first reply you hadn't read, else,
    /// opened by you (ThreadOpens), the newest; none for the root alone, nor when a jump opened it at a post. The newest
    /// is in view already (it opens at its end), so only the mark comes; an earlier one is gone to, as a jump goes.
    private func markOpening() {
        guard !openMarked else { return }
        openMarked = true
        let r = replies
        let unread = rootPost?.thread?.unread ?? model.channelCache[channel]?.posts.first(where: { $0.id == root })?.thread?.unread ?? 0
        guard landing.post == nil,
              let post = OpenMark.post(in: r, seen: nil, firstUnread: ReadPlace.firstUnread(in: r, unread: unread, me: model.me?.id),
                                       me: model.me?.id, opened: openAsk != nil) else { return }
        let open = openAsk
        Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(300))      // drawn, and at its end
            guard landing.post == nil else { return }           // a jump since: it marks its own post
            if let open { ChannelOpens.shared.landed(open) }
            if post == r.last?.id { land(post) } else { landing = JumpLanding(post: post, ask: landing.ask + 1) }
        }
    }

    /// Opened again by you while it's open: to its newest reply, marked, as a jump goes. Before its first load, that load
    /// marks it.
    private func reopened(_ open: ChannelOpen) {
        guard open.n > (openAsk?.n ?? 0) else { return }
        openAsk = open
        guard openMarked, let post = replies.last(where: { !$0.deleted })?.id else { return }
        ChannelOpens.shared.landed(open)
        landing = JumpLanding(post: post, ask: landing.ask + 1)
    }

    /// Read to its newest post (its read point, not the channel's), and its line's new count gone.
    private func markRead() {
        let r = replies
        guard let newest = r.last?.id else { return }       // the root alone: a main-stream post, whose read is the channel's
        var people: [String] = []
        for h in r.compactMap(\.author?.handle) where !people.contains(h) { people.append(h) }
        let known = r.isEmpty ? nil : ThreadInfo(count: r.count, lastAt: r.last?.createdAt, lastId: r.last?.id,
                                               people: Array(people.prefix(5)), unread: 0)
        Task { await model.markThreadRead(root, through: newest, known: known) }
    }

    private func sent(_ proxy: ScrollViewProxy) {
        let body = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let files = pending.compactMap { p in
            p.result.map { OutgoingFile(name: p.name, kind: p.kind, assetId: $0.id, versionId: $0.versionId) }
        }
        let uploads = pending.filter { $0.result == nil }
        guard !body.isEmpty || !files.isEmpty || !uploads.isEmpty else { return }
        let a = PostAnswer(replyTo: answer?.replyTo ?? root, inThread: root, alsoInChannel: alsoInChannel, quote: answer?.quote)
        unland()
        text = ""
        pending = []
        answer = nil
        alsoInChannel = false
        let id = model.queue(body, files: files, uploads: uploads, answer: a, in: channel)
        Task {
            try? await Task.sleep(for: .milliseconds(50))
            withAnimation { proxy.scrollTo("bottom") }
            await deliver(id)
        }
    }

    private func deliver(_ id: UUID) async {
        guard let m = await model.deliver(id, in: channel) else {
            // its channel archived meanwhile (MB-638): core's words said, and the reply back in the box for when it's unarchived
            if let post = model.outbox[channel]?.first(where: { $0.id == id }), post.archived { back(post) }
            return
        }
        withAnimation(.easeOut(duration: 0.2)) {
            _ = model.unqueue(id, in: channel)
            if !posts.contains(where: { $0.id == m.id }) { posts.append(m) }
        }
        if model.following(root) == false { await model.loadFollows() }    // replying follows it
    }

    /// A post that wasn't sent, back in the box.
    private func back(_ post: OutgoingPost) {
        guard let post = model.unqueue(post.id, in: channel) else { return }
        text = text.isEmpty ? post.body : text + "\n" + post.body
        if let a = post.answer, a.replyTo != root { answer = a }
        alsoInChannel = post.answer?.alsoInChannel ?? false
    }

    private func toggleFollow() async {
        guard let on = model.following(root) else { return }
        do {
            try await model.setFollowing(root, !on)
            model.notice = on ? "Stopped following the thread" : "Following the thread: its replies come to your inbox"
        } catch { model.notice = LoadFailure.line("Couldn't \(on ? "unfollow" : "follow")", error) }
    }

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

    private func save(_ m: Message, _ body: String) async {
        await attempt("Couldn't save the edit") { api in
            let updated = try await api.edit(message: m.id, body: body)
            if let i = posts.firstIndex(where: { $0.id == m.id }) { posts[i] = updated }
        }
    }

    private func remove(_ m: Message) async {
        await attempt("Couldn't delete") { api in
            try await api.deleteMessage(m.id)
            posts.removeAll { $0.id == m.id }
        }
    }

    #if os(macOS)
    /// The posts' keys (keys.toml's `post.*`), as in the channel: Return answers the selected reply here (a thread has
    /// none of its own), ⇧↩ with its quote; h/l ring its items (MB-682).
    private func postKey(_ press: KeyPress, _ proxy: ScrollViewProxy) -> KeyPress.Result {
        let ids = posts.map(\.id)
        guard let m = posts.first(where: { $0.id == selected }) ?? posts.last else { return .ignored }
        func select(_ id: Int?) -> KeyPress.Result {
            reacting = false
            selected = id
            if let id { withAnimation(.snappy(duration: 0.15)) { proxy.scrollTo(id) } }
            return .handled
        }
        if ringed != nil, press.modifiers.isEmpty, press.key == .return || press.key == .escape {
            // the ring's ↩ and Esc, whatever the post's own keys: open the ringed item as a click would, or back to the post
            if press.key == .return, let item = items(of: m).first(where: { $0.id == ringed }) { open(item) }
            else { PostRing.say("Back to the post") }
            ringed = nil
            return .handled
        }
        let plain = !press.modifiers.contains(.command)
        if reacting, plain, let n = Int(press.characters), (1...MessageRow.quickReactions.count).contains(n) {
            reacting = false
            Task { await react(m, MessageRow.quickReactions[n - 1]) }
            return .handled
        }
        if reacting, press.key == .escape { reacting = false; return .handled }
        let mine = m.author?.id == model.me?.id && !m.deleted && !m.isDailies
        let outcome = Keys.shared.pressed(in: "post")
        guard case .act(let id) = outcome else {
            if case .hold = outcome { return .handled }
            return .ignored
        }
        if selected == nil, PostKeys.picksFirst(id) { return select(ids.last) }   // none picked (Esc from the box): the newest first
        if PinKeys.press(id, m, threadRoot: m.id == root, model: model) { return .handled }      // ⇧P, ⌥⇧P (MB-624)
        if ShowInCallKeys.press(id, m, model: model) { return .handled }                       // C (VOICE-16)
        if FoldKeys.press(id, m, model: model) { return .handled }                             // z (MB-685)
        if let archive = model.archives.state(of: channel), ChannelArchiveKeys.changes.contains(id) {   // MB-638
            model.notice = ChannelArchiveKeys.refused(archive, model)
            return .handled
        }
        switch id {
        case "post.next": return select(PostKeys.step(ids, from: selected, by: 1))
        case "post.previous": return select(PostKeys.step(ids, from: selected, by: -1))
        case "post.first": return select(ids.first)
        case "post.last": return select(ids.last)
        case "post.react": reacting = true; ringed = nil
        case "post.edit": if mine { editing = m } else { model.notice = "You can only edit your own posts" }
        case "post.delete": if mine { deleting = m } else { model.notice = "You can only delete your own posts" }
        case "post.reply", "post.open_side": answerPost(m)        // no thread of a thread: ↩ answers it here
        case "post.quote": answerPost(m)                           // here, with its quote over the box (the root needs none)
        case "post.item_next", "post.item_previous":    // h/l: the ring on to its next item, or the one before (MB-682)
            let all = items(of: m)
            guard let item = PostItems.step(all, from: ringed, by: id == "post.item_next" ? 1 : -1) else {
                model.notice = "That post has nothing to open"
                return .handled
            }
            ringed = item.id
            if item.kind == .words, PostShape.isLong(m.body), !OpenPosts.shared.isOpen(m.id), landed != m.id {
                withAnimation(.snappy(duration: 0.2)) { OpenPosts.shared.toggle(m.id) }    // its words, shown more
            }
            PostRing.say(PostItems.said(item, in: all))
        case "post.follow": Task { await toggleFollow() }
        case "post.copy_link":
            Pasteboard.copy(PostActions.link(m))
            model.notice = "Copied the post's link"
        case "post.copy_text":
            Pasteboard.copy(m.body)
            model.notice = "Copied the post"
        case "post.task":
            if let link = m.tasks.first?.link {            // its first chip's (MB-618)
                nav?.cardKeys = true                    // its Posts take the keys
                openURL(link)
            } else {
                model.notice = "That post isn't about a task"
            }
        case "post.link_task": model.askLinkTask(m)       // Link to Task… (MB-536)
        case "post.workflow":                           // its first workflow, as its chip opens it (MB-657)
            if let link = WorkflowRefs.links(in: MessageText.attributed(m.body)).first { openURL(link) }
            else { model.notice = "That post doesn't link a workflow" }
        case "post.author":                             // its poster's profile, as their name opens it (MB-610)
            if let handle = m.author?.handle { openURL(Ref.member(handle)) } else { model.notice = "That post has no author to open" }
        case "post.replied_to":                         // the reply it answers here, as its quote goes there (MB-610)
            if let to = m.replyTo, to != root { landing = JumpLanding(post: to, ask: landing.ask + 1) }
            else { model.notice = "That post answers the thread's first post, above" }
        case "post.show_in_finder": Task { await LocalFiles.shared.show(post: m, model: model) }   // its file on this Mac
        case "post.to_reply":
            postsFocused = false
            nav?.replyFocus = true
        case "post.to_list":
            postsFocused = false
            nav?.listFocus = true
        case "post.search": NotificationCenter.default.post(name: .focusSearch, object: nil)
        case "post.shortcuts": NotificationCenter.default.post(name: .keyMap, object: nil)
        default: return .ignored
        }
        return .handled
    }

    /// Esc in its reply box (MB-682, James, channel 5179 [23634]): its posts take the keys with none picked, the draft kept.
    private func toPostsUnpicked() {
        reacting = false
        selected = nil
        ringed = nil
        postsFocused = true
    }

    /// A post's items here, as h/l ring them: each row draws its face; a reply about the root's task leaves its chip off.
    private func items(of m: Message) -> [PostItem] {
        PostItems.of(m, channelTask: m.id == root ? nil : rootPost?.task?.id, model: model)
    }

    /// ↩ on a ringed item: what a click on it does (a task's card gives its Posts the keys, as T does).
    private func open(_ item: PostItem) {
        if let route = item.route { nav?.open(route); return }
        guard let url = item.url else { return }
        if case .item? = AppModel.route(for: url) { nav?.cardKeys = true }
        openURL(url)
    }
    #endif
}
