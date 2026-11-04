import SwiftUI

// A side thread (docs/dev/replies.md): its root, then its replies in time order with their quotes, and a reply
// box that answers in it, with "Also post in the thread", and Follow. It opens beside its thread inside the thread's
// own panel on the Mac and tile on the iPad (InPanelSides, SideSplit; James, thread 649 [18017]), and moves to a panel
// of its own from there (the thread panel kind with a `root`); it's pushed in on the iPhone. Shared with the Mac;
// the rows and the reply box are each app's own.

/// A side thread to open: its thread and its root.
struct SideRef: Codable, Hashable {
    let thread: Int
    let root: Int
}

/// Side threads open inside their thread's panel, beside its main stream (James, thread 649 [18017]; MB-592), by panel,
/// and which half of each has the keys. The Mac's Panels and the iPad's TouchTiles keep them, outside core's layout: a
/// panel's side thread goes when the panel shows anything else (another thread, a layout), and one moved to a panel of
/// its own is that panel's content instead. Plain values, so the tests run it on its own (SideSplitTests).
struct InPanelSides: Codable, Hashable {
    /// each split panel's side thread
    private(set) var open: [UUID: SideRef] = [:]
    /// the split panels whose side thread has the keys; the rest, their main stream
    private(set) var keyed: Set<UUID> = []

    var isEmpty: Bool { open.isEmpty }
    func side(in panel: UUID) -> SideRef? { open[panel] }
    /// whether `panel`'s side thread has its keys
    func onSide(_ panel: UUID) -> Bool { keyed.contains(panel) && open[panel] != nil }

    /// `ref` beside `panel`'s main stream (in place of the one there), with the keys.
    mutating func show(_ ref: SideRef, in panel: UUID) {
        open[panel] = ref
        keyed.insert(panel)
    }

    /// `panel`'s side thread closed: its main stream has the whole panel and the keys. False if it had none.
    @discardableResult mutating func close(_ panel: UUID) -> Bool {
        keyed.remove(panel)
        return open.removeValue(forKey: panel) != nil
    }

    /// The keys to `panel`'s side thread (`side`) or its main stream.
    mutating func setKeys(_ panel: UUID, side: Bool) {
        if side && open[panel] != nil { keyed.insert(panel) } else { keyed.remove(panel) }
    }

    /// Only the side threads whose panel still shows their thread's main stream: a panel switched to another thread,
    /// or closed, closes the one inside it (James: "when we switch to a new thread in that panel the subthread should
    /// auto-close").
    mutating func keep(in tree: PanelNode) {
        guard !open.isEmpty else { return }
        var shown: [UUID: PanelContent] = [:]
        for p in tree.leaves { shown[p.id] = p.content }
        let kept = open.filter { id, ref in shown[id]?.isThread(ref.thread) == true }
        if kept.count != open.count {
            open = kept
            keyed = keyed.filter { kept[$0] != nil }
        }
    }
}

/// How a panel holds its thread and the side thread open in it: side by side where it's wide enough for two threads,
/// else the side thread under the thread (James, thread 649 [18017]: "a narrow panel stacks them").
enum SideSplit {
    /// the least width for the two side by side
    static let wide: CGFloat = 660

    static func axis(_ size: CGSize) -> PanelAxis { size.width >= wide ? .h : .v }

    /// the thread's share of the panel, side by side and stacked, as the line between them was last left (SideSplitView)
    static let shareH = "sideSplit.h"
    static let shareV = "sideSplit.v"
    static let shareStart: (h: Double, v: Double) = (0.5, 0.45)
    static func share(_ axis: PanelAxis, _ defaults: UserDefaults = .standard) -> Double {
        if axis == .h { return defaults.object(forKey: shareH) as? Double ?? shareStart.h }
        return defaults.object(forKey: shareV) as? Double ?? shareStart.v
    }

