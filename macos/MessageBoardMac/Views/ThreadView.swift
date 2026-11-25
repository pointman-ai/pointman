import SwiftUI
import UniformTypeIdentifiers

// MARK: - a thread

struct ThreadView: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav: Navigator?
    @Environment(\.openURL) private var openURL
    @Environment(\.controlActiveState) private var active
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    /// one of several panels: the panel's strip has its title and menu, so the window's are left alone
    @Environment(\.inPanel) private var inPanel
    /// the panel's strip shows all the time (`app.panes.bar`): it has the title, so the thread needn't
    @Environment(\.panelBar) private var bar
    /// the window's toolbar has the thread's More menu, over this view (ThreadMenuAbove): the view only says what's in it
    @Environment(\.threadMenuAbove) private var menuAbove
    let threadId: Int
    var focus: Int?
    /// what the thread is about, above its posts in place of its title bar: an item's task card
    /// (thread 2141). The thread then opens at the top, and its first post (the item's words) isn't repeated.
    var lead: AnyView? = nil
    /// what happened to it, among the posts at their times (the item's moves)
    var events: [ThreadEvent] = []
    var title: String? = nil
    @State private var thread: ForumThread?
    @State private var posts: [Message] = []

    /// `cached`: what the app has of the thread, drawn in the view's first frame rather than after it
    /// appears (MB-309: a whole render pass less). `me` places the new-posts line, as showCached does.
    init(threadId: Int, focus: Int? = nil, lead: AnyView? = nil, events: [ThreadEvent] = [], title: String? = nil,
         cached: ThreadDetail? = nil, me: Int? = nil) {
        self.threadId = threadId
        self.focus = focus
        self.lead = lead
        self.events = events
        self.title = title
        _following = State(initialValue: focus == nil && lead == nil)
        _landing = State(initialValue: JumpLanding(post: focus, ask: focus == nil ? 0 : 1))     // it opened at a post
        guard let t = cached, !t.posts.isEmpty else { return }
        _thread = State(initialValue: t.thread)
        _posts = State(initialValue: t.posts)
        _earlier = State(initialValue: t.earlier)
        _present = State(initialValue: t.present ?? [])
        _status = State(initialValue: t.status ?? [])
        let unread = ReadPlace.firstUnread(in: t.posts, unread: t.thread.unread, me: me)
        _firstUnread = State(initialValue: unread)
        if unread != nil { _following = State(initialValue: false) }       // it opens there
        _newCount = State(initialValue: t.thread.unread)
        let start = PostEntry.start(t.posts, earliest: nil, keeping: [focus], window: Self.window)
        _earliest = State(initialValue: t.posts[start].id)
    }
    @State private var text = ""
    @State private var pending: [PendingUpload] = []
    /// Quote in Thread: the post the next reply answers, its quote over the box (Support/Replies.swift)
    @State private var answer: PostAnswer?
    @State private var failure: LoadFailure?
    @State private var runs: [AgentRun] = []
    @State private var present: [Presence] = []
    /// what's going on here, from core (Support/ThreadStatus.swift)
    @State private var status: [StatusLine] = []
    /// where its posts came from as it opened: cache, prefetched or cold (Perf, MB-199)
    @State private var opening: String?
    @State private var renaming = false
    @State private var newTitle = ""
    /// the Call button's picker (VOICE-16): its click, the Thread menu's Start a Call… and ⇧⌘H
    @State private var callPicking = false
    @State private var editing: Message?
    @State private var readUpTo = 0
    /// where you'd read up to when the thread opened: the first post after it, and how many came after
    @State private var firstUnread: Int?
    @State private var newCount = 0
    @State private var dropping = false
    /// the post picked with the keyboard, while the posts have the keys (PostKeys.swift)
    @State private var selected: Int?
    /// the item h/l have ringed on it (PostItems, MB-682): its id; nil, the post itself
    @State private var ringed: String?
    /// a jump here (PostJumps, a quote's click, the post it opened at): the post and the ask, the post it landed on (marked
    /// until you scroll it away, pick another or reply) and its flash, and the last ask whose post wasn't in the main stream
    @State private var landing = JumpLanding()
    @State private var landed: Int?
    @State private var landedAt = Date.distantPast
    @State private var pulse = false
    @State private var lookedFor = 0
    /// the ask that made the mark: only that landing goes with it, not one that has started since
    @State private var landedAsk = 0
    /// opening it (ThreadOpens, James 649 [17099]): the last ask to open it by you, and whether where it opened is marked
    @State private var openAsk: ThreadOpen?
    @State private var openMarked = false
    @FocusState private var postsFocused: Bool
    @State private var reacting = false
    @State private var deleting: Message?
    /// the first post drawn, once the thread has loaded: a long thread opens on its latest posts
    /// (PostEntry.window), and new ones are added below without dropping any from the top
    @State private var earliest: Int?
    /// what core has before the posts loaded (MB-200, ThreadPages.swift): the cursor for them (nil: the
    /// posts start at the thread's first), whether they're on their way, whether you're near the top
    /// of what's loaded, and whether you've scrolled at all
    @State private var earlier: String?
    @State private var loadingEarlier = false
    /// on screen: a wait for the scroll view ends when it isn't (iobugs, thread 7376)
    @State private var shown = false
    @State private var nearTop = false
    @State private var scrolled = false
    @State private var scroll = ThreadScroll()
    @State private var position = ScrollPosition(idType: Int.self)
    /// the newest post kept in view as the posts are drawn (followsNewest, JumpToLatest.swift): from the
    /// start when the thread opens at its end, and again once you stop scrolling at the end
    @State private var following = true
    /// the posts' rows on screen, out of SwiftUI's sight (a row coming or going redraws nothing), and the lazy
    /// stack's identity: a new one when it has stopped drawing them (checkDrawn)
    @State private var drawn = DrawnRows()
    @State private var stack = 0
    /// the posts' room in the panel, under its title and over the reply box: a short thread fills it (`page`)
    @State private var room: CGFloat = 0
    /// a moment after core's first answer: from then on a post from someone else never moves the view (MB-854)
    @State private var opened = false
    /// the newest post core gave (not ones sent from here or drawn from events): a new post's reload
    /// asks only for what's after it; and a tick per run change, for one fetch of the runs after a burst
    @State private var loadedThrough: Int?
    /// when the thread was last asked of core in full, and its read mark waiting to go (MB-311)
    @State private var loadedAt = Date.distantPast
    @State private var readMark: Task<Void, Never>?
    @State private var runsChanged = 0
    /// the bottom of the posts is on screen (the visit's read to the end, Support/Engagements.swift)
    @State private var endShown = false

    private var mine: Bool { thread?.author?.id == model.me?.id }
    /// archived (MB-638): it reads as before, but takes no posts, edits, reactions or new title until it's unarchived
    private var archive: ThreadArchive? { thread.flatMap { model.archives.state($0) } }
    private var start: Int { PostEntry.start(posts, earliest: earliest, keeping: [landing.post, firstUnread, selected], window: Self.window) }

    /// How many posts are drawn at once: the latest when a thread opens, and while you're at the newest post; the
    /// earlier ones go in above as you scroll up to them (loadEarlier). Each resize or zoom laid out every row the lazy
    /// stack held near the view: up to 90 rows a resize in a 150-post window, 40 in one of 40, and the main thread's
    /// time a resize fell from 1.2-1.3 s to 0.75 s (thread 1018 [10086]). On the iPhone it's still PostEntry.window.
    private static let window = 40

    /// Up to this many posts are drawn all at once, in a plain stack, rather than lazily (VEL-17). A lazy stack places
    /// the posts it hasn't drawn by an estimate from those it has, and a few posts of very different heights threw it out
    /// by thousands of points: two posts with a picture then three lines opened at the top, went to the end with no row
    /// drawn, and checkDrawn started the stack over 250 ms later (0.45 s an open where 0.07 s draws it, the Air's
    /// render-bench); opened at the end, two tall posts then three short ones put the end past the posts and drew none.
    /// A few posts drawn at once cost little, and their stack knows its height, so the thread opens at its real end.
    private static let eager = 8

    /// the thread itself; `body` adds what keeps it current (in two parts, so it type-checks in time)
    private var page: some View {
        ScrollViewReader { proxy in
            let eager = shownPosts(from: start).count <= Self.eager
            ScrollView {
                PostsStack(eager: eager) {
                    if let lead { lead }
                    if let sync = thread?.sync { syncNotice(sync) }
                    let start = start
                    if start > 0 {
                        showEarlier(start, proxy)
                    } else if earlier != nil {
                        EarlierPostsRow(loading: loadingEarlier) { scrolled = true; Task { await loadEarlier() } }
                    }
                    let shown = shownPosts(from: start)
                    let placed = ThreadEvent.place(events, among: shown)
                    // one view per post, dividers inside it (PostEntry): long threads froze the Mac otherwise
                    ForEach(PostEntry.rows(shown, firstUnread: firstUnread)) { row in
                        let m = row.message
                        ThreadPostRow(row: row, happened: placed.before[m.id] ?? [], newCount: newCount,
                                      highlighted: m.id == landed, landed: m.id == landed, pulse: pulse && m.id == landed,
                                      selected: postsFocused && m.id == selected,
                                      reacting: reacting && postsFocused && m.id == selected,
                                      ring: postsFocused && m.id == selected ? ringed : nil,
                                      threadTask: thread?.task?.id,
                                      onQuote: { id in go(to: id) },
                                      onSide: { openSide(m) },
                                      onReply: { openSide(m) },
                                      onQuoteInThread: { quoteInThread(m) },
                                      onReact: { e in Task { await react(m, e) } },
                                      onEdit: { editing = m },
                                      onDelete: { Task { await remove(m) } })
                        .equatable()
                        .id(m.id)
                        .onDisappear {
                            drawn.ids.remove(m.id)
                            if drawn.ids.isEmpty { checkDrawn() }
                            if m.id == landed, Date().timeIntervalSince(landedAt) > 1 { unland() }   // scrolled out of view
                        }
                        .onAppear {                   // from the click (Navigator.show) to its newest post drawn (MB-307)
                            drawn.ids.insert(m.id)
                            if m.id == posts.last?.id {
                                Perf.end("thread-\(threadId)", PerfDrawn.thread(threadId, posts, shown: posts.count - start), from: opening, as: "thread")
                            }
                        }
                    }
                    if !placed.after.isEmpty {
                        VStack(alignment: .leading, spacing: 0) { ForEach(placed.after) { $0.view } }
                    }
                    ForEach((model.outbox[threadId] ?? []).filter { Replies.inMainStream($0.answer) }) { post in
                        OutgoingRow(post: post, me: model.me,
                                    onRetry: { Task { await deliver(post.id) } },
                                    onEdit: { edit(post) },
                                    onDelete: { model.discard(post.id, in: threadId) })
                    }
                    Color.clear.frame(height: 9).id("bottom")     // the margin below the posts: scrolling to it is the very end
                        .onAppear { if !eager { endShown = true } }        // drawn at once, it's in view by geometry (below)
                        .onDisappear { endShown = false }
                }
                // where a short thread sits: at the bottom, as tall as the room it has, so it's clicked where it's drawn.
                // Put there by the scroll view's alignment anchor, it was drawn at the bottom but hit-tested at the top
                // (James, thread 1018 [10811]): clicks on its lower posts did nothing, and higher up they acted on what
                // was drawn further down.
                .frame(minHeight: focus == nil && lead == nil ? room : nil, alignment: .bottom)
                .id(stack)
            }
            // where a few posts open: at their end, so the first frame draws the newest (VEL-17). Only a stack drawn at once:
            // a lazy one's end is its estimate's, and there the anchor drew no rows (9175 [9280]; keys-smoke, two tall
            // posts then three short), so followsNewest takes a long thread to its end
            .defaultScrollAnchor(eager && focus == nil && lead == nil ? .bottom : nil, for: .initialOffset)
            .onScrollGeometryChange(for: Bool.self) { g in        // a stack drawn at once: its end in view (readToEnd)
                g.contentSize.height + g.contentInsets.bottom - g.visibleRect.maxY < 9
            } action: { _, now in if eager { endShown = now } }
            .onScrollGeometryChange(for: CGFloat.self) { g in
                max(0, g.containerSize.height - g.contentInsets.top - g.contentInsets.bottom).rounded(.down)
            } action: { _, now in room = now }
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
                guard [.tracking, .interacting, .decelerating].contains(phase) else { return }
                scrolled = true
                if landing.post != nil { landing.post = nil }       // a jump still placing itself stops: you're scrolling
                if nearTop { Task { await loadEarlier() } }
            }
            .task(id: landingLoaded) {           // a jump: to its post once it's loaded, centred, then marked
                guard let post = landingLoaded.post else { return }
                if let i = posts.firstIndex(where: { $0.id == post }), start > 0, i - start < 8 {
                    earliest = posts[max(0, i - 8)].id          // posts drawn above it too, to centre it among
                }
                try? await Task.sleep(for: .milliseconds(landingLoaded.ask <= 1 ? 300 : 50))
                following = false
                withAnimation(reduceMotion ? nil : .default) { proxy.scrollTo(post, anchor: .center) }
                for _ in 0..<2 {                 // a lazy stack places far posts by estimate: each pass draws
                    try? await Task.sleep(for: .milliseconds(300))  // the ones around it, and lands nearer
                    proxy.scrollTo(post, anchor: .center)
                }
                if !Task.isCancelled { land(post) }
            }
            .modifier(OpenAsks(threadId: threadId, go: { go(to: $0) }, reopened: { reopened($0) }))
            .task(id: firstUnread) {             // open where you left off, not at the bottom
                if focus == nil, firstUnread != nil, lead == nil {
                    try? await Task.sleep(for: .milliseconds(300))
                    following = false
                    if let firstUnread { proxy.scrollTo(firstUnread, anchor: .top) }   // its row starts with the new-posts line
                }
            }
            .jumpToLatest(posts: posts, proxy: proxy)
            .followsNewest($following, newest: posts.last?.id, mine: model.me != nil && posts.last?.author?.id == model.me?.id,
                          opening: !opened, proxy: proxy)
            .onChange(of: firstUnread) { _, now in if now != nil, focus == nil { following = false } }   // it opens there
            .onChange(of: selected) { _, now in if landed != nil, now != landed { unland() } }   // you picked another
            .onChange(of: following) { _, now in if now { keepWindow() } }
            .background {                              // takes the keys only when you move to the posts
                Color.clear.frame(width: 1, height: 1)
                    .focusable()
                    .focusEffectDisabled()
                    .focused($postsFocused)
                    .onKeyPress(phases: .down) { press in postKey(press, proxy) }
                    .accessibilityHidden(true)
            }
            .refTargets(selectedTitle, selectedRefs, live: postsFocused)    // ⌥⌘L on the selected post (MB-660)
            .onChange(of: nav?.postsFocus) { _, now in
                // a side thread with the keys, its own panel or the side half of this one: they're its (Support/SideThread.swift)
                guard now == true, let nav, nav.thread == threadId, nav.panels.focusedSide == nil else { return }
                nav.postsFocus = false
                guard !posts.isEmpty else { return }
                if selected == nil || !posts.contains(where: { $0.id == selected }) { selected = posts.last?.id }
                postsFocused = true
                if let selected { withAnimation(.snappy) { proxy.scrollTo(selected) } }
            }
            .onChange(of: postsFocused) { _, now in if !now { reacting = false; ringed = nil } }
            .onChange(of: selected) { _, _ in ringed = nil }        // the ring is the picked post's
            .onReceive(NotificationCenter.default.publisher(for: .threadCommand)) { note in   // ⌘J
                if note.object as? ThreadCommand == .jumpToLatest, nav?.thread == threadId {
                    landing.post = nil                      // a jump still placing itself stops
                    withAnimation(.snappy) { proxy.scrollTo("bottom", anchor: .bottom) }
                }
            }
            .safeAreaInset(edge: .top, spacing: 0) {         // the title stays put while the posts scroll
                if let thread {
                    VStack(spacing: 0) {
                        if lead == nil { titleBar(thread) }       // a task card has its own title
                        if let failure { StaleBanner(failure: failure) { await load() } }   // the last refresh failed
                    }
                }
            }
            .safeAreaInset(edge: .bottom, spacing: 0) {
                VStack(spacing: 0) {
                    atWork
                    if let archive, let thread {               // where the reply box was, until it's unarchived (MB-638)
                        ArchivedBar(thread: threadId, channel: thread.channelId, archive: archive)
                    } else {
                        if answer != nil {
                            AnswerBar(answer: $answer).padding(.horizontal, 16).padding(.top, 8)
                                .frame(maxWidth: .infinity).skyEdgeBackground(top: false)
                        }
                        Composer(text: $text, pending: $pending, placeholder: lead == nil ? "Reply to \(thread?.title ?? "the thread")" : "Comment on \(title ?? "it")",
                                 sending: false, mentions: MentionContext(thread: threadId, channel: thread?.channelId),
                                 onEditLast: {
                                     editing = posts.last { $0.author?.id == model.me?.id && !$0.deleted && !$0.isDailies }
                                 }, onEscape: posts.isEmpty ? nil : { toPostsUnpicked() }, sendsWhileUploading: true) {
                            guard let id = send() else { return }
                            unland()
                            Task {
                                try? await Task.sleep(for: .milliseconds(50))
                                withAnimation { proxy.scrollTo("bottom") }
                                await deliver(id)
                            }
                        }
                    }
                }
                // what you were writing, back when you return (649 [2420]), kept while it's archived too
                .keepsDraft($text, place: "thread-\(threadId)")
                .keepsDraftFiles($pending, place: "thread-\(threadId)")
            }
        }
        .environment(\.threadArchived, archive != nil)          // its posts without react, reply or edit (MB-638)
        .dropDestination(for: URL.self) { urls, _ in
            guard let api = model.api, archive == nil else { return false }
            for url in urls where url.isFileURL { Uploader.start(url, api: api, into: $pending) }
            return true
        } isTargeted: { dropping = $0 }
        .overlay {
            if dropping {
                RoundedRectangle(cornerRadius: 12).stroke(Color.accentColor, style: StrokeStyle(lineWidth: 3, dash: [8]))
                    .background(Color.accentColor.opacity(0.06))
                    .overlay(Label("Drop to attach", systemImage: "paperclip").font(.title3.weight(.semibold)))
                    .padding(8).allowsHitTesting(false)
            }
        }
        .modifier(ThreadWindowTitle(on: !inPanel, title: title ?? thread?.title ?? "Thread",
                                    subtitle: model.channels.first { $0.id == thread?.channelId }?.title ?? ""))
        .preference(key: ThreadMenuKey.self, value: inPanel || !menuAbove ? nil
                    : ThreadMoreItems(thread: threadId, channel: thread?.channelId, rename: mine && lead == nil && archive == nil,
                                      archived: thread != nil && lead == nil ? archive != nil : nil, syncs: thread?.sync != nil))
        .toolbar {
            if !inPanel && !menuAbove { ToolbarItem {
                Menu {
                    Button("Copy Link") {
                        Pasteboard.copy(PostActions.thread(threadId))
                        model.notice = "Copied the thread's link"
                    }
                    if mine && lead == nil && archive == nil {     // an item's thread keeps its ref and title
                        Button("Rename…") { newTitle = thread?.title ?? ""; renaming = true }
                    }
                    if let thread, lead == nil {                    // MB-638
                        ArchiveItem(thread: threadId, channel: thread.channelId, archived: archive != nil)
                    }
                    if let sync = thread?.sync {
                        Divider()
                        Button("Stop Auto-Sync", role: .destructive) { Task { await stopSync(sync) } }
                    }
                } label: { Label("More", systemImage: "ellipsis.circle") }
            }
            }
        }
        .overlay {
            if thread == nil {
                if let failure { LoadFailedView(failure: failure) { await load() } } else { LoadingView() }
            }
        }
        .alert("Rename thread", isPresented: $renaming) {
            TextField("Title", text: $newTitle)
            Button("Save") { Task { await rename() } }
            Button("Cancel", role: .cancel) {}
        }
        .alert("Delete this post?", isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } })) {
            Button("Delete", role: .destructive) { if let m = deleting { Task { await remove(m) } } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("It can't be undone.")
        }
        .sheet(item: $editing) { m in
            EditPostSheet(original: m.body, place: "edit-\(m.id)") { body in Task { await save(m, body) } }
        }
    }

    var body: some View {
        livePage
        .onReceive(NotificationCenter.default.publisher(for: .threadCommand)) { note in
            guard nav?.thread == threadId, let command = note.object as? ThreadCommand else { return }
            switch command {
            case .copyLink:
                Pasteboard.copy(PostActions.thread(threadId))
                model.notice = "Copied the thread's link"
            case .rename:
                if let archive { model.notice = ThreadArchiveKeys.refused(archive, model) }
                else if mine { newTitle = thread?.title ?? ""; renaming = true } else { model.notice = "Only its author can rename a thread" }
            case .editLast:
                if let archive { model.notice = ThreadArchiveKeys.refused(archive, model); break }
                editing = posts.last { $0.author?.id == model.me?.id && !$0.deleted && !$0.isDailies }
                if editing == nil { model.notice = "You haven't posted here yet" }
            case .archive:                                  // ⌃⌘E: archived, or open again (MB-638)
                guard let thread, model.canArchiveThreads else { model.notice = "Guests can't archive threads"; break }
                model.archive(threadId, channel: thread.channelId, archive == nil)
            case .stopAgent:
                if let run = runs.first(where: { $0.status == "running" }) { Task { await stop(run) } }
                else { model.notice = "No agent is working here" }
            case .status:                                   // the pill above the reply box, opened or folded (MB-629)
                let set = ThreadStatusSet(status: status, runs: runs)
                if set.folds { withAnimation(.snappy(duration: 0.25)) { StatusPills.shared.toggle(threadId, set) } }
                else { model.notice = set.isEmpty ? "No agent is at work here" : "Only one line here, already in full" }
            case .startCall:                                // ⇧⌘H's picker, under the title bar's Call (VOICE-16)
                if archive != nil { model.notice = "Unarchive the thread to start a call in it" }
                else if lead == nil { callPicking = true } else { CallStartAsks.shared.asked = CallStartAsk(thread: threadId) }
            case .stopSync:                                 // the More menu over the thread (ThreadMenuAbove)
                if let sync = thread?.sync { Task { await stopSync(sync) } }
            case .attach, .jumpToLatest, .markRead:
                break                                   // the composer, the scroll view and the list
            }
        }
        .modifier(PageAdditions(thread: threadId, text: $text))      // Add to Chat, from the page above
        // what the app has, drawn before the first frame rather than after it (MB-309); then core's
        .onAppear {
            Perf.startIfNeeded("thread-\(threadId)"); opening = model.openingFrom(threadId); showCached(); shown = true
            checkDrawn(after: .milliseconds(800))
            if openAsk == nil, focus == nil { openAsk = ThreadOpens.shared.fresh(thread: threadId) }   // you opened it
        }
        .onChange(of: posts.isEmpty) { _, empty in if !empty { checkDrawn(after: .milliseconds(800)) } }
        .onDisappear { shown = false }
        // a visit for the engagement log, read to the end once its newest post from core was on screen; a task's
        // thread is its item's visit (ProjectItemView)
        .readToEnd(endShown && loadedThrough != nil)
        .engagement(lead == nil ? "thr_\(threadId)" : nil)
        .task { await load() }
        .modifier(LiveThreadState(thread: threadId, status: $status, present: $present))
        .onChange(of: model.arrived[threadId]) { _, arrived in      // shown at once; the reload fills in the rest
            if let arrived, let merged = LivePosts.merged(posts, with: arrived) {
                posts = merged
                pinStart()
            }
        }
        // back in front: with live events it's current, so only after a while away (MB-311)
        .onChange(of: active) { _, now in
            if now == .key, !model.liveUpdates || Date().timeIntervalSince(loadedAt) > 120 { Task { await load() } }
        }
        .onReceive(NotificationCenter.default.publisher(for: .refresh)) { _ in Task { await load() } }
        .task {
            while !Task.isCancelled {               // a backstop: live events bring what changes
                try? await Task.sleep(for: .seconds(model.liveUpdates ? 300 : 4))
                await load()
            }
        }
    }

    /// The thread kept current from events (MB-200; patchbay, 1018 [3055]): only what happens to its
    /// posts reloads it, and then only what's after its newest; status and faces change in place
    /// (LiveThreadState), and so do edits, reactions and deletions. Loading marks it read only while
    /// the window is in front.
    private var livePage: some View {
        page
            .reload(on: model.threadRevs[threadId], every: .milliseconds(1500)) { await loadNewer() }   // a burst of posts: one load (MB-311)
            .onChange(of: model.gaps) { _, _ in Task { await load() } }
            .onChange(of: model.edited[threadId]) { _, now in
                if let changed = ThreadPages.changed(posts, edited: now ?? [], removed: []) { posts = changed }
                if now?.contains(where: { $0.id == threadId }) == true { Task { await loadNewer() } }   // a new title?
            }
            .onChange(of: model.removed[threadId]) { _, now in
                if let changed = ThreadPages.changed(posts, edited: [], removed: now ?? []) { posts = changed }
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
                if !Task.isCancelled { await loadRuns() }
            }
    }

    /// The last post's row went, or the thread opened or got its posts: in a moment, if no row is drawn while the
    /// thread is on screen with posts, the lazy stack has stopped drawing them (blank until a send, James, 1018
    /// [9028]), so it starts over. Three times at most; a task card's thread can show no post (its card fills the
    /// view). Not only when a row went: a stack that never drew one came up blank too, 2 opens in 32 on main
    /// (blankthread's harness, thread 1018 [10086]).
    private func checkDrawn(after wait: Duration = .milliseconds(250)) {
        guard lead == nil, drawn.rebuilds < 3 else { return }
        Task { @MainActor in
            try? await Task.sleep(for: wait)
            guard shown, !posts.isEmpty, drawn.ids.isEmpty, drawn.rebuilds < 3 else { return }
            drawn.rebuilds += 1
            DrawnRows.restarts += 1
            stack += 1
        }
    }

    /// The post a jump asked for, once it's loaded (it can be further back than the newest page), and the ask.
    private var landingLoaded: JumpLanding {
        guard let post = landing.post, posts.contains(where: { $0.id == post }) else { return JumpLanding(ask: landing.ask) }
        return landing
    }

    /// Just above the reply box: the agents at work (with Stop), waiting on someone, late or stuck. One shows as its row,
    /// more as one pill that counts them and opens their rows, as on the iPhone (MB-629: in a narrow panel they piled up).
    @ViewBuilder private var atWork: some View {
        let set = ThreadStatusSet(status: status, runs: runs)
        if !set.isEmpty {
            ThreadStatusFold(set: set, posts: posts, here: threadId, inset: 16) { run in Task { await stop(run) } }
                .padding(.top, 8)
                .frame(maxWidth: .infinity)
                .skyEdgeBackground(top: false)
        }
    }

    /// the selected post, as ⌥⌘L names it: "Loupe's post"
    private var selectedTitle: String {
        posts.first { $0.id == selected }.map { "\($0.author?.name ?? "Someone")'s post" } ?? ""
    }

    /// What the selected post names (MB-660): its author and machine, what it answers, its tasks, links, files and side
    /// thread (RefTargets.post).
    private var selectedRefs: [RefTarget] {
        guard let m = posts.first(where: { $0.id == selected }) else { return [] }
        return RefTargets.post(m)
    }

    /// Pinned above the posts: the title, where the thread is, and who's in it.
    private func titleBar(_ t: ForumThread) -> some View {
        HStack(alignment: .top, spacing: Space.s) {
            titleWords(t)
            // a call here (VOICE-16, CallStart.swift): Call and its picker, Join, or the call's time; not in an archived one
            if archive == nil || CallButtonState(thread: threadId, calls: model.callPlace) != .start {
                CallButton(thread: threadId, posts: posts, picking: $callPicking)
                    .buttonStyle(.bordered).controlSize(.small).font(.smallControl).fixedSize()
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 16).padding(.top, 12).padding(.bottom, 8)
        .skyEdgeBackground(top: true)
        .overlay(alignment: .bottom) { Divider() }
        .refTargets(t.title, headerRefs(t), level: .header)         // ⌥⌘L with no post selected (MB-660)
    }

    private func titleWords(_ t: ForumThread) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            if !(inPanel && bar == .always) {                    // a strip that's always there has it
                Text(t.title).font(.title2.bold()).tracking(TypeStyle.title2.kern).lineLimit(2).textSelection(.enabled).neonGlow(.titles)
            }
            // each piece whole, onto the next line where they don't fit: as separate texts in a narrow panel each wrapped
            // on its own ("board-" over "eng", "13" over "replies"). (One line cut short would hold the window wider:
            // a one-line text's least width is its whole width, which the window's least size is made from.)
            FlowRow(spacing: 6) {
                let pieces = wherePieces(t)
                ForEach(Array(pieces.enumerated()), id: \.offset) { i, piece in
                    let words = Text(i < pieces.count - 1 ? piece + " ·" : piece).monospacedDigit()   // "Thread 2255", not "2.255" (MB-241)
                    if i == 0, piece == channelName(t) {          // its channel opens, as a link to it does (MB-660)
                        RefLink(Ref.channel(t.channelId)) { words }.help("Open #\(piece)")
                    } else {
                        words
                    }
                }
                if archive != nil { ArchivedMark() }                   // MB-638
            }
            .font(.callout).foregroundStyle(.secondary)
            PinnedLinks(pins: t.pins ?? []) { pin in Task { await unpin(pin) } }
            PresenceRow(present: present)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// the channel's name as the where-line has it
    private func channelName(_ t: ForumThread) -> String { model.channels.first { $0.id == t.channelId }?.title ?? "" }

    /// What the header names, for ⌥⌘L while no post is selected (MB-660): its channel, the agents at work here and their
    /// runs, who's in it, its pinned links.
    private func headerRefs(_ t: ForumThread) -> [RefTarget] {
        let dm = model.channels.first { $0.id == t.channelId }?.isDM == true
        var out: [RefTarget] = [.channel(t.channelId, name: dm ? channelName(t) : "#" + channelName(t))]
        if let call = model.callPlace?.live(thread: t.id) {          // its call, while one's live here
            out.append(RefTarget(model.look(call: call.id), Ref.call(call.id)))
        }
        for run in runs where run.status == "running" || run.status == "waiting" {
            out.append(RefTarget("\(run.name)'s run", Ref.run(String(run.id)), symbol: "figure.walk.motion"))
        }
        out += present.map { .member($0.handle, name: $0.name) }
        for pin in t.pins ?? [] {
            if let url = URL(string: pin.url) { out.append(RefTarget(pin.title, url, symbol: "pin")) }
        }
        var seen = Set<URL>()
        return out.filter { seen.insert($0.url).inserted }
    }

    /// board-eng, Thread 2255, 13 replies, 2 files (the channel left out where the panel's strip names it)
    private func wherePieces(_ t: ForumThread) -> [String] {
        var parts: [String] = []
        if !(inPanel && bar == .always) { parts.append(channelName(t)) }
        parts.append("Thread \(String(t.id))")
        parts.append("\(t.replyCount) repl\(t.replyCount == 1 ? "y" : "ies")")
        if t.attachmentCount > 0 { parts.append("\(t.attachmentCount) file\(t.attachmentCount == 1 ? "" : "s")") }
        return parts.filter { !$0.isEmpty }
    }

    /// The posts drawn from `start`: under a task card, all but the first (the item's words, which the card shows).
    private func shownPosts(from start: Int) -> [Message] {
        var shown: [Message] = []
        for m in posts[start...] where lead == nil || m.id != threadId { shown.append(m) }
        return shown
    }

    /// Above a long thread's latest posts: the earlier ones, a window at a time, keeping your place.
    private func showEarlier(_ start: Int, _ proxy: ScrollViewProxy) -> some View {
        Button {
            let top = posts[start].id
            earliest = posts[max(0, start - Self.window)].id
            Task { @MainActor in proxy.scrollTo(top, anchor: .top) }     // the post you were at stays put
        } label: {
            Label("Show \(min(start, Self.window)) earlier posts", systemImage: "arrow.up")
        }
        .font(.footnote.weight(.semibold)).foregroundStyle(Tone.new)
        .buttonStyle(.plain).clickable()
        .frame(maxWidth: .infinity)
        .padding(.vertical, 10)
        .accessibilityIdentifier("show-earlier-posts")
    }

    /// A long thread opens on its latest posts; from then on, new ones are added below them.
    private func pinStart() {
        if earliest == nil, !posts.isEmpty { earliest = posts[start].id }
        keepWindow()
    }

    /// While you're at the newest post, only the latest window stay drawn, once 20 more than it have gone in (posts
    /// arriving, or ones put in above as you scrolled up); scrolled up, none go.
    private func keepWindow() {
        guard following, posts.count - start > Self.window + 20 else { return }
        let keep = posts[posts.count - Self.window].id
        if let unread = firstUnread, unread < keep { firstUnread = nil }     // long read: its line goes with it
        earliest = keep
    }

    /// A folder or file the Mac posts into this thread as it changes: at the top of the posts.
    private func syncNotice(_ sync: SyncRef) -> some View {
        HStack(spacing: 8) {
            Image(systemName: "arrow.triangle.2.circlepath").foregroundStyle(.tint)
            VStack(alignment: .leading, spacing: 1) {
                Text("Auto-synced from the Mac").font(.callout.weight(.semibold))
                Text(sync.path).font(.mono(.caption)).foregroundStyle(.secondary).lineLimit(1)
                    .textSelection(.enabled)
            }
            Spacer()
            if FileManager.default.fileExists(atPath: (sync.path as NSString).expandingTildeInPath) {   // where it is (MB-660)
                Button("Show in Finder") {
                    NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: (sync.path as NSString).expandingTildeInPath)])
                }
                .controlSize(.small).font(.smallControl)
            }
            Button("Stop") { Task { await stopSync(sync) } }.controlSize(.small).font(.smallControl)
        }
        .padding(10)
        .statusCard(Tone.working)
        .padding(.horizontal, 16).padding(.top, 10)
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
        pinStart()
    }

    /// The thread's newest posts after the earlier ones already loaded, and further back first when a
    /// post that must show isn't in them (the one you were sent to, the first unread; ThreadPages.swift).
    private func load() async {
        guard let api = model.api else { return }
        // what came since the cache is part of opening it: it doesn't stop followsNewest (offline too: the cache is all)
        defer { if !opened { Task { try? await Task.sleep(for: .seconds(1)); opened = true } } }
        do {
            let knownBefore = posts.last?.id   // what came after it while core answered stays (your post, say)
            let runEvents = model.liveRuns[threadId]   // and runs that started or ended meanwhile (LiveRuns)
            loadedAt = Date()
            let (t, screenRuns) = try await api.threadScreen(threadId)    // one request (MB-313)
            let opening = readUpTo == 0        // before this load marks it read
            var page = ThreadPages.merged(.init(posts: posts, earlier: earlier), newest: .init(posts: t.posts, earlier: t.earlier),
                                          knownBefore: knownBefore)
            let want = landing
            page = try await api.reachBack(in: t.thread, page, focus: want.post, unread: opening ? t.thread.unread : 0,
                                           me: model.me?.id, whole: lead != nil)
            if let post = want.post, want.ask > lookedFor, !page.posts.contains(where: { $0.id == post }) {
                lookedFor = want.ask                  // not in the main stream: in a side thread, elsewhere, or gone
                Task { await notHere(post) }
            }
            if opening {
                firstUnread = ReadPlace.firstUnread(in: page.posts, unread: t.thread.unread, me: model.me?.id)
                newCount = t.thread.unread
            }
            if t.thread != thread { thread = t.thread }
            model.archives.saw([t.thread])
            if page.earlier != earlier { earlier = page.earlier }
            loadedThrough = t.posts.last?.id
            if let shown = posts.first?.id, let first = page.posts.first?.id, first < shown { scroll.prepend() }
            if page.posts != posts {
                posts = page.posts
                pinStart()
                let media = ThreadMedia.from(page.posts)
                if media.count > (model.threadMedia[threadId]?.count ?? -1) { model.threadMedia[threadId] = media }
                prefetch(page.posts)
            }
            if (t.present ?? []) != present { present = t.present ?? [] }
            if (t.status ?? []) != status { status = t.status ?? [] }
            let current = LiveRuns.merged(screenRuns, with: LiveRuns.changed(runEvents, model.liveRuns[threadId]))
            if current != runs { runs = current }
            failure = nil
            if opening { markOpening() }        // core's posts and first unread, before this load marks it read
            var seen = ThreadDetail(thread: t.thread, posts: page.posts, present: t.present, status: t.status,
                                    earlier: page.earlier)     // kept for next time, as read, with what's loaded
            seen.thread.unread = 0
            seen.thread.mentions = 0
            model.remember(seen)
            if self.active == .key || readUpTo == 0, let last = page.posts.last?.id, last > readUpTo {
                readUpTo = last
                markRead(last)
            }
        } catch { failure = LoadFailure(error) }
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
                posts = all
                pinStart()
                prefetch(t.posts)
            }
            if (t.present ?? []) != present { present = t.present ?? [] }
            if (t.status ?? []) != status { status = t.status ?? [] }
            failure = nil
            var seen = ThreadDetail(thread: t.thread, posts: all, present: t.present, status: t.status, earlier: earlier)
            seen.thread.unread = 0
            seen.thread.mentions = 0
            model.remember(seen)
            if self.active == .key, let last = all.last?.id, last > readUpTo {
                readUpTo = last
                markRead(last)
            }
        } catch { failure = LoadFailure(error) }
    }

    /// The agents at work here, after their runs change: the thread's own, in its head's answer.
    private func loadRuns() async {
        guard let api = model.api, thread != nil else { return }
        let runEvents = model.liveRuns[threadId]
        guard let mine = try? await api.threadRuns(threadId) else { return }
        let current = LiveRuns.merged(mine, with: LiveRuns.changed(runEvents, model.liveRuns[threadId]))
        if current != runs { runs = current }
    }

    /// Read up to `post`, told to core once a burst of posts has passed rather than for each (MB-311),
    /// and the badges after it, with everything else that changed them (AppModel.reloadBoardSoon).
    private func markRead(_ post: Int) {
        readMark?.cancel()
        readMark = Task {
            try? await Task.sleep(for: .milliseconds(1500))
            guard !Task.isCancelled, let api = model.api else { return }
            try? await api.markThreadRead(threadId, upTo: post)     // its thread.read event carries the badges
        }
    }

    /// The posts before the earliest loaded, put above it, while you're near the top of what's
    /// loaded. The scroll view keeps its place from the bottom, so the posts on screen stay put.
    private func loadEarlier() async {
        // only when there's something to put in: each call flipped loadingEarlier twice, and each flip drew the
        // thread again (as on the iPhone, e907440f)
        guard !loadingEarlier, scrolled, nearTop, start > 0 || earlier != nil, let api = model.api, let thread else { return }
        loadingEarlier = true
        defer { loadingEarlier = false }
        while scrolled, nearTop, start > 0 {          // loaded but not drawn: in above, a window at a time
            guard await ThreadScroll.wait(until: { !scroll.moving }, while: { shown }) else { return }
            scroll.prepend()
            earliest = posts[max(0, start - Self.window)].id
            guard await ThreadScroll.wait(until: { scroll.prepending == nil }, while: { shown }) else { return }
            try? await Task.sleep(for: .milliseconds(100))      // moved down by them: still near the top?
        }
        while scrolled, nearTop, start == 0, let cursor = earlier {
            do {
                let page = try await api.earlierPosts(in: thread, before: cursor)
                guard await ThreadScroll.wait(until: { !scroll.moving }, while: { shown }) else { return }
                guard earlier == cursor else { return }        // a reload started over meanwhile
                let all = ThreadPages.prepended(page, to: posts)
                if all.posts.count > posts.count {             // none new: nothing to move the scroll view, or wait for
                    scroll.prepend()
                    posts = all.posts
                }
                earlier = all.earlier
                earliest = posts.first?.id                     // drawn at once: you scrolled up to them
                Perf.mark("thread \(threadId) loads \(page.posts.count) earlier posts")
            } catch {
                model.notice = LoadFailure.line("Couldn't load earlier posts", error)
                return
            }
            guard await ThreadScroll.wait(until: { scroll.prepending == nil }, while: { shown }) else { return }
            try? await Task.sleep(for: .milliseconds(100))      // moved down by them: still near the top?
        }
    }

    /// The keys while a post is selected (Slack's): move, react, edit, delete, reply, copy, leave, each
    /// keys.toml's post.* with yours over them; h/l ring its items, ↩ opening the ringed one and Esc letting it go (MB-682).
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
        let plain = !press.modifiers.contains(.command)                  // menu shortcuts go through
        if reacting, plain, let n = Int(press.characters), (1...MessageRow.quickReactions.count).contains(n) {
            reacting = false
            Task { await react(m, MessageRow.quickReactions[n - 1]) }
            return .handled
        }
        if reacting, press.key == .escape {                              // Esc lets go of R, whatever Back to Typing's keys
            reacting = false
            return .handled
        }
        if press.key == .return, press.modifiers.isEmpty, let d = m.decision, DecisionCard.signInForm(d, nodes: model.nodes) != nil {
            NotificationCenter.default.post(name: .decisionSignInKey, object: m.id)   // an Add card's sign-in, before Reply (EXT-173)
            return .handled
        }
        if press.key == .return, press.modifiers.isEmpty, !m.deleted, let r = m.secretRequest, SecretRequestCard.isOpen(r, m, model) {
            NotificationCenter.default.post(name: .askedFormKey, object: m.id)        // a form's Continue, before Reply (MB-935)
            return .handled
        }
        let mine = m.author?.id == model.me?.id && !m.deleted && !m.isDailies
        let outcome = Keys.shared.pressed(in: "post")
        guard case .act(let id) = outcome else {
            if case .hold = outcome { return .handled }                  // d of dd: waiting for the next
            return plain ? cardKey(press, m) : .ignored
        }
        PostKeys.took(id, in: threadId)
        if selected == nil, PostKeys.picksFirst(id) { return select(ids.last) }   // none picked (Esc from the box): the newest first
        if PinKeys.press(id, m, model: model) { return .handled }       // ⇧P, ⌥⇧P: pin it (MB-624)
        if ShowInCallKeys.press(id, m, model: model) { return .handled } // C: show it in your call (VOICE-16)
        if FoldKeys.press(id, m, model: model) { return .handled }       // z: open its folded files (MB-685)
        if let archive, ThreadArchiveKeys.changes.contains(id) {                    // nothing changes in an archived thread (MB-638)
            model.notice = ThreadArchiveKeys.refused(archive, model)
            return .handled
        }
        switch id {
        case "post.next": return select(PostKeys.step(ids, from: selected, by: 1))
        case "post.previous": return select(PostKeys.step(ids, from: selected, by: -1))
        case "post.first": return select(ids.first)
        case "post.last": return select(ids.last)
        case "post.react": reacting = true; ringed = nil
        case "post.edit":
            if mine { editing = m } else { model.notice = "You can only edit your own posts" }
        case "post.delete":
            if mine { deleting = m } else { model.notice = "You can only delete your own posts" }
        case "post.open_side":                          // ↩: its side thread to read, else one started (MB-682)
            openSide(m, typing: m.side == nil && m.sideOf == nil)
        case "post.reply": openSide(m)
        case "post.quote":
            if m.sideOf == nil { quoteInThread(m) } else { openSide(m) }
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
        case "post.follow": Task { await toggleFollow(m) }
        case "post.copy_link":
            Pasteboard.copy(PostActions.link(m))
            model.notice = "Copied the post's link"
        case "post.copy_text":
            Pasteboard.copy(m.body)
            model.notice = "Copied the post"
        case "post.task":                               // its task's card, as its chip opens it (MB-526)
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
        case "post.replied_to":                         // the post it answers, as its quote goes there (MB-610)
            if let to = m.replyTo, m.replyQuote != nil { go(to: to) } else { model.notice = "That post doesn't answer another" }
        case "post.show_in_finder": Task { await LocalFiles.shared.show(post: m, model: model) }   // its file on this Mac
        case "post.to_reply":
            postsFocused = false
            nav?.replyFocus = true
        case "post.to_list":
            postsFocused = false
            nav?.listFocus = true
        case "post.search": NotificationCenter.default.post(name: .focusSearch, object: nil)
        case "post.shortcuts": NotificationCenter.default.post(name: .keyMap, object: nil)
        default:
            return .ignored
        }
        return .handled
    }

    /// A selected post's keys that aren't keys.toml's: a card's answer, a secret's reveal.
    private func cardKey(_ press: KeyPress, _ m: Message) -> KeyPress.Result {
        switch press.characters.lowercased() {
        case "a" where m.permission?.isOpen == true, "n" where m.permission?.isOpen == true:
            // a card's answer by keyboard (James, 5179 [5994]): A approves, N says not now
            let allow = press.characters.lowercased() == "a"
            NotificationCenter.default.post(name: .permissionCardKey, object: PermissionCardKey(message: m.id, allow: allow))
        case "v" where SecretPointers.has(m.body), "c" where SecretPointers.has(m.body):
            // its secrets (SecretChips.swift): V reveals or hides them, C copies the one shown
            NotificationCenter.default.post(name: .secretKey, object: SecretKeyPress(message: m.id, copy: press.characters.lowercased() == "c"))
        default:
            return .ignored
        }
        return .handled
    }

    /// Pictures for the posts before they scroll into view, and the latest images at viewer size.
    private func prefetch(_ posts: [Message]) {
        guard let api = model.api else { return }
        var wanted: [(FileRef?, CGFloat?)] = []
        for m in posts.suffix(30).reversed() {
            let px: CGFloat = m.attachments.count == 1 ? 900 : 320
            for a in m.attachments.prefix(8) {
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

    // MARK: replies (Support/Replies.swift)

    /// A post's side thread, beside the thread (Reply, Return, the line under a root): `typing`, its reply box ready; else
    /// its posts with the keys, to read (Return on a post that has one: MB-682).
    private func openSide(_ m: Message, typing: Bool = true) {
        postsFocused = false
        SideThreads.open(SideRef(thread: threadId, root: Replies.root(of: m)), typing: typing, reading: !typing)
    }

    /// Esc in the reply box (MB-682, James, thread 5179 [23634]): the posts take the keys with none picked, the draft kept;
    /// k or ↑ then picks the newest.
    private func toPostsUnpicked() {
        reacting = false
        selected = nil
        ringed = nil
        postsFocused = true
    }

    /// The selected post's items, as h/l ring them: its face where its row draws one (not under its last by the same person).
    private func items(of m: Message) -> [PostItem] {
        let shown = shownPosts(from: start), i = shown.firstIndex { $0.id == m.id }
        let face = PostEntry.showsHeader(m, after: i.flatMap { $0 > 0 ? shown[$0 - 1] : nil }, firstUnread: firstUnread)
        return PostItems.of(m, threadTask: thread?.task?.id, face: face, model: model)
    }

    /// ↩ on a ringed item: what a click on it does (a task's card gives its Posts the keys, as T does).
    private func open(_ item: PostItem) {
        if let route = item.route { nav?.open(route); return }
        guard let url = item.url else { return }
        if case .item? = AppModel.route(for: url) { nav?.cardKeys = true }
        openURL(url)
    }

    /// Quote in Thread: the reply box answers the post in the main stream, its quote over the box.
    private func quoteInThread(_ m: Message) {
        answer = Replies.quoteInThread(m)
        postsFocused = false
        nav?.replyFocus = true
    }

    // MARK: jumps (PostJump)

    /// A jump to a post here (PostJumps, a quote's click): there, centred and marked, loading back to it first when it's
    /// further back than what's loaded. A new ask each time, so it goes there again after you've scrolled away.
    private func go(to post: Int) {
        following = false
        landing = JumpLanding(post: post, ask: landing.ask + 1)
        if !posts.contains(where: { $0.id == post }) { Task { await load() } }
    }

    /// Landed: marked, with a flash (none under Reduce Motion), and the keyboard's pick, so J and K go on from it.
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

    /// Moved on from it (scrolled it away, picked another, replied): its mark fades.
    private func unland() {
        if landing.ask == landedAsk { landing.post = nil }   // nor kept drawn, nor loaded back to: a newer jump stays
        guard landed != nil else { return }
        withAnimation(reduceMotion ? nil : Landed.fade) { landed = nil; pulse = false }
    }

    /// Where it opened, marked as a jump's post is (James, thread 649 [17099]), once core's posts are in: the first post you
    /// hadn't read, else, opened by you (ThreadOpens), the newest. It's placed itself there already (the first unread's
    /// scroll, followsNewest), so only the mark comes. Once; not for a thread opened at a post (its jump marks that), nor
    /// a task card's.
    private func markOpening() {
        guard !openMarked else { return }
        openMarked = true
        guard focus == nil, lead == nil, landing.post == nil,
              let post = OpenMark.post(in: posts, seen: nil, firstUnread: firstUnread, me: model.me?.id, opened: openAsk != nil)
        else { return }
        let open = openAsk
        Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(450))      // after the first unread's scroll (300 ms)
            guard landing.post == nil else { return }           // a jump since: it marks its own post
            if let open { ThreadOpens.shared.landed(open) }
            land(post)
        }
    }

    /// Opened again by you while it's open (its row in the list, the panel showing it focused): to the first post newer than
    /// it had read, else the newest, and marked, as a jump goes. Before its first load, that load marks it.
    private func reopened(_ open: ThreadOpen) {
        guard open.n > (openAsk?.n ?? 0) else { return }
        openAsk = open
        guard openMarked, let post = OpenMark.post(in: posts, seen: readUpTo > 0 ? readUpTo : nil, firstUnread: nil,
                                                   me: model.me?.id, opened: true) else { return }
        ThreadOpens.shared.landed(open)
        go(to: post)
    }

    /// A jump to a post that isn't in the main stream, after reaching back for it: in a side thread (its root here, the
    /// side thread beside it at the post) or another thread, as core says, or gone, which `place` says in a line.
    private func notHere(_ post: Int) async {
        guard let jump = await model.place(of: post) else { return }
        if jump.thread == threadId, jump.root == nil {
            model.notice = "Post \(post) isn't in this thread any more"
        } else {
            nav?.go(jump)
        }
    }

    private func toggleFollow(_ m: Message) async {
        let root = Replies.root(of: m)
        if model.follows == nil { await model.loadFollows() }
        guard let on = model.following(root) else { return }
        do {
            try await model.setFollowing(root, !on)
            model.notice = on ? "Stopped following its side thread" : "Following its side thread: replies come to your inbox"
        } catch { model.notice = LoadFailure.line("Couldn't \(on ? "unfollow" : "follow")", error) }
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

    private func save(_ m: Message, _ body: String) async {
        await attempt("Couldn't save the edit") { api in
            let updated = try await api.edit(message: m.id, body: body)
            if let i = posts.firstIndex(where: { $0.id == m.id }) { posts[i] = updated }
        }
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
        await model.refreshBoard()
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

/// The window's title and subtitle are the thread's, unless it's one of several panels.
private struct ThreadWindowTitle: ViewModifier {
    let on: Bool
    let title: String
    let subtitle: String

    func body(content: Content) -> some View {
        if on { content.navigationTitle(title).navigationSubtitle(subtitle) } else { content }
    }
}

/// The thread's More menu in the window's toolbar, over a single thread (PanelBody). A thread's view is a new one for
/// each thread (`.id(thread)`), and while the menu was in it, every open made the toolbar's content again and AppKit
/// laid the toolbar out again: about a fifth of the main thread's time in an open (VEL-2). Over it, the item stays and
/// only its menu changes; the thread says what's in it (ThreadMoreItems) and does Rename and Stop Auto-Sync itself.
struct ThreadMenuAbove: ViewModifier {
    @Environment(AppModel.self) private var model
    @Environment(\.inPanel) private var inPanel
    @State private var items: ThreadMoreItems?

    func body(content: Content) -> some View {
        content
            .environment(\.threadMenuAbove, true)
            .onPreferenceChange(ThreadMenuKey.self) { now in MainActor.assumeIsolated { items = now } }
            .toolbar {
                if !inPanel { ToolbarItem { menu } }
            }
    }

    private var menu: some View {
        Menu {
            if let items {
                Button("Copy Link") {
                    Pasteboard.copy(PostActions.thread(items.thread))
                    model.notice = "Copied the thread's link"
                }
                if items.rename {                           // an item's thread keeps its ref and title
                    Button("Rename…") { NotificationCenter.default.post(name: .threadCommand, object: ThreadCommand.rename) }
                }
                ArchiveItem(thread: items.thread, channel: items.channel, archived: items.archived)     // MB-638
                if items.syncs {
                    Divider()
                    Button("Stop Auto-Sync", role: .destructive) {
                        NotificationCenter.default.post(name: .threadCommand, object: ThreadCommand.stopSync)
                    }
                }
            }
        } label: { Label("More", systemImage: "ellipsis.circle") }
    }
}

/// What the More menu over a thread offers, from the thread: Rename while it's yours and open, Archive or Unarchive
/// once that's known, Stop Auto-Sync while it syncs.
struct ThreadMoreItems: Equatable {
    let thread: Int
    let channel: Int?
    let rename: Bool
    let archived: Bool?
    let syncs: Bool
}

private struct ThreadMenuKey: PreferenceKey {
    static let defaultValue: ThreadMoreItems? = nil
    static func reduce(value: inout ThreadMoreItems?, nextValue: () -> ThreadMoreItems?) { value = value ?? nextValue() }
}

extension EnvironmentValues {
    /// the thread's More menu is in the window's toolbar over this view (ThreadMenuAbove), not the thread's own
    @Entry var threadMenuAbove = false
}

/// What Add to Chat picked on the page above the thread (PagePane), into the reply, with the reply
/// box taking the keys and its caret after it.
private struct PageAdditions: ViewModifier {
    @Environment(Navigator.self) private var nav: Navigator?
    let thread: Int
    @Binding var text: String

    func body(content: Content) -> some View {
        content.onReceive(NotificationCenter.default.publisher(for: .addToReply)) { note in
            guard let add = note.object as? PageAddition, add.thread == thread else { return }
            text = PageRefs.adding(add.pick, on: add.page, to: text)
            nav?.replyFocus = true
            Task { @MainActor in                     // the caret at the end, not the whole reply selected
                try? await Task.sleep(for: .milliseconds(150))
                guard let editor = NSApp.keyWindow?.firstResponder as? NSTextView else { return }
                editor.setSelectedRange(NSRange(location: (editor.string as NSString).length, length: 0))
            }
        }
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
        .padding(.horizontal, 16).padding(.vertical, 8)
    }
}

struct EditPostSheet: View {
    @Environment(\.dismiss) private var dismiss
    let original: String
    /// where an unsaved edit is kept (Support/Drafts.swift): back if you leave and open it again
    var place: String? = nil
    var onSave: (String) -> Void
    @State private var text = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Edit post").font(.headline)
            TextEditor(text: $text)
                .font(.body)
                .frame(minWidth: 460, minHeight: 160)
                .scrollContentBackground(.hidden)
                .padding(6)
                .background(Color(nsColor: .textBackgroundColor), in: RoundedRectangle(cornerRadius: 6))
                .overlay(RoundedRectangle(cornerRadius: 6).stroke(.quaternary))
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { forget(); dismiss() }.keyboardShortcut(.cancelAction)
                Button("Save") { onSave(text); forget(); dismiss() }
                    .keyboardShortcut(.defaultAction)
                    .disabled(text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }
        .padding(20)
        .onAppear { text = place.map(Drafts.text).flatMap { $0.isEmpty ? nil : $0 } ?? original }
        .onChange(of: text) { _, now in if let place { Drafts.save(now == original ? "" : now, place) } }
    }

    private func forget() { if let place { Drafts.save("", place) } }
}

// MARK: - every attachment of one post

struct MessageAttachmentsView: View {
    @Environment(AppModel.self) private var model
    let messageId: Int
    @State private var message: Message?
    private let columns = [GridItem(.adaptive(minimum: 150), spacing: 10)]

    var body: some View {
        ScrollView {
            if let message {
                VStack(alignment: .leading, spacing: 12) {
                    if !message.body.isEmpty { MessageText(text: message.body, attachments: message.attachments, channel: message.channelId) }
                    LazyVGrid(columns: columns, spacing: 10) {
                        ForEach(Array(message.attachments.enumerated()), id: \.offset) { _, att in
                            AttachmentLink(attachment: att, message: message) {
                                VStack(alignment: .leading, spacing: 4) {
                                    AttachmentTile(attachment: att).clipShape(RoundedRectangle(cornerRadius: 8))
                                    Text(att.asset.title).font(.caption).lineLimit(1)
                                }
                            }
                        }
                    }
                }
                .padding()
            } else {
                MarkLoader().padding(.top, 80)
            }
        }
        .navigationTitle("\(message?.attachmentCount ?? 0) files")
        .task { message = try? await model.api?.message(messageId) }
    }
}

/// The asks to jump to a post or open a thread, watched in a modifier of their own (VEL-2): read in ThreadView's scroll
/// view, each click on a thread (an open ask) evaluated the open thread's scroll view again, just before the new thread
/// took its place.
private struct OpenAsks: ViewModifier {
    let threadId: Int
    let go: (Int) -> Void
    let reopened: (ThreadOpen) -> Void

    func body(content: Content) -> some View {
        content
            .onChange(of: PostJumps.shared.latest) { _, jump in      // a link, Needs you, the inbox: here, at its post
                if let jump, jump.thread == threadId { go(jump.inThread) }
            }
            .onChange(of: ThreadOpens.shared.latest) { _, open in    // opened again while it's open (its row in the list)
                if let open, open.thread == threadId, open.root == nil { reopened(open) }
            }
    }
}

/// A post in a thread with what goes above it: a day divider, the new-posts line, what happened just before it.
/// Drawn again only when what it shows changes, as on the iPhone (ThreadPostRow there, e907440f): the lazy stack
/// asks for its rows again as it lays them out (a resize, a zoom), and each row's actions were new closures every
/// time, so SwiftUI drew every row it asked for again: 100 to 550 rows a resize (thread 1018 [10086]).
private struct ThreadPostRow: View, Equatable {
    let row: PostEntry
    let happened: [ThreadEvent]
    let newCount: Int
    let highlighted: Bool
    /// the post a jump landed on (PostJump), and its flash as it lands
    let landed: Bool
    let pulse: Bool
    let selected: Bool
    let reacting: Bool
    /// the item h/l have ringed on it (MB-682)
    let ring: String?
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
            && a.landed == b.landed && a.pulse == b.pulse && a.selected == b.selected && a.reacting == b.reacting
            && a.ring == b.ring && a.threadTask == b.threadTask && a.happened.map(\.id) == b.happened.map(\.id)
    }

    var body: some View {
        let m = row.message
        VStack(alignment: .leading, spacing: 0) {
            if row.newDay { DayDivider(date: m.date) }
            if row.firstUnread { NewPostsDivider(count: newCount) }
            ForEach(happened) { $0.view }
            MessageRow(message: m, showHeader: row.showHeader, highlighted: highlighted, selected: selected,
                       quote: m.replyQuote, onQuote: onQuote, onSide: onSide, onReply: onReply,
                       onQuoteInThread: m.sideOf == nil ? onQuoteInThread : nil,
                       onReact: onReact, onEdit: onEdit, onDelete: onDelete, threadTask: threadTask, ring: ring)
                .landedMark(landed && !selected, pulse: pulse)
                .overlay(alignment: .bottomTrailing) {
                    if reacting { ReactKeysHint().padding(.trailing, 16) }
                }
        }
    }
}

/// A thread's posts one under another: all drawn at once (`eager`, a few), or lazily as the view reaches them.
private struct PostsStack<Content: View>: View {
    let eager: Bool
    @ViewBuilder let content: Content

    var body: some View {
        if eager {
            VStack(alignment: .leading, spacing: 0) { content }
        } else {
            LazyVStack(alignment: .leading, spacing: 0) { content }
        }
    }
}

/// A thread's post rows on screen, and how often its lazy stack was started over for drawing none (ThreadView.checkDrawn).
final class DrawnRows {
    var ids = Set<Int>()
    var rebuilds = 0
    /// every thread's restarts since launch (keys-smoke's newest check: an open that comes up blank starts one)
    @MainActor static var restarts = 0
}
