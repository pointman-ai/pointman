import SwiftUI

// The iPad: the Mac's three columns. The sidebar picks Inbox, Machines or a channel; the middle
// column lists it; the right-hand column shows the open thread, with files and profiles opened on
// top of it. A narrow window (Slide Over, a third of Split View) gets the iPhone's tabs instead
// (MainTabs). Where things open lives in AppModel (columns, sidebarPick, detailRoot, detailPath).

struct SplitView: View {
    @Environment(AppModel.self) private var model
    @State private var visibility = NavigationSplitViewVisibility.all
    @State private var query = ""

    var body: some View {
        NavigationSplitView(columnVisibility: $visibility) {
            BoardSidebar()
                .callBarFoot()                        // the call you're in, as you browse (VOICE-16, CallCard.swift)
                .navigationSplitViewColumnWidth(min: 240, ideal: 280, max: 340)
        } content: {
            middle
                .overlay { BoardSearchView(query: $query) }   // while searching: the results, over the list
                .searchable(text: $query, prompt: "Search the board")
                .navigationSplitViewColumnWidth(min: 300, ideal: Self.list, max: 460)
        } detail: {
            // the right-hand column is tiles (MB-290): a thread opens in the focused panel (or where it's
            // open already), and anything else over the tiles, as it did over the thread
            @Bindable var model = model
            NavigationStack(path: $model.detailPath) {
                TilesView()
                    .navigationDestination(for: Route.self) { RouteView(route: $0) }
            }
            .onChange(of: model.detailRoot, initial: true) { _, root in place(root) }
            // a jump (PostJump): its thread's tile, each time, though `detailRoot` is the same as the last one's
            .onChange(of: PostJumps.shared.latest) { _, jump in
                if let jump { withAnimation(TilesView.spring) { tiles.show(jump: jump) } }
            }
            // A terminal shown outside the tiles (a machine's row, an agent's session from its thread or profile, a
            // question's card, the banner's Show, a terminal's link) goes in a terminal tile, as one opened in a tile
            // does: the columns have no terminal sheet (James, 5179 [10123]). Initial too: a sheet up as the window
            // widened into columns becomes a tile.
            .onChange(of: model.terminalShown, initial: true) { _, shown in
                if shown { withAnimation(TilesView.spring) { tiles.placeShownTerminal(model) } }
            }
            .onChange(of: tiles.focused) { _, _ in           // the list marks the focused panel's thread, project or Roadmap
                guard let content = tiles.focusedPanel?.content else { return }
                if let t = content.thread, content.kind == .thread, model.detailRoot?.threadID != t {
                    model.detailRoot = .thread(t)
                } else if content.kind == .project,
                          let shown = content.roadmap == true ? Route.roadmap : content.project.map(Route.project),
                          model.detailRoot != shown {
                    model.detailRoot = shown
                }
            }
        }
        .navigationSplitViewStyle(.balanced)
        // four columns don't fit at accessibility text sizes: the sidebar steps aside while several tiles
        // are open (its button still brings it back), and comes back with one tile or smaller text
        .onChange(of: Self.crowded(typeSize, tiles: tiles.count), initial: true) { was, crowded in
            if was == crowded {
                // as it opens: after the split view's first layout, which puts all its columns back
                if crowded { DispatchQueue.main.async { visibility = .doubleColumn } }
            } else {
                withAnimation { visibility = crowded ? .doubleColumn : .all }
            }
        }
    }

    @Environment(TouchTiles.self) private var tiles
    @Environment(\.dynamicTypeSize) private var typeSize

    /// the middle column's width, as it usually is: what's left of the window is the tiles'
    static let list: CGFloat = 360

    /// Too many columns for the sidebar too: accessibility text sizes with several tiles open (loupe, thread
    /// 7376 [7588]; at AX-XL in portrait the four columns were ~130 pt each, breaking words mid-way).
    static func crowded(_ typeSize: DynamicTypeSize, tiles: Int) -> Bool {
        typeSize.isAccessibilitySize && tiles > 1
    }

    private func place(_ root: Route?) {
        switch root {
        case .thread(let id, _)?:
            withAnimation(TilesView.spring) { tiles.show(thread: id) }
        case .project?, .roadmap?:
            break                                   // its tile, which AppModel.show asked for (showBoard)
        case let route?:
            if model.detailPath != [route] { model.detailPath = [route] }
        case nil:
            break
        }
    }

