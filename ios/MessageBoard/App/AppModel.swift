import Foundation
import Observation
import SwiftUI

/// The iPhone's tabs, and the lists each shows; which are tabs, and their order, are app.phone.tabs' (PhoneTabs), and on an
/// iPad in a narrow window app.sidebar.items' (SidebarLayout.tabs).
enum Tab: String, Hashable {
    case today, needsYou, extensions, board, inbox, projects, mac
    /// a trigger, then saved steps (docs/dev/workflows.md, FLOW-4)
    case workflows
    /// your pinned posts and threads (MB-624)
    case pinned
    /// the threads you follow, and you: your profile and every place that isn't a tab (MB-972)
    case threads, you
}

enum Route: Hashable {
    case asset(Int, seek: Double? = nil, version: Int? = nil, channel: Int? = nil)   // channel: swipe through its files
    case folder(String)
    case requests
    case channel(Int, focus: Int? = nil)      // a channel's posts (focus: one of them)
    case thread(Int, root: Int, focus: Int? = nil)   // a post's thread, in its channel (focus: a reply in it; Support/Threads.swift)
    case list(Tab)                           // a list that isn't a tab, on top of the one its row is in (MB-972)
    case post(Int)                           // a post by its number alone (pointman://message/2578): core says where it is
    case message(Int)                        // every attachment of one post
    case profile(String)                     // someone's profile and posts (by handle)
    case doc(URL)                            // one of our docs, rendered (Support/Docs.swift)
    case project(String, filter: ProjectFilter? = nil)   // a project's board, by key (MB); a link's milestone, sprint or label
    case item(String)                        // one item of a project, by id
    case myWork                              // what you own, do and review, in every project
    case roadmap                             // every project's plan: the Gantt view zoomed out (MB-81)
    case machine(String)                     // a machine and its node, by name: its page, at it (pointman://machine/mac-m4)
    case workflow(String, run: Int? = nil)   // a workflow by id or name, in the Workflows list's editor; a run on its Log (MB-657)
    // MB-660, channel 22629 [22754]: every other kind a person can open, by its id as its link has it
    case run(String)                         // run_5611: its channel, at the post that started it
    case ext(String)                         // youtube: the extensions manager, on its page
    case pane(String)                        // pane_7: an open panel on a device; its machine
    case call(String)                        // call_5: this device's call view, else its card in its channel
    case job(String)                         // job_9: its machine
    case approval(String)                    // apr_4: its card (ApprovalSheet)
    case needs(String)                       // workflows/canary/draft: Needs you
    case terminal(String)                    // term_42: the terminal where this app opened it
    case secret(String)                      // by its name (github-token): the vault
}

/// What the iPad's sidebar has picked: the list in its middle column (SplitView.swift), Today, Projects or the Board.
/// Needs you, Inbox, Machines, Extensions, Pinned and Workflows open as tiles instead (James, channel 5179
/// [12954]: openTile; FLOW-6).
enum SidebarPick: Hashable {
    case today, projects, board
    /// the threads you follow, from Home's row (MB-972)
    case threads

    /// the iPhone's tab for it
    var tab: Tab {
        switch self {
        case .today: .today
        case .projects: .projects
        case .board: .board
        case .threads: .threads
        }
    }

    /// the row for a tab; nil for the lists that open as tiles
    init?(_ tab: Tab) {
        switch tab {
        case .today: self = .today
        case .projects: self = .projects
        case .board: self = .board
        case .threads: self = .threads
        case .needsYou, .inbox, .extensions, .mac, .pinned, .workflows, .you: return nil
        }
    }
}

extension Tab: Identifiable {
    var id: String { rawValue }

    /// its name in the tab bar, the iPad's sidebar and the Board's pill
    var name: String {
        switch self {
        case .today: "Today"
        case .needsYou: "Needs you"
        case .extensions: "Extensions"
        case .board: "Home"
        case .inbox: "Inbox"
        case .projects: "Projects"
        case .mac: "Machines"
        case .workflows: "Workflows"
        case .pinned: "Pinned"
        case .threads: "Threads"
        case .you: "You"
        }
    }

    var symbol: String {
        switch self {
        case .today: "sun.horizon.fill"
        case .needsYou: "hand.point.up.left.fill"
        case .extensions: "puzzlepiece.extension.fill"
        case .board: "bubble.left.and.bubble.right.fill"
        case .inbox: "tray.fill"
        case .projects: "rectangle.split.3x1.fill"
        case .mac: "desktopcomputer"
        case .workflows: "arrow.triangle.branch"
        case .pinned: "pin.fill"
        case .threads: "text.bubble.fill"
        case .you: "person.crop.circle.fill"
        }
    }

    /// the tab for a sidebar item; nil for one the iPad and iPhone haven't (Telemetry)
    init?(_ item: SidebarLayout.Item) {
        switch item {
        case .today: self = .today
        case .needsYou: self = .needsYou
        case .inbox: self = .inbox
        case .extensions: self = .extensions
        case .board: self = .board
        case .projects: self = .projects
        case .machines: self = .mac
        case .workflows: self = .workflows
        case .pinned: self = .pinned
        case .usage: return nil
        }
    }
}

extension SidebarLayout {
    /// The iPad's sidebar and the iPhone's tabs, in your order (James, channel 9921 [12929]): what's shown, less what
    /// they haven't (Telemetry); with nothing left, Today alone.
    var touchItems: [Item] {
        let items = shown.filter { Tab($0) != nil }
        return items.isEmpty ? [.today] : items
    }

    /// The iPhone's tabs: past five, iOS's More holds the rest.
    var tabs: [Tab] { touchItems.compactMap(Tab.init) }
}

/// The app coming back to the front (iOS and the Mac): what a page that shows things that change elsewhere reads
/// again on (GitHub's accounts, the extensions manager).
enum AppActivity {
    static let becameActive = UIApplication.didBecomeActiveNotification
}

@MainActor
@Observable
final class AppModel {
    private(set) var api: API? {
        didSet { calls.api = callsAPI }
    }
    var deviceName: String = UserDefaults.standard.string(forKey: "deviceName") ?? "iphone"

    var tab: Tab = .today
    var paths: [Tab: [Route]] = AppModel.noPaths
    static let noPaths: [Tab: [Route]] = [.today: [], .needsYou: [], .extensions: [], .board: [], .inbox: [], .projects: [], .mac: [],
                                          .workflows: []]

    // The iPad's columns (SplitView.swift), the Mac's way: while they show, open() goes to them,
    // not to a tab. The right-hand column shows `detailRoot` (a channel, or a folder from Machines)
    // with `detailPath` (files, profiles) opened on top of it.
    var columns = false
    /// The columns came from the phone's tabs as the window widened (an iPhone Duo unfolding): SplitView takes it once
    /// (BookGuard, MB-1174)
    var unfolded = false
    var sidebarPick: SidebarPick? = .today
    /// On the iPhone, a list that isn't one of your tabs, opened by a ring, a link or a key: in a sheet over the tabs,
    /// with its own stack (paths[its tab]), until Done (loupe, channel 9921 [12943]; the Mac opens those too)
    var listSheet: Tab?
    /// On the iPad, a list opened as a tile (Needs you, Inbox, Machines, Extensions), brought forward where one shows it
    /// (James, channel 5179 [12954]); TouchTiles.connect sets it
    @ObservationIgnored var openTile: ((Tab) -> Void)?
    /// the extensions manager on an extension's page (`publisher/id`), as a tile or in the iPhone's stack (MB-660)
    @ObservationIgnored var openExtension: ((String) -> Void)?
    /// On the iPad, a project or the Roadmap picked in Projects, in a tile as a channel goes (James, channel 2141 [15646],
    /// [16126]); TouchTiles.connect sets it
    @ObservationIgnored var showBoard: ((PanelContent) -> Void)?
    /// The thread open in the focused pane, beside its channel or in a pane of its own; TouchTiles.connect sets it. A fold
    /// to the iPhone's tabs (iPhone Duo closed) puts it on top of its channel, so you're still in it (MB-1164).
    @ObservationIgnored var paneThread: (() -> ThreadRef?)?
    /// On the iPhone, the stack of the pane in front of the tabs while one is (nil while a tab's in front): a link
    /// followed there opens in it, not on the tab hidden behind it (MB-1165); TouchTiles.connect sets it
    @ObservationIgnored var frontPanePath: (() -> Binding<[Route]>?)?
    /// On the iPhone, takes the panes in front down, as tapping a tab does: a link that opens on another tab shows that
    /// tab (MB-1165); TouchTiles.connect sets it
    @ObservationIgnored var hideFrontPanes: (() -> Void)?
    /// your tabs, in your order: the iPhone's own (app.phone.tabs), an iPad's as its sidebar (app.sidebar.items)
    var tabs: [Tab] { UIDevice.current.userInterfaceIdiom == .pad ? sidebarLayout.tabs : PhoneTabs(config).tabs }

    /// a tab's count, and its row's in the iPad's sidebar
    func badge(_ tab: Tab) -> Int {
        switch tab {
        case .needsYou: needsYou
        case .board: boardBadge + (columns || tabs.contains(.needsYou) ? 0 : needsYou)    // Needs you is a row there
        case .inbox: inboxUnread
        case .mac: machinesBadge
        case .today: todayWaiting
        case .extensions, .projects, .workflows, .pinned: 0
        case .threads: followed.unread(self)
        case .you: PhoneTabs.places(tabs).map(badge).reduce(0, +)
        }
    }
    var detailRoot: Route?
    var detailPath: [Route] = []

    // the board
    var me: Member? {
        didSet { if me?.id != oldValue?.id { calls.me = me.map { "mem_\($0.id)" } } }
    }
    /// your channels and DMs (those you're in), the open ones; events keep them current
    var channels: [Channel] = []
    /// your groups, in your order: a channel of yours in none of them is in the plain list
    var groups: [ChannelGroup] = []
    var members: [Member] = []
    @ObservationIgnored private var membersLoaded = Date.distantPast
    /// you, as core said this launch (`me` may be this device's copy from the last one)
    @ObservationIgnored private var meLoaded = false
    /// the channels, members and you as last kept on this device (DiskCache.board)
    @ObservationIgnored private var keptBoard: KeptBoard?
    /// this launch's GET …/launch, asked or answered (launchAnswer), and the day it was asked for
    @ObservationIgnored private var launching: Task<API.Launch?, Never>?
    @ObservationIgnored private(set) var launchDay: Double?
    var inboxUnread = 0
    /// what's waiting on you, for the badge: open decisions and questions, and records (core counts posts only)
    var needsYou = 0
    /// Needs you's records (docs/dev/needs-you.md, MB-417): a program blocked in one of your shells, an agent's
    /// session waiting for permission, a failed or done build. From GET …/needs-you/records when the events start,
    /// then each needs_you.changed's `needs_records`; never asked on a timer
    var needsRecords: [NeedRecord] = [] {
        didSet { if !restoring { disk?.save(needsRecords: needsRecords) } }
    }
    /// Needs-you items marked complete or dismissed here whose call hasn't gone yet, or is on its way (MB-616,
    /// Support/NeedsActions.swift): off every list and the badge at once, back with Undo or if core doesn't take it
    var needsPending: [NeedsPending] = []
    /// Threads, threads and channels marked read here whose call hasn't gone yet, or is on its way (MB-623,
    /// Support/ChannelMenu.swift): read on every list and off the badges at once, back with Undo or if core doesn't take it
    var readPending: [ReadPending] = []
    /// when each thread and channel was marked read here and core took it: its rows show read until a post after then
    /// (core's list may not have it yet)
    var channelsRead: [Int: Double] = [:]
    /// core answered a record's dismiss as a route it hasn't got (one before release 45): a blocked or failed record
    /// can't be dismissed yet, and its menu says so
    var recordDismissMissing = false
    /// how long Undo is offered before the call goes (tests shorten it)
    @ObservationIgnored var needsUndoFor: Duration = .seconds(5)
    /// your pinned posts and threads, and what's pinned or unpinned since each was drawn (MB-624, Support/PostPins.swift)
    let pins = PinStore()
    /// channels archived or unarchived since each list and channel loaded (MB-638, Support/ChannelArchive.swift)
    let archives = ChannelArchives()
    /// the calls in channels, and this device's (VOICE-16, Support/Calls.swift)
    let calls = CallStore()
    /// Commands on your machines asking to act as you (Support/Approvals.swift): those pending from GET …/approvals,
    /// then each approval.created and approval.updated. An owner's only
    var approvals: [Approval] = []
    /// the approvals this device approved or denied, whose cards stay (with the calls that ran) until dismissed
    var approvalsDecidedHere: Set<String> = []
    /// the next time an open approval runs out, when its card and the badge go
    @ObservationIgnored var approvalsExpiry: Task<Void, Never>?
    /// approvals being approved or denied now: a second press (another card of it, a key) waits for the first
    @ObservationIgnored var approvalsDeciding: Set<String> = []
    /// Return or ⌫ on the Mac for the approval whose card has the keys
    var approvalPress: ApprovalPress?
    /// why the last board refresh failed (offline or not), until one works
    var boardError: LoadFailure?

