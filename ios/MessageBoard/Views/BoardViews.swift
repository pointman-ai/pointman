import SwiftUI

// MARK: - channel list

struct BoardView: View {
    @Environment(AppModel.self) private var model
    @State private var newChannel = false
    @State private var newDM = false

    private var channels: [Channel] { model.channels.filter { !$0.isDM } }
    private var dms: [Channel] { model.channels.filter(\.isDM) }

    var body: some View {
        List {
            if let error = model.boardError, model.channels.isEmpty {
                Section { Label(error, systemImage: "wifi.exclamationmark").foregroundStyle(.secondary) }
            }
            Section("Channels") {
                ForEach(channels) { c in
                    NavigationLink(value: Route.channel(c.id)) { ChannelRow(channel: c) }
                }
            }
            Section {
                ForEach(dms) { c in
                    NavigationLink(value: Route.channel(c.id)) { ChannelRow(channel: c) }
                }
                Button { newDM = true } label: { Label("Message someone", systemImage: "square.and.pencil") }
            } header: {
                Text("Direct messages")
            }
        }
        .listStyle(.insetGrouped)
        .navigationTitle("Board")
        .refreshable { await model.refreshBoard() }
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Menu {
                    Button { newChannel = true } label: { Label("New channel", systemImage: "number") }
                    Button { newDM = true } label: { Label("New message", systemImage: "person.crop.circle.badge.plus") }
                } label: { Image(systemName: "plus") }
            }
            ToolbarItem(placement: .topBarTrailing) { SettingsButton() }
        }
        .sheet(isPresented: $newChannel) { NewChannelSheet() }
        .sheet(isPresented: $newDM) { NewDMSheet() }
        .task { await model.refreshBoard() }
    }
}

struct ChannelRow: View {
    @Environment(AppModel.self) private var model
    let channel: Channel

    var body: some View {
        HStack(spacing: 12) {
            if channel.isDM {
                let other = channel.members?.first { $0.id != model.me?.id } ?? channel.members?.first
                Avatar(member: other, size: 34)
            } else {
                Image(systemName: channel.projectSlug != nil ? "film.stack" : "number")
                    .font(.system(size: 15, weight: .semibold))
                    .frame(width: 34, height: 34)
                    .background(Color.secondary.opacity(0.14), in: RoundedRectangle(cornerRadius: 9))
            }
            VStack(alignment: .leading, spacing: 2) {
                HStack {
                    Text(channel.isDM ? channel.title : (channel.name ?? channel.title))
                        .font(.body.weight(channel.unread > 0 ? .semibold : .regular))
                        .lineLimit(1)
                    Spacer()
                    if let t = channel.lastMessage?.createdAt ?? channel.lastMessageAt {
                        Text(Fmt.ago(t)).font(.caption).foregroundStyle(.secondary)
                    }
                }
                HStack(spacing: 6) {
                    if let last = channel.lastMessage {
                        Text(preview(last)).font(.subheadline).foregroundStyle(.secondary).lineLimit(1)
                    } else if let topic = channel.topic {
                        Text(topic).font(.subheadline).foregroundStyle(.tertiary).lineLimit(1)
                    }
                    Spacer(minLength: 0)
                    if channel.mentions > 0 {
                        Text("@\(channel.mentions)").font(.caption2.weight(.bold)).foregroundStyle(.white)
                            .padding(.horizontal, 6).padding(.vertical, 2).background(Color.red, in: Capsule())
                    } else if channel.unread > 0 {
                        Text("\(channel.unread)").font(.caption2.weight(.bold))
                            .foregroundStyle(channel.isDM ? .white : .secondary)
                            .padding(.horizontal, 6).padding(.vertical, 2)
                            .background(channel.isDM ? Color.accentColor : Color.secondary.opacity(0.18), in: Capsule())
                    }
                }
            }
        }
        .padding(.vertical, 2)
    }

    private func preview(_ m: LastMessage) -> String {
        let who = m.author == model.me?.handle ? "You" : m.authorName
        let text = m.body.isEmpty ? "shared \(m.attachmentCount) file\(m.attachmentCount == 1 ? "" : "s")" : m.body
        return "\(who): \(text)"
    }
}

