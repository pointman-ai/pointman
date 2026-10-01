import SwiftUI
import UniformTypeIdentifiers

// MARK: - a thread

struct ThreadView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.controlActiveState) private var active
    let threadId: Int
    var focus: Int?
    @State private var thread: ForumThread?
    @State private var posts: [Message] = []
    @State private var text = ""
    @State private var pending: [PendingUpload] = []
    @State private var sending = false
    @State private var error: String?
    @State private var runs: [AgentRun] = []
    @State private var present: [Presence] = []
    @State private var renaming = false
    @State private var newTitle = ""
    @State private var editing: Message?
    @State private var readUpTo = 0
    @State private var dropping = false

    private var mine: Bool { thread?.author?.id == model.me?.id }

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if let sync = thread?.sync { syncNotice(sync) }
                    ForEach(Array(posts.enumerated()), id: \.element.id) { i, m in
                        if i > 0 && !Calendar.current.isDate(posts[i - 1].date, inSameDayAs: m.date) {
                            DayDivider(date: m.date)
                        }
                        MessageRow(message: m,
                                   showHeader: i == 0 || posts[i - 1].author?.id != m.author?.id
                                       || m.createdAt - posts[i - 1].createdAt > 300,
                                   highlighted: m.id == focus,
                                   onReact: { e in Task { await react(m, e) } },
                                   onEdit: { editing = m },
                                   onDelete: { Task { await remove(m) } })
                            .id(m.id)
                    }
                    ForEach(runs) { run in
                        WorkingRow(run: run) {
                            Task { _ = try? await model.api?.cancelRun(run.id); await load() }
                        }
                        .padding(.vertical, 4)
                    }
                    Color.clear.frame(height: 1).id("bottom")
                }
                .padding(.bottom, 8)
            }
            .defaultScrollAnchor(focus == nil ? .bottom : .top)
            .task(id: focus) {
                if let focus {
                    try? await Task.sleep(for: .milliseconds(300))
                    withAnimation { proxy.scrollTo(focus, anchor: .center) }
                }
            }
            .jumpToLatest(posts: posts, proxy: proxy)
            .safeAreaInset(edge: .top, spacing: 0) {         // the title stays put while the posts scroll
                if let thread { titleBar(thread) }
            }
            .safeAreaInset(edge: .bottom, spacing: 0) {
                Composer(text: $text, pending: $pending, placeholder: "Reply to \(thread?.title ?? "the thread")",
                         sending: sending, mentions: MentionContext(thread: threadId, channel: thread?.channelId)) {
                    Task { await send(); withAnimation { proxy.scrollTo("bottom") } }
                }
            }
        }
        .dropDestination(for: URL.self) { urls, _ in
            guard let api = model.api else { return false }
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
        .navigationTitle(thread?.title ?? "Thread")
        .navigationSubtitle(model.channels.first { $0.id == thread?.channelId }?.title ?? "")
        .toolbar {
            ToolbarItem {
                Menu {
                    Button("Copy Link for Agents") { Pasteboard.copy("messageboard://thread/\(threadId)") }
                    if mine {
                        Button("Rename…") { newTitle = thread?.title ?? ""; renaming = true }
                    }
                    if let sync = thread?.sync {
                        Divider()
                        Button("Stop Auto-Sync", role: .destructive) { Task { await stopSync(sync) } }
                    }
                } label: { Label("More", systemImage: "ellipsis.circle") }
            }
        }
        .overlay {
            if thread == nil, let error {
                ContentUnavailableView("Can't load", systemImage: "exclamationmark.triangle", description: Text(error))
            } else if thread == nil {
                ProgressView()
            }
        }
        .alert("Rename thread", isPresented: $renaming) {
            TextField("Title", text: $newTitle)
            Button("Save") { Task { await rename() } }
            Button("Cancel", role: .cancel) {}
        }
        .sheet(item: $editing) { m in
            EditPostSheet(original: m.body) { body in Task { await save(m, body) } }
        }
        .task { await load() }
        // only while the window is in front: loading marks it read, which a hidden thread mustn't do
        .onChange(of: thread.map { model.channelRevs[$0.channelId] }) { _, _ in Task { await load() } }
        .onChange(of: active) { _, now in if now == .key { Task { await load() } } }
        .onReceive(NotificationCenter.default.publisher(for: .refresh)) { _ in Task { await load() } }
        .task {
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(model.liveUpdates ? 60 : 4))
                await load()
            }
        }
    }

    /// Pinned above the posts: the title, where the thread is, and who's in it.
    private func titleBar(_ t: ForumThread) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(t.title).font(.title2.bold()).lineLimit(2).textSelection(.enabled)
            HStack(spacing: 6) {
                Text(model.channels.first { $0.id == t.channelId }?.title ?? "")
                Text("·")
                Text("Thread \(t.id)").monospacedDigit()
                Text("·")
                Text("\(t.replyCount) repl\(t.replyCount == 1 ? "y" : "ies")")
                if t.attachmentCount > 0 {
                    Text("·")
                    Text("\(t.attachmentCount) file\(t.attachmentCount == 1 ? "" : "s")")
                }
            }
            .font(.callout).foregroundStyle(.secondary)
            PinnedLinks(pins: t.pins ?? []) { pin in Task { await unpin(pin) } }
            PresenceRow(present: present)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 16).padding(.top, 12).padding(.bottom, 8)
        .background(.bar)
        .overlay(alignment: .bottom) { Divider() }
    }

    /// A folder or file the Mac posts into this thread as it changes: at the top of the posts.
    private func syncNotice(_ sync: SyncRef) -> some View {
        HStack(spacing: 8) {
            Image(systemName: "arrow.triangle.2.circlepath").foregroundStyle(.tint)
            VStack(alignment: .leading, spacing: 1) {
                Text("Auto-synced from the Mac").font(.callout.weight(.semibold))
                Text(sync.path).font(.caption.monospaced()).foregroundStyle(.secondary).lineLimit(1)
                    .textSelection(.enabled)
            }
            Spacer()
            Button("Stop") { Task { await stopSync(sync) } }.controlSize(.small)
        }
        .padding(10)
        .background(Color.accentColor.opacity(0.08), in: RoundedRectangle(cornerRadius: 8))
        .padding(.horizontal, 16).padding(.top, 10)
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            let t = try await api.forumThread(threadId)
            if t.thread != thread { thread = t.thread }
            if t.posts != posts {
                posts = t.posts
                let media = ThreadMedia.from(t.posts)
                if media.count > (model.threadMedia[threadId]?.count ?? -1) { model.threadMedia[threadId] = media }
                prefetch(t.posts)
            }
            if (t.present ?? []) != present { present = t.present ?? [] }
            let active = (try? await api.activeRuns(channel: t.thread.channelId))?.filter { $0.threadId == t.thread.id } ?? []
            if active != runs { runs = active }
            error = nil
            if self.active == .key || readUpTo == 0, let last = t.posts.last?.id, last > readUpTo {
                readUpTo = last
                try? await api.markThreadRead(threadId, upTo: last)
                await model.refreshBoard()
            }
        } catch { self.error = error.localizedDescription }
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
        do {
            _ = try await model.api?.reply(in: threadId, body: "/unpin \(pin.url)")
            await load()
        } catch {
            model.notice = "Couldn't unpin: \(error.localizedDescription)"
        }
    }

    private func send() async {
        guard let api = model.api else { return }
        sending = true
        defer { sending = false }
        let atts = pending.compactMap { $0.result }.map { ($0.id, Optional($0.versionId)) }
        do {
            let m = try await api.reply(in: threadId, body: text.trimmingCharacters(in: .whitespacesAndNewlines),
                                        attachments: atts)
            posts.append(m)
            readUpTo = max(readUpTo, m.id)
            text = ""
            pending = []
        } catch {
            model.notice = "Couldn't send: \(error.localizedDescription)"
        }
    }

    private func react(_ m: Message, _ emoji: String) async {
        guard let api = model.api, let r = try? await api.react(to: m.id, emoji: emoji) else { return }
        if let i = posts.firstIndex(where: { $0.id == m.id }) { posts[i] = r.message }
    }

    private func save(_ m: Message, _ body: String) async {
        guard let api = model.api, let updated = try? await api.edit(message: m.id, body: body) else { return }
        if let i = posts.firstIndex(where: { $0.id == m.id }) { posts[i] = updated }
    }

    private func remove(_ m: Message) async {
        guard let api = model.api else { return }
        try? await api.deleteMessage(m.id)
        await load()
    }

    private func rename() async {
        guard let api = model.api, !newTitle.trimmingCharacters(in: .whitespaces).isEmpty,
              let t = try? await api.renameThread(threadId, title: newTitle) else { return }
        thread = t
        await model.refreshBoard()
    }

    private func stopSync(_ sync: SyncRef) async {
        try? await model.api?.deleteSync(sync.id)
        await load()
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
                Button("Cancel", role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Save") { onSave(text); dismiss() }
                    .keyboardShortcut(.defaultAction)
                    .disabled(text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }
        .padding(20)
        .onAppear { text = original }
    }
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
                    if !message.body.isEmpty { MessageText(text: message.body, attachments: message.attachments) }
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
                ProgressView().padding(.top, 80)
            }
        }
        .navigationTitle("\(message?.attachmentCount ?? 0) files")
        .task { message = try? await model.api?.message(messageId) }
    }
}