    // live updates (API v1's events)
    /// goes up with every page of events: lists across channels (inbox, Needs you) reload on it
    var boardRev = 0
    /// goes up with the events that can change your inbox (its count moved, a read, a post gone, a
    /// decision or question changed): the Inbox reloads on these only
    var inboxRev = 0
    var liveUpdates = false
    /// each channel's files in order, for swiping between them (kept from the channel's own view)
    var channelMedia: [Int: [ChannelMedia]] = [:]
    /// replies on their way to the board, or that didn't get there, by channel (Outbox.swift)
    var outbox: [Int: [OutgoingPost]] = [:]
    // What each screen showed last (ScreenCache.swift): it opens with that at once, under 100 ms,
    // and refreshes underneath. Not observed: a refresh mustn't redraw every screen.
    @ObservationIgnored var channelCache: [Int: ChannelDetail] = [:]
    @ObservationIgnored var channelCacheOrder: [Int] = []
    /// channels in the cache because they were fetched ahead, not yet opened (openingFrom)
    @ObservationIgnored var prefetchedChannels: Set<Int> = []
    /// how the last channel read from disk went (DiskCache.timedChannel), for its open's line
    @ObservationIgnored var diskRead = ""
    /// threads as they were last shown, the newest `heldThreadsLimit` (ThreadCopies.swift, MB-1125)
    @ObservationIgnored var heldThreads: [Int: KeptThread] = [:]
    @ObservationIgnored var heldThreadOrder: [Int] = []
    /// threads read ahead (ScreenCache.swift's warming, MB-1125): those waiting, A (inbox, Needs you) before B (a reply in
    /// a channel you had on screen), when each read of the last hour started, one on its way, and those read and not opened
    @ObservationIgnored var warmLine: [WarmThread] = []
    @ObservationIgnored var warmReads: [Date] = []
    @ObservationIgnored var warming = false
    @ObservationIgnored var warmWaits = false
    @ObservationIgnored var warmedRoots: Set<Int> = []
    /// when each channel was last on screen, for B
    @ObservationIgnored var channelShownAt: [Int: Date] = [:]
    /// core's commands as the "/" menu last had them: which are private (PrivateCommands)
    @ObservationIgnored var boardCommands: [BoardCommand] = []
    /// the "/" menu as last asked, and when: a reply box opening uses it rather than asking again (MB-311)
    @ObservationIgnored var commandMenu: [BoardCommand]?
    @ObservationIgnored var commandMenuAt = Date.distantPast
    // kept on this device too (DiskCache, MB-201), so a relaunch opens on them
    @ObservationIgnored var inboxCache: InboxPage? {
        didSet { if !restoring, let inboxCache { disk?.save(inbox: inboxCache) } }
    }
    @ObservationIgnored var needsYouCache: [NeedsYouItem]? {
        didSet {
            if !restoring, let needsYouCache { disk?.save(needsYou: needsYouCache) }
            let posts = shownNeeds(needsYouCache ?? []).count
            if posts != needsPosts { needsPosts = posts }
        }
    }
    /// how many posts are waiting on you (needsYouCache's, which views don't watch), for Today's badge
    private(set) var needsPosts = 0
    /// Asked of you (MB-849): agents' questions and requests that @mention you, and posts that name you, oldest first,
    /// from GET …/asked, the launch and each needs_you.changed. The top of the Inbox's For you, in orange; lower than
    /// Needs you, so never on its badge. Nil until it's known.
    private(set) var asked: [NeedsYouItem]?
    /// set to show the Inbox's For you at Asked of you (Today's Asked ring): the Inbox goes there, then sets it back
    var showAsked = false
    /// Today's badge (MB-575; James, channel 649 [17188]): what's in its Waiting on you, while Today shows that section.
    /// Core makes that section (its first three cards) and the Needs you ring from the list GET …/needs-you answers and
    /// needs_you.changed brings (docs/dev/today.md), so this is that list's count, the ring's number, moving with the event.
    var todayWaiting: Int { (config ?? AppConfig()).todaySections.contains("needs_you") ? needsPosts : 0 }
    @ObservationIgnored private var restoring = false
    /// the version of each record seen here (dismissed), so an answer or event core made before it had the seen
    /// doesn't bring it back
    @ObservationIgnored private var recordsSeen: [String: Int] = [:]
    /// the version of each record dismissed here (MB-616), the same way: any state, until a newer version
    @ObservationIgnored private var recordsDismissed: [String: Int] = [:]
    /// the posts marked complete or dismissed here and taken by core: left out of the lists screens keep a copy of,
    /// and of a list core sent before it had them (for this board)
    @ObservationIgnored private var postsDone: Set<Int> = []
    /// the records as core last sent them, before those seen here are left out: what a seen core didn't take goes
    /// back to (needsRecords is these, less the seen)
    @ObservationIgnored private var coreRecords: [NeedRecord] = []
    /// how many times core has sent the records (a GET's answer, a needs_you.changed): a GET asked before the last
    /// of them is older than it
    @ObservationIgnored private var recordSnapshots = 0
    /// goes up with each board signed in to, moved to, or none: what's on its way from the one before (a page of
    /// events, a GET, a seen's answer) is nothing to this one
    @ObservationIgnored private(set) var boardGeneration = 0
    /// the records were asked for since the events started following on from their cursor (or since a sign-in)
    @ObservationIgnored private var recordsAsked = false
    @ObservationIgnored var prefetching: Set<Int> = []
    @ObservationIgnored var prefetchLine: [(id: Int, lastPostAt: Double?)] = []
    @ObservationIgnored var prefetchTried: Set<Int> = []
    /// a reload of the badges asked for by events, a moment after the last of a burst
    @ObservationIgnored private var boardReload: Task<Void, Never>?
    @ObservationIgnored private var boardReloadedAt = Date.distantPast
    /// Needs you's refresh waiting for a burst to pass, when it was last asked, and whether the inbox's
    /// count moved since its list was fetched ahead (needsYouSoon)
    @ObservationIgnored private var needsYouReload: Task<Void, Never>?
    @ObservationIgnored private var needsYouAt = Date.distantPast
    @ObservationIgnored private var inboxMoved = false
    @ObservationIgnored private var inboxAheadAt = Date.distantPast
    /// the board refresh going on, and the one waiting to follow it (refreshBoard)
    @ObservationIgnored private var boardRunning: Task<Void, Never>?
    @ObservationIgnored private var boardNext: Task<Void, Never>?
    /// the runs and machine keys the machines' health was last worked out from: run events move the runs
    @ObservationIgnored private var healthRuns: [AgentRun] = []
    @ObservationIgnored private var healthKeys: [MachineKey] = []
    /// who approved each machine's key, by machine (MB-782: who may change its settings)
    var machineApprovers: [String: String] = [:]
    /// core sends Needs you itself (needs_you.changed, and its count with each post's): it isn't asked for
    @ObservationIgnored private(set) var needsYouInEvents = false

    /// "Moved to delta.pointman.network" after following the board to its new address.
    var notice: String?
    /// a board on your Wi-Fi claimed, waiting for the Mac's Allow (Pairing.swift, MB-1012)
    var allowing: Allowing?
    /// a pairing link with another key for a board paired already: asked before anything is sent to it (NewKeyView)
    var newKey: PairingLink?
    /// a pairing step on the board's own screen (NearbyView)
    var nearby: Bool { allowing != nil || newKey != nil }
    /// this board's address answered with another key than the one it was paired with: requests stop until it's paired again
    var keyChanged: String?
    /// why a sign-in link didn't open or finish here (MB-820, MB-832): shown with one Close
    var signInRefusal: String?
    /// each thread's root's poster, by root, as the thread loaded it: its name before its channel has loaded
    var threadRoots: [Int: String] = [:]
    /// the newest agent.updated's agent, as core has it now: an open profile takes it (its voice picked on another device)
    var agentUpdated: BoardV1.Agent?
    /// the last `job.updated` (a count with it, so the same job twice still shows): a Keep awake page waiting on its change reads that job
    struct JobTick: Equatable { var id: Int; var count: Int }
    var jobTick: JobTick?
    /// The terminal open now (Support/Terminals.swift): one at a time, in a sheet on the iPhone and
    /// iPad, a pane on the Mac. It stays open with the sheet put away, under a live banner.
    var terminal: TerminalSession?
    /// every terminal open here: on the Mac each Terminal panel has its own, and `terminal` is the newest
    /// (James, 4841 [4843]: as many as you like). The phones have one, in its sheet.
    var terminals: [TerminalSession] = []
    var terminalShown = false
    /// every pane open here, on one stream (Panes/PaneHub.swift); made for the board signed in to
    @ObservationIgnored var paneHubFor: (token: String, hub: PaneHub)?
    /// your layout as core has it last (Panes/PaneLayout.swift): read at launch, saved, and moved on by
    /// layout.updated when another of your apps or an agent changes it
    var paneLayout: PaneLayout?
    /// your devices and whether each is in (Support/TrustedDevices.swift, N3): nil until read
    var myDevices: [MyDevice]?
    /// your settings as core has them last (Support/AppConfig.swift): nil until read, or kept on this device
    /// from the last launch, so the first frame has them. Your keys follow them.
    var config: AppConfig? {
        didSet {
            Keys.shared.adopt(config)
            if !restoring, let config { disk?.save(config: config) }
        }
    }
    @ObservationIgnored var configAskedAt: Date?
    /// a machine key the person is checking before anything is sealed to it (Support/TerminalSigning.swift)
    var keyCheck: MachineKeyCheck?
    /// a device a push asked to let in ("Let James's iPad in?"; Support/TrustedDevices.swift, LetInSheet)
    var letInAsked: LetInAsked?
    /// the approval a push opened (ApprovalSheet)
    var approvalAsked: ApprovalAsked?
    /// a board Archive… was asked on: its confirm shows (Panes/ProjectPane.swift, MB-537)
    var archiveAsked: ArchiveAsk?
    /// a task Duplicate of… or Delete… was asked on: its picker or its confirm shows (Support/Projects.swift, MB-576)
    var taskAsked: TaskAsk?
    /// Link to Task… asked on a post (Support/LinkTask.swift): its picker shows while this is set
    var linkAsked: LinkTaskAsk?
    /// a pointman://workspace/<name> link to sign in to (the console's Open; openWorkspace(_:), SignInViews.swift)
    var workspaceLink: WorkspaceLink?
    private var following: URL?

    var status: ServerStatus?
    var statusError: LoadFailure?
    /// agents that arrived in the last few days, for Machines (MB-58, NewAgentsSection)
    var newAgents: [TelemetryEvent] = []
    @ObservationIgnored private var newAgentsAt = Date.distantPast
    var lastStatusAt: Date?
    /// what's wrong with the machines (Support/MachineHealth.swift), and when you last looked at them
    var machineProblems: [MachineProblem] = []
    /// core's list of nodes (API v1), with this Mac's own node as it says itself (`localNode`)
    var nodes: [NodeInfo]?
    /// this Mac's node over its local API, with no core in the path (MB-730); the Mac sets it, nil elsewhere and while
    /// the app isn't attached. Its row in `nodes` follows it at once.
    var localNode: LocalNodeFacts? {
        didSet {
            guard oldValue != localNode else { return }
            let merged = nodes.with(local: localNode)
            if merged != nodes { nodes = merged }
            if var s = status, s.nodes != nil {
                s.nodes = s.nodes.with(local: localNode)
                status = s
            }
        }
    }
    /// the workspace's extensions, its MCP servers among them (Settings › Extensions, each agent's page), nil until
    /// something shows them; `extension.updated` reads them again
    var extensions: [BoardV1.Extension]?
    /// why they couldn't be read: offline, or a core from before API v1 (a 404)
    var extensionsFailure: BoardV1.Failure?
    /// its MCP servers (extensions of kind `mcp`), by name
    var mcpServers: [McpServer] {
        (extensions ?? []).compactMap(McpServer.init).sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
    }
    /// what the machines' extensions need a person to fill in (`/rota add`, Add in Machines)
    var extensionForms: [ExtensionForm] { ExtensionForms.all(nodes ?? []) }
    /// what GitHub links in posts are now, for their pills (Support/GitHub.swift)
    let gitHubLinks = GitHubLinkStates()
    /// projects and their boards (Support/Projects.swift)
    let projects = ProjectsModel()
    /// every project in the workspace, core's own and those an extension serves (Panes/ProjectPane.swift)
    let connectedProjects = ConnectedProjects()
    /// what each machine runs and what needs updating or signing in (Support/MachineParts.swift)
    let upkeep = UpkeepModel()
    /// others' new posts as they arrive on API v1's events, by channel (Support/LivePosts.swift)
    var arrived: [Int: [Message]] = [:]
    /// threads as events say (docs/dev/replies.md, Support/Replies.swift), by root: each root's line as
    /// `side.updated` last said, others' new posts in it as they arrive, and the cursor of a post in it the
    /// events couldn't draw whole (files): its open thread reloads
    var threads: [Int: ThreadInfo] = [:]
    var threadArrived: [Int: [Message]] = [:]
    var threadRevs: [Int: String] = [:]
    /// the threads you follow (GET …/follows), once asked for; `follow.updated` keeps them current
    var follows: [ThreadFollow]?
    /// what else is known of them: the list kept on this device, each one's replies (MB-972)
    let followed = FollowedThreads()
    /// files added to a draft, by its place, while you're elsewhere (Support/Drafts.swift, MB-179)
    @ObservationIgnored var draftFiles: [String: [PendingUpload]] = [:]
    /// agents' forms opened here, by their posts, with what's typed in them (Support/AskedForm.swift, MB-935)
    var askedForms: [Int: AskedDraft] = [:]
    /// what's going on in a channel as `channel.status` events say, by channel (Support/ChannelStatus.swift)
    var channelStatus: [Int: [StatusLine]] = [:]
    /// who's in a channel as `channel.present` events say, by channel
    var channelPresent: [Int: [Presence]] = [:]
    /// what events changed in a channel's posts, by channel, for the open channel to follow without
    /// reloading all of it (MB-200; patchbay, channel 1018 [3055]; Support/ChannelPages.swift): the cursor
    /// of its latest new post (it then asks only for the posts after its newest), posts as edits and
    /// reactions left them, posts deleted, and the cursor of its agents' latest run change
    var channelRevs: [Int: String] = [:]
    var edited: [Int: [Message]] = [:]
    var removed: [Int: Set<Int>] = [:]
    var runRevs: [Int: String] = [:]
    /// Each channel's runs as their events last said (run.updated carries the run): the open channel keeps
    /// its agents at work from these (LiveRuns) rather than asking core after each, which was 5-7 requests
    /// a minute while agents worked in it (sprint, channel 6216). runRevs moves only when an event comes
    /// without its run (an older core), and the channel asks as before.
    var liveRuns: [Int: [AgentRun]] = [:]
    /// The same, for every run in the workspace (a channel's or not): Today's agents at work move with
    /// them rather than every 30 s.
    var liveRunsAll: [AgentRun] = []
    /// goes up when Needs you's list changes (keepNeedsYou), for the screens that show it
    var needsYouRev = 0
    /// Today's page, kept on this device, and what you've done on it that core hasn't answered yet
    /// (Today/TodayStore.swift): `today.updated` moves it
    let todayStore = TodayStore()
    /// how many times events fell too far behind to follow: open screens load again
    var gaps = 0
    @ObservationIgnored private var eventCursor: String?
    /// the app is in the background (or the Mac asleep): events aren't followed until it's back
    @ObservationIgnored private(set) var away = false
    /// each visit to a channel or a task, for search's ranking (Support/Engagements.swift; channel 9495)
    @ObservationIgnored let engagements = Engagements()
    @ObservationIgnored private var backAgain: [CheckedContinuation<Void, Never>] = []