// MARK: - a channel

struct ChannelView: View {
    @Environment(AppModel.self) private var model
    let channelId: Int
    var focus: Int?

    @State private var channel: Channel?
    @State private var messages: [Message] = []
    @State private var onScreen = false
    @State private var hasMore = false
    @State private var loadingOlder = false
    @State private var text = ""
    @State private var pending: [PendingUpload] = []
    @State private var sending = false
    @State private var error: String?
    @State private var atBottom = true
    @State private var editing: Message?
    @State private var editText = ""
    @State private var lastRead = 0
    @State private var runs: [AgentRun] = []

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if hasMore {
                        Button {
                            Task { await loadOlder() }
                        } label: {
                            if loadingOlder { ProgressView() } else { Text("Load earlier messages").font(.footnote) }
                        }
                        .frame(maxWidth: .infinity).padding(.vertical, 10)
                    } else if let channel {
                        ChannelHeader(channel: channel).padding(.bottom, 8)
                    }
                    ForEach(Array(messages.enumerated()), id: \.element.id) { i, m in
                        if i == 0 || !Calendar.current.isDate(messages[i - 1].date, inSameDayAs: m.date) {
                            DayDivider(date: m.date)
                        }
                        MessageRow(message: m, showHeader: showsHeader(i), highlighted: m.id == focus,
                                   onReply: { model.open(.thread(m.id)) },
                                   onReact: { e in Task { await react(m, e) } },
                                   onEdit: { editing = m; editText = m.body },
                                   onDelete: { Task { await remove(m) } })
                            .id(m.id)
                    }
                    ForEach(runs) { run in
                        WorkingRow(run: run) { Task { await stop(run) } }.padding(.vertical, 4)
                    }
                    Color.clear.frame(height: 1).id("bottom")
                }
                .padding(.vertical, 8)
            }
            .defaultScrollAnchor(.bottom)
            .onScrollGeometryChange(for: Bool.self) { geo in
                geo.contentOffset.y + geo.containerSize.height >= geo.contentSize.height - 120
            } action: { _, bottom in atBottom = bottom }
            .onChange(of: messages.last?.id) { _, _ in
                if atBottom { withAnimation { proxy.scrollTo("bottom", anchor: .bottom) } }
            }
            .task(id: focus) {
                if let focus {
                    try? await Task.sleep(for: .milliseconds(400))
                    proxy.scrollTo(focus, anchor: .center)
                }
            }
            .safeAreaInset(edge: .bottom) {
                Composer(text: $text, pending: $pending, placeholder: "Message \(channel?.title ?? "")",
                         sending: sending) {
                    Task { await send(); proxy.scrollTo("bottom", anchor: .bottom) }
                }
            }
        }
        .navigationTitle(channel?.title ?? "")
        .navigationBarTitleDisplayMode(.inline)
        .overlay {
            if messages.isEmpty, let error { ContentUnavailableView("Can't load", systemImage: "wifi.exclamationmark", description: Text(error)) }
        }
        .task { await load() }
        // only while on screen: refreshing marks it read, which a covered channel mustn't do
        .onChange(of: model.channelRevs[channelId]) { _, _ in if onScreen { Task { await refresh() } } }
        .onAppear { if onScreen == false, !messages.isEmpty { Task { await refresh() } }; onScreen = true }
        .onDisappear { onScreen = false }
        .task {
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(model.liveUpdates ? 60 : 4))
                await refresh()
            }
        }
        .alert("Edit message", isPresented: Binding(get: { editing != nil }, set: { if !$0 { editing = nil } })) {
            TextField("Message", text: $editText)
            Button("Save") { if let m = editing { Task { await save(m) } } }
            Button("Cancel", role: .cancel) { editing = nil }
        }
    }

    private func showsHeader(_ i: Int) -> Bool {
        guard i > 0 else { return true }
        let a = messages[i - 1], b = messages[i]
        return a.author?.id != b.author?.id || b.createdAt - a.createdAt > 300 || b.isDailies
            || !Calendar.current.isDate(a.date, inSameDayAs: b.date)
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            async let ch = api.channel(channelId)
            async let page = api.messages(in: channelId, limit: 50)
            channel = try await ch
            let p = try await page
            messages = p.messages
            hasMore = p.hasMore
            error = nil
            await markRead()
        } catch { self.error = error.localizedDescription }
    }

    private func stop(_ run: AgentRun) async {
        _ = try? await model.api?.cancelRun(run.id)
        runs = (try? await model.api?.activeRuns(channel: channelId)) ?? runs
    }

    /// Latest page, merged: picks up new messages, edits, reactions and reply counts.
    private func refresh() async {
        if let active = try? await model.api?.activeRuns(channel: channelId), active != runs { runs = active }
        guard let api = model.api, let page = try? await api.messages(in: channelId, limit: 30) else { return }
        var byId = Dictionary(uniqueKeysWithValues: messages.map { ($0.id, $0) })
        for m in page.messages { byId[m.id] = m }
        let merged = byId.values.sorted { $0.id < $1.id }
        if merged != messages { messages = merged }
        await markRead()
    }

    private func loadOlder() async {
        guard let api = model.api, let first = messages.first else { return }
        loadingOlder = true
        defer { loadingOlder = false }
        if let page = try? await api.messages(in: channelId, before: first.id, limit: 50) {
            messages = page.messages + messages
            hasMore = page.hasMore
        }
    }

    private func markRead() async {
        guard let api = model.api, let last = messages.last?.id, last > lastRead else { return }
        lastRead = last
        try? await api.markRead(channel: channelId, upTo: last)
        await model.refreshBoard()
    }

    private func send() async {
        guard let api = model.api else { return }
        let body = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let atts = pending.compactMap { $0.result }.map { ($0.id, Optional($0.versionId)) }
        sending = true
        defer { sending = false }
        do {
            let m = try await api.post(in: channelId, body: body, attachments: atts)
            messages.append(m)
            text = ""
            pending = []
        } catch { self.error = error.localizedDescription }
    }

    private func react(_ m: Message, _ emoji: String) async {
        guard let api = model.api, let r = try? await api.react(to: m.id, emoji: emoji) else { return }
        if let i = messages.firstIndex(where: { $0.id == m.id }) { messages[i] = r.message }
    }

    private func save(_ m: Message) async {
        guard let api = model.api, let updated = try? await api.edit(message: m.id, body: editText) else { return }
        if let i = messages.firstIndex(where: { $0.id == m.id }) { messages[i] = updated }
        editing = nil
    }

    private func remove(_ m: Message) async {
        guard let api = model.api else { return }
        try? await api.deleteMessage(m.id)
        await refresh()
    }
}

