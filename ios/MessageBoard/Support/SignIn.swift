import AuthenticationServices
import CryptoKit
import Foundation
import Observation
#if os(macOS)
import AppKit
#endif

// Sign in with Pointman (channel 9927, shipwright's API shape [10443]): one WorkOS session per device, from
// AuthKit's hosted pages, and a short grant from api.pointman.ai for the workspace you pick, which its core
// trades for the same app token a QR pairing gets. So cores trust only Pointman's grants and never see a
// WorkOS secret. The session's refresh token stays in the Keychain, so switching workspace later doesn't
// ask again. A self-hosted core skips all of this and pairs as before (Support/Pairing.swift). Shared with the Mac.
//
//   Sign in → AuthKit (web, PKCE) → pointman://auth/callback?code → POST {auth}/user_management/authenticate
//   → GET {accounts}/v1/me → the workspace (a picker if there's more than one)
//   → POST {accounts}/v1/workspaces/{name}/grant {device} → {grant, url}, 2 minutes
//   → CreateApp at {url} {grant, deviceKind, app.name} → {token, member, workspace} → AppModel.pair(url:token:name:)

/// Where Sign in with Pointman goes. From Info.plist: `MBAuthClientID` (the apps' WorkOS client, a public
/// one: PKCE, no secret) and `MBAccountsURL` (api.pointman.ai); `MBAuthURL` only if AuthKit has a domain of
/// its own. With either of the first two empty there's no Sign in button, and the apps pair as before.
struct AccountsConfig: Equatable {
    let clientID: String
    /// api.pointman.ai
    let accounts: URL
    /// AuthKit's API: WorkOS's own unless a custom auth domain stands in for it
    var auth = URL(string: "https://api.workos.com")!

    /// where AuthKit sends you back, caught by the web sheet (the apps' own scheme)
    static let redirect = URL(string: "pointman://auth/callback")!
    static let callbackScheme = "pointman"
    /// where you make a workspace, or invite people to one
    static let console = URL(string: "https://console.pointman.ai")!

    /// Whether a link opens in the browser, never in a page pane: the console's, whose sign-in is the browser's (its
    /// cookies). On the sign-in screen a page pane was behind it, so Open console.pointman.ai did nothing (James,
    /// channel 9793 [12814]).
    static func browserOnly(_ url: URL) -> Bool {
        ["http", "https"].contains(url.scheme?.lowercased() ?? "") && url.host()?.lowercased() == console.host()
    }

    static var current: AccountsConfig? {
        #if DEBUG
        // simulator runs and screenshots against the stand-in (ios/Tools/signin-standin.py): -MBAuthClientID … launch arguments
        let given = [UserDefaults.standard.string(forKey: "MBAuthClientID"), UserDefaults.standard.string(forKey: "MBAccountsURL"),
                     UserDefaults.standard.string(forKey: "MBAuthURL")]
        #else
        let given: [String?] = [nil, nil, nil]
        #endif
        return from(given: given) { Bundle.main.object(forInfoDictionaryKey: $0) as? String }
    }

    /// The config from launch arguments first, then the app's Info.plist (`info`): none, so no Sign in button, until
    /// both a client ID and api.pointman.ai's URL are set.
    static func from(given: [String?], info: (String) -> String?) -> AccountsConfig? {
        func value(_ key: String, _ given: String?) -> String? {
            if let given, !given.isEmpty { return given }
            let set = info(key)?.trimmingCharacters(in: .whitespaces)
            return set?.isEmpty == false ? set : nil
        }
        guard let id = value("MBAuthClientID", given[0]), let accounts = value("MBAccountsURL", given[1]).flatMap(URL.init(string:))
        else { return nil }
        var config = AccountsConfig(clientID: id, accounts: accounts)
        if let auth = value("MBAuthURL", given[2]).flatMap(URL.init(string:)) { config.auth = auth }
        return config
    }
}

