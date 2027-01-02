import SwiftUI

// What a panel shows on the iPad and iPhone (MB-290, MB-342), each kind its native view: a channel is
// the channel view, a terminal the terminal (or its opener), an extension's pane PaneView through the
// hub (the Claude accounts too: rota's pane), and Inbox, a file or
// artifact and a page their own. Shared by the iPad's tiles and the iPhone's stack.

struct TileContent: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    let panel: Panel
    var focused = true
    /// the iPad's tiles: a channel's thread opens inside its tile (SideSplitView); a stack's panes stay as they were
    var splits = false

    var body: some View {
        content
            .navigationTitle(tiles.title(panel, model: model))
            .navigationBarTitleDisplayMode(.inline)
    }

    /// the post a link to this channel pointed at (the iPad's columns)
    private func focusPost(_ channel: Int) -> Int? {
        if case .channel(let id, let post)? = model.detailRoot, id == channel { return post }
        return nil
    }

    @ViewBuilder private var content: some View {
        switch panel.content?.kind {
        case nil:
            TileChooser(panel: panel)
        case .channel?:
            if let channel = panel.content?.channel, let root = panel.content?.root {
                ThreadView(channel: channel, root: root).id(root)       // a thread (Support/Threads.swift)
            } else if let channel = panel.content?.channel, !splits {
                ChannelView(channelId: channel, focus: focusPost(channel)).id(channel)
            } else if let channel = panel.content?.channel {
                // a thread opened from it, beside it in the tile (James, channel 649 [18017]); a touch in a half gives
                // it the keys
                ThreadSplitView(thread: tiles.threads.thread(in: panel.id),
                              moveOut: { [tiles, id = panel.id] in withAnimation(TilesView.spring) { _ = tiles.moveThreadOut(id) } },
                              close: { [tiles, id = panel.id] in withAnimation(TilesView.spring) { _ = tiles.closeThread(id) } },
                              keys: { [tiles, id = panel.id] thread in tiles.focus(id, thread: thread) },
                              focused: tiles.focused == panel.id,
                              filled: { [tiles, id = panel.id] in if $0 { tiles.filling.insert(id) } else { tiles.filling.remove(id) } }) {
                    ChannelView(channelId: channel, focus: focusPost(channel)).id(channel)
                }
            } else if OneRailView.applies {
                ChannelsPane(id: panel.id)
            } else {
                ContentUnavailableView("Pick a channel", systemImage: Replies.channelSymbol,
                                       description: Text("A channel picked in the list opens here."))
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background { SkyBackground() }
            }
        case .inbox?:
            // the list it names (James, channel 5179 [12954]): Telemetry is the Mac's
            switch panel.content?.shownList ?? .inbox {
            case .inbox: InboxView()
            case .needsYou: NeedsYouView()
            case .machines: MachinesView()
            case .pinned: PinnedView()
            case .todos: TodosPane()
            case .workflows: WorkflowsPage(inTile: true)       // its list, and the editor it opens (FLOW-6)
            case .usage:
                ContentUnavailableView("Telemetry is on the Mac", systemImage: PanelList.usage.symbol,
                                       description: Text("This panel shows Telemetry in the Mac app."))
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background { SkyBackground() }
            }
        case .extensions?:
            // the extensions manager (James, channel 9921 [12540]), on its page for a link's `listing`
            ExtensionsManager(start: panel.content?.listing, focusWhen: false,
                              opened: { [tiles, id = panel.id] page in tiles.set(id, content: PanelContent(kind: .extensions, listing: page)) })
                .background { SkyBackground() }
        case .file?, .artifact?:
            if let asset = panel.content?.asset {
                AssetDetailView(assetId: asset, initialVersion: panel.content?.version)
            }
        case .accounts?:
            // rota's pane only (P5); it closes when it leaves the tiles (TouchTiles' panesLeft)
            ExtensionPane(slot: panel.id, request: .accounts(source: panel.content?.source))
        case .terminal?:
            TerminalTile(panel: panel)
        case .page?:
            if let url = panel.content?.url.flatMap(URL.init(string:)) {
                // a tile among several without the focus is covered: its touches are the tiles' (TilesView)
                SafariView(url: url, touches: focused || tiles.isSingle).id(url).ignoresSafeArea(edges: .bottom)
            }
        case .pane?:
            PaneTile(panel: panel)
        case .profile?:
            // no stack of its own: the tiles are in one (the iPad's right-hand column, the iPhone's pane), as a channel's are;
            // its List's own background hidden, so it's on the sky as the Task and Files panels are, in Dark too
            if let handle = panel.content?.handle { ProfileView(handle: handle).id(handle).lookSky() }
        case .item?:
            if let id = panel.content?.item { ProjectItemView(id: id).id(id).background { SkyBackground() } }
        case .attachments?:
            if let message = panel.content?.message { MessageAttachmentsView(messageId: message).id(message).background { SkyBackground() } }
        case .project?:
            // a connected project's board: core's own, or an extension's board pane (MB-377)
            ProjectPane(slot: panel.id, key: panel.content?.project, roadmap: panel.content?.roadmap == true,
                        isGone: { [tiles, id = panel.id, now = panel.content] in tiles.tree.panel(id)?.content != now },
                        pick: { [tiles, id = panel.id] key in
                            withAnimation(.snappy(duration: 0.2)) { tiles.set(id, content: PanelContent(kind: .project, project: key)) }
                        },
                        back: { [tiles, id = panel.id] in
                            withAnimation(.snappy(duration: 0.2)) { tiles.set(id, content: nil) }
                        },
                        focusWhen: false)                // a tap, or ⌘F-less hardware keys: the field isn't forced open
                .id(panel.content?.board)
                .background { SkyBackground() }
        }
    }
}

