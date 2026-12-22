import CryptoKit
import Foundation
import OpenAPIRuntime
import os

/// An extension's command that didn't answer: its own words, or how long it was given.
struct CommandFailed: LocalizedError {
    let message: String
    var errorDescription: String? { message }
}

enum APIError: LocalizedError {
    case http(Int, String)
    case notPaired
    case moved(URL)

    var errorDescription: String? {
        switch self {
        case .http(let code, let message):
            if code == 401 { return "The server doesn't recognise this phone's token. Pair again from Settings." }
            // core's own words as they are; nothing, or a page that isn't words (a proxy's HTML, a bucket's XML): its status
            let said = message.trimmingCharacters(in: .whitespacesAndNewlines)
            if said.isEmpty || said.hasPrefix("<") || said.hasPrefix("{") { return "The board answered \(code)." }
            return said
        case .notPaired: return "Not connected to a server yet."
        case .moved(let url): return "The board moved to \(url.host ?? url.absoluteString)."
        }
    }
}

extension Notification.Name {
    static let boardMoved = Notification.Name("boardMoved")
}

/// The apps' one client for core. Every call goes through API v1 (Networking/V1/BoardV1), and what
/// comes back is the apps' own models (V1Models), so the screens don't know which shapes core uses.
/// Uploads, telemetry and usage are plain requests to /v1 paths (`request`/`fetch`): uploads report
/// their progress, and telemetry's chart specs are untyped in core's spec.
struct API {
    let baseURL: URL
    let token: String

    /// The session most requests go on now: Wire replaces it when its connection dies (MB-223).
    static var session: URLSession { Wire.shared.session }

    static let decoder: JSONDecoder = {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return d
    }()

    static let encoder: JSONEncoder = {
        let e = JSONEncoder()
        e.keyEncodingStrategy = .convertToSnakeCase
        return e
    }()

    /// Media URLs come back relative to the server ("/media/..."); make them absolute.
    func url(_ path: String) -> URL {
        URL(string: path, relativeTo: baseURL)?.absoluteURL ?? baseURL
    }

    /// Where to stream or download a file from: straight from the bucket when the server gave a
    /// direct link (video, 3D, documents), otherwise through the board.
    func media(_ file: FileRef) -> URL {
        file.streamUrl.flatMap(URL.init(string:)) ?? url(file.url)
    }

    private var v1: BoardV1 { BoardV1(self) }
    /// This app's workspace: asked of core once per token (BoardV1.workspace).
    private func ws() async throws -> String { try await v1.workspace().id }

    // MARK: you

    func me() async throws -> Me {
        let me = try await v1.me()
        return Me(name: me.name, role: me.workspaces.first?.role ?? "member")
    }

    // MARK: the first screen

    /// Everything the first screen needs, in one request (GET …/launch; ionet and iolaunch, thread 7376):
    /// it was about 17. Each part is what its own call here gives, nil when core couldn't make it
    /// (`errors` says why), so the rest still draws. `since`: the app's local midnight, for Today's runs,
    /// results and tasks done.
    func launch(since: Date) async throws -> Launch {
        let v1 = v1
        let got = try await v1.launch(in: try await ws(), since: since)
        let me = got.me?.me.map(BoardV1.Me.init)
        if let me { await v1.learn(me) }                  // first: DMs are titled by who you are
        let agents = got.agents.map { a in
            let linked = Linked(a.linked)
            return Dictionary((a.agents ?? []).compactMap { BoardV1.Agent($0, linked: linked) }.map { ($0.handle, $0) },
                              uniquingKeysWith: { a, _ in a })
        }
        return Launch(
            cursor: got.cursor?.id ?? "",
            me: me.map { WhoAmI(name: $0.name, role: $0.workspaces.first?.role ?? "member", member: V1Models.member($0)) },
            members: got.members.map { ($0.members ?? []).map { V1Models.member($0, agents: agents) } },
            channels: got.channels.map { c in
                let linked = Linked(c.linked)
                return (c.channels ?? []).compactMap { V1Models.channel($0, linked: linked) }
            },
            inbox: got.inbox.map { V1Models.inbox($0) },
            needsYou: got.needsYou.map { n in
                let linked = Linked(n.linked)
                return (n.items ?? []).compactMap { V1Models.needsYou($0, linked: linked) }
            },
            asked: got.asked.map { a in
                let linked = Linked(a.linked)
                return (a.items ?? []).compactMap { V1Models.asked($0, linked: linked) }
            },
            runs: got.runs.map { r in
                let linked = Linked(r.linked)
                return (r.runs ?? []).compactMap { V1Models.run($0, linked: linked) }
            },
            status: got.status?.workspaceStatus.map { V1Models.status($0, nodes: got.nodes?.nodes ?? []) },
            machineKeys: got.machines.map { m in
                let linked = Linked(m.linked)
                return (m.machines ?? []).compactMap { V1Models.machineKey($0, linked: linked) }
            },
            config: got.config.map { AppConfig($0.config ?? .init(), linked: Linked($0.linked)) },
            themes: got.themesVersion.map(Int.init),
            layout: got.layout.map { PaneLayout($0.layout ?? .init(), linked: Linked($0.linked)) },
            docs: got.docs.map { ($0.docs ?? []).compactMap(BoardV1.Doc.init) },
            extensions: got.extensions.map(BoardV1.Extension.listed),
            projects: got.projects.map { ($0.projects ?? []).sorted { ($0.rank ?? "") < ($1.rank ?? "") }.compactMap(ConnectedProject.init) },
            closed: got.closed?.tasks,
            today: got.today.map(TodayPage.init),
            errors: Dictionary((got.errors ?? []).map { (BoardV1.word($0.part, "PART_") ?? "", $0.message ?? "") },
                               uniquingKeysWith: { a, _ in a }))
    }

    /// The first screen as GET …/launch answers it, in the apps' own models.
    struct Launch {
        /// where to follow core's events from: read before the rest, so nothing made meanwhile is missed
        var cursor: String
        var me: WhoAmI?
        var members: [Member]?
        var channels: [Channel]?
        /// what's arrived since `since`
        var inbox: InboxPage?
        var needsYou: [NeedsYouItem]?
        /// Asked of you (MB-849), oldest first
        var asked: [NeedsYouItem]?
        /// every run at work since `since`, the running ones too
        var runs: [AgentRun]?
        /// core and the machines' nodes (`status()`)
        var status: ServerStatus?
        var machineKeys: [MachineKey]?
        var config: AppConfig?
        /// your themes' version: asked for (`myThemes`) only when it moved
        var themes: Int?
        var layout: PaneLayout?
        var docs: [BoardV1.Doc]?
        var extensions: [BoardV1.Extension]?
        var projects: [ConnectedProject]?
        /// tasks done since `since`
        var closed: [Components.Schemas.Task]?
        /// Today's sections in your order, for your day (docs/dev/today.md)
        var today: TodayPage?
        /// the parts core couldn't make, and why
        var errors: [String: String]
    }

    // MARK: channels and your groups

    /// Your channels and DMs, every page. `archived`: only the archived ones (true), only the open ones (false), or both.
    func channels(archived: Bool? = false) async throws -> [Channel] {
        try await v1.channels(in: try await ws(), archived: archived)
    }

    func channel(_ id: Int) async throws -> Channel { try await v1.channel("ch_\(id)", in: try await ws()) }

    /// The channels you're not in, newest first, with the words in their name or topic; `after`: the last page's `next`.
    func browseChannels(_ query: String? = nil, after: String? = nil, limit: Int = 50) async throws -> ChannelPage {
        let page = try await v1.browse(query, in: try await ws(), after: after, limit: limit)
        return ChannelPage(channels: page.items, hasMore: page.next != nil, next: page.next)
    }

    /// Makes a channel, with its first post when there's something to say: you're in it.
    func createChannel(name: String, topic: String? = nil, body: String = "", attachments: [(Int, Int?)] = []) async throws -> Channel {
        try await v1.newChannel(name, topic: topic, text: body, files: attachments.map { "file_\($0.0)" }, in: try await ws())
    }

    func renameChannel(_ id: Int, to name: String) async throws -> Channel {
        try await v1.renameChannel("ch_\(id)", in: try await ws(), to: name)
    }

    /// Archives a channel, or brings it back (MB-638): the channel as core has it now.
    func archiveChannel(_ id: Int) async throws -> Channel { try await v1.archiveChannel("ch_\(id)", in: try await ws()) }
    func restoreChannel(_ id: Int) async throws -> Channel { try await v1.restoreChannel("ch_\(id)", in: try await ws()) }

    func joinChannel(_ id: Int) async throws -> Channel { try await v1.joinChannel("ch_\(id)", in: try await ws()) }
    func leaveChannel(_ id: Int) async throws { try await v1.leaveChannel("ch_\(id)", in: try await ws()) }
    func channelMembers(_ id: Int) async throws -> [Member] { try await v1.channelMembers("ch_\(id)", in: try await ws()) }

    /// The DM with these people: one per set of people.
    func openDM(with handles: [String]) async throws -> Channel {
        try await v1.openDM(with: handles, in: try await ws())
    }

    /// Your groups, in your order.
    func groups() async throws -> [ChannelGroup] { try await v1.groups(in: try await ws()) }
    func createGroup(_ name: String) async throws -> ChannelGroup { try await v1.newGroup(name, in: try await ws()) }
    func renameGroup(_ id: Int, to name: String) async throws -> ChannelGroup {
        try await v1.editGroup("grp_\(id)", in: try await ws(), name: name)
    }
    func foldGroup(_ id: Int, _ folded: Bool) async throws -> ChannelGroup {
        try await v1.editGroup("grp_\(id)", in: try await ws(), folded: folded)
    }
    /// Puts a group after another, or first.
    func moveGroup(_ id: Int, after: Int?) async throws -> ChannelGroup {
        try await v1.editGroup("grp_\(id)", in: try await ws(), after: .some(after.map { "grp_\($0)" }))
    }
    func deleteGroup(_ id: Int) async throws { try await v1.deleteGroup("grp_\(id)", in: try await ws()) }
    /// Puts a channel in one of your groups (nil: none), after another there (nil: first); the group it's in now.
    func moveChannel(_ id: Int, to group: Int?, after: Int? = nil) async throws -> ChannelGroup? {
        try await v1.moveChannel("ch_\(id)", to: group.map { "grp_\($0)" }, after: after.map { "ch_\($0)" }, in: try await ws())
    }