    @ViewBuilder private var middle: some View {
        switch model.sidebarPick {
        case .today: TodayView(open: { model.show($0) }, go: { model.go(to: $0) })
        case .projects: ProjectsView()
        case .workflows: WorkflowsPage()
        case .channel(let id): CategoryView(channelId: id).id(id)
        case nil: ContentUnavailableView("Nothing picked", systemImage: "sidebar.left")
        }
    }
}

/// The iPad's sidebar: your items in your order (app.sidebar.items; James, thread 9921 [12920], [12929]), by default
/// Today, Needs you, Extensions and the Board (the channels, then the DMs), with their counts. Today, Projects, Workflows
/// and a channel are listed in the middle column; Needs you, Inbox, Machines and Extensions open as tiles, or bring forward
/// the one showing them (James, thread 5179 [12954]).
struct BoardSidebar: View {
    @Environment(AppModel.self) private var model
    @State private var newChannel = false
    @State private var newDM = false
    @State private var newThread = false

    private var channels: [Channel] { model.channels.filter { !$0.isDM } }
    private var dms: [Channel] { model.channels.filter(\.isDM) }
    private var items: [SidebarLayout.Item] { model.sidebarLayout.touchItems }

    var body: some View {
        @Bindable var model = model
        List(selection: $model.sidebarPick) {
            ForEach(Array(Self.runs(items).enumerated()), id: \.offset) { _, run in
                if run == [.board] {
                    board
                } else {
                    Section { ForEach(run, id: \.self) { row($0) } }
                }
            }
        }
        .listStyle(.sidebar)
        // the workspace's, not "Board" (one of its sections now): large, as Mail's Mailboxes, as inline beside the
        // buttons there was room for "Board" only
        .navigationTitle(model.workspaceName ?? "Pointman")
        .navigationBarTitleDisplayMode(.large)
        .refreshable { await model.refreshBoard() }
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Menu {
                    Button { newThread = true } label: { Label("New thread", systemImage: "square.and.pencil") }
                    Button { newChannel = true } label: { Label("New channel", systemImage: "number") }
                    Button { newDM = true } label: { Label("New message", systemImage: "person.crop.circle.badge.plus") }
                    Divider()
                    NewPaneMenu()
                } label: { Image(systemName: "plus") }
                .accessibilityIdentifier("board-add")
                .accessibilityLabel("New thread, channel, message or pane")
            }
            ToolbarItem(placement: .topBarTrailing) { SettingsButton() }
        }
        .sheet(isPresented: $newChannel) { NewChannelSheet() }
        .sheet(isPresented: $newDM) { NewDMSheet() }
        .sheet(isPresented: $newThread) {
            if case .channel(let id)? = model.sidebarPick { NewThreadSheet(channelId: id) }
            else { NewThreadSheet(channelId: channels.first?.id) }
        }
        .task { _ = await model.launchAnswer() }        // the board as the launch brought it; events keep it current
        .task(id: model.api?.token) {                   // the workspace's name for the title (asked once per token)
            if let api = model.api { _ = try? await model.workspaceID(BoardV1(api)) }
        }
        // a row taken out while it's picked: the first one there is to pick instead
        .onChange(of: items) { _, now in
            guard let pick = model.sidebarPick, !now.contains(Self.item(for: pick)) else { return }
            let channel = now.contains(.board) ? (model.lastChannel ?? channels.first?.id).map { SidebarPick.channel($0) } : nil
            model.sidebarPick = now.lazy.compactMap(Self.pick(for:)).first ?? channel ?? .today
        }
    }

    /// An item's row: Today and Projects are picked, the lists open their tile; the Board is its sections (board), and
    /// Telemetry isn't on the iPad.
    @ViewBuilder private func row(_ item: SidebarLayout.Item) -> some View {
        if let tab = Tab(item) {
            let label = Label(tab.name, systemImage: tab.symbol)
            Group {
                if let pick = SidebarPick(tab) {
                    label.tag(pick)
                } else {
                    Button { model.openTile?(tab) } label: { label.frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle()) }
                        .buttonStyle(.plain)
                }
            }
            .badge(model.badge(tab))
            .accessibilityIdentifier("sidebar-" + item.rawValue.replacingOccurrences(of: "_", with: "-"))
        }
    }

    /// The Board (what was Channels): your channels, then your direct messages.
    @ViewBuilder private var board: some View {
        Section("Board") {
            if channels.isEmpty, let error = model.boardError {     // a row here: over the list, it hid Today and Inbox
                LoadFailedRow(failure: error) { await model.refreshBoard() }
            } else if channels.isEmpty && model.me == nil {
                LoadingRow()
            }
            ForEach(channels) { c in
                ChannelRow(channel: c).tag(SidebarPick.channel(c.id)).channelReadMenu(c)   // MB-623
            }
        }
        Section("Direct messages") {
            ForEach(dms) { c in
                ChannelRow(channel: c).tag(SidebarPick.channel(c.id)).channelReadMenu(c)   // MB-623
            }
            Button { newDM = true } label: { Label("Message someone", systemImage: "square.and.pencil") }
        }
    }

    /// The items as the sidebar lays them out: the Board's sections on their own, the rows between them together, in
    /// a section with no heading.
    static func runs(_ items: [SidebarLayout.Item]) -> [[SidebarLayout.Item]] {
        var runs: [[SidebarLayout.Item]] = []
        for item in items {
            if item == .board || runs.last == [.board] || runs.isEmpty { runs.append([item]) } else { runs[runs.count - 1].append(item) }
        }
        return runs
    }

    /// the item a pick is in: a channel's is the Board
    static func item(for pick: SidebarPick) -> SidebarLayout.Item {
        switch pick {
        case .today: .today
        case .projects: .projects
        case .workflows: .workflows
        case .channel: .board
        }
    }

    /// what picking an item picks: nil for the Board (its channels are its rows) and the lists that open as tiles
    static func pick(for item: SidebarLayout.Item) -> SidebarPick? {
        Tab(item).flatMap(SidebarPick.init)
    }
}

