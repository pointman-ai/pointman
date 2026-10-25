import AuthenticationServices
import CryptoKit
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Sign in with Pointman (Support/SignIn.swift) against a stand-in for AuthKit, api.pointman.ai and a core's grant,
/// all in memory: no network, no Keychain (the session is kept in a MemoryAccountStore). Compiled into the Mac's tests too.
@MainActor
final class SignInTests: XCTestCase {
    /// AuthKit, api.pointman.ai and the cores, as shipwright's shape has them (thread 9927 [10443], [10452]).
    final class StandIn: @unchecked Sendable {
        let config = AccountsConfig(clientID: "client_apps", accounts: URL(string: "https://api.accounts.test")!,
                                    auth: URL(string: "https://auth.accounts.test")!)
        var workspaces: [AccountWorkspace]
        var canCreate = false
        var full = false
        /// how many grants, from the first, have run out by the time the core sees them
        var expiredGrants = 0
        /// the access token api.pointman.ai answers 401 to once (it ran out)
        var staleAccess: String?
        /// what was asked, in order: "POST /user_management/authenticate authorization_code", "GET /v1/me", …
        private(set) var asked: [String] = []
        private(set) var webOpened: [URL] = []
        /// the devices the grants were for
        private(set) var devices: [[String: String]] = []
        /// what each core's CreateApp named the device: its app's name, and its kind
        private(set) var apps: [[String: String]] = []

        private var challenges: [String: String] = [:]   // code → the challenge it was asked with
        private var refreshes: Set<String> = []
        private var accesses: Set<String> = []
        private var grants: [String: URL] = [:]
        private var grantsMade = 0
        private var n = 0
        private let lock = NSLock()

        init(workspaces: [AccountWorkspace]) { self.workspaces = workspaces }

        static func workspace(_ name: String, state: String = "ready", role: String = "owner") -> AccountWorkspace {
            AccountWorkspace(name: name, url: URL(string: "https://\(name).cores.test")!, role: role, state: state)
        }

        /// A refresh token WorkOS would take, as a device that signed in before kept it.
        func keptRefresh() -> String { lock.withLock { next("rt", into: &refreshes) } }

        var accounts: Accounts {
            var accounts = Accounts(config: config)
            accounts.send = { [self] in try answer($0) }
            return accounts
        }

        /// AuthKit's page: you sign in, and it sends you back with a code for this challenge.
        func web(_ url: URL) async throws -> URL {
            webOpened.append(url)
            let q = Dictionary(uniqueKeysWithValues: (URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []).map { ($0.name, $0.value ?? "") })
            let code = lock.withLock { () -> String in
                n += 1
                challenges["code\(n)"] = q["code_challenge"]
                return "code\(n)"
            }
            return URL(string: "\(q["redirect_uri"]!)?code=\(code)&state=\(q["state"]!)")!
        }

        private func next(_ prefix: String, into set: inout Set<String>) -> String {
            n += 1
            set.insert("\(prefix)\(n)")
            return "\(prefix)\(n)"
        }