    // MARK: posts

    /// Your unread posts that @mention you in a channel and its threads, oldest first: the ones its @N counts (MB-611).
    func mentions(in channel: Int) async throws -> [MentionStop] {
        let ws = try await ws()
        var stops: [MentionStop] = []
        var after: String?
        for _ in 0..<5 {
            let page = try await v1.mentions(in: "ch_\(channel)", ws: ws, after: after)
            stops += page.items.compactMap { m in
                guard let post = BoardV1.number(m.post), let ch = BoardV1.number(m.channel) else { return nil }
                return MentionStop(channel: ch, post: post, order: post, inThread: BoardV1.number(m.inThread))
            }
            guard let next = page.next else { break }
            after = next
        }
        return stops
    }

    /// A channel's screen in one request (MB-313): the channel with its newest posts (MB-200: `earlier`
    /// pages back, `earlierPosts`) and pins, and the runs going on in it.
    func channelScreen(_ id: Int) async throws -> (detail: ChannelDetail, runs: [AgentRun]) {
        let got = try await v1.channelScreen(id, in: try await ws())
        API.mentions.withLock { $0[mentionKey(id)] = (Date(), got.mentions) }
        return (try got.detail.orThrow(), got.runs)
    }

    /// Who to suggest after "@" in a channel, as its own answer brought them in the last 5 minutes: the
    /// reply box needn't ask for them (it was a request a channel opened).
    func keptMentions(channel: Int) -> [MentionCandidate]? {
        guard let kept = API.mentions.withLock({ $0[mentionKey(channel)] }), Date().timeIntervalSince(kept.at) < 300 else { return nil }
        return kept.list
    }

    private static let mentions = Locked<[String: (at: Date, list: [MentionCandidate])]>([:])
    private func mentionKey(_ channel: Int) -> String { "\(baseURL.absoluteString) \(token) \(channel)" }

    /// The runs going on in a channel, in its head's answer.
    func channelRuns(_ id: Int) async throws -> [AgentRun] {
        try await v1.channelRuns(id, in: try await ws())
    }

    /// A channel with only the posts after `post`, oldest first; `more` when there are over a page of them.
    func channelDetail(_ id: Int, after post: Int) async throws -> (detail: ChannelDetail, more: Bool) {
        let got = try await v1.channelDetail(id, in: try await ws(), after: post)
        return (try got.detail.orThrow(), got.more)
    }

    /// A channel's posts before `cursor` (ChannelDetail.earlier), oldest first, and the cursor for the
    /// ones before those: what scrolling up brings in.
    func earlierPosts(in channel: Channel, before cursor: String, limit: Int = ChannelPages.more) async throws -> ChannelPages.Page {
        let page = try await v1.posts("ch_\(channel.id)", in: try await ws(), after: cursor, newest: true, limit: limit)
        return ChannelPages.Page(posts: page.items.reversed(), earlier: page.next)
    }

    /// Every file in a channel and its threads, first to last, for swiping through them.
    func channelMedia(_ id: Int) async throws -> [ChannelMedia] {
        try await v1.channelFiles(id, in: try await ws())
    }

    /// A post in a channel, or (`answer`) a reply in a thread there.
    func post(in channel: Int, body: String, attachments: [(Int, Int?)] = [], answer: PostAnswer? = nil) async throws -> Message {
        try await v1.post(in: "ch_\(channel)", ws: try await ws(), text: body, files: attachments.map { "file_\($0.0)" },
                          answer: answer)
    }

    // MARK: threads (docs/dev/replies.md, Support/Replies.swift)

    /// A thread: its first post, then its replies in time order (every page of them).
    func thread(_ root: Int) async throws -> [Message] {
        let ws = try await ws()
        var out: [Message] = []
        var after: String?
        repeat {
            let page = try await v1.threadPosts("post_\(root)", in: ws, after: after)
            out += page.items
            after = page.next
        } while after != nil && out.count < 2000
        return out
    }

    /// Follow a thread, or stop.
    func follow(_ root: Int, on: Bool) async throws {
        try await v1.follow("post_\(root)", in: try await ws(), on: on)
    }

    func follows(unread: Bool = false) async throws -> [ThreadFollow] {
        try await v1.follows(in: try await ws(), unread: unread)
    }

    /// Marks a channel read up to a post, or all of it.
    func markChannelRead(_ id: Int, upTo message: Int? = nil) async throws {
        try await v1.readChannel("ch_\(id)", in: try await ws(), through: message.map { "post_\($0)" })
    }

    /// Marks a thread (its first post) read up to a reply, or all of it.
    func markThreadRead(_ root: Int, upTo reply: Int? = nil) async throws {
        try await v1.readThread("post_\(root)", in: try await ws(), through: reply.map { "post_\($0)" })
    }

    /// Your reaction on a post, on if it wasn't, off if it was; the post as it is now.
    func react(to m: Message, emoji: String) async throws -> ReactionResult {
        let on = !m.reactions.contains { $0.emoji == emoji && $0.mine }
        try await v1.react("post_\(m.id)", in: try await ws(), emoji: emoji, on: on)
        return ReactionResult(on: on, message: m.reacting(emoji, on: on, as: Directory.shared.me ?? ""))
    }

    /// Answer a decision with an option (from 1), or in your own words.
    func answer(_ message: Int, choice: Int? = nil, text: String? = nil) async throws -> AnswerResult {
        try await v1.answer("post_\(message)", in: try await ws(), choice: choice, text: text)
    }

    /// Mark a decision as already made: the option it came to (from 1), or what was decided in words.
    func settle(_ message: Int, choice: Int? = nil, text: String? = nil) async throws -> Decision {
        try await v1.settle("post_\(message)", in: try await ws(), choice: choice, text: text)
    }

    /// Taps an extension's button (n counts every actions block's buttons in order).
    func tapAction(message: Int, n: Int) async throws -> Message {
        try await v1.tapAction("post_\(message)", n: n, in: try await ws())
    }

    func edit(message: Int, body: String) async throws -> Message {
        try await v1.edit("post_\(message)", in: try await ws(), text: body)
    }

    func deleteMessage(_ id: Int) async throws { try await v1.delete("post_\(id)", in: try await ws()) }

    // MARK: what's for you

    func inbox(limit: Int = 100) async throws -> InboxPage {
        try await v1.inbox(in: try await ws(), limit: min(limit, 200)).page
    }

    /// Everything in your inbox since a time (Today's Done today), following the pages back, so a
    /// busy day's older results aren't cut off at the newest 100 (MB-27).
    func inbox(since: Double, maxPages: Int = 10) async throws -> [InboxItem] {
        let ws = try await ws()
        var all: [InboxItem] = []
        var after: String?
        for _ in 0..<maxPages {
            let page = try await v1.inbox(in: ws, after: after, limit: 200)
            let items = page.page.items
            all += items
            guard let next = page.next, let oldest = items.map(\.message.createdAt).min(), oldest >= since else { break }
            after = next
        }
        return all.filter { $0.message.createdAt >= since }
    }

    func unreadInbox() async throws -> Int { try await v1.inbox(in: try await ws(), limit: 1).page.unread }

    /// What's waiting on you: open decisions and agents' questions, newest first.
    func needsYou() async throws -> [NeedsYouItem] {
        try await v1.needsYou(in: try await ws())
    }

    /// What's been asked of you (MB-849), oldest first: Needs you's shape, questions and requests only.
    func asked() async throws -> [NeedsYouItem] {
        try await v1.asked(in: try await ws())
    }

    /// Take something off Needs you or Asked of you: dealt with (complete), or off without acting (dismissed). No
    /// reason: complete.
    func needsYouDone(_ message: Int, reason: NeedsAct? = nil) async throws {
        try await v1.done("post_\(message)", reason: reason, in: try await ws())
    }

    /// The records waiting on you (a blocked program, a failed session, a done build), newest first.
    func needsRecords() async throws -> [NeedRecord] {
        try await v1.needsRecords(in: try await ws())
    }

    /// You've seen this version of a record (a done one goes from Needs you until it changes).
    func needsRecordSeen(_ id: String, version: Int) async throws {
        try await v1.recordSeen(id, version: version, in: try await ws())
    }

    /// Off your Needs you without acting, whatever its state, until it changes past this version (MB-616).
    func needsRecordDismiss(_ id: String, version: Int) async throws {
        try await v1.recordDismiss(id, version: version, in: try await ws())
    }

    /// Your pins, newest first (MB-624): up to `most` of them, and whether that's all.
    func pins(most: Int = 800) async throws -> (pins: [PostPin], all: Bool) {
        let ws = try await ws()
        var all: [PostPin] = [], after: String?
        repeat {
            let page = try await v1.pins(in: ws, after: after, limit: 200)
            all += page.items
            after = page.next
        } while after != nil && all.count < most
        return (all, after == nil)
    }

    /// Pins a post, alone or with its thread; the pin as core has it now.
    func pin(_ post: Int, withThread: Bool) async throws -> PostPin? {
        try await v1.pin("post_\(post)", withThread: withThread, in: try await ws())
    }

    func unpin(_ post: Int) async throws {
        try await v1.unpin("post_\(post)", in: try await ws())
    }

    /// `in:ch_12` in what's typed (the In chip) searches that channel: core takes it apart from the words.
    func search(_ q: String, limit: Int? = nil) async throws -> SearchResults {
        let channel = BoardSearch.filters(q).first { $0.key == "in" && $0.value.hasPrefix("ch_") }
        let words = channel == nil ? q : BoardSearch.clearing("in", in: q).trimmingCharacters(in: .whitespaces)
        guard !words.isEmpty else { return SearchResults(messages: [], assets: []) }     // a channel with no words yet
        return try await v1.search(words, channel: channel?.value, in: try await ws(), limit: limit)
    }

    /// A visit to a channel or a task starts (Support/Engagements.swift): its id, for the close.
    func openEngagement(_ subject: String, from source: BoardV1.EngageSource, query: String?) async throws -> String {
        try await v1.openEngagement(subject, from: source, query: query, in: try await ws())
    }

    /// The visit ends: seconds on screen, and whether the end was seen.
    func closeEngagement(_ id: String, dwell: Double, readToEnd: Bool) async throws {
        try await v1.closeEngagement(id, dwell: dwell, readToEnd: readToEnd, in: try await ws())
    }