    /// your role in it: owner | admin | member | guest
    @ObservationIgnored private(set) var workspaceRole: String?
    /// its name: the iPad's sidebar title
    private(set) var workspaceName: String?

    @ObservationIgnored private var docsAskedAt: Date?

    /// Extensions' link rules for their pills (ExtensionLinks); posts draw again when they change.
    private(set) var linkRules: [ExtensionLinks.Rule] = ExtensionLinks.rules
    @ObservationIgnored private var linksAskedAt: Date?

    @ObservationIgnored private var projectsAskedAt: Date?

    /// The workspace's projects every 10 minutes, so their task refs in posts are links (TaskRefs)
    /// where nothing else has loaded them (the iPhone, away from its Projects tab).
    func refreshProjectKeys() async {
        guard let api else { return }
        if let asked = projectsAskedAt, Date().timeIntervalSince(asked) < 600 { return }
        projectsAskedAt = Date()
        guard let ws = try? await workspaceID(BoardV1(api)) else { return }
        await projects.loadProjects(api, ws: ws)
    }

    /// The rules of the extensions the workspace runs, from the extensions list every 10 minutes.
    func refreshExtensionLinks() async {
        guard let api else { return }
        if let asked = linksAskedAt, Date().timeIntervalSince(asked) < 600 { return }
        linksAskedAt = Date()
        let v1 = BoardV1(api)
        guard let ws = try? await workspaceID(v1), let list = try? await v1.extensions(in: ws) else { return }
        learn(extensions: list)
    }

    /// What the workspace's extensions offer: the panes their links open, their link rules.
    private func learn(extensions list: [BoardV1.Extension]) {
        ExtensionPanes.learn(from: list)                 // which pane opens on each extension's links
        let rules = ExtensionLinks.rules(from: list)
        if rules != linkRules {
            ExtensionLinks.learn(rules)
            linkRules = rules
        }
    }

    @ObservationIgnored private var extensionsRefresh: Task<Void, Never>?
    @ObservationIgnored private var extensionsStale = false

    /// extension.updated: the list is read again once for any number of events that arrive before and while it's
    /// read (a node moving ten extensions sent ten events, and the app ten reads of the same list at 4 s each,
    /// 68 in 70 minutes; MB-713).
    private func refreshExtensionsOnEvent() {
        if extensionsRefresh != nil { extensionsStale = true; return }
        extensionsRefresh = Task {
            repeat {
                extensionsStale = false
                await refreshExtensions()
            } while extensionsStale
            extensionsRefresh = nil
        }
    }

    /// The workspace's extensions as core has them now, MCP servers among them.
    func refreshExtensions() async {
        guard let api else { return }
        let v1 = BoardV1(api)
        do {
            guard let ws = try await workspaceID(v1) else { return }
            let list = try await v1.extensions(in: ws)
            if list != extensions { extensions = list }
            extensionsFailure = nil
            learn(extensions: list)
        } catch let e as BoardV1.Failure {
            extensionsFailure = e
        } catch {
            extensionsFailure = BoardV1.Failure(status: 0, code: "offline", message: LoadFailure(error).message)
        }
    }

    /// Which of our docs have pages, and where (GET /v1/workspaces/{ws}/docs), for Docs.page(for:):
    /// asked every 10 minutes; a core without it leaves the pages published by hand.
    func refreshDocs() async {
        guard let api else { return }
        if let asked = docsAskedAt, Date().timeIntervalSince(asked) < 600 { return }
        docsAskedAt = Date()
        let v1 = BoardV1(api)
        guard let ws = try? await workspaceID(v1), let docs = try? await v1.docs(in: ws), !docs.isEmpty else { return }
        Docs.learn(docs.map { (source: $0.source, page: $0.pageUrl) })
    }

    /// This app's workspace on API v1 (asked of core once per token: BoardV1.workspace), with your role in it.
    /// told once with the workspace's id, and again if it changes (the Mac attaches to its node with it, MB-730)
    @ObservationIgnored var workspaceHeard: ((String) -> Void)?
    @ObservationIgnored private(set) var heardWorkspace: String?
    /// told when the app signs out, so the Mac drops its session with its node
    @ObservationIgnored var workspaceLeft: (() -> Void)?

    func workspaceID(_ v1: BoardV1) async throws -> String? {
        let w = try await v1.workspace()
        workspaceRole = w.role
        if workspaceName != w.name { workspaceName = w.name }
        if heardWorkspace != w.id {
            heardWorkspace = w.id
            workspaceHeard?(w.id)
        }
        return w.id
    }

    /// Owners and admins change how agents run.
    var canEditAgents: Bool { ["owner", "admin"].contains(workspaceRole ?? "") }
    /// each machine with its nodes (Support/Nodes.swift)
    var machines: [MachineNodes] { Nodes.machines(status: status, nodes: nodes) }
    var machinesSeenAt = UserDefaults.standard.double(forKey: "machinesSeenAt")
    /// red on the Machines tab: what's wrong now, and runs that failed since you last looked
    var machinesBadge: Int { MachineHealth.badge(machineProblems, seenAt: machinesSeenAt) }

    func sawMachines() {
        machinesSeenAt = Date().timeIntervalSince1970
        UserDefaults.standard.set(machinesSeenAt, forKey: "machinesSeenAt")
    }

    init() {
        engagements.api = { [weak self] in self?.api }
        NotificationCenter.default.addObserver(forName: .boardMoved, object: nil, queue: .main) { [weak self] note in
            guard let url = note.userInfo?["url"] as? URL else { return }
            Task { @MainActor in await self?.follow(to: url) }
        }
        NotificationCenter.default.addObserver(forName: .boardKeyChanged, object: nil, queue: .main) { [weak self] note in
            guard let host = note.userInfo?["host"] as? String else { return }
            Task { @MainActor in
                if let self, self.api?.baseURL.host(percentEncoded: false)?.lowercased() == host.lowercased() { self.keyChanged = host }
            }
        }
        // The Keychain is read off the main thread (MB-739), from now, not once the main actor gets to it: on 31 Oct the
        // reads hadn't started 10 s into a launch whose window was stuck (MB-738), and Settings asked first, so it got nil
        // for the account and read who signed this build on the main thread. `loadKeychain` sets the board when they're
        // done, and the window shows nothing until then. Tests and unpaired launches have nothing to wait for, unless the app
        // signs in to Pointman accounts: Settings › Account asks for yours, and a board given at launch (UI tests) opened it
        // before it was read, a cold read on the main thread (MB-1172).
        if PairedBoard.usable, UserDefaults.standard.url(forKey: "serverURL") != nil || AccountsConfig.current != nil {
            let reads = Task.detached(priority: .userInitiated) { await Self.readKeychain() }
            Task { await loadKeychain(after: reads) }
        } else {
            keychainLoaded = true
        }
        #if DEBUG
        // simulator runs: -DailiesServer http://localhost:8787 -DailiesToken dl_...
        let args = UserDefaults.standard
        if let server = args.string(forKey: "DailiesServer"), let url = URL(string: server),
           let token = args.string(forKey: "DailiesToken") {
            api = API(baseURL: url, token: token)
        }
        if let t = args.string(forKey: "DailiesTab"), let tab = Tab(rawValue: t) { self.tab = tab }
        if args.integer(forKey: "DailiesAsset") > 0 {
            paths[tab, default: []].append(.asset(args.integer(forKey: "DailiesAsset")))
        }
        if args.integer(forKey: "DailiesChannel") > 0 {
            paths[tab, default: []].append(.channel(args.integer(forKey: "DailiesChannel")))
        }
        #endif
        // The iPad opens on its columns, as it nearly always shows them: its first frame built the iPhone's tabs,
        // then the columns over them once MainTabs saw the size (~200 ms of its launch; iolaunch, channel 7376).
        // A window too narrow for them turns them off again (MainTabs.wantsColumns).
        if UIDevice.current.userInterfaceIdiom == .pad { useColumns(true) }
        calls.api = callsAPI                             // the observer above isn't called in init
        restoreFromDisk()
    }

    /// core's CallService on this board, for CallStore
    private var callsAPI: CallsAPI? { api.map { BoardCalls(v1: BoardV1($0), api: $0) } }

    /// A model on one board, without pairing (tests and benchmarks): the only way tests reach a board.
    convenience init(api: API) {
        self.init()
        self.api = api
    }

    /// This board's cache on this device (MB-201).
    var disk: DiskCache? { DiskCache(api: api) }

    /// What this device kept of the inbox, Needs you and your channels, back at once after a
    /// relaunch; channels come back one by one as they're opened (cachedChannel).
    func restoreFromDisk() {
        guard let disk else { return }
        restoring = true
        defer { restoring = false }
        if inboxCache == nil { disk.inbox { [weak self] in self?.restore(inbox: $0) } }
        if needsYouCache == nil { needsYouCache = disk.needsYou() }
        if needsRecords.isEmpty, let kept = disk.needsRecords() {
            coreRecords = kept
            needsRecords = kept.filter(\.isShown)      // as showRecords leaves them (MB-1159)
        }
        if config == nil { config = disk.config() }
        if channels.isEmpty, let kept = disk.board() {
            keptBoard = kept
            channels = kept.channels
            groups = kept.groups
            Directory.shared.learn(channels: kept.channels)
            if members.isEmpty {                         // core's list replaces them on the first refresh
                members = kept.members
                Directory.shared.learn(members: kept.members)
            }
            if me == nil { me = kept.me }
        }
    }

    /// The inbox as this device kept it, unless core's came first.
    private func restore(inbox kept: InboxPage) {
        guard inboxCache == nil else { return }
        restoring = true
        defer { restoring = false }
        inboxCache = kept
    }

    var isPaired: Bool { api != nil }

    /// The Keychain's items are read and the board, if this device has one, is set (see `loadKeychain`)
    var keychainLoaded = false

    /// At launch: reads every item the app keeps (the token, the account, the device key, the trusted machines) once,
    /// off the main thread, so a Keychain prompt waits in the background and the window never does (MB-739).
    nonisolated static func readKeychain() async {
        await Keychain.preload(["token", "pointman-account"])
        DeviceKey.preload()
        MachineTrust.preload()
    }

    /// Once `reads` (readKeychain) are done: the board, if this device has one.
    func loadKeychain(after reads: Task<Void, Never>) async {
        await reads.value
        if api == nil, let url = UserDefaults.standard.url(forKey: "serverURL"), let token = Keychain.get("token") {
            api = API(baseURL: url, token: token)
        }
        keychainLoaded = true
    }
    var agent: AgentStatus? { status?.agents.first }
    var macOnline: Bool { agent?.online ?? false }

    // MARK: pairing