/// PKCE (RFC 7636): a secret the app keeps (the verifier), its hash in the sign-in link (the challenge), and a
/// state the callback has to bring back.
struct PKCE {
    let verifier: String
    let state: String
    var challenge: String { Self.base64URL(Data(SHA256.hash(data: Data(verifier.utf8)))) }

    init(verifier: String = PKCE.random(32), state: String = PKCE.random(16)) {
        self.verifier = verifier
        self.state = state
    }

    static func random(_ bytes: Int) -> String {
        var gen = SystemRandomNumberGenerator()
        return base64URL(Data((0..<bytes).map { _ in UInt8.random(in: .min ... .max, using: &gen) }))
    }

    static func base64URL(_ data: Data) -> String {
        data.base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }
}

/// You, as api.pointman.ai has you.
struct AccountUser: Codable, Equatable {
    let id: String
    let email: String
    var name: String?
}

/// A workspace you're in: its core's address, your role there, and whether it's ready yet.
struct AccountWorkspace: Codable, Equatable, Hashable, Identifiable {
    let name: String
    let url: URL
    var role: String?
    /// "creating" while its core is being made, then "ready"
    var state: String?
    var id: String { name }
    var ready: Bool { state == nil || state == "ready" }

    /// Its core is the one at `url`, the core an app's signed in to: same host, same port.
    func isCore(_ url: URL?) -> Bool {
        guard let url else { return false }
        return url.host() == self.url.host() && url.port == self.url.port
    }
}

/// pointman://workspace/<name>?url=<its core>, the console's Open (channel 9793 [10687]): the app, signed in to the
/// workspace api.pointman.ai's /v1/me calls <name>. Already signed in to its core, it says so and asks nothing
/// (AppModel.openWorkspace; James, channel 9927 [10914]). Otherwise, signed out, the first screen signs in straight
/// into it; signed in, Switch Workspace does (SignInViews.swift).
struct WorkspaceLink: Identifiable, Equatable {
    let name: String
    /// its core's address, as the console has it from /v1/me: only compared with the core this app's on, never called
    var url: URL?
    var id: String { name }

    /// The link's workspace, if it's one: a name as api.pointman.ai gives them (cloud/names.py, a DNS label).
    init?(_ url: URL) {
        guard url.scheme?.lowercased() == AccountsConfig.callbackScheme, url.host()?.lowercased() == "workspace",
              url.pathComponents.count == 2 else { return nil }
        let name = url.pathComponents[1].lowercased()
        guard (3...30).contains(name.count), name.first?.isLetter == true, name.last != "-", !name.contains("--"),
              name.allSatisfy({ ("a"..."z").contains($0) || ("0"..."9").contains($0) || $0 == "-" }) else { return nil }
        self.name = name
        let core = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?.first { $0.name == "url" }?.value
        self.url = core.flatMap(URL.init(string:)).flatMap { ["http", "https"].contains($0.scheme?.lowercased()) && $0.host() != nil ? $0 : nil }
    }

    /// The link's core is `current`, the one this app's signed in to: same host, same port. A link without one never is.
    func isCore(_ current: URL?) -> Bool {
        guard let url else { return false }
        return AccountWorkspace(name: name, url: url).isCore(current)
    }
}

/// What this device keeps of its sign-in, in the Keychain: the refresh token, and whose it is.
struct AccountSession: Codable, Equatable {
    var refresh: String
    var email: String
    var name: String?
}

/// Where the session is kept: the Keychain in the apps, memory in tests (which never touch the Keychain).
protocol AccountStore: AnyObject {
    func load() -> AccountSession?
    func save(_ session: AccountSession)
    func clear()
}

final class KeychainAccountStore: AccountStore {
    static let shared = KeychainAccountStore()
    private let key = "pointman-account"

    func load() -> AccountSession? {
        Keychain.get(key).flatMap { try? JSONDecoder().decode(AccountSession.self, from: Data($0.utf8)) }
    }

    func save(_ session: AccountSession) {
        guard let data = try? JSONEncoder().encode(session) else { return }
        Keychain.set(String(decoding: data, as: UTF8.self), for: key)
    }

