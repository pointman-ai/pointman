import SwiftUI
import UIKit.UIGestureRecognizerSubclass

// The iPad: the Mac's three columns. The sidebar picks Today, Projects or the Board; the middle
// column lists it; the right-hand column shows the open channel, with files and profiles opened on
// top of it. A narrow window (Slide Over, a third of Split View) gets the iPhone's tabs instead
// (MainTabs). Where things open lives in AppModel (columns, sidebarPick, detailRoot, detailPath).

struct SplitView: View {
    @Environment(AppModel.self) private var model
    @State private var visibility = NavigationSplitViewVisibility.all
    @State private var query = ""
    @State private var width: CGFloat = 0
    /// made as an iPhone Duo unfolds: the open book, though UIKit puts all three columns back just after (MB-1174)
    @State private var bookGuard = BookGuard()

    /// Under 1100 pt (iPhone Duo's inner screen, an iPad held upright) the window is an open book: the list on the
    /// left page and what it opens on the right, half each, with the sidebar over the left page on a swipe or its
    /// button, as Mail does (MB-1143).
    static func book(width: CGFloat) -> Bool { width > 0 && width < 1100 }
    static func listWidth(width: CGFloat) -> CGFloat { book(width: width) ? min(460, max(300, width / 2)) : list }

    var body: some View {
        NavigationSplitView(columnVisibility: $visibility) {
            BoardSidebar()
                .callBarFoot()                        // the call you're in, as you browse (VOICE-16, CallCard.swift)
                .navigationSplitViewColumnWidth(min: 240, ideal: 280, max: 340)
        } content: {
            leftPage
                .navigationSplitViewColumnWidth(min: 300, ideal: Self.listWidth(width: width), max: 460)
        } detail: {
            // the right-hand column is tiles (MB-290): a channel opens in the focused panel (or where it's
            // open already), and anything else over the tiles, as it did over the channel
            @Bindable var model = model
            NavigationStack(path: $model.detailPath) {
                // a phone's columns (iPhone Duo open): one pane or two, picked from a rail (One Rail, MB-1150)
                Group { if OneRailView.applies { OneRailView() } else { TilesView() } }
                    .navigationDestination(for: Route.self) { RouteView(route: $0) }
            }
            .onChange(of: model.detailRoot, initial: true) { _, root in place(root) }
            // a jump (PostJump): its channel's tile, each time, though `detailRoot` is the same as the last one's
            .onChange(of: PostJumps.shared.latest) { _, jump in
                if let jump, !model.stacksLeft { withAnimation(TilesView.spring) { tiles.show(jump: jump) } }
            }
            // A terminal shown outside the tiles (a machine's row, an agent's session from its channel or profile, a
            // question's card, the banner's Show, a terminal's link) goes in a terminal tile, as one opened in a tile
            // does: the columns have no terminal sheet (James, 5179 [10123]). Initial too: a sheet up as the window
            // widened into columns becomes a tile.
            .onChange(of: model.terminalShown, initial: true) { _, shown in
                if shown { withAnimation(TilesView.spring) { tiles.placeShownTerminal(model) } }
            }
            .onChange(of: tiles.focused) { _, _ in           // the list marks the focused panel's channel, project or Roadmap
                guard let content = tiles.focusedPanel?.content else { return }
                if let t = content.channel, content.kind == .channel, model.detailRoot?.channelID != t {
                    model.detailRoot = .channel(t)
                } else if content.kind == .project,
                          let shown = content.roadmap == true ? Route.roadmap : content.project.map { Route.project($0) },
                          model.detailRoot != shown {
                    model.detailRoot = shown
                }
            }
        }
        .navigationSplitViewStyle(.balanced)
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        .onChange(of: Self.book(width: width)) { _, book in visibility = book ? .doubleColumn : .all }
        .onChange(of: visibility) { _, now in
            // the open Duo's right page has no bar, so no button to bring a hidden left page back: it stays (MB-1223)
            if now == .detailOnly && model.stacksLeft { visibility = .doubleColumn }
            if let book = bookGuard.shown(now, book: Self.book(width: width)) { visibility = book }
        }
        .onAppear { bookGuard.armed = model.unfolded; model.unfolded = false }
        .background { if bookGuard.armed { TouchWatch { bookGuard.armed = false } } }
    }