    /// The two halves of a panel's `room`, the thread's first, with `share` of it (a 1 pt line between them).
    static func halves(_ room: CGRect, share: Double) -> (main: CGRect, side: CGRect) {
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
    static func across(_ d: PanelDirection, onSide: Bool, axis: PanelAxis) -> Bool {
        guard d.axis == axis else { return false }
        return onSide ? !d.forward : d.forward
    }
}

/// A thread's panel with a side thread open in it (InPanelSides): the thread and the side thread beside it, or under
/// it in a narrow panel, split where you drag the line between them. The thread stays the same view as the side
/// thread comes and goes, and as the two go from side by side to one over the other, so its draft and place stay.
struct SideSplitView<Main: View>: View {
    let side: SideRef?
    /// the side thread's buttons: to a panel of its own, and closed
    let moveOut: () -> Void
    let close: () -> Void
    /// a touch or click in a half: the keys to it (true: the side thread's)
    var keys: (Bool) -> Void = { _ in }
    @ViewBuilder var main: Main
    @AppStorage(SideSplit.shareH) private var shareH = SideSplit.shareStart.h
    @AppStorage(SideSplit.shareV) private var shareV = SideSplit.shareStart.v
    @State private var dragFrom: Double?

    var body: some View {
        GeometryReader { geo in
            let axis = SideSplit.axis(geo.size)
            let halves = SideSplit.halves(CGRect(origin: .zero, size: geo.size), share: axis == .h ? shareH : shareV)
            let layout = axis == .h ? AnyLayout(HStackLayout(spacing: 0)) : AnyLayout(VStackLayout(spacing: 0))
            layout {
                main
                    .frame(width: side == nil ? geo.size.width : halves.main.width,
                           height: side == nil ? geo.size.height : halves.main.height)
                    #if os(iOS)
                    // a finger down in a half gives it the keys, as one in a tile focuses the tile (TilePanel)
                    .simultaneousGesture(DragGesture(minimumDistance: 0).onChanged { _ in keys(false) },
                                         including: side == nil ? .subviews : .all)
                    #endif
                if let side {
                    divider(axis, geo.size)
                    SideThreadView(thread: side.thread, root: side.root, inPanel: InPanelSide(moveOut: moveOut, close: close))
                        .id(side.root)
                        .frame(width: halves.side.width, height: halves.side.height)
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
                    .onTapGesture(count: 2) { if axis == .h { shareH = SideSplit.shareStart.h } else { shareV = SideSplit.shareStart.v } }
            }
            .zIndex(1)
            .accessibilityHidden(true)
    }
}

/// A side thread open inside its thread's panel: its header's buttons move it to a panel of its own, or close it.
struct InPanelSide {
    let moveOut: () -> Void
    let close: () -> Void
}

extension Notification.Name {
    /// Open a side thread beside its thread (object: SideRef): the Mac's panels and the iPad's tiles take it.
    static let openSideThread = Notification.Name("openSideThread")
    /// Quote a post in its thread's main stream (object: Message): that thread's reply box takes it.
    static let quoteInThread = Notification.Name("quoteInThread")
}

enum SideThreads {
    /// The side thread whose reply box takes the keys as it opens (Reply, Return on a post): once.
    @MainActor static var typingIn: Int?
    /// The side thread whose posts take the keys as it opens, its newest picked (the Mac's Return on a post that has one:
    /// MB-682, James, thread 5179 [23634]): once.
    @MainActor static var readingIn: Int?

    /// Opens a side thread beside its thread; `typing` (Reply, Return on a post), with the reply box ready to type in;
    /// `reading`, its posts with the keys.
    @MainActor static func open(_ ref: SideRef, typing: Bool = true, reading: Bool = false) {
        ready(ref, typing: typing)
        readingIn = reading ? ref.root : nil
        NotificationCenter.default.post(name: .openSideThread, object: ref)
    }

    /// Whether `ref`'s reply box takes the keys as it opens: only when it's opened to reply. Opened to read (its line under
    /// a post), the keyboard stays down: on a phone it took half the screen (James, thread 649 [20276]).
    @MainActor static func ready(_ ref: SideRef, typing: Bool) {
        typingIn = typing ? ref.root : nil
    }

    /// Whether the reply box shows "Also post in the thread" on the iPhone and iPad: while you write a reply (the cursor in
    /// the box, or something in it), or with it on. The rest of the time the posts have its row (James, thread 649 [20276]).
    static func showsAlso(typing: Bool, text: String, files: Bool, on: Bool) -> Bool {
        typing || on || files || !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    /// A side thread opening beside its thread (what takes `.openSideThread`): an open by you, so it marks its newest reply
    /// (ThreadOpens), unless a jump to one of its posts opened it, whose post is marked instead.
    @MainActor static func opening(_ ref: SideRef) {
        if PostJumps.shared.fresh(thread: ref.thread, root: ref.root) == nil { ThreadOpens.shared.ask(thread: ref.thread, root: ref.root) }
    }
}

/// A side thread's posts' room, as its scroll view has it: how tall what shows of them is, and how far their end is
/// below it.
struct SideRoom: Equatable {
    var shown: CGFloat
    var fromEnd: CGFloat

    /// The room shrank from below (the keyboard came up, the row and the box over it grew) while their end was in view:
    /// it stays in view, as the thread keeps its newest post over the keyboard. Read where you'd scrolled to, it's left.
    static func keepsEnd(_ old: SideRoom, _ new: SideRoom) -> Bool {
        new.shown < old.shown - 1 && old.fromEnd < 120
    }
}

struct SideThreadView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    #if os(macOS)
    @Environment(Navigator.self) private var nav: Navigator?
    @Environment(\.openURL) private var openURL
    #else
    @Environment(\.dismiss) private var dismiss
    #endif
    let thread: Int
    let root: Int
    /// open inside its thread's panel (SideSplitView): its buttons to a panel of its own and closed; nil, a panel's own
    var inPanel: InPanelSide? = nil

    /// the root, then its replies
    @State private var posts: [Message] = []
    @State private var loaded = false
    @State private var failure: LoadFailure?
    @State private var text = ""
    @State private var pending: [PendingUpload] = []
    /// the reply in it you're answering (Reply on one), drawn as its quote over the box; nil: the root
    @State private var answer: PostAnswer?
    @State private var alsoInThread = false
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
    /// the posts' room in the panel, over the reply box: a short side thread fills it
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
    @State private var openAsk: ThreadOpen?
    @State private var openMarked = false
    /// on screen, not under a screen pushed on it (the iPhone's: a jump back to its thread steps back only from the top)
    @State private var onTop = false
    #if os(macOS)
    @FocusState private var postsFocused: Bool
    #else
    /// the cursor's in the reply box (Also post in the thread shows while you write)
    @State private var typing = false
    #endif

    private var rootPost: Message? { posts.first { $0.id == root } }
    private var replies: [Message] { posts.filter { $0.id != root } }
    private var outgoing: [OutgoingPost] { (model.outbox[thread] ?? []).filter { $0.answer?.sideOf == root } }
    private var threadTitle: String? { model.knownThread(thread)?.title ?? model.threadCache[thread]?.thread.title }
    /// "Side thread · @loupe's post" (Replies.sideTitle), as its panel's strip says it
    private var title: String { rootPost.map { Replies.sideTitle(by: $0.author?.handle) } ?? model.sideTitle(thread: thread, root: root) }
    /// "Side thread · @loupe's post", the @handle opening their profile (MB-660)
    private var linkedTitle: AttributedString {
        var out = AttributedString(title)
        if let handle = rootPost?.author?.handle, let r = out.range(of: "@" + handle) { out[r].link = Ref.member(handle) }
        return out
    }

    /// "in <its thread's title>", the title opening the thread
    private func linkedThread(_ title: String) -> AttributedString {
        var name = AttributedString(title)
        name.link = Ref.thread(thread)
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
                        HStack(spacing: Space.s) {
                            Text(replies.count == 1 ? "1 reply" : "\(replies.count) replies")
                                .font(.footnote.weight(.semibold)).foregroundStyle(.secondary)
                            Rectangle().fill(.separator).frame(height: 1)
                        }
                        .padding(.horizontal, Space.l).padding(.vertical, Space.s)
                        .accessibilityIdentifier("side-count")
                    }
                    ForEach(replies) { m in row(m, proxy).id(m.id) }
                    ForEach(outgoing) { post in
                        OutgoingRow(post: post, me: model.me,
                                    onRetry: { Task { await deliver(post.id) } },
                                    onEdit: { back(post) },
                                    onDelete: { _ = model.unqueue(post.id, in: thread) })
                    }
                    Color.clear.frame(height: 9).id("bottom")
                }
                // a short side thread sits at the bottom as tall as its room, so it's clicked where it's drawn: put there
                // by the scroll view's alignment anchor, it was drawn at the bottom but hit-tested at the top, and a
                // click on the root's Show more did nothing (James, thread 649 [13552]; the thread's own, 1018 [10811])
                .frame(minHeight: room, alignment: .bottom)
            }
            .onScrollGeometryChange(for: CGFloat.self) { g in
                max(0, g.containerSize.height - g.contentInsets.top - g.contentInsets.bottom).rounded(.down)
            } action: { _, now in room = now }
            // it opens at its newest reply; Show more then opens a post downwards, as in the thread, rather than
            // keeping the bottom where it was and pushing what you were reading up out of sight
            .defaultScrollAnchor(.bottom, for: .initialOffset)
            .overlay {
                if posts.isEmpty {
                    if let failure { LoadFailedView(failure: failure) { await load() } } else if !loaded { LoadingView() }
                }
            }
            #if os(iOS)
            // the keyboard put away as in the thread (James, thread 649 [20276]): drag the posts down (Messages), or tap them
            .scrollDismissesKeyboard(.interactively)
            .simultaneousGesture(TapGesture().onEnded {
                UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
            })
            // the keyboard (and the row and box over it) takes room from below without moving the posts, so at the newest
            // reply the newest went behind it: when the posts' room shrinks at their end, they keep their end in view
            .onScrollGeometryChange(for: SideRoom.self) { g in
                SideRoom(shown: (g.containerSize.height - g.contentInsets.top - g.contentInsets.bottom).rounded(),
                         fromEnd: (g.contentSize.height + g.contentInsets.bottom - g.visibleRect.maxY).rounded())
            } action: { old, new in
                if SideRoom.keepsEnd(old, new) { proxy.scrollTo("bottom", anchor: .bottom) }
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
                guard now == true, let nav, nav.panels.focusedSide == SideRef(thread: thread, root: root), !posts.isEmpty else { return }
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
            // over its posts, as a thread's title is, and staying put while they scroll, so it's always clear it's a side
            // thread (James, thread 649 [17184])
            .safeAreaInset(edge: .top, spacing: 0) { header }
            .safeAreaInset(edge: .bottom, spacing: 0) {
                if let archive = model.archives.state(of: thread) {     // its thread is archived (MB-638): readable, no replies
                    ArchivedBar(thread: thread, channel: model.knownThread(thread)?.channel, archive: archive)
                } else {
                    replyBox(proxy)
                }
            }
            .environment(\.threadArchived, model.archives.state(of: thread) != nil)
            .onChange(of: posts.last?.id) { old, _ in
                model.settleOutbox(thread, with: posts.suffix(8))
                // to the newest as it opens, and to your own reply; someone else's never moves where you're reading
                // (MB-854, James, thread 649 [34401]): Jump to Latest counts it. A jump's post stays in view.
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
                guard let jump, jump.thread == thread else { return }
                if jump.root == root { landing = JumpLanding(post: jump.post, ask: landing.ask + 1) }
                #if os(iOS)
                // to a post in its thread's main stream, on the iPhone: back to the thread it's pushed in on, which goes there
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
            EditPostSheet(text: $editText, original: m.body, place: "edit-\(m.id)") { Task { await save(m, editText) } }
        }
        #else
        .sheet(item: $editing) { m in
            EditPostSheet(original: m.body, place: "edit-\(m.id)") { body in Task { await save(m, body) } }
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
            if let jump = PostJumps.shared.fresh(thread: thread, root: root) { landing = JumpLanding(post: jump.post, ask: 1) }
            if openAsk == nil { openAsk = ThreadOpens.shared.fresh(thread: thread, root: root) ?? pushed }   // you opened it
        }
        .onChange(of: ThreadOpens.shared.latest) { _, open in      // opened again while it's open (Reply, its line): its newest
            if let open, open.thread == thread, open.root == root { reopened(open) }
            #if os(macOS)
            if SideThreads.readingIn == root { SideThreads.readingIn = nil; readsKeys = true }
            #endif
        }
        .onDisappear { onTop = false }
        .onAppear {
            #if os(macOS)
            if SideThreads.readingIn == root { SideThreads.readingIn = nil; readsKeys = true }
            #endif
            guard SideThreads.typingIn == root else { return }
            SideThreads.typingIn = nil
            typeTrigger += 1
            #if os(macOS)
            Task { try? await Task.sleep(for: .milliseconds(150)); nav?.replyFocus = true }
            #endif
        }
        // others' posts as they arrive; one events couldn't draw whole (files) reloads it
        .onChange(of: model.sideArrived[root]) { _, arrived in
            if let arrived, let merged = Replies.merged(posts, with: arrived) { posts = merged; markRead() }
        }
        .reload(on: model.sideRevs[root], every: .milliseconds(1500)) { await load() }
        .onChange(of: model.edited[thread]) { _, now in
            if let changed = ThreadPages.changed(posts, edited: now ?? [], removed: []) { posts = changed }
        }
        .onChange(of: model.removed[thread]) { _, now in
            if let changed = ThreadPages.changed(posts, edited: [], removed: now ?? []) { posts = changed }
        }
        .onChange(of: model.gaps) { _, _ in Task { await load() } }
    }