/// A phone's Channels pane (MB-1249; James: "add channels back as a pane"): Home's channels, or the threads you follow.
/// On the open Duo one picked opens in this pane, and its strip's back button brings the list back; in the phone's stack
/// it's pushed, as on Home.
struct ChannelsPane: View {
    enum List: String, CaseIterable { case channels = "Channels", threads = "Threads" }

    @Environment(TouchTiles.self) private var tiles
    @Environment(\.railShown) private var railShown
    @State private var home = GroupsModel()
    let id: UUID

    var body: some View {
        @Bindable var tiles = tiles
        Group {
            switch tiles.channelsList {
            case .channels:
                SwiftUI.List { HomeSections(home: home, places: false) }
                    .listStyle(.plain)
                    .environment(\.defaultMinListRowHeight, 44)
                    .lookSky()
                    .homeAsks(home)
            case .threads: ThreadsListView()
            }
        }
        .environment(\.opensInPane, railShown == nil ? nil : { open($0) })
        .safeAreaInset(edge: .top, spacing: 0) {
            Picker("List", selection: $tiles.channelsList) {
                ForEach(List.allCases, id: \.self) { Text($0.rawValue) }
            }
            .pickerStyle(.segmented)
            .padding(.horizontal, Space.l).padding(.vertical, Space.s)
            .accessibilityIdentifier("channels-pane-list")
        }
    }

    private func open(_ route: Route) {
        withAnimation(.snappy(duration: 0.2)) {
            switch route {
            case .channel(let channel, _):
                ChannelOpens.shared.ask(channel: channel)
                tiles.set(id, content: .channel(channel))
            case .thread(let channel, let root, _):
                ChannelOpens.shared.ask(channel: channel, root: root)
                tiles.set(id, content: .thread(channel, root: root))
            default: break
            }
        }
    }
}