    func clear() { Keychain.delete(key) }
}

final class MemoryAccountStore: AccountStore {
    var session: AccountSession?
    init(_ session: AccountSession? = nil) { self.session = session }
    func load() -> AccountSession? { session }
    func save(_ session: AccountSession) { self.session = session }
    func clear() { session = nil }
}

/// The calls: AuthKit's code and refresh trades, api.pointman.ai, and a core's grant. Errors are
/// `BoardV1.Failure`s with the server's code: a core's 401 `grant_expired` (used, or past its 2 minutes), 404
/// `not_found` (a workspace you're not in), 409 `not_ready` (one still being made), WorkOS's 400 `invalid_grant` (a
/// refresh token it no longer takes); shipwright, 9927 [10452], [10458].
struct Accounts {
    let config: AccountsConfig
    /// one request out (tests: the stand-in, in memory)
    var send: @Sendable (URLRequest) async throws -> (Data, URLResponse) = { try await Wire.shared.data(for: $0) }

    /// This device, as the grant names it: the name Settings › Apps shows, and its kind (as /v1/me/devices has it).
    struct Device: Equatable {
        let name: String
        let kind: String
        static var this: Device { Device(name: Pairing.deviceName, kind: DeviceRegistration.kind) }
        var json: [String: Any] { ["name": name, "kind": kind] }
    }

    /// An access token (minutes) and the refresh token that gets the next one.
    struct Tokens: Equatable {
        let access: String
        let refresh: String
        let user: AccountUser
    }

    struct Me: Codable, Equatable {
        let user: AccountUser
        let workspaces: [AccountWorkspace]
        /// may make a workspace: a verified email, and room (sign-up is open; James, channel 9927 [11582])
        var canCreate: Bool?
        /// every place is taken: asking puts you on the waitlist (`POST /v1/workspaces` is 503 `full`)
        var full: Bool?

        enum CodingKeys: String, CodingKey {
            case user, workspaces, full
            case canCreate = "can_create"
        }
    }

    struct Grant: Codable, Equatable {
        let grant: String
        let url: URL
    }

    /// AuthKit's page, asking for a code for this client, with the PKCE challenge.
    func authorizeURL(_ pkce: PKCE) -> URL {
        var comps = URLComponents(url: config.auth.appending(path: "user_management/authorize"), resolvingAgainstBaseURL: false)!
        comps.queryItems = [
            .init(name: "client_id", value: config.clientID),
            .init(name: "redirect_uri", value: AccountsConfig.redirect.absoluteString),
            .init(name: "response_type", value: "code"),
            .init(name: "provider", value: "authkit"),
            .init(name: "code_challenge", value: pkce.challenge),
            .init(name: "code_challenge_method", value: "S256"),
            .init(name: "state", value: pkce.state),
        ]
        return comps.url!
    }

    /// The code AuthKit sent back, if the callback is the one this sign-in asked for.
    static func code(in callback: URL, state: String) throws -> String {
        let q = Dictionary((URLComponents(url: callback, resolvingAgainstBaseURL: false)?.queryItems ?? [])
            .map { ($0.name, $0.value ?? "") }, uniquingKeysWith: { first, _ in first })
        if let error = q["error"] {
            throw BoardV1.Failure(status: 0, code: error, message: q["error_description"] ?? "The sign-in page said: \(error).")   // error-words: the page's code, a string
        }
        guard q["state"] == state else {
            throw BoardV1.Failure(status: 0, code: "state", message: "That sign-in was for another request. Try again.")
        }
        guard let code = q["code"], !code.isEmpty else {
            throw BoardV1.Failure(status: 0, code: "no_code", message: "The sign-in page didn't send a code back. Try again.")
        }
        return code
    }

    func exchange(code: String, verifier: String) async throws -> Tokens {
        try await authenticate(["grant_type": "authorization_code", "code": code, "code_verifier": verifier])
    }