        private func answer(_ req: URLRequest) throws -> (Data, URLResponse) {
            try lock.withLock {
                let url = req.url!
                let body = req.httpBody.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] } ?? [:]
                let bearer = req.value(forHTTPHeaderField: "Authorization")?.replacingOccurrences(of: "Bearer ", with: "")
                let line = "\(req.httpMethod ?? "GET") \(url.path)"
                func reply(_ status: Int, _ json: Any) throws -> (Data, URLResponse) {
                    (try JSONSerialization.data(withJSONObject: json), HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/2", headerFields: nil)!)
                }
                func fail(_ status: Int, _ code: String) throws -> (Data, URLResponse) {
                    try reply(status, ["error": ["code": code, "message": "stand-in: \(code)"]])
                }
                func tokens() throws -> (Data, URLResponse) {
                    try reply(200, ["access_token": next("at", into: &accesses), "refresh_token": next("rt", into: &refreshes),
                                    "user": ["id": "user_01", "email": "james@example.com", "first_name": "James", "last_name": "Briggs"]])
                }

                if url.host() == config.auth.host() {
                    let grant = body["grant_type"] as? String ?? ""
                    asked.append("\(line) \(grant)")
                    guard url.path == "/user_management/authenticate", body["client_id"] as? String == config.clientID else { return try fail(404, "not_found") }
                    switch grant {
                    case "authorization_code":
                        guard let code = body["code"] as? String, let challenge = challenges.removeValue(forKey: code),
                              let verifier = body["code_verifier"] as? String,
                              PKCE(verifier: verifier).challenge == challenge else {
                            return try reply(400, ["error": "invalid_grant", "error_description": "stand-in: that code or verifier"])
                        }
                        return try tokens()
                    case "refresh_token":
                        guard let old = body["refresh_token"] as? String, refreshes.remove(old) != nil else {
                            return try reply(400, ["error": "invalid_grant", "error_description": "stand-in: refresh token not valid"])
                        }
                        return try tokens()
                    default:
                        return try fail(400, "unsupported_grant_type")
                    }
                }
                asked.append(line)
                if url.host() == config.accounts.host() {
                    guard let bearer, accesses.contains(bearer) else { return try fail(401, "unauthorized") }
                    if bearer == staleAccess {
                        staleAccess = nil
                        accesses.remove(bearer)
                        return try fail(401, "unauthorized")
                    }
                    if url.path == "/v1/me" {
                        let list = try workspaces.map { try JSONSerialization.jsonObject(with: JSONEncoder().encode($0)) }
                        return try reply(200, ["user": ["id": "user_01", "email": "james@example.com", "name": "James Briggs"],
                                               "workspaces": list, "can_create": canCreate, "full": full])
                    }
                    let parts = url.path.split(separator: "/")
                    if req.httpMethod == "POST", parts.count == 4, parts[1] == "workspaces", parts[3] == "grant" {
                        guard let ws = workspaces.first(where: { $0.name == parts[2] }) else { return try fail(404, "not_found") }
                        devices.append(body["device"] as? [String: String] ?? [:])
                        grantsMade += 1
                        let grant = "grant\(grantsMade)"
                        grants[grant] = grantsMade <= expiredGrants ? nil : ws.url
                        return try reply(200, ["grant": grant, "url": ws.url.absoluteString])
                    }
                    return try fail(404, "not_found")
                }
                // a workspace's core: CreateApp (the typed JSON), with no token
                guard url.path == Typed.v1("/me/apps"), bearer == nil, let grant = body["grant"] as? String,
                      let name = (body["app"] as? [String: Any])?["name"] as? String, let kind = body["deviceKind"] as? String
                else { return try fail(404, "not_found") }
                apps.append(["name": name, "kind": kind])
                guard let aud = grants.removeValue(forKey: grant), aud.host() == url.host() else { return try fail(401, "grant_expired") }
                return try reply(201, ["token": "mb_app_\(url.host()!.split(separator: ".")[0])",
                                       "app": ["id": ["value": "app_9"], "name": name, "current": true, "lastUsedAt": "2026-10-24T05:00:00Z"],
                                       "member": ["id": ["value": "mem_1"], "handle": "james"], "workspace": ["value": "ws_1"]])
            }
        }
    }

    /// What signing in to a core did: as AppModel.pair(url:token:name:) would have been called.
    final class Paired {
        var calls: [(url: URL, token: String, name: String)] = []
    }

    private func flow(_ standIn: StandIn, store: MemoryAccountStore = MemoryAccountStore()) -> (SignInFlow, Paired) {
        let paired = Paired()
        let flow = SignInFlow(accounts: standIn.accounts, store: store, device: .init(name: "James's iPhone", kind: "mobile")) { url, token, name in
            paired.calls.append((url, token, name))
        }
        return (flow, paired)
    }

    // MARK: the flow

    func testOneWorkspaceSignsStraightIn() async throws {
        let standIn = StandIn(workspaces: [StandIn.workspace("james")])
        let store = MemoryAccountStore()
        let (flow, paired) = flow(standIn, store: store)
        await flow.start(web: standIn.web)

        XCTAssertEqual(flow.step, .signedIn(StandIn.workspace("james")), "one workspace: no picker")
        XCTAssertNil(flow.problem)
        XCTAssertEqual(paired.calls.count, 1)
        XCTAssertEqual(paired.calls.first?.url, URL(string: "https://james.cores.test"))
        XCTAssertEqual(paired.calls.first?.token, "mb_app_james")
        XCTAssertEqual(paired.calls.first?.name, "James's iPhone")
        XCTAssertEqual(standIn.asked, ["POST /user_management/authenticate authorization_code", "GET /v1/me",
                                       "POST /v1/workspaces/james/grant", "POST \(Typed.v1("/me/apps"))"])
        XCTAssertEqual(standIn.devices, [["name": "James's iPhone", "kind": "mobile"]])
        XCTAssertEqual(standIn.apps, [["name": "James's iPhone", "kind": "KIND_MOBILE"]], "the core names this device as the grant did")
        XCTAssertEqual(store.session?.email, "james@example.com", "the session is kept, so switching later doesn't ask again")
        XCTAssertEqual(store.session?.name, "James Briggs")
        XCTAssertNotNil(store.session?.refresh)
    }

    func testSeveralWorkspacesAskWhichOne() async throws {
        let all = [StandIn.workspace("james"), StandIn.workspace("aurelio", role: "member"), StandIn.workspace("lab", state: "creating")]
        let standIn = StandIn(workspaces: all)
        let (flow, paired) = flow(standIn)
        await flow.start(web: standIn.web)

        XCTAssertEqual(flow.step, .picking(all))
        XCTAssertTrue(flow.picking)
        XCTAssertEqual(flow.user?.email, "james@example.com")
        XCTAssertTrue(paired.calls.isEmpty, "nothing joined until you pick")
        XCTAssertFalse(all[2].ready, "one still being made can't be picked yet")

        await flow.join(all[1])
        XCTAssertEqual(flow.step, .signedIn(all[1]))
        XCTAssertEqual(paired.calls.map(\.url), [URL(string: "https://aurelio.cores.test")!])
        XCTAssertEqual(paired.calls.map(\.token), ["mb_app_aurelio"])
    }

    func testOneWorkspaceStillBeingMadeIsShownNotJoined() async throws {
        let standIn = StandIn(workspaces: [StandIn.workspace("james", state: "creating")])
        let (flow, paired) = flow(standIn)
        await flow.start(web: standIn.web)
        XCTAssertEqual(flow.step, .picking([StandIn.workspace("james", state: "creating")]))
        XCTAssertTrue(paired.calls.isEmpty)
    }

    func testAGrantThatRanOutIsAskedForOnceMore() async throws {
        let standIn = StandIn(workspaces: [StandIn.workspace("james")])
        standIn.expiredGrants = 1
        let (flow, paired) = flow(standIn)
        await flow.start(web: standIn.web)

        XCTAssertEqual(flow.step, .signedIn(StandIn.workspace("james")))
        XCTAssertNil(flow.problem)
        XCTAssertEqual(paired.calls.count, 1)
        XCTAssertEqual(standIn.asked.filter { $0 == "POST /v1/workspaces/james/grant" }.count, 2, "a new grant for the one that ran out")
    }

    func testGrantsThatKeepRunningOutSaySo() async throws {
        let standIn = StandIn(workspaces: [StandIn.workspace("james")])
        standIn.expiredGrants = 5
        let (flow, paired) = flow(standIn)
        await flow.start(web: standIn.web)

        XCTAssertEqual(flow.problem, .expired)
        XCTAssertEqual(flow.step, .start)
        XCTAssertTrue(paired.calls.isEmpty)
        XCTAssertEqual(standIn.asked.filter { $0 == "POST /v1/workspaces/james/grant" }.count, 2, "asked twice, not forever")
    }

    func testAGrantThatRanOutFromThePickerGoesBackToIt() async throws {
        let all = [StandIn.workspace("james"), StandIn.workspace("aurelio")]
        let standIn = StandIn(workspaces: all)
        standIn.expiredGrants = 5
        let (flow, _) = flow(standIn)
        await flow.start(web: standIn.web)
        await flow.join(all[0])
        XCTAssertEqual(flow.problem, .expired)
        XCTAssertEqual(flow.step, .picking(all), "the picker stays up to try again or pick another")
    }

    /// Sign-up is open (James, thread 9927 [11582]): in no workspace with every place taken, the console's waitlist.
    func testFullPointsToTheWaitlist() async throws {
        let standIn = StandIn(workspaces: [])
        standIn.full = true
        let store = MemoryAccountStore()
        let (flow, paired) = flow(standIn, store: store)
        await flow.start(web: standIn.web)

        XCTAssertEqual(flow.problem, .full(email: "james@example.com"))
        XCTAssertTrue(flow.problem?.offersConsole == true, "the console's waitlist is the way on")
        XCTAssertEqual(flow.step, .start)
        XCTAssertTrue(paired.calls.isEmpty)
        XCTAssertFalse(standIn.asked.contains { $0.hasSuffix("/grant") })

        flow.forget()                                     // Use Another Account
        XCTAssertNil(store.session)
        XCTAssertNil(flow.problem)
        XCTAssertNil(flow.user)
    }

    /// Neither full nor allowed to make one: the email isn't verified yet.
    func testAnUnverifiedEmailSaysSo() async throws {
        let standIn = StandIn(workspaces: [])
        let (flow, _) = flow(standIn)
        await flow.start(web: standIn.web)
        XCTAssertEqual(flow.problem, .unverified(email: "james@example.com"))
        XCTAssertFalse(flow.problem?.offersConsole == true, "nothing to make there until it's verified")
    }

    func testInNoWorkspaceButAllowedToMakeOne() async throws {
        let standIn = StandIn(workspaces: [])
        standIn.canCreate = true
        let (flow, _) = flow(standIn)
        await flow.start(web: standIn.web)
        XCTAssertEqual(flow.problem, .noWorkspaces(email: "james@example.com"))
    }

    func testAnUnverifiedErrorFromTheServerToo() async throws {
        let standIn = StandIn(workspaces: [StandIn.workspace("james")])
        var accounts = standIn.accounts
        let send = accounts.send
        accounts.send = { req in
            guard req.url?.path.hasSuffix("/grant") == true, req.url?.host() == "api.accounts.test" else { return try await send(req) }
            let body = try JSONSerialization.data(withJSONObject: ["error": ["code": "email_unverified", "message": "Verify your email first"]])
            return (body, HTTPURLResponse(url: req.url!, statusCode: 403, httpVersion: nil, headerFields: nil)!)
        }
        let flow = SignInFlow(accounts: accounts, store: MemoryAccountStore(), device: .init(name: "Mac", kind: "desktop")) { _, _, _ in
            XCTFail("never paired")
        }
        await flow.start(web: standIn.web)
        XCTAssertEqual(flow.problem, .unverified(email: "james@example.com"))
        XCTAssertEqual(flow.step, .start)
    }

    func testCancelLeavesNoProblemAndNothingKept() async throws {
        let standIn = StandIn(workspaces: [StandIn.workspace("james")])
        let store = MemoryAccountStore()
        let (flow, paired) = flow(standIn, store: store)
        await flow.start { _ in throw ASWebAuthenticationSessionError(.canceledLogin) }

        XCTAssertEqual(flow.step, .start)
        XCTAssertNil(flow.problem, "closing the web sheet isn't an error")
        XCTAssertNil(store.session)
        XCTAssertTrue(standIn.asked.isEmpty)
        XCTAssertTrue(paired.calls.isEmpty)
    }

    func testCancellingThePickerGoesBack() async throws {
        let all = [StandIn.workspace("james"), StandIn.workspace("aurelio")]
        let standIn = StandIn(workspaces: all)
        let store = MemoryAccountStore()
        let (flow, paired) = flow(standIn, store: store)
        await flow.start(web: standIn.web)
        flow.cancel()
        XCTAssertEqual(flow.step, .start)
        XCTAssertFalse(flow.picking)
        XCTAssertNotNil(store.session, "still signed in to the account: the next Sign in skips the web page")
        XCTAssertTrue(paired.calls.isEmpty)
    }

    func testAKeptSessionSkipsTheWebPage() async throws {
        let standIn = StandIn(workspaces: [StandIn.workspace("james"), StandIn.workspace("aurelio")])
        let kept = standIn.keptRefresh()
        let store = MemoryAccountStore(AccountSession(refresh: kept, email: "james@example.com"))
        let (flow, _) = flow(standIn, store: store)
        await flow.start { _ in
            XCTFail("the web page opened with a session kept")
            throw CancellationError()
        }
        XCTAssertEqual(flow.step, .picking(standIn.workspaces))
        XCTAssertEqual(standIn.asked.first, "POST /user_management/authenticate refresh_token")
        XCTAssertNotEqual(store.session?.refresh, kept, "WorkOS turns refresh tokens over: the new one is kept")
    }

    func testSwitchingWorkspaceUsesTheKeptSession() async throws {
        let all = [StandIn.workspace("james")]
        let standIn = StandIn(workspaces: all)
        let store = MemoryAccountStore(AccountSession(refresh: standIn.keptRefresh(), email: "james@example.com"))
        let (flow, paired) = flow(standIn, store: store)
        await flow.reload { _ in
            XCTFail("no web page")
            throw CancellationError()
        }
        XCTAssertEqual(flow.step, .picking(all), "Settings shows even one workspace, the current one ticked")
        XCTAssertTrue(paired.calls.isEmpty)
    }

    func testARefreshTokenNoLongerTakenOpensTheWebPage() async throws {
        let standIn = StandIn(workspaces: [StandIn.workspace("james")])
        let store = MemoryAccountStore(AccountSession(refresh: "rt_revoked", email: "old@aurelio.ai"))
        let (flow, paired) = flow(standIn, store: store)
        await flow.start(web: standIn.web)
        XCTAssertEqual(standIn.webOpened.count, 1)
        XCTAssertEqual(flow.step, .signedIn(StandIn.workspace("james")))
        XCTAssertEqual(store.session?.email, "james@example.com")
        XCTAssertEqual(paired.calls.count, 1)
    }

    func testAnAccessTokenThatRanOutIsRefreshedOnce() async throws {
        let standIn = StandIn(workspaces: [StandIn.workspace("james"), StandIn.workspace("aurelio")])
        // the flow's step as each request goes out
        final class Seen { var steps: [(String, SignInFlow.Step)] = [] }
        let seen = Seen()
        var accounts = standIn.accounts
        let send = accounts.send
        var flowRef: SignInFlow?
        accounts.send = { req in
            await MainActor.run { if let step = flowRef?.step { seen.steps.append((req.url?.path ?? "", step)) } }
            return try await send(req)
        }
        let flow = SignInFlow(accounts: accounts, store: MemoryAccountStore(), device: .init(name: "Mac", kind: "desktop")) { _, _, _ in }
        flowRef = flow
        await flow.start(web: standIn.web)
        XCTAssertTrue(flow.picking)
        standIn.staleAccess = "at2"                       // the access token the sign-in got (code1, then at2, rt3)
        await flow.join(standIn.workspaces[1])
        XCTAssertEqual(flow.step, .signedIn(standIn.workspaces[1]))
        XCTAssertEqual(Array(standIn.asked.suffix(4)), ["POST /v1/workspaces/aurelio/grant", "POST /user_management/authenticate refresh_token",
                                                         "POST /v1/workspaces/aurelio/grant", "POST \(Typed.v1("/me/apps"))"])
        let refresh = seen.steps.last { $0.0 == "/user_management/authenticate" }
        XCTAssertEqual(refresh?.1, .joining(standIn.workspaces[1]), "a refresh mid-join is still joining: the picker stays up")
    }

    func testAFailedPairingSaysWhy() async throws {
        let standIn = StandIn(workspaces: [StandIn.workspace("james")])
        let flow = SignInFlow(accounts: standIn.accounts, store: MemoryAccountStore(), device: .init(name: "Mac", kind: "desktop")) { _, _, _ in
            throw BoardV1.Failure(status: 403, code: "forbidden", message: "Core didn't take that token.")
        }
        await flow.start(web: standIn.web)
        XCTAssertEqual(flow.problem, .failed("Core didn't take that token."))
        XCTAssertEqual(flow.step, .start)
    }

    // MARK: a workspace's link (pointman://workspace/<name>, the console's Open)

    func testALinkJoinsItsWorkspaceWithNoPicker() async throws {
        let all = [StandIn.workspace("james"), StandIn.workspace("aurelio", role: "member")]
        let standIn = StandIn(workspaces: all)
        let (flow, paired) = flow(standIn)
        await flow.start(web: standIn.web, into: "aurelio")

        XCTAssertEqual(flow.step, .signedIn(all[1]), "two workspaces, but the link named one: no picker")
        XCTAssertFalse(flow.picking)
        XCTAssertNil(flow.problem)
        XCTAssertEqual(paired.calls.map(\.url), [URL(string: "https://aurelio.cores.test")!])
        XCTAssertEqual(standIn.asked, ["POST /user_management/authenticate authorization_code", "GET /v1/me",
                                       "POST /v1/workspaces/aurelio/grant", "POST \(Typed.v1("/me/apps"))"])
    }

    func testALinkToTheWorkspaceThisAppIsInJoinsNothing() async throws {
        let standIn = StandIn(workspaces: [StandIn.workspace("james"), StandIn.workspace("aurelio")])
        let store = MemoryAccountStore(AccountSession(refresh: standIn.keptRefresh(), email: "james@example.com"))
        let (flow, paired) = flow(standIn, store: store)
        flow.current = URL(string: "https://james.cores.test/")       // the core this app's signed in to
        await flow.reload(web: { _ in
            XCTFail("no web page with a session kept")
            throw CancellationError()
        }, into: "james")

        XCTAssertEqual(flow.step, .signedIn(StandIn.workspace("james")), "in it already: Switch Workspace closes, saying so")
        XCTAssertNil(flow.problem)
        XCTAssertTrue(paired.calls.isEmpty, "not paired again: no second device on the core")
        XCTAssertFalse(standIn.asked.contains { $0.hasSuffix("/grant") }, "no grant asked for")
    }

    func testALinkFromAnotherWorkspaceSwitchesWithTheKeptSession() async throws {
        let all = [StandIn.workspace("james"), StandIn.workspace("aurelio")]
        let standIn = StandIn(workspaces: all)
        let store = MemoryAccountStore(AccountSession(refresh: standIn.keptRefresh(), email: "james@example.com"))
        let (flow, paired) = flow(standIn, store: store)
        flow.current = all[0].url
        await flow.reload(web: { _ in
            XCTFail("no web page with a session kept")
            throw CancellationError()
        }, into: "aurelio")

        XCTAssertEqual(flow.step, .signedIn(all[1]))
        XCTAssertEqual(paired.calls.map(\.token), ["mb_app_aurelio"])
    }

    func testALinkToAWorkspaceYoureNotInSaysSoInThePicker() async throws {
        let all = [StandIn.workspace("james"), StandIn.workspace("aurelio")]
        let standIn = StandIn(workspaces: all)
        let (flow, paired) = flow(standIn)
        await flow.start(web: standIn.web, into: "harbour")

        XCTAssertEqual(flow.problem, .notIn(workspace: "harbour", email: "james@example.com"))
        XCTAssertEqual(flow.step, .picking(all), "your own workspaces, to pick one instead")
        XCTAssertTrue(flow.picking)
        XCTAssertTrue(paired.calls.isEmpty)
        XCTAssertFalse(standIn.asked.contains { $0.hasSuffix("/grant") })
    }

    func testALinkWhenYoureInNoWorkspaceSaysSo() async throws {
        let standIn = StandIn(workspaces: [])
        let (flow, paired) = flow(standIn)
        await flow.start(web: standIn.web, into: "harbour")
        XCTAssertEqual(flow.problem, .notIn(workspace: "harbour", email: "james@example.com"), "the link's workspace, not invite-only's words")
        XCTAssertEqual(flow.step, .start, "no picker with nothing in it")
        XCTAssertTrue(paired.calls.isEmpty)
    }

    func testAnotherAccountStillGoesIntoTheLinksWorkspace() async throws {
        let standIn = StandIn(workspaces: [StandIn.workspace("james")])
        let store = MemoryAccountStore()
        let (flow, paired) = flow(standIn, store: store)
        await flow.start(web: standIn.web, into: "harbour")
        XCTAssertEqual(flow.problem, .notIn(workspace: "harbour", email: "james@example.com"))

        standIn.workspaces.append(StandIn.workspace("harbour"))     // the account that is in it
        await flow.another(web: standIn.web)
        XCTAssertEqual(standIn.webOpened.count, 2, "signed out of the first account: AuthKit's page again")
        XCTAssertEqual(flow.step, .signedIn(StandIn.workspace("harbour")))
        XCTAssertNil(flow.problem)
        XCTAssertEqual(paired.calls.map(\.token), ["mb_app_harbour"])
    }

    func testAnotherAccountWithNoLinkIsAPlainSignIn() async throws {
        let standIn = StandIn(workspaces: [])
        let (flow, _) = flow(standIn)
        await flow.start(web: standIn.web)
        XCTAssertEqual(flow.problem, .unverified(email: "james@example.com"))
        standIn.workspaces = [StandIn.workspace("james"), StandIn.workspace("aurelio")]
        await flow.another(web: standIn.web)
        XCTAssertEqual(flow.step, .picking(standIn.workspaces))
    }

    func testALinkToOneStillBeingMadeWaits() async throws {
        let all = [StandIn.workspace("lab", state: "creating")]
        let standIn = StandIn(workspaces: all)
        let (flow, paired) = flow(standIn)
        await flow.start(web: standIn.web, into: "lab")
        XCTAssertEqual(flow.problem, .failed("lab is still being set up. Try again in a minute."))
        XCTAssertEqual(flow.step, .picking(all))
        XCTAssertTrue(paired.calls.isEmpty)
    }

    func testWorkspaceLinks() {
        func name(_ s: String) -> String? { WorkspaceLink(URL(string: s)!)?.name }
        XCTAssertEqual(name("pointman://workspace/james"), "james")
        XCTAssertEqual(name("pointman://workspace/harbour-2/"), "harbour-2")
        XCTAssertEqual(name("POINTMAN://Workspace/James"), "james", "names are lowercase; the scheme and host aren't case-sensitive")
        for bad in ["pointman://workspace", "pointman://workspace/", "pointman://workspace/ab", "pointman://workspace/2lab",
                    "pointman://workspace/lab-", "pointman://workspace/xn--lab", "pointman://workspace/la_b", "pointman://workspace/la%20b",
                    "pointman://workspace/" + String(repeating: "a", count: 31), "pointman://workspace/james/threads",
                    "messageboard://workspace/james", "https://workspace/james", "pointman://thread/james"] {
            XCTAssertNil(name(bad), bad)
        }
        XCTAssertNil(AppModel.route(for: URL(string: "pointman://workspace/james")!), "not a board route: the two never clash")
    }

    func testAWorkspacesCoreIsByHostAndPort() {
        let ws = AccountWorkspace(name: "james", url: URL(string: "https://james.pointman.network")!)
        XCTAssertTrue(ws.isCore(URL(string: "https://james.pointman.network/")))
        XCTAssertFalse(ws.isCore(URL(string: "https://james.pointman.network:8443")))
        XCTAssertFalse(ws.isCore(URL(string: "https://aurelio.pointman.network")))
        XCTAssertFalse(ws.isCore(nil))
    }

    func testAWorkspaceLinkOpenedWaitsForTheScreens() {
        let model = AppModel()
        XCTAssertNil(model.handle(url: URL(string: "pointman://workspace/james")!), "not a pairing")
        XCTAssertEqual(model.workspaceLink?.name, "james", "the first screen, or Switch Workspace, takes it")
    }

    func testWorkspaceLinksCarryTheirCore() {
        func core(_ s: String) -> URL? { WorkspaceLink(URL(string: s)!)?.url }
        XCTAssertEqual(core("pointman://workspace/james?url=https%3A%2F%2Fjames.pointman.network"), URL(string: "https://james.pointman.network"))
        XCTAssertEqual(core("pointman://workspace/james?url=http://localhost:8941"), URL(string: "http://localhost:8941"))
        XCTAssertNil(core("pointman://workspace/james"))
        for bad in ["", "james.pointman.network", "javascript:alert(1)", "pointman://workspace/james", "file:///etc/hosts", "https://"] {
            let link = WorkspaceLink(URL(string: "pointman://workspace/james?url=\(bad.addingPercentEncoding(withAllowedCharacters: .alphanumerics)!)")!)
            XCTAssertEqual(link?.name, "james", "the name still opens it: \(bad)")
            XCTAssertNil(link?.url, bad)
        }
    }

    /// The console's Open on the workspace this app's signed in to (James signed in twice, thread 9927 [10914]):
    /// "You're in james", and no workspaceLink for the first screen or Switch Workspace to take, so no SignInFlow is
    /// made at all: no web page, no call to api.pointman.ai, no grant.
    func testALinkToTheCoreThisAppIsOnAsksNothing() {
        let core = URL(string: "https://onesignin-\(UUID().uuidString.prefix(8).lowercased()).example")!
        let model = AppModel(api: API(baseURL: core, token: "mb_test"))
        let link = "pointman://workspace/james?url=" + core.absoluteString.addingPercentEncoding(withAllowedCharacters: .alphanumerics)!
        XCTAssertNil(model.handle(url: URL(string: link)!))
        XCTAssertEqual(model.notice, "You're in james")
        XCTAssertNil(model.workspaceLink, "nothing to sign in to")
    }

    func testALinkToAnotherCoreStillSignsIn() {
        let model = AppModel(api: API(baseURL: URL(string: "https://onesignin-a.example")!, token: "mb_test"))
        for link in ["pointman://workspace/studio?url=https%3A%2F%2Fonesignin-b.example",
                     "pointman://workspace/studio?url=https%3A%2F%2Fonesignin-a.example%3A8443",   // same host, another port
                     "pointman://workspace/studio"] {                                               // an older console's
            model.workspaceLink = nil
            model.notice = nil
            _ = model.handle(url: URL(string: link)!)
            XCTAssertEqual(model.workspaceLink?.name, "studio", link)
            XCTAssertNil(model.notice, link)
        }
        let signedOut = AppModel()
        _ = signedOut.handle(url: URL(string: "pointman://workspace/james?url=https%3A%2F%2Fonesignin-a.example")!)
        XCTAssertEqual(signedOut.workspaceLink?.name, "james", "signed out: the first screen signs in to it")
    }

    // MARK: the Mac's sign-in in the default browser (BrowserSignIn)

    /// AuthKit's pages a BrowserSignIn opened, in order
    final class Opened { var urls: [URL] = [] }

    /// A browser that opens the page and leaves it there, for the test to finish (or not)
    private func browser(timeout: Duration = .seconds(600)) -> (BrowserSignIn, Opened) {
        let opened = Opened()
        return (BrowserSignIn(timeout: timeout) { opened.urls.append($0); return true }, opened)
    }

    /// Until `done`, or two seconds: the flow's task gets to where it waits.
    private func until(_ done: () -> Bool) async {
        let end = Date().addingTimeInterval(2)
        while !done(), Date() < end { try? await Task.sleep(for: .milliseconds(5)) }
    }

    func testTheBrowsersCallbackSignsIn() async throws {
        let standIn = StandIn(workspaces: [StandIn.workspace("james")])
        let (flow, paired) = flow(standIn)
        let browser = BrowserSignIn { _ in true }
        browser.open = { [unowned browser] url in
            Task { @MainActor in                         // you sign in there, and it sends you back to the app
                do {
                    let callback = try await standIn.web(url)
                    XCTAssertTrue(browser.take(callback))
                } catch {
                    XCTFail("\(error)")
                }
            }
            return true
        }
        await flow.start(web: browser.web)

        XCTAssertEqual(flow.step, .signedIn(StandIn.workspace("james")))
        XCTAssertNil(flow.problem)
        XCTAssertFalse(browser.waiting)
        XCTAssertEqual(paired.calls.map(\.token), ["mb_app_james"])
        XCTAssertEqual(standIn.asked, ["POST /user_management/authenticate authorization_code", "GET /v1/me",
                                       "POST /v1/workspaces/james/grant", "POST \(Typed.v1("/me/apps"))"], "PKCE as before: the code and its verifier")
    }

    func testOnlyTheCallbackForTheSignInWaitingIsTaken() async throws {
        let standIn = StandIn(workspaces: [StandIn.workspace("james")])
        let (flow, paired) = flow(standIn)
        let (browser, opened) = browser()
        let signingIn = Task { await flow.start(web: browser.web) }
        await until { browser.waiting }
        XCTAssertEqual(flow.step, .signingIn)
        XCTAssertEqual(opened.urls.count, 1)

        for foreign in ["pointman://auth/callback?code=c1&state=someone-else", "pointman://auth/callback?code=c1",
                        "pointman://auth/callback?error=access_denied&state=other"] {
            XCTAssertTrue(browser.take(URL(string: foreign)!), "a callback is taken, so nothing else opens it: \(foreign)")
            XCTAssertTrue(browser.waiting, "and dropped: \(foreign)")
        }
        XCTAssertTrue(standIn.asked.isEmpty, "no code traded from a callback it didn't ask for")
        XCTAssertEqual(flow.step, .signingIn)

        let back = try await standIn.web(opened.urls[0])
        XCTAssertTrue(browser.take(back))
        await signingIn.value
        XCTAssertEqual(flow.step, .signedIn(StandIn.workspace("james")))
        XCTAssertEqual(paired.calls.count, 1)
    }

    func testAnOlderSignInsCallbackIsDropped() async throws {
        let standIn = StandIn(workspaces: [StandIn.workspace("james")])
        let (flow, paired) = flow(standIn)
        let (browser, opened) = browser()
        let first = Task { await flow.start(web: browser.web) }
        await until { browser.waiting }
        browser.cancel()                                  // Cancel, then Sign in again
        await first.value
        XCTAssertEqual(flow.step, .start)
        XCTAssertNil(flow.problem, "Cancel isn't an error")
        XCTAssertFalse(browser.waiting)

        let second = Task { await flow.start(web: browser.web) }
        await until { browser.waiting }
        XCTAssertEqual(opened.urls.count, 2)
        let late = try await standIn.web(opened.urls[0])
        XCTAssertTrue(browser.take(late), "the first page, finished late in the browser")
        XCTAssertTrue(browser.waiting, "dropped: still waiting for the second")
        XCTAssertTrue(standIn.asked.isEmpty)

        let back = try await standIn.web(opened.urls[1])
        XCTAssertTrue(browser.take(back))
        await second.value
        XCTAssertEqual(flow.step, .signedIn(StandIn.workspace("james")))
        XCTAssertEqual(standIn.asked.filter { $0.hasSuffix("authorization_code") }.count, 1)
        XCTAssertEqual(paired.calls.count, 1)

        let again = try await standIn.web(opened.urls[1])
        XCTAssertTrue(browser.take(again), "the same callback again")
        XCTAssertEqual(standIn.asked.filter { $0.hasSuffix("authorization_code") }.count, 1, "nothing waiting for it: dropped")
    }

    func testANewSignInStopsOneStillWaiting() async throws {
        let standIn = StandIn(workspaces: [StandIn.workspace("james")])
        let (one, _) = flow(standIn)
        let (two, _) = flow(standIn)
        let (browser, opened) = browser()
        let first = Task { await one.start(web: browser.web) }
        await until { browser.waiting }
        let second = Task { await two.start(web: browser.web) }
        await first.value
        XCTAssertEqual(one.step, .start, "gave way, with nothing to show")
        XCTAssertNil(one.problem)
        await until { opened.urls.count == 2 }
        let back = try await standIn.web(opened.urls[1])
        XCTAssertTrue(browser.take(back))
        await second.value
        XCTAssertEqual(two.step, .signedIn(StandIn.workspace("james")))
    }

    func testTheBrowserTakingTooLongSaysSo() async throws {
        let standIn = StandIn(workspaces: [StandIn.workspace("james")])
        let store = MemoryAccountStore()
        let (flow, paired) = flow(standIn, store: store)
        let (browser, _) = browser(timeout: .milliseconds(50))
        await flow.start(web: browser.web)
        XCTAssertEqual(flow.problem, .failed("Your browser didn't finish signing in, so Pointman stopped waiting. Try again."))
        XCTAssertEqual(flow.step, .start)
        XCTAssertFalse(browser.waiting)
        XCTAssertNil(store.session)
        XCTAssertTrue(standIn.asked.isEmpty)
        XCTAssertTrue(paired.calls.isEmpty)
    }

    func testStoppingTheTaskStopsTheWait() async throws {
        let standIn = StandIn(workspaces: [StandIn.workspace("james")])
        let (flow, _) = flow(standIn)
        let (browser, opened) = browser()
        let signingIn = Task { await flow.start(web: browser.web) }      // Switch Workspace's sheet, closed
        await until { browser.waiting }
        signingIn.cancel()
        await signingIn.value
        XCTAssertEqual(flow.step, .start)
        XCTAssertNil(flow.problem)
        await until { !browser.waiting }
        XCTAssertFalse(browser.waiting)
        let late = try await standIn.web(opened.urls[0])
        XCTAssertTrue(browser.take(late))
        XCTAssertTrue(standIn.asked.isEmpty, "its callback, late, is dropped")
    }

    func testABrowserThatWontOpenSaysSo() async throws {
        let standIn = StandIn(workspaces: [StandIn.workspace("james")])
        let (flow, _) = flow(standIn)
        let browser = BrowserSignIn { _ in false }
        await flow.start(web: browser.web)
        XCTAssertEqual(flow.problem, .failed("Pointman couldn't open your browser to sign in."))
        XCTAssertFalse(browser.waiting)
    }

    func testOnlyAuthKitsCallbackIsTaken() {
        let (browser, _) = browser()
        for other in ["pointman://workspace/james", "pointman://thread/12", "pointman://auth/other?state=s", "pointman://pair?url=x&token=y",
                      "messageboard://auth/callback?state=s", "https://auth.pointman.ai/callback?state=s"] {
            XCTAssertFalse(browser.take(URL(string: other)!), other)
        }
        XCTAssertTrue(browser.take(URL(string: "POINTMAN://auth/callback?code=c&state=s")!), "the scheme isn't case-sensitive")
    }

    // MARK: the parts

    /// RFC 7636's own example (appendix B).
    func testPKCEChallengeIsTheVerifiersSHA256() {
        let pkce = PKCE(verifier: "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk", state: "s")
        XCTAssertEqual(pkce.challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM")
        let made = PKCE()
        XCTAssertEqual(made.verifier.count, 43, "32 bytes, base64url without padding")
        XCTAssertNil(made.verifier.rangeOfCharacter(from: CharacterSet(charactersIn: "+/=")))
        XCTAssertNotEqual(made.verifier, PKCE().verifier)
    }

    func testTheSignInLinkAsksAuthKitForACode() throws {
        let standIn = StandIn(workspaces: [])
        let pkce = PKCE(verifier: "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk", state: "st4te")
        let url = standIn.accounts.authorizeURL(pkce)
        let comps = try XCTUnwrap(URLComponents(url: url, resolvingAgainstBaseURL: false))
        XCTAssertEqual(comps.host, "auth.accounts.test")
        XCTAssertEqual(comps.path, "/user_management/authorize")
        let q = Dictionary(uniqueKeysWithValues: (comps.queryItems ?? []).map { ($0.name, $0.value ?? "") })
        XCTAssertEqual(q, ["client_id": "client_apps", "redirect_uri": "pointman://auth/callback", "response_type": "code",
                           "provider": "authkit", "code_challenge": "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
                           "code_challenge_method": "S256", "state": "st4te"])
    }

    func testOnlyTheCallbackThisSignInAskedForIsTaken() throws {
        XCTAssertEqual(try Accounts.code(in: URL(string: "pointman://auth/callback?code=abc&state=s1")!, state: "s1"), "abc")
        XCTAssertThrowsError(try Accounts.code(in: URL(string: "pointman://auth/callback?code=abc&state=other")!, state: "s1"))
        XCTAssertThrowsError(try Accounts.code(in: URL(string: "pointman://auth/callback?state=s1")!, state: "s1"))
        XCTAssertThrowsError(try Accounts.code(in: URL(string: "pointman://auth/callback?error=access_denied&error_description=No&state=s1")!,
                                               state: "s1")) { error in
            XCTAssertEqual((error as? BoardV1.Failure)?.code, "access_denied")
            XCTAssertEqual((error as? BoardV1.Failure)?.message, "No")
        }
    }

    func testBothErrorShapesAreRead() {
        let ours = Accounts.failure(401, Data(#"{"error":{"code":"grant_expired","message":"That grant ran out."}}"#.utf8))
        XCTAssertEqual(ours, BoardV1.Failure(status: 401, code: "grant_expired", message: "That grant ran out."))
        let workos = Accounts.failure(400, Data(#"{"error":"invalid_grant","error_description":"Refresh token revoked."}"#.utf8))
        XCTAssertEqual(workos, BoardV1.Failure(status: 400, code: "invalid_grant", message: "Refresh token revoked."))
        XCTAssertEqual(Accounts.failure(401, Data("nope".utf8)).code, "unauthorized")
    }

    func testCancelledIsOnlyTheSheetClosingOrTheTaskStopping() {
        XCTAssertTrue(SignInFlow.cancelled(ASWebAuthenticationSessionError(.canceledLogin)))
        XCTAssertTrue(SignInFlow.cancelled(CancellationError()))
        XCTAssertFalse(SignInFlow.cancelled(ASWebAuthenticationSessionError(.presentationContextInvalid)))
        XCTAssertFalse(SignInFlow.cancelled(URLError(.timedOut)))
    }

    /// No Sign in button until both a client ID and api.pointman.ai's URL are set; AuthKit's own domain is optional.
    func testNoButtonUntilTheAppHasAClient() throws {
        let none: [String?] = [nil, nil, nil]
        XCTAssertNil(AccountsConfig.from(given: none) { _ in nil })
        XCTAssertNil(AccountsConfig.from(given: none) { ["MBAuthClientID": "client_1", "MBAccountsURL": " "][$0] }, "a blank URL")
        XCTAssertNil(AccountsConfig.from(given: none) { ["MBAccountsURL": "https://api.pointman.ai"][$0] }, "no client")
        let set = try XCTUnwrap(AccountsConfig.from(given: none) {
            ["MBAuthClientID": "client_1", "MBAccountsURL": "https://api.pointman.ai", "MBAuthURL": "https://auth.pointman.ai"][$0]
        })
        XCTAssertEqual(set.clientID, "client_1")
        XCTAssertEqual(set.accounts.absoluteString, "https://api.pointman.ai")
        XCTAssertEqual(set.auth.absoluteString, "https://auth.pointman.ai")
        let launched = try XCTUnwrap(AccountsConfig.from(given: ["client_2", "http://127.0.0.1:9", nil]) { _ in nil })
        XCTAssertEqual(launched.clientID, "client_2", "launch arguments first, for the stand-in")
    }

    /// The console opens in the browser, never a page pane (James, thread 9793 [12814]: on the sign-in screen the pane
    /// was behind it, so its button did nothing); other pages are the app's to open.
    func testTheConsoleOpensInTheBrowser() throws {
        XCTAssertTrue(AccountsConfig.browserOnly(AccountsConfig.console))
        XCTAssertTrue(AccountsConfig.browserOnly(try XCTUnwrap(URL(string: "https://Console.Pointman.ai/workspaces?new=1"))))
        XCTAssertFalse(AccountsConfig.browserOnly(try XCTUnwrap(URL(string: "https://pointman.ai/extensions"))))
        XCTAssertFalse(AccountsConfig.browserOnly(try XCTUnwrap(URL(string: "https://console.pointman.ai.example.com"))))
        XCTAssertFalse(AccountsConfig.browserOnly(try XCTUnwrap(URL(string: "pointman://workspace/james"))))
    }
}
