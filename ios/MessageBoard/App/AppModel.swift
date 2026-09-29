import Foundation
import Observation
import SwiftUI

enum Tab: String, Hashable {
    case board, inbox, dailies, mac
}

enum Route: Hashable {
    case asset(Int, seek: Double? = nil)
    case project(ProjectRef)
    case assetFolder(ProjectRef, String)
    case folder(String)
    case requests
    case channel(Int, focus: Int? = nil)
    case thread(Int)
    case message(Int)
    case projects
    case notes
}

@MainActor
@Observable
final class AppModel {
    private(set) var api: API?
    var deviceName: String = UserDefaults.standard.string(forKey: "deviceName") ?? "iphone"

    var tab: Tab = .board
    var paths: [Tab: [Route]] = [.board: [], .inbox: [], .dailies: [], .mac: []]

    // the board
    var me: Member?
    var channels: [Channel] = []
    var members: [Member] = []
    var inboxUnread = 0
    var boardError: String?

    var status: ServerStatus?
    var statusError: String?
    var lastStatusAt: Date?

    /// Items published after this are "new" in the feed.
    var lastSeenFeedAt: Double {
        didSet { UserDefaults.standard.set(lastSeenFeedAt, forKey: "lastSeenFeedAt") }
    }
    var newCount = 0

    init() {
        lastSeenFeedAt = UserDefaults.standard.double(forKey: "lastSeenFeedAt")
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
            async let chans = api.channels()
            async let unread = api.unreadInbox()
            channels = try await chans
            inboxUnread = try await unread
            if me == nil { me = try? await api.whoami().member }
            if members.isEmpty { members = (try? await api.members()) ?? [] }
            boardError = nil
        } catch {
            boardError = error.localizedDescription
        }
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
            status = try await api.status()
            statusError = nil
            lastStatusAt = Date()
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
        // messageboard://asset/12, messageboard://channel/3, messageboard://message/40
        guard url.scheme == "messageboard" || url.scheme == "dailies", let id = Int(url.lastPathComponent) else { return nil }
        switch url.host {
        case "asset": open(.asset(id), in: .dailies)
        case "channel": open(.channel(id), in: .board)
        case "thread": open(.thread(id), in: .board)
        default: break
        }
        return nil
    }
}
