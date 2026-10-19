import Foundation
import HTTPTypes
import OpenAPIRuntime
import OpenAPIURLSession

// Core's API v1 for the apps (docs/dev/api-v1.md; how the apps use it: docs/dev/apps.md, section 12).
// The client in Generated/ is made from core's OpenAPI spec by ios/Tools/generate-v1-client.sh, so
// no shape is copied by hand. Screens go through this one type, so every call gets the same rules:
// the app's token on every request, a key on every write so a retry never posts twice, and core's
// errors ({"error": {"code", "message"}}) as BoardV1.Failure. Its method names stay put when the
// generated ones change. Shared with the Mac.

struct BoardV1 {
    typealias Me = Components.Schemas.MeOut
    typealias App = Components.Schemas.AppOut
    typealias Workspace = Components.Schemas.WorkspaceOut
    typealias Node = Components.Schemas.NodeOut
    typealias Extension = Components.Schemas.WorkspaceExtensionOut
    typealias Agent = Components.Schemas.AgentOut
    typealias AgentChanges = Components.Schemas.AgentChanges
    typealias Event = Components.Schemas.EventOut
    typealias Post = Components.Schemas.PostOut
    typealias Doc = Components.Schemas.DocOut
    typealias Launch = Components.Schemas.LaunchOut

    /// A page of events: what happened, oldest first, the cursor to follow on from, and whether
    /// this app fell too far behind to catch up from events (then it reloads what it shows).
    struct Events {
        let items: [Event]
        let next: String?
        let gap: Bool
    }

    /// What core said went wrong: its code (`not_found`, `forbidden`…) and words for people.
    struct Failure: LocalizedError, Equatable {
        let status: Int
        let code: String
        let message: String
        var errorDescription: String? { message }
    }

    let client: Client
    /// who's asking: the key this token's workspace is kept under (`workspace()`)
    private let token: String

    init(base: URL, token: String, transport: (any ClientTransport)? = nil) {
        self.token = token
        client = Client(serverURL: base.appending(path: "v1"),
                        transport: transport ?? H3Transport(wire: .shared),
                        middlewares: [Bearer(token: token), Moved(base: base), CoreReasons(), Pace()])
    }

    /// The board's client for this API, made once per address and token: each API call made a new
    /// one, with a new date formatter, often on the main thread (MB-309's sample of a thread opening).
    init(_ api: API) {
        let key = "\(api.baseURL.absoluteString) \(api.token)"
        if let made = BoardV1.made.withLock({ $0[key] }) { self = made; return }
        self.init(base: api.baseURL, token: api.token)
        let made = self
        BoardV1.made.withLock { $0[key] = made }
    }

    private static let made = Locked<[String: BoardV1]>([:])

    /// Tests: this address and token answered by `transport` (a StubTransport) from now on, its events too, so an
    /// AppModel on it (`AppModel(api:)`) reaches no network.
    static func answer(_ api: API, with transport: any ClientTransport) {
        let stub = BoardV1(base: api.baseURL, token: api.token, transport: transport)
        let key = "\(api.baseURL.absoluteString) \(api.token)"
        made.withLock { $0[key] = stub }
        stubbed.withLock { $0[key] = stub }
    }

    /// the boards tests answer (`answer`), for their long polls as well
    private static let stubbed = Locked<[String: BoardV1]>([:])

    /// For long polls (`events`): requests that may wait as long as core holds them open, until
    /// something happens. Silence 5 s past that is a dead connection: asked again on a new one
    /// (MB-223), not left to wait 70 s as before. They go on the app's one Wire, so the poll that's
    /// always open keeps its connection busy: on a Wire of their own, the app's other requests had
    /// a connection to themselves, which core's HTTP/3 closed after 30 s without a request, and the
    /// next send or click waited ~220 ms for a new one (65 new connections in 90 minutes, 9 Oct).
    static func following(_ api: API) -> BoardV1 {
        if let stub = stubbed.withLock({ $0["\(api.baseURL.absoluteString) \(api.token)"] }) { return stub }
        return BoardV1(base: api.baseURL, token: api.token, transport: H3Transport(wire: .shared, wait: longPollWait))
    }

