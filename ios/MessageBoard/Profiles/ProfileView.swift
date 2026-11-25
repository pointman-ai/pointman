import SwiftUI

/// A robot's mark beside its name (EXT-83; James, channel 6914 [21169]): automated, not an LLM, so a mention of it wakes
/// nothing. On its posts, its profile and the @ picker.
struct RobotMark: View {
    let member: Member
    /// it opens the extension whose account it is (MB-660): off in pickers, where a tap picks
    var opens = false

    /// "Robot · the spacesheep extension's own account"
    static func words(_ m: Member) -> String {
        m.extensionId.map { "Robot · the \($0) extension's own account" } ?? "Robot · automated, a mention wakes nothing"
    }

    var body: some View {
        if opens, let ext = member.extensionId {
            RefLink(RefTarget.ext(ext).url) { mark }
        } else {
            mark
        }
    }

    private var mark: some View {
        Text("BOT")
            .typeStyle(.label)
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
/// see, newest first (each opens in its channel). Your own has an Edit button for the description.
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
                        MessageText(text: text)                    // as a post's words: @people, refs and links open (MB-691)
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
                    Text(linkedActivity(p.stats))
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
                    if m.isRobot { RobotMark(member: m, opens: true) }
                }
                Text("@\(m.handle)").foregroundStyle(.secondary)
                HStack(spacing: Space.s) {
                    Text(linkedKind(m)).font(.caption).foregroundStyle(.secondary)
                    if let machine = m.session?.machine {      // its machine, with its state, opening it (MB-660)
                        RefChip(model.look(machine: machine), url: Ref.machine(machine), small: true)
                    }
                }
            }
        }
        .padding(.vertical, 4)
    }

    private func kind(_ m: Member) -> String {
        if let s = m.session {           // its machine is the chip after it
            return ["Claude Code session", s.folder, s.open ? "open now" : "closed"]
                .compactMap { $0 }.joined(separator: " · ")
        }
        if m.isAgent { return m.wake == true ? "Agent · wakes when mentioned" : "Agent" }
        if m.isRobot { return RobotMark.words(m) }
        return "Person"
    }

    /// its line with a robot's extension opening it (MB-660); a folder has no page
    private func linkedKind(_ m: Member) -> AttributedString {
        var out = AttributedString(kind(m))
        if m.isRobot, let ext = m.extensionId, let r = out.range(of: "the \(ext) extension") {
            out[r].link = RefTarget.ext(ext).url
        }
        return out
    }

    /// the posts' header, each channel in "mostly in #board-eng, #general" opening it (MB-660)
    private func linkedActivity(_ s: MemberProfile.Stats) -> AttributedString {
        var out = AttributedString(activity(s))
        for c in s.oldChannels.prefix(3) {
            guard let id = model.oldChannels.first(where: { $0.name == c.name })?.id,
                  let r = out.range(of: "#\(c.name)") else { continue }
            out[r].link = RefTarget.oldChannel(id, name: "#\(c.name)").url
        }
        return out
    }

    private func activity(_ s: MemberProfile.Stats) -> String {
        var bits = ["\(s.posts) post\(s.posts == 1 ? "" : "s")", "\(s.channels) thread\(s.channels == 1 ? "" : "s") started"]
        if let last = s.lastPostAt { bits.append("last \(Fmt.ago(last))") }
        if !s.oldChannels.isEmpty { bits.append("mostly in " + s.oldChannels.prefix(3).map { "#\($0.name)" }.joined(separator: ", ")) }
        return bits.joined(separator: " · ")
    }

    private func row(_ post: ProfilePost) -> some View {
        link(.channel(post.channelId, focus: post.message.id)) {
            VStack(alignment: .leading, spacing: 3) {
                HStack(alignment: .firstTextBaseline) {
                    Text(post.channelTitle ?? "Thread \(post.channelId)").font(.subheadline.weight(.semibold)).lineLimit(1)
                    Spacer(minLength: 8)
                    Text(Fmt.ago(post.message.createdAt)).font(.mono(.caption)).foregroundStyle(.secondary)
                }
                let place = post.oldChannel.map { "#\($0)" } ?? "Direct message"
                RefLink(RefTarget.oldChannel(post.message.oldChannelId, name: place).url) {    // its channel, a tap of its own (MB-660)
                    Text(place).font(.caption).foregroundStyle(.secondary)
                }
                // as plain words, as the lists show posts: a code block came out as "swift struct ZoomBox…" in one run
                Text(MessageText.attributed(BoardSearch.flatten(post.message.body))).font(.callout).foregroundStyle(.secondary).lineLimit(4)
            }
            .padding(.vertical, 2)
        }
        // the links in its text, which the row's own tap passes over
        .contextMenu {
            RefMenuItems([.channel(post.channelId, title: post.channelTitle),
                          .oldChannel(post.message.oldChannelId, name: post.oldChannel.map { "#\($0)" } ?? "Direct message")]
                         + RefTargets.links(inPost: post.message.body))
        }
    }

    /// on the Mac its panel (MB-737); on the iPhone and iPad a push onto the stack the profile is in
    @ViewBuilder private func link<Label: View>(_ route: Route, @ViewBuilder _ label: @escaping () -> Label) -> some View {
        #if os(macOS)
        RouteLink(route: route, label: label)
        #else
        NavigationLink(value: route, label: label)
        #endif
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