    /// Over its posts, pinned: what it is, whose post it's on and the thread it's in, and Follow; then that post as a
    /// quote's line, which goes to it in the thread (James, thread 649 [14224]).
    private var header: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            HStack(spacing: Space.s) {
                Image(systemName: Replies.sideSymbol).foregroundStyle(.secondary)
                VStack(alignment: .leading, spacing: 1) {
                    if showsTitle {
                        Text(linkedTitle).font(.headline).lineLimit(1)
                            .accessibilityIdentifier("side-title")
                    }
                    if let threadTitle { Text(linkedThread(threadTitle)).font(.caption).foregroundStyle(.secondary).lineLimit(1) }
                }
                Spacer(minLength: Space.s)
                followButton
                if let inPanel { panelButtons(inPanel) }
            }
            if let r = rootPost { SideRootLine(root: r, keys: rootKeys) { goToRoot() } }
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

    /// Inside its thread's panel: to a panel of its own, as side threads opened before (James, thread 649 [18017]), and
    /// closed, the thread taking the whole panel again.
    private func panelButtons(_ inPanel: InPanelSide) -> some View {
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
            .help(Keys.shared.hint("Close the side thread", "panels.close"))
            #endif
            .accessibilityLabel("Close the side thread")
            .accessibilityIdentifier("side-close")
        }
        .buttonStyle(.borderless)
        .foregroundStyle(.secondary)
    }