    /// A new access token for a kept refresh token, and the next refresh token (WorkOS turns them over).
    func refresh(_ token: String) async throws -> Tokens {
        try await authenticate(["grant_type": "refresh_token", "refresh_token": token])
    }

    private func authenticate(_ body: [String: Any]) async throws -> Tokens {
        struct Out: Decodable {
            struct User: Decodable { let id: String; let email: String; let first_name: String?; let last_name: String? }
            let access_token: String
            let refresh_token: String
            let user: User
        }
        var body = body
        body["client_id"] = config.clientID
        let out: Out = try await call("POST", config.auth.appending(path: "user_management/authenticate"), body)
        let name = [out.user.first_name, out.user.last_name].compactMap { $0 }.joined(separator: " ")
        return Tokens(access: out.access_token, refresh: out.refresh_token,
                      user: AccountUser(id: out.user.id, email: out.user.email, name: name.isEmpty ? nil : name))
    }

    func me(access: String) async throws -> Me {
        try await call("GET", config.accounts.appending(path: "v1/me"), nil, bearer: access)
    }

    func grant(_ workspace: String, device: Device, access: String) async throws -> Grant {
        try await call("POST", config.accounts.appending(path: "v1/workspaces/\(workspace)/grant"), ["device": device.json], bearer: access)
    }

    /// The grant traded at the workspace's core for this device's app token, already paired (no Let in): CreateApp,
    /// which takes no token, with the device's name and kind.
    func redeem(_ grant: Grant, device: Device) async throws -> String {
        let body = Components.Schemas.CreateAppRequest(app: .init(name: device.name), deviceKind: BoardV1.enumValue(device.kind, "KIND_"),
                                                       grant: grant.grant)
        let core = BoardV1.typed.isEmpty ? grant.url : grant.url.appending(path: BoardV1.typed)
        let made = try BoardV1.decode(Components.Schemas.CreateAppResponse.self,
                                      from: try await data("POST", core.appending(path: "v1/me/apps"), BoardV1.protoEncoder.encode(body)))
        guard let token = made.token, !token.isEmpty else {
            throw BoardV1.Failure(status: 0, code: "no_token", message: "The board didn't give this device a token. Try again.")
        }
        return token
    }

    private func call<T: Decodable>(_ method: String, _ url: URL, _ body: [String: Any]?, bearer: String? = nil) async throws -> T {
        let sent = try body.map { try JSONSerialization.data(withJSONObject: $0) }
        return try JSONDecoder().decode(T.self, from: try await data(method, url, sent, bearer: bearer))
    }

    /// One request out with its JSON body, the answer's bytes once it's a success, else the server's error.
    private func data(_ method: String, _ url: URL, _ body: Data?, bearer: String? = nil) async throws -> Data {
        var req = URLRequest(url: url)
        req.httpMethod = method
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        if let bearer { req.setValue("Bearer \(bearer)", forHTTPHeaderField: "Authorization") }
        if let body {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = body
        }
        let (data, response) = try await send(req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else { throw Self.failure(status, data) }
        return data
    }

    /// Ours say `{"error": {"code", "message"}}` (as core does); WorkOS says `{"error", "error_description"}`.
    static func failure(_ status: Int, _ data: Data) -> BoardV1.Failure {
        let json = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        if let error = json?["error"] as? [String: Any] {
            return BoardV1.Failure(status: status, code: error["code"] as? String ?? "\(status)",
                                   message: error["message"] as? String ?? "The server said \(status).")
        }
        let code = json?["error"] as? String ?? json?["code"] as? String ?? (status == 401 ? "unauthorized" : "\(status)")
        let message = json?["error_description"] as? String ?? json?["message"] as? String ?? "The server said \(status)."
        return BoardV1.Failure(status: status, code: code, message: message)
    }
}

/// Sign in with Pointman, step by step, for the screens to draw (Support/SignInViews.swift). The last step signs
/// the app in to the workspace's core with `signIn`, which is AppModel.pair(url:token:name:): the same token
/// storage and server as a QR pairing.
@MainActor @Observable
final class SignInFlow {
    enum Step: Equatable {
        case start
        /// AuthKit's page is open, or its code is being traded
        case signingIn
        /// your workspaces, from api.pointman.ai
        case loading
        case picking([AccountWorkspace])
        case joining(AccountWorkspace)
        case signedIn(AccountWorkspace)
    }