    func pair(url: URL, token: String, name: String?) async throws {
        let candidate = API(baseURL: url, token: token)
        let me = try await candidate.me()
        UserDefaults.standard.set(url, forKey: "serverURL")
        Keychain.set(token, for: "token")
        deviceName = name ?? me.name
        UserDefaults.standard.set(deviceName, forKey: "deviceName")
        api = candidate
        keyChanged = nil
        meLoaded = false                                 // you, as this board has you
        launching = nil
        eventCursor = nil                                // its events from its own launch, not the last board's place
        forgetRecords()
        restoreFromDisk()
        await refreshStatus()
    }

    /// The board moved (its old address said where): carry on there with the same token, if it's accepted.
    func follow(to url: URL, quietly: Bool = false) async {
        guard let api, url != api.baseURL, following == nil else { return }
        following = url
        defer { following = nil }
        let candidate = API(baseURL: url, token: api.token)
        do {
            _ = try await candidate.me()
        } catch {
            if !quietly {
                notice = "The board moved to \(url.host ?? url.absoluteString), but it didn't accept this phone. Pair again from Settings."
            }
            return
        }
        UserDefaults.standard.set(url, forKey: "serverURL")
        self.api = candidate
        launching = nil
        forgetRecords()
        restoreFromDisk()
        notice = "Moved to \(url.host ?? url.absoluteString)"
        await refreshStatus()
        await refreshBoard()
    }

    /// If the saved server can't be reached at all (e.g. the Mac's local address from another
    /// network), try the fallback server from Info.plist with the same token, once per launch.
    private var triedFallback = false

    private var fallbackServer: URL? {
        (Bundle.main.object(forInfoDictionaryKey: "MBFallbackServer") as? String).flatMap(URL.init(string:))
    }

    /// Paired with a Mac's local address (.local) while the board lives at the fallback server:
    /// move over at launch without waiting for the local address to fail.
    func preferFallback() async {
        guard let api, api.baseURL.host?.hasSuffix(".local") == true, let url = fallbackServer,
              url != api.baseURL, !triedFallback else { return }
        triedFallback = true
        await follow(to: url, quietly: true)
    }

    func tryFallback(after error: Error) async {
        guard !triedFallback, let urlError = error as? URLError,
              [.cannotFindHost, .cannotConnectToHost, .timedOut, .dnsLookupFailed, .networkConnectionLost]
                .contains(urlError.code),
              let url = fallbackServer else { return }
        triedFallback = true
        await follow(to: url, quietly: true)
    }

    /// dailies://pair?url=...&token=...&name=...
    /// dailies://pair?url=…&code=… (Settings › Pair a device) or …&token=… (`mb pair`), else nil.
    static func parsePairing(_ link: String) -> PairingLink? {
        guard let comps = URLComponents(string: link.trimmingCharacters(in: .whitespacesAndNewlines)),
              Self.schemes.contains(comps.scheme ?? ""), comps.host == "pair" else { return nil }
        let q = Dictionary((comps.queryItems ?? []).map { ($0.name, $0.value ?? "") }, uniquingKeysWith: { first, _ in first })
        guard let s = q["url"], let url = URL(string: s) else { return nil }
        let token = q["token"].flatMap { $0.isEmpty ? nil : $0 }, code = q["code"].flatMap { $0.isEmpty ? nil : $0 }
        guard token != nil || code != nil else { return nil }
        // a board on your Wi-Fi (MB-1012): its key's pin, over https only; `kind=node` is `pointman join`'s, not an app's
        let pin = q["pin"].flatMap { $0.isEmpty ? nil : $0 }
        // and only for an address on your network, so a link can't re-key a public board
        guard q["kind"] != "node", pin == nil || (url.scheme == "https" && pin?.hasPrefix("sha256/") == true && code != nil
                                                  && PinnedTrust.isNearby(url)) else { return nil }
        return PairingLink(url: url, token: token, code: code, name: q["name"], pin: pin)
    }

    /// Channels, who's here, the inbox count and what's waiting on you; the badges come from this.
    /// The apps' timings to core for the latency bench (Timings; MB-199): due ones with each refresh,
    /// all of them as the app goes to the background.
    func flushTimings(now: Bool = false) async {
        guard !Timings.items.isEmpty, let api, let ws = try? await workspaceID(BoardV1(api)) else { return }
        await Timings.flush(api: api, ws: ws, device: deviceName, now: now)
    }

    /// The channels, their counts, the inbox and Needs you. One at a time: a call while one runs waits
    /// for the next, which starts once that one's done and covers every call meanwhile, so a burst of
    /// reasons to refresh is two requests' worth, not one per reason (MB-311).
    func refreshBoard() async {
        if let next = boardNext { return await next.value }
        if let running = boardRunning {
            let next = Task { @MainActor [weak self] in
                _ = await running.value
                guard let self else { return }
                self.boardNext = nil
                await self.runBoardRefresh()
            }
            boardNext = next
            return await next.value
        }
        await runBoardRefresh()
    }

    private func runBoardRefresh() async {
        let task = Task { @MainActor [weak self] in _ = await self?.loadBoard() }
        boardRunning = task
        await task.value
        if boardRunning == task { boardRunning = nil }   // the next may have started already
    }

    private func loadBoard() async {
        guard let api else { return }
        let asked = recordsAsk                          // the board this refresh asks, before anything is awaited
        await flushTimings()
        do {
            // all at once: from far away each request is a round trip (~0.2 s)
            // members again every minute: agents rename themselves and get pictures, and the faces
            // and "working on this" rows find them here (posts carry only their author's name). The
            // first time, before the channels: a DM is titled by the names of who it's with.
            let needMe = !meLoaded, needMembers = members.isEmpty || Date().timeIntervalSince(membersLoaded) > 60
            async let people = needMembers ? (try? await api.members()) : nil
            if members.isEmpty { learn(await people) }
            async let chans = api.channels()
            async let mine = try? api.groups()
            async let unread = api.unreadInbox()
            async let waiting = try? api.needsYou()
            async let records = Self.liveEventsOff ? (try? await api.needsRecords()) : nil
            async let who = needMe ? (try? await api.whoami())?.member : nil
            keep(channels: try await chans)
            if let g = await mine, g != groups { groups = g }
            let before = inboxUnread
            inboxUnread = try await unread
            if let n = await waiting { keepNeedsYou(n) }
            if let r = await records, isLatest(asked) { keepNeedsRecords(r) }
            prefetchLists(inboxChanged: inboxUnread != before)
            if let w = await who {
                meLoaded = true
                if w != me { me = w }
            }
            learn(await people)
            keepBoard()
            boardError = nil
        } catch {
            boardError = LoadFailure(error)
            await tryFallback(after: error)
        }
    }

    // MARK: launch

    /// Whether this app's first screen comes from GET …/launch: the iPhone and iPad (the Mac asks as it did).
    static let launches = true

    /// The first screen from core in one request (GET …/launch; channel 7376), where it was about 17: the
    /// board, Needs you, the machines, your settings, themes and layout, docs, extensions, projects, and
    /// Today's day so far. Asked once a launch: whoever asks first starts it (the tabs, Today, the events,
    /// the layout) and the others wait for the same answer, so the screens draw from this device's cache
    /// meanwhile and none of them asks for its part again. Nil if it failed (offline): what's kept here
    /// stays, under the banner, and the next ask tries again.
    func launchAnswer() async -> API.Launch? {
        guard Self.launches else { return nil }
        if let launching { return await launching.value }
        guard let api else { return nil }
        let since = Calendar.current.startOfDay(for: .now)
        let task = Task { @MainActor [weak self] () -> API.Launch? in
            do {
                let answer = try await api.launch(since: since)
                guard let self, self.api?.token == api.token else { return nil }     // signed in elsewhere meanwhile
                self.take(answer, since: since.timeIntervalSince1970)
                return answer
            } catch {
                guard let self, self.api?.token == api.token else { return nil }
                self.launching = nil
                self.boardError = LoadFailure(error)
                await self.tryFallback(after: error)
                return nil
            }
        }
        launching = task
        return await task.value
    }

    /// Each part of a launch's answer where its own refresh would have put it, so it's kept on this device
    /// for the next launch too, and the 10-minute refreshers start their wait from now.
    private func take(_ l: API.Launch, since: Double) {
        launchDay = since
        if let who = l.me {
            meLoaded = true
            if who.member != me { me = who.member }
        }
        learn(l.members)
        if let list = l.channels {
            keep(channels: list.filter { $0.archived == nil })
            boardError = nil
            Task { await loadGroups() }                  // the launch has no groups: kept ones show meanwhile
        }
        let before = inboxUnread
        if let inbox = l.inbox, inbox.unread != inboxUnread { inboxUnread = inbox.unread }
        if let n = l.needsYou { keepNeedsYou(n) }
        if let a = l.asked { keepAsked(a) }
        prefetchLists(inboxChanged: inboxUnread != before)
        keepBoard()
        if let s = l.status {
            let merged = s.nodes.with(local: localNode)
            if merged != nodes { nodes = merged }
            status = s
            statusError = nil
            lastStatusAt = Date()
            let problems = MachineHealth.problems(status: s, runs: l.runs ?? [], keys: l.machineKeys ?? [])
            if problems != machineProblems { machineProblems = problems }
        }
        if let c = l.config {
            configAskedAt = Date()
            adoptConfig(c)
        }
        if let v = l.themes, let api { Task { await ThemeRegistry.shared.told(version: v, by: api) } }
        if let layout = l.layout, layout.version > (paneLayout?.version ?? -1) { paneLayout = layout }
        if let docs = l.docs {
            docsAskedAt = Date()
            if !docs.isEmpty { Docs.learn(docs.map { (source: $0.source, page: $0.pageUrl) }) }
        }
        if let list = l.extensions {
            linksAskedAt = Date()
            learn(extensions: list)
        }
        if let list = l.projects {
            projectsAskedAt = Date()
            connectedProjects.take(list)
            TaskRefs.learn(Set(list.map(\.key)))           // their task refs in posts are links
            // the archived ones aren't in the launch's list: read them too, so a board opened by its key says so (MB-537)
            if let api { Task { await connectedProjects.loadArchived(api) } }
        }
    }

    /// Your channels as core has them now, less what's being marked read here.
    private func keep(channels list: [Channel]) {
        let list = lessReading(list)
        guard list != channels else { return }
        channels = list
        Directory.shared.learn(channels: list)
    }

    /// Your groups as core has them now.
    func loadGroups() async {
        guard let api, let g = try? await api.groups(), g != groups else { return }
        groups = g
        keepBoard()
    }

    /// The channels, groups, members and you on this device for the next launch, when they've changed.
    private func keepBoard() {
        let now = KeptBoard(channels: channels, groups: groups, members: members, me: me)
        guard now != keptBoard else { return }
        keptBoard = now
        disk?.save(board: now)
    }

    /// Everyone on the board, for the faces on posts and the @ list (and V1Models, through Directory).
    private func learn(_ people: [Member]?) {
        guard let people else { return }
        membersLoaded = Date()
        Directory.shared.learn(members: people)
        if people != members { members = people }
    }

    /// A switch to fall back to reloads alone (`defaults write … MBLiveEvents -bool NO`, or -MBLiveEvents NO): then
    /// the board's refreshes bring Needs you's records too.
    static var liveEventsOff: Bool {
        let defaults = UserDefaults.standard
        return defaults.object(forKey: "MBLiveEvents") != nil && !defaults.bool(forKey: "MBLiveEvents")
    }