    /// Who to suggest after "@" here: those in this channel, then who'd answer now.
    func mentionCandidates(channel: Int? = nil, asset: Int? = nil) async throws -> [MentionCandidate] {
        try await v1.available(in: try await ws(), channel: channel.map { "ch_\($0)" })
    }

    // MARK: agents' runs and machines' jobs

    func activeRuns(channel: Int? = nil) async throws -> [AgentRun] {
        try await v1.runs(in: try await ws(), active: true, channel: channel.map { "ch_\($0)" })
    }

    func recentRuns(limit: Int = 20) async throws -> [AgentRun] {
        try await v1.runs(in: try await ws(), limit: limit)
    }

    /// What a run has done, oldest first (each change in its activity), for the history behind its status line.
    func runActivity(_ id: Int) async throws -> [RunStep] {
        try await v1.runActivity("run_\(id)", in: try await ws())
    }

    func cancelRun(_ id: Int) async throws -> AgentRun {
        try await v1.stop("run_\(id)", in: try await ws())
    }

    func requests(status: String? = nil) async throws -> [ReviewRequest] {
        try await v1.jobs(in: try await ws(), status: status)
    }

    func createRequest(_ kind: String, params: [String: JSONValue] = [:]) async throws -> ReviewRequest {
        try await v1.newJob(kind, params: params, in: try await ws())
    }

    func cancelRequest(_ id: Int) async throws -> ReviewRequest {
        try await v1.cancel("job_\(id)", in: try await ws())
    }

    // MARK: the vault: named secrets, who may use them, and every use (never a value)

    func vault() async throws -> [VaultItem] { try await v1.secrets(in: try await ws()) }
    func vaultItem(_ name: String) async throws -> VaultItem {
        try await v1.secret(name, in: try await ws())
    }
    func revokeVault(_ name: String) async throws -> VaultRevoked {
        VaultRevoked(ok: true, savedAt: try await v1.revoke(name, in: try await ws()))
    }
    func removeVaultAccess(_ name: String, handle: String) async throws {
        _ = try await v1.removeAccess(to: name, from: handle, in: try await ws())
    }

    // machines that hold secrets for their agents: approved by a person, after comparing fingerprints
    func machineKeys() async throws -> [MachineKey] { try await v1.machineKeys(in: try await ws()) }
    func approveMachine(_ machine: String, fingerprint: String) async throws -> MachineKey {
        try await v1.approve(machine, fingerprint: fingerprint, in: try await ws())
    }
    /// A machine's settings changed (MB-782): only the paths in `mask`, with the version read
    func updateNodeSettings(machine: String, settings: KeepAwakeSettings, mask: [String], version: String?) async throws -> AwakeWriteResult {
        try await v1.updateNodeSettings(machine: machine, settings: settings, mask: mask, version: version, in: try await ws())
    }
    /// a queued settings change's job (MB-782)
    func awakeJob(_ id: String) async -> AwakeJobState? {
        guard let ws = try? await ws() else { return nil }
        return await v1.awakeJob(id, in: ws)
    }
    func rejectMachine(_ machine: String) async throws { try await v1.reject(machine, in: try await ws()) }

    // MARK: files and notes

    /// A file with its versions (newest first) and its notes.
    func asset(_ id: Int) async throws -> Asset {
        let ws = try await ws()
        async let file = v1.file("file_\(id)", in: ws)
        async let notes = v1.notes(on: "file_\(id)", in: ws)
        let (f, linked) = try await file
        var asset = try V1Models.asset(f, linked: linked).orThrow()
        let (all, authors) = try await notes
        asset.notes = all.compactMap { V1Models.note($0, linked: authors) }
        return asset
    }

    /// The posts that attach this file, newest first.
    func assetMessages(_ id: Int) async throws -> [Message] {
        try await v1.filePosts("file_\(id)", in: try await ws())
    }

    func deleteAsset(_ id: Int) async throws { try await v1.deleteFile("file_\(id)", in: try await ws()) }

    func addNote(asset: Int, _ body: NoteBody) async throws -> Note {
        let (note, linked) = try await v1.newNote(on: "file_\(asset)", in: try await ws(), text: body.body, timecode: body.timecode,
                                                  version: body.versionId.map { "ver_\($0)" }, x: body.x, y: body.y)
        return try V1Models.note(note, linked: linked).orThrow()
    }

    func patchNote(_ id: Int, _ body: NotePatchBody) async throws -> Note {
        let (note, linked) = try await v1.editNote("note_\(id)", in: try await ws(), text: body.body, resolved: body.resolved)
        return try V1Models.note(note, linked: linked).orThrow()
    }

    func deleteNote(_ id: Int) async throws { try await v1.deleteNote("note_\(id)", in: try await ws()) }

    // MARK: uploads (photos and videos from the phone)

    /// The bucket: presigned part URLs carry their own auth, so no token and a few connections side by side.
    /// A part that sends nothing for 30 s has stalled (it happens on the bucket's HTTP/2): retry it.
    static let bucket: URLSession = {
        let config = URLSessionConfiguration.default
        config.timeoutIntervalForRequest = 30
        config.httpMaximumConnectionsPerHost = 12
        config.urlCache = nil
        return URLSession(configuration: config)
    }()

    /// Files up to this size go through core in one request, and core puts them in the bucket.
    /// From far away that's 5-10x faster than PUTting to the bucket directly: its HTTP/2 window
    /// held a single part to ~300 KB/s, and sometimes stalled it outright (a pasted screenshot "stuck").
    static let throughBoard = 16 * 1024 * 1024

    /// How an upload goes on, as core says: done, or the rest through core from `received`, or in the bucket's parts.
    private struct Upload {
        var id: String?
        var done = false
        var bucket = false
        var received = 0
        var partSize: Int?
        var parts: [(number: Int, url: String)]?

        /// CreateUpload's and CompleteUpload's
        init(_ u: Components.Schemas.Upload?) {
            id = u?.id
            done = u?.done ?? false
            bucket = BoardV1.word(u?.via, "VIA_") == "bucket"
            received = u?.received.flatMap { Int($0) } ?? 0
            partSize = u?.partSize.flatMap { Int($0) }
            parts = u?.parts?.map { (number: Int($0.number ?? 0), url: $0.url ?? "") }
        }
    }

    /// What a piece of bytes sent through core comes back with: how far the upload's got. That route takes bytes, so it
    /// stays plain, at its own path (shipwright, 5918 [20207]).
    private struct Piece: Decodable {
        let done: Bool
        let received: Int
    }

    /// Upload bytes; returns the sha256. Core says how (CreateUpload): through itself (in one request up to 16 MiB,
    /// in resumable 4 MB pieces beyond), or straight to the bucket in parts, twelve at a time. The bytes go as plain
    /// requests rather than the generated client's, so each can report the bytes it's sent.
    func upload(_ data: Data, mime: String, progress: @escaping (Double) -> Void = { _ in }) async throws -> String {
        try await upload(data, sha: sha256Hex(data), mime: mime, progress: progress)
    }

    /// Upload a file as it is on disk, a piece at a time: it's never read whole, so a clip of several GB goes up as
    /// a photo does. Mapping one whole was more than iOS lets an app map, "The file … couldn't be opened" (MB-886).
    func upload(file url: URL, mime: String, progress: @escaping (Double) -> Void = { _ in }) async throws -> String {
        let bytes = try FileBytes(url)
        return try await upload(bytes, sha: try sha256Hex(file: url), mime: mime, progress: progress)
    }

    private func upload(_ data: some UploadBytes, sha: String, mime: String,
                        progress: @escaping (Double) -> Void) async throws -> String {
        let ws = try await ws()
        let base = "/v1/workspaces/\(ws)/uploads"
        let ask = Components.Schemas.CreateUploadRequest(mime: mime, sha256: sha, size: String(data.count))
        for _ in 0..<5 {
            let up: Upload
            switch try await v1.client.createUpload(path: .init(workspace_id: ws), body: .json(ask)) {
            case .created(let created): up = Upload(try created.body.json.upload)
            case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
            }
            if up.done { progress(1); return sha }
            guard let uid = up.id else { throw APIError.http(0, "core didn't start the upload") }
            if up.bucket {
                if try await uploadParts(data, up, ws: ws, progress: progress) { return sha }
                try await Task.sleep(for: .seconds(2))      // then fresh URLs for whatever is missing
                continue
            }
            var offset = up.received
            let chunk = data.count <= API.throughBoard ? data.count : 4 * 1024 * 1024
            while offset < data.count {
                let end = min(offset + chunk, data.count)
                var req = request("PUT", "\(base)/\(uid)", query: ["offset": String(offset)])
                req.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
                req.timeoutInterval = 60
                let sent = offset, total = Double(max(data.count, 1))
                let (body, response) = try await API.session.upload(
                    for: req, from: try data.read(offset..<end),
                    delegate: SentBytes { progress(min(Double(sent + Int($0)) / total, 1)) })
                let code = (response as? HTTPURLResponse)?.statusCode ?? 0
                guard (200..<300).contains(code) else { throw APIError.http(code, String(data: body, encoding: .utf8) ?? "") }
                let now = try JSONDecoder().decode(Piece.self, from: body)
                if now.done { progress(1); return sha }
                offset = now.received
            }
            return sha
        }
        throw APIError.http(0, "the upload kept failing; try again on a better connection")
    }