    @Environment(TouchTiles.self) private var tiles

    /// the middle column's width, as it usually is: what's left of the window is the tiles'
    static let list: CGFloat = 360

    private func place(_ root: Route?) {
        switch root {
        case .channel(let id, _)?:
            withAnimation(TilesView.spring) { tiles.show(channel: id) }
        case .project?, .roadmap?:
            break                                   // its tile, which AppModel.show asked for (showBoard)
        case let route?:
            if model.detailPath != [route] { model.detailPath = [route] }
        case nil:
            break
        }
    }

    /// The middle column; on the open Duo, the phone's stack for its list: a channel and a thread pushed on it (MB-1187)
    @ViewBuilder private var leftPage: some View {
        let list = middle
            .overlay { BoardSearchView(query: $query) }   // while searching: the results, over the list
            .searchable(text: $query, prompt: "Search the board")
        if model.stacksLeft {
            NavigationStack(path: model.binding(for: model.leftTab)) {
                list.navigationDestination(for: Route.self) { RouteView(route: $0) }
            }
            .id(model.leftTab)
        } else {
            list
        }
    }

    @ViewBuilder private var middle: some View {
        switch model.sidebarPick {
        case .today: TodayView(open: { model.show($0) }, go: { model.go(to: $0) })
        case .projects: ProjectsView()
        case .board: HomeView()
        case .threads: ThreadsListView()
        case nil: ContentUnavailableView("Nothing picked", systemImage: "sidebar.left")
        }
    }
}

/// The iPad's sidebar: your items in your order (app.sidebar.items; James, channel 9921 [12920], [12929]), by default
/// Today, Needs you, Extensions, Pinned, Workflows and the Board, with their counts. Today,
/// Projects and the Board are listed in the middle column; Needs you, Inbox, Machines, Extensions, Pinned and Workflows
/// open as tiles, or bring forward the one showing them (James, channel 5179 [12954]; FLOW-6).
struct BoardSidebar: View {
    @Environment(AppModel.self) private var model
    @State private var newDM = false

    private var items: [SidebarLayout.Item] { model.sidebarLayout.touchItems }

    var body: some View {
        @Bindable var model = model
        List(selection: $model.sidebarPick) {
            Section { ForEach(items, id: \.self) { row($0) } }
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
                    Button { newDM = true } label: { Label("New message", systemImage: "person.crop.circle.badge.plus") }
                    if !NewPaneMenu.inRail(columns: true) {
                        Divider()
                        NewPaneMenu()
                    }
                } label: { Image(systemName: "plus") }
                .accessibilityIdentifier("board-add")
                .accessibilityLabel(NewPaneMenu.inRail(columns: true) ? "New message" : "New message or pane")
            }
            ToolbarItem(placement: .topBarTrailing) { SettingsButton() }
        }
        .sheet(isPresented: $newDM) { NewDMSheet() }
        .task { _ = await model.launchAnswer() }        // the board as the launch brought it; events keep it current
        .task(id: model.api?.token) {                   // the workspace's name for the title (asked once per token)
            if let api = model.api { _ = try? await model.workspaceID(BoardV1(api)) }
        }
        // a row taken out while it's picked: the first one there is to pick instead
        .onChange(of: items) { _, now in
            guard let pick = model.sidebarPick, !now.contains(Self.item(for: pick)) else { return }
            model.sidebarPick = now.lazy.compactMap(Self.pick(for:)).first ?? .today
        }
    }

    /// An item's row: Today, Projects and the Board are picked, the lists open their tile; Telemetry isn't on the iPad.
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

    /// the item a pick is in
    static func item(for pick: SidebarPick) -> SidebarLayout.Item {
        switch pick {
        case .today: .today
        case .projects: .projects
        case .board, .threads: .board
        }
    }

    /// what picking an item picks: nil for the lists that open as tiles
    static func pick(for item: SidebarLayout.Item) -> SidebarPick? {
        Tab(item).flatMap(SidebarPick.init)
    }
}

