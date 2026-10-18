import SwiftUI

// A side thread (docs/dev/replies.md): its root, then its replies in time order with their quotes, and a reply
// box that answers in it, with "Also post in the thread", and Follow. It opens beside its thread: a panel on the
// Mac, a tile on the iPad (the thread panel kind with a `root`), pushed in on the iPhone. Shared with the Mac;
// the rows and the reply box are each app's own.

/// A side thread to open: its thread and its root.
struct SideRef: Hashable {
    let thread: Int
    let root: Int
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

    /// Opens a side thread beside its thread, the reply box ready to type in.
    @MainActor static func open(_ ref: SideRef) {
        typingIn = ref.root
        NotificationCenter.default.post(name: .openSideThread, object: ref)
    }
}

struct SideThreadView: View {
    @Environment(AppModel.self) private var model
    #if os(macOS)
    @Environment(Navigator.self) private var nav: Navigator?
    #endif
    let thread: Int
    let root: Int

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
    @State private var typeTrigger = 0
    /// the posts' room in the panel, over the reply box: a short side thread fills it
    @State private var room: CGFloat = 0
    #if os(macOS)
    @FocusState private var postsFocused: Bool
    #endif

    private var rootPost: Message? { posts.first { $0.id == root } }
    private var replies: [Message] { posts.filter { $0.id != root } }
    private var outgoing: [OutgoingPost] { (model.outbox[thread] ?? []).filter { $0.answer?.sideOf == root } }
    private var threadTitle: String? { model.knownThread(thread)?.title ?? model.threadCache[thread]?.thread.title }

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    // above the root, as a thread's title is above its posts: pinned, a tile's strip covered it
                    header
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
                guard now == true, let nav, nav.panels.focusedPanel?.content == .side(thread, root: root), !posts.isEmpty else { return }
                nav.postsFocus = false
                if selected == nil || !posts.contains(where: { $0.id == selected }) { selected = posts.last?.id }
                postsFocused = true
                if let selected { withAnimation(.snappy) { proxy.scrollTo(selected) } }
            }
            .onChange(of: postsFocused) { _, now in if !now { reacting = false } }
            .overlay(alignment: .bottom) { if reacting && postsFocused { ReactKeysHint().padding(.bottom, Space.s) } }
            #endif
            .safeAreaInset(edge: .bottom, spacing: 0) { replyBox(proxy) }
            .onChange(of: posts.last?.id) { _, _ in
                model.settleOutbox(thread, with: posts.suffix(8))
                withAnimation { proxy.scrollTo("bottom") }
            }
        }
        #if os(iOS)
        .navigationTitle("Side thread")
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
        .onAppear {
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

    /// Over the root: what it is, the thread it's in, and Follow.
    private var header: some View {
        HStack(spacing: Space.s) {
            Image(systemName: "bubble.left.and.bubble.right").foregroundStyle(.secondary)
            VStack(alignment: .leading, spacing: 1) {
                #if os(macOS)
                Text("Side thread").font(.headline)
                #endif
                if let threadTitle { Text("in \(threadTitle)").font(.caption).foregroundStyle(.secondary).lineLimit(1) }
            }
            Spacer(minLength: Space.s)
            followButton
        }
        .padding(.horizontal, Space.l).padding(.top, Space.m).padding(.bottom, Space.s)
        .frame(maxWidth: .infinity)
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

    /// The reply box: what it answers, "Also post in the thread", and the box itself.
    private func replyBox(_ proxy: ScrollViewProxy) -> some View {
        VStack(alignment: .leading, spacing: Space.xs) {
            AnswerBar(answer: $answer, alsoInThread: $alsoInThread)
                .padding(.horizontal, Space.l)
            #if os(macOS)
            Composer(text: $text, pending: $pending, placeholder: "Reply in the side thread", sending: false,
                     mentions: MentionContext(thread: thread, channel: model.knownThread(thread)?.channel),
                     sendsWhileUploading: true) { sent(proxy) }
                .keepsDraft($text, place: "side-\(root)")
            #else
            Composer(text: $text, pending: $pending, placeholder: "Reply in the side thread",
                     mentions: MentionContext(thread: thread, channel: model.knownThread(thread)?.channel), sending: false,
                     focusTrigger: typeTrigger, sendsWhileUploading: true) { sent(proxy) }
                .keepsDraft($text, place: "side-\(root)")
            #endif
        }
        .padding(.top, Space.s)
        .frame(maxWidth: .infinity)
        .skyEdgeBackground(top: false)
    }

    @ViewBuilder private func row(_ m: Message, _ proxy: ScrollViewProxy) -> some View {
        // in a side thread every reply answers its root: only a reply to another reply shows its quote
        let quote = m.replyTo != nil && m.replyTo != root ? m.replyQuote : nil
        #if os(macOS)
        MessageRow(message: m, selected: postsFocused && m.id == selected, quote: quote,
                   onQuote: { id in jump(to: id, proxy) }, onReply: { answerPost(m) },
                   onReact: { e in Task { await react(m, e) } }, onEdit: { editing = m }, onDelete: { deleting = m })
        #else
        MessageRow(message: m, inThread: true, quote: quote, onQuote: { id in jump(to: id, proxy) },
                   onReply: { answerPost(m) }, onReact: { e in Task { await react(m, e) } },
                   onEdit: { editText = m.body; editing = m }, onDelete: { deleting = m })
        #endif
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

    /// A quote's tap: to that post (a quote here is of a post here).
    private func jump(to id: Int, _ proxy: ScrollViewProxy) {
        selected = id
        withAnimation(.snappy) { proxy.scrollTo(id, anchor: .center) }
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            let got = try await api.sideThread(root, in: thread)
            if got != posts { posts = got }
            failure = nil
            loaded = true
            markRead()
        } catch { failure = LoadFailure(error) }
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
        guard let m = await model.deliver(id, in: thread) else { return }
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
        } catch { model.notice = "Couldn't \(on ? "unfollow" : "follow"): \(error.localizedDescription)" }
    }

    private func attempt(_ what: String, _ action: (API) async throws -> Void) async {
        guard let api = model.api else { return }
        do { try await action(api) } catch { model.notice = "\(what): \(error.localizedDescription)" }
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
    /// The posts' keys (keys.toml's `post.*`), as in the thread: Return answers the selected reply here.
    private func postKey(_ press: KeyPress, _ proxy: ScrollViewProxy) -> KeyPress.Result {
        let ids = posts.map(\.id)
        guard let m = posts.first(where: { $0.id == selected }) ?? posts.last else { return .ignored }
        func select(_ id: Int?) -> KeyPress.Result {
            reacting = false
            selected = id
            if let id { withAnimation(.snappy(duration: 0.15)) { proxy.scrollTo(id) } }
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
        switch id {
        case "post.next": return select(PostKeys.step(ids, from: selected, by: 1))
        case "post.previous": return select(PostKeys.step(ids, from: selected, by: -1))
        case "post.first": return select(ids.first)
        case "post.last": return select(ids.last)
        case "post.react": reacting = true
        case "post.edit": if mine { editing = m } else { model.notice = "You can only edit your own posts" }
        case "post.delete": if mine { deleting = m } else { model.notice = "You can only delete your own posts" }
        case "post.reply": answerPost(m)
        case "post.quote": model.notice = "Quote in Thread is on the thread's posts: here, Also post in the thread"
        case "post.follow": Task { await toggleFollow() }
        case "post.copy_link":
            Pasteboard.copy(PostActions.link(m))
            model.notice = "Copied the post's link"
        case "post.copy_text":
            Pasteboard.copy(m.body)
            model.notice = "Copied the post"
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
    #endif
}