    /// Follows API v1's events while the app runs: someone's new post goes to `arrived` the moment
    /// it's written, for the open thread to show; the channel it's in gets a new revision, so the
    /// screens showing it reload; and the badges reload a moment after a burst. Runs and jobs
    /// refresh the machines. Returns when this core has no events (an older one).
    func followEvents() async {
        if Self.liveEventsOff { return }
        var pause = 2.0
        while !Task.isCancelled {
            await untilBack()
            guard let api else {
                try? await Task.sleep(for: .seconds(5))
                continue
            }
            // the board this round asks: one signed in to (or moved to) while it waited makes what comes back the
            // last board's, so none of it is taken, not even its cursor
            let board = boardGeneration
            // from where the launch's answer was read, so nothing made while it was built is missed; one that
            // failed (offline) is asked again here, with the events' own pause between tries
            if eventCursor == nil, let launch = await launchAnswer() {
                guard boardGeneration == board else { continue }
                eventCursor = launch.cursor
                liveUpdates = true
            }
            // Needs you's records, once the events have a cursor: whatever changes after it comes as an event
            if eventCursor != nil, !recordsAsked {
                recordsAsked = true
                Task { await loadNeedsRecords() }
                Task { await loadApprovals() }          // and the approvals waiting on you (owners')
            }
            let v1 = BoardV1.following(api)
            do {
                guard let ws = try await workspaceID(BoardV1(api)) else { return }
                let page = try await v1.events(in: ws, after: eventCursor, wait: BoardV1.maxWait)
                guard boardGeneration == board else { continue }
                let starting = eventCursor == nil
                eventCursor = page.next ?? eventCursor
                pause = 2
                liveUpdates = true
                if starting { continue }                 // from now on
                if page.gap {                            // too far behind to catch up from events
                    gaps += 1
                    Task { await loadNeedsRecords() }           // a needs_you.changed may be in the gap
                    if asked != nil { Task { await loadAsked() } }   // its Asked of you too (MB-849)
                    Task { await loadApprovals() }              // and an approval.created
                    Task { await refreshConfig(force: true) }   // a config.updated may be in the gap
                    Task { await refreshThemes(force: true) }   // and a themes.updated
                    Task { await refreshStatus() }              // and a node.updated
                    pins.gap()                                  // and a pin.added or pin.removed
                    if pins.list != nil { Task { await loadPins() } }
                    boardRev += 1
                    reloadBoardSoon()
                    continue
                }
                apply(page.items)
                for e in page.items {
                    if e.type == "post.created", let m = e.post { filesAhead(arrived: m) }
                    guard let post = LivePosts.message(e), post.message.author?.id != me?.id else { continue }
                    Perf.mark("post \(post.message.id) arrived on events")
                    if let root = post.message.inThread {          // in a thread: there, and in the stream only if put there too
                        var thread = threadArrived[root] ?? []
                        if !thread.contains(where: { $0.id == post.message.id }) { thread.append(post.message) }
                        threadArrived[root] = Array(thread.suffix(LivePosts.keep))
                        warmReply(post.message, root: root, channel: post.channel)     // its held copy, or read ahead (B)
                        if post.message.alsoInChannel != true { continue }
                    }
                    var list = arrived[post.channel] ?? []
                    if !list.contains(where: { $0.id == post.message.id }) { list.append(post.message) }
                    arrived[post.channel] = Array(list.suffix(LivePosts.keep))
                }
            } catch let e as BoardV1.Failure where e.status == 404 {
                liveUpdates = false
                return                                   // a core without API v1
            } catch {
                // a failed request (a 429, a stalled connection) keeps live updates on while it retries:
                // turning them off made the open channel reload every 4 s and the board every 10 s, more
                // requests, more 429s (patchbay, channel 1018 [3055]). Nothing is lost meanwhile: the next
                // ask goes on from the same cursor, or core says there's a gap. A poll stopped because the
                // app went away waits for it to come back instead.
                if away { continue }
                try? await Task.sleep(for: .seconds(pause))
                pause = min(pause * 2, 60)
            }
        }
    }

    /// The app went to the background (or the Mac to sleep): its long poll stops now, rather than when
    /// the system suspends it, and no other is asked until it's back; its connection goes after a while
    /// (Wire). Nothing is lost: the events are followed on from the same cursor.
    func wentAway() {
        away = true
        engagements.wentAway()                  // what's on screen closes its visit now: the app may not come back
        Wire.shared.wentAway()
    }

    /// Back in front: a new connection if it was away long (Wire), and the events followed again.
    func cameBack() {
        Wire.shared.cameBack()
        away = false
        engagements.cameBack()
        let waiting = backAgain
        backAgain = []
        for w in waiting { w.resume() }
    }

    /// Returns once the app is in front (at once if it is): the events wait on it, and so does each screen's
    /// own refresh loop, so nothing asks core while the app is in the background (iolaunch, channel 7376:
    /// the Machines tab asked for the machines every 5 s there, 68 requests in 90 s).
    func untilBack() async {
        guard away else { return }
        await withCheckedContinuation { backAgain.append($0) }
    }

    /// What a page of events changes: the channels they happened in, the badges, the machines.
    func apply(_ events: [BoardEvent]) {
        guard !events.isEmpty else { return }
        boardRev += 1
        var projectsChanged = false
        for e in events {
            if e.type.hasPrefix("call.") {                       // call.started, call.updated, call.ended
                calls.apply(e.type, e.call)
                continue
            }
            // the channels, members, machines and Needs you as core says they are now, so none is asked
            // for on a timer (core's spec 3, panedev; ionet, channel 7376)
            if applyInPlace(e) { continue }
            if e.type == "layout.updated" {
                if var l = e.layout, l.version > (paneLayout?.version ?? -1) {
                    if l.device == nil { l.device = paneLayout?.device }    // an event's layout is this device's
                    paneLayout = l
                }
                continue
            }
            if e.type == "project.updated" {               // a project connected, made or taken away (MB-376)
                Task { await connectedProjects.load(api) }
                projectsChanged = true
                continue
            }
            if ["item.created", "item.updated"].contains(e.type), e.itemLevel == "project" {
                projectsChanged = true                       // a project renamed or moved on, as the sidebars list it
            }
            if e.type == "item.moved", let m = e.move, m.toRef != nil, let it = e.item {   // to another project, here or anywhere
                projects.transferred(it, from: m.fromRef)   // (MB-627): the old board drops it, the new one gains it
                continue
            }
            if e.type == "project.archived" || e.type == "project.restored" {   // here or anywhere (MB-537)
                Task {
                    await connectedProjects.load(api)
                    await reloadProjects()
                }
                continue
            }
            if e.type == "config.updated" {                 // your settings, changed on another device or in app.toml
                if let c = e.config { adoptConfig(c) }
                continue
            }
            if e.type == "extension.updated" {             // one added, changed, granted or removed, here or by `pointman add`
                if extensions != nil || extensionsFailure != nil { refreshExtensionsOnEvent() }
                continue
            }
            if e.type == "themes.updated" {                // your themes, changed on another device or in ~/.config/pointman/themes
                Task { await refreshThemes(force: true) }
                continue
            }
            if e.type == "pin.added" || e.type == "pin.removed" {     // one of yours, here or on another device (MB-624)
                applyPin(e)
                continue
            }
            if e.type == "today.updated" {                  // the sections it names moved: Today reads just those
                todayStore.changed(e.todaySections, self)
                continue
            }
            if e.type == "thread.updated" {                 // a thread's line: its replies now (docs/dev/replies.md)
                if let root = e.root, let s = e.thread {
                    threads[root] = s
                    followed.heard(root, s, self)
                }
                continue
            }
            if e.type == "follow.updated" {                 // one of yours followed, unfollowed, read or done
                keepFollow(e.follow, root: e.root)
                continue
            }
            if e.type == "run.updated", let run = e.run {
                var all = liveRunsAll
                all.removeAll { $0.id == run.id }
                all.append(run)
                liveRunsAll = Array(all.suffix(50))
            }
            guard let channel = e.channel else { continue }
            switch e.type {
            case "channel.status":
                let lines = e.status ?? []
                if channelStatus[channel] != lines { channelStatus[channel] = lines }
            case "channel.present":
                let here = e.present ?? []
                if channelPresent[channel] != here { channelPresent[channel] = here }
            case "channel.created", "post.created":
                // a thread's post: only that thread reloads, unless it's in the stream too
                if let root = e.post?.inThread {
                    threadRevs[root] = e.cursor
                    if e.post?.alsoInChannel != true { break }
                }
                channelRevs[channel] = e.cursor
                if let p = e.post { posted(p) }
            case "post.edited", "reaction.changed", "question.updated", "permission.updated":   // cards follow their pane, or their node
                guard var m = e.post else { break }
                if let q = e.question { m.question = q }
                if let p = e.permission { m.permission = p }
                var list = edited[channel] ?? []
                list.removeAll { $0.id == m.id }
                list.append(m)
                edited[channel] = Array(list.suffix(LivePosts.keep))
                heldChanged(channel: channel, edited: m)
            case "post.deleted":
                if let id = e.postId { removed[channel, default: []].insert(id); heldChanged(channel: channel, removed: id) }
            case "run.updated":
                if let run = e.run {
                    var list = liveRuns[channel] ?? []
                    list.removeAll { $0.id == run.id }
                    list.append(run)
                    liveRuns[channel] = Array(list.suffix(LivePosts.keep))
                } else {
                    runRevs[channel] = e.cursor
                }
            default:
                break
            }
        }
        // the sidebars' projects (MB-540: one an agent made showed only after a relaunch), once for the page
        if projectsChanged { Task { await reloadProjects() } }
        badges(from: events)
    }

    /// The workspace's projects again, now: one made, renamed, moved on or taken away (MB-540), or archived or restored
    /// (MB-537; `items?level=project` leaves the archived ones out).
    func reloadProjects() async {
        guard let api, let ws = try? await workspaceID(BoardV1(api)) else { return }
        projectsAskedAt = Date()
        await projects.loadProjects(api, ws: ws)
    }

    /// A channel made, renamed, given a topic or item, archived or brought back; you joining or leaving one; one of your
    /// groups; someone joining or changing their name, face or kind; an agent's settings (whether it wakes); a machine's node; Needs you's list.
    /// True: it was one of these, and it's done.
    private func applyInPlace(_ e: BoardEvent) -> Bool {
        switch e.type {
        case "channel.created", "channel.updated", "channel.archived", "channel.restored":
            if e.type == "channel.archived" || e.type == "channel.restored" { applyArchive(e) }   // here or anywhere (MB-638)
            guard let id = e.channel else { return true }
            guard let c = e.channelInfo else {
                if e.type == "channel.updated" { channels.removeAll { $0.id == id }; forgetKept(channel: id) }   // not one you see now
                return e.type != "channel.created"
            }
            var list = channels.filter { $0.id != id }
            if c.joined && c.archived == nil {
                let i = channels.firstIndex { $0.id == id }
                list.insert(lessReading(c), at: i ?? list.count)
            }
            if list != channels {
                channels = list
                Directory.shared.learn(channels: list)
            }
            return e.type != "channel.created"              // its first post is drawn as a new post is
        case "channel.members":                             // you joined or left one, here or on another device
            guard let id = e.channel, let who = e.member, who.id == me?.id else { return true }
            if e.joined == true {
                if !channels.contains(where: { $0.id == id }) { Task { await learnChannel(id) } }
            } else {
                channels.removeAll { $0.id == id }
                forgetKept(channel: id)                     // what this device kept of it goes with it
            }
        case "group.updated":                               // one of yours made, changed or deleted, here or on another device
            if let gone = e.groupGone {
                groups.removeAll { $0.id == gone }
            } else if let g = e.group {
                if let i = groups.firstIndex(where: { $0.id == g.id }) { groups[i] = g } else { groups.append(g) }
                Task { await loadGroups() }                 // their order, which the event doesn't say
            }
        case "member.created", "member.updated":
            if let gone = e.memberGone, gone != me?.id {        // no longer listed: an agent taken away
                learn(members.filter { $0.id != gone })
                return true
            }
            guard let member = e.member else { return true }
            var all = members
            if let i = all.firstIndex(where: { $0.id == member.id }) { all[i] = member } else { all.append(member) }
            learn(all)
            if member.id == me?.id { me = member }
        case "agent.updated":                               // whether it wakes when mentioned; an open profile's settings
            if let a = e.agent { agentUpdated = a }
            guard let a = e.agent, let i = members.firstIndex(where: { $0.handle == a.handle && !$0.isSession }) else { return true }
            let m = members[i]
            guard m.wake != a.wakes else { return true }
            var all = members
            all[i] = Member(id: m.id, handle: m.handle, name: m.name, kind: m.kind, description: m.description,
                            lastSeen: m.lastSeen, wake: a.wakes, session: m.session, avatar: m.avatar,
                            extensionId: m.extensionId, machine: m.machine, registered: m.registered)
            learn(all)
        case "node.updated":
            guard let node = e.node else { return true }
            var list = nodes ?? []
            if let i = list.firstIndex(where: { $0.id == node.id }) { list[i] = node } else { list.append(node) }
            let merged = list.with(local: localNode)
            if merged != nodes { nodes = merged }
            if var s = status {
                s.nodes = merged
                status = s
                checkMachines()
            }
        case "device.updated":                              // one of yours registered, let in or removed (N3)
            Task { await refreshDevices() }
        case "pane.controlled":                             // a Mac controlled from another device: only the Mac shows it (EXT-60)
            break
        case "approval.created", "approval.updated":        // a command asking to act as you, and each change to it
            if let a = e.approval { keepApproval(a) }
        case "needs_you.changed":
            if let records = e.needsRecords { keepNeedsRecords(records) }
            if let list = e.asked { keepAsked(list) }
            guard let list = e.needsYou else { return true }
            needsYouInEvents = true
            keepNeedsYou(list)
        case "job.updated":
            if let id = e.job?.id { jobTick = JobTick(id: id, count: (jobTick?.count ?? 0) + 1) }
            return false
        case "run.updated":                                 // the runs behind the machines' health, then on as before
            if let run = e.run {
                healthRuns.removeAll { $0.id == run.id }
                healthRuns = Array(([run] + healthRuns).prefix(30))      // as many as refreshStatus asks for
                checkMachines()
            }
            return false
        default:
            return false
        }
        return true
    }

    /// What's wrong with the machines, from what's known of them now.
    private func checkMachines() {
        guard let status else { return }
        let problems = MachineHealth.problems(status: status, runs: healthRuns, keys: healthKeys)
        if problems != machineProblems { machineProblems = problems }
    }

    /// A new post in a channel of yours: its row's newest post and time. One of your own in a channel you're not in puts
    /// you in it.
    private func posted(_ m: Message) {
        guard let i = channels.firstIndex(where: { $0.id == m.channelId }) else {
            if m.author?.id == me?.id { Task { await learnChannel(m.channelId) } }
            return
        }
        guard m.id > (channels[i].lastPostId ?? 0) else { return }
        var c = channels[i]
        c.lastPostId = m.id
        c.lastPostAt = m.createdAt
        if let who = m.author { c.lastPost = LastPost(author: who.handle, authorName: who.name, body: m.body, createdAt: m.createdAt) }
        if m.inThread == nil { c.postCount += 1 }
        channels[i] = c
    }