enum TileTitles {
    @MainActor
    static func title(_ content: PanelContent?, model: AppModel) -> String {
        guard let content else { return "New panel" }
        switch content.kind {
        case .channel where content.root != nil: return model.threadTitle(channel: content.channel ?? 0, root: content.root ?? 0)
        case .channel: return content.channel.map { model.knownChannel($0)?.title ?? "Channel \($0)" } ?? TileChooser.label(content)
        case .file, .artifact: return content.title ?? content.asset.map { "\(content.kind.title) \($0)" } ?? content.kind.title
        case .page: return content.url.flatMap { URL(string: $0)?.host() } ?? content.kind.title
        case .profile: return content.handle.map { h in model.members.first { $0.handle == h }?.name ?? "@\(h)" } ?? content.kind.title
        case .item: return content.item ?? content.kind.title
        case .attachments: return content.kind.title
        case .terminal:
            guard case .object(let t)? = content.pane?.raw["terminal"] else { return content.kind.title }
            if let a = PanelLayoutBridge.agent(of: t) { return "@\(a.handle)'s session" + (a.gone ? " (gone)" : "") }   // TYPES-20
            let program = t["command"]?.string ?? "Shell"           // what it starts (EXT-16), as the open signs it
            return t["machine"]?.string.map { "\(program) on \(MachineNames.shared.name(MachineNames.shared.key(stored: $0)))" } ?? content.kind.title
        case .project:
            if content.roadmap == true { return content.label }
            return content.project.map { model.connectedProjects.shown($0)?.name ?? $0 } ?? content.kind.title
        case .pane:
            if let trace = CoreTrace(content.pane) { return trace.title(model) }
            let open = model.paneHub?.panes.values.first { $0.request == content.pane?.request() }
            let call = content.pane?.kind == "call" ? "Call" : nil              // a call's, not yet open here (VOICE-16)
            return open?.title ?? call ?? content.pane?.raw["extension"]?.string?.capitalized ?? content.kind.title
        default: return content.label         // an Inbox panel's list: Needs you, Machines
        }
    }
}

extension TileTitles {
    /// under a panel's title: a channel's item, the machine a pane is on, or the agent that opened it
    @MainActor
    static func subtitle(_ content: PanelContent?, model: AppModel) -> String? {
        guard let content else { return nil }
        switch content.kind {
        case .channel:
            return content.channel.flatMap { model.knownChannel($0) }?.item.map { "\($0.ref) \($0.title)" }
        case .pane, .terminal:
            if let by = content.pane?.raw["opened_by"]?.string, by != model.me?.handle { return "opened by @\(by)" }
            let open = model.paneHub?.panes.values.first { $0.request == content.pane?.request() }
            if let video = open?.video { return video.line }        // direct or via relay, fps, age (docs/dev/video.md)
            if let call = open?.call { return call.line() }         // how long, direct or via relay (docs/dev/call.md)
            return open?.machine
        case .project: return content.project.flatMap { model.connectedProjects.subtitle($0) }
        default: return nil
        }
    }

    /// What its title and subtitle name besides the panel itself, for its menu (MB-660): a channel's item, the agent
    /// and machine of a terminal, who opened a pane, its machine and extension, the extension a project comes from.
    @MainActor
    static func refs(_ content: PanelContent?, model: AppModel) -> [RefTarget] {
        guard let content else { return [] }
        var out: [RefTarget] = []
        func machine(_ name: String?) {
            if let name, !name.isEmpty { out.append(RefTarget(model.look(machine: name), Ref.machine(name))) }
        }
        func ext(_ id: String?) {
            if let id, !id.isEmpty { out.append(RefTarget(model.look(extension: id), Ref.ext(id))) }
        }
        switch content.kind {
        case .channel:
            guard let t = content.channel, let item = model.knownChannel(t)?.item else { break }
            out.append(RefTarget("\(item.ref) \(item.title)", item.url,
                                 symbol: "checklist"))
        case .pane, .terminal:
            if case .object(let t)? = content.pane?.raw["terminal"] {
                if let a = PanelLayoutBridge.agent(of: t), !a.gone { out.append(.member(a.handle)) }
                machine(t["machine"]?.string.map(MachineNames.shared.key(stored:)))
            }
            if let by = content.pane?.raw["opened_by"]?.string, by != model.me?.handle { out.append(.member(by)) }
            machine(model.paneHub?.panes.values.first { $0.request == content.pane?.request() }?.machine)
            ext(content.pane?.raw["extension"]?.string)
        case .project:
            ext(content.project.flatMap { model.connectedProjects.project($0)?.ext })
        default: break
        }
        var seen = Set<URL>()
        return out.filter { seen.insert($0.url).inserted }
    }
}

/// A new panel: what goes in it, by tap or by a keyboard's keys (KeyPicker: type, ↑/↓, Return, a number).
/// Files and artifacts come from their posts, so they aren't here.
struct TileChooser: View {
    @Environment(TouchTiles.self) private var tiles
    let panel: Panel

