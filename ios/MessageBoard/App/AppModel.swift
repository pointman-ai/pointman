import Foundation
import Observation
import SwiftUI

enum Tab: String, Hashable {
    case today, board, inbox, mac
}

enum Route: Hashable {
    case asset(Int, seek: Double? = nil, version: Int? = nil, thread: Int? = nil)   // thread: swipe through its files
    case folder(String)
    case requests
    case channel(Int, focus: Int? = nil)     // a channel's threads
    case thread(Int, focus: Int? = nil)      // a thread's posts (focus: one of them)
    case message(Int)                        // every attachment of one post
    case profile(String)                     // someone's profile and posts (by handle)
    case doc(URL)                            // one of our docs, rendered (Support/Docs.swift)
}

#if os(iOS)
/// What the iPad's sidebar has picked: the list in its middle column (SplitView.swift).
enum SidebarPick: Hashable {
    case today, inbox, machines, channel(Int)
}
#endif

@MainActor
@Observable
final class AppModel {
    private(set) var api: API?
    var deviceName: String = UserDefaults.standard.string(forKey: "deviceName") ?? "iphone"

    var tab: Tab = .today
    var paths: [Tab: [Route]] = [.today: [], .board: [], .inbox: [], .mac: []]

    #if os(iOS)
    // The iPad's columns (SplitView.swift), the Mac's way: while they show, open() goes to them,
    // not to a tab. The right-hand column shows `detailRoot` (a thread, or a folder from Machines)
    // with `detailPath` (files, profiles) opened on top of it.
    var columns = false
    var sidebarPick: SidebarPick? = .today {
        didSet { if case .channel(let id)? = sidebarPick { lastChannel = id } }
    }
    /// the channel ⌘2 goes back to
    var lastChannel: Int?
    var detailRoot: Route?
    var detailPath: [Route] = []
    #endif

    // the board
    var me: Member?
    var channels: [Channel] = []
    var members: [Member] = []
    @ObservationIgnored private var membersLoaded = Date.distantPast
    var inboxUnread = 0
    /// open decisions and questions for you (from /api/changes)
    var needsYou = 0
    var boardError: String?

    // live updates (/api/changes): a revision per channel that open views watch
    var channelRevs: [Int: String] = [:]
    var changeEtag: String?
    var liveUpdates = false
    /// each thread's files in order, for swiping between them (kept from the thread's own view)
    var threadMedia: [Int: [ThreadMedia]] = [:]
    /// replies on their way to the board, or that didn't get there, by thread (Outbox.swift)
    var outbox: [Int: [OutgoingPost]] = [:]
    // What each screen showed last (ScreenCache.swift): it opens with that at once, under 100 ms,
    // and refreshes underneath. Not observed: a refresh mustn't redraw every screen.
    @ObservationIgnored var threadCache: [Int: ThreadDetail] = [:]
    @ObservationIgnored var threadCacheOrder: [Int] = []
    @ObservationIgnored var channelCache: [Int: [ForumThread]] = [:]
    @ObservationIgnored var inboxCache: InboxPage?
    @ObservationIgnored var needsYouCache: [NeedsYouItem]?
    @ObservationIgnored var prefetching: Set<Int> = []
    private var lastChanges: Changes?

    /// "Moved to board.aurelio.ai" after following the board to its new address.
    var notice: String?
    private var following: URL?

    var status: ServerStatus?
    var statusError: String?
    var lastStatusAt: Date?
    /// what's wrong with the machines (Support/MachineHealth.swift), and when you last looked at them
    var machineProblems: [MachineProblem] = []
    /// core's list of nodes (API v1); nil from a core without it
    var nodes: [NodeInfo]?
    @ObservationIgnored private var nodesMissingAt: Date?
    /// what GitHub links in posts are now, for their pills (Support/GitHub.swift)
    let gitHubLinks = GitHubLinkStates()
    /// this app's workspace on API v1 (GET /v1/me), once known
    @ObservationIgnored private var workspace: String?
    /// others' new posts as they arrive on API v1's events, by thread (Support/LivePosts.swift)
    var arrived: [Int: [Message]] = [:]
    @ObservationIgnored private var eventCursor: String?

    /// your role in it: owner | admin | member | guest
    @ObservationIgnored private(set) var workspaceRole: String?

    @ObservationIgnored private var docsAskedAt: Date?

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

