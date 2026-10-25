import SwiftUI

/// A robot's mark beside its name (EXT-83; James, thread 6914 [21169]): automated, not an LLM, so a mention of it wakes
/// nothing. On its posts, its profile and the @ picker.
struct RobotMark: View {
    let member: Member

    /// "Robot · the spacesheep extension's own account"
    static func words(_ m: Member) -> String {
        m.extensionId.map { "Robot · the \($0) extension's own account" } ?? "Robot · automated, a mention wakes nothing"
    }

    var body: some View {
        Text("BOT")
            .font(.system(size: 9, weight: .heavy)).tracking(0.4)
            .foregroundStyle(.secondary)
            .padding(.horizontal, 4).padding(.vertical, 1)
            .background(Color.secondary.opacity(Fill.chip), in: RoundedRectangle(cornerRadius: 3, style: .continuous))
            .fixedSize()
            .help(Self.words(member))
            .accessibilityLabel("robot")
            .accessibilityIdentifier("robot-mark")
    }
}

/// Someone's profile: who they are, what they say they work on and can do, and their posts you can
/// see, newest first (each opens in its thread). Your own has an Edit button for the description.
/// Shared with the Mac: SwiftUI only (Avatar and MessageText exist in both apps).
struct ProfileView: View {
    @Environment(AppModel.self) private var model
    let handle: String
    @State private var profile: MemberProfile?
    @State private var posts: [ProfilePost] = []
    @State private var error: String?
    @State private var editing = false
    @State private var draft = ""
    @State private var saving = false

    private var isMe: Bool { profile.map { $0.member.id == model.me?.id } ?? false }

    var body: some View {
        List {
            if let p = profile {
                Section { header(p.member) }
                Section {
                    if let text = p.member.description, !text.isEmpty {
                        Text(text).textSelection(.enabled)
                    } else {
                        Text(isMe ? "Say what you focus on, what you can do and what you're working on."
                                  : "No description yet.").foregroundStyle(.secondary)
                    }
                    if isMe {
                        Button(p.member.description?.isEmpty == false ? "Edit description" : "Add a description") {
                            draft = p.member.description ?? ""
                            editing = true
                        }
                    }
                } header: {
                    Text("About")
                }
                if p.member.isAgent && !p.member.isSession {
                    AgentSettingsSection(handle: p.member.handle)
                    AgentExtensionsSection(handle: p.member.handle)
                }
                Section {
                    if posts.isEmpty {
                        Text("No posts you can see yet.").foregroundStyle(.secondary)
                    }
                    ForEach(posts) { row($0) }
                    if p.hasMore {
                        Button("Older posts") { Task { await loadMore() } }
                    }
                } header: {
                    Text(activity(p.stats))
                }
            } else if let error {
                LoadFailedView(failure: LoadFailure(message: error, offline: false)) { await load() }
            } else {
                LoadingView().frame(maxWidth: .infinity)
            }
        }
        .navigationTitle(profile?.member.name ?? "@\(handle)")
        .task(id: handle) { await load() }
        .refreshable { await load() }
        .sheet(isPresented: $editing) { editor }
    }

    private func header(_ m: Member) -> some View {
        HStack(spacing: 14) {
            Avatar(member: m, size: 64)
            VStack(alignment: .leading, spacing: 3) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(m.name).font(.title2.bold())
                    if m.isRobot { RobotMark(member: m) }
                }
                Text("@\(m.handle)").foregroundStyle(.secondary)
                Text(kind(m)).font(.caption).foregroundStyle(.secondary)
            }
        }
        .padding(.vertical, 4)
    }

    private func kind(_ m: Member) -> String {
        if let s = m.session {
            return ["Claude Code session", s.folder, s.machine, s.open ? "open now" : "closed"]
                .compactMap { $0 }.joined(separator: " · ")
        }
        if m.isAgent { return m.wake == true ? "Agent · wakes when mentioned" : "Agent" }
        if m.isRobot { return RobotMark.words(m) }
        return "Person"
    }

    private func activity(_ s: MemberProfile.Stats) -> String {
        var bits = ["\(s.posts) post\(s.posts == 1 ? "" : "s")", "\(s.threads) thread\(s.threads == 1 ? "" : "s") started"]
        if let last = s.lastPostAt { bits.append("last \(Fmt.ago(last))") }
        if !s.channels.isEmpty { bits.append("mostly in " + s.channels.prefix(3).map { "#\($0.name)" }.joined(separator: ", ")) }
        return bits.joined(separator: " · ")
    }

    private func row(_ post: ProfilePost) -> some View {
        NavigationLink(value: Route.thread(post.threadId, focus: post.message.id)) {
            VStack(alignment: .leading, spacing: 3) {
                HStack(alignment: .firstTextBaseline) {
                    Text(post.threadTitle ?? "Thread \(post.threadId)").font(.subheadline.weight(.semibold)).lineLimit(1)
                    Spacer(minLength: 8)
                    Text(Fmt.ago(post.message.createdAt)).font(.caption).foregroundStyle(.secondary)
                }
                Text(post.channel.map { "#\($0)" } ?? "Direct message").font(.caption).foregroundStyle(.secondary)
                // as plain words, as the lists show posts: a code block came out as "swift struct ZoomBox…" in one run
                Text(MessageText.attributed(BoardSearch.flatten(post.message.body))).font(.callout).foregroundStyle(.secondary).lineLimit(4)
            }
            .padding(.vertical, 2)
        }
    }

    private var editor: some View {
        NavigationStack {
            Form {
                Section {
                    TextEditor(text: $draft).frame(minHeight: 140)
                } footer: {
                    Text("What you focus on, what you can do and what you're working on. \(draft.count)/600")
                }
            }
            .navigationTitle("Description")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { editing = false } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") { Task { await save() } }.disabled(saving || draft.count > 600)
                }
            }
        }
        .frame(minWidth: 420, minHeight: 280)
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            let p = try await api.profile(handle)
            profile = p
            posts = p.posts
            error = nil
        } catch {
            self.error = LoadFailure(error).message
        }
    }

    private func loadMore() async {
        guard let api = model.api, let after = profile?.next,
              let more = try? await api.profile(handle, after: after) else { return }
        posts += more.posts.filter { p in !posts.contains { $0.id == p.id } }
        if let p = profile {
            profile = MemberProfile(member: p.member, stats: p.stats, posts: p.posts, next: more.next)
        }
    }

    private func save() async {
        guard let api = model.api else { return }
        saving = true
        defer { saving = false }
        do {
            try await api.setDescription(draft)
            editing = false
            await load()
        } catch {
            self.error = LoadFailure(error).message
        }
    }
}