    /// "Also post in the thread" over the reply box: always on the Mac; on the iPhone and iPad while you write a reply, so
    /// the rest of the time the posts have its row (SideThreads.showsAlso).
    private var showsAlso: Bool {
        #if os(macOS)
        true
        #else
        SideThreads.showsAlso(typing: typing, text: text, files: !pending.isEmpty, on: alsoInThread)
        #endif
    }

    /// The reply box: what it answers, "Also post in the thread", and the box itself.
    private func replyBox(_ proxy: ScrollViewProxy) -> some View {
        let over = showsAlso || answer?.quote != nil
        return VStack(alignment: .leading, spacing: Space.xs) {
            if over {
                AnswerBar(answer: $answer, alsoInThread: showsAlso ? $alsoInThread : nil)
                    .padding(.horizontal, Space.l)
            }
            #if os(macOS)
            Composer(text: $text, pending: $pending, placeholder: "Reply in the side thread", sending: false,
                     mentions: MentionContext(thread: thread, channel: model.knownThread(thread)?.channel), side: root,
                     onEscape: posts.isEmpty ? nil : { toPostsUnpicked() }, sendsWhileUploading: true) { sent(proxy) }
                .keepsDraft($text, place: "side-\(root)")
            #else
            Composer(text: $text, pending: $pending, placeholder: "Reply in the side thread",
                     mentions: MentionContext(thread: thread, channel: model.knownThread(thread)?.channel), sending: false,
                     focusTrigger: typeTrigger, typing: $typing, sendsWhileUploading: true) { sent(proxy) }
                .keepsDraft($text, place: "side-\(root)")
            #endif
        }
        .padding(.top, over ? Space.s : 0)
        .frame(maxWidth: .infinity)
        .skyEdgeBackground(top: false)
        .animation(reduceMotion ? nil : .snappy(duration: 0.2), value: over)
    }

