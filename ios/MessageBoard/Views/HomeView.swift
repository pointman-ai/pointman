import SwiftUI

// The home list on the iPhone and iPad (MB-827, docs/dev/flatter-board.md): your groups in your order, the channels in
// none, your direct messages, then Browse channels. What's new is bold with a blue count, a mention of you a red @count
// (CountBadge). A channel has an icon, never "#", and a second line (Channel.secondLine). It opens on what it showed
// last (AppModel's channels and groups, kept on this device) and refreshes underneath. Its shape and what you do to it
// are in Support/GroupsModel.swift; its sheets and prompts are `homeAsks`.

/// Home: the sections, the search over them, and + for a channel, a message, a group or a pane.
struct HomeView: View {
    @Environment(AppModel.self) private var model
    @State private var home = GroupsModel()
    @State private var query = ""

    var body: some View {
        List { HomeSections(home: home) }
            .listStyle(.plain)
            .environment(\.defaultMinListRowHeight, 44)
            .timesScrolling("home")
            .lookSky()
            .safeAreaInset(edge: .top, spacing: 0) {            // what's here may be out of date
                if let failure = model.boardError ?? home.failure, !(model.channels.isEmpty && model.groups.isEmpty) {
                    StaleBanner(failure: failure) { await home.refresh(model) }
                }
            }
            .overlay { BoardSearchView(query: $query) }         // while searching: the results, over the list
            .navigationTitle("Home")
            .searchable(text: $query, prompt: "Search the board")
            .refreshable { await home.refresh(model) }
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) { HomeAddMenu(home: home) }
                ToolbarItem(placement: .topBarTrailing) { SettingsButton() }
            }
            .homeAsks(home)
    }
}

/// New channel, New message, New group, Browse channels, and the panes.
struct HomeAddMenu: View {
    let home: GroupsModel

    var body: some View {
        Menu {
            Button { home.asking = .newChannel(group: nil) } label: { Label("New Channel", systemImage: "plus.bubble") }
            Button { home.asking = .newMessage } label: { Label("New Message", systemImage: "square.and.pencil") }
            Button { home.asking = .newGroup(with: nil) } label: { Label("New Group", systemImage: "folder.badge.plus") }
            Button { home.asking = .browse } label: { Label("Browse Channels", systemImage: "magnifyingglass") }
            Divider()
            NewPaneMenu()
        } label: { Image(systemName: "plus") }
            .accessibilityIdentifier("board-add")
            .accessibilityLabel("New channel, message, group or pane")
    }
}

// MARK: - the sections

/// The list's sections, for the Board's own list and the iPad's sidebar (which puts `homeAsks` on its list).
struct HomeSections: View {
    @Environment(AppModel.self) private var model
    let home: GroupsModel

    var body: some View {
        let groups = home.groups(model)
        let rows = model.columns ? [Tab.threads] : PhoneTabs.homeRows(model.tabs)
        if !rows.isEmpty {
            Section { ForEach(rows) { place($0).homeRow(open: false) } }
        }
        if model.channels.isEmpty && groups.isEmpty, let failure = model.boardError ?? home.failure {
            LoadFailedRow(failure: failure) { await home.refresh(model) }.homeRow()
        } else if home.waits(model) || (model.channels.isEmpty && model.me == nil) {
            if let failure = home.failure {
                LoadFailedRow(failure: failure) { await home.refresh(model) }.homeRow()
            } else {
                LoadingRow().homeRow()
            }
        } else {
            ForEach(home.parts(model)) { part in
                HomeSection(home: home, part: part, groups: groups)
            }
            Section {
                Button { home.asking = .browse } label: {
                    HomeActionLabel(title: "Browse channels", symbol: "magnifyingglass")
                }
                .buttonStyle(.plain)
                .homeRow()
                .accessibilityIdentifier("browse-channels")
            }
        }
    }