    /// A channel you've just come to be in, in your list as core has it.
    private func learnChannel(_ id: Int) async {
        guard let api, let c = try? await api.channel(id), c.joined, c.archived == nil else { return }
        if let i = channels.firstIndex(where: { $0.id == id }) { channels[i] = c } else { channels.append(c) }
        Directory.shared.learn(channels: channels)
    }

    /// The events that move the badges, each with `counts`; the rest (a status, faces, an edit, a
    /// reaction, a run, at-work rows, items, agents) don't.
    private static let badgeEvents: Set<String> = ["channel.created", "post.created", "post.deleted", "channel.read", "thread.read"]

    /// The badges after a page of events. A post's events carry them (`counts`: its channel's unread
    /// and mentions and your inbox, MB-311; shipwright's 8f8fb7c), and so does a read's, so the board
    /// is never asked for them; only Needs you is, at most every 15 s.
    private func badges(from events: [BoardEvent]) {
        var told = false, inbox = false
        for e in events where Self.badgeEvents.contains(e.type) {
            if e.type == "channel.read" || e.type == "thread.read" || e.type == "post.deleted" { inbox = true }    // a row's dot, or a row gone
            guard let c = e.counts else { continue }
            told = true
            if let ch = e.channel, let i = channels.firstIndex(where: { $0.id == ch }) {
                var now = channels[i]
                now.unread = c.unread
                now.mentions = c.mentions
                now = lessReading(now)                       // core's, less what's being marked read here (MB-623)
                if now.unread != channels[i].unread || now.mentions != channels[i].mentions { channels[i] = now }
            }
            if inboxUnread != c.inbox {
                inboxUnread = c.inbox
                inboxMoved = true
                inbox = true
            }
        }
        let cards = events.contains { $0.type == "question.updated" || $0.type == "permission.updated" }
        if inbox || cards { inboxRev += 1 }
        if events.contains(where: { $0.counts?.needsYou != nil }) { needsYouInEvents = true }
        if needsYouInEvents { if inboxMoved { inboxAheadSoon() } }
        else if told || cards { needsYouSoon() }
    }

    /// Needs you's count, and the inbox's list ahead when its count moved: once a burst has passed,
    /// at most every 15 s while events come.
    private func needsYouSoon() {
        guard needsYouReload == nil else { return }
        let wait = max(0.5, 15 - Date().timeIntervalSince(needsYouAt))
        needsYouReload = Task {
            try? await Task.sleep(for: .seconds(wait))
            needsYouReload = nil
            needsYouAt = Date()
            guard !Task.isCancelled, let api else { return }
            if let n = try? await api.needsYou() { keepNeedsYou(n) }
            if inboxMoved { inboxAheadSoon() }
        }
    }

    /// The inbox's list ahead, for its next open, at most once a minute: while agents post to you, every
    /// 15 s was 4 requests a minute for a screen that loads as it opens anyway.
    private func inboxAheadSoon() {
        guard Date().timeIntervalSince(inboxAheadAt) > 60 else { return }
        inboxMoved = false
        inboxAheadAt = Date()
        prefetchLists(inboxChanged: true)
    }

    /// Needs you as core sent it: its count for the badge, and the list for its screens (Today shows
    /// it when the count moves, rather than asking again: three asks at launch were one, channel 2800).
    func keepNeedsYou(_ list: [NeedsYouItem]) {
        if list != needsYouCache { needsYouCache = list; needsYouRev += 1; warmThreads() }
        countNeedsYou()
    }

    /// Asked of you as core sent it (GET …/asked, the launch, or a needs_you.changed).
    func keepAsked(_ list: [NeedsYouItem]) {
        if list != asked { asked = list }
    }

    /// Asked of you from core, once the Inbox is shown (the events keep it after that). A core before MB-849 has no
    /// such list: nothing's asked apart, so it stays empty.
    func loadAsked() async {
        guard let api else { return }
        let board = boardGeneration
        do {
            let list = try await api.asked()
            guard board == boardGeneration else { return }
            keepAsked(list)
        } catch let e as BoardV1.Failure where Self.noRoute(e) {
            guard board == boardGeneration else { return }
            keepAsked([])
        } catch {}
    }

    /// The badge: the posts waiting on you, the records, and the approvals, less those marked complete or dismissed here.
    func countNeedsYou() {
        let posts = shownNeeds(needsYouCache ?? []).count
        if posts != needsPosts { needsPosts = posts }
        let n = posts + shownNeeds(needsRecords).count + approvalsWaiting
        if n != needsYou { needsYou = n }
    }

    /// Needs you's records as core sent them (GET …/needs-you/records, or a needs_you.changed).
    func keepNeedsRecords(_ list: [NeedRecord]) {
        recordSnapshots += 1
        coreRecords = list
        showRecords()
    }

    /// What Needs you shows: core's records less the done ones seen here at that version, whose seen core may not
    /// have had when it sent them, and less those with nothing to open or say (MB-1159: no post, channel, button,
    /// workflow, agent or machine, and no title or message), which aren't counted either.
    private func showRecords() {
        let shown = coreRecords.filter {
            !($0.isDone && (recordsSeen[$0.id] ?? 0) >= $0.version) && (recordsDismissed[$0.id] ?? 0) < $0.version
                && $0.isShown
        }
        if shown != needsRecords { needsRecords = shown }
        countNeedsYou()
    }

    /// The records from core: when the events start following on from their cursor, after a gap in them, after a
    /// seen core didn't take, and when you ask (pull to refresh, ⌘R). Kept as they are if core can't be reached.
    /// An answer is dropped when core sent the records again while it was on its way (newer than it), or another
    /// board was signed in to.
    func loadNeedsRecords() async {
        guard let api else { return }
        let asked = recordsAsk
        do {
            let list = try await api.needsRecords()
            guard isLatest(asked) else { return }
            keepNeedsRecords(list)
        } catch let e as BoardV1.Failure where e.status == 404 {
            return                                                  // a core before records
        } catch {
            if boardGeneration == asked.board { recordsAsked = false }   // asked again when the events next go round
        }
    }

    /// When the records were asked for: the board, and how many times core had sent them by then.
    struct RecordsAsk { let board: Int; let snapshot: Int }

    private var recordsAsk: RecordsAsk { RecordsAsk(board: boardGeneration, snapshot: recordSnapshots) }

    /// An answer to `asked` is core's latest: the same board, and core hasn't sent the records since (an event, or
    /// a GET's answer that came first).
    private func isLatest(_ asked: RecordsAsk) -> Bool {
        asked.board == boardGeneration && asked.snapshot == recordSnapshots
    }

    /// Dismissing a done record: it goes from Needs you now, and core hears which version you were shown, so a
    /// newer one (it ran again) shows again. If core didn't take it, it shows as core last sent it: back if it's
    /// still there, not if an event took it meanwhile. Nothing at all once another board is signed in to.
    func markSeen(_ record: NeedRecord) async {
        guard let api else { return }
        let board = boardGeneration
        recordsSeen[record.id] = max(recordsSeen[record.id] ?? 0, record.version)
        showRecords()
        do {
            try await api.needsRecordSeen(record.id, version: record.version)
        } catch let e as BoardV1.Failure where e.status == 404 {
            guard boardGeneration == board else { return }
            await loadNeedsRecords()                                // gone from core already: nothing to put back
        } catch {
            guard boardGeneration == board else { return }
            if recordsSeen[record.id] == record.version { recordsSeen[record.id] = nil }
            showRecords()
            notice = "Couldn't dismiss it: \(LoadFailure(error).message)"
            await loadNeedsRecords()
        }
    }

    // MARK: Mark complete and Dismiss (MB-616, Support/NeedsActions.swift)

    /// Whether it can be marked complete or dismissed here: a blocked or failed record needs core's dismiss.
    func canAct(on target: NeedsTarget) -> Bool { !(target.needsDismiss && recordDismissMissing) }

    /// Marks it complete or dismisses it: off every list and the badge at once, with Undo for `needsUndoFor` (`undo`
    /// false: from a banner, where there's no Undo to show), then the call. A post's says which; a done record's is a
    /// seen, any other's a dismiss, each with the version shown. If core doesn't take it, it's back, with core's words.
    func needs(_ act: NeedsAct, _ target: NeedsTarget, undo: Bool = true) { needs(act, [target], undo: undo) }

    /// Several at once (a channel's Needs-you posts, from its row's menu, MB-623): one Undo takes them all back, and
    /// each call goes on its own.
    func needs(_ act: NeedsAct, _ targets: [NeedsTarget], undo: Bool = true) {
        let batch = UUID()
        let fresh = targets.filter { t in canAct(on: t) && !needsPending.contains { $0.target == t } }
        guard api != nil, !fresh.isEmpty else { return }
        let list = fresh.map { NeedsPending(target: $0, act: act, board: boardGeneration, undoable: undo, batch: batch) }
        needsPending += list
        countNeedsYou()
        let wait = needsUndoFor
        Task { [weak self] in
            if undo { try? await Task.sleep(for: wait) }
            for pending in list { await self?.send(pending) }
        }
    }

    /// Undo, while it's waiting: back where it was, with those done with it, and nothing goes to core.
    func undoNeeds(_ pending: NeedsPending) {
        guard needsPending.contains(where: { $0.id == pending.id && !$0.going }) else { return }   // on its way already
        needsPending.removeAll { $0.batch == pending.batch && !$0.going }
        countNeedsYou()
    }

    /// Whether a list leaves it out: marked complete or dismissed here.
    func hidesNeeds(_ target: NeedsTarget) -> Bool {
        switch target {
        case .post(let id): return postsDone.contains(id) || needsPending.contains { $0.target == target }
        case .record(let id, _, _):
            return needsPending.contains { if case .record(id, _, _) = $0.target { true } else { false } }
        }
    }

    /// Needs you's posts, records or both, less those marked complete or dismissed here.
    func shownNeeds(_ posts: [NeedsYouItem]) -> [NeedsYouItem] {
        needsPending.isEmpty && postsDone.isEmpty ? posts : posts.filter { !hidesNeeds(.post($0.id)) }
    }

    func shownNeeds(_ records: [NeedRecord]) -> [NeedRecord] {
        needsPending.isEmpty ? records : records.filter { !hidesNeeds(.record($0)) }
    }

    func shownNeeds(_ entries: [NeedsEntry]) -> [NeedsEntry] {
        needsPending.isEmpty && postsDone.isEmpty ? entries : entries.filter { !hidesNeeds(NeedsTarget($0)) }
    }

    /// The post's Needs you item, when it's in your Needs you now (a post's own menu in a channel offers the acts).
    func needsItem(post id: Int) -> NeedsTarget? {
        _ = needsYouRev                                          // redrawn when the list moves (the cache isn't watched)
        // in Needs you, or in Asked of you (MB-849)
        guard needsYouCache?.contains(where: { $0.id == id }) == true || asked?.contains(where: { $0.id == id }) == true,
              !hidesNeeds(.post(id)) else { return nil }
        return .post(id)
    }

    /// The call, once Undo has run out (unless it was undone, or another board signed in to since). Core took it: it
    /// stays off (a post until core's list has it no more; a record until a newer version). Gone already (a 404 of
    /// core's own): the same. Anything else: back, saying why in core's words.
    private func send(_ pending: NeedsPending) async {
        guard let api, pending.board == boardGeneration, let i = needsPending.firstIndex(where: { $0.id == pending.id })
        else { return }
        needsPending[i].going = true
        do {
            switch pending.target {
            case .post(let id): try await api.needsYouDone(id, reason: pending.act)
            case .record(let id, let version, true): try await api.needsRecordSeen(id, version: version)
            case .record(let id, let version, false): try await api.needsRecordDismiss(id, version: version)
            }
            took(pending)
        } catch let e as BoardV1.Failure where e.status == 404 && !Self.noRoute(e) {
            took(pending)
            if case .record = pending.target { await loadNeedsRecords() }
        } catch {
            guard pending.board == boardGeneration, needsPending.contains(where: { $0.id == pending.id }) else { return }
            needsPending.removeAll { $0.id == pending.id }
            if pending.target.needsDismiss, let e = error as? BoardV1.Failure, Self.noRoute(e) {
                recordDismissMissing = true
                notice = "This board can't dismiss blocked or failed ones yet: it needs updating."
            } else {
                notice = LoadFailure.line(pending.act == .complete ? "Couldn't mark it complete" : "Couldn't dismiss it", error)
            }
            countNeedsYou()
        }
    }

    /// Core took it: it stays off as core has it now.
    private func took(_ pending: NeedsPending) {
        guard pending.board == boardGeneration else { return }
        switch pending.target {
        case .post(let id):
            postsDone.insert(id)
            if needsYouCache?.contains(where: { $0.id == id }) == true {
                needsYouCache?.removeAll { $0.id == id }
                needsYouRev += 1
            }
        case .record(let id, let version, true): recordsSeen[id] = max(recordsSeen[id] ?? 0, version)
        case .record(let id, let version, false): recordsDismissed[id] = max(recordsDismissed[id] ?? 0, version)
        }
        needsPending.removeAll { $0.id == pending.id }
        showRecords()
    }