struct ChannelHeader: View {
    let channel: Channel

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(channel.title).font(.title2.bold())
            if let topic = channel.topic { Text(topic).font(.subheadline).foregroundStyle(.secondary) }
            if channel.isDM, let members = channel.members {
                Text("Just \(members.map(\.name).joined(separator: " and ")).").font(.subheadline).foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, 16).padding(.top, 12)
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
    let messageId: Int
    @State private var root: Message?
    @State private var replies: [Message] = []
    @State private var onScreen = false
    @State private var text = ""
    @State private var pending: [PendingUpload] = []
    @State private var sending = false
    @State private var error: String?
    @State private var runs: [AgentRun] = []

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if let root {
                        MessageRow(message: root, inThread: true, onReact: { e in Task { await react(root, e) } })
                        HStack {
                            Text("\(replies.count) repl\(replies.count == 1 ? "y" : "ies")").font(.caption.weight(.semibold))
                                .foregroundStyle(.secondary)
                            Rectangle().fill(.quaternary).frame(height: 1)
                        }
                        .padding(.horizontal, 12).padding(.vertical, 6)
                    }
                    ForEach(Array(replies.enumerated()), id: \.element.id) { i, m in
                        MessageRow(message: m,
                                   showHeader: i == 0 || replies[i - 1].author?.id != m.author?.id
                                       || m.createdAt - replies[i - 1].createdAt > 300,
                                   inThread: true, onReact: { e in Task { await react(m, e) } })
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
                .padding(.vertical, 8)
            }
            .defaultScrollAnchor(.bottom)
            .safeAreaInset(edge: .bottom) {
                Composer(text: $text, pending: $pending, placeholder: "Reply", sending: sending) {
                    Task { await send(); proxy.scrollTo("bottom") }
                }
            }
        }
        .navigationTitle("Thread")
        .navigationBarTitleDisplayMode(.inline)
        .overlay { if root == nil, let error { ContentUnavailableView("Can't load", systemImage: "exclamationmark.triangle", description: Text(error)) } }
        .task { await load() }
        .onChange(of: root.flatMap { model.channelRevs[$0.channelId] }) { _, _ in if onScreen { Task { await load() } } }
        .onAppear { if root != nil { Task { await load() } }; onScreen = true }
        .onDisappear { onScreen = false }
        .task {
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(model.liveUpdates ? 60 : 4))
                await load()
            }
        }
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            let t = try await api.thread(messageId)
            if t.root != root { root = t.root }
            if t.replies != replies { replies = t.replies }
            let active = (try? await api.activeRuns(channel: t.root.channelId))?.filter { $0.threadId == t.root.id } ?? []
            if active != runs { runs = active }
            error = nil
        } catch { self.error = error.localizedDescription }
    }

    private func send() async {
        guard let api = model.api, let root else { return }
        sending = true
        defer { sending = false }
        let atts = pending.compactMap { $0.result }.map { ($0.id, Optional($0.versionId)) }
        if let m = try? await api.post(in: root.channelId, body: text.trimmingCharacters(in: .whitespacesAndNewlines),
                                       threadId: root.id, attachments: atts) {
            replies.append(m)
            text = ""
            pending = []
        }
    }

    private func react(_ m: Message, _ emoji: String) async {
        guard let api = model.api, let r = try? await api.react(to: m.id, emoji: emoji) else { return }
        if root?.id == m.id { root = r.message }
        if let i = replies.firstIndex(where: { $0.id == m.id }) { replies[i] = r.message }
    }
}