    /// PUT the missing parts in parallel, then have core stitch and check them. False: try again.
    /// Progress counts the bytes each part has sent so far, not just finished parts: a screenshot is a
    /// single part, so counting parts left the ring at zero until the very end.
    private func uploadParts(_ data: some UploadBytes, _ up: Upload, ws: String,
                             progress: @escaping (Double) -> Void) async throws -> Bool {
        guard let partSize = up.partSize, let parts = up.parts else { return false }
        let meter = UploadMeter(done: up.received, total: data.count, report: progress)
        var unreadable: Error?      // the file went from under it: no round would do better
        let ok = await withTaskGroup(of: Bool.self) { group -> Bool in
            var queue = parts[...]
            func next() {
                guard unreadable == nil, !Task.isCancelled, let part = queue.popFirst(), let url = URL(string: part.url)
                else { return }
                let lower = (part.number - 1) * partSize
                // only the parts in flight are in memory: twelve of core's parts (8 MiB each, as it chooses them)
                let body: Data
                do { body = try data.read(lower..<min(lower + partSize, data.count)) } catch {
                    unreadable = error
                    return
                }
                group.addTask {
                    var req = URLRequest(url: url)
                    req.httpMethod = "PUT"
                    for attempt in 0..<3 {
                        let sending = SentBytes { meter.sending(part.number, $0) }
                        if let (_, response) = try? await API.bucket.upload(for: req, from: body, delegate: sending) {
                            let code = (response as? HTTPURLResponse)?.statusCode ?? 0
                            if code == 200 { meter.finished(part.number, body.count); return true }
                            if [400, 403, 404].contains(code) { meter.sending(part.number, 0); return false }   // expired or aborted: ask again
                        }
                        meter.sending(part.number, 0)
                        try? await Task.sleep(for: .seconds(Double(2 << attempt)))
                    }
                    return false
                }
            }
            for _ in 0..<12 { next() }
            var allOK = true
            for await done in group {
                if !done { allOK = false }
                next()
            }
            return allOK
        }
        if let unreadable { throw unreadable }
        try Task.checkCancellation()        // cancelled (MB-889): no more rounds
        guard ok, let uid = up.id else { return false }
        // CompleteUpload, as a plain request: core stitches and checks the parts, which can take minutes, longer than
        // the client's transport waits for a write
        var req = request("POST", "\(BoardV1.typedPrefix)/v1/workspaces/\(ws)/uploads/\(uid):complete",
                          body: try BoardV1.protoEncoder.encode(Components.Schemas.CompleteUploadRequest(upload: .init(uid))))
        req.timeoutInterval = 600
        let (body, response) = try await API.session.data(for: req)
        let code = (response as? HTTPURLResponse)?.statusCode ?? 0
        if code == 409 { return false }   // some parts never arrived
        guard (200..<300).contains(code) else { throw APIError.http(code, String(data: body, encoding: .utf8) ?? "") }
        return true
    }

    /// An upload's progress across its parts: finished parts plus what each part in flight has sent
    /// (a retried part starts again from zero). Called from URLSession's delegate queue.
    private final class UploadMeter: @unchecked Sendable {
        private let lock = NSLock()
        private var done: Int
        private var inFlight: [Int: Int64] = [:]
        private let total: Double
        private let report: (Double) -> Void

        init(done: Int, total: Int, report: @escaping (Double) -> Void) {
            self.done = done
            self.total = Double(max(total, 1))
            self.report = report
            report(Double(done) / self.total)
        }

        func sending(_ part: Int, _ bytes: Int64) { update { $0.inFlight[part] = bytes } }
        func finished(_ part: Int, _ bytes: Int) { update { $0.inFlight[part] = nil; $0.done += bytes } }

        private func update(_ change: (UploadMeter) -> Void) {
            lock.lock()
            change(self)
            let fraction = min((Double(done) + Double(inFlight.values.reduce(0, +))) / total, 1)
            lock.unlock()
            report(fraction)
        }
    }

    /// One request's bytes sent so far, from its own upload task.
    private final class SentBytes: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
        let onSent: (Int64) -> Void
        init(_ onSent: @escaping (Int64) -> Void) { self.onSent = onSent }