/// A row that opens something: on the iPhone, a push in its tab; in the iPad's middle column, the
/// right-hand column shows it (and the row stays picked while it does, Mail's way).
struct RouteLink<Label: View>: View {
    @Environment(AppModel.self) private var model
    let route: Route
    /// how a thread or a task opened here was opened (a list, a search and its words), for the engagement log
    var from: Engagements.Source? = nil
    var query: String? = nil
    @ViewBuilder var label: Label

    var body: some View {
        if model.columns {
            Button { noteFrom(); model.show(route, replace: true) } label: {
                label.frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .listRowBackground(model.isOpen(route) ? Tone.highlight.opacity(Fill.chip) : nil)
        } else {
            // a NavigationLink's tap says nothing to the app (a gesture beside it stopped the push on iOS 26): what it
            // opens is offered while the row's on screen instead
            NavigationLink(value: route) { label }
                .onAppear { offer() }
                .onChange(of: query) { _, _ in offer() }
                .onDisappear { if from != nil { model.engagements.withdraw(route) } }
        }
    }

    private func offer() {
        if let from { model.engagements.offer(route, from, query: query) }
    }

    private func noteFrom() {
        if let from { model.engagements.note(route, from, query: query) }
    }
}

/// ⌘1–3 (in the iPad's menu bar, and on a keyboard with the iPhone): Inbox, the channels, Machines, whether or not
/// they're in your sidebar.
struct GoCommands: Commands {
    let model: AppModel

    var body: some Commands {
        CommandMenu("Go") {
            Button("Inbox") { model.go(.inbox) }.keyboardShortcut("1")
            Button("Channels") { model.go(nil) }.keyboardShortcut("2")
            Button("Machines") { model.go(.mac) }.keyboardShortcut("3")
        }
    }
}

extension AppModel {
    /// ⌘1–3: Inbox, the channel you were last in (nil), Machines: on the iPad, the lists as tiles.
    func go(_ list: Tab?) {
        if columns {
            if let list, list != .board {
                if let pick = SidebarPick(list) { sidebarPick = pick } else { openTile?(list) }
                return
            }
            if case .channel? = sidebarPick { return }
            if let id = lastChannel ?? channels.first(where: { !$0.isDM })?.id { sidebarPick = .channel(id) }
        } else {
            showList(list ?? .board)
        }
    }

    /// A list on the iPhone: its tab, or when it isn't one of yours, its sheet over the tabs (loupe, thread 9921
    /// [12943]: a ring or a link that did nothing would read as broken).
    func showList(_ list: Tab) {
        if tabs.contains(list) {
            listSheet = nil
            tab = list
        } else if listSheet != list {
            paths[list] = []
            listSheet = list
        }
    }
}