    static let maxWait = 50.0

    /// Events neither app uses: every agent's rows at work changing ended the long poll about once a
    /// second on James's board (with run and status events, 25-81 polls a minute, thread 7376 [7455]).
    static let ignored = ["work.updated"]
    /// Events that change something in place and can wait a few seconds: a thread's status and faces, a
    /// run's step, a job, a project's item, a reaction, an agent's settings, a machine's node. They come
    /// together, every `gatherFor` seconds at most, or at once with a post.
    static let gathered = ["thread.status", "thread.present", "run.updated", "job.updated", "item.created",
                           "item.updated", "item.moved", "reaction.changed", "agent.updated", "node.updated"]
    static let gatherFor = 5.0

    /// how long a long poll waits for its answer: core's wait and 5 s
    static let longPollWait = maxWait + 5

    /// POSTs core never takes twice, so sent again after a lost connection as a read is (Wire.repeatable):
    /// a decision's answer or settling (once per decision; a second says it's decided), an approval or
    /// a refusal, a permission's approve or decline, marking read or seen, a side thread's follow
    /// done, Needs you's done. A new post or thread isn't on it: its Idempotency-Key covers it, and
    /// unsent it stays in the outbox with Retry.
    static let repeatable: Set<String> = ["answerDecision", "settleDecision", "approve", "deny", "approvePermission",
                                          "declinePermission", "readThread", "readChannel", "inboxSeen", "recordSeen",
                                          "followDone", "doneNeedsYou"]

    // MARK: you