/// A row that opens something: on the iPhone, a push in its tab; in the iPad's middle column, the
/// right-hand column shows it (and the row stays picked while it does, Mail's way).
struct RouteLink<Label: View>: View {
    @Environment(AppModel.self) private var model
    @Environment(\.opensInPane) private var opensInPane
    let route: Route
    /// how a channel or a task opened here was opened (a list, a search and its words), for the engagement log
    var from: Engagements.Source? = nil
    var query: String? = nil
    @ViewBuilder var label: Label

    var body: some View {
        if model.columns {
            Button { noteFrom(); if let opensInPane { opensInPane(route) } else { model.show(route, replace: true) } } label: {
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
    /// ⌘1–3: Inbox, the Board (nil), Machines: on the iPad, the lists as tiles.
    func go(_ list: Tab?) {
        if columns {
            if let list, list != .board {
                if let pick = SidebarPick(list) { sidebarPick = pick } else { openTile?(list) }
                return
            }
            sidebarPick = .board
        } else {
            showList(list ?? .board)
        }
    }

    /// A list on the iPhone: its tab; or when it isn't one of yours, its page on top of Home or You, as its row there opens
    /// it (MB-972); where neither has it, and on an iPad in a narrow window, its sheet over the tabs (loupe, channel 9921
    /// [12943]: a ring or a link that did nothing would read as broken).
    func showList(_ list: Tab) {
        if tabs.contains(list) {
            listSheet = nil
            tab = list
        } else if UIDevice.current.userInterfaceIdiom != .pad, let host = PhoneTabs.host(of: list, in: tabs) {
            listSheet = nil
            let on = tab == host ? paths[host] ?? [] : []      // from one of its pages: on top of it
            if on.last != .list(list) { paths[host] = on + [.list(list)] }
            tab = host
        } else if listSheet != list {
            paths[list] = []
            listSheet = list
        }
    }
}

/// Unfolding an iPhone Duo (MB-1174) makes the columns afresh from the phone's tabs: they're set to the open book, and
/// UIKit puts all three back just after, which the 951-pt screen can only show with the sidebar over the rest. Armed by
/// the unfold, the guard undoes that once (the first all-three while it's a book) and is done. A touch before it (the
/// sidebar's button, a swipe) disarms it, so all three you ask for stay.
struct BookGuard {
    var armed = false

    /// What to show instead of `now`, if anything
    mutating func shown(_ now: NavigationSplitViewVisibility, book: Bool) -> NavigationSplitViewVisibility? {
        guard armed, book, now == .all else { return nil }
        armed = false
        return .doubleColumn
    }
}

/// Calls `touched` at the first touch anywhere in its window, without taking the touch from what's under it.
struct TouchWatch: UIViewRepresentable {
    let touched: @MainActor () -> Void

    func makeUIView(context: Context) -> Watcher { Watcher(Recognizer(touched: touched)) }
    func updateUIView(_ view: Watcher, context: Context) { view.recognizer.touched = touched }
    static func dismantleUIView(_ view: Watcher, coordinator: ()) {
        view.recognizer.view?.removeGestureRecognizer(view.recognizer)
    }

    final class Watcher: UIView {
        let recognizer: Recognizer
        init(_ recognizer: Recognizer) {
            self.recognizer = recognizer
            super.init(frame: .zero)
            isUserInteractionEnabled = false
        }
        required init?(coder: NSCoder) { nil }
        override func didMoveToWindow() {
            super.didMoveToWindow()
            recognizer.view?.removeGestureRecognizer(recognizer)
            window?.addGestureRecognizer(recognizer)
        }
    }

    final class Recognizer: UIGestureRecognizer {
        var touched: @MainActor () -> Void
        init(touched: @escaping @MainActor () -> Void) {
            self.touched = touched
            super.init(target: nil, action: nil)
            cancelsTouchesInView = false
            delaysTouchesBegan = false
            delaysTouchesEnded = false
        }
        override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
            touched()
            state = .failed
        }
        override func canPrevent(_ preventedGestureRecognizer: UIGestureRecognizer) -> Bool { false }
        override func canBePrevented(by preventingGestureRecognizer: UIGestureRecognizer) -> Bool { false }
    }
}