    static let kinds: [PanelKind] = [.channel, .project, .inbox, .terminal, .accounts, .extensions]

    /// What a new panel can hold, as "What goes here?", Show Here and the + menu list it: the kinds, with the Inbox
    /// panel's Needs you, Todos, Machines, Pinned and Workflows after the Inbox (James, channel 5179 [12954]; FLOW-6; Telemetry
    /// is the Mac's). The ring (TileRing, 8 slices) keeps to the kinds.
    static let contents: [PanelContent] = kinds.flatMap { kind in
        kind == .inbox ? [PanelList.inbox, .needsYou, .todos, .machines, .pinned, .workflows].map(PanelContent.list) : [PanelContent(kind: kind)]
    }

    /// its name in those lists: on a phone a channel pane with none yet is your channels (ChannelsPane)
    @MainActor static func label(_ c: PanelContent) -> String {
        OneRailView.applies && c == PanelContent(kind: .channel) ? "Channels" : c.label
    }

    static func id(_ c: PanelContent) -> String { c.list.map { "list:\($0.rawValue)" } ?? "kind:\(c.kind.rawValue)" }

    var body: some View {
        VStack(spacing: Space.m) {
            KeyPicker(title: "What goes here?", prompt: "Find what goes here", rows: rows, numbered: true, focusWhen: false,
                      pick: { r, _ in choose(r) })
            Text("Or pick a channel in the list: it opens in the panel with the focus.")
                .font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center)
                .frame(maxWidth: 300)
        }
        .padding(Space.xl)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background { SkyBackground() }
    }

    /// the app's own kinds, then extensions' panes that open by hand (opens "menu") where a node runs them
    private var rows: [KeyPick] {
        Self.contents.map { KeyPick(id: Self.id($0), title: Self.label($0), mark: .symbol($0.symbol)) }
            + ExtensionPanes.menu.map { KeyPick(id: "menu:\($0.id)", title: $0.title, detail: $0.ext.isEmpty ? nil : $0.ext, mark: .symbol(PanelKind.pane.symbol)) }
    }

    private func choose(_ r: KeyPick) {
        withAnimation(.snappy(duration: 0.2)) {
            if let content = Self.contents.first(where: { Self.id($0) == r.id }) {
                tiles.set(panel.id, content: content)
            } else if let pick = ExtensionPanes.menu.first(where: { "menu:\($0.id)" == r.id }) {
                tiles.set(panel.id, content: PanelContent(kind: .pane, pane: pick.spec))
            }
        }
    }
}

/// "New pane" in the "+" menu, beside New channel (James, channel 7235 [7239]). Not on the open iPhone Duo, whose
/// rail has its own + (MB-1188; James: "The new pane button needs to be moved into the right side bar").
struct NewPaneMenu: View {
    var body: some View {
        Menu { NewPaneItems() } label: {
            Label("New pane", systemImage: "rectangle.stack.badge.plus")
        }
        .accessibilityIdentifier("new-pane")
    }

    /// whether the left page's + leaves the panes to the rail's
    static func inRail(columns: Bool) -> Bool { columns && OneRailView.applies }
}

/// What a new pane can be: what the chooser has, a channel only where the list beside it can fill one (the iPad's tiles),
/// or as your channels (the phone's ChannelsPane, MB-1249).
struct NewPaneItems: View {
    @Environment(TouchTiles.self) private var tiles

    var body: some View {
        ForEach(TileChooser.contents.filter { $0.kind != .channel || OneRailView.applies || !tiles.stacked }, id: \.self) { content in
            Button { open(content) } label: { Label(TileChooser.label(content), systemImage: content.symbol) }
        }
        ForEach(ExtensionPanes.menu) { pick in
            Button { open(PanelContent(kind: .pane, pane: pick.spec)) } label: { Label(pick.title, systemImage: PanelKind.pane.symbol) }
        }
    }

    private func open(_ content: PanelContent) {
        withAnimation(.snappy(duration: 0.2)) { tiles.newPane(content) }
    }
}