// MARK: - inbox

struct InboxView: View {
    @Environment(AppModel.self) private var model
    @State private var items: [InboxItem] = []
    @State private var error: String?
    @State private var loaded = false
    @State private var onScreen = false

    var body: some View {
        List {
            ForEach(items) { item in
                Button { open(item) } label: { InboxRow(item: item, channel: channelTitle(item.message.channelId)) }
                    .buttonStyle(.plain)
            }
        }
        .listStyle(.plain)
        .overlay {
            if loaded && items.isEmpty {
                ContentUnavailableView("Nothing for you yet", systemImage: "tray",
                                       description: Text("Mentions, direct messages and replies to your threads show up here."))
            } else if let error, items.isEmpty {
                ContentUnavailableView("Can't load", systemImage: "wifi.exclamationmark", description: Text(error))
            }
        }
        .navigationTitle("Inbox")
        .toolbar { ToolbarItem(placement: .topBarTrailing) { SettingsButton() } }
        .refreshable { await load() }
        // only while on screen: loading marks the inbox seen (a covered inbox would eat new badges)
        .onChange(of: model.changeEtag) { _, _ in if onScreen { Task { await load() } } }
        .onAppear { onScreen = true }
        .onDisappear { onScreen = false }
        .task {
            while !Task.isCancelled {
                await load()
                try? await Task.sleep(for: .seconds(model.liveUpdates ? 60 : 8))
            }
        }
    }

    private func channelTitle(_ id: Int) -> String {
        model.channels.first { $0.id == id }?.title ?? ""
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            let page = try await api.inbox()
            items = page.items
            error = nil
            loaded = true
            if let newest = page.items.first?.message.id, page.unread > 0 {
                // seen once they're on screen; the unread dots stay until the next load
                try? await api.inboxSeen(upTo: newest)
                await model.refreshBoard()
            }
        } catch { self.error = error.localizedDescription }
    }

    private func open(_ item: InboxItem) {
        if let t = item.message.threadId { model.open(.thread(t), in: .inbox) }
        else { model.open(.channel(item.message.channelId, focus: item.message.id), in: .inbox) }
    }
}

