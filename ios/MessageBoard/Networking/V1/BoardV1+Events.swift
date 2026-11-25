import Foundation

// Core's events (ListEvents, a long poll; the stream pushes the same Event), typed by TYPES-6: one payload per kind,
// each carrying what changed as the typed calls' own resources, with the summaries they link in the page's Linked.
// AppModel acts on them as BoardEvent: the kind in /v1's words (`post.created`), where it happened, and what it
// carries as the apps' own models, read through the same converters as the calls that answer them (TYPES-11).

/// One of core's events, as the apps act on it.
struct BoardEvent {
    /// its kind as /v1 named it (`post.created`, `needs_you.changed`): its payload's name, dotted
    let type: String
    /// where the events follow on from after this one: its id
    let cursor: String
    let channel: Int?
    /// a reply's, or a thread's: the thread, by its first post
    let inThread: Int?
    /// the post as it is now: a channel's first, a new one, an edit, its reactions, its question or permission changed
    var post: Message?
    /// the post it's about, by its number: one deleted, pinned or unpinned
    var postId: Int?
    var question: SessionQuestion?
    var permission: PermissionRequest?
    var run: AgentRun?
    var job: ReviewRequest?
    var status: [StatusLine]?
    var present: [Presence]?
    /// a channel made, renamed, archived or restored (MB-638), as the sidebar lists it
    var channelInfo: Channel?
    /// someone who joined the channel, or left it
    var joined: Bool?
    /// one of your groups made or changed, as it is now; or (`groupGone`) one deleted
    var group: ChannelGroup?
    var groupGone: Int?
    var member: Member?
    /// a member the workspace no longer lists: its `member.created` or `member.updated` came without `now` (an agent taken away)
    var memberGone: Int?
    var agent: BoardV1.Agent?
    var node: NodeInfo?
    var approval: Approval?
    var needsYou: [NeedsYouItem]?
    /// needs_you.changed's Asked of you (MB-849), oldest first
    var asked: [NeedsYouItem]?
    var needsRecords: [NeedRecord]?
    var layout: PaneLayout?
    var config: AppConfig?
    /// today.updated: the sections that moved
    var todaySections: [String]?
    /// a thread's first post, and its line now (thread.updated); a follow's (follow.updated)
    var root: Int?
    var thread: ThreadInfo?
    var follow: ThreadFollow?
    var counts: Counts?
    /// item.created, item.updated, item.moved: the level of the item (`task`, `epic`, `project`, `initiative`)
    var itemLevel: String?
    /// item.moved to another project (MB-627): the task as it is now, and the move (its old ref, the project's key)
    var item: BoardV1.Item?
    var move: BoardV1.Move?
    /// pin.added: the pin, as your Pinned list shows it (MB-624)
    var pin: PostPin?
    var paneControl: PaneControl?
    /// call.started, call.updated, call.ended: the call as it is now (VOICE-16)
    var call: CallState?

    /// A channel's badge and your inbox's, as core counts them after the event.
    struct Counts: Equatable {
        let unread: Int
        let mentions: Int
        let inbox: Int
        let needsYou: Int?
    }

    /// pane.controlled: who controls which pane on which machine, until when (EXT-60).
    struct PaneControl {
        let machine: String?
        let pane: String?
        let ext: String?
        let person: String?
        let device: String?
        let until: Double?
    }

    init(type: String, cursor: String, channel: Int? = nil, inThread: Int? = nil) {
        self.type = type
        self.cursor = cursor
        self.channel = channel
        self.inThread = inThread
    }
}

extension BoardEvent {
    typealias TypedEvent = Components.Schemas.Event

    /// The /v1 name of each payload this app knows, by its JSON key: `postCreated` is `post.created`. One a newer core
    /// adds reads as nothing here (rule 3: skipped), and the cursor still moves past it.
    static func kind(of e: TypedEvent) -> String? {
        let set: [(String, Bool)] = [
            ("channel.created", e.channelCreated != nil), ("post.created", e.postCreated != nil), ("post.edited", e.postEdited != nil),
            ("post.deleted", e.postDeleted != nil), ("reaction.changed", e.reactionChanged != nil), ("channel.read", e.channelRead != nil),
            ("thread.read", e.threadRead != nil), ("channel.present", e.channelPresent != nil), ("channel.status", e.channelStatus != nil),
            ("question.updated", e.questionUpdated != nil), ("permission.updated", e.permissionUpdated != nil),
            ("thread.updated", e.threadUpdated != nil), ("follow.updated", e.followUpdated != nil), ("pin.added", e.pinAdded != nil),
            ("pin.removed", e.pinRemoved != nil), ("channel.updated", e.channelUpdated != nil),
            ("channel.archived", e.channelArchived != nil), ("channel.restored", e.channelRestored != nil),
            ("channel.members", e.channelMembers != nil), ("group.updated", e.groupUpdated != nil),
            ("member.created", e.memberCreated != nil), ("member.updated", e.memberUpdated != nil), ("run.updated", e.runUpdated != nil),
            ("agent.updated", e.agentUpdated != nil), ("job.updated", e.jobUpdated != nil), ("work.updated", e.workUpdated != nil),
            ("node.updated", e.nodeUpdated != nil), ("extension.updated", e.extensionUpdated != nil),
            ("item.created", e.itemCreated != nil), ("item.updated", e.itemUpdated != nil), ("item.moved", e.itemMoved != nil),
            ("project.updated", e.projectUpdated != nil), ("project.archived", e.projectArchived != nil),
            ("project.restored", e.projectRestored != nil), ("needs_you.changed", e.needsYouChanged != nil),
            ("today.updated", e.todayUpdated != nil), ("approval.created", e.approvalCreated != nil),
            ("approval.updated", e.approvalUpdated != nil), ("layout.updated", e.layoutUpdated != nil),
            ("pane.controlled", e.paneControlled != nil), ("config.updated", e.configUpdated != nil),
            ("themes.updated", e.themesUpdated != nil), ("device.updated", e.deviceUpdated != nil),
            ("call.started", e.callStarted != nil), ("call.updated", e.callUpdated != nil), ("call.ended", e.callEnded != nil)]
        return set.first { $0.1 }?.0
    }