    /// Who this app is signed in as, their workspaces, and this app.
    func me() async throws -> Me {
        switch try await client.me() {
        case .ok(let ok): return try ok.body.json
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The apps signed in as you (this one is `current`).
    func apps() async throws -> [App] {
        switch try await client.listApps() {
        case .ok(let ok): return try ok.body.json
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Signs an app out: its token stops working at once.
    func signOut(app id: String) async throws {
        switch try await client.signOutApp(path: .init(app: id)) {
        case .noContent: return
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "That isn't an app's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// This app's workspace (the first of GET /me's) and your role in it: asked of core once per
    /// token, then kept for every call after, and on this device, so a launch's first request is its
    /// first screen (`launch`), not GET /me before it. The calls that come while it's being asked wait
    /// for that answer: at launch each screen's first request asked GET /me again (18 in a minute, MB-311).
    func workspace() async throws -> Workspace {
        if let known = await BoardV1.workspaces.get(token) { return known }
        let ask = self
        return try await BoardV1.workspaces.asking(token) {
            let me = try await ask.me()
            Directory.shared.learn(me: me.handle)
            guard let first = me.workspaces.first else {
                throw Failure(status: 404, code: "not_found", message: "You're not in a workspace on this board.")
            }
            return first
        }
    }

    /// What a launch's `me` says the workspace is now (your role in it may have changed).
    func learn(_ me: Me) async {
        Directory.shared.learn(me: me.handle)
        if let first = me.workspaces.first { await BoardV1.workspaces.keep(first, for: token) }
    }

    /// Everything the first screen needs, in one request (GET …/launch): each part the model of the route
    /// it stands for, nil with its reason in `errors` if that part failed. `since` (the app's local
    /// midnight): the runs at work, the inbox and the tasks closed since then; `tz` (your zone): Today for your day.
    func launch(in ws: String, since: Date) async throws -> Launch {
        switch try await client.launch(path: .init(ws: ws), query: .init(since: BoardV1.fractional.string(from: since),
                                                                         tz: TimeZone.current.identifier)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "Core couldn't read `since`.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    private static let workspaces = Workspaces()

    private actor Workspaces {
        private var known: [String: Workspace] = [:]
        private var inflight: [String: Task<Workspace, Error>] = [:]

        func get(_ token: String) -> Workspace? {
            if let w = known[token] { return w }
            guard let data = UserDefaults.standard.data(forKey: Self.defaultsKey(token)),
                  let kept = try? JSONDecoder().decode(Workspace.self, from: data) else { return nil }
            known[token] = kept
            return kept
        }

        func keep(_ w: Workspace, for token: String) {
            guard known[token] != w else { return }
            known[token] = w
            UserDefaults.standard.set(try? JSONEncoder().encode(w), forKey: Self.defaultsKey(token))
        }

        /// Under the token's hash, never the token.
        private static func defaultsKey(_ token: String) -> String { "workspace-\(hash(token))" }

        private static func hash(_ token: String) -> String { String(sha256Hex(Data(token.utf8)).prefix(16)) }

        /// The token's workspace from `ask`, asked once however many want it meanwhile.
        func asking(_ token: String, _ ask: @escaping @Sendable () async throws -> Workspace) async throws -> Workspace {
            if let w = get(token) { return w }
            if let going = inflight[token] { return try await going.value }
            let going = Task { try await ask() }
            inflight[token] = going
            defer { inflight[token] = nil }
            let w = try await going.value
            keep(w, for: token)
            return w
        }
    }

    // MARK: a workspace

    /// The nodes in a workspace: which machine each is on, online or not, its version and disk.
    func nodes(in ws: String) async throws -> [Node] {
        switch try await client.listNodes(path: .init(ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "That isn't a workspace's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Our docs and their published pages: a link to a doc on GitHub opens its page (Support/Docs.swift).
    func docs(in ws: String) async throws -> [Doc] {
        switch try await client.listDocs(path: .init(ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "That isn't a workspace's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// How an agent runs (core's registry): its machine, folder, client, model, tools, whether it's
    /// resident, its limits, and where those came from.
    func agent(_ handle: String, in ws: String) async throws -> Agent {
        switch try await client.getAgent(path: .init(handle: handle, ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "That isn't an agent.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Changes how an agent runs (owners and admins; audited). Only the fields given change; the
    /// agent's machine still checks every wake against its own allowed folders and clients.
    func editAgent(_ handle: String, in ws: String, _ changes: AgentChanges) async throws -> Agent {
        switch try await client.editAgent(path: .init(handle: handle, ws: ws), body: .json(changes)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "Core couldn't take those settings.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A thread's screen in one request (MB-313): its head, its newest posts (`newest` of them, oldest
    /// first, as the apps' own models) with the cursor for the posts before those (`earlier`; nil when
    /// they start at the thread's first post), its pins, the runs going on in it, and who to suggest after
    /// "@" in its reply box (as …/available gives them for the thread).
    func threadScreen(_ id: Int, in ws: String, newest: Int = ThreadPages.first)
        async throws -> (detail: ThreadDetail?, runs: [AgentRun], mentions: [MentionCandidate]) {
        let head = try await thread("thr_\(id)", in: ws, include: "posts,pins,runs,available", limit: newest)
        var detail = V1Models.detail(head, posts: head.posts ?? [], pins: head.pins ?? [])
        detail?.earlier = head.earlier
        return (detail, (head.runs ?? []).compactMap(V1Models.run), (head.available ?? []).compactMap(V1Models.candidate))
    }

    /// A thread with only the posts after `post` (the newest a screen has from core), oldest first:
    /// what a new post's reload needs, not the whole thread again (MB-200). `more`: over a page of them.
    /// Its pins come in its head's answer: two requests, not three.
    func threadDetail(_ id: Int, in ws: String, after post: Int) async throws -> (detail: ThreadDetail?, more: Bool) {
        let thr = "thr_\(id)"
        async let head = thread(thr, in: ws, include: "pins")
        let page = try await posts(thr, in: ws, after: "post_\(post)")
        let h = try await head
        return (V1Models.detail(h, posts: page.items, pins: h.pins ?? []), page.next != nil)
    }

    /// The runs going on in a thread, in its head's answer (MB-313).
    func threadRuns(_ id: Int, in ws: String) async throws -> [AgentRun] {
        (try await thread("thr_\(id)", in: ws, include: "runs").runs ?? []).compactMap(V1Models.run)
    }

    func thread(_ thr: String, in ws: String, include: String? = nil, limit: Int? = nil) async throws -> V1Models.Thread {
        switch try await client.getThread(path: .init(thr: thr, ws: ws), query: .init(include: include, limit: limit)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "That isn't a thread's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Every file in a thread, first to last and each version once, for the media pager.
    func threadFiles(_ id: Int, in ws: String) async throws -> [ThreadMedia] {
        switch try await client.listThreadFiles(path: .init(thr: "thr_\(id)", ws: ws)) {
        case .ok(let ok): return try ok.body.json.compactMap(V1Models.media)
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "That isn't a thread's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A page of a thread's posts: oldest first after `after`; or (`newest`) newest first, before `after`.
    func posts(_ thr: String, in ws: String, after: String?, newest: Bool = false, limit: Int = 200) async throws -> (items: [Post], next: String?) {
        switch try await client.listPosts(path: .init(thr: thr, ws: ws),
                                          query: .init(after: after, limit: limit, order: newest ? .newest : nil)) {
        case .ok(let ok):
            let page = try ok.body.json
            return (page.items, page.next)
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "Core couldn't read the cursor.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Everything added to the workspace (MB-237): extensions on its nodes, in core (GitHub), MCP
    /// servers and behaviours, each with what it adds, its state and the nodes that have it.
    func extensions(in ws: String) async throws -> [Extension] {
        switch try await client.listWorkspaceExtensions(path: .init(ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "That isn't a workspace's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// What happened in a workspace since `after`, waiting up to `wait` seconds (at most 55) for
    /// something: a long poll that answers as soon as anything happens. Without `after`, no events,
    /// only the cursor to follow from. Call it on `BoardV1.following(_:)`, whose requests may wait.
    /// Kinds the apps never use aren't sent (`ignored`), and kinds that can wait gather for
    /// `gatherFor` seconds into one answer (`gathered`), while anything else answers at once.
    func events(in ws: String, after: String?, wait: Double) async throws -> Events {
        // and up to 500 a page (core's most), so coming back after a while catches up in few requests
        let query = Operations.ListEvents.Input.Query(after: after, wait: wait, limit: 500, except: Self.ignored.joined(separator: ","),
                                                       batch: Self.gathered.joined(separator: ","), batchWait: Self.gatherFor)
        switch try await client.listEvents(path: .init(ws: ws), query: query) {
        case .ok(let ok):
            let page = try ok.body.json
            return Events(items: page.items, next: page.next, gap: page.gap ?? false)
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "Core couldn't read the cursor.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: ids

    /// The number in a /v1 id ("post_1803" -> 1803). A bridge while the rest of the apps keep
    /// /api's integer ids; it goes once the screens have moved onto /v1, whose ids are opaque.
    static func number(_ id: String?) -> Int? {
        guard let id, let digits = id.split(separator: "_").last else { return nil }
        return Int(digits)
    }

    /// Adds an extension to its nodes (owners and admins): every node, unless `nodes` names some. Each fetches it
    /// from core, checks it, installs and starts it. Core answers at once, a job for each node; the extensions
    /// list shows it once it runs. `want` is the versions they keep to (`""`: any, so the newest: an Update); left out,
    /// what each kept to before.
    func install(_ ext: String, on nodes: McpScope = .all, want: String? = nil, in ws: String) async throws {
        var fields: [String: JSONValue] = ["nodes": nodes.json]
        if let want { fields["want"] = .string(want) }
        let body = try McpServers.generated(Components.Schemas.ExtensionInstallIn.self, from: fields)
        switch try await client.installExtension(path: .init(ext: ext, ws: ws), body: .json(body)) {
        case .accepted: return
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "Core couldn't take those machines.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Adds an extension from its own repo (`owner/pointman-<id>`) to the workspace's catalogue, its newest release
    /// (owners and admins: `pointman add owner/repo`, and the marketplace's Install). Core fetches and checks it;
    /// nodes install it after, with `install`. A community one (the marketplace's index lists it, its publisher unverified)
    /// adds only once an owner or admin confirmed the warning, `allowUnverified`; else core answers 409
    /// `unverified_publisher` (docs/dev/marketplace.md, "Installing from it").
    func addToCatalogue(_ repo: String, allowUnverified: Bool = false, in ws: String) async throws {
        let body = Components.Schemas.ReleaseIn(allowUnverified: allowUnverified ? true : nil, repo: repo)
        switch try await client.addToCatalogue(path: .init(ws: ws), body: .json(body)) {
        case .created: return
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "Core couldn't take that repo.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Stops an extension on its nodes, every one unless `nodes` names some, and turns it off there (owners and admins).
    func remove(_ ext: String, from nodes: McpScope = .all, in ws: String) async throws {
        let body = try McpServers.generated(Components.Schemas.ExtensionNodesIn.self, from: ["nodes": nodes.json])
        switch try await client.uninstallExtension(path: .init(ext: ext, ws: ws), body: .json(body)) {
        case .accepted: return
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "Core couldn't take those machines.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: GitHub (docs/dev/extensions.md, "The GitHub App")

    typealias GitHubInstallation = Components.Schemas.InstallationOut
    typealias GitHubRepo = Components.Schemas.RepoOut
    typealias GitHubFollow = Components.Schemas.FollowOut
    typealias GitHubLink = Components.Schemas.LinkState
    typealias GitHubApp = Components.Schemas.GitHubAppOut

    /// Whether core takes GitHub's deliveries, and the board's GitHub App once it's made.
    func gitHubStatus() async throws -> Components.Schemas.GitHubStatus {
        switch try await client.githubStatus() {
        case .ok(let ok): return try ok.body.json
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Asks for the board's GitHub App to be made: core DMs the owner a one-time link (whoever makes
    /// it owns it). Gives who got the link ("@james").
    func offerGitHubApp(in ws: String) async throws -> String {
        switch try await client.offerApp(path: .init(ws: ws)) {
        case .accepted(let a): return try a.body.json.sentTo
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "Core couldn't take that.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Links that connect GitHub to the workspace, each good once for an hour: `url` installs the
    /// App on an account and its repos; `connectURL` signs in to connect one installed before.
    func gitHubInstallLinks(in ws: String) async throws -> (url: String, connectURL: String) {
        switch try await client.installLinks(path: .init(ws: ws)) {
        case .ok(let ok):
            let links = try ok.body.json
            return (links.url, links.connectUrl)
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "That isn't a workspace's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The GitHub accounts and organisations connected to the workspace through the App.
    func gitHubInstallations(in ws: String) async throws -> [GitHubInstallation] {
        switch try await client.listInstallations(path: .init(ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "That isn't a workspace's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Disconnects one from the workspace (owners and admins); uninstalling it is on GitHub.
    func disconnectGitHub(_ installation: String, in ws: String) async throws {
        switch try await client.removeInstallation(path: .init(installation: installation, ws: ws)) {
        case .noContent: return
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "That isn't an installation.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The repos the workspace's installations cover, and the channels following each.
    func gitHubRepos(in ws: String) async throws -> [GitHubRepo] {
        switch try await client.listRepos(path: .init(ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "That isn't a workspace's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Which channel follows which repo, with the follow's id to stop it by.
    func gitHubFollows(in ws: String) async throws -> [GitHubFollow] {
        switch try await client.listFollows(path: .init(ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "That isn't a workspace's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A channel follows a repo: its PRs, reviews, CI, issues, pushes and releases post there.
    func follow(_ repo: String, in channel: String, ws: String) async throws -> GitHubFollow {
        switch try await client.addFollow(path: .init(ws: ws), body: .json(.init(channel: channel, repo: repo))) {
        case .created(let created): return try created.body.json
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "Core couldn't take that repo.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func unfollow(_ follow: String, in ws: String) async throws {
        switch try await client.removeFollow(path: .init(follow: follow, ws: ws)) {
        case .noContent: return
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "That isn't a follow.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// What a link to a PR, issue or commit is now (open, draft, merged, closed; its CI), for its
    /// pill. Only for repos the workspace's installations cover; core keeps each for a minute.
    func gitHubLink(_ url: String, in ws: String) async throws -> GitHubLink {
        switch try await client.linkState(path: .init(ws: ws), query: .init(url: url)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "That isn't a GitHub link.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: times

    /// Core's times (RFC 3339, UTC) as seconds since 1970, as the rest of the apps keep them.
    static func seconds(_ time: String?) -> Double? {
        guard let time else { return nil }
        return (fractional.date(from: time) ?? whole.date(from: time))?.timeIntervalSince1970
    }

    static let fractional: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f
    }()
    private static let whole = ISO8601DateFormatter()
}

extension BoardV1.Failure {
    /// From an answer the spec doesn't describe: core's error body when it has one.
    init(_ status: Int, _ payload: UndocumentedPayload) async {
        struct Envelope: Decodable { struct E: Decodable { let code: String; let message: String }; let error: E }
        if let body = payload.body, let data = try? await Data(collecting: body, upTo: 64 * 1024),
           let e = try? JSONDecoder().decode(Envelope.self, from: data) {
            self.init(status: status, code: e.error.code, message: e.error.message)
        } else {
            self.init(status: status, code: "http_\(status)", message: "Core answered \(status).")
        }
    }
}

/// The app's token on every request (the spec leaves `Authorization` to the client).
private struct Bearer: ClientMiddleware {
    let token: String

    func intercept(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String,
                   next: @Sendable (HTTPRequest, HTTPBody?, URL) async throws -> (HTTPResponse, HTTPBody?))
        async throws -> (HTTPResponse, HTTPBody?) {
        var request = request
        request.headerFields[.authorization] = "Bearer \(token)"
        return try await next(request, body, baseURL)
    }
}

/// A 422 carries core's own reason ({"error": {"code", "message"}}), but the spec describes it as a
/// validation error, so the generated client would drop it and the app would say only "Core couldn't
/// take that". This passes core's words on as the Failure instead (thread 1018 [2216]).
private struct CoreReasons: ClientMiddleware {
    func intercept(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String,
                   next: @Sendable (HTTPRequest, HTTPBody?, URL) async throws -> (HTTPResponse, HTTPBody?))
        async throws -> (HTTPResponse, HTTPBody?) {
        let (response, responseBody) = try await next(request, body, baseURL)
        guard response.status.code == 422, let responseBody else { return (response, responseBody) }
        let data = try await Data(collecting: responseBody, upTo: 64 * 1024)
        struct Envelope: Decodable { struct E: Decodable { let code: String; let message: String }; let error: E }
        if let e = try? JSONDecoder().decode(Envelope.self, from: data), e.error.message != "invalid request" {
            throw BoardV1.Failure(status: 422, code: e.error.code, message: Self.words(e.error.message))
        }
        return (response, HTTPBody(data))
    }

    /// "title: String should have at most 200 characters" → "Title: string should have at most 200
    /// characters"; "text: Value error, a post needs text or files" → "Text: a post needs text or files"
    static func words(_ message: String) -> String {
        var m = message.replacingOccurrences(of: "Value error, ", with: "")
        if let colon = m.range(of: ": "), !m[..<colon.lowerBound].contains(" ") {
            let rest = m[colon.upperBound...]
            m = m[..<colon.upperBound] + rest.prefix(1).lowercased() + rest.dropFirst()
        }
        return m.prefix(1).uppercased() + m.dropFirst()
    }
}

/// Core's rate limit (429, with Retry-After): a read waits as long as core says and asks again, up to
/// three times, instead of showing "too many requests" (James, thread 1018 [3070]). Writes aren't
/// retried here, since their body is read once; their Idempotency-Key covers a retry by hand.
struct Pace: ClientMiddleware {
    static let tries = 3

    func intercept(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String,
                   next: @Sendable (HTTPRequest, HTTPBody?, URL) async throws -> (HTTPResponse, HTTPBody?))
        async throws -> (HTTPResponse, HTTPBody?) {
        var tried = 0
        while true {
            let (response, responseBody) = try await next(request, body, baseURL)
            guard response.status.code == 429, request.method == .get, tried < Self.tries else { return (response, responseBody) }
            tried += 1
            let wait = response.headerFields[.retryAfter].flatMap(Double.init) ?? 1
            try await Task.sleep(for: .seconds(min(max(wait, 0.5), 10)))
        }
    }
}

/// Requests to core over URLSession, each saying core can take HTTP/3: about 0.3 s off a request on
/// a new connection, the first screen after launch or a stall (patchbay's measure, thread 1018
/// [3078]). URLSession falls back to HTTP/2 where UDP is blocked. URLSessionTransport builds its own
/// URLRequest, with no way to set that, so this is the same thing with it set.
struct H3Transport: ClientTransport {
    /// its sessions, replaced when a connection dies, and how long a request waits (Wire, MB-223)
    let wire: Wire
    /// each request's wait instead of the Wire's: a long poll's (BoardV1.following)
    var wait: TimeInterval? = nil

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        var base = baseURL.absoluteString
        if base.hasSuffix("/") { base.removeLast() }
        guard let url = URL(string: base + (request.path ?? "")) else { throw URLError(.badURL) }
        var req = URLRequest(url: url)
        req.httpMethod = request.method.rawValue
        for field in request.headerFields { req.addValue(field.value, forHTTPHeaderField: field.name.canonicalName) }
        req.assumesHTTP3Capable = true
        if let body { req.httpBody = try await Data(collecting: body, upTo: 64 * 1024 * 1024) }
        let (data, answer) = try await wire.data(for: req, wait: wait, safe: BoardV1.repeatable.contains(operationID))
        guard let http = answer as? HTTPURLResponse else { throw URLError(.badServerResponse) }
        var fields = HTTPFields()
        for (key, value) in http.allHeaderFields {
            if let key = key as? String, let name = HTTPField.Name(key) { fields.append(HTTPField(name: name, value: "\(value)")) }
        }
        return (HTTPResponse(status: .init(code: http.statusCode), headerFields: fields), HTTPBody(data))
    }
}

/// The old address answers everything with the board's new one (`mb serve --moved-to`): the app
/// follows it (AppModel.follow).
private struct Moved: ClientMiddleware {
    let base: URL

    func intercept(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String,
                   next: @Sendable (HTTPRequest, HTTPBody?, URL) async throws -> (HTTPResponse, HTTPBody?))
        async throws -> (HTTPResponse, HTTPBody?) {
        let (response, responseBody) = try await next(request, body, baseURL)
        if let name = HTTPField.Name("X-MB-Moved-To"), let moved = response.headerFields[name],
           let url = URL(string: moved), url != base {
            NotificationCenter.default.post(name: .boardMoved, object: nil, userInfo: ["url": url])
            throw APIError.moved(url)
        }
        return (response, responseBody)
    }
}

/// Answers from a closure instead of the network: for tests and previews. Gets the method, the path
/// (with its query) and the headers (names in lower case); gives back a status and a JSON body.
struct StubTransport: ClientTransport {
    let answer: @Sendable (_ method: String, _ path: String, _ headers: [String: String]) async throws -> (Int, Data)

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        var headers: [String: String] = [:]
        for field in request.headerFields { headers[field.name.canonicalName.lowercased()] = field.value }
        let path = baseURL.path.trimmingCharacters(in: CharacterSet(charactersIn: "/")).isEmpty
            ? request.path ?? "" : baseURL.path + (request.path ?? "")
        let (status, data) = try await answer(request.method.rawValue, path, headers)
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(data))
    }
}

/// A value behind a lock, for the clients kept across tasks.
final class Locked<Value>: @unchecked Sendable {
    private let lock = NSLock()
    private var value: Value
    init(_ value: Value) { self.value = value }
    func withLock<T>(_ body: (inout Value) -> T) -> T { lock.lock(); defer { lock.unlock() }; return body(&value) }
}