    /// Today, Needs you or Threads over your groups: on top of Home; on the iPad, Threads in Home's place.
    @ViewBuilder private func place(_ tab: Tab) -> some View {
        if model.columns {
            Button { model.sidebarPick = SidebarPick(tab) } label: {
                HStack {
                    PlaceLabel(title: tab.name, symbol: tab.symbol)
                    Spacer(minLength: Space.s)
                    PlaceBadge(tab: tab)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("place-\(tab.rawValue)")
        } else {
            PlaceRow(tab: tab)
        }
    }
}

/// One part: its header, its channels (folded away in a folded group), and what's behind Show all.
private struct HomeSection: View {
    @Environment(AppModel.self) private var model
    let home: GroupsModel
    let part: HomePart
    let groups: [ChannelGroup]

    var body: some View {
        Section {
            // rows of a ForEach, which is what a list takes drops among
            ForEach([part]) { _ in
                HomeHeader(home: home, part: part, groups: groups).homeRow()
            }
            .dropDestination(for: String.self) { texts, index in
                drop(texts) { $0.dropped(onHeader: part, above: index == 0, groups: groups) }
            }
            if !part.folded {
                if part.isEmpty { empty } else { rows }
            }
        }
    }

    @ViewBuilder private var rows: some View {
        let shown = part.shown.map(\.id)
        ForEach(part.shown) { channel in
            HomeRow(home: home, channel: channel, groups: groups, shown: shown)
                .draggable(HomeDrag.channel(channel.id).text) { HomeDragPreview(title: channel.title, symbol: HomeIcon.channel) }
        }
        .dropDestination(for: String.self) { texts, index in
            drop(texts) { $0.dropped(on: part, at: index, of: shown, groups: groups) }
        }
        if part.more > 0 || part.showingAll {
            Button { withAnimation(.snappy(duration: 0.2)) { toggleAll() } } label: {
                Text(part.showingAll ? "Show less" : "Show all \(part.shown.count + part.more)")
                    .font(.subheadline).foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                    .padding(.leading, HomeRow.textInset)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .homeRow()
            .accessibilityLabel(part.showingAll ? "Show less in \(part.title)" : "Show all \(part.shown.count + part.more) in \(part.title)")
        }
    }

    /// A part with no channels: where one can come from.
    @ViewBuilder private var empty: some View {
        ForEach([part]) { _ in
            Group {
                switch part.id {
                case .group: HomeEmptyLabel("Drag a channel here")
                case .channels: HomeEmptyLabel(groups.isEmpty ? "No channels yet. Join one from Browse channels." : "All your channels are in groups")
                case .dms:
                    Button { home.asking = .newMessage } label: { HomeActionLabel(title: "Message someone", symbol: "square.and.pencil") }
                        .buttonStyle(.plain)
                }
            }
            .homeRow()
        }
        .dropDestination(for: String.self) { texts, _ in
            drop(texts) { $0.dropped(on: part, at: 0, of: [], groups: groups) }
        }
    }

    private func toggleAll() {
        if part.showingAll { home.all.remove(part.id) } else { home.all.insert(part.id) }
    }

    /// The first of what's dropped that is a channel or a group of yours; anything else does nothing.
    private func drop(_ texts: [String], _ change: (HomeDrag) -> GroupChange?) {
        let known = texts.lazy.compactMap(HomeDrag.init).first { drag in
            switch drag {
            case .channel(let id): model.channels.contains { $0.id == id }
            case .group(let id): groups.contains { $0.id == id }
            }
        }
        guard let known, let change = change(known) else { return }
        withAnimation(.snappy(duration: 0.2)) { home.change(change, model) }
    }
}

// MARK: - rows

/// A part's header: a group's folds it, with what's new in it while it's folded, and its menu.
private struct HomeHeader: View {
    @Environment(AppModel.self) private var model
    let home: GroupsModel
    let part: HomePart
    let groups: [ChannelGroup]

    var body: some View {
        if let group = groups.first(where: { $0.id == part.group }) {
            HStack(spacing: Space.s) {
                Button {
                    withAnimation(.snappy(duration: 0.2)) { home.change(.fold(group.id, !group.folded), model) }
                } label: {
                    HStack(spacing: Space.m) {
                        Image(systemName: "chevron.down")
                            .font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                            .rotationEffect(.degrees(group.folded ? -90 : 0))
                            .frame(width: HomeRow.icon)
                            .accessibilityHidden(true)
                        title
                        Spacer(minLength: Space.s)
                        if group.folded { CountBadge(unread: part.unread, mentions: part.mentions) }
                    }
                    .frame(minHeight: 44).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityElement(children: .combine)
                .accessibilityAddTraits(.isHeader)
                .accessibilityValue(group.folded ? "Folded" : "Open")
                .accessibilityHint(group.folded ? "Opens the group" : "Folds the group")
                .accessibilityIdentifier("group-\(group.id)")
                Menu { HomeGroupItems(home: home, group: group, groups: groups) } label: {
                    Image(systemName: "ellipsis").foregroundStyle(.secondary)
                        .frame(width: 44, height: 44).contentShape(Rectangle())
                }
                .accessibilityLabel("\(group.name) group options")
            }
            .contextMenu { HomeGroupItems(home: home, group: group, groups: groups) }
            .draggable(HomeDrag.group(group.id).text) { HomeDragPreview(title: group.name, symbol: "folder") }
        } else {
            HStack(spacing: Space.s) {
                title.accessibilityAddTraits(.isHeader)
                Spacer(minLength: Space.s)
                Button { home.asking = part.id == .dms ? .newMessage : .newChannel(group: nil) } label: {
                    Image(systemName: "plus").foregroundStyle(.secondary)
                        .frame(width: 44, height: 44).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(part.id == .dms ? "New message" : "New channel")
            }
            .padding(.leading, HomeRow.textInset)
            .frame(minHeight: 44)
        }
    }

    private var title: some View {
        Text(part.title).font(.subheadline.weight(.semibold)).foregroundStyle(.secondary).lineLimit(2)
    }
}

/// A channel or a DM: its icon or face, its name, its second line, and what's new in it.
struct HomeRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dynamicTypeSize) private var typeSize
    let home: GroupsModel
    let channel: Channel
    let groups: [ChannelGroup]
    /// its part's rows, in order: Move Up and Move Down go past these
    let shown: [Int]

    static let icon: CGFloat = 28
    /// where a row's words start
    static let textInset = icon + Space.m

    private var new: Bool { channel.unread > 0 || channel.mentions > 0 }

    var body: some View {
        RouteLink(route: .channel(channel.id), from: .list) {
            HStack(spacing: Space.m) {
                HomeIcon(channel: channel)
                VStack(alignment: .leading, spacing: 1) {
                    Text(channel.title)
                        .font(.body.weight(new ? .semibold : .regular))
                        .lineLimit(typeSize.isAccessibilitySize ? 4 : 1)
                        .neonGlow(.titles, when: new)
                    Text(channel.secondLine).font(.footnote).foregroundStyle(.secondary)
                        .lineLimit(typeSize.isAccessibilitySize ? 3 : 1)
                    if typeSize.isAccessibilitySize { ChannelBadge(channel: channel) }    // the largest sizes: under the words
                }
                Spacer(minLength: Space.s)
                if !typeSize.isAccessibilitySize { ChannelBadge(channel: channel) }       // its @N opens the mentions (MB-610)
            }
            .padding(.vertical, typeSize.isAccessibilitySize ? Space.xs : 0)
            .frame(minHeight: 44)
        }
        .homeRow(open: model.isOpen(.channel(channel.id)))
        .contextMenu {
            ChannelMenuItems(row: ChannelMenuRow(channel), refs: { Self.refs(channel, me: model.me) })
            Divider()
            HomeChannelItems(home: home, channel: channel, groups: groups, shown: shown)
        }
        .accessibilityIdentifier("channel-\(channel.id)")
    }

    /// What the row names besides its channel (MB-660), for its menu: a DM's people, else who wrote the newest post.
    static func refs(_ c: Channel, me: Member?) -> [RefTarget] {
        if c.isDM { return (c.members ?? []).filter { $0.id != me?.id }.map { .member($0.handle, name: $0.name) } }
        return c.lastPost.map { [.member($0.author, name: $0.authorName)] } ?? []
    }
}

/// A DM's face (two people's and more: the group's icon); a channel's icon. Never "#".
struct HomeIcon: View {
    @Environment(AppModel.self) private var model
    let channel: Channel

    static let channel = "bubble.left.and.bubble.right"

    private var others: [Member] {
        let all = channel.members ?? []
        let others = all.filter { $0.id != model.me?.id }
        return others.isEmpty ? all : others
    }

    var body: some View {
        Group {
            if channel.isDM, others.count == 1 {
                Avatar(member: others.first, size: HomeRow.icon)
            } else {
                Image(systemName: channel.isDM ? "person.2" : HomeIcon.channel)
                    .font(.system(size: 13, weight: .medium)).foregroundStyle(.secondary)
                    .frame(width: HomeRow.icon, height: HomeRow.icon)
                    .background(Color.secondary.opacity(Fill.chip), in: RoundedRectangle(cornerRadius: Radius.chip))
            }
        }
        .accessibilityHidden(true)
    }
}

private struct HomeActionLabel: View {
    let title: String
    let symbol: String

    var body: some View {
        HStack(spacing: Space.m) {
            Image(systemName: symbol).foregroundStyle(.secondary).frame(width: HomeRow.icon).accessibilityHidden(true)
            Text(title)
            Spacer(minLength: 0)
        }
        .frame(minHeight: 44).contentShape(Rectangle())
    }
}

private struct HomeEmptyLabel: View {
    let words: String
    init(_ words: String) { self.words = words }

    var body: some View {
        Text(words).font(.subheadline).foregroundStyle(.secondary)
            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            .padding(.leading, HomeRow.textInset)
            .contentShape(Rectangle())
    }
}

private struct HomeDragPreview: View {
    let title: String
    let symbol: String

    var body: some View {
        Label(title, systemImage: symbol).lineLimit(1)
            .padding(.horizontal, Space.m).padding(.vertical, Space.s)
            .background(.regularMaterial, in: RoundedRectangle(cornerRadius: Radius.control))
    }
}

private extension View {
    /// A row of the home list: no lines between them, and tinted while it's what's open beside the list (the iPad).
    func homeRow(open: Bool = false) -> some View {
        listRowSeparator(.hidden)
            .listRowInsets(EdgeInsets(top: 0, leading: Space.l, bottom: 0, trailing: Space.l))
            .listRowBackground(open ? Tone.highlight.opacity(Fill.chip) : Color.clear)
    }
}

// MARK: - menus

/// A channel's own in the home list: the group it's in, its name, and leaving it.
private struct HomeChannelItems: View {
    @Environment(AppModel.self) private var model
    let home: GroupsModel
    let channel: Channel
    let groups: [ChannelGroup]
    let shown: [Int]

    private var group: ChannelGroup? { groups.first { $0.channels.contains(channel.id) } }
    /// core's rule: who made it, or the workspace's owners and admins
    private var canRename: Bool { channel.author?.id == model.me?.id || ["owner", "admin"].contains(model.workspaceRole ?? "") }

    var body: some View {
        Menu {
            ForEach(groups) { g in
                Button { home.change(.move(channel.id, to: g.id, after: g.channels.last { $0 != channel.id }), model) } label: {
                    if g.id == group?.id { Label(g.name, systemImage: "checkmark") } else { Text(g.name) }
                }
                .disabled(g.id == group?.id)
            }
            if group != nil {
                Button { home.change(.move(channel.id, to: nil, after: nil), model) } label: {
                    Label("No Group", systemImage: "folder.badge.minus")
                }
            }
            Divider()
            Button { home.asking = .newGroup(with: channel.id) } label: { Label("New Group…", systemImage: "folder.badge.plus") }
        } label: { Label("Move to Group", systemImage: "folder") }
        if let group, let at = shown.firstIndex(of: channel.id) {
            Button { home.change(.move(channel.id, to: group.id, after: at > 1 ? shown[at - 2] : nil), model) } label: {
                Label("Move Up", systemImage: "arrow.up")
            }
            .disabled(at == 0)
            Button { home.change(.move(channel.id, to: group.id, after: shown[at + 1]), model) } label: {
                Label("Move Down", systemImage: "arrow.down")
            }
            .disabled(at == shown.count - 1)
        }
        if !channel.isDM {                                       // a DM has no name of its own and can't be left
            if canRename {
                Button { home.asking = .renameChannel(channel) } label: { Label("Rename…", systemImage: "pencil") }
            }
            Button(role: .destructive) { Task { await home.leave(channel, model) } } label: {
                Label("Leave Channel", systemImage: "rectangle.portrait.and.arrow.right")
            }
        }
    }
}

/// A group's: a channel in it, its name, its place, and deleting it.
private struct HomeGroupItems: View {
    @Environment(AppModel.self) private var model
    let home: GroupsModel
    let group: ChannelGroup
    let groups: [ChannelGroup]

    var body: some View {
        let at = groups.firstIndex { $0.id == group.id } ?? 0
        Button { home.asking = .newChannel(group: group.id) } label: { Label("New Channel…", systemImage: "plus.bubble") }
        Button { home.asking = .renameGroup(group) } label: { Label("Rename Group…", systemImage: "pencil") }
        Button { home.change(.place(group.id, after: at > 1 ? groups[at - 2].id : nil), model) } label: {
            Label("Move Up", systemImage: "arrow.up")
        }
        .disabled(at == 0)
        Button { home.change(.place(group.id, after: groups[at + 1].id), model) } label: {
            Label("Move Down", systemImage: "arrow.down")
        }
        .disabled(at >= groups.count - 1)
        Button { home.asking = .newGroup(with: nil) } label: { Label("New Group…", systemImage: "folder.badge.plus") }
        Button(role: .destructive) { home.asking = .deleteGroup(group) } label: { Label("Delete Group…", systemImage: "trash") }
    }
}

// MARK: - sheets and prompts

extension View {
    /// The home list's sheets and prompts, its groups' load, and what's forgotten when another board is signed in to.
    func homeAsks(_ home: GroupsModel) -> some View { modifier(HomeAsks(home: home)) }
}

private struct HomeAsks: ViewModifier {
    @Environment(AppModel.self) private var model
    let home: GroupsModel
    @State private var name = ""

    private var sheet: Binding<HomeAsk?> {
        Binding(get: { home.asking.flatMap { $0.isSheet ? $0 : nil } }, set: { if $0 == nil { home.asking = nil } })
    }

    private var prompt: HomeAsk? { home.asking.flatMap { $0.isSheet ? nil : $0 } }

    func body(content: Content) -> some View {
        content
            .sheet(item: sheet) { ask in
                switch ask {
                case .newChannel(let group): HomeNewChannelSheet(home: home, group: group)
                case .newMessage: NewDMSheet()
                default: BrowseChannelsView(home: home)
                }
            }
            .alert(title, isPresented: naming, presenting: prompt) { ask in
                TextField("Name", text: $name)
                    .accessibilityIdentifier("home-name")
                Button("Cancel", role: .cancel) {}
                Button(verb(ask)) { named(ask) }
                    .disabled(name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
            .confirmationDialog(title, isPresented: deleting, titleVisibility: .visible, presenting: prompt) { ask in
                if case .deleteGroup(let group) = ask {
                    Button("Delete Group", role: .destructive) { home.change(.delete(group.id), model) }
                }
            } message: { _ in
                Text("You stay in its channels: they go under Channels.")
            }
            .onChange(of: home.asking) { _, ask in name = Self.start(ask) }
            .onChange(of: model.api?.token) { _, _ in home.forget() }
            .task(id: model.api?.token) {
                _ = await model.launchAnswer()           // the board as the launch brought it; events keep it current
                await home.load(model)
            }
    }

    private var deleting: Binding<Bool> {
        Binding(get: { if case .deleteGroup? = prompt { true } else { false } }, set: { if !$0 { closed() } })
    }

    private var naming: Binding<Bool> {
        Binding(get: { prompt != nil && !deleting.wrappedValue }, set: { if !$0 { closed() } })
    }

    /// the prompt going away, unless a sheet has come since
    private func closed() { if prompt != nil { home.asking = nil } }

    private var title: String {
        switch prompt {
        case .newGroup?: "New Group"
        case .renameGroup?: "Rename Group"
        case .renameChannel?: "Rename Channel"
        case .deleteGroup(let group)?: "Delete “\(group.name)”?"
        default: ""
        }
    }

    private func verb(_ ask: HomeAsk) -> String {
        if case .newGroup = ask { "Create" } else { "Rename" }
    }

    /// what the prompt's field starts with
    private static func start(_ ask: HomeAsk?) -> String {
        switch ask {
        case .renameGroup(let group)?: group.name
        case .renameChannel(let channel)?: channel.title
        default: ""
        }
    }

    private func named(_ ask: HomeAsk) {
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { return }
        switch ask {
        case .newGroup(let channel):
            Task {
                do { try await home.newGroup(name, with: channel, model) } catch { model.notice = LoadFailure.line("Couldn't make the group", error) }
            }
        case .renameGroup(let group):
            if name != group.name { home.change(.rename(group.id, name), model) }
        case .renameChannel(let channel):
            guard name != channel.title else { return }
            Task {
                do { try await home.rename(channel.id, to: name, model) } catch { model.notice = LoadFailure.line("Couldn't rename it", error) }
            }
        case .newChannel, .newMessage, .browse, .deleteGroup: break
        }
    }
}

/// A new channel: its name, what it's for, and which of your groups it goes in.
struct HomeNewChannelSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let home: GroupsModel
    @State var group: Int?
    @State private var name = ""
    @State private var topic = ""
    @State private var making = false
    @State private var error: String?
    @FocusState private var nameFocused: Bool

    /// core's
    private static let longest = 200
    private var trimmed: String { name.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var why: String? { trimmed.count > Self.longest ? "A name is at most \(Self.longest) characters." : error }

    var body: some View {
        let groups = home.groups(model)
        NavigationStack {
            Form {
                if let why {                                 // at the top, where you're looking (not under the keyboard)
                    Section {
                        Label(why, systemImage: "exclamationmark.triangle.fill").foregroundStyle(Tone.needsYou)
                            .accessibilityIdentifier("channel-error")
                    }
                }
                Section {
                    TextField("Name", text: $name)
                        .focused($nameFocused)
                        .accessibilityIdentifier("channel-name-field")
                    TextField("What it's for (optional)", text: $topic)
                        .accessibilityIdentifier("channel-topic-field")
                } footer: {
                    Text("Anyone in the workspace can find and join it.")
                }
                if !groups.isEmpty {
                    Section {
                        Picker("Group", selection: $group) {
                            Text("None").tag(Int?.none)
                            ForEach(groups) { Text($0.name).tag(Optional($0.id)) }
                        }
                    }
                }
            }
            .navigationTitle(making ? "Creating…" : "New Channel")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    if making {
                        MarkLoader().accessibilityLabel("Creating")
                    } else {
                        Button("Create") { Task { await make() } }
                            .disabled(trimmed.isEmpty || trimmed.count > Self.longest)
                            .accessibilityIdentifier("channel-create")
                    }
                }
            }
            .interactiveDismissDisabled(making)
            .onAppear { nameFocused = true }
            .onChange(of: name) { _, _ in error = nil }
        }
        .presentationDetents([.medium, .large])
    }

    private func make() async {
        making = true
        error = nil
        defer { making = false }
        let topic = topic.trimmingCharacters(in: .whitespacesAndNewlines)
        do {
            let made = try await home.newChannel(trimmed, topic: topic.isEmpty ? nil : topic, group: group, model)
            dismiss()
            model.open(.channel(made.id), in: .board)
        } catch {
            self.error = LoadFailure(error).message           // core's reason, or "This device is offline."
        }
    }
}