    @ViewBuilder private func row(_ m: Message, _ proxy: ScrollViewProxy) -> some View {
        // in a side thread every reply answers its root: only a reply to another reply shows its quote
        let quote = m.replyTo != nil && m.replyTo != root ? m.replyQuote : nil
        let on = m.id == landed
        let task = m.id == root ? nil : rootPost?.task?.id      // the root's task: its replies about it leave their chip off
        Group {
            #if os(macOS)
            MessageRow(message: m, highlighted: on, selected: postsFocused && m.id == selected, quote: quote,
                       onQuote: { id in jump(to: id, proxy) }, onReply: { answerPost(m) },
                       onReact: { e in Task { await react(m, e) } }, onEdit: { editing = m }, onDelete: { deleting = m },
                       threadTask: task, sideRoot: m.id == root, ring: postsFocused && m.id == selected ? ringed : nil)
                .landedMark(on && !(postsFocused && m.id == selected), pulse: pulse && on)
            #else
            MessageRow(message: m, inThread: true, highlighted: on, quote: quote, onQuote: { id in jump(to: id, proxy) },
                       onReply: { answerPost(m) }, onReact: { e in Task { await react(m, e) } },
                       onEdit: { editText = m.body; editing = m }, onDelete: { deleting = m }, threadTask: task,
                       sideRoot: m.id == root)
                .landedMark(on, pulse: pulse && on)
            #endif
        }
        .onDisappear { if on, Date().timeIntervalSince(landedAt) > 1 { unland() } }    // scrolled out of view
    }