    enum Problem: Equatable {
        /// in no workspace, and we're full: the console puts you on the waitlist
        case full(email: String?)
        /// in no workspace, and this account's email isn't verified, so it can't make one yet
        case unverified(email: String?)
        /// in no workspace yet, but may make one
        case noWorkspaces(email: String)
        /// a link named a workspace this account isn't in (pointman://workspace/<name>)
        case notIn(workspace: String, email: String?)
        /// the grant ran out before the core took it, twice
        case expired
        case failed(String)
    }

    /// AuthKit's page in a web sheet: the sign-in link in, the callback it ended on out (ASWebAuthenticationSession)
    typealias Web = @MainActor (URL) async throws -> URL
    /// signs the app in to a core with its token, as a QR pairing does
    typealias Pair = @MainActor (URL, String, String) async throws -> Void

    private(set) var step: Step = .start
    private(set) var problem: Problem?
    /// who you're signed in as, once api.pointman.ai has said
    private(set) var user: AccountUser?
    private(set) var workspaces: [AccountWorkspace] = []

    let accounts: Accounts
    let store: AccountStore
    let device: Accounts.Device
    /// the core this app's signed in to now, if any: a link to its workspace joins nothing
    var current: URL?
    private let pair: Pair
    /// the WorkOS access token: in memory only, for minutes
    private var access: String?

    init(accounts: Accounts, store: AccountStore = KeychainAccountStore.shared, device: Accounts.Device = .this, pair: @escaping Pair) {
        self.accounts = accounts
        self.store = store
        self.device = device
        self.pair = pair
    }

    /// This device kept a session: switching workspace won't open the web page.
    var kept: AccountSession? { store.load() }
    var busy: Bool {
        switch step {
        case .signingIn, .loading, .joining: true
        default: false
        }
    }

    /// Sign in: AuthKit's page unless this device kept a session that still works, then your workspaces, then
    /// straight into the one you have, or the picker. `into`: the workspace a link named (WorkspaceLink), joined
    /// with no picker.
    func start(web: Web, into name: String? = nil) async {
        problem = nil
        do {
            if kept != nil { step = .loading }
            if !(try await refreshKept()) {
                step = .signingIn
                let pkce = PKCE()
                let callback = try await web(accounts.authorizeURL(pkce))
                let code = try Accounts.code(in: callback, state: pkce.state)
                keep(try await accounts.exchange(code: code, verifier: pkce.verifier))
            }
            try await loadWorkspaces(into: name)
        } catch {
            fail(error)
        }
    }

    /// Your workspaces again, with the kept session (Settings › Switch Workspace); the web page only if it's gone.
    func reload(web: Web, into name: String? = nil) async {
        problem = nil
        do {
            if access == nil {
                step = .loading
                if !(try await refreshKept()) { return await start(web: web, into: name) }
            }
            try await loadWorkspaces(pickAlone: false, into: name)
        } catch {
            fail(error)
        }
    }

    /// Use Another Account: signed out of this one, then AuthKit's page again, still into the workspace a link
    /// named if this account wasn't in it.
    func another(web: Web) async {
        var into: String?
        if case .notIn(let name, _) = problem { into = name }
        forget()
        await start(web: web, into: into)
    }

    /// Into a workspace: a grant from api.pointman.ai, traded at its core for this device's token. A grant that
    /// ran out on the way (they last 2 minutes) is asked for once more.
    func join(_ workspace: AccountWorkspace) async {
        problem = nil
        step = .joining(workspace)
        do {
            var asked = 0
            while true {
                asked += 1
                let grant = try await withAccess { [accounts, device] in try await accounts.grant(workspace.name, device: device, access: $0) }
                do {
                    let token = try await accounts.redeem(grant, device: device)
                    try await pair(grant.url, token, device.name)
                    step = .signedIn(workspace)
                    return
                } catch let failure as BoardV1.Failure where failure.code == "grant_expired" && asked < 2 {
                    continue
                }
            }
        } catch {
            fail(error)
        }
    }