    /// A typed event as the apps act on it, with the page's Linked; nil for one without an id, or of a kind this app
    /// doesn't know.
    init?(_ e: TypedEvent, linked: Linked) {
        guard let cursor = e.id, let type = Self.kind(of: e) else { return nil }
        let held = (e.channelCreated?.channel ?? e.channelUpdated?.channel ?? e.channelArchived?.channel ?? e.channelRestored?.channel)
            .flatMap { V1Models.channel($0, linked: linked) }
        let call = (e.callStarted?.call ?? e.callUpdated?.call ?? e.callEnded?.call).flatMap { CallState($0, linked: linked) }   // VOICE-16, VOICE-40
        self.init(type: type, cursor: cursor, channel: e.channel?.number ?? held?.id ?? call?.channel, inThread: e.inThread?.number)
        channelInfo = held
        self.call = call
        func read(_ p: Components.Schemas.Post?, _ a: Components.Schemas.PostActivity?) -> Message? {
            p.flatMap { V1Models.message($0, activity: a, linked: linked) }
        }
        func counted(_ c: Components.Schemas.EventCounts?) -> Counts? {
            c.map { Counts(unread: Int($0.unread ?? 0), mentions: Int($0.mentions ?? 0), inbox: Int($0.inbox ?? 0),
                           needsYou: $0.needsYou.map(Int.init)) }
        }
        if let p = e.channelCreated { post = read(p.post, p.activity); counts = counted(p.counts) }
        if let p = e.postCreated { post = read(p.post, p.activity); counts = counted(p.counts) }
        if let p = e.postEdited { post = read(p.post, p.activity) }
        if let p = e.reactionChanged { post = read(p.post, p.activity) }
        if let p = e.postDeleted { postId = p.post?.number; counts = counted(p.counts) }
        if let p = e.channelRead { counts = counted(p.counts) }
        if let p = e.threadRead { counts = counted(p.counts) }
        if let p = e.channelPresent { present = (p.present ?? []).compactMap { V1Models.presence($0, linked: linked) } }
        if let p = e.channelStatus { status = (p.status ?? []).compactMap { V1Models.statusLine($0, linked: linked) } }
        if let p = e.questionUpdated {
            post = read(p.post, nil)
            question = p.question.flatMap { V1Models.question($0, linked: linked) }
        }
        if let p = e.permissionUpdated {
            post = read(p.post, nil)
            permission = p.permission.flatMap { V1Models.permission($0, linked: linked) }
        }
        if let p = e.threadUpdated {
            root = p.thread?.post?.number
            thread = p.thread.flatMap { V1Models.thread($0, linked: linked) }
                ?? root.map { _ in ThreadInfo(count: 0, lastAt: nil, lastId: nil, people: [], unread: 0) }   // a line gone
        }
        if let p = e.followUpdated {
            root = p.root?.number
            follow = p.follow.flatMap { V1Models.follow($0, linked: linked) }
        }
        if let p = e.pinAdded {
            postId = p.post?.number
            pin = p.pin.flatMap { PostPin($0, linked: linked) }
        }
        if let p = e.pinRemoved { postId = p.post?.number }
        if let p = e.channelMembers {
            member = linked.member(p.member).map(V1Models.member)
            joined = p.joined ?? false
        }
        if let p = e.groupUpdated {
            group = p.now.flatMap(V1Models.group)
            groupGone = p.now == nil ? p.group?.number : nil
        }
        if let p = e.memberCreated { member = p.now.map { V1Models.member($0) }; memberGone = p.now == nil ? BoardV1.number(p.member?.id) : nil }
        if let p = e.memberUpdated { member = p.now.map { V1Models.member($0) }; memberGone = p.now == nil ? BoardV1.number(p.member?.id) : nil }
        if let p = e.runUpdated { run = p.run.flatMap { V1Models.run($0, linked: linked) } }
        if let p = e.jobUpdated { job = p.job.flatMap { V1Models.job($0, linked: linked) } }
        if let p = e.agentUpdated { agent = p.agent.flatMap { BoardV1.Agent($0, linked: linked) } }
        if let p = e.nodeUpdated { node = p.now.flatMap(Nodes.node) }
        for p in [e.itemCreated.map { ($0.task, $0.epic, $0.project, $0.initiative) },
                  e.itemUpdated.map { ($0.task, $0.epic, $0.project, $0.initiative) },
                  e.itemMoved.map { ($0.task, $0.epic, $0.project, $0.initiative) }].compactMap({ $0 }) {
            itemLevel = p.0 != nil ? "task" : p.1 != nil ? "epic" : p.2 != nil ? "project" : p.3 != nil ? "initiative" : nil
        }
        if let p = e.itemMoved {
            move = p.move.flatMap { BoardV1.Move($0, linked: linked) }
            item = p.task.flatMap { BoardV1.Item($0, linked: linked) } ?? p.epic.flatMap { BoardV1.Item($0, linked: linked) }
        }
        if let p = e.needsYouChanged {   // the lists as they are now: protobuf's JSON leaves an empty one out
            needsYou = (p.items ?? []).compactMap { V1Models.needsYou($0, linked: linked) }
            needsRecords = (p.records ?? []).compactMap { V1Models.needRecord($0, linked: linked) }
            asked = (p.asked ?? []).compactMap { V1Models.asked($0, linked: linked) }
        }
        if let p = e.todayUpdated { todaySections = p.sections }
        if let p = e.approvalCreated { approval = p.approval.flatMap { V1Models.approval($0, linked: linked) } }
        if let p = e.approvalUpdated { approval = p.approval.flatMap { V1Models.approval($0, linked: linked) } }
        if let p = e.layoutUpdated { layout = p.layout.map { PaneLayout($0, linked: linked) } }
        if let p = e.configUpdated { config = p.config.map { AppConfig($0, linked: linked) } }
        if let p = e.paneControlled {
            paneControl = PaneControl(machine: MachineNames.shared.key(p.machine), pane: p.pane?.id, ext: p._extension?.id,
                                      person: linked.member(p.by)?.handle, device: p.device?.name, until: BoardV1.seconds(p.until))
        }
    }
}