    /// Reply on a post in it: the box answers that post (the root needs no quote: everything here answers it).
    private func answerPost(_ m: Message) {
        answer = m.id == root ? nil : PostAnswer(replyTo: m.id, sideOf: root, quote: Replies.quote(of: m))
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

    /// The post it's on, in the thread itself (its line at the top; on the Mac thread.side_root's key): a jump there, its
    /// thread's panel focused or opened, the post marked. On the iPhone, back to the thread it was pushed in on.
    private func goToRoot() {
        let jump = PostJump(thread: thread, post: root)
        #if os(macOS)
        nav?.go(jump)
        #else
        model.show(jump)
        #endif
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            let got = try await api.sideThread(root, in: thread)
            if got != posts { posts = got }
            if let handle = got.first(where: { $0.id == root })?.author?.handle, model.sideRoots[root] != handle {
                model.sideRoots[root] = handle            // its panel's name, before its thread has loaded
            }
            failure = nil
            if !loaded { markOpening() }          // its replies and what's unread, before this load marks them read
            loaded = true
            markRead()
        } catch { failure = LoadFailure(error) }
    }

    /// On the iPhone a side thread is pushed in by you (Reply, its line, a link): an open, as an ask is elsewhere.
    private var pushed: ThreadOpen? {
        #if os(iOS)
        model.columns ? nil : ThreadOpen(thread: thread, root: root)
        #else
        nil
        #endif
    }