        func urlSession(_ session: URLSession, task: URLSessionTask, didSendBodyData bytesSent: Int64,
                        totalBytesSent: Int64, totalBytesExpectedToSend: Int64) {
            onSent(totalBytesSent)
        }
    }

    /// A file from uploaded bytes: one rendition per file (the photo, its thumbnail, a video's poster).
    func createAttachment(name: String, kind: String, files: [FileBody]) async throws -> CreatedAttachment {
        let renditions = files.map {
            Components.Schemas.NewRendition(duration: $0.duration.map { BoardV1.duration($0) }, height: $0.height.map(Int32.init), mime: $0.mime,
                                            name: $0.name, role: $0.role, sha256: $0.sha256, width: $0.width.map(Int32.init))
        }
        let f = try await v1.newFile(name, kind: kind, renditions: renditions, in: try await ws())
        guard let id = BoardV1.number(f.id), let version = BoardV1.number(f.latest?.id) else {
            throw APIError.http(0, "core made the file without a version")
        }
        return CreatedAttachment(id: id, versionId: version)
    }

    // MARK: people and you

    /// Who you are, with your picture and description.
    func whoami() async throws -> WhoAmI {
        let me = try await v1.me()
        return WhoAmI(name: me.name, role: me.workspaces.first?.role ?? "member", member: V1Models.member(me))
    }

    /// Everyone in the workspace, with their pictures and descriptions; which agents wake when
    /// mentioned, and which members are agents' sessions, from the agents list.
    func members() async throws -> [Member] {
        let ws = try await ws()
        async let people = v1.members(in: ws)
        async let agents = v1.agents(in: ws)
        let byHandle = Dictionary(try await agents.map { ($0.handle, $0) }, uniquingKeysWith: { a, _ in a })
        let got = try await people
        return got.members.map { V1Models.member($0, agents: byHandle, linked: got.linked) }
    }

    /// Someone's profile and a page of their posts; `after`: the last page's `next`.
    func profile(_ handle: String, after: String? = nil) async throws -> MemberProfile {
        try await v1.profile(handle, in: try await ws(), after: after)
    }

    // your profile picture: a photo, which the board keeps as a 512 px square. Core answers only the picture's link,
    // so you come from GET /me after, as Directory and the profile show you.
    func setAvatar(_ image: Data) async throws -> Member {
        try await v1.setAvatar(image)
        return V1Models.member(try await v1.me())
    }

    func removeAvatar() async throws -> Member {
        try await v1.removeAvatar()
        return V1Models.member(try await v1.me())
    }

    /// Your profile's description: what you focus on, what you can do, what you work on.
    func setDescription(_ text: String) async throws { _ = try await v1.editMe(description: text) }

    func registerPush(token: String, deviceName: String, environment: String) async throws {
        // the app's own bundle id, which core sends its pushes to (MB-119)
        _ = try await v1.registerPush(token: token, deviceName: deviceName, environment: environment,
                                      topic: Bundle.main.bundleIdentifier)
    }

    // MARK: reading

    /// One post (a link to it, a chart's window).
    func message(_ id: Int) async throws -> Message {
        try await v1.post("post_\(id)", in: try await ws())
    }

    /// A project's channels, by its key (MB), an epic's or a task's, by its ref: those linked to it or to anything under
    /// it, and those with a post about one of them; the trace navigator's project chip (EXT-70).
    func channels(of item: String) async throws -> [Int] {
        try await v1.channels(of: item, in: try await ws())
    }

    /// Your inbox seen up to a post; what's unread in it now, for the badge.
    @discardableResult
    func inboxSeen(upTo message: Int) async throws -> Int {
        try await v1.inboxSeen(through: "post_\(message)", in: try await ws())
    }

    /// What a post can start with: "/" in a composer lists these.
    func commands() async throws -> [BoardCommand] { try await v1.commands(in: try await ws()) }
    func runCommand(_ text: String, channel: Int? = nil, inThread: Int? = nil) async throws -> String {
        try await v1.runCommand(text, channel: channel, inThread: inThread, in: try await ws())
    }

    /// A form verb's card (MB-1190): its post number, or nil from a core that makes none.
    func runFormCommand(_ text: String, channel: Int, inThread: Int? = nil) async throws -> Int? {
        try await v1.runFormCommand(text, channel: channel, inThread: inThread, in: try await ws())
    }

    /// Stops a command you ran, by its card (MB-1190), and answers the card as it is now.
    func cancelCommand(post: Int) async throws -> Message {
        try await v1.cancelCommand(post: post, in: try await ws())
        return try await message(post)
    }

    // MARK: machines

    /// Core (its version, storage, the workspace's counts) and the machines' nodes: each Python
    /// node's publishing queue and disk, and every node.
    func status() async throws -> ServerStatus {
        let ws = try await ws()
        async let core = v1.status(in: ws)
        async let nodes = v1.nodes(in: ws)
        return try await V1Models.status(core, nodes: nodes)
    }

    /// What Resolve is doing on a machine: the latest status its node sent (the extensions list).
    func resolve(on machine: String) async throws -> ResolveStatus? {
        let resolve = try await v1.extensions(in: try await ws()).first { $0.id == "resolve" }
        let here = (resolve?.nodes ?? []).filter { $0.machine == machine }
        guard let status = (here.first { $0.state == "running" } ?? here.first)?.status else { return nil }
        return V1Models.decoded(status, as: ResolveStatus.self, by: API.decoder)
    }

    /// A folder on the machine, for picking what to sync, each entry with the sync that covers it.
    func files(path: String) async throws -> FileListing {
        let ws = try await ws()
        async let folder = v1.folder(path, in: ws)
        async let syncs = v1.syncs(in: ws)
        let (all, linked) = try await syncs
        return V1Models.listing(try await folder, syncs: all.compactMap { V1Models.syncRef($0, linked: linked) })
    }

    func createSync(path: String, channel: Int, inThread: Int? = nil, includeExisting: Bool) async throws -> Sync {
        let (sync, linked) = try await v1.newSync(path: path, channel: "ch_\(channel)", inThread: inThread.map { "post_\($0)" },
                                                  includeExisting: includeExisting, in: try await ws())
        return try V1Models.sync(sync, linked: linked).orThrow()
    }

    /// Stops a sync (what it published stays).
    func deleteSync(_ id: Int) async throws { try await v1.deleteSync("sync_\(id)", in: try await ws()) }

    /// The telemetry board: its panels in order, each with a size and a chart spec (in this device's
    /// time zone), its typed Charts read as a posted chart is (TypedBlocks.spec).
    func telemetry(days: Int, groupBy: TelemetryBreakdown = .agent) async throws -> TelemetryBoard {
        let query = Operations.GetTelemetry.Input.Query(days: Int32(days), tz: Int32(TimeZone.current.secondsFromGMT() / 60),
                                                        groupBy: groupBy.rawValue)
        switch try await v1.client.getTelemetry(path: .init(workspace_id: try await ws()), query: query) {
        case .ok(let ok): return TelemetryBoard(try ok.body.json.telemetry ?? .init())
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    /// Which panels the board shows, at what size, in order (UpdateTelemetryLayout).
    func setTelemetryLayout(_ layout: [TelemetryBoard.Slot]) async throws {
        let panels = layout.map { Components.Schemas.PanelPlace(panel: $0.panel, size: BoardV1.enumValue($0.size, "PANEL_SIZE_")) }
        switch try await v1.client.updateTelemetryLayout(path: .init(workspace_id: try await ws()), body: .json(.init(panels: panels))) {
        case .ok: return
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    /// The events behind a telemetry panel's points (its drill, MB-57): from one day to another, in
    /// this device's time zone, newest first.
    func telemetryEvents(_ kind: String, from: Date, to: Date) async throws -> [TelemetryEvent] {
        let calendar = Calendar(identifier: .gregorian)
        func day(_ date: Date) -> String {   // `2026-10-11`, as core reads a day in a query
            let d = calendar.dateComponents([.year, .month, .day], from: date)
            return String(format: "%04d-%02d-%02d", d.year ?? 0, d.month ?? 0, d.day ?? 0)
        }
        let query = Operations.ListTelemetryEvents.Input.Query(events: kind, fromDay: day(from), toDay: day(to),
                                                               tz: Int32(TimeZone.current.secondsFromGMT() / 60))
        switch try await v1.client.listTelemetryEvents(path: .init(workspace_id: try await ws()), query: query) {
        case .ok(let ok): return (try ok.body.json.telemetryEvents ?? []).map(TelemetryEvent.init)
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    // MARK: panes (docs/dev/panes.md, MB-342)
    // A pane's target and state, and each pane in a layout, stay the node's and the person's own JSON (PaneLayout.Spec):
    // core's typed messages carry them as free-form values.

    /// What else a pane's open carries: a video pane's machine, its key sealed to that machine, the open's id, and the open
    /// signed by this device (Panes/PaneVideo.swift).
    struct PaneAdding {
        var machine: String?
        var sealedKey: String?
        var openId: String?
        var signed: SignedRequest?
    }

    /// Opens one of an extension's panes (CreatePane): its id, or its snapshot if its node is away.
    func openPane(_ r: PaneRequest, adding: PaneAdding = PaneAdding()) async throws -> PaneOpened {
        // a call's pane names its call in place of an extension and its pane (VOICE-16): exactly one of the two
        let body = Components.Schemas.CreatePaneRequest(call: r.call.map { .init($0) }, context: r.context.typed,
                                                        _extension: r.call == nil ? Components.Schemas.ExtensionRef(r.ext) : nil,
                                                        machine: (adding.machine ?? r.machine).map { .init($0) },
                                                        open: r.call == nil ? r.open : nil,
                                                        openId: adding.openId, sealedKey: adding.sealedKey,
                                                        signed: adding.signed.map { .init($0) },
                                                        target: try BoardV1.decode(OpenAPIObjectContainer.self, from: BoardV1.protoEncoder.encode(r.target.object ?? [:])))
        switch try await v1.client.createPane(path: .init(workspace_id: try await ws()), body: .json(body)) {
        case .created(let created):
            let got = try created.body.json
            return PaneOpened(got.pane ?? .init(), linked: Linked(got.linked))
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    /// Closes a pane (its node hears `close`). One already gone is fine.
    func closePane(_ id: String) async throws {
        switch try await v1.client.deletePane(path: .init(workspace_id: try await ws(), pane_id: id)) {
        case .ok, .undocumented(404, _): return
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    /// A screen pane's control (EXT-60, ControlPane): a grant signed by this device, or none to end it. Core answers
    /// nothing, or why not.
    func paneControl(_ id: String, signed: SignedRequest?) async throws {
        let body = Components.Schemas.ControlPaneRequest(pane: .init(id), signed: signed.map { .init($0) })
        switch try await v1.client.controlPane(path: .init(workspace_id: try await ws(), pane_id: id), body: .json(body)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    /// Your layout, as core keeps it (version 0 and one empty window when there's none yet).
    func paneLayout() async throws -> PaneLayout {
        switch try await v1.client.getPaneLayout(path: .init(workspace_id: try await ws())) {
        case .ok(let ok):
            let got = try ok.body.json
            return PaneLayout(got.layout ?? .init(), linked: Linked(got.linked))
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    /// What saving a layout came to: saved (core's, with its new version), or another device or an agent
    /// saved first, and here's theirs (the 409's `current`).
    enum LayoutSave {
        case saved(PaneLayout)
        case newer(PaneLayout)
    }

    /// Saves your layout with the version it was made on.
    func savePaneLayout(_ layout: PaneLayout) async throws -> LayoutSave {
        let body = Components.Schemas.UpdatePaneLayoutRequest(version: Int32(layout.version), windows: try layout.typedWindows())
        switch try await v1.client.updatePaneLayout(path: .init(workspace_id: try await ws()), body: .json(body)) {
        case .ok(let ok):
            let got = try ok.body.json
            return .saved(PaneLayout(got.layout ?? .init(), linked: Linked(got.linked)))
        case .undocumented(409, _):
            // saved first elsewhere: core's 409 carries the newer layout, but who saved it only as a member's id (no
            // `linked`), and LayoutSync tells yours from an agent's by handle, so it's read again with its summaries
            return .newer(try await paneLayout())
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    /// This device's panes shared with your other devices that share, or its own (James, thread 7235 [7331]).
    func sharePanes(device id: String, _ on: Bool) async throws -> PaneLayout.Device {
        let d = try await v1.shareDevicePanes(id, on)
        return PaneLayout.Device(id: d.id ?? id, name: d.name ?? "", shares: d.shares ?? false)   // left out: false
    }

    // MARK: connected projects (MB-376/377; Panes/ProjectPane.swift)

    /// Every project in the workspace: core's own, and each an extension serves once it's connected.
    func connectedProjects() async throws -> [ConnectedProject] {
        try await v1.typedProjects(in: try await ws()).projects.compactMap(ConnectedProject.init)
    }

    /// Connects a project (owners and admins): a new one of core's own (`source` nil), or what an
    /// extension's board opens by its target. A key that's taken is a 409.
    func connectProject(key: String, name: String, source: ConnectedProject.Source) async throws -> ConnectedProject {
        try await v1.connectProject(key: key, name: name, source: source, in: try await ws())
    }

    /// The archived boards (MB-537), each with when it was archived.
    func archivedProjects(wire: Wire = .shared) async throws -> [ConnectedProject] {
        try await board(on: wire).typedProjects(archived: true, in: try await ws()).projects.compactMap(ConnectedProject.init)
    }

    /// Archives a board: out of the lists, task search and auto mode, until it's restored. Any person; an agent only a
    /// board it owns (core's 403 says whose it is). One archived already is a 409.
    func archiveProject(_ key: String, wire: Wire = .shared) async throws -> ConnectedProject {
        try await board(on: wire).archive(project: key, in: try await ws())
    }

    /// Restores an archived board, as it was. A live one is a 409.
    func restoreProject(_ key: String, wire: Wire = .shared) async throws -> ConnectedProject {
        try await board(on: wire).archive(project: key, restore: true, in: try await ws())
    }

    /// The board's client on `wire` (tests: a stand-in core's), else the app's one.
    private func board(on wire: Wire) -> BoardV1 {
        wire === Wire.shared ? v1 : BoardV1(base: baseURL, token: token, transport: H3Transport(wire: wire))
    }

    /// The workspace's extensions as core lists them (a pane's `targets` with them).
    func extensionsListed() async throws -> [BoardV1.Extension] {
        try await v1.extensions(in: try await ws())
    }

    /// Runs one of an extension's commands as a job on a machine, and waits (up to `wait`) for what it
    /// answers: the job's `result`. A failure throws the job's own sentence.
    func runCommand(_ kind: String, machine: String?, params: [String: Any] = [:], wait: Duration = .seconds(30)) async throws -> JSONValue {
        let ws = try await ws(), v1 = v1
        // the params as the extension takes them, keys and all
        let fields = try JSONDecoder().decode([String: JSONValue].self, from: JSONSerialization.data(withJSONObject: params))
        let ask = Components.Schemas.Job(kind: kind, machine: machine.map { .init($0) }, params: try BoardV1.jobParams(kind, fields))
        var job: Components.Schemas.Job?
        switch try await v1.client.createJob(path: .init(workspace_id: ws), body: .json(.init(job: ask, requestId: UUID().uuidString))) {
        case .created(let made): job = try made.body.json.job
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
        guard let id = job?.id else { throw CommandFailed(message: "Core didn't take \(kind).") }
        let until = ContinuousClock.now + wait
        while true {
            let state = BoardV1.word(job?.state, "STATE_") ?? ""
            if state == "done" { return V1Models.jobFields(job?.result).map(JSONValue.object) ?? .null }
            if ["failed", "cancelled"].contains(state) {
                throw CommandFailed(message: job?.message ?? "\(kind) \(state).")
            }
            guard ContinuousClock.now < until else { throw CommandFailed(message: "\(kind) didn't answer in time.") }
            try await Task.sleep(for: .milliseconds(500))
            switch try await v1.client.getJob(path: .init(workspace_id: ws, job_id: id)) {
            case .ok(let ok): job = try ok.body.json.job
            case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
            }
        }
    }

    // MARK: an agent's voice (Profiles/AgentVoice.swift)

    /// The workspace's agents (not their sessions), with their settings.
    func agents() async throws -> [BoardV1.Agent] { try await v1.agents(in: try await ws()) }

    /// Changes an agent's voice or its speed (owners and admins): only what `change` has goes, a cleared one named in
    /// the update's mask with no value. A 409 says which agent has that voice already.
    func setVoice(_ handle: String, _ change: VoiceChange, wire: Wire = .shared) async throws -> BoardV1.Agent {
        let ws = try await ws()
        let v1 = wire === Wire.shared ? v1 : BoardV1(base: baseURL, token: token, transport: H3Transport(wire: wire))
        switch try await v1.client.updateAgent(path: .init(workspace_id: ws, agent_id: handle), body: .json(change.request(handle))) {
        case .ok(let ok):
            let got = try ok.body.json
            return try BoardV1.Agent(got.agent, linked: Linked(got.linked)).orThrow()
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    /// A published sound's bytes (a voice sample): its newest version's main file.
    func audio(asset id: Int, wire: Wire = .shared) async throws -> Data {
        let (got, linked) = try await v1.file("file_\(id)", in: try await ws())
        let file = try V1Models.asset(got, linked: linked).orThrow()
        guard let f = file.latest?.file("main") ?? file.latest?.files.first else {
            throw CommandFailed(message: "The sample's file has nothing in it.")
        }
        let (data, response) = try await wire.data(for: URLRequest(url: media(f)))
        return try checked(data, response)
    }

    /// Your settings as this device ends up with them, each with the file it comes from; a key not there is
    /// at its default (Support/AppConfig.swift).
    func config() async throws -> AppConfig {
        switch try await v1.client.getConfig() {
        case .ok(let ok):
            let got = try ok.body.json
            return AppConfig(got.config ?? .init(), linked: Linked(got.linked))
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    /// Your themes (Support/Themes.swift), every page, or nil while core has no themes routes (a 404).
    func myThemes() async throws -> YourThemes? {
        var yours = YourThemes(), after: String?
        repeat {
            switch try await v1.client.listThemes(query: .init(after: after, limit: 100)) {
            case .ok(let ok):
                let page = try ok.body.json
                yours.version = Int(page.version ?? 0)
                yours.themes += (page.themes ?? []).map {
                    YourThemes.Entry(id: $0.id ?? "", toml: $0.toml ?? "", updatedAt: $0.updatedAt.map { BoardV1.fractional.string(from: $0) })
                }
                after = page.page?.next
            case .undocumented(404, _): return nil
            case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
            }
        } while after != nil
        return yours
    }

    /// What saving settings came to: saved (core's, with its new version), or another device of yours
    /// saved first, and here's theirs (the 409's `current`).
    enum ConfigSave {
        case saved(AppConfig)
        case newer(AppConfig)
    }

    /// Changes only the keys given (`.null` takes one off), with the version they were read at, on the layer
    /// `on`: nil for every device (app.toml), else a group or a device (app.<on>.toml). Either answer is this
    /// device's view.
    func saveConfig(_ values: [String: JSONValue], version: Int, on: String? = nil) async throws -> ConfigSave {
        let body = Components.Schemas.UpdateConfigRequest(on: on, values: try BoardV1.decode(Components.Schemas.UpdateConfigRequest.ValuesPayload.self, from: BoardV1.protoEncoder.encode(values)), version: Int32(version))
        switch try await v1.client.updateConfig(body: .json(body)) {
        case .ok(let ok):
            let got = try ok.body.json
            return .saved(AppConfig(got.config ?? .init(), linked: Linked(got.linked)))
        case .undocumented(409, _):
            // another device saved first: core's 409 carries the newer settings, but who saved them only as a member's
            // id (no `linked`), so they're read again whole
            return .newer(try await config())
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    /// Starts signing in to an extension (Settings › Extensions' Sign In), once for every node it's on;
    /// `url` is the page to open once core has it.
    func startSignIn(_ ext: String) async throws -> ExtensionSignIn.State {
        try await BoardV1.following(self).signIn(ext, in: try await ws())
    }

    // MARK: Today and your todos (docs/dev/today.md)

    /// Today in your order, for this device's day: every section, or just `sections` (a `today.updated`'s);
    /// `available` adds what you could add (Edit Today).
    func today(sections: [String]? = nil, available: Bool = false) async throws -> TodayPage {
        switch try await v1.client.getToday(path: .init(workspace_id: try await ws()), query: .init(
            tz: TimeZone.current.identifier, sections: sections, available: available ? true : nil)) {
        case .ok(let ok): return TodayPage(try ok.body.json)
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    /// Something done on one of core's sections (a tick, a swipe): the section as core has it now, or its
    /// reason for saying no (a 422: `refused`, or what it couldn't take).
    func todayInput(section: String, block: String, input: JSONValue) async throws -> TodayAnswer {
        guard let did = TodayPage.input(input) else { return .refused("This app sent something Today doesn't take.") }
        let tz = TimeZone.current.identifier
        do {
            switch try await v1.client.inputTodaySection(path: .init(workspace_id: try await ws(), todaySection: section), body: .json(.init(
                block: block, input: did, todaySection: section, tz: tz))) {
            case .ok(let ok):
                let r = try ok.body.json
                guard let got = r.todaySection.flatMap({ TodaySection($0, linked: Linked(r.linked)) }) else {
                    throw BoardV1.Failure.answer("section")
                }
                return .took(got)
            case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
            }
        } catch let failure as BoardV1.Failure where failure.status == 422 {
            return .refused(failure.message)
        }
    }

    /// Your todos on a day (`2026-10-11`; nil: today): done that day, and open at its end.
    func todos(day: String? = nil) async throws -> TodoDay {
        switch try await v1.client.listTodos(query: .init(tz: TimeZone.current.identifier, day: day)) {
        case .ok(let ok): return TodoDay(try ok.body.json)
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    /// The days you had todos, newest first, before `before` (a day), with how many were done and left open.
    func todoDays(before: String? = nil, limit: Int = 30) async throws -> [TodoDayCount] {
        switch try await v1.client.listTodoDays(query: .init(tz: TimeZone.current.identifier, after: before, limit: Int32(limit))) {
        case .ok(let ok): return (try ok.body.json.todoDays ?? []).compactMap { TodoDayCount($0) }
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    // MARK: traces (TraceService, docs/dev/traces.md)

    /// GetTrace: a channel's last day of agent work as one waterfall, every machine's; `compact`, its agents and runs.
    func trace(channel: Int, compact: Bool = false, on wire: Wire = .shared) async throws -> PaneTrace? {
        struct Answer: Decodable { var trace: Trace?; struct Trace: Decodable { var view: Components.Schemas.WaterfallView? } }
        let a: Answer = try await traces("trace", ["channel": "ch_\(channel)", "compact": compact ? "true" : nil], wire)
        guard let v = a.trace?.view, case .waterfall(let t)? = TypedBlocks.kind(.init(waterfall: v)) else { return nil }
        return t
    }

    /// ListTraces: a row per channel agents worked in, running first, then the last 7 days; `after`, the page after.
    func traces(after: String? = nil, limit: Int = 200, on wire: Wire = .shared) async throws -> (list: PaneTraceSummaries, next: String?) {
        struct Answer: Decodable { var traces: Components.Schemas.TracesView?; var page: Components.Schemas.PageInfo? }
        let a: Answer = try await traces("traces", ["after": after, "limit": String(limit)], wire)
        guard let v = a.traces, case .traces(var list)? = TypedBlocks.kind(.init(traces: v)) else { return (PaneTraceSummaries(), nil) }
        list.more = a.page?.next != nil
        return (list, a.page?.next)
    }

    private func traces<T: Decodable>(_ path: String, _ query: [String: String?], _ wire: Wire) async throws -> T {
        let ws = try await v1.workspace().id
        let req = request("GET", "\(BoardV1.typedPrefix)/v1/workspaces/\(ws)/\(path)", query: query)
        return try BoardV1.decode(T.self, from: try await fetch(req, on: wire))
    }

    // MARK: requests

    private func request(_ method: String, _ path: String, query: [String: String?] = [:], body: Data? = nil) -> URLRequest {
        var comps = URLComponents(url: url(path), resolvingAgainstBaseURL: true)!
        let items = query.compactMap { k, v in v.map { URLQueryItem(name: k, value: $0) } }
        if !items.isEmpty { comps.queryItems = items }
        var req = URLRequest(url: comps.url!)
        req.httpMethod = method
        req.assumesHTTP3Capable = true                    // core takes HTTP/3 (BoardV1's H3Transport)
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        if let body {
            req.httpBody = body
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        return req
    }

    /// A /v1 answer in core's own shape (the generated types name their snake-case keys themselves).
    private func v1Call<T: Decodable>(_ req: URLRequest) async throws -> T {
        try JSONDecoder().decode(T.self, from: try await fetch(req))
    }

    /// The response's body, once it's known to be a success.
    private func fetch(_ req: URLRequest, on wire: Wire = .shared) async throws -> Data {
        let (data, response) = try await wire.data(for: req)
        return try checked(data, response)
    }

    /// A response's body, once it's known to be a success.
    private func checked(_ data: Data, _ response: URLResponse) throws -> Data {
        let code = (response as? HTTPURLResponse)?.statusCode ?? 0
        // the old server answers everything with the board's new address (see `mb serve --moved-to`)
        if let moved = (response as? HTTPURLResponse)?.value(forHTTPHeaderField: "X-MB-Moved-To"),
           let url = URL(string: moved), url != baseURL {
            NotificationCenter.default.post(name: .boardMoved, object: nil, userInfo: ["url": url])
            throw APIError.moved(url)
        }
        guard (200..<300).contains(code) else {
            // core's errors on /v1: {"error": {"code", "message"}}
            let error = (try? JSONSerialization.jsonObject(with: data) as? [String: Any])?["error"] as? [String: Any]
            throw APIError.http(code, error?["message"] as? String ?? "")
        }
        return data
    }
}

/// A dead connection, noticed in seconds (MB-223; thread 1018 [3147]-[3148]). Something on James's
/// route, most likely his ISP's shared NAT, drops one connection at a time without a word, and the
/// app's requests waited on it for the full 20 s, many together, since HTTP/2 and HTTP/3 carry them
/// all on one connection. So:
/// - a read gives up after 5 s of silence (writes keep 20 s: core can take longer to answer them);
/// - a request a second send can't harm (`repeatable`) is asked again once, on a new session, since
///   the old one could hand back the same dead connection, and over HTTP/2, since twice it was the
///   HTTP/3 flow that died; the view that sent it says "Trying again…" if that takes over 400 ms
///   (TryingAgain);
/// - the session that held the dead connection is retired, so the requests after it don't queue
///   on it too.
/// Long polls go on the same Wire with a wait of their own, core's plus 5 s (BoardV1.following).
final class Wire: @unchecked Sendable {
    static let shared = Wire()
    /// silence on a read before its connection counts as dead
    static let readTimeout: TimeInterval = 5

    /// a request's own wait, when it has none: writes, downloads, and this Wire's reads if `reads` is nil
    let timeout: TimeInterval
    /// how long a read waits for a word (nil: `timeout`, as a long poll does)
    let reads: TimeInterval?
    /// changes to each session's configuration (tests: a stub network)
    private let configure: @Sendable (URLSessionConfiguration) -> Void
    /// a pairing claim's Wire: its open claim's key is trusted too (PinnedTrust.claiming)
    private let claims: Bool
    private let lock = NSLock()
    private var current: URLSession!
    /// long polls under way and the session each is on: one that's retired stops them too
    private var polls: [(session: URLSession, task: TaskCatcher)] = []

    init(timeout: TimeInterval = 20, reads: TimeInterval? = Wire.readTimeout, claims: Bool = false,
         configure: @escaping @Sendable (URLSessionConfiguration) -> Void = { _ in }) {
        self.timeout = timeout
        self.reads = reads
        self.claims = claims
        self.configure = configure
        current = makeSession()
    }

    private func makeSession() -> URLSession {
        let config = URLSessionConfiguration.default
        config.timeoutIntervalForRequest = timeout
        config.waitsForConnectivity = false
        config.urlCache = nil
        configure(config)
        // a board on your Wi-Fi: its own key only
        return URLSession(configuration: config, delegate: claims ? PinnedTrust.claimDelegate : PinnedTrust.delegate, delegateQueue: nil)
    }

    var session: URLSession { lock.withLock { current } }

    /// `failed` held a dead connection: from now on requests go on a new session (once per session,
    /// however many of its requests notice). The old one finishes what it has and is let go.
    func retire(_ failed: URLSession) -> URLSession {
        lock.withLock {
            if current === failed {
                Requests.retired()
                current = makeSession()
                failed.finishTasksAndInvalidate()
                // a long poll on it would wait out its 55 s on the dead connection, and events with it, since
                // it shares the reads' connection (a0fead39; review, thread 6216): stopped, it asks again at once
                for poll in polls where poll.session === failed { poll.task.cancel() }
            }
            return current
        }
    }

    /// when the device went away (asleep, or the app in the background)
    private var awayAt: Date?
    /// longer away than core keeps an idle connection (its HTTP/3 closes one after 30 s)
    static var awayLimit: TimeInterval = 30

    /// Away: the long polls under way stop now (AppModel.wentAway asks no more until it's back), so
    /// nothing waits on the network in the background.
    func wentAway() {
        lock.withLock {
            awayAt = Date()
            for poll in polls { poll.task.cancel() }
        }
    }

    /// Back after longer than core keeps an idle connection: requests go on a new session (a new
    /// connection) at once, and the long poll on the old one stops and asks again, rather than each
    /// waiting out its timeout on a connection core has dropped, a read 5 s and the events 55 s
    /// (sprint, thread 6216). A shorter time away keeps the connection.
    func cameBack() {
        let away: TimeInterval? = lock.withLock {
            defer { awayAt = nil }
            return awayAt.map { Date().timeIntervalSince($0) }
        }
        guard let away, away > Self.awayLimit else { return }
        _ = retire(session)
    }

    static func deadConnection(_ error: Error) -> Bool {
        guard let e = error as? URLError else { return false }
        return [.timedOut, .networkConnectionLost, .secureConnectionFailed].contains(e.code)
    }

    /// May this request be sent again after its connection died, without core doing anything twice: a
    /// read, a PUT or DELETE (the same again changes nothing more), a write core answers once per key
    /// (a new post: its Idempotency-Key), or one core never takes twice (`safe`: BoardV1.repeatable's,
    /// a decision's answer, an approval; James's answer hit a lost connection, thread 1018 [14026]).
    static func repeatable(_ req: URLRequest, safe: Bool = false) -> Bool {
        safe || ["GET", "HEAD", "PUT", "DELETE"].contains(req.httpMethod ?? "GET")
            || req.value(forHTTPHeaderField: "Idempotency-Key") != nil
    }

    /// Told when a request in its task is sent again (`data`), so the view that sent it can say so.
    @TaskLocal static var tryingAgain: TryingAgain?

    /// The request's answer; if its connection died, asked again once on a new connection over HTTP/2.
    /// `wait`: how long this one may wait for a word instead of the Wire's (a long poll's). `safe`: a
    /// write core never takes twice, so it may be asked again too (`repeatable`).
    func data(for request: URLRequest, wait: TimeInterval? = nil, safe: Bool = false) async throws -> (Data, URLResponse) {
        let began = DispatchTime.now().uptimeNanoseconds
        var status = 0
        var core: CoreTiming?                     // what core says it spent (its Server-Timing, MB-198)
        let longPoll = wait != nil || reads == nil
        let seen = TaskCatcher()                  // every request: how its connection went (Transfer); a long poll's: stoppable too
        defer {
            Requests.shared.record(request, ms: Double(DispatchTime.now().uptimeNanoseconds - began) / 1_000_000, status: status,
                                   core: core, transfer: seen.transfer, longPoll: longPoll)
        }
        var req = request
        if let wait { req.timeoutInterval = wait }
        else if ["GET", "HEAD"].contains(req.httpMethod ?? "GET"), let reads { req.timeoutInterval = reads }
        else if req.timeoutInterval == 60 { req.timeoutInterval = timeout }    // URLRequest's own default: this Wire's
        let first = session
        let caught = wait == nil ? nil : seen      // a long poll: stoppable when its session is retired
        if let caught { lock.withLock { polls.append((first, caught)) } }
        defer { if let caught { lock.withLock { polls.removeAll { $0.task === caught } } } }
        do {
            let answer = try await first.data(for: req, delegate: seen)
            status = (answer.1 as? HTTPURLResponse)?.statusCode ?? 0
            core = CoreTiming(answer.1)
            return answer
        } catch where Wire.deadConnection(error) {
            let fresh = retire(first)
            guard Wire.repeatable(req, safe: safe) else { throw error }
            var again = req
            again.assumesHTTP3Capable = false
            let told = Wire.tryingAgain
            let round = await told?.began()
            do {
                let answer = try await fresh.data(for: again, delegate: seen)
                await told?.ended(round)
                status = (answer.1 as? HTTPURLResponse)?.statusCode ?? 0
                core = CoreTiming(answer.1)
                return answer
            } catch {
                await told?.ended(round)
                throw error
            }
        }
    }
}

/// "Trying again…" by what's being sent, while its request is asked again after a lost connection
/// (Wire.data) and only once that's taken over 400 ms: a quick second try goes unseen.
@MainActor final class TryingAgain {
    static var after: Duration = .milliseconds(400)
    private let show: @MainActor (Bool) -> Void
    private var going: Set<Int> = []
    private var rounds = 0
    private var shown = false

    private init(_ show: @escaping @MainActor (Bool) -> Void) { self.show = show }

    /// `work`, telling `show` true while a request in it is being asked again past 400 ms, then false.
    static func watch<T>(_ show: @escaping @MainActor (Bool) -> Void, _ work: () async throws -> T) async rethrows -> T {
        try await Wire.$tryingAgain.withValue(TryingAgain(show), operation: work)
    }

    func began() -> Int {
        rounds += 1
        let round = rounds
        going.insert(round)
        Task { @MainActor in
            try? await Task.sleep(for: Self.after)
            guard going.contains(round), !shown else { return }
            shown = true
            show(true)
        }
        return round
    }

    func ended(_ round: Int?) {
        guard let round, going.remove(round) != nil, going.isEmpty, shown else { return }
        shown = false
        show(false)
    }
}

/// Hands back the URLSessionTask an async request makes, so a long poll can be stopped from outside.
final class TaskCatcher: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
    private let lock = NSLock()
    private var task: URLSessionTask?
    private var stopped = false
    private var metrics: Transfer?
    /// when the request was asked for (the Wire's), for how long it queued before URLSession worked on it
    var askedAt = Date()

    /// how the last try's connection and transfer went (nil: a stand-in network gave no metrics)
    var transfer: Transfer? { lock.withLock { metrics } }

    func urlSession(_ session: URLSession, task: URLSessionTask, didFinishCollecting collected: URLSessionTaskMetrics) {
        let t = Transfer(collected, askedAt: lock.withLock { askedAt })
        lock.withLock { metrics = t }
    }

    func urlSession(_ session: URLSession, didCreateTask task: URLSessionTask) {
        lock.withLock {
            self.task = task
            if stopped { task.cancel() }
        }
    }

    func cancel() {
        lock.withLock {
            stopped = true
            task?.cancel()
        }
    }
}

struct WhoAmI: Codable {
    let name: String
    let role: String
    let member: Member
}

func sha256Hex(_ data: Data) -> String {
    SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
}

/// A file's sha256, read 8 MiB at a time, so a clip of several GB is never in memory whole (MB-886).
func sha256Hex(file url: URL) throws -> String {
    let handle = try FileHandle(forReadingFrom: url)
    defer { try? handle.close() }
    var hash = SHA256()
    while let chunk = try handle.read(upToCount: 8 << 20), !chunk.isEmpty {
        try Task.checkCancellation()        // its upload was cancelled (MB-889): not minutes more of reading
        hash.update(data: chunk)
    }
    return hash.finalize().map { String(format: "%02x", $0) }.joined()
}

/// Where the apps keep the copies they make to upload (a clip out of the photo library, its 1080p export): a folder of
/// this app's own in the temp folder, emptied at launch. A copy's `defer` can't run when the app quits mid-upload, and
/// such a copy, 5 GB of a camera clip, stayed in the temp folder (MB-888).
enum UploadScratch {
    static var folder: URL {
        FileManager.default.temporaryDirectory
            .appendingPathComponent("\(Bundle.main.bundleIdentifier ?? "pointman").uploads", isDirectory: true)
    }

    /// A new file's place in the folder (made again if iOS or macOS cleared the temp folder meanwhile).
    static func file(_ ext: String) -> URL {
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        return folder.appendingPathComponent("\(UUID().uuidString).\(ext)")
    }

    /// At launch, before anything uploads: whatever is here was left by an app that quit mid-upload.
    static func sweep() {
        let fm = FileManager.default
        for url in (try? fm.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)) ?? [] {
            try? fm.removeItem(at: url)
        }
    }

    /// The video to upload: the 1080p export, unless it came out no smaller than the original, which then goes as it is
    /// and the export is removed. A compact clip can grow: James's 3.98 GB camera clip came out at 5.03 GB (MB-888).
    static func smaller(export: URL, original: URL) -> URL {
        guard let made = try? FileBytes(export).count, let was = try? FileBytes(original).count, made >= was else {
            return export
        }
        try? FileManager.default.removeItem(at: export)
        return original
    }
}

/// What an upload sends, a range at a time: bytes in memory, or a file on disk (`FileBytes`).
protocol UploadBytes: Sendable {
    var count: Int { get }
    func read(_ range: Range<Int>) throws -> Data
}

extension Data: UploadBytes {
    func read(_ range: Range<Int>) throws -> Data { subdata(in: range) }
}

/// A file read a range at a time, as its piece or part goes (MB-886).
struct FileBytes: UploadBytes {
    let url: URL
    let count: Int

    init(_ url: URL) throws {
        self.url = url
        count = try (FileManager.default.attributesOfItem(atPath: url.path)[.size] as? NSNumber)?.intValue ?? 0
    }

    func read(_ range: Range<Int>) throws -> Data {
        let handle = try FileHandle(forReadingFrom: url)
        defer { try? handle.close() }
        try handle.seek(toOffset: UInt64(range.lowerBound))
        let data = try handle.read(upToCount: range.count) ?? Data()
        guard data.count == range.count else { throw CocoaError(.fileReadCorruptFile, userInfo: [NSURLErrorKey: url]) }
        return data
    }
}

extension Optional {
    /// What core sent, or a failure when the apps couldn't read it.
    func orThrow() throws -> Wrapped {
        guard let self else { throw BoardV1.Failure(status: 0, code: "unreadable", message: "Core sent something the app couldn't read.") }
        return self
    }
}

/// What core says it spent on a reply, from its Server-Timing header (MB-198):
/// `db;dur=1203.5;desc="111 statements", total;dur=1340.2`.
struct CoreTiming: Equatable, CustomStringConvertible {
    var total: Double
    var db: Double?
    var statements: Int?

    init(total: Double, db: Double? = nil, statements: Int? = nil) {
        self.total = total; self.db = db; self.statements = statements
    }

    init?(_ response: URLResponse) {
        guard let header = (response as? HTTPURLResponse)?.value(forHTTPHeaderField: "Server-Timing") else { return nil }
        self.init(header)
    }

    init?(_ header: String) {
        var metrics: [String: (dur: Double?, desc: String?)] = [:]
        for metric in header.split(separator: ",") {
            let parts = metric.split(separator: ";").map { $0.trimmingCharacters(in: .whitespaces) }
            guard let name = parts.first else { continue }
            let value = { (key: String) in parts.dropFirst().first { $0.hasPrefix(key + "=") }.map { String($0.dropFirst(key.count + 1)) } }
            metrics[name] = (value("dur").flatMap(Double.init), value("desc")?.trimmingCharacters(in: CharacterSet(charactersIn: "\"")))
        }
        guard let total = metrics["total"]?.dur else { return nil }
        self.init(total: total, db: metrics["db"]?.dur,
                  statements: metrics["db"]?.desc?.split(separator: " ").first.flatMap { Int($0) })
    }

    /// `core 1340 ms (db 1204 ms, 111 statements)`
    var description: String {
        let db = db.map { d in " (db \(Int(d.rounded())) ms" + (statements.map { ", \($0) statements" } ?? "") + ")" } ?? ""
        return "core \(Int(total.rounded())) ms" + db
    }
}

/// How a request travelled, from URLSession's metrics (MB-713): the protocol, whether it found a connection open, what a
/// new one cost to open, and where the rest of the wait went. Core's answer to a small read came in 245 ms against its own
/// 12, and a new connection costs 0.3-1.3 s more, so which requests pay for one is the first thing to know.
struct Transfer: Equatable, CustomStringConvertible {
    var proto: String
    var reused: Bool
    /// opening the connection and its TLS (ms; 0 when reused)
    var connect: Double
    /// the request sent to the first byte back (the network there and back and core's time), and the first byte to the last
    var firstByte: Double
    var body: Double
    var bytes: Int64
    /// asked for to the connection being worked on: waiting for a free stream or connection, or the delegate queue
    var queued: Double

    init(_ m: URLSessionTaskMetrics, askedAt: Date) {
        let t = m.transactionMetrics.last
        let ms = { (a: Date?, b: Date?) -> Double in
            guard let a, let b else { return 0 }
            return max(0, b.timeIntervalSince(a) * 1000)
        }
        proto = t?.networkProtocolName ?? "?"
        reused = t?.isReusedConnection ?? false
        connect = ms(t?.domainLookupStartDate ?? t?.connectStartDate, t?.secureConnectionEndDate ?? t?.connectEndDate)
        firstByte = ms(t?.requestStartDate, t?.responseStartDate)
        body = ms(t?.responseStartDate, t?.responseEndDate)
        bytes = t?.countOfResponseBodyBytesReceived ?? 0
        queued = ms(askedAt, t?.fetchStartDate)
    }

    /// `h3 new, connect 640 ms, first byte 480 ms, body 120 ms (310 KB)`
    var description: String {
        "queued \(Int(queued)) ms, \(proto) \(reused ? "reused" : "new, connect \(Int(connect)) ms"), first byte \(Int(firstByte)) ms, body \(Int(body)) ms (\(bytes / 1000) KB)"
    }

    /// the tally's key: `h3 new`, `h2 reused`
    var kind: String { "\(proto) \(reused ? "reused" : "new")" }
}

/// Every request to core, tallied by route (ids folded: /v1/workspaces/{id}/channels/{id}) and logged
/// beside the PERF lines (MB-307, MB-311): once a minute "REQS <n>/min" with the busiest routes, each
/// one over a second as "SLOWREQ", and for a few seconds after a click, each one as "CLICKREQ <click>"
/// (what a channel click asks core for). The events stream's long polls are counted apart: they're
/// meant to wait. Shared with the Mac.
final class Requests: @unchecked Sendable {
    static let shared = Requests()
    private static let log = Logger(subsystem: "ai.aurelio.messageboard.perf", category: "requests")
    private let lock = NSLock()
    private var since = Date()
    private var counts: [String: Int] = [:]
    private var waits: [String: Double] = [:]
    /// per route, for the replies that said core's time: how many, their whole waits and core's time
    private var timed: [String: Int] = [:]
    private var timedWaits: [String: Double] = [:]
    private var cores: [String: Double] = [:]
    private var polls = 0
    /// per protocol and whether a connection was reused: `h3 reused`, `h3 new`
    private var connections: [String: Int] = [:]
    private var retiredSessions = 0
    /// a click's name, and until when its requests are listed
    private var click: (name: String, until: Date)?

    /// The requests of the next few seconds are this click's (Perf.start of a click).
    func clicked(_ name: String, for seconds: TimeInterval = 3) {
        lock.withLock { click = (name, Date().addingTimeInterval(seconds)) }
    }

    /// `core`: what core says it spent on it, from its Server-Timing header (nil from an older core, or a
    /// request cancelled or failed): beside the whole wait it tells a slow core from a busy Mac or the
    /// network (shipwright, thread 2800 [5053]).
    func record(_ req: URLRequest, ms: Double, status: Int, core: CoreTiming? = nil, transfer: Transfer? = nil,
                longPoll: Bool = false) {
        let route = "\(req.httpMethod ?? "GET") \(Self.route(req.url))"
        var flush: (Int, Int, [String], TimeInterval, String)?
        var during: String?
        lock.withLock {
            if let transfer { connections[transfer.kind, default: 0] += 1 }
            if longPoll { polls += 1 } else {
                counts[route, default: 0] += 1
                waits[route, default: 0] += ms
                if let core {
                    timed[route, default: 0] += 1
                    timedWaits[route, default: 0] += ms
                    cores[route, default: 0] += core.total
                }
            }
            if let c = click, Date() < c.until, !longPoll { during = c.name }
            let elapsed = Date().timeIntervalSince(since)
            if elapsed >= 60 {
                let total = counts.values.reduce(0, +)
                let top = counts.sorted { $0.value > $1.value }.prefix(8).map { r in
                    "\(r.value)× \(r.key) (" + Self.averages(count: r.value, wait: waits[r.key] ?? 0, timed: timed[r.key] ?? 0,
                                                            timedWait: timedWaits[r.key] ?? 0, core: cores[r.key] ?? 0) + ")"
                }
                let conns = connections.sorted { $0.key < $1.key }.map { "\($0.value) \($0.key)" }.joined(separator: ", ")
                flush = (total, polls, Array(top), elapsed, conns + (retiredSessions > 0 ? "; \(retiredSessions) sessions retired" : ""))
                counts = [:]; waits = [:]; timed = [:]; timedWaits = [:]; cores = [:]; polls = 0; since = Date()
                connections = [:]; retiredSessions = 0
            }
        }
        let coreSays = (core.map { ", \($0)" } ?? "") + (transfer.map { " [\($0)]" } ?? "")
        if let during {
            Self.log.notice("CLICKREQ \(during, privacy: .public): \(route, privacy: .public) \(Int(ms)) ms\(coreSays, privacy: .public) \(status)")
        }
        if ms > 1000, !longPoll {
            Self.log.notice("SLOWREQ \(route, privacy: .public) \(Int(ms)) ms\(coreSays, privacy: .public) \(status)")
        }
        if status >= 400 {                        // core refused it: an app asking wrongly shows here (sprint, 6216)
            Self.log.notice("FAILREQ \(route, privacy: .public) \(status) \(Int(ms)) ms")
        }
        if let (total, polls, top, elapsed, conns) = flush {
            let perMinute = Int((Double(total) * 60 / elapsed).rounded())
            let list = top.joined(separator: "; ")
            Self.log.notice("REQS \(perMinute)/min (\(total) in \(Int(elapsed)) s, \(polls) long polls; connections: \(conns, privacy: .public)): \(list, privacy: .public)")
        }
    }

    /// A session that held a dead connection was let go (Wire.retire): the next requests open a new one.
    static func retired() {
        shared.lock.withLock { shared.retiredSessions += 1 }
        log.notice("RETIRE a session with a dead connection")
    }

    /// A route's average wait, and core's beside it over the same replies: `328 ms, core 109 ms`, or when
    /// some didn't say core's time (cancelled, failed) `302 ms; 3 timed: 340 ms, core 280 ms`.
    static func averages(count: Int, wait: Double, timed: Int, timedWait: Double, core: Double) -> String {
        let all = "\(Int((wait / Double(max(1, count))).rounded())) ms"
        guard timed > 0 else { return all }
        let mean = { (x: Double) in "\(Int((x / Double(timed)).rounded())) ms" }
        return timed == count ? "\(all), core \(mean(core))" : "\(all); \(timed) timed: \(mean(timedWait)), core \(mean(core))"
    }

    /// The path with its ids folded, so a route's requests count together.
    static func route(_ url: URL?) -> String {
        guard let url else { return "?" }
        return url.path.split(separator: "/").map { part -> String in
            let p = String(part)
            if p.allSatisfy(\.isNumber) { return "{id}" }
            if let us = p.firstIndex(of: "_"), p[p.index(after: us)...].allSatisfy(\.isNumber), !p[p.index(after: us)...].isEmpty { return "{id}" }
            if p.count >= 20, p.allSatisfy({ $0.isHexDigit || $0 == "-" }) { return "{id}" }
            return p
        }.reduce("") { $0 + "/" + $1 }
    }
}