    /// A 404 or 405 that isn't core's own answer: the route isn't there (a core before it), not "no such record".
    nonisolated static func noRoute(_ e: BoardV1.Failure) -> Bool { e.status == 405 || (e.status == 404 && e.message == "Not Found") }

    // MARK: Mark as Read (MB-623, Support/ChannelMenu.swift)

    /// Marks it read: its rows read and its badges down at once, with Undo for `needsUndoFor`, then the call. A channel
    /// is read whole (with the threads in it you follow), a thread up to its newest post. If core doesn't take it, it's back, with core's words.
    func markRead(_ target: ReadTarget) {
        guard api != nil, !readPending.contains(where: { $0.target == target && !$0.going }) else { return }
        var unread = 0, mentions = 0
        switch target {
        case .channel(let id):
            if let i = channels.firstIndex(where: { $0.id == id }) {
                unread = channels[i].unread
                mentions = channels[i].mentions
                channels[i].unread = 0
                channels[i].mentions = 0
            }
        case .thread: break                                   // a thread's replies aren't in its channel's badge
        }
        let pending = ReadPending(target: target, unread: unread, mentions: mentions, board: boardGeneration)
        readPending.append(pending)
        let wait = needsUndoFor
        Task { [weak self] in
            try? await Task.sleep(for: wait)
            await self?.send(pending)
        }
    }

    /// Undo, while it's waiting: unread again, and nothing goes to core.
    func undoRead(_ pending: ReadPending) {
        guard readPending.contains(where: { $0.id == pending.id && !$0.going }) else { return }   // on its way already
        readPending.removeAll { $0.id == pending.id }
        giveBack(pending)
    }

    /// Whether a channel's rows show it read: it's being marked read here, or core took that since its last post. `at`:
    /// its newest post's time, as the row has it.
    func readHere(channel: Int, at: Double) -> Bool {
        readPending.contains {
            switch $0.target {
            case .channel(let id): id == channel
            case .thread: false
            }
        } || (channelsRead[channel] ?? 0) >= at
    }

    /// A channel as its row shows it: none unread, no @N, once it's marked read here; archived or not as last
    /// heard (MB-638).
    func shown(_ t: Channel) -> Channel {
        var out = t
        let archive = archives.state(t)
        if archive != t.archived { out.archived = archive }
        guard t.unread > 0 || t.mentions > 0, readHere(channel: t.id, at: t.lastPostAt) else { return out }
        out.unread = 0
        out.mentions = 0
        return out
    }

    /// An inbox row as it shows: no dot once its channel is marked read here.
    func shown(_ item: InboxItem) -> InboxItem {
        guard item.unread, readHere(channel: item.message.channelId, at: item.message.createdAt) else { return item }
        var read = item
        read.unread = false
        return read
    }

    /// Core's counts for a channel, less what's being marked read here: an event's or a list's, sent before core had it.
    func lessReading(_ c: Channel) -> Channel {
        var out = c
        for p in readPending {
            switch p.target {
            case .channel(c.id): out.unread = 0; out.mentions = 0
            default: break
            }
        }
        return out
    }

    func lessReading(_ list: [Channel]) -> [Channel] { readPending.isEmpty ? list : list.map(lessReading) }

    /// The call, once Undo has run out (unless it was undone, or another board signed in to since). Core took it: it
    /// stays read until something newer. Anything else: unread again, saying why in core's words.
    private func send(_ pending: ReadPending) async {
        guard let api, pending.board == boardGeneration, let i = readPending.firstIndex(where: { $0.id == pending.id })
        else { return }
        readPending[i].going = true
        do {
            switch pending.target {
            case .channel(let id): try await api.markChannelRead(id)
            case .thread(let root, _, let through): try await api.markThreadRead(root, upTo: through)
            }
            guard pending.board == boardGeneration else { return }
            let at = pending.at.timeIntervalSince1970
            switch pending.target {
            case .channel(let id): channelsRead[id] = max(channelsRead[id] ?? 0, at)
            case .thread(let root, _, _): threadRead(root)
            }
            readPending.removeAll { $0.id == pending.id }
        } catch {
            guard pending.board == boardGeneration, readPending.contains(where: { $0.id == pending.id }) else { return }
            readPending.removeAll { $0.id == pending.id }
            giveBack(pending)
            notice = LoadFailure.line("Couldn't mark it read", error)
        }
    }

    /// What it took off its channel's badge, back on it.
    private func giveBack(_ pending: ReadPending) {
        guard pending.unread > 0 || pending.mentions > 0 else { return }
        let ch: Int
        switch pending.target {
        case .channel(let c): ch = c
        case .thread: return
        }
        guard let i = channels.firstIndex(where: { $0.id == ch }) else { return }
        channels[i].unread += pending.unread
        channels[i].mentions += pending.mentions
    }

    /// Another board, or none: its records go with what was asked and seen, and what's on its way from it is
    /// dropped when it comes.
    private func forgetRecords() {
        boardGeneration += 1
        recordsSeen = [:]
        recordsDismissed = [:]
        postsDone = []
        needsPending = []                                // what was waiting for the board before goes nowhere
        readPending = []
        channelsRead = [:]
        recordDismissMissing = false
        pins.forget()
        archives.forget()
        follows = nil                                    // another board's
        followed.forget()
        calls.reset(api: callsAPI, me: me.map { "mem_\($0.id)" })
        recordsAsked = false
        coreRecords = []
        restoring = true
        needsRecords = []
        restoring = false
        approvals = []                                   // another board's, or none
        askedForms = [:]
        approvalsDecidedHere = []
        countNeedsYou()
    }

    /// a board refresh is waiting (tests)
    var boardReloadWaiting: Bool { boardReload != nil }

    /// The channels' counts, the inbox and Needs you, once a burst of events has passed.
    func reloadBoardSoon() {
        // after a burst, and at most every 5 s while events keep coming: it was 20 a minute (MB-311)
        guard boardReload == nil else { return }       // one already waiting covers these too
        let wait = max(0.4, 5 - Date().timeIntervalSince(boardReloadedAt))
        boardReload = Task {
            try? await Task.sleep(for: .seconds(wait))
            boardReload = nil
            boardReloadedAt = Date()
            if !Task.isCancelled { await refreshBoard() }
        }
    }

    /// DMs and mentions waiting, like Slack's badge.
    var boardBadge: Int {
        channels.reduce(0) { $0 + ($1.isDM ? $1.unread : $1.mentions) }
    }

    func unpair() {
        heardWorkspace = nil
        workspaceLeft?()
        disk?.clear()                                    // what this device kept of the board goes too
        channelCache = [:]                                // and in memory: the next sign-in never opens on these
        channelCacheOrder = []
        prefetchedChannels = []
        prefetchLine = []
        prefetchTried = []
        heldThreads = [:]
        heldThreadOrder = []
        warmLine = []
        warmedRoots = []
        channelShownAt = [:]
        todayStore.reset()
        UserDefaults.standard.removeObject(forKey: "serverURL")
        Keychain.delete("token")
        api = nil
        keyChanged = nil
        eventCursor = nil
        forgetRecords()
        status = nil
        config = nil
        me = nil
        meLoaded = false
        keptBoard = nil
        launching = nil
        channels = []
        groups = []
        members = []
    }

    // MARK: status

    /// New agents for Machines, at most once a minute (the Machines screens call it as they refresh).
    func refreshNewAgents() async {
        guard let api, Date().timeIntervalSince(newAgentsAt) > 60 else { return }
        newAgentsAt = Date()
        let now = Date()
        guard let got = try? await api.telemetryEvents("agents", from: now.addingTimeInterval(-Double(NewAgentsSection.days - 1) * 86_400),
                                                       to: now) else { return }
        let fresh = NewAgentsSection.arrivals(got)
        if fresh != newAgents { newAgents = fresh }
    }

    func refreshStatus() async {
        guard let api else { return }
        await refreshDocs()
        await refreshExtensionLinks()
        await refreshProjectKeys()
        await refreshConfig()
        await refreshThemes()
        do {
            async let runs = try? api.recentRuns(limit: 30)
            async let keys = try? api.machineKeys()
            let s = try await api.status()
            let merged = s.nodes.with(local: localNode)
            if merged != nodes { nodes = merged }
            status = s
            statusError = nil
            lastStatusAt = Date()
            healthRuns = await runs ?? []
            healthKeys = await keys ?? []
            machineApprovers = Dictionary(healthKeys.compactMap { k in k.approvedBy.map { (k.machine, $0) } }, uniquingKeysWith: { a, _ in a })
            checkMachines()
        } catch {
            statusError = LoadFailure(error)
        }
    }

    // MARK: navigation

    func open(_ route: Route, in tab: Tab? = nil) {
        if case .channel(let id, let focus?) = route { return show(PostJump(channel: id, post: focus), in: tab) }   // a jump
        if case .post = route { return openLink(route, in: tab) }
        if case .thread(_, _, .some) = route { return openLink(route, in: tab) }   // a jump to a reply
        if follow(route, go: { [weak self] in self?.open($0, in: tab) }) { return }   // a run, a call…: where it lives (MB-660)
        if case .project(let key, let filter) = route { ask(filter: filter, project: key) }
        switch route {                            // what opens as a tile, or in the iPhone's stack
        case .ext(let id): return openExtension?(extensionPage(id)) ?? ()
        case .needs: return openTile?(.needsYou) ?? ()
        case .terminal(let id):
            showTerminal(id)
            return
        default: break
        }
        if columns { return show(route, from: tab) }
        // a pane in front of the tabs: in it, where you are, unless another of your tabs is named (MB-1165, MB-1176)
        if staysHere(tab), let pane = panePath() { return pane.wrappedValue.append(route) }
        // in its tab if that's one of yours; else where you are: the list's sheet in front, or the tab
        guard let tab, tabs.contains(tab) else {
            paths[listSheet ?? self.tab, default: []].append(route)
            return
        }
        show(tab: tab)
        paths[tab, default: []].append(route)
    }

    func binding(for tab: Tab) -> Binding<[Route]> {
        Binding(get: { self.paths[tab] ?? [] }, set: { self.paths[tab] = $0 })
    }

    /// Opens a route in the iPad's columns: a channel, a project's board or the Roadmap in the tiles on the right, and anything else on top of what's open there. `replace`:
    /// a row in the middle column (a folder from Machines) takes the right-hand column over instead.
    func show(_ route: Route, from tab: Tab? = nil, replace: Bool = false) {
        if opensLeft(route) {          // the open Duo's left page (MB-1187): an open by you, as the iPhone's push is
            if case .thread(let c, let r, _) = route { ChannelOpens.shared.ask(channel: c, root: r) }
            if case .channel(let c, _) = route { ChannelOpens.shared.ask(channel: c) }
            return paths[leftTab, default: []].append(route)
        }
        switch route {
        case .channel(let id, let focus?):         // a jump: its post's channel goes there, the one on screen too
            show(PostJump(channel: id, post: focus), in: tab)
        case .channel(let id, nil):                // opened by you: its tile marks where it lands (ThreadOpens)
            ChannelOpens.shared.ask(channel: id)
            detailRoot = route
            detailPath = []
        case .project(let key, _):                // its tile, every time (the row stays picked while it's focused)
            detailRoot = route
            detailPath = []
            showBoard?(.project(key))
        case .roadmap:
            detailRoot = route
            detailPath = []
            showBoard?(.roadmap)
        case .workflow(let workflow, let run):     // the Workflows tile, its sheet on it; a run on its Log (MB-657)
            WorkflowStates.shared.asked = .init(workflow: workflow, run: run)
            openTile?(.workflows)
        default:
            if replace || detailRoot == nil {
                detailRoot = route
                detailPath = []
            } else {
                detailPath.append(route)
            }
        }
    }

    /// iPhone Duo open (MB-1187): the left page is the phone's own stack for the list it shows (paths[leftTab]), so a fold
    /// keeps it; a channel and a thread are pushed there, and only the rest opens on the right.
    var stacksLeft: Bool { columns && OneRailView.applies }
    var leftTab: Tab { sidebarPick?.tab ?? .board }
    func opensLeft(_ route: Route) -> Bool {
        switch route {
        case .channel(_, nil), .thread: stacksLeft
        default: false
        }
    }

    /// Whether a middle-column row's route is what the right-hand column shows (its row is picked).
    func isOpen(_ route: Route) -> Bool {
        guard columns, let detailRoot else { return false }
        if case .channel(let id, _) = route, case .channel(let open, _) = detailRoot { return id == open }
        return route == detailRoot
    }