extension BoardV1 {
    /// What happened in a workspace since `after`, waiting up to `wait` seconds (at most 55) for something: a long
    /// poll that answers as soon as anything happens. Without `after`, no events, only the cursor to follow from. Call
    /// it on `BoardV1.following(_:)`, whose requests may wait. Kinds the apps never use aren't sent (`ignored`), and
    /// kinds that can wait gather for `gatherFor` seconds into one answer (`gathered`), while anything else answers at
    /// once.
    func events(in ws: String, after: String?, wait: Double) async throws -> Events {
        // up to 500 a page (core's most), so coming back after a while catches up in few requests; the kinds by their
        // payloads' names (work_updated), as ListEvents takes them
        let names = { (kinds: [String]) in kinds.map { $0.replacingOccurrences(of: ".", with: "_") } }
        let query = Operations.ListEvents.Input.Query(after: after, wait: ProtoDuration.text(wait), limit: 500,
                                                      skip: names(Self.ignored), batch: names(Self.gathered),
                                                      batchWait: ProtoDuration.text(Self.gatherFor))
        switch try await client.listEvents(path: .init(workspace_id: ws), query: query) {
        case .ok(let ok):
            let page = try ok.body.json
            let linked = Linked(page.linked)
            // mapped on a deep stack: an event holds every payload inline, and at -Onone the frames below hold whole
            // copies of it, which outgrew a cooperative thread's 512 KB once Node carried keep-awake's settings (MB-782)
            let typed = page.events ?? []
            let items = await DeepStack.run { typed.compactMap { BoardEvent($0, linked: linked) } }
            return Events(items: items, next: page.next?.id, gap: page.gap ?? false)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }
}

/// A google.protobuf.Duration as its JSON text: seconds with an `s` (`55s`, `0.5s`).
enum ProtoDuration {
    static func text(_ seconds: Double) -> String {
        seconds == seconds.rounded() ? "\(Int(seconds))s" : "\(seconds)s"
    }
}

/// Work that needs more stack than a Swift concurrency thread has (512 KB), on a thread of its own with `size`: mapping
/// a page of events, whose frames at -Onone hold whole copies of an event (every payload inline). Debug builds ran out
/// of stack there once `Node` carried keep-awake's settings and status (MB-782: keys-smoke `workflows`, SIGBUS in
/// `BoardEvent.kind(of:)`). Optimized builds share frame slots and need far less, but run here too, as one path.
enum DeepStack {
    static let size = 8 << 20

    static func run<T>(_ work: @escaping () -> T) async -> T {
        await withCheckedContinuation { done in
            let thread = Thread { done.resume(returning: work()) }
            thread.name = "DeepStack"
            thread.stackSize = size
            thread.start()
        }
    }
}
