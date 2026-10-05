import SwiftUI

// MARK: - a new thread

struct NewThreadSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    @Environment(\.dismiss) private var dismiss
    @State var channelId: Int?
    @State private var title = ""
    @State private var text = ""
    @State private var picker = MentionPicker()
    @State private var pending: [PendingUpload] = []
    @State private var importing = false
    @State private var dropping = false
    @State private var posting = false
    @State private var error: String?
    @FocusState private var titleFocused: Bool

    private var uploading: Bool { pending.contains { $0.result == nil && $0.error == nil } }
    private var canPost: Bool {
        channelId != nil && !title.trimmingCharacters(in: .whitespaces).isEmpty && !uploading && !posting
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("New thread").font(.title3.bold())
            Picker("Post in", selection: $channelId) {
                ForEach(model.channels) { c in Text(c.title).tag(Optional(c.id)) }
            }
            .frame(maxWidth: 320)
            TextField("Title", text: $title)
                .textFieldStyle(.roundedBorder)
                .font(.title3)
                .focused($titleFocused)
            VStack(alignment: .leading, spacing: 6) {
                CommandSuggestions(text: $text)
                MentionSuggestions(picker: picker, text: $text, context: MentionContext(channel: channelId))
                TextEditor(text: $text)
                    .mentionKeys(picker, text: $text) {
                        picker.suggestions(for: text, members: model.members, me: model.me?.id)
                    }
                    .font(.body)
                    .frame(minHeight: 140)
                    .scrollContentBackground(.hidden)
                    .padding(6)
                    .background(Color(nsColor: .textBackgroundColor), in: RoundedRectangle(cornerRadius: 6))
                    .overlay(alignment: .topLeading) {
                        if text.isEmpty {
                            Text("What's it about? @mention people or agents").foregroundStyle(.tertiary)
                                .padding(.horizontal, 11).padding(.vertical, 6).allowsHitTesting(false)
                        }
                    }
                    .overlay(RoundedRectangle(cornerRadius: 6).stroke(dropping ? Color.accentColor : Color.secondary.opacity(0.25),
                                                                     lineWidth: dropping ? 2 : 1))
            }
            HStack(spacing: 8) {
                Button { importing = true } label: { Label("Attach Files…", systemImage: "paperclip") }
                Text("or drop them here").font(.caption).foregroundStyle(.secondary)
            }
            if !pending.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(pending) { p in PendingChip(upload: p) { pending.removeAll { $0.id == p.id } } }
                    }
                }
            }
            if let error {
                Label(error, systemImage: "exclamationmark.triangle.fill").foregroundStyle(Tone.needsYou).font(.callout)
            }
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction)
                if posting { ProgressView().controlSize(.small).accessibilityLabel("Posting") }
                Button(posting ? "Posting…" : "Post") { Task { await post() } }
                    .keyboardShortcut(.return, modifiers: .command)
                    .buttonStyle(.borderedProminent).foregroundStyle(Tone.ink)
                    .disabled(!canPost)
                    .help("Post (⌘Return)")
            }
        }
        .padding(20)
        .frame(width: 560)
        .modifier(PasteAttachments(active: true, pending: $pending))     // ⌘V a screenshot or files
        .dropDestination(for: URL.self) { urls, _ in
            guard let api = model.api else { return false }
            for url in urls where url.isFileURL { Uploader.start(url, api: api, into: $pending) }
            return true
        } isTargeted: { dropping = $0 }
        .fileImporter(isPresented: $importing, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            guard let api = model.api, let urls = try? result.get() else { return }
            for url in urls { Uploader.start(url, api: api, into: $pending) }
        }
        .onAppear {
            titleFocused = true
            if channelId == nil { channelId = model.channels.first { !$0.isDM }?.id }
        }
        .keepsDraft($title, place: "new-thread-title")
        .keepsDraft($text, place: "new-thread-text")
        .keepsDraftFiles($pending, place: "new-thread-text")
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
            nav.sidebar = .channel(channelId)
            nav.show(thread: t.id)
        } catch { self.error = LoadFailure(error).message }        // core's reason, or "This device is offline."
    }
}

// MARK: - new channel / DM

struct NewChannelSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var topic = ""
    @State private var error: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("New channel").font(.title3.bold())
            Form {
                TextField("Name", text: $name, prompt: Text("e.g. thumbnails"))
                    .autocorrectionDisabled()
                TextField("Topic", text: $topic, prompt: Text("What it's for (optional)"))
            }
            if let error { Text(error).foregroundStyle(Tone.needsYou).font(.callout) }
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Create") { Task { await create() } }
                    .keyboardShortcut(.defaultAction)
                    .disabled(name.trimmingCharacters(in: .whitespaces).isEmpty)
            }
        }
        .padding(20)
        .frame(width: 420)
    }

    private func create() async {
        guard let api = model.api else { return }
        do {
            let c = try await api.createChannel(name: name, topic: topic.isEmpty ? nil : topic)
            await model.refreshBoard()
            dismiss()
            nav.open(.channel(c.id))
        } catch { self.error = error.localizedDescription }
    }
}

struct NewDMSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Message someone").font(.title3.bold())
            List(model.members.filter { $0.id != model.me?.id }) { m in
                Button { Task { await open(m) } } label: {
                    HStack(spacing: 10) {
                        Avatar(member: m, size: 30)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(m.name).fontWeight(.medium)
                            Text(m.description ?? "@\(m.handle)").font(.caption).foregroundStyle(.secondary).lineLimit(2)
                            if m.wakes {
                                Label("Starts working when you message it", systemImage: "bolt.fill")
                                    .font(.caption2).foregroundStyle(.tint)
                            }
                        }
                        Spacer()
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain).clickable()
                .padding(.vertical, 2)
            }
            .listStyle(.bordered)
            .frame(minHeight: 280)
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction)
            }
        }
        .padding(20)
        .frame(width: 460)
        .task { model.members = (try? await model.api?.members()) ?? model.members }
    }

    private func open(_ m: Member) async {
        guard let c = try? await model.api?.openDM(with: m.handle) else { return }
        await model.refreshBoard()
        dismiss()
        nav.open(.channel(c.id))
    }
}