    /// This app's workspace on API v1: asked of core once (GET /v1/me), then kept, with your role in it.
    func workspaceID(_ v1: BoardV1) async throws -> String? {
        if let workspace { return workspace }
        let first = try await v1.me().workspaces.first
        workspace = first?.id
        workspaceRole = first?.role
        return workspace
    }

    /// Threads load through API v1 instead of /api (Settings › Advanced; off until it's proven).
    var threadsOnV1: Bool = UserDefaults.standard.bool(forKey: "MBThreadsOnV1") {
        didSet { UserDefaults.standard.set(threadsOnV1, forKey: "MBThreadsOnV1") }
    }

    /// A thread and its posts for the thread screen: through API v1 when that's switched on, else
    /// /api. Anything v1 can't answer (a post's number rather than a thread's, a core without v1, a
    /// failure) goes to /api, so a thread always opens.
    func threadDetail(_ id: Int) async throws -> ThreadDetail {
        guard let api else { throw APIError.notPaired }
        if threadsOnV1 {
            let v1 = BoardV1(api)
            let started = Date()
            if let ws = try? await workspaceID(v1), let detail = try? await v1.threadDetail(id, in: ws, members: members) {
                Perf.mark("thread \(id) from v1 in \(Int(Date().timeIntervalSince(started) * 1000)) ms")
                return detail
            }
            Perf.mark("thread \(id): v1 couldn't, so /api")
        }
        return try await api.forumThread(id)
    }

    /// A thread's files for the media pager, by the same route as the thread itself.
    func threadFiles(_ id: Int) async throws -> [ThreadMedia] {
        guard let api else { throw APIError.notPaired }
        if threadsOnV1 {
            let v1 = BoardV1(api)
            if let ws = try? await workspaceID(v1), let media = try? await v1.threadFiles(id, in: ws) { return media }
            Perf.mark("thread \(id) files: v1 couldn't, so /api")
        }
        return try await api.threadMedia(id)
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
        NotificationCenter.default.addObserver(forName: .boardMoved, object: nil, queue: .main) { [weak self] note in
            guard let url = note.userInfo?["url"] as? URL else { return }
            Task { @MainActor in await self?.follow(to: url) }
        }
        if let url = UserDefaults.standard.url(forKey: "serverURL"), let token = Keychain.get("token") {
            api = API(baseURL: url, token: token)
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
        if args.integer(forKey: "DailiesThread") > 0 {
            paths[tab, default: []].append(.thread(args.integer(forKey: "DailiesThread")))
        }
        #endif
    }

    /// A model on one board, without pairing (tests and benchmarks).
    convenience init(api: API) {
        self.init()
        self.api = api
    }

    var isPaired: Bool { api != nil }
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
              comps.scheme == "dailies" || comps.scheme == "messageboard", comps.host == "pair" else { return nil }
        let q = Dictionary((comps.queryItems ?? []).map { ($0.name, $0.value ?? "") }, uniquingKeysWith: { first, _ in first })
        guard let s = q["url"], let url = URL(string: s) else { return nil }
        let token = q["token"].flatMap { $0.isEmpty ? nil : $0 }, code = q["code"].flatMap { $0.isEmpty ? nil : $0 }
        guard token != nil || code != nil else { return nil }
        return PairingLink(url: url, token: token, code: code, name: q["name"])
    }

    /// Channels, who's here and the inbox count; the tab bar badges come from this.
    func refreshBoard() async {
        guard let api else { return }
        do {
            // all at once: from far away each request is a round trip (~0.2 s)
            // members again every minute: agents rename themselves and get pictures, and the faces
            // and "working on this" rows find them here (posts carry their own author)
            let needMe = me == nil, needMembers = members.isEmpty || Date().timeIntervalSince(membersLoaded) > 60
            async let chans = api.channels()
            async let unread = api.unreadInbox()
            async let who = needMe ? (try? await api.whoami())?.member : nil
            async let people = needMembers ? (try? await api.members()) : nil
            channels = try await chans
            let before = inboxUnread
            inboxUnread = try await unread
            prefetchLists(inboxChanged: inboxUnread != before)
            if let w = await who { me = w }
            if let p = await people {
                membersLoaded = Date()
                if p != members { members = p }
            }
            boardError = nil
        } catch {
            boardError = error.localizedDescription
            await tryFallback(after: error)
        }
    }

