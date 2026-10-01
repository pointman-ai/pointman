import Foundation
import Observation
import SwiftUI

enum Tab: String, Hashable {
    case board, inbox, mac
}

enum Route: Hashable {
    case asset(Int, seek: Double? = nil, version: Int? = nil, thread: Int? = nil)   // thread: swipe through its files
    case folder(String)
    case requests
    case channel(Int, focus: Int? = nil)     // a channel's threads
    case thread(Int, focus: Int? = nil)      // a thread's posts (focus: one of them)
    case message(Int)                        // every attachment of one post
    case profile(String)                     // someone's profile and posts (by handle)
}

@MainActor
@Observable
final class AppModel {
    private(set) var api: API?
    var deviceName: String = UserDefaults.standard.string(forKey: "deviceName") ?? "iphone"

    var tab: Tab = .board
    var paths: [Tab: [Route]] = [.board: [], .inbox: [], .mac: []]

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
    static func parsePairing(_ link: String) -> (URL, String, String?)? {
        guard let comps = URLComponents(string: link.trimmingCharacters(in: .whitespacesAndNewlines)),
              comps.scheme == "dailies" || comps.scheme == "messageboard", comps.host == "pair" else { return nil }
        let q = Dictionary((comps.queryItems ?? []).map { ($0.name, $0.value ?? "") }, uniquingKeysWith: { first, _ in first })
        guard let s = q["url"], let url = URL(string: s), let token = q["token"], !token.isEmpty else { return nil }
        return (url, token, q["name"])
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
        do {
            async let runs = try? api.recentRuns(limit: 30)
            async let keys = try? api.machineKeys()
            let s = try await api.status()
            status = s
            statusError = nil
            lastStatusAt = Date()
            let problems = MachineHealth.problems(status: s, runs: await runs ?? [], keys: await keys ?? [])
            if problems != machineProblems { machineProblems = problems }
        } catch {
            statusError = error.localizedDescription
        }
    }

    // MARK: navigation

    func open(_ route: Route, in tab: Tab? = nil) {
        let t = tab ?? self.tab
        self.tab = t
        paths[t, default: []].append(route)
    }

    func binding(for tab: Tab) -> Binding<[Route]> {
        Binding(get: { self.paths[tab] ?? [] }, set: { self.paths[tab] = $0 })
    }

    func handle(url: URL) -> (URL, String, String?)? {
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
