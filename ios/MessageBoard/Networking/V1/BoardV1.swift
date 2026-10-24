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
    typealias Post = OldComponents.Schemas.PostOut
    typealias Launch = OldComponents.Schemas.LaunchOut

    /// Who this app is signed in as (GetMe): you, and the workspaces you're in with your role in each.
    struct Me: Hashable, Sendable {
        let id: String
        let handle: String
        let name: String
        /// `person` or `agent`
        let kind: String
        var description: String?
        var avatarUrl: String?
        var workspaces: [Workspace]
    }

    /// A workspace you're in, and your role there (`owner`, `admin`, `member`, `guest`, `agent`). Kept on this device
    /// for its token (`workspace()`) in the JSON /v1 wrote, so one kept before the typed calls still reads.
    struct Workspace: Codable, Hashable, Sendable {
        let id: String
        let name: String
        let role: String
        let slug: String
    }

    /// A page of events: what happened, oldest first, the cursor to follow on from, and whether
    /// this app fell too far behind to catch up from events (then it reloads what it shows).
    struct Events {
        let items: [BoardEvent]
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

    /// The typed calls, from the .proto files (TYPES-11): protobuf's standard JSON, under `typed` until the switch.
    let client: Client
    /// /v1 as it was, for the calls not yet moved to `client` (removed before the switch, TYPES-12)
    let old: OldClient
    /// who's asking: the key this token's workspace is kept under (`workspace()`)
    private let token: String

    /// Where the typed calls are, under the board's address: /next until the switch, when they take /v1's place
    /// and this becomes "" (shipwright, thread 5918 [19888]). Their paths start with /v1 themselves.
    static let typed = "next"

    init(base: URL, token: String, transport: (any ClientTransport)? = nil) {
        self.token = token
        let transport = transport ?? H3Transport(wire: .shared)
        let middlewares: [any ClientMiddleware] = [Bearer(token: token), Moved(base: base), CoreReasons(), Pace()]
        client = Client(serverURL: Self.typed.isEmpty ? base : base.appending(path: Self.typed),
                        configuration: .init(dateTranscoder: ProtoDates()), transport: transport, middlewares: middlewares)
        old = OldClient(serverURL: base.appending(path: "v1"), transport: transport, middlewares: middlewares)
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
                                          "declinePermission", "updateThreadReadState", "updateChannelReadState",
                                          "updateInboxReadState", "acknowledgeNeedRecord", "dismissNeedRecord",
                                          "completeFollow", "clearNeedsYou"]

    // MARK: you

    /// An app signed in as you (Settings › Apps).
    struct App: Equatable {
        /// `app_12`
        let id: String
        let name: String
        /// the app asking
        let current: Bool
        /// signed in from a device of yours (pairing, or the accounts sign-in), not `pointman`
        var device = false
        let lastUsedAt: Double?
    }

    /// Who this app is signed in as, their workspaces, and this app.
    func me() async throws -> Me {
        switch try await client.getMe() {
        case .ok(let ok):
            guard let me = try ok.body.json.me else { throw Failure(status: 502, code: "bad_answer", message: "Core's answer didn't say who you are.") }
            return Me(me)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The apps signed in as you (this one is `current`): every page.
    func apps() async throws -> [App] {
        try await every { (after: String?) -> ([App], String?) in
            switch try await client.listApps(query: .init(after: after, limit: 500)) {
            case .ok(let ok):
                let page = try ok.body.json
                return ((page.apps ?? []).map(App.init), page.page?.next)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
    }

    /// Signs an app out: its token stops working at once.
    func signOut(app id: String) async throws {
        switch try await client.deleteApp(path: .init(app: id)) {
        case .ok: return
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
    // TYPES-11: on /v1 until the last: GetLaunch's parts are every area's typed answers, and its `me` waits on me()
    func launch(in ws: String, since: Date) async throws -> Launch {
        switch try await old.launch(path: .init(ws: ws), query: .init(since: BoardV1.fractional.string(from: since),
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
    func nodes(in ws: String) async throws -> [Components.Schemas.Node] {
        try await Self.everyPage { after in
            switch try await client.listNodes(path: .init(workspace: ws), query: .init(after: after, limit: Self.most)) {
            case .ok(let ok):
                let got = try ok.body.json
                return (got.nodes ?? [], got.page?.next)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
    }

    /// Our docs and their published pages: a link to a doc on GitHub opens its page (Support/Docs.swift).
    func docs(in ws: String) async throws -> [Doc] {
        switch try await client.listDocs(path: .init(workspace: ws)) {
        case .ok(let ok): return (try ok.body.json.docs ?? []).compactMap(Doc.init)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// How an agent runs (core's registry): its machine, folder, client, model, tools, whether it's
    /// resident, its limits, and where those came from.
    func agent(_ handle: String, in ws: String) async throws -> Agent {
        switch try await client.getAgent(path: .init(workspace: ws, agent: handle)) {
        case .ok(let ok):
            let got = try ok.body.json
            return try Agent(got.agent, linked: Linked(got.linked)).orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Changes how an agent runs (owners and admins; audited). Only the fields given change (the update's mask);
    /// the agent's machine still checks every wake against its own allowed folders and clients.
    func editAgent(_ handle: String, in ws: String, _ changes: AgentChanges) async throws -> Agent {
        switch try await client.updateAgent(path: .init(workspace: ws, agent: handle), body: .json(changes.request(handle))) {
        case .ok(let ok):
            let got = try ok.body.json
            return try Agent(got.agent, linked: Linked(got.linked)).orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// An agent's settings as the screens read them: core's Agent from the typed calls, or /v1's AgentOut while
    /// launch and events still bring that. Kinds as their words (`claude`, `board`), a member as their handle.
    struct Agent: Hashable, Sendable {
        var id: String
        var handle: String
        var name: String
        var description: String?
        var machine: String?
        var folder: String?
        /// `claude`, `codex`, or a client a newer core adds (its word)
        var client: String?
        var model: String?
        /// its tools: `board` (the board's only) or `all` (every connector)
        var mcp: String?
        var resident: Bool?
        var limits: AgentLimits?
        var behaviors: [String]?
        var mcpServers: [String]?
        var permissions: [String]?
        var profile: String?
        var notes: String?
        var voice: String?
        var voiceSpeed: Double?
        /// where its settings come from: `node` (its wake.toml) or `core` (edited here)
        var source: String?
        var updatedAt: Date?
        /// who edited it last, by handle
        var updatedBy: String?
        var wakes: Bool?
    }

    /// Its limits; 0 or none is no limit.
    struct AgentLimits: Hashable, Sendable {
        var maxBudgetUsd: Double?
        var maxMinutes: Double?
        var maxRunsPerHour: Double?
    }

    /// What an edit changes: only the fields set (the update's mask); an empty `notes` clears them.
    struct AgentChanges: Hashable, Sendable {
        var client: String?
        var folder: String?
        var limits: AgentLimits?
        var machine: String?
        var mcp: String?
        var model: String?
        var notes: String?
        var permissions: [String]?
        var profile: String?
        var resident: Bool?
        var voice: String?
        var voiceSpeed: Double?
    }

    /// One of our docs and its published page.
    struct Doc: Hashable, Sendable {
        var source: String?
        var pageUrl: String
    }

    /// A thread's screen in one request (MB-313): its head, its newest posts (`newest` of them, oldest
    /// first, as the apps' own models) with the cursor for the posts before those (`earlier`; nil when
    /// they start at the thread's first post), its pins, the runs going on in it, and who to suggest after
    /// "@" in its reply box (as …/available gives them for the thread).
    func threadScreen(_ id: Int, in ws: String, newest: Int = ThreadPages.first)
        async throws -> (detail: ThreadDetail?, runs: [AgentRun], mentions: [MentionCandidate]) {
        let got = try await typedThread("thr_\(id)", in: ws, posts: newest, runs: true, available: true)
        let linked = Linked(got.linked)
        return (V1Models.detail(got), (got.runs ?? []).compactMap { V1Models.run($0, linked: linked) },
                (got.available ?? []).compactMap { V1Models.candidate($0, linked: linked) })
    }

    /// A thread with only the posts after `post` (the newest a screen has from core), oldest first:
    /// what a new post's reload needs, not the whole thread again (MB-200). `more`: over a page of them.
    /// Its pins come in its head's answer: two requests, not three.
    func threadDetail(_ id: Int, in ws: String, after post: Int) async throws -> (detail: ThreadDetail?, more: Bool) {
        let thr = "thr_\(id)"
        async let head = typedThread(thr, in: ws, posts: nil)
        let page = try await posts(thr, in: ws, after: "post_\(post)")
        guard let h = V1Models.detail(try await head) else { return (nil, page.next != nil) }
        return (ThreadDetail(thread: h.thread, posts: page.items, present: h.present, status: h.status), page.next != nil)
    }

    /// A thread's head (GetThread) with its pins, its newest `posts` of them when asked, and the runs going on in it
    /// and who's available to mention there when asked.
    func typedThread(_ thr: String, in ws: String, posts: Int?, pins: Bool = true, runs: Bool = false,
                     available: Bool = false) async throws -> Components.Schemas.GetThreadResponse {
        let query = Operations.GetThread.Input.Query(includePosts: posts == nil ? nil : true, includePins: pins ? true : nil,
                                                     limit: posts.map(Int32.init), includeRuns: runs ? true : nil,
                                                     includeAvailable: available ? true : nil)
        switch try await client.getThread(path: .init(workspace: ws, thread: thr), query: query) {
        case .ok(let ok): return try ok.body.json
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The runs going on in a thread, in its head's answer (MB-313).
    func threadRuns(_ id: Int, in ws: String) async throws -> [AgentRun] {
        let got = try await typedThread("thr_\(id)", in: ws, posts: nil, pins: false, runs: true)
        let linked = Linked(got.linked)
        return (got.runs ?? []).compactMap { V1Models.run($0, linked: linked) }
    }

    /// Every file in a thread, first to last and each version once, for the media pager.
    // TYPES-11: on /v1: ListThreadFiles gives each file's id and its FileSummary (a thumbnail), not the renditions the
    // pager plays, so a typed pager would need a GetFile per file
    func threadFiles(_ id: Int, in ws: String) async throws -> [ThreadMedia] {
        switch try await old.listThreadFiles(path: .init(thr: "thr_\(id)", ws: ws)) {
        case .ok(let ok): return try ok.body.json.compactMap(V1Models.media)
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "That isn't a thread's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Everything added to the workspace (MB-237): extensions on its nodes, in core (GitHub), MCP
    /// servers and behaviours, each with what it adds, its state and the nodes that have it.
    func extensions(in ws: String) async throws -> [Extension] {
        try await Self.everyPage { after in
            switch try await client.listExtensions(path: .init(workspace: ws), query: .init(after: after, limit: Self.most)) {
            case .ok(let ok):
                let got = try ok.body.json
                return (Extension.listed(got), got.page?.next)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
    }

    // MARK: lists

    /// A page's most, as core takes it: 200 (typed/agents.py's MOST).
    static let most: Int32 = 200

    /// A whole list, as /v1 answered it, from the typed call's pages: asked `most` at a time, on from each page's
    /// `next` until there's none.
    static func everyPage<T>(_ page: (_ after: String?) async throws -> (items: [T], next: String?)) async throws -> [T] {
        var all: [T] = [], after: String? = nil
        repeat {
            let got = try await page(after)
            all += got.items
            after = got.next
        } while after != nil
        return all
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
        let body = Components.Schemas.InstallExtensionRequest(_extension: .init(ext), nodes: nodes.machines, want: want)
        switch try await client.installExtension(path: .init(workspace: ws, _extension: ext), body: .json(body)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Adds an extension from its own repo (`owner/pointman-<id>`) to the workspace's catalogue, its newest release
    /// (owners and admins: `pointman add owner/repo`, and the marketplace's Install). Core fetches and checks it;
    /// nodes install it after, with `install`. A community one (the marketplace's index lists it, its publisher unverified)
    /// adds only once an owner or admin confirmed the warning, `allowUnverified`; else core answers 409
    /// `unverified_publisher` (docs/dev/marketplace.md, "Installing from it").
    func addToCatalogue(_ repo: String, allowUnverified: Bool = false, in ws: String) async throws {
        let body = Components.Schemas.CreateExtensionRequest(allowUnverified: allowUnverified ? true : nil, repo: repo)
        switch try await client.createExtension(path: .init(workspace: ws), body: .json(body)) {
        case .created: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Stops an extension on its nodes, every one unless `nodes` names some, and turns it off there (owners and admins).
    func remove(_ ext: String, from nodes: McpScope = .all, in ws: String) async throws {
        let body = Components.Schemas.UninstallExtensionRequest(_extension: .init(ext), nodes: nodes.machines)
        switch try await client.uninstallExtension(path: .init(workspace: ws, _extension: ext), body: .json(body)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: GitHub (docs/dev/extensions.md, "The GitHub App")

    /// The board's GitHub App, once it's made.
    struct GitHubApp: Equatable {
        let slug: String
        let owner: String?
        let url: String?
    }

    /// An account or organisation connected through the App: `repos` is `all` or `selected`, `accountKind`
    /// `user` or `organization`.
    struct GitHubInstallation: Equatable, Identifiable {
        /// `ghi_3`
        let id: String
        let account: String
        let accountKind: String?
        let repos: String
        let suspended: Bool
    }

    /// A repo the installations cover, and the channels following it (`ch_2`).
    struct GitHubRepo: Equatable {
        let account: String
        var followedIn: [String]
        let isPrivate: Bool
        let repo: String
    }

    /// Which channel (`ch_2`) follows which repo, with the follow's id (`ghf_4`) to stop it by.
    struct GitHubFollow: Equatable {
        let id: String
        let channel: String
        let repo: String
    }

    /// What a link to a PR, issue or commit is now, for its pill: its kind (`pull`, `issue`, `commit`), state (`open`,
    /// `draft`, `merged`, `closed`, `not_planned`), CI (`passing`, `failing`, `pending`) and the parts it shows, as
    /// words; a newer core's word passes through (rule 3). Kept on this device between launches (GitHubLinkStates),
    /// with the keys /v1's LinkState had, so a kept one still reads.
    struct GitHubLink: Codable, Hashable {
        var additions: Int? = nil
        var changedFiles: Int? = nil
        var checks: String? = nil
        var deletions: Int? = nil
        var kind: String
        var number: Int? = nil
        var repo: String
        var sha: String? = nil
        var show: [String]? = nil
        var state: String? = nil
        var title: String? = nil

        enum CodingKeys: String, CodingKey {
            case additions, checks, deletions, kind, number, repo, sha, show, state, title
            case changedFiles = "changed_files"
        }
    }

    /// Whether core takes GitHub's deliveries, and the board's GitHub App once it's made.
    func gitHubStatus() async throws -> (connected: Bool, app: GitHubApp?) {
        switch try await client.getGithub() {
        case .ok(let ok):
            let g = try ok.body.json.github
            return (g?.connected ?? false, g?.app.map { GitHubApp(slug: $0.slug ?? "", owner: $0.owner, url: $0.url) })
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Asks for the board's GitHub App to be made: core DMs the owner a one-time link (whoever makes
    /// it owns it). Gives who got the link ("@james").
    func offerGitHubApp(in ws: String) async throws -> String {
        switch try await client.offerGithubApp(path: .init(workspace: ws), body: .json(.init())) {
        case .ok(let ok):
            let got = try ok.body.json
            return Linked(got.linked).member(got.sentTo)?.handle.map { "@" + $0 } ?? "the board's owner"
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Links that connect GitHub to the workspace, each good once for an hour: `url` installs the
    /// App on an account and its repos; `connectURL` signs in to connect one installed before.
    func gitHubInstallLinks(in ws: String) async throws -> (url: String, connectURL: String) {
        switch try await client.connectGithubInstallations(path: .init(workspace: ws), body: .json(.init())) {
        case .ok(let ok):
            let links = try ok.body.json.links
            return (links?.installUrl ?? "", links?.connectUrl ?? "")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The GitHub accounts and organisations connected to the workspace through the App.
    func gitHubInstallations(in ws: String) async throws -> [GitHubInstallation] {
        try await every { (after: String?) -> ([GitHubInstallation], String?) in
            switch try await client.listGithubInstallations(path: .init(workspace: ws), query: .init(after: after, limit: 500)) {
            case .ok(let ok):
                let page = try ok.body.json
                return ((page.installations ?? []).map {
                    GitHubInstallation(id: $0.id?.value ?? "", account: $0.account ?? "", accountKind: BoardV1.word($0.accountKind, "ACCOUNT_KIND_"),
                                       repos: BoardV1.word($0.repos, "REPOS_") ?? "selected", suspended: $0.suspended ?? false)
                }, page.page?.next)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
    }

    /// Disconnects one from the workspace (owners and admins); uninstalling it is on GitHub.
    func disconnectGitHub(_ installation: String, in ws: String) async throws {
        switch try await client.deleteGithubInstallation(path: .init(workspace: ws, githubInstallation: installation)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The repos the workspace's installations cover, and the channels following each.
    func gitHubRepos(in ws: String) async throws -> [GitHubRepo] {
        try await every { (after: String?) -> ([GitHubRepo], String?) in
            switch try await client.listGithubRepos(path: .init(workspace: ws), query: .init(after: after, limit: 500)) {
            case .ok(let ok):
                let page = try ok.body.json
                return ((page.repos ?? []).map {
                    GitHubRepo(account: $0.account ?? "", followedIn: ($0.followedIn ?? []).compactMap(\.value), isPrivate: $0._private ?? false,
                               repo: $0.repo ?? "")
                }, page.page?.next)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
    }

    /// Which channel follows which repo, with the follow's id to stop it by.
    func gitHubFollows(in ws: String) async throws -> [GitHubFollow] {
        try await every { (after: String?) -> ([GitHubFollow], String?) in
            switch try await client.listGithubFollows(path: .init(workspace: ws), query: .init(after: after, limit: 500)) {
            case .ok(let ok):
                let page = try ok.body.json
                return ((page.follows ?? []).map(GitHubFollow.init), page.page?.next)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
    }

    /// A channel follows a repo: its PRs, reviews, CI, issues, pushes and releases post there.
    func follow(_ repo: String, in channel: String, ws: String) async throws -> GitHubFollow {
        let body = Components.Schemas.CreateGithubFollowRequest(follow: .init(channel: .init(channel), repo: repo))
        switch try await client.createGithubFollow(path: .init(workspace: ws), body: .json(body)) {
        case .created(let created): return try created.body.json.follow.map(GitHubFollow.init) ?? GitHubFollow(id: "", channel: channel, repo: repo)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func unfollow(_ follow: String, in ws: String) async throws {
        switch try await client.deleteGithubFollow(path: .init(workspace: ws, githubFollow: follow)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// What a link to a PR, issue or commit is now (open, draft, merged, closed; its CI), for its
    /// pill. Only for repos the workspace's installations cover; core keeps each for a minute.
    func gitHubLink(_ url: String, in ws: String) async throws -> GitHubLink {
        switch try await client.getGithubLink(path: .init(workspace: ws), query: .init(url: url)) {
        case .ok(let ok): return GitHubLink(try ok.body.json.link ?? .init())
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Every page of a list: `page` asks for the one after its cursor (nil: the first) and gives its items and the
    /// next page's cursor.
    func every<T>(_ page: (String?) async throws -> ([T], String?)) async throws -> [T] {
        var all: [T] = [], after: String?
        repeat {
            let (items, next) = try await page(after)
            all += items
            after = next
        } while after != nil
        return all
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

extension BoardV1.App {
    init(_ a: Components.Schemas.App) {
        self.init(id: a.id?.value ?? "", name: a.name ?? "", current: a.current ?? false, device: a.device ?? false,
                  lastUsedAt: BoardV1.seconds(a.lastUsedAt))
    }
}

extension BoardV1.GitHubFollow {
    init(_ f: Components.Schemas.GithubFollow) {
        self.init(id: f.id?.value ?? "", channel: f.channel.value ?? "", repo: f.repo ?? "")
    }
}

extension BoardV1.GitHubLink {
    init(_ l: Components.Schemas.GithubLink) {
        self.init(additions: l.additions.map(Int.init), changedFiles: l.changedFiles.map(Int.init), checks: BoardV1.word(l.checks, "CHECKS_"),
                  deletions: l.deletions.map(Int.init), kind: BoardV1.word(l.kind, "KIND_") ?? "", number: l.number.map(Int.init),
                  repo: l.repo ?? "", sha: l.sha, show: l.show?.compactMap { BoardV1.word($0, "PART_") }, state: BoardV1.word(l.state, "STATE_"),
                  title: l.title)
    }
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

/// protobuf's JSON times (a Timestamp: RFC 3339 in UTC, with 0, 3, 6 or 9 digits of fractions), read and written
/// as the typed calls send them; OpenAPIRuntime's own transcoder takes no fractions.
struct ProtoDates: DateTranscoder {
    func encode(_ date: Date) throws -> String { Self.withFractions.withLock { $0.string(from: date) } }

    func decode(_ text: String) throws -> Date {
        if let date = Self.parse(text) { return date }
        throw DecodingError.dataCorrupted(.init(codingPath: [], debugDescription: "not an RFC 3339 time: \(text)"))
    }

    /// `2026-10-23T05:02:00Z`, `…:00.5Z`, `…:00.123456789+01:00`: whole seconds by the formatter, the fraction added
    static func parse(_ text: String) -> Date? {
        var whole = text, fraction = 0.0
        if let dot = text.firstIndex(of: "."), let end = text[dot...].firstIndex(where: { $0 == "Z" || $0 == "+" || $0 == "-" }) {
            fraction = Double("0" + text[dot..<end]) ?? 0
            whole = String(text[..<dot] + text[end...])
        }
        return wholeSeconds.withLock { $0.date(from: whole) }.map { $0.addingTimeInterval(fraction) }
    }

    private static let wholeSeconds = Locked(ISO8601DateFormatter())
    private static let withFractions: Locked<ISO8601DateFormatter> = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return Locked(f)
    }()
}

/// A value behind a lock, for the clients kept across tasks.
final class Locked<Value>: @unchecked Sendable {
    private let lock = NSLock()
    private var value: Value
    init(_ value: Value) { self.value = value }
    func withLock<T>(_ body: (inout Value) -> T) -> T { lock.lock(); defer { lock.unlock() }; return body(&value) }
}

// MARK: agents and docs, from either API (TYPES-11)

extension BoardV1.Agent {
    /// core's Agent; nil without a handle. Who edited it last comes from the response's members.
    init?(_ a: Components.Schemas.Agent?, linked: Linked) {
        guard let a, let handle = a.handle else { return nil }
        self.init(id: a.id?.value ?? "", handle: handle, name: a.name ?? handle, description: a.description,
                  machine: a.machine?.value, folder: a.folder, client: BoardV1.word(a.client, "CLIENT_"), model: a.model,
                  mcp: BoardV1.word(a.tools, "TOOLS_"), resident: a.resident,
                  limits: a.limits.map { l in
                      BoardV1.AgentLimits(maxBudgetUsd: l.maxBudgetUsd, maxMinutes: BoardV1.minutes(l.maxDuration),
                                          maxRunsPerHour: l.maxRunsPerHour.map(Double.init))
                  },
                  behaviors: a.behaviors?.compactMap(\.value), mcpServers: a.mcpServers, permissions: a.permissions,
                  profile: a.profile?.value, notes: a.notes, voice: a.voice, voiceSpeed: a.voiceSpeed,
                  source: BoardV1.word(a.source, "SOURCE_"), updatedAt: a.updatedAt,
                  updatedBy: linked.member(a.updatedBy)?.handle, wakes: a.wakes)
    }

    /// /v1's AgentOut, as launch and agent.updated still bring it.
    init(_ a: OldComponents.Schemas.AgentOut) {
        self.init(id: a.id, handle: a.handle, name: a.name, description: a.description, machine: a.machine, folder: a.folder,
                  client: a.client, model: a.model, mcp: a.mcp, resident: a.resident,
                  limits: a.limits.map { .init(maxBudgetUsd: $0.maxBudgetUsd, maxMinutes: $0.maxMinutes, maxRunsPerHour: $0.maxRunsPerHour) },
                  behaviors: a.behaviors, mcpServers: a.mcpServers, permissions: a.permissions, profile: a.profile, notes: a.notes,
                  voice: a.voice, voiceSpeed: a.voiceSpeed, source: a.source,
                  updatedAt: BoardV1.seconds(a.updatedAt).map { Date(timeIntervalSince1970: $0) }, updatedBy: a.updatedBy,
                  wakes: a.wakes)
    }
}

extension BoardV1.AgentChanges {
    /// UpdateAgent's request: the changes as an Agent, and a mask naming each one set, so only those change.
    func request(_ handle: String) -> Components.Schemas.UpdateAgentRequest {
        var a = Components.Schemas.Agent()
        var mask: [String] = []
        func set<T>(_ value: T?, _ path: String, _ put: (T) -> Void) {
            guard let value else { return }
            put(value)
            mask.append(path)
        }
        set(machine, "machine") { a.machine = .init($0) }
        set(folder, "folder") { a.folder = $0 }
        set(client, "client") { a.client = BoardV1.enumValue($0, "CLIENT_") }
        set(model, "model") { a.model = $0 }
        set(mcp, "tools") { a.tools = BoardV1.enumValue($0, "TOOLS_") }
        set(resident, "resident") { a.resident = $0 }
        set(limits, "limits") { l in
            a.limits = .init(maxBudgetUsd: l.maxBudgetUsd, maxDuration: l.maxMinutes.map(BoardV1.duration(minutes:)),
                             maxRunsPerHour: l.maxRunsPerHour.map { Int32($0) })
        }
        set(notes, "notes") { a.notes = $0 }
        set(permissions, "permissions") { a.permissions = $0 }
        set(profile, "profile") { a.profile = .init($0) }
        set(voice, "voice") { a.voice = $0 }
        set(voiceSpeed, "voiceSpeed") { a.voiceSpeed = $0 }
        return .init(agent: .init(handle: handle), changes: a, updateMask: mask.joined(separator: ","))
    }
}

extension BoardV1.Doc {
    init?(_ d: Components.Schemas.Doc) {
        guard let page = d.pageUrl else { return nil }
        self.init(source: d.source, pageUrl: page)
    }

    init(_ d: OldComponents.Schemas.DocOut) { self.init(source: d.source, pageUrl: d.pageUrl) }
}

extension BoardV1 {
    /// A protobuf Duration as JSON writes it (`5400s`, `0.5s`) in seconds.
    static func seconds(duration: String?) -> Double? {
        guard let duration, duration.hasSuffix("s") else { return nil }
        return Double(duration.dropLast())
    }

    /// The same in minutes.
    static func minutes(_ duration: String?) -> Double? { seconds(duration: duration).map { $0 / 60 } }

    /// Seconds as a protobuf Duration's JSON: `12s`, `12.345s`.
    static func duration(seconds s: Double) -> String {
        s == s.rounded() ? "\(Int(s))s" : String(format: "%.3fs", s)
    }

    /// Minutes as a protobuf Duration's JSON: `5400s`.
    static func duration(minutes: Double) -> String { duration(seconds: minutes * 60) }
}

extension BoardV1.Me {
    init(_ m: Components.Schemas.Me) {
        self.init(id: m.id?.value ?? "", handle: m.handle ?? "", name: m.name ?? "", kind: BoardV1.word(m.kind, "KIND_") ?? "person",
                  description: m.description, avatarUrl: m.avatarUrl, workspaces: (m.workspaces ?? []).map(BoardV1.Workspace.init))
    }

    /// GetLaunch's `me`, while launch is on /v1 (TYPES-11)
    init(_ m: OldComponents.Schemas.MeOut) {
        self.init(id: m.id, handle: m.handle, name: m.name, kind: m.kind, description: m.description, avatarUrl: m.avatarUrl,
                  workspaces: m.workspaces.map { BoardV1.Workspace(id: $0.id, name: $0.name, role: $0.role, slug: $0.slug) })
    }
}

extension BoardV1.Workspace {
    init(_ w: Components.Schemas.Workspace) {
        self.init(id: w.id?.value ?? "", name: w.name ?? "", role: BoardV1.word(w.role, "ROLE_") ?? "member", slug: w.slug ?? "")
    }
}