    /// One long poll. True if it worked (loop straight away); false: fall back to polling for a bit.
    func followChanges() async -> Bool {
        guard let api else { return false }
        do {
            let c = try await api.changes(after: changeEtag, feedSince: nil)
            liveUpdates = true
            if c.etag != changeEtag { await apply(c) }
            return true
        } catch {
            if case APIError.http(404, _) = error { liveUpdates = false }   // an older server: poll instead
            return false
        }
    }

    /// Follows API v1's events while the app runs: someone's new post goes to `arrived` the moment
    /// it's written, for the open thread to show. Returns when this core has no events (an older one).
    func followEvents() async {
        // a switch to fall back to reloads alone (`defaults write … MBLiveEvents -bool NO`, or -MBLiveEvents NO)
        let defaults = UserDefaults.standard
        if defaults.object(forKey: "MBLiveEvents") != nil && !defaults.bool(forKey: "MBLiveEvents") { return }
        var pause = 2.0
        while !Task.isCancelled {
            guard let api else {
                try? await Task.sleep(for: .seconds(5))
                continue
            }
            let v1 = BoardV1.following(api)
            do {
                guard let ws = try await workspaceID(BoardV1(api)) else { return }
                let page = try await v1.events(in: ws, after: eventCursor, wait: BoardV1.maxWait)
                let starting = eventCursor == nil
                eventCursor = page.next ?? eventCursor
                pause = 2
                if starting || page.gap { continue }     // from now on; a gap is caught up by the reloads
                for e in page.items {
                    guard let post = LivePosts.message(e, members: members), post.message.author?.id != me?.id else { continue }
                    Perf.mark("post \(post.message.id) arrived on events")
                    var list = arrived[post.thread] ?? []
                    if !list.contains(where: { $0.id == post.message.id }) { list.append(post.message) }
                    arrived[post.thread] = Array(list.suffix(LivePosts.keep))
                }
            } catch let e as BoardV1.Failure where e.status == 404 {
                return                                   // a core without API v1
            } catch {
                try? await Task.sleep(for: .seconds(pause))
                pause = min(pause * 2, 60)
            }
        }
    }

    private func apply(_ c: Changes) async {
        let before = lastChanges
        lastChanges = c
        changeEtag = c.etag
        channelRevs = Dictionary(c.channels.map { ($0.id, $0.rev) }, uniquingKeysWith: { a, _ in a })
        inboxUnread = c.inboxUnread
        needsYou = c.needsYou ?? 0
        // the list itself (order, previews, names) only when something in it moved
        let list = c.channels.map { [$0.id, $0.unread, $0.mentions, $0.lastMessageId ?? 0] }
        let known = channels.map { [$0.id, $0.unread, $0.mentions, $0.lastMessage?.id ?? 0] }
        if before == nil || list != known { await refreshBoard() }
        if before?.macOnline != c.macOnline || before?.openRequests != c.openRequests { await refreshStatus() }
    }

    /// DMs and mentions waiting, like Slack's badge.
    var boardBadge: Int {
        channels.reduce(0) { $0 + ($1.isDM ? $1.unread : $1.mentions) }
    }

    func unpair() {
        UserDefaults.standard.removeObject(forKey: "serverURL")
        Keychain.delete("token")
        api = nil
        status = nil
        me = nil
        channels = []
        members = []
    }

    // MARK: status

    func refreshStatus() async {
        guard let api else { return }
        await refreshDocs()
        do {
            async let runs = try? api.recentRuns(limit: 30)
            async let keys = try? api.machineKeys()
            async let listed = nodeList(api)
            let s = try await api.status()
            let n = await listed
            if n != nodes { nodes = n }
            status = s
            statusError = nil
            lastStatusAt = Date()
            let problems = MachineHealth.problems(status: s, runs: await runs ?? [], keys: await keys ?? [])
            if problems != machineProblems { machineProblems = problems }
        } catch {
            statusError = error.localizedDescription
        }
    }

    /// Core's nodes, from API v1; a core without it is asked again every five minutes, not every refresh.
    private func nodeList(_ api: API) async -> [NodeInfo]? {
        if let missing = nodesMissingAt, Date().timeIntervalSince(missing) < 300 { return nil }
        let v1 = BoardV1(api)
        do {
            guard let ws = try await workspaceID(v1) else { return nil }
            let list = try await v1.nodes(in: ws).map(Nodes.node)
            nodesMissingAt = nil
            return list
        } catch let e as BoardV1.Failure where e.status == 404 {
            nodesMissingAt = Date()     // a core from before API v1
            workspace = nil
            return nil
        } catch {
            return nodes                // a failed request: keep what's shown
        }
    }

