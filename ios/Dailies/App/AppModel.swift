import Foundation
import Observation
import SwiftUI

enum Tab: String, Hashable {
    case feed, projects, notes, mac
}

enum Route: Hashable {
    case asset(Int, seek: Double? = nil)
    case project(ProjectRef)
    case assetFolder(ProjectRef, String)
    case folder(String)
    case requests
}

@MainActor
@Observable
final class AppModel {
    private(set) var api: API?
    var deviceName: String = UserDefaults.standard.string(forKey: "deviceName") ?? "iphone"

    var tab: Tab = .feed
    var paths: [Tab: [Route]] = [.feed: [], .projects: [], .notes: [], .mac: []]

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
              comps.scheme == "dailies", comps.host == "pair" else { return nil }
        let q = Dictionary((comps.queryItems ?? []).map { ($0.name, $0.value ?? "") }, uniquingKeysWith: { first, _ in first })
        guard let s = q["url"], let url = URL(string: s), let token = q["token"], !token.isEmpty else { return nil }
        return (url, token, q["name"])
    }

    func unpair() {
        UserDefaults.standard.removeObject(forKey: "serverURL")
        Keychain.delete("token")
        api = nil
        status = nil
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
        // dailies://asset/12
        if url.scheme == "dailies", url.host == "asset", let id = Int(url.lastPathComponent) {
            open(.asset(id), in: .feed)
        }
        return nil
    }
}