    /// Back to the start, signed out of the account too (Use Another Account, Sign Out): the next sign-in opens
    /// AuthKit's page.
    func forget() {
        store.clear()
        access = nil
        user = nil
        workspaces = []
        problem = nil
        step = .start
    }

    /// Dismissed the picker without picking.
    func cancel() {
        guard !busy else { return }
        step = .start
    }

    private func loadWorkspaces(pickAlone: Bool = true, into name: String? = nil) async throws {
        step = .loading
        let me = try await withAccess { [accounts] in try await accounts.me(access: $0) }
        user = me.user
        workspaces = me.workspaces
        if let name {
            // a link's workspace: no picker unless you're not in it, or it isn't ready
            guard let workspace = me.workspaces.first(where: { $0.name == name }) else {
                problem = .notIn(workspace: name, email: me.user.email)
                step = me.workspaces.isEmpty ? .start : .picking(me.workspaces)
                return
            }
            if workspace.isCore(current) {
                step = .signedIn(workspace)              // in it already
            } else if workspace.ready {
                await join(workspace)
            } else {
                problem = .failed("\(name) is still being set up. Try again in a minute.")
                step = .picking(me.workspaces)
            }
        } else if me.workspaces.isEmpty {
            // in none: make one in the console, unless we're full (the waitlist) or the email isn't verified yet
            problem = me.canCreate == true ? .noWorkspaces(email: me.user.email)
                : me.full == true ? .full(email: me.user.email) : .unverified(email: me.user.email)
            step = .start
        } else if pickAlone, me.workspaces.count == 1, me.workspaces[0].ready {
            await join(me.workspaces[0])                 // one workspace: no picker
        } else {
            step = .picking(me.workspaces)
        }
    }

    /// True once a kept session gave a new access token; false (and the session forgotten) if WorkOS no longer
    /// takes it. Network failures throw, keeping it. The step stays as it was: a refresh while joining is still joining.
    private func refreshKept() async throws -> Bool {
        guard let kept = store.load() else { return false }
        do {
            keep(try await accounts.refresh(kept.refresh))
            return true
        } catch let failure as BoardV1.Failure where (400..<500).contains(failure.status) {
            store.clear()
            return false
        }
    }

    /// A call to api.pointman.ai with the access token, refreshed once if it had run out.
    private func withAccess<T>(_ call: (String) async throws -> T) async throws -> T {
        guard let token = access else { throw BoardV1.Failure(status: 401, code: "unauthorized", message: "Sign in again.") }
        do {
            return try await call(token)
        } catch let failure as BoardV1.Failure where failure.status == 401 {
            guard try await refreshKept(), let again = access else { throw failure }
            return try await call(again)
        }
    }

    private func keep(_ tokens: Accounts.Tokens) {
        access = tokens.access
        user = user ?? tokens.user
        store.save(AccountSession(refresh: tokens.refresh, email: tokens.user.email, name: tokens.user.name))
    }

    private func fail(_ error: Error) {
        if Self.cancelled(error) {
            step = workspaces.isEmpty || access == nil ? .start : .picking(workspaces)
            return
        }
        let failure = error as? BoardV1.Failure
        switch failure?.code {
        case "email_unverified": problem = .unverified(email: user?.email)
        case "grant_expired": problem = .expired
        case "not_ready": problem = .failed("That workspace is still being set up. Try again in a minute.")
        default: problem = .failed(failure?.message ?? LoadFailure(error).message)
        }
        step = workspaces.count > 1 && access != nil ? .picking(workspaces) : .start
    }