    /// The window changed between the iPhone's tabs and the iPad's columns (Split View, Stage
    /// Manager): what's open stays open.
    func useColumns(_ on: Bool) {
        guard on != columns else { return }
        if on {
            let from = listSheet ?? tab              // a list's sheet becomes its row, or its tile
            let carried = paths[from] ?? []
            paths = Self.noPaths
            listSheet = nil
            // Inbox and You have no left page: the open Duo shows your channels there, not Today (MB-1223)
            sidebarPick = SidebarPick(from) ?? (OneRailView.applies ? .board : sidebarPick)
            // launched open, no tab was ever picked: your channels, not Today, which has no way to them in sight (MB-1249)
            if OneRailView.applies, !unfolded, from == .today, carried.isEmpty { sidebarPick = .board }
            if SidebarPick(from) == nil, from != .board { openTile?(from) }
            columns = true
            if stacksLeft {                          // the phone's stack is the left page's (MB-1187)
                paths[leftTab] = carried
                return
            }
            for route in carried {
                // a thread opens beside its channel in its pane, not as a page over the panes; a resize, not a jump: where
                // it was read to, with nothing marked (ThreadPlace)
                if case .thread(let channel, let root, _) = route {
                    ThreadPlace.carry(root)
                    detailRoot = .channel(channel)
                    detailPath = []
                    Task {           // once its channel's pane is placed, beside it
                        try? await Task.sleep(for: .milliseconds(100))
                        NotificationCenter.default.post(name: .openThread, object: ThreadRef(channel: channel, root: root))
                    }
                } else {
                    show(route, from: from)
                }
            }
        } else {
            let to = sidebarPick?.tab ?? .board
            var stack: [Route] = []
            if let detailRoot { stack.append(detailRoot) }
            stack += detailPath
            if stacksLeft {          // the left page's stack, what's over the panes on top; their channels stay panes (MB-1187)
                stack = (paths[to] ?? []) + stack.filter { $0.channelID == nil }
            } else if detailPath.isEmpty, let t = paneThread?(), stack.last?.channelID == t.channel {
                stack.append(.thread(t.channel, root: t.root))         // its thread, on top of it, as the phone opens one
                ThreadPlace.carry(t.root)                       // where it was read to (ThreadPlace)
            }
            if tabs.contains(to) { tab = to } else { listSheet = to }      // a row that isn't a tab: its list's sheet
            paths[to] = stack
            columns = false
            detailRoot = nil
            detailPath = []
        }
    }

    func handle(url: URL) -> PairingLink? {
        if let pairing = AppModel.parsePairing(url.absoluteString) { return pairing }
        if let link = WorkspaceLink(url) {
            openWorkspace(link)
            return nil
        }
        if let route = AppModel.route(for: url) {
            openLink(route, in: tab == .mac ? .board : tab)
        }
        return nil
    }

    /// A channel, if the app has it (one of yours, or opened before).
    func knownChannel(_ id: Int) -> Channel? { channels.first { $0.id == id } ?? channelCache[id]?.channel }

    /// Opens a link's route. A link to a post (`pointman://channel/40?post=1170`) is a jump
    /// to it (PostJump): where it is first, then its channel at it.
    func openLink(_ route: Route, in tab: Tab? = nil) {
        if case .thread(let channel, let root, let focus) = route {   // a thread's link (?thread=): at its root, or a reply
            engagements.note(.channel(channel), .link)
            return show(PostJump(channel: channel, post: focus ?? root, root: root), in: tab)
        }
        let focus: Int, channel: Int?
        switch route {
        case .channel(let id, let post?): (focus, channel) = (post, id)
        case .post(let id): (focus, channel) = (id, nil)
        default:
            engagements.note(route, .link)
            return open(route, in: tab)
        }
        Task {
            guard let jump = await place(of: focus, channel: channel) else { return }
            engagements.note(.channel(jump.channel), .link)
            show(jump, in: tab)
        }
    }

    /// A push notification tapped: its channel, in the Board, opened from a push (the engagement log), at its post.
    func openFromPush(_ route: Route) {
        engagements.note(route, .push)
        Perf.start("push")                      // until its channel or thread is on screen (Perf.pushing)
        guard case .channel(let id, let focus?) = route else {
            if case .thread = route { Perf.pushing(from: "route", ends: "thread") } else { Perf.pushing(from: "route", ends: "channel") }
            return open(route, in: .board)
        }
        let held = channelCache[id]?.posts.contains { $0.id == focus && $0.inThread == nil } == true   // place's own test
        Task {
            guard let jump = await place(of: focus, channel: id) else {
                Perf.pushing(from: "getpost", ends: "channel")
                return open(.channel(id), in: .board)
            }
            Perf.pushing(from: held ? "cache" : "getpost", ends: jump.root == nil ? "channel" : "thread")
            show(jump, in: .board)
        }
    }

    /// A thread's name (Replies.threadTitle): whose post it's on, from its channel as the app has it, else as the
    /// thread itself loaded it (`threadRoots`).
    func threadTitle(channel: Int, root: Int) -> String {
        Replies.threadTitle(by: channelCache[channel]?.posts.first { $0.id == root }?.author?.handle ?? threadRoots[root])
    }

    /// Where a post is, for a jump to it (PostJump): its channel, and the thread it's in. From what the app has when
    /// that's the post in its channel's main stream, else from core, on every device and from Today. Nil, saying so in
    /// one plain line, when core hasn't it for you (deleted, or not yours to see): a post's number opened as a channel
    /// was "cannot load" for a channel that isn't there (shipwright, channel 1018 [8900]).
    func place(of post: Int, channel: Int? = nil) async -> PostJump? {
        if let channel, let m = channelCache[channel]?.posts.first(where: { $0.id == post }), m.inThread == nil {
            return PostJump(channel: channel, post: post)
        }
        guard let api else { return nil }
        do {
            let m = try await api.message(post)
            return PostJump(channel: m.channelId, post: post, root: m.inThread)
        } catch let failure as BoardV1.Failure where failure.status == 404 || failure.status == 403 {
            notice = "Post \(post) isn't there: it was deleted, or isn't yours to see"
        } catch {
            notice = LoadFailure.line("Couldn't open post \(post)", error)
        }
        return nil
    }

    /// A jump's post on screen (PostJumps), as every link, Needs you, the inbox and a notification show one: the channel
    /// already on screen goes there itself (in the iPad's tiles, or on top of the iPhone's stack), else its channel opens
    /// at it; a thread's post with its thread beside the channel, or pushed in on it on the iPhone.
    func show(_ jump: PostJump, in tab: Tab? = nil) {
        let jump = PostJumps.shared.ask(jump)
        let thread = jump.root.map { Route.thread(jump.channel, root: $0) }
        if columns && !stacksLeft {
            detailRoot = .channel(jump.channel, focus: jump.inChannel)
            detailPath = []
            if let root = jump.root {        // once its channel's tile is placed, beside it
                Task {
                    try? await Task.sleep(for: .milliseconds(100))
                    NotificationCenter.default.post(name: .openThread, object: ThreadRef(channel: jump.channel, root: root))
                }
            }
            return
        }
        let stack = stacksLeft ? leftTab : tab.flatMap { tabs.contains($0) ? $0 : nil } ?? listSheet ?? self.tab
        // a pane in front of the tabs: in it, where you are, unless another of your tabs is named (MB-1165, MB-1176)
        let pane = staysHere(tab) && !stacksLeft ? panePath() : nil
        if !stacksLeft, let tab, tabs.contains(tab) { show(tab: tab) }
        var path = pane?.wrappedValue ?? paths[stack] ?? []
        switch path.last {
        case .thread(let t, let r, _)? where t == jump.channel && (r == jump.root || jump.root == nil):
            break        // its thread on top goes there itself, or back to its channel for one in the main stream
        case .thread(let t, _, _)? where t == jump.channel:
            if let thread { path.append(thread) }     // another thread of the channel under it
        case .channel(let t, _)? where t == jump.channel:
            if let thread { path.append(thread) }
        default:
            path.append(.channel(jump.channel, focus: jump.inChannel))
            if let thread { path.append(thread) }
        }
        if let pane { pane.wrappedValue = path } else if path != paths[stack] ?? [] { paths[stack] = path }
    }

    /// The iPhone's pane in front of the tabs, its stack: where a link followed in it opens (MB-1165). Not while a list's
    /// sheet is over everything.
    private func panePath() -> Binding<[Route]>? { listSheet == nil ? frontPanePath?() : nil }

    /// A link opens where you are unless it names another of your tabs: a tab you don't have (taken out of your tabs)
    /// counts as none, so in the pane in front it isn't sent to the tab hidden behind it (MB-1176).
    private func staysHere(_ tab: Tab?) -> Bool {
        guard let tab, tabs.contains(tab) else { return true }
        return tab == self.tab
    }

    /// A link's tab in front: over any list's sheet, and over the iPhone's panes when it's another tab (MB-1165)
    private func show(tab: Tab) {
        listSheet = nil
        if tab != self.tab { hideFrontPanes?() }
        self.tab = tab
    }

    /// The board's own links: pointman:// as core will write them (MB-119), and messageboard:// and
    /// dailies:// as older posts have them.
    nonisolated static let schemes: Set<String> = ["pointman", "messageboard", "dailies"]

    /// pointman://asset/12?v=34&t=81.5, pointman://channel/40, pointman://channel/40?thread=1170
    nonisolated static func route(for url: URL) -> Route? {
        guard Self.schemes.contains(url.scheme ?? "") else { return nil }
        if url.host == "member", !url.lastPathComponent.isEmpty, url.lastPathComponent != "/" {
            return .profile(url.lastPathComponent.lowercased())      // messageboard://member/shipwright
        }
        if url.host == "item", !url.lastPathComponent.isEmpty, url.lastPathComponent != "/" {
            return .item(url.lastPathComponent)                      // pointman://item/MB-123 (TaskRefs)
        }
        if let link = WorkflowRefs.link(url) {                       // pointman://workflow/flow_12?run=flowrun_3 (MB-657)
            return .workflow(link.workflow, run: link.run)
        }
        // every other kind by its id (MB-660, channel 22629 [22754]); node/NAME went, with no alias
        let one = url.lastPathComponent == "/" ? "" : url.lastPathComponent
        if !one.isEmpty {
            switch url.host {
            case "project":
                return .project(one, filter: ProjectFilter(URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []))
            case "machine": return .machine(MachineNames.shared.key(stored: one))   // its id; a hostname in an older post too (TYPES-20)
            case "run": return .run(one)
            case "extension": return .ext(one)
            case "pane": return .pane(one)
            case "call": return .call(one)
            case "job": return .job(one)
            case "approval": return .approval(one)
            case "needs": return .needs(String(url.path.dropFirst()))
            case "terminal": return .terminal(one)
            case "secret": return .secret(one)
            default: break
            }
        }
        // pointman://post/146274 (or post_146274): the form agents write for a post alone (MB-1250), as …/message/146274
        if url.host == "post" { return Int(one.hasPrefix("post_") ? String(one.dropFirst(5)) : one).map(Route.post) }
        guard let id = Int(url.lastPathComponent) else { return nil }
        let q = Dictionary((URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? [])
            .map { ($0.name, $0.value ?? "") }, uniquingKeysWith: { a, _ in a })
        switch url.host {
        case "asset":
            // a moment in the file: t=nan or inf went to the player as a seek it can't make (iobugs)
            let seek = q["t"].flatMap(Double.init).flatMap { $0.isFinite && $0 >= 0 ? $0 : nil }
            return .asset(id, seek: seek, version: q["v"].flatMap(Int.init))
        case "channel":
            // …/channel/40?post=1170; with thread=1170, the thread of that post, at the reply post= names
            if let root = q["thread"].flatMap(Int.init) { return .thread(id, root: root, focus: q["post"].flatMap(Int.init)) }
            return .channel(id, focus: q["post"].flatMap(Int.init))
        case "message": return .post(id)
        default: return nil
        }
    }

    /// The machine a node runs on, as Machines has it (a node's name is its machine's until core says otherwise).
    func machine(ofNode name: String) -> String {
        nodes?.first { $0.node == name }?.machine ?? name
    }

    /// A link to a file (this version, and a moment in it for video/audio).
    static func link(asset: Int, version: Int?, time: Double? = nil) -> String {
        var s = "pointman://asset/\(asset)"
        var q: [String] = []
        if let version { q.append("v=\(version)") }
        if let time, time > 0.5 { q.append("t=\(String(format: "%.1f", time))") }
        if !q.isEmpty { s += "?" + q.joined(separator: "&") }
        return s
    }
}

/// The board this device paired with, as you. Never from tests unless they ask: the Mac's tests run inside
/// the real app, with its defaults and Keychain, so the test host and every `AppModel()` a test made acted
/// as James on his board, opening his panes (9 Oct: about 45 rota and GitHub panes left open on core, shipwright
/// in channel 5179 [6157]) and able to save his layout. A test that wants the paired board sets
/// MB_TESTS_USE_PAIRED_BOARD=1 (TEST_RUNNER_MB_TESTS_USE_PAIRED_BOARD for xcodebuild).
enum PairedBoard {
    static var usable: Bool {
        NSClassFromString("XCTestCase") == nil || ProcessInfo.processInfo.environment["MB_TESTS_USE_PAIRED_BOARD"] == "1"
    }

    /// A Keychain item's service: the app's own, or in tests, one of the tests' own, by the same rule.
    /// A test emptied the list of James's trusted machines and put it back after (TerminalTests), which a
    /// test run stopped halfway would have lost; and a test build that can't read the app's items has
    /// macOS ask for the login password, on James's screen, with the suite waiting on it (9 Oct).
    static func keychain(_ service: String) -> String {
        usable ? service : service + ".tests"
    }
}