struct InboxRow: View {
    let item: InboxItem
    let channel: String

    var body: some View {
        let m = item.message
        HStack(alignment: .top, spacing: 10) {
            Avatar(member: m.author, size: 34)
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 5) {
                    Image(systemName: icon).font(.caption2).foregroundStyle(.tint)
                    Text(label).font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                    Spacer()
                    Text(Fmt.ago(m.createdAt)).font(.caption).foregroundStyle(.secondary)
                    if item.unread { Circle().fill(Color.accentColor).frame(width: 8, height: 8) }
                }
                Text(m.author?.name ?? "Someone").font(.subheadline.weight(.semibold))
                if !m.body.isEmpty {
                    Text(MessageText.attributed(m.body)).font(.subheadline).lineLimit(3)
                }
                if m.attachmentCount > 0 {
                    Label("\(m.attachmentCount) attachment\(m.attachmentCount == 1 ? "" : "s")", systemImage: "paperclip")
                        .font(.caption).foregroundStyle(.secondary)
                }
            }
        }
        .padding(.vertical, 4)
        .contentShape(Rectangle())
    }

    private var icon: String {
        switch item.why {
        case "mention": return "at"
        case "dm": return "bubble.left.fill"
        default: return "arrowshape.turn.up.left.fill"
        }
    }

    private var label: String {
        switch item.why {
        case "mention": return "Mentioned you in \(channel)"
        case "dm": return "Direct message"
        default: return "Replied in a thread in \(channel)"
        }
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
                    if !message.body.isEmpty { MessageText(text: message.body, attachments: message.attachments) }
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
                ProgressView().padding(.top, 80)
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
                            } catch { self.error = error.localizedDescription }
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
        NavigationStack {
            List(model.members.filter { $0.id != model.me?.id }) { m in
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
                            Text(m.name).font(.body.weight(.medium))
                            Text(m.description ?? "@\(m.handle)").font(.caption).foregroundStyle(.secondary).lineLimit(2)
                            if m.wakes {
                                Label("Starts working when you message it", systemImage: "bolt.fill")
                                    .font(.caption2).foregroundStyle(.tint)
                            }
                        }
                    }
                }
                .buttonStyle(.plain)
            }
            .navigationTitle("Message someone")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
            .task { model.members = (try? await model.api?.members()) ?? model.members }
        }
    }
}

// MARK: - post a dailies file to a channel

struct PostToChannelSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let asset: Asset
    let versionId: Int?
    @State private var text = ""
    @State private var channelId: Int?
    @State private var error: String?

    var body: some View {
        NavigationStack {
            Form {
                Section("Say something (optional)") {
                    TextField("e.g. @scene can you fix the halo here?", text: $text, axis: .vertical).lineLimit(2...5)
                }
                Section("Post to") {
                    ForEach(model.channels) { c in
                        Button { channelId = c.id } label: {
                            HStack {
                                Text(c.title)
                                Spacer()
                                if channelId == c.id { Image(systemName: "checkmark").foregroundStyle(.tint) }
                            }
                        }
                        .foregroundStyle(.primary)
                    }
                }
                if let error { Section { Text(error).foregroundStyle(.red) } }
            }
            .navigationTitle("Post \(asset.title)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Post") {
                        guard let channelId, let api = model.api else { return }
                        Task {
                            do {
                                _ = try await api.post(in: channelId, body: text, attachments: [(asset.id, versionId)])
                                dismiss()
                                model.open(.channel(channelId), in: .board)
                            } catch { self.error = error.localizedDescription }
                        }
                    }
                    .disabled(channelId == nil)
                }
            }
            .onAppear {
                channelId = model.channels.first { $0.projectSlug == asset.project.slug }?.id
            }
        }
    }
}