/// An extension's pane: opened through core into this panel's slot (its id), so a layout read back
/// keeps it open. The pane closes when it leaves the tiles (the tile closed, something else put in it, core's
/// layout: TouchTiles' panesLeft), not with this view.
struct PaneTile: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    let panel: Panel
    @State private var problem: String?
    /// a call's tile this device didn't start or join (CallStore.mayOpen): Join opens it
    @State private var notJoined = false
    @State private var opening = false
    /// Try again's taps: each opens again
    @State private var taps = 0

    private struct Ask: Equatable {
        let pane: PaneLayout.Spec?
        let taps: Int
    }

    /// how long after a connection failure it tries again: the hub's own pause
    static let retryAfter: Duration = .seconds(15)

    /// Whether a failed open is tried again by itself: the connection's failures, never a refusal. Nor a call: its
    /// mic would come on whenever the connection did.
    static func retries(_ error: Error, call: Bool) -> Bool {
        !call && LoadFailure((error as? TerminalProblem)?.cause ?? error).offline
    }

    private var session: PaneSession? { model.paneHub?.session(panel.id) }

    var body: some View {
        Group {
            if let trace = CoreTrace(panel.content?.pane) {
                trace.view
            } else if let session {
                PaneView(pane: session, connected: model.paneHub?.connected ?? false)
                    .environment(\.paneLeave, { [tiles, id = panel.id] in withAnimation(.snappy(duration: 0.2)) { tiles.close(id, leaving: true) } })
                    // a call on the iPhone has the screen: no tab bar under it (the strip still goes back to the Board)
                    .toolbar(session.format == .call && tiles.stacked && !tiles.callPodded ? .hidden : .automatic, for: .tabBar)
                    .safeAreaInset(edge: .top, spacing: 0) {
                        if let by = session.openedBy, by != model.me?.handle {
                            HStack(spacing: 0) {            // who opened it: their profile (MB-660)
                                Text("opened by ").foregroundStyle(.secondary)
                                RefLink("@\(by)", Ref.member(by))
                            }
                            .font(.caption)
                            .frame(maxWidth: .infinity).padding(.vertical, 4).background(.bar)
                        }
                    }
                    .transition(.opacity)
            } else if notJoined {
                CallNotJoinedView(join: { Task { await join() } },
                                  close: { withAnimation(.snappy(duration: 0.2)) { tiles.close(panel.id) } })
            } else if let problem {
                ContentUnavailableView {
                    Label("Couldn't open this pane", systemImage: "exclamationmark.triangle")
                } description: {
                    Text(problem)
                } actions: {
                    Button { taps += 1 } label: { if opening { MarkLoader() } else { Text("Try again") } }
                        .inkButton()
                        .disabled(opening)
                        .accessibilityIdentifier("pane-try-again")
                }
            } else if let r = panel.content?.pane?.request(), let seen = model.paneHub?.preview(r) {
                PaneView(pane: seen)                    // as it showed last here, inputs off, while core answers
            } else {
                MarkLoader().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .animation(.smooth(duration: 0.25), value: session == nil)
        .task(id: Ask(pane: panel.content?.pane, taps: taps)) {
            // after a connection failure, until it opens: with no pane open the hub leaves its stream down, so
            // the stream coming back can't be waited for. Away, it waits, and tries as the app comes back.
            while !Task.isCancelled, await open() {
                try? await Task.sleep(for: Self.retryAfter)
                await model.untilBack()
            }
        }
    }

    /// Opens the pane; true when it failed in a way that's tried again by itself.
    private func open() async -> Bool {
        guard CoreTrace(panel.content?.pane) == nil else { return false }
        guard let hub = model.paneHub, let r = panel.content?.pane?.request() else {
            problem = "This app doesn't know how to open it."
            return false
        }
        if let s = hub.session(panel.id), s.request == r { return false }
        if let call = r.call, !model.calls.mayOpen(call) {              // not started or joined here: only Join opens it
            notJoined = true
            return false
        }
        opening = true
        defer { opening = false }
        do {
            try await hub.open(r, in: panel.id)
            problem = nil
            notJoined = false
            return false
        } catch is CancellationError {
            return false
        } catch {
            notJoined = error is CallNotJoined
            problem = LoadFailure(error).message
            return Self.retries(error, call: r.call != nil)
        }
    }

    /// Join on a call's panel: JoinCall, then its pane opens here.
    private func join() async {
        guard let call = panel.content?.pane?.request()?.call else { return }
        do {
            try await model.calls.join(call)
        } catch {
            problem = LoadFailure.line("Couldn't join the call", error)
            notJoined = false
            return
        }
        notJoined = false
        _ = await open()
    }
}

/// A terminal in a panel: its own session, so each terminal tile shows its own (James, 1018 [10056]), else what
/// opens one. An agent's session is read-only until Take over, on the tile's bar.
struct TerminalTile: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    let panel: Panel
    @State private var screen = TerminalScreenBox()

    private var session: TerminalSession? { Self.session(panel, in: model) }

    /// The session a panel holds, among every terminal open here (not only the newest).
    static func session(_ panel: Panel, in model: AppModel) -> TerminalSession? {
        guard panel.content?.kind == .terminal, let id = panel.content?.session else { return nil }
        return model.terminals.first { $0.id.uuidString == id }
    }

    /// Several tiles with no bars (`app.panes.bar` hidden): Take over stays under the terminal. Otherwise it's on
    /// the tile's bar: its strip with several tiles (TilePanel), the column's bar with one, the stack's on the iPhone.
    private var keysBelow: Bool {
        !tiles.stacked && tiles.count > 1 && (model.config ?? AppConfig()).panesBar == .hidden
    }

    var body: some View {
        Group {
            if let session { live(session) } else { opener }
        }
        .onChange(of: session?.ended ?? false, initial: true) { _, ended in if ended { exited() } }
        // the keys taken, here or on the tile's bar: the keyboard comes up on this terminal; given back, it goes
        .onChange(of: session?.keysOn ?? false) { _, on in
            guard let view = screen.view else { return }
            view.acceptsKeys = on
            if on { _ = view.becomeFirstResponder() }
        }
        // an agent's pane with a shell for it to type in opens by itself, once (channel 7347 [7365])
        .task(id: saved?.paneRef) { if session == nil { await model.openForAgent(saved) { take($0) } } }
    }

    private func live(_ session: TerminalSession) -> some View {
        VStack(spacing: 0) {
            ZStack(alignment: .top) {
                TerminalCanvas(session: session, box: screen)        // no live box over it (James, 4841 [5719])
                // connecting, and why it closed: a shell core refused showed only an empty terminal (1018 [10359])
                TerminalPhaseOverlay(session: session, reopen: { Task { await model.openTerminal(session.target) { take($0) } } }) {
                    model.dismissTerminal(session)
                    tiles.set(panel.id, content: PanelContent(kind: .terminal))   // back to Open a terminal
                }
            }
            .overlay(alignment: .topTrailing) { TerminalDriverLine(session: session) }
                .clipShape(RoundedRectangle(cornerRadius: Radius.chip, style: .continuous))
                .padding(.horizontal, Space.s)
            // the keys taken: what the on-screen keyboard lacks and its hide, as under the sheet's (MB-1148)
            if session.isOpen && session.keysOn { KeyBar(box: screen) }
            if keysBelow && TerminalKeysButton.offered(session) {
                HStack {
                    Spacer()
                    TerminalKeysButton(session: session)
                }
                .padding(Space.s)
            }
        }
        .background { SkyBackground() }
        .toolbar {
            if TerminalKeysButton.offered(session) {
                ToolbarItem(placement: .topBarTrailing) { TerminalKeysButton(session: session) }
            }
            if session.driver != nil || session.canHandOver {
                ToolbarItem(placement: .topBarTrailing) {
                    Menu { TerminalHandOverItems(session: session, agents: model.handOverAgents()) } label: { Image(systemName: "person.badge.key") }
                        .accessibilityLabel("Let an agent in")
                }
            }
            ToolbarItem(placement: .topBarTrailing) {
                Button(role: .destructive) { session.close() } label: { Image(systemName: "xmark.circle") }
                    .accessibilityLabel("End the terminal")
            }
        }
    }

    /// Its shell exited or its agent's session ended: the panel closes, or goes back to Open a terminal
    /// with no line to open the same one again (`app.panes.terminal.on_exit`; James, 4841 [5609]).
    private func exited() {
        guard let s = session else { return }
        model.dismissTerminal(s)
        switch (model.config ?? AppConfig()).terminalOnExit {
        case .close where tiles.tree.leaves.count > 1:
            withAnimation(.snappy(duration: 0.2)) { tiles.close(panel.id) }
        case .close:
            tiles.set(panel.id, content: nil)               // the last panel stays, asking what goes in it
        case .retry:
            tiles.set(panel.id, content: PanelContent(kind: .terminal))
        }
    }

    /// This panel shows `s` now; what it opens is kept, so a closed one opens again with one tap.
    private func take(_ s: TerminalSession) {
        model.terminalShown = false                         // here, not in the sheet
        tiles.set(panel.id, content: PanelContent(kind: .terminal, session: s.id.uuidString,
                                                  pane: PanelLayoutBridge.terminalSpec(s.target, keeping: panel.content?.pane)))
    }

    /// what the layout says this panel opened, when it isn't open now
    private var saved: TerminalTarget? { PanelLayoutBridge.terminalTarget(panel.content?.pane) }

    private var opener: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Space.m) {
                Label("Open a terminal", systemImage: "apple.terminal").font(.headline)
                if let again = saved, model.canOpenTerminals {
                    Button {
                        Task { await model.openTerminal(again) { take($0) } }
                    } label: {
                        Label("Open \(again.title)", systemImage: "arrow.clockwise")
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .frame(minHeight: 36)
                    }
                    .inkButton()
                    .accessibilityIdentifier("terminal-reopen")
                }
                TerminalMachines { take($0) }
                Text(model.columns ? "An agent's session, opened from its channel, opens in a terminal panel like this one."
                                   : "An agent's session, opened from its channel, shows in the terminal sheet.")
                    .font(.caption).foregroundStyle(.tertiary)
            }
            .frame(maxWidth: 520, alignment: .leading)
            .padding(Space.xl)
            .frame(maxWidth: .infinity)
        }
        .background { SkyBackground() }
        .task { await model.refreshStatus() }               // which machines take terminals now
    }
}