    /// The web sheet closed without signing in (Cancel), or the task was stopped: no problem to show.
    static func cancelled(_ error: Error) -> Bool {
        error is CancellationError || (error as? ASWebAuthenticationSessionError)?.code == .canceledLogin
    }
}

/// The Mac's way to AuthKit's page: your default browser, not Apple's web sheet, which keeps Safari's cookies, so a
/// session you'd signed in to at the console in Opera asked again (James, channel 9927 [10914]; shipwright, [10918]).
/// The page opens in the browser (RFC 8252, PKCE as before) and AuthKit's pointman://auth/callback comes back
/// through the app's own link handling (Navigator.handle), to the sign-in waiting for it by its `state`. A callback
/// no sign-in is waiting for (an older one's, or one this app never asked for) is dropped. The verifier never leaves
/// SignInFlow.start. Platform-neutral so the iPhone's tests run it; only the Mac signs in this way.
@MainActor @Observable
final class BrowserSignIn {
    /// opens a page in the default browser (the Mac: NSWorkspace; tests and harnesses: a stand-in browser)
    @ObservationIgnored var open: @MainActor (URL) -> Bool
    /// how long the browser has to come back before the sign-in stops, saying so
    @ObservationIgnored var timeout: Duration
    /// the sign-in waiting for the browser: its state, and where its callback goes
    private var pending: (state: String, back: CheckedContinuation<URL, Error>)?
    @ObservationIgnored private var timer: Task<Void, Never>?

    init(timeout: Duration = .seconds(600), open: @escaping @MainActor (URL) -> Bool) {
        self.timeout = timeout
        self.open = open
    }

    /// A sign-in's waiting for the browser: "Finish signing in in your browser…", with Cancel.
    var waiting: Bool { pending != nil }

    /// AuthKit's page in the browser, and the callback it ended on once it's back: the Mac's SignInFlow.Web.
    func web(_ url: URL) async throws -> URL {
        guard let state = Self.state(in: url) else {
            throw BoardV1.Failure(status: 0, code: "state", message: "That sign-in link has no state. Try again.")
        }
        cancel()                                         // one at a time: a sign-in still waiting gives way
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { back in
                pending = (state, back)
                timer = Task { @MainActor [weak self, timeout] in
                    try? await Task.sleep(for: timeout)
                    guard !Task.isCancelled else { return }
                    self?.finish(state, .failure(BoardV1.Failure(status: 0, code: "timed_out",
                        message: "Your browser didn't finish signing in, so Pointman stopped waiting. Try again.")))
                }
                if !open(url) {
                    finish(state, .failure(BoardV1.Failure(status: 0, code: "no_browser", message: "Pointman couldn't open your browser to sign in.")))
                }
            }
        } onCancel: {
            Task { @MainActor in self.finish(state, .failure(CancellationError())) }
        }
    }

    /// A link the app was handed: true if it's AuthKit's callback, so nothing else opens it. It goes to the sign-in
    /// waiting with its state; any other is dropped.
    func take(_ url: URL) -> Bool {
        let redirect = AccountsConfig.redirect
        guard url.scheme?.lowercased() == redirect.scheme, url.host()?.lowercased() == redirect.host(), url.path == redirect.path
        else { return false }
        if let state = Self.state(in: url) { finish(state, .success(url)) }
        return true
    }

    /// Cancel while it waits: the sign-in stops with nothing to show, as closing Apple's sheet did.
    func cancel() {
        guard let pending else { return }
        finish(pending.state, .failure(CancellationError()))
    }

    private func finish(_ state: String, _ result: Result<URL, Error>) {
        guard let pending, pending.state == state else { return }
        self.pending = nil
        timer?.cancel()
        timer = nil
        pending.back.resume(with: result)
    }

    private static func state(in url: URL) -> String? {
        URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?.first { $0.name == "state" }?.value.flatMap { $0.isEmpty ? nil : $0 }
    }
}

#if os(macOS)
extension BrowserSignIn {
    /// The Mac's: AuthKit's page in the default browser.
    static let shared = BrowserSignIn { NSWorkspace.shared.open($0) }
}
#endif