    /// Where it opened, marked as a jump's post is (James, thread 649 [17099]): the first reply you hadn't read, else,
    /// opened by you (ThreadOpens), the newest; none for the root alone, nor when a jump opened it at a post. The newest
    /// is in view already (it opens at its end), so only the mark comes; an earlier one is gone to, as a jump goes.
    private func markOpening() {
        guard !openMarked else { return }
        openMarked = true
        let r = replies
        let unread = rootPost?.side?.unread ?? model.threadCache[thread]?.posts.first(where: { $0.id == root })?.side?.unread ?? 0
        guard landing.post == nil,
              let post = OpenMark.post(in: r, seen: nil, firstUnread: ReadPlace.firstUnread(in: r, unread: unread, me: model.me?.id),
                                       me: model.me?.id, opened: openAsk != nil) else { return }
        let open = openAsk
        Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(300))      // drawn, and at its end
            guard landing.post == nil else { return }           // a jump since: it marks its own post
            if let open { ThreadOpens.shared.landed(open) }
            if post == r.last?.id { land(post) } else { landing = JumpLanding(post: post, ask: landing.ask + 1) }
        }
    }

    /// Opened again by you while it's open: to its newest reply, marked, as a jump goes. Before its first load, that load
    /// marks it.
    private func reopened(_ open: ThreadOpen) {
        guard open.n > (openAsk?.n ?? 0) else { return }
        openAsk = open
        guard openMarked, let post = replies.last(where: { !$0.deleted })?.id else { return }
        ThreadOpens.shared.landed(open)
        landing = JumpLanding(post: post, ask: landing.ask + 1)
    }

    /// Read to its newest post (its read point, not the thread's), and its line's new count gone.
    private func markRead() {
        let r = replies
        guard let newest = r.last?.id else { return }       // the root alone: a main-stream post, whose read is the thread's
        var people: [String] = []
        for h in r.compactMap(\.author?.handle) where !people.contains(h) { people.append(h) }
        let known = r.isEmpty ? nil : SideInfo(count: r.count, lastAt: r.last?.createdAt, lastId: r.last?.id,
                                               people: Array(people.prefix(5)), unread: 0)
        Task { await model.markSideRead(root, in: thread, through: newest, known: known) }
    }

    private func sent(_ proxy: ScrollViewProxy) {
        let body = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let files = pending.compactMap { p in
            p.result.map { OutgoingFile(name: p.name, kind: p.kind, assetId: $0.id, versionId: $0.versionId) }
        }
        let uploads = pending.filter { $0.result == nil }
        guard !body.isEmpty || !files.isEmpty || !uploads.isEmpty else { return }
        let a = PostAnswer(replyTo: answer?.replyTo ?? root, sideOf: root, alsoInThread: alsoInThread, quote: answer?.quote)
        unland()
        text = ""
        pending = []
        answer = nil
        alsoInThread = false
        let id = model.queue(body, files: files, uploads: uploads, answer: a, in: thread)
        Task {
            try? await Task.sleep(for: .milliseconds(50))
            withAnimation { proxy.scrollTo("bottom") }
            await deliver(id)
        }
    }

    private func deliver(_ id: UUID) async {
        guard let m = await model.deliver(id, in: thread) else {
            // its thread archived meanwhile (MB-638): core's words said, and the reply back in the box for when it's unarchived
            if let post = model.outbox[thread]?.first(where: { $0.id == id }), post.archived { back(post) }
            return
        }
        withAnimation(.easeOut(duration: 0.2)) {
            _ = model.unqueue(id, in: thread)
            if !posts.contains(where: { $0.id == m.id }) { posts.append(m) }
        }
        if model.following(root) == false { await model.loadFollows() }    // replying follows it
    }

    /// A post that wasn't sent, back in the box.
    private func back(_ post: OutgoingPost) {
        guard let post = model.unqueue(post.id, in: thread) else { return }
        text = text.isEmpty ? post.body : text + "\n" + post.body
        if let a = post.answer, a.replyTo != root { answer = a }
        alsoInThread = post.answer?.alsoInThread ?? false
    }

    private func toggleFollow() async {
        guard let on = model.following(root) else { return }
        do {
            try await model.setFollowing(root, !on)
            model.notice = on ? "Stopped following the side thread" : "Following the side thread: its replies come to your inbox"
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
    /// The posts' keys (keys.toml's `post.*`), as in the thread: Return answers the selected reply here (a side thread has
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
        if PinKeys.press(id, m, sideRoot: m.id == root, model: model) { return .handled }      // ⇧P, ⌥⇧P (MB-624)
        if ShowInCallKeys.press(id, m, model: model) { return .handled }                       // C (VOICE-16)
        if FoldKeys.press(id, m, model: model) { return .handled }                             // z (MB-685)
        if let archive = model.archives.state(of: thread), ThreadArchiveKeys.changes.contains(id) {   // MB-638
            model.notice = ThreadArchiveKeys.refused(archive, model)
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
        case "post.reply", "post.open_side": answerPost(m)        // no side thread of a side thread: ↩ answers it here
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
            else { model.notice = "That post answers the side thread's post, above" }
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

    /// Esc in its reply box (MB-682, James, thread 5179 [23634]): its posts take the keys with none picked, the draft kept.
    private func toPostsUnpicked() {
        reacting = false
        selected = nil
        ringed = nil
        postsFocused = true
    }

    /// A post's items here, as h/l ring them: each row draws its face; a reply about the root's task leaves its chip off.
    private func items(of m: Message) -> [PostItem] {
        PostItems.of(m, threadTask: m.id == root ? nil : rootPost?.task?.id, model: model)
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