    // MARK: navigation

    func open(_ route: Route, in tab: Tab? = nil) {
        #if os(iOS)
        if columns { return show(route, from: tab) }
        #endif
        let t = tab ?? self.tab
        self.tab = t
        paths[t, default: []].append(route)
    }

    func binding(for tab: Tab) -> Binding<[Route]> {
        Binding(get: { self.paths[tab] ?? [] }, set: { self.paths[tab] = $0 })
    }

    #if os(iOS)
    /// Opens a route in the iPad's columns: a channel in the middle (and its focus on the right),
    /// a thread on the right, and anything else on top of what's open there. `replace`: a row in
    /// the middle column (a folder from Machines) takes the right-hand column over instead.
    func show(_ route: Route, from tab: Tab? = nil, replace: Bool = false) {
        switch route {
        case .channel(let id, let focus):
            sidebarPick = .channel(id)
            detailRoot = focus.map { .thread($0) }
            detailPath = []
        case .thread:
            if tab == .inbox { sidebarPick = .inbox }
            detailRoot = route
            detailPath = []
        default:
            if replace || detailRoot == nil {
                detailRoot = route
                detailPath = []
            } else {
                detailPath.append(route)
            }
        }
    }

    /// Whether a middle-column row's route is what the right-hand column shows (its row is picked).
    func isOpen(_ route: Route) -> Bool {
        guard columns, let detailRoot else { return false }
        if case .thread(let id, _) = route, case .thread(let open, _) = detailRoot { return id == open }
        return route == detailRoot
    }

    /// The window changed between the iPhone's tabs and the iPad's columns (Split View, Stage
    /// Manager): what's open stays open.
    func useColumns(_ on: Bool) {
        guard on != columns else { return }
        if on {
            let carried = paths[tab] ?? []
            paths = [.today: [], .board: [], .inbox: [], .mac: []]
            sidebarPick = tab == .today ? .today : tab == .inbox ? .inbox : tab == .mac ? .machines : sidebarPick
            columns = true
            for route in carried { show(route, from: tab) }
        } else {
            var stack: [Route] = []
            if case .channel(let id)? = sidebarPick { stack.append(.channel(id)) }
            if let detailRoot { stack.append(detailRoot) }
            tab = sidebarPick == .today ? .today : sidebarPick == .inbox ? .inbox : sidebarPick == .machines ? .mac : .board
            paths[tab] = stack + detailPath
            columns = false
            detailRoot = nil
            detailPath = []
        }
    }
    #endif

    func handle(url: URL) -> PairingLink? {
        if let pairing = AppModel.parsePairing(url.absoluteString) { return pairing }
        if let route = AppModel.route(for: url) {
            open(route, in: tab == .mac ? .board : tab)
        }
        return nil
    }

    /// messageboard://asset/12?v=34&t=81.5, messageboard://channel/3, messageboard://thread/40
    static func route(for url: URL) -> Route? {
        guard url.scheme == "messageboard" || url.scheme == "dailies" else { return nil }
        if url.host == "member", !url.lastPathComponent.isEmpty, url.lastPathComponent != "/" {
            return .profile(url.lastPathComponent.lowercased())      // messageboard://member/shipwright
        }
        guard let id = Int(url.lastPathComponent) else { return nil }
        let q = Dictionary((URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? [])
            .map { ($0.name, $0.value ?? "") }, uniquingKeysWith: { a, _ in a })
        switch url.host {
        case "asset": return .asset(id, seek: q["t"].flatMap(Double.init), version: q["v"].flatMap(Int.init))
        case "channel": return .channel(id)
        case "thread": return .thread(id, focus: q["post"].flatMap(Int.init))   // …/thread/40?post=1170
        case "message": return .thread(id, focus: id)
        default: return nil
        }
    }

    /// A link to a file (this version, and a moment in it for video/audio).
    static func link(asset: Int, version: Int?, time: Double? = nil) -> String {
        var s = "messageboard://asset/\(asset)"
        var q: [String] = []
        if let version { q.append("v=\(version)") }
        if let time, time > 0.5 { q.append("t=\(String(format: "%.1f", time))") }
        if !q.isEmpty { s += "?" + q.joined(separator: "&") }
        return s
    }
}