/// Take over, and Give back, on an agent's session in a tile's bar (James, 5179 [10123]; the Mac's words): it opens
/// read-only, and the tile brings the keyboard up once the keys are yours.
struct TerminalKeysButton: View {
    let session: TerminalSession
    /// a narrow tile's strip: its symbol only
    var compact = false

    /// an agent's live session, where this app lets you type
    static func offered(_ session: TerminalSession) -> Bool {
        session.isLive && session.target.kind == .session && TerminalTyping.allowed
    }

    var body: some View {
        let on = session.keysOn
        Button { session.takeKeys(!on) } label: {
            let label = Label(on ? "Give back" : "Take over", systemImage: on ? "eye" : "keyboard")
            if compact { label.labelStyle(.iconOnly) } else { label.labelStyle(.titleAndIcon) }
        }
        .buttonStyle(.bordered)
        .accessibilityHint(on ? "Back to watching the agent's session" : "Lets you type into the agent's session")
        .accessibilityIdentifier(on ? "terminal-give-back" : "terminal-take-keys")
    }
}

/// Open a terminal's machines: each one's Open terminal, owners only, where a node takes terminals. The
/// iPad's terminal tile has it, and the phone's sheet once its shell ends with `on_exit` = retry.
struct TerminalMachines: View {
    @Environment(AppModel.self) private var model
    let opened: (TerminalSession) -> Void

    var body: some View {
        if !model.canOpenTerminals {
            Text("Only the workspace's owners open terminals.").foregroundStyle(.secondary)
        } else if model.machines.isEmpty {
            MarkLoader()
        } else {
            ForEach(model.machines) { m in
                VStack(alignment: .leading, spacing: Space.xs) {
                    RefChip(model.look(machine: m.machine), url: Ref.machine(m.machine))   // its page, with its state (MB-660)
                    OpenTerminalRow(machine: m, opened: opened)
                }
            }
        }
    }
}
