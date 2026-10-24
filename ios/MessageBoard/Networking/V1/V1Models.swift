import Foundation

// API v1's shapes as the apps' own models (Message, Attachment, ForumThread…), so the screens draw
// from /v1 without changing (docs/dev/apps.md, section 12). Ids become numbers through
// BoardV1.number while the rest of the apps keep integer ids. Files keep their renditions' content
// hashes, so the image cache and the file pager work as before. Shared with the Mac.

enum V1Models {
    typealias File = OldComponents.Schemas.AttachedFileOut
    typealias Thread = OldComponents.Schemas.ThreadOut

    /// A post as the apps draw it; nil if its ids aren't ones the apps can follow. A thread's first
    /// post carries the thread's title and reply count.
    static func message(_ p: BoardV1.Post, thread t: Thread? = nil) -> Message? {
        message(p, title: t?.title, replies: t?.replies ?? 0, lastReplyAt: BoardV1.seconds(t?.lastPostAt))
    }

    /// A post in a thread the app already has (an earlier page, ThreadPages.swift): its first post
    /// with the thread's title and replies, as `detail` gives them.
    static func message(_ p: BoardV1.Post, in t: ForumThread) -> Message? {
        message(p, title: t.title, replies: t.replyCount, lastReplyAt: t.lastPostAt)
    }

    private static func message(_ p: BoardV1.Post, title: String?, replies: Int, lastReplyAt: Double?) -> Message? {
        guard let id = BoardV1.number(p.id), let thread = BoardV1.number(p.thread),
              let channel = BoardV1.number(p.channel), let at = BoardV1.seconds(p.createdAt) else { return nil }
        var meta: [String: JSONValue] = [:]
        if let chart = p.chart, let value = json(chart) { meta["chart"] = value }
        if let spawn = p.spawn, let value = json(spawn) { meta["spawn"] = value }   // the spawn card (MB-285)
        let first = id == thread
        var m = Message(id: id, channelId: channel, threadId: first ? nil : thread,
                        author: member(p.author), body: p.text, kind: p.kind ?? "message",
                        meta: meta, createdAt: at, editedAt: BoardV1.seconds(p.editedAt), deleted: false,
                        replyCount: first ? replies : 0, lastReplyAt: first ? lastReplyAt : nil,
                        attachments: (p.files ?? []).compactMap { attachment($0, at: at) },
                        attachmentCount: p.files?.count ?? 0,
                        reactions: (p.reactions ?? []).map { Reaction(emoji: $0.emoji, count: $0.count, handles: $0.by, mine: $0.mine) },
                        mentions: p.mentions ?? [])
        m.machine = p.machine
        m.decision = decision(p.decision)
        m.secretRequest = p.secretRequest.flatMap(secretRequest)
        m.extensionAnswer = p._extension.flatMap { decoded($0, as: ExtensionAnswer.self) }
        if p.blocksVersion == PostBlock.version, let raw = p.blocks { m.blocks = raw.compactMap { json($0).flatMap(PostBlock.init) } }
        m.components = components(p)
        m.question = p.question.map(question)
        m.permission = p.permission.map(permission)
        answers(p, into: &m)
        if first { m.title = title }
        return m
    }

    // MARK: typed posts (TYPES-11)

    typealias TypedPost = Components.Schemas.Post
    typealias Activity = Components.Schemas.PostActivity

    /// A typed post as the apps draw it, with what's around it (`activity`) and the summaries its answer linked; nil
    /// if its ids aren't ones the apps can follow. Its blocks become what a /v1 post had: the first, plain text, is its
    /// words; a Files block its attachments; an Ask its decision, permission, question or secret request; a Spawn its
    /// card; one chart alone its chart; the rest its components (blocks version 2, TypedBlocks). A thread's first
    /// post carries the thread's title and reply count.
    static func message(_ p: TypedPost, activity a: Activity?, linked: Linked, title: String? = nil, replies: Int = 0,
                        lastReplyAt: Double? = nil) -> Message? {
        guard let id = p.id?.number, let thread = p.thread?.number, let at = BoardV1.seconds(p.createdAt),
              let channel = linked.thread(p.thread)?.channel?.number else { return nil }
        let first = id == thread
        var blocks = p.blocks ?? []
        var body = ""
        if let t = blocks.first?.text, t.heading == nil {
            body = t.markdown ?? ""
            blocks.removeFirst()
        }
        var kind = "message", meta: [String: JSONValue] = [:], files: [Components.Schemas.FilesFileRef] = []
        var asks: [Components.Schemas.Ask] = [], shown: [Components.Schemas.Block] = []
        var answer: Components.Schemas.ExtensionAnswer?
        for b in blocks {
            if let f = b.files { files += f.files ?? [] }
            else if let ask = b.ask { asks.append(ask) }
            else if let x = b.extensionAnswer { answer = x }
            else if let s = b.spawn, let card = spawn(s, by: linked.member(p.author)?.handle, linked: linked) {
                kind = "spawn"
                meta["spawn"] = card
            }
            else { shown.append(b) }
        }
        // a chart post: one chart (it says its palette) and nothing else to draw
        if shown.count == 1, let c = shown[0].chart, c.palette != nil, c.palette != "PALETTE_UNSPECIFIED" {
            kind = "chart"
            meta["chart"] = TypedBlocks.spec(c)
            shown = []
        }
        let author = linked.member(p.author)
        var m = Message(id: id, channelId: channel, threadId: first ? nil : thread, author: author.map(member),
                        body: body, kind: kind, meta: meta, createdAt: at, editedAt: BoardV1.seconds(p.editedAt), deleted: false,
                        replyCount: first ? replies : 0, lastReplyAt: first ? lastReplyAt : nil,
                        attachments: files.compactMap { attachment($0, linked: linked, at: at) }, attachmentCount: files.count,
                        reactions: (a?.reactions ?? []).map { reaction($0, linked: linked) },
                        mentions: (a?.refs ?? []).compactMap { linked.member($0.object?.member)?.handle })
        m.machine = p.machine?.value
        for ask in asks {
            if ask.choice != nil { m.decision = decision(ask, linked: linked) }
            else if let q = ask.question { m.question = question(q, ask, linked: linked) }
            else if let r = ask.permission { m.permission = permission(r, ask, linked: linked) }
            else if let r = ask.secret { m.secretRequest = secretRequest(r, ask, linked: linked) }
        }
        let display = shown.compactMap { TypedBlocks.dict($0, linked: linked) }
        if let answer {
            // an extension's answer (MB-276): its run, and what it answered drawn in place of its words, as blocks v1
            m.extensionAnswer = extensionAnswer(answer, linked: linked)
            m.blocks = display.compactMap(PostBlock.init)
        } else if !display.isEmpty {
            m.components = PostComponents(.array(display))
        }
        m.replyTo = p.replyTo?.number
        if let q = linked.post(p.replyTo), let qid = q.id?.number, let who = linked.member(q.author) {
            m.replyQuote = ReplyQuote(id: qid, handle: who.handle ?? "", name: who.name ?? who.handle ?? "", text: q.preview ?? "")
        }
        m.sideOf = p.sideOf?.number
        m.alsoInThread = p.alsoInThread == true ? true : nil
        m.side = a?.side.flatMap { side($0, linked: linked) }
        // its own task (`item`), and every task it's about, its own first, then those its words name (MB-618)
        let tasks = (p.about ?? []).compactMap { linked.task($0.task) }.map(task)
        m.task = linked.task(p.item?.task).map(task)
        m.items = tasks.isEmpty ? nil : tasks
        if first { m.title = title }
        return m
    }

    /// A typed post in a thread the app has (an earlier page): its first post with the thread's title and replies.
    static func message(_ p: TypedPost, activity a: Activity?, linked: Linked, in t: ForumThread) -> Message? {
        message(p, activity: a, linked: linked, title: t.title, replies: t.replyCount, lastReplyAt: t.lastPostAt)
    }

    /// Typed posts with their activity (matched by post) and what they link; a thread's first post with its
    /// title and replies when `t`, the thread they're in, is given.
    /// What's around each post, by its id.
    static func activities(_ list: [Activity]?) -> [String: Activity] {
        Dictionary((list ?? []).compactMap { a in a.post?.value.map { ($0, a) } }, uniquingKeysWith: { x, _ in x })
    }

    static func messages(_ posts: [TypedPost], activity: [Activity]?, linked: Linked, in t: ForumThread? = nil) -> [Message] {
        let around = activities(activity)
        return posts.compactMap { p in
            message(p, activity: p.id?.value.flatMap { around[$0] }, linked: linked, title: t?.title, replies: t?.replyCount ?? 0,
                    lastReplyAt: t?.lastPostAt)
        }
    }

    /// A post known only by its summary (a followed side thread's root and latest): who, the start of its words, when.
    static func message(_ s: Components.Schemas.PostSummary, linked: Linked) -> Message? {
        guard let id = s.id?.number, let thread = s.thread?.number, let at = BoardV1.seconds(s.createdAt),
              let channel = linked.thread(s.thread)?.channel?.number else { return nil }
        return Message(id: id, channelId: channel, threadId: id == thread ? nil : thread, author: linked.member(s.author).map(member),
                       body: s.preview ?? "", kind: "message", meta: [:], createdAt: at, editedAt: nil, deleted: false,
                       replyCount: 0, lastReplyAt: nil, attachments: [], attachmentCount: 0, reactions: [], mentions: [])
    }

    // MARK: typed channels and threads (TYPES-11)

    /// A typed channel as the sidebar lists it. A DM is titled by who it's with, besides you.
    static func channel(_ c: Components.Schemas.Channel, linked: Linked, me: String?) -> Channel? {
        guard let id = c.id?.number else { return nil }
        let kind = BoardV1.word(c.kind, "KIND_") ?? "channel"
        let people = (c.members ?? []).compactMap { linked.member($0) }.map(member)
        let others = people.filter { $0.handle != me }
        let title = kind == "dm" ? (others.isEmpty ? people : others).map(\.name).joined(separator: ", ") : c.name ?? "channel \(id)"
        let last = BoardV1.seconds(c.lastPostAt)
        // the DM list's line under each person: their newest post (core gives no file count for it)
        let newest = linked.post(c.lastPost).flatMap { p -> LastMessage? in
            guard let at = BoardV1.seconds(p.createdAt), let who = linked.member(p.author) else { return nil }
            return LastMessage(id: p.id?.number ?? 0, author: who.handle ?? "", authorName: who.name ?? who.handle ?? "",
                               body: p.preview ?? "", createdAt: at, attachmentCount: 0)
        }
        var channel = Channel(id: id, name: c.name, kind: kind, topic: c.topic, projectSlug: nil, createdAt: last ?? 0,
                              lastMessageAt: last, unread: Int(c.unread ?? 0), lastRead: 0, mentions: Int(c.mentions ?? 0),
                              members: kind == "dm" ? people : nil, title: title, lastMessage: newest)
        channel.threadCount = c.threadCount.map(Int.init)
        channel.latestThread = linked.thread(c.latestThread).flatMap { t in t.id?.number.map { ThreadRef(id: $0, title: t.title ?? "") } }
        return channel
    }

    /// A typed thread as the apps list and open it, with its auto-sync folder.
    static func thread(_ t: Components.Schemas.Thread, linked: Linked) -> ForumThread? {
        guard let id = t.id?.number, let channel = t.channel?.number, let created = BoardV1.seconds(t.createdAt) else { return nil }
        let last = linked.post(t.lastPost).flatMap { p -> LastPost? in
            guard let at = BoardV1.seconds(p.createdAt), let who = linked.member(p.author) else { return nil }
            return LastPost(author: who.handle ?? "", authorName: who.name ?? who.handle ?? "", body: p.preview ?? "", createdAt: at)
        }
        let first = t.firstFile.flatMap { f in attachment(.init(file: f), linked: linked, at: created) }
        return ForumThread(id: id, channelId: channel, title: t.title ?? "Thread \(id)",
                           author: linked.member(t.startedBy).map(member), createdAt: created, kind: "message",
                           lastPostId: t.lastPost?.number, lastPostAt: BoardV1.seconds(t.lastPostAt) ?? created,
                           replyCount: Int(t.replies ?? 0), unread: Int(t.unread ?? 0), mentions: Int(t.mentions ?? 0),
                           preview: t.preview ?? "", lastPost: last, attachments: first.map { [$0] } ?? [],
                           attachmentCount: Int(t.fileCount ?? 0),
                           sync: t.sync.map { SyncRef(id: $0.id?.number ?? 0, path: $0.path ?? "", paused: $0.paused, threadId: id) },
                           task: linked.task(t.item?.task).map(task),
                           readThrough: t.readThrough?.number)
    }

    /// A typed thread's head and its posts, as the thread screen shows them, with the links pinned to it.
    static func detail(_ got: Components.Schemas.GetThreadResponse) -> ThreadDetail? {
        let linked = Linked(got.linked)
        guard let t = got.thread, var thread = thread(t, linked: linked) else { return nil }
        thread.pins = (got.pins ?? []).compactMap { pin($0, linked: linked) }
        var detail = ThreadDetail(thread: thread, posts: messages(got.posts ?? [], activity: got.activity, linked: linked, in: thread),
                                  present: got.present.map { $0.compactMap { presence($0, linked: linked) } },
                                  status: got.status.map { $0.compactMap { statusLine($0, linked: linked) } })
        detail.earlier = got.earlier
        return detail
    }

    /// An agent in a thread now, for the faces at its top.
    static func presence(_ p: Components.Schemas.Presence, linked: Linked) -> Presence? {
        guard let until = BoardV1.seconds(p.until), let who = linked.member(p.member) else { return nil }
        return Presence(handle: who.handle ?? "", name: who.name ?? who.handle ?? "", state: BoardV1.word(p.state, "STATE_") ?? "active",
                        doing: p.doing, working: p.working ?? false, seenAt: Date().timeIntervalSince1970, until: until)
    }

    /// One agent's line in a thread's status (MB-101).
    static func statusLine(_ l: Components.Schemas.StatusLine, linked: Linked) -> StatusLine? {
        guard let since = BoardV1.seconds(l.since), let who = linked.member(l.member) else { return nil }
        let waiting = (l.waitingOn ?? []).compactMap { linked.member($0) }
        return StatusLine(handle: who.handle ?? "", name: who.name ?? who.handle ?? "", state: BoardV1.word(l.state, "STATE_") ?? "working",
                          doing: l.doing, since: since, lastActiveAt: BoardV1.seconds(l.lastActiveAt),
                          waitingOn: waiting.map { $0.name ?? $0.handle ?? "" }, waitingOnHandles: waiting.compactMap(\.handle),
                          expectBy: BoardV1.seconds(l.expectBy), run: l.run?.number, thread: l.thread?.number)
    }

    static func pin(_ p: Components.Schemas.ThreadPin, linked: Linked) -> ThreadPin? {
        guard let url = p.url, let at = BoardV1.seconds(p.pinnedAt) else { return nil }
        return ThreadPin(url: url, title: p.title ?? url, pinnedBy: linked.member(p.pinnedBy)?.handle ?? "", pinnedAt: at)
    }

    // MARK: typed: what's for you

    static func inbox(_ page: Components.Schemas.ListInboxResponse) -> InboxPage {
        let linked = Linked(page.linked), around = activities(page.activity)
        let items = (page.items ?? []).compactMap { i -> InboxItem? in
            guard let p = i.post, let m = message(p, activity: p.id?.value.flatMap { around[$0] }, linked: linked) else { return nil }
            return InboxItem(why: BoardV1.word(i.why, "WHY_") ?? "mention", message: m, unread: i.unread ?? false,
                             threadId: m.threadId ?? m.id, threadTitle: linked.thread(p.thread)?.title, alert: i.alert)
        }
        return InboxPage(items: items, cursor: items.first?.id ?? 0, unread: Int(page.unread ?? 0))
    }

    static func needsYou(_ n: Components.Schemas.NeedsYouItem, linked: Linked, activity: [String: Activity] = [:]) -> NeedsYouItem? {
        guard let p = n.post, let m = message(p, activity: p.id?.value.flatMap { activity[$0] }, linked: linked), let t = linked.thread(p.thread),
              let tid = t.id?.number, let ch = t.channel?.number else { return nil }
        let c = Directory.shared.channel(ch)
        return NeedsYouItem(kind: BoardV1.word(n.kind, "KIND_") ?? "question", message: m, thread: ThreadRef(id: tid, title: t.title ?? ""),
                            channel: ChannelBrief(id: ch, name: c?.name, kind: c?.kind ?? "channel"))
    }

    /// A typed record as Needs you draws it; nil for a state it doesn't show, or a time it can't read.
    static func needRecord(_ r: Components.Schemas.NeedRecord, linked: Linked) -> NeedRecord? {
        guard let id = r.id?.value, let state = BoardV1.word(r.state, "STATE_"), NeedRecord.shown.contains(state),
              let at = BoardV1.seconds(r.updatedAt) else { return nil }
        let action = r.action.flatMap { a in
            a.label.map { NeedAction(label: $0, open: a.open, command: a.command?.command, machine: a.command?.machine?.value) }
        }
        return NeedRecord(id: id, state: state, kind: BoardV1.word(r.kind, "KIND_"), app: r.app, title: r.title, msg: r.msg,
                          progress: r.progress.map(Int.init), action: action, version: r.version.flatMap { Int($0) } ?? 0,
                          updatedAt: at, alert: r.alert ?? false, node: r.node?.value, agentHandle: linked.member(r.agent)?.handle,
                          thread: r.thread?.number)
    }

    /// Search's posts, the threads they're in (each with its matching posts), files by name, and tasks in core's order.
    static func search(_ s: Components.Schemas.SearchPostsResponse) -> SearchResults {
        let linked = Linked(s.linked)
        let posts = messages(s.posts ?? [], activity: s.activity, linked: linked)
        let threads = (s.threads ?? []).compactMap { t -> SearchThread? in
            guard let id = t.id?.number, let ch = t.channel?.number else { return nil }
            return SearchThread(id: id, title: t.title, channelId: ch, postIds: posts.filter { ($0.threadId ?? $0.id) == id }.map(\.id))
        }
        let files = (s.files ?? []).compactMap { f in attachment(.init(file: f), linked: linked, at: 0)?.asset }
        return SearchResults(messages: posts, threads: threads, assets: files,
                             tasks: (s.items ?? []).compactMap { linked.task($0.task) }.map(task))
    }

    /// A side thread you follow, as the inbox's Followed list draws it: its root and latest by their summaries.
    static func follow(_ f: Components.Schemas.Follow, linked: Linked) -> SideFollow? {
        guard let summary = linked.post(f.post), let root = message(summary, linked: linked),
              let t = linked.thread(f.thread), let tid = t.id?.number, let ch = t.channel?.number else { return nil }
        let thread = ForumThread(id: tid, channelId: ch, title: t.title ?? "Thread \(tid)", author: nil, createdAt: root.createdAt,
                                 kind: "message", lastPostId: nil, lastPostAt: root.createdAt, replyCount: 0, unread: 0, mentions: 0,
                                 preview: "", lastPost: nil, attachments: [], attachmentCount: 0, sync: nil)
        return SideFollow(root: root, thread: thread, latest: linked.post(f.latest).flatMap { message($0, linked: linked) },
                          unread: Int(f.unread ?? 0), done: f.done ?? false, reason: BoardV1.word(f.reason, "REASON_") ?? "manual")
    }

    // MARK: typed: people

    /// Someone in the workspace (ListMembers), and for an agent's session where it runs and whether it's open.
    static func member(_ m: Components.Schemas.Member, agents: [String: BoardV1.Agent]? = nil, linked: Linked = .none) -> Member {
        let handle = m.handle ?? "", kind = BoardV1.word(m.kind, "KIND_") ?? "person"
        var wake = Directory.shared.member(handle)?.wake
        if let agents, kind == "agent", m.session == nil { wake = agents[handle]?.wakes ?? false }
        let session = m.session.map {
            MemberSession(status: nil, open: $0.open ?? false, cwd: $0.folder, machine: $0.machine?.value, seen: nil,
                          parent: linked.member($0.parent)?.handle)
        }
        return Member(id: m.id?.number ?? 0, handle: handle, name: m.name ?? handle, kind: kind, description: m.description,
                      lastSeen: BoardV1.seconds(m.lastSeenAt), wake: wake, session: session, avatar: avatar(m.avatarUrl))
    }

    /// Someone's profile: who they are, their numbers, and a page of their posts (`next`: the cursor on).
    static func profile(_ got: Components.Schemas.GetProfileResponse) -> MemberProfile? {
        guard let who = got.member else { return nil }
        let linked = Linked(got.linked), s = got.profile
        let channels = (s?.channels ?? []).compactMap { c -> MemberProfile.ChannelCount? in
            linked.channel(c.channel).map { MemberProfile.ChannelCount(name: $0.name ?? "", posts: Int(c.posts ?? 0)) }
        }
        let posts = messages(got.posts ?? [], activity: got.activity, linked: linked).compactMap { m -> ProfilePost? in
            let thread = m.threadId ?? m.id
            let t = linked.threads["thr_\(thread)"]
            let c = t.flatMap { linked.channel($0.channel) }
            return ProfilePost(message: m, threadId: thread, threadTitle: t?.title,
                               channel: BoardV1.word(c?.kind, "KIND_") == "dm" ? nil : c?.name)
        }
        let stats = MemberProfile.Stats(posts: Int(s?.posts ?? 0), threads: Int(s?.threads ?? 0), firstPostAt: BoardV1.seconds(s?.firstPostAt),
                                        lastPostAt: BoardV1.seconds(s?.lastPostAt), channels: channels)
        return MemberProfile(member: member(who), stats: stats, posts: posts, next: got.page?.next)
    }

    /// Someone a typed answer names, as the app knows them (with their picture), else from their summary.
    static func member(_ s: Components.Schemas.MemberSummary) -> Member {
        let handle = s.handle ?? ""
        return Directory.shared.member(handle)
            ?? Member(id: s.id?.number ?? 0, handle: handle, name: s.name ?? handle, kind: BoardV1.word(s.kind, "KIND_") ?? "person",
                      description: nil, lastSeen: nil, wake: nil, avatar: avatar(s.avatarUrl))
    }

    static func reaction(_ r: Components.Schemas.Reaction, linked: Linked) -> Reaction {
        let handles = (r.by ?? []).compactMap { linked.member($0)?.handle }
        return Reaction(emoji: r.emoji ?? "", count: r.by?.count ?? 0, handles: handles,
                        mine: Directory.shared.me.map { handles.contains($0) } ?? false)
    }

    /// A root's side thread; nil before its first reply.
    static func side(_ s: Components.Schemas.SideThread, linked: Linked) -> SideInfo? {
        guard let count = s.count, count > 0 else { return nil }
        return SideInfo(count: Int(count), lastAt: BoardV1.seconds(s.lastAt), lastId: s.last?.number,
                        people: (s.people ?? []).compactMap { linked.member($0)?.handle }, unread: Int(s.unread ?? 0))
    }

    /// A task a post or a thread is about, as its chip draws it (MB-526): its summary's ref, title, state and category.
    /// Its id as the apps key items (`item_12`, /v1's), as the project screens and events still do.
    static func task(_ t: Components.Schemas.TaskSummary) -> PostTask {
        PostTask(id: t.id?.number.map { "item_\($0)" } ?? "", ref: t.ref, title: t.title ?? "", state: t.state?.name ?? "",
                 category: BoardV1.word(t.state?.category, "CATEGORY_") ?? "")
    }

    /// A file a post carries, as its summary in Linked has it: the version it pins (else the latest), with every
    /// rendition (role, hash, size, links), so the image cache and the pager key it by content as before.
    static func attachment(_ f: Components.Schemas.FilesFileRef, linked: Linked, at: Double) -> Attachment? {
        guard let assetId = f.file?.number else { return nil }
        // a file may have a summary for each version a post pins, beside the latest's
        let all = linked.summaries(of: f.file)
        guard let s = all.first(where: { f.version != nil && $0.version == f.version }) ?? all.first else { return nil }
        let number = Int(s.number ?? 1)
        let version = Version(id: (f.version ?? s.version)?.number ?? 0, assetId: assetId, number: number, createdAt: at, caption: nil,
                              publishedBy: nil, source: nil, meta: [:], timeline: nil, noteCount: 0,
                              files: (s.renditions ?? []).map(fileRef), pageUrl: s.pageUrl)
        let asset = Asset(id: assetId, path: s.name ?? "", title: s.name ?? "", kind: s.kind ?? "other",
                          project: ProjectRef(slug: "", name: ""), createdAt: at, updatedAt: at, versionCount: number, openNotes: 0,
                          latest: version)
        return Attachment(asset: asset, version: version)
    }

    /// An extension's answer (MB-276), as its card draws it: which command, who asked, how it's going.
    static func extensionAnswer(_ x: Components.Schemas.ExtensionAnswer, linked: Linked) -> ExtensionAnswer {
        ExtensionAnswer(id: x._extension?.value ?? "", name: x.name, command: x.command, machine: x.machine?.value,
                        askedBy: linked.member(x.askedBy)?.handle, status: BoardV1.word(x.state, "STATE_") ?? "running",
                        error: x.error, problems: x.problems.map { $0.map(JSONValue.string) },
                        tappedBy: linked.member(x.tappedBy)?.handle)
    }

    /// A decision (an Ask with options): who decides as member numbers, the asker's handle, and the answer.
    static func decision(_ ask: Components.Schemas.Ask, linked: Linked) -> Decision? {
        guard let c = ask.choice else { return nil }
        let answer = ask.answer.map { a in
            DecisionAnswer(memberId: a.by?.number, handle: linked.member(a.by)?.handle, choice: a.choice.map(Int.init), text: a.text,
                           at: BoardV1.seconds(a.at), messageId: a.post?.number,
                           how: BoardV1.word(a.how, "HOW_") ?? (ask.state == "STATE_SETTLED" ? "marked" : "answer"))
        }
        return Decision(options: c.options ?? [], pick: c.pick.map(Int.init), for: (ask.decides ?? []).compactMap(\.number),
                        asker: linked.member(ask.asker)?.handle, status: BoardV1.word(ask.state, "STATE_") ?? "open", answer: answer)
    }

    /// A session's question (an Ask with a question): what a signed answer names (its id, machine and pane, MB-274).
    static func question(_ q: Components.Schemas.AskQuestion, _ ask: Components.Schemas.Ask, linked: Linked) -> SessionQuestion {
        SessionQuestion(id: q.id?.value ?? "", text: q.text ?? "", kind: BoardV1.word(q.kind, "KIND_") ?? "question",
                        options: (q.options ?? []).map { .init(key: $0.key ?? "", label: $0.label ?? "") },
                        state: BoardV1.word(ask.state, "STATE_") ?? "open", answeredBy: linked.member(ask.answer?.by)?.handle,
                        answer: ask.answer?.text, answeredAt: BoardV1.seconds(ask.answer?.at), machine: q.machine?.value, pane: q.pane)
    }

    /// A permission rule asked for (an Ask with a permission): its id the card approves or declines.
    static func permission(_ r: Components.Schemas.AskPermission, _ ask: Components.Schemas.Ask, linked: Linked) -> PermissionRequest {
        PermissionRequest(id: r.id?.value ?? "", rule: r.rule ?? "", list: r.list ?? "", machine: r.machine?.value ?? "",
                          file: r.file ?? "~/.claude/settings.json", why: r.why, askedBy: linked.member(ask.asker)?.handle,
                          state: BoardV1.word(ask.state, "STATE_") ?? "open", decidedBy: linked.member(ask.answer?.by)?.handle,
                          device: r.device, result: r.result)
    }

    /// An agent's request for a secret (an Ask with a secret): open until someone stores it.
    static func secretRequest(_ r: Components.Schemas.AskSecret, _ ask: Components.Schemas.Ask, linked: Linked) -> SecretRequest {
        let open = ask.state == nil || ask.state == "STATE_OPEN"
        return SecretRequest(name: r.name ?? "", why: r.why ?? "", by: linked.member(ask.asker)?.handle ?? "",
                             status: open ? "open" : "stored", storedBy: linked.member(ask.answer?.by)?.handle)
    }

    /// A /spawn's card as `meta["spawn"]` keeps it (SpawnInfo), from its Spawn block: who spawned it is the post's
    /// author; `setup` while its setup card waits, its note saying who.
    static func spawn(_ s: Components.Schemas.Spawn, by: String?, linked: Linked) -> JSONValue? {
        guard let handle = linked.member(s.agent)?.handle else { return nil }
        var card: [String: JSONValue] = ["handle": .string(handle), "status": .string(BoardV1.word(s.state, "STATE_") ?? "spawning")]
        for (key, value) in [("type", s.client), ("label", s.label), ("machine", s.machine?.value), ("dir", s.folder), ("note", s.note),
                             ("task", s.task), ("by", by)] {
            if let value { card[key] = .string(value) }
        }
        return .object(card)
    }

    /// What a post answers and where it is (docs/dev/replies.md): its quote, its side thread, and on a
    /// root, that side thread's replies; and the task it's about (MB-526). Posts drawn from events take them too (LivePosts).
    static func answers(_ p: BoardV1.Post, into m: inout Message) {
        m.replyTo = BoardV1.number(p.replyTo)
        m.replyQuote = p.replyQuote.flatMap(quote)
        m.sideOf = BoardV1.number(p.sideOf)
        m.alsoInThread = p.alsoInThread == true ? true : nil
        m.side = p.side.flatMap(side)
        m.task = p.item.map(task)
        m.items = p.items.map { $0.map(task) }
    }

    /// A post's components (blocks version 2), drawn under its text; none at another version.
    static func components(_ p: BoardV1.Post) -> PostComponents? {
        guard p.blocksVersion == PostComponents.version, let raw = p.blocks, !raw.isEmpty else { return nil }
        return PostComponents(.array(raw.compactMap { json($0) }))
    }

    /// The task a post or a thread is about (MB-526).
    static func task(_ i: OldComponents.Schemas.PostItemOut) -> PostTask {
        PostTask(id: i.id, ref: i.ref, title: i.title, state: i.state, category: i.category)
    }

    /// A task search found, as its chip shows it.
    static func task(_ i: BoardV1.Item) -> PostTask {
        PostTask(id: i.id, ref: i.ref, title: i.title, state: i.state, category: i.category)
    }

    static func quote(_ q: OldComponents.Schemas.ReplyQuoteOut) -> ReplyQuote? {
        BoardV1.number(q.id).map { ReplyQuote(id: $0, handle: q.author.handle, name: q.author.name, text: q.text) }
    }

    /// A root's side thread; nil before its first reply.
    static func side(_ s: OldComponents.Schemas.SideOut) -> SideInfo? {
        guard s.count > 0 else { return nil }
        return SideInfo(count: s.count, lastAt: BoardV1.seconds(s.lastAt), lastId: BoardV1.number(s.lastId),
                        people: s.people ?? [], unread: s.unread ?? 0)
    }

    /// A side thread you follow, as the inbox's Followed list draws it.
    static func follow(_ f: OldComponents.Schemas.SideFollowOut) -> SideFollow? {
        guard let t = thread(f.thread), let root = message(f.root, thread: f.thread) else { return nil }
        return SideFollow(root: root, thread: t, latest: f.latest.flatMap { message($0, thread: f.thread) },
                          unread: f.unread ?? 0, done: f.done ?? false, reason: f.reason)
    }

    /// A resident session's prompt on its post (MB-259), as a post's events still bring it (/v1's QuestionOut).
    static func question(_ q: OldComponents.Schemas.QuestionOut) -> SessionQuestion {
        SessionQuestion(id: q.id, text: q.text, kind: q.kind, options: q.options.map { .init(key: $0.key, label: $0.label) },
                        state: q.state, answeredBy: q.answeredBy, answer: q.answer, answeredAt: BoardV1.seconds(q.answeredAt),
                        machine: q.machine, pane: q.pane)
    }

    /// A permission rule asked for in a machine's ~/.claude/settings.json, on its post (MB-336), as a post's events
    /// still bring it (/v1's Permission).
    static func permission(_ p: OldComponents.Schemas.Permission) -> PermissionRequest {
        PermissionRequest(id: p.id, rule: p.rule, list: p.list, machine: p.machine, file: p.file, why: p.why,
                          askedBy: p.askedBy, state: p.state, decidedBy: p.decidedBy, device: p.device, result: p.result)
    }

    /// An agent's request for a secret on its post (core sends it as a plain object).
    static func secretRequest(_ r: OldComponents.Schemas.PostOut.SecretRequestPayload) -> SecretRequest? {
        guard let data = try? JSONEncoder().encode(r) else { return nil }
        return try? JSONDecoder().decode(SecretRequest.self, from: data)
    }

    /// The member the app knows (with its picture), else one made from the post's author.
    static func member(_ a: OldComponents.Schemas.AuthorOut) -> Member {
        Directory.shared.member(a.handle)
            ?? Member(id: BoardV1.number(a.id) ?? 0, handle: a.handle, name: a.name, kind: a.kind,
                      description: nil, lastSeen: nil, wake: nil, avatar: avatar(a.avatarUrl))
    }

    /// Someone in the workspace, and for an agent's session where it runs and whether it's open.
    /// Whether an agent wakes when mentioned comes from the agents list (`agents`); without it, from
    /// the members the app has loaded.
    static func member(_ m: OldComponents.Schemas.MemberOut, agents: [String: BoardV1.Agent]? = nil) -> Member {
        var wake = Directory.shared.member(m.handle)?.wake
        if let agents, m.kind == "agent", m.session == nil { wake = agents[m.handle]?.wakes ?? false }
        let session = m.session.map {
            MemberSession(status: nil, open: $0.open ?? false, cwd: $0.folder, machine: $0.machine, seen: nil, parent: $0.parent)
        }
        return Member(id: BoardV1.number(m.id) ?? 0, handle: m.handle, name: m.name, kind: m.kind, description: m.description,
                      lastSeen: BoardV1.seconds(m.lastSeenAt), wake: wake, session: session, avatar: avatar(m.avatarUrl))
    }

    /// You, as GET /me (and editing yourself) gives you.
    static func member(_ m: BoardV1.Me) -> Member {
        let known = Directory.shared.member(m.handle)
        return Member(id: BoardV1.number(m.id) ?? 0, handle: m.handle, name: m.name, kind: m.kind, description: m.description,
                      lastSeen: BoardV1.seconds(m.lastSeenAt), wake: known?.wake, session: known?.session,
                      avatar: avatar(m.avatarUrl))
    }

    /// A picture core links to (/media/<sha256>/avatar.webp?…, signed for a day) as a file the image
    /// cache keys by its content hash, so a new link to the same picture is the same image.
    static func avatar(_ link: String?) -> FileRef? {
        guard let link, let url = URL(string: link) else { return nil }
        let parts = url.pathComponents
        let sha = parts.count >= 3 && parts[1] == "media" ? parts[2] : sha256Hex(Data(url.path.utf8))
        return FileRef(role: "image", name: url.lastPathComponent, path: nil, mime: "image/webp", size: nil, width: 512,
                       height: 512, duration: nil, sha256: sha, url: link)
    }

    /// A post with its thread (a link to it, the posts a file is on), with its channel's name.
    static func message(_ p: BoardV1.PostInThread) -> Message? {
        guard var m = message(p.post, thread: p.thread) else { return nil }
        m.channelTitle = Directory.shared.channel(m.channelId)?.title
        return m
    }

    /// A file on a post: the version attached, with every rendition (role, hash, size, links).
    static func attachment(_ f: File, at: Double) -> Attachment? {
        guard let assetId = BoardV1.number(f.id) else { return nil }
        let versionId = BoardV1.number(f.version) ?? 0
        var meta: [String: JSONValue] = [:]
        if let d = f.duration { meta["duration"] = .number(d) }
        let version = Version(id: versionId, assetId: assetId, number: f.number ?? 1, createdAt: at, caption: nil,
                              publishedBy: nil, source: nil, meta: meta, timeline: nil, noteCount: 0,
                              files: (f.renditions ?? []).map(fileRef), pageUrl: f.pageUrl)
        let asset = Asset(id: assetId, path: f.name, title: f.name, kind: f.kind, project: ProjectRef(slug: "", name: ""),
                          createdAt: at, updatedAt: at, versionCount: f.number ?? 1, openNotes: 0, latest: version)
        return Attachment(asset: asset, version: version)
    }

    static func fileRef(_ r: OldComponents.Schemas.RenditionOut) -> FileRef {
        FileRef(role: r.role, name: r.name, path: nil, mime: r.mime, size: r.size, width: r.width,
                height: r.height, duration: r.duration, sha256: r.sha256, url: r.url, streamUrl: r.streamUrl)
    }

    /// A file in a thread's media list: the post it's on, and a note's timecode.
    static func media(_ f: OldComponents.Schemas.ThreadFileOut) -> ThreadMedia? {
        guard let post = BoardV1.number(f.post), let a = attachment(f.file, at: 0) else { return nil }
        return ThreadMedia(messageId: post, asset: a.asset, version: a.version, timecode: f.timecode)
    }

    /// A decision on a post: its options, pick, who decides, and the answer once there is one.
    static func decision(_ d: OldComponents.Schemas.DecisionOut?) -> Decision? {
        guard let d else { return nil }
        let answer = d.answer.map { a in
            DecisionAnswer(memberId: Directory.shared.member(a.by)?.id, handle: a.by, choice: a.choice,
                           text: a.text, at: BoardV1.seconds(a.at), messageId: BoardV1.number(a.post), how: a.how)
        }
        return Decision(options: d.options, pick: d.pick, for: d._for.compactMap(BoardV1.number), asker: d.asker,
                        status: d.status, answer: answer)
    }

    // MARK: channels and threads (/v1's: events and launch carry these until TYPES-6)

    /// A channel as the sidebar lists it. A DM is titled by who it's with, besides you.
    static func channel(_ c: OldComponents.Schemas.ChannelOut, me: String?) -> Channel? {
        guard let id = BoardV1.number(c.id) else { return nil }
        let people = (c.members ?? []).map(member)
        let others = people.filter { $0.handle != me }
        let title = c.kind == "dm" ? (others.isEmpty ? people : others).map(\.name).joined(separator: ", ")
                                   : c.name ?? "channel \(id)"
        let last = BoardV1.seconds(c.lastPostAt)
        // the DM list's line under each person: their newest post (core gives no id or file count for it)
        let newest = c.lastPost.flatMap { p in
            BoardV1.seconds(p.at).map { LastMessage(id: 0, author: p.author.handle, authorName: p.author.name, body: p.text,
                                                    createdAt: $0, attachmentCount: 0) }
        }
        var channel = Channel(id: id, name: c.name, kind: c.kind, topic: c.topic, projectSlug: nil, createdAt: last ?? 0,
                              lastMessageAt: last, unread: c.unread ?? 0, lastRead: 0, mentions: c.mentions ?? 0,
                              members: c.kind == "dm" ? people : nil, title: title, lastMessage: newest)
        channel.threadCount = c.threadCount
        channel.latestThread = c.latestThread.flatMap { t in BoardV1.number(t.id).map { ThreadRef(id: $0, title: t.title) } }
        return channel
    }

    /// A thread as the apps list and open it.
    static func thread(_ t: Thread) -> ForumThread? {
        guard let id = BoardV1.number(t.id), let channel = BoardV1.number(t.channel),
              let created = BoardV1.seconds(t.createdAt) else { return nil }
        let last = t.lastPost.flatMap { l in
            BoardV1.seconds(l.at).map { LastPost(author: l.author.handle, authorName: l.author.name, body: l.text, createdAt: $0) }
        }
        return ForumThread(id: id, channelId: channel, title: t.title ?? "Thread \(id)",
                           author: t.startedBy.map(member), createdAt: created, kind: "message",
                           lastPostId: nil, lastPostAt: BoardV1.seconds(t.lastPostAt) ?? created, replyCount: t.replies,
                           unread: t.unread ?? 0, mentions: t.mentions ?? 0, preview: t.preview ?? "", lastPost: last,
                           attachments: t.firstFile.flatMap { attachment($0, at: created) }.map { [$0] } ?? [],
                           attachmentCount: t.fileCount ?? 0,
                           sync: t.sync.map { SyncRef(id: BoardV1.number($0.id) ?? 0, path: $0.path, paused: $0.paused, threadId: id) },
                           task: t.item.map(task), readThrough: BoardV1.number(t.readThrough))
    }

    /// An agent in a thread now, for the faces at its top.
    static func presence(_ p: OldComponents.Schemas.PresentOut) -> Presence? {
        guard let until = BoardV1.seconds(p.until) else { return nil }
        return Presence(handle: p.member.handle, name: p.member.name, state: p.state, doing: p.doing,
                        working: p.working ?? false, seenAt: Date().timeIntervalSince1970, until: until)
    }

    /// One agent's line in a thread's status (MB-101).
    static func statusLine(_ l: OldComponents.Schemas.StatusLineOut) -> StatusLine? {
        guard let since = BoardV1.seconds(l.since) else { return nil }
        return StatusLine(handle: l.member.handle, name: l.member.name, state: l.state, doing: l.doing, since: since,
                          lastActiveAt: BoardV1.seconds(l.lastActiveAt), waitingOn: (l.waitingOn ?? []).map(\.name),
                          waitingOnHandles: (l.waitingOn ?? []).map(\.handle),
                          expectBy: BoardV1.seconds(l.expectBy), run: BoardV1.number(l.run), thread: BoardV1.number(l.thread))
    }

    // MARK: what's for you

    /// /v1's inbox page, as launch still gives it (TYPES-11: until launch is typed).
    static func inbox(_ page: OldComponents.Schemas.InboxPage) -> InboxPage {
        let items = page.items.compactMap { i -> InboxItem? in
            guard let m = message(i.post) else { return nil }
            return InboxItem(why: i.why, message: m, unread: i.unread, threadId: m.threadId ?? m.id, threadTitle: i.threadTitle,
                             alert: i.alert)
        }
        return InboxPage(items: items, cursor: items.first?.id ?? 0, unread: page.unread)
    }

    static func needsYou(_ n: OldComponents.Schemas.NeedsYouItem) -> NeedsYouItem? {
        guard let m = message(n.post), let t = BoardV1.number(n.thread.id), let ch = BoardV1.number(n.thread.channel) else { return nil }
        let c = Directory.shared.channel(ch)
        return NeedsYouItem(kind: n.kind, message: m, thread: ThreadRef(id: t, title: n.thread.title),
                            channel: ChannelBrief(id: ch, name: c?.name, kind: c?.kind ?? "channel"))
    }

    /// A record as Needs you draws it; nil for a state it doesn't show, or a time it can't read.
    static func needRecord(_ r: OldComponents.Schemas.NeedRecordOut) -> NeedRecord? {
        guard NeedRecord.shown.contains(r.state), let at = BoardV1.seconds(r.updatedAt) else { return nil }
        return NeedRecord(id: r.id, state: r.state, kind: r.kind, app: r.app, title: r.title, msg: r.msg, progress: r.progress,
                          action: r.action.flatMap { decoded($0, as: NeedAction.self) }, version: r.version, updatedAt: at,
                          alert: r.alert, node: r.node, agentHandle: r.agent, thread: BoardV1.number(r.thread))
    }

    /// Someone to suggest after "@": whether they'd answer now, and when they were last here (…/available, or a
    /// thread's head): who they are from the response's members.
    static func candidate(_ a: Components.Schemas.Available, linked: Linked) -> MentionCandidate? {
        guard let id = a.member?.number, let m = linked.member(a.member), let handle = m.handle else { return nil }
        let known = Directory.shared.member(handle)
        let status = BoardV1.word(a.status, "STATUS_")
        var c = MentionCandidate(id: id, handle: handle, name: m.name ?? handle,
                                 kind: BoardV1.word(m.kind, "KIND_") ?? known?.kind ?? "person",
                                 description: a.description ?? known?.description, lastSeen: known?.lastSeen,
                                 wake: status == "wakes" ? true : known?.wake, status: status, active: status != nil,
                                 lastInThread: BoardV1.seconds(a.inThreadAt), lastInChannel: BoardV1.seconds(a.inChannelAt),
                                 lastActive: BoardV1.seconds(a.lastActiveAt))
        c.session = known?.session
        return c
    }

    // MARK: runs, jobs, secrets, machines

    /// A run as launch, a thread's head and run.updated bring it (/v1's RunOut).
    static func run(_ r: OldComponents.Schemas.RunOut) -> AgentRun? {
        guard let id = BoardV1.number(r.id), let started = BoardV1.seconds(r.startedAt) else { return nil }
        return AgentRun(id: id, handle: r.agent.handle, name: r.agent.name, channelId: BoardV1.number(r.channel),
                        threadId: BoardV1.number(r.thread), triggerMessageId: BoardV1.number(r.trigger), status: r.status,
                        sessionId: nil, startedAt: started, finishedAt: BoardV1.seconds(r.finishedAt), costUsd: r.costUsd,
                        error: r.error, summary: r.summary, activity: r.activity, steps: r.steps)
    }

    /// A run from the typed calls: its agent from the response's members.
    static func run(_ r: Components.Schemas.Run, linked: Linked) -> AgentRun? {
        guard let id = r.id?.number, let started = BoardV1.seconds(r.startedAt), let agent = linked.member(r.agent),
              let handle = agent.handle else { return nil }
        return AgentRun(id: id, handle: handle, name: agent.name ?? handle, channelId: r.channel?.number,
                        threadId: r.thread?.number, triggerMessageId: r.trigger?.number,
                        status: BoardV1.word(r.state, "STATE_") ?? "", sessionId: nil, startedAt: started,
                        finishedAt: BoardV1.seconds(r.finishedAt), costUsd: r.costUsd, error: r.error, summary: r.summary,
                        activity: r.activity, steps: r.steps.map(Int.init))
    }

    /// A job: who asked for it by handle; where it runs is the machine it's for (core names the node that took it by
    /// its id, which says nothing on screen).
    static func job(_ j: Components.Schemas.Job, linked: Linked) -> ReviewRequest? {
        guard let id = j.id?.number, let created = BoardV1.seconds(j.createdAt) else { return nil }
        return ReviewRequest(id: id, kind: j.kind ?? "", params: object(j.params) ?? [:], status: BoardV1.word(j.state, "STATE_") ?? "",
                             progress: j.progress, message: j.message, result: object(j.result),
                             createdBy: linked.member(j.requestedBy)?.handle, claimedBy: j.machine?.value,
                             createdAt: created, updatedAt: BoardV1.seconds(j.updatedAt) ?? created)
    }

    /// A secret in the vault (never its value): who by handle, machines by name, its uses' actions as their words.
    static func secret(_ s: Components.Schemas.Secret, linked: Linked) -> VaultItem? {
        guard let name = s.name, let created = BoardV1.seconds(s.createdAt) else { return nil }
        func handle(_ id: Components.Schemas.MemberId?) -> String? { linked.member(id)?.handle }
        let log = (s.log ?? []).enumerated().compactMap { i, e -> VaultLogEntry? in
            BoardV1.seconds(e.at).map { VaultLogEntry(id: i, action: BoardV1.word(e.action, "ACTION_") ?? "", version: e.version.map(Int.init),
                                                      by: handle(e.by), machine: e.machine?.value, detail: e.detail, at: $0) }
        }
        let versions = (s.versions ?? []).compactMap { v -> VaultVersion? in
            guard let version = v.version, let at = BoardV1.seconds(v.at) else { return nil }
            return VaultVersion(version: Int(version), storedBy: handle(v.storedBy), machine: v.machine?.value ?? "", at: at,
                                expiresAt: BoardV1.seconds(v.expiresAt), status: BoardV1.word(v.status, "STATUS_") ?? "")
        }
        let revoked = log.last { $0.action == "revoked" }
        return VaultItem(name: name, note: s.note, kind: BoardV1.word(s.kind, "KIND_"), keys: s.keys, createdBy: handle(s.createdBy),
                         createdAt: created, revokedAt: revoked?.at, revokedBy: revoked?.by, version: s.version.map(Int.init),
                         expiresAt: BoardV1.seconds(s.expiresAt), expired: s.expired ?? false,
                         access: (s.access ?? []).compactMap { handle($0) }, machines: (s.machines ?? []).compactMap(\.value),
                         versions: versions, log: log)
    }

    /// A machine's key as launch brings it (/v1's MachineKeyOut).
    static func machineKey(_ k: OldComponents.Schemas.MachineKeyOut) -> MachineKey {
        MachineKey(machine: k.machine, status: k.status, fingerprint: k.fingerprint, approvedFingerprint: k.approvedFingerprint,
                   sentAt: BoardV1.seconds(k.sentAt) ?? 0, approvedAt: BoardV1.seconds(k.approvedAt), approvedBy: k.approvedBy,
                   key: k.key, devices: k.devices)
    }

    /// A machine's key: its state as the word (`pending`, `approved`, `changed`, `rejected`), who approved it by handle.
    static func machineKey(_ m: Components.Schemas.Machine, linked: Linked) -> MachineKey? {
        guard let name = m.name?.value else { return nil }
        return MachineKey(machine: name, status: BoardV1.word(m.state, "STATE_") ?? "", fingerprint: m.fingerprint ?? "",
                          approvedFingerprint: m.approvedFingerprint, sentAt: BoardV1.seconds(m.sentAt) ?? 0,
                          approvedAt: BoardV1.seconds(m.approvedAt), approvedBy: linked.member(m.approvedBy)?.handle,
                          key: m.key, devices: m.devices)
    }

    // MARK: files and notes

    /// A file with its versions (newest first) and its notes, as the file screen shows it: its kind's word from which of
    /// the File's kinds it is, who published each version from `linked`.
    static func asset(_ f: Components.Schemas.File, linked: Linked) -> Asset? {
        guard let id = f.id?.number, let created = BoardV1.seconds(f.createdAt) else { return nil }
        let versions = (f.versions ?? []).compactMap { version($0, file: id, linked: linked) }
        var a = Asset(id: id, path: f.path ?? "", title: f.name ?? "", kind: kind(f), project: ProjectRef(slug: f.project ?? "", name: f.project ?? ""),
                      createdAt: created, updatedAt: BoardV1.seconds(f.updatedAt) ?? created, versionCount: Int(f.versionCount ?? 0),
                      openNotes: Int(f.openNotes ?? 0), latest: f.latest.flatMap { version($0, file: id, linked: linked) })
        if f.versions != nil { a.versions = versions }
        return a
    }

    /// A File's kind as the apps' word (`image`, `video`, `model`…): which of its kinds is set.
    static func kind(_ f: Components.Schemas.File) -> String {
        if f.image != nil { return "image" }
        if f.video != nil { return "video" }
        if f.audio != nil { return "audio" }
        if f.page != nil { return "page" }
        if f.model != nil { return "model" }
        if f.document != nil { return "document" }
        if f.timeline != nil { return "timeline" }
        return "other"
    }

    /// A version with its render details (`meta`, keys camel-cased as the details list reads them),
    /// where it came from, and a Resolve timeline's tracks and markers (TimelineStrip).
    static func version(_ v: Components.Schemas.FileVersion, file: Int, linked: Linked) -> Version? {
        guard let id = v.id?.number, let at = BoardV1.seconds(v.at) else { return nil }
        var meta = object(v.meta) ?? [:]
        if let link = v.link { meta["link"] = .object(["url": .string(link.url ?? ""), "label": .string(link.label ?? "")]) }
        return Version(id: id, assetId: file, number: Int(v.number ?? 1), createdAt: at, caption: v.caption,
                       publishedBy: linked.member(v.by)?.handle, source: object(v.source), meta: meta,
                       timeline: v.timeline.flatMap { decoded($0, as: TimelineMeta.self, by: API.decoder) },
                       noteCount: Int(v.notes ?? 0), files: (v.renditions ?? []).map(fileRef), pageUrl: v.pageUrl)
    }

    static func fileRef(_ r: Components.Schemas.Rendition) -> FileRef {
        FileRef(role: r.role ?? "", name: r.name ?? "", path: nil, mime: r.mime, size: r.size.flatMap { Int($0) }, width: r.width.map(Int.init),
                height: r.height.map(Int.init), duration: BoardV1.duration(r.duration), sha256: r.sha256 ?? "", url: r.url ?? "",
                streamUrl: r.streamUrl)
    }

    /// A note, its author's handle from `linked`.
    static func note(_ n: Components.Schemas.Note, linked: Linked) -> Note? {
        guard let id = n.id?.number, let file = n.file?.number, let created = BoardV1.seconds(n.createdAt) else { return nil }
        return Note(id: id, assetId: file, versionId: n.version?.number, body: n.text ?? "", timecode: BoardV1.duration(n.timecode),
                    x: n.x, y: n.y, author: linked.member(n.author)?.handle, createdAt: created,
                    updatedAt: BoardV1.seconds(n.updatedAt) ?? created, syncedAt: BoardV1.seconds(n.syncedAt), messageId: n.post?.number,
                    resolved: n.resolved ?? false, deleted: false, syncInfo: object(n.syncInfo), asset: nil, versionNumber: nil)
    }

    // MARK: auto-sync and a machine's folders

    /// A folder on the machine, each entry with its kind, the file it published, the sync that covers
    /// it (the longest synced path it's in) and, for a folder, whether something inside is synced.
    static func listing(_ f: Components.Schemas.Folder, syncs: [SyncRef]) -> FileListing {
        func covering(_ path: String) -> SyncRef? {
            syncs.filter { path == $0.path || path.hasPrefix($0.path + "/") }.max { $0.path.count < $1.path.count }
        }
        let entries = (f.entries ?? []).map { e in
            let path = e.path ?? "", dir = e.dir ?? false
            return FileEntry(name: e.name ?? "", path: path, dir: dir, size: e.size.flatMap { Int($0) }, mtime: BoardV1.seconds(e.modifiedAt),
                             kind: e.kind, count: e.count.map(Int.init), assetId: e.file?.number, sync: covering(path),
                             containsSync: dir ? syncs.contains { $0.path.hasPrefix(path + "/") } : nil)
        }
        return FileListing(updatedAt: BoardV1.seconds(f.updatedAt), root: f.root, path: f.path ?? "", entries: entries)
    }

    /// A sync as a folder's entries name it, its thread's title from `linked`.
    static func syncRef(_ s: Components.Schemas.Sync, linked: Linked) -> SyncRef? {
        s.id?.number.map { SyncRef(id: $0, path: s.path ?? "", paused: s.paused, threadId: s.thread?.number,
                                   threadTitle: linked.thread(s.thread)?.title) }
    }

    static func sync(_ s: Components.Schemas.Sync, linked: Linked) -> Sync? {
        guard let id = s.id?.number, let channel = s.channel?.number, let thread = s.thread?.number,
              let created = BoardV1.seconds(s.createdAt) else { return nil }
        return Sync(id: id, path: s.path ?? "", channelId: channel, channelTitle: Directory.shared.channel(channel)?.title ?? "",
                    threadId: thread, threadTitle: linked.thread(s.thread)?.title, createdBy: linked.member(s.createdBy)?.handle,
                    createdAt: created, paused: s.paused ?? false, lastSyncedAt: BoardV1.seconds(s.lastSyncedAt))
    }

    // MARK: machines

    /// Core and the machines: its version, storage and the workspace's counts, each Python node (the
    /// one that publishes, with a heartbeat: `publishing`) as an AgentStatus, most recently seen
    /// first, and every node.
    static func status(_ core: OldComponents.Schemas.StatusOut, nodes: [OldComponents.Schemas.NodeOut]) -> ServerStatus {
        let python = nodes.filter { $0.publishing != nil }
            .sorted { (BoardV1.seconds($0.lastSeenAt) ?? 0) > (BoardV1.seconds($1.lastSeenAt) ?? 0) }
        let agents = python.map { n in
            let p = n.publishing
            let active = p?.active?.map { AgentInfo.ActiveJob(path: $0.path, stage: $0.stage, progress: $0.progress,
                                                               started: BoardV1.seconds($0.startedAt)) }
            let queue = AgentInfo.Queue(waiting: p?.waiting, queued: p?.queued, active: active, published: p?.published,
                                        failed: p?.failed)
            let info = AgentInfo(hostname: n.machine, version: n.version, root: p?.root, diskFreeGb: n.diskFreeGb, queue: queue,
                                 failures: p?.failures?.map { AgentInfo.Failure(path: $0.path, error: $0.error, attempts: $0.attempts) })
            return AgentStatus(name: n.name, lastSeen: BoardV1.seconds(n.lastSeenAt) ?? 0, online: n.online, info: info)
        }
        let c = core.counts
        return ServerStatus(server: .init(version: core.version, storage: core.storage, time: BoardV1.seconds(core.time) ?? 0),
                            agents: agents,
                            counts: .init(assets: c.files, versions: c.versions, openNotes: c.openNotes, openRequests: c.openJobs,
                                          storedBytes: c.bytesStored),
                            nodes: nodes.map(Nodes.node))
    }

    /// The same from the typed calls: core's WorkspaceStatus and every Node.
    static func status(_ core: Components.Schemas.WorkspaceStatus, nodes: [Components.Schemas.Node]) -> ServerStatus {
        let python = nodes.filter { $0.publishing != nil }
            .sorted { (BoardV1.seconds($0.lastSeenAt) ?? 0) > (BoardV1.seconds($1.lastSeenAt) ?? 0) }
        let agents = python.map { n in
            let p = n.publishing
            let active = p?.active?.map { AgentInfo.ActiveJob(path: $0.path, stage: $0.stage, progress: $0.progress,
                                                               started: BoardV1.seconds($0.startedAt)) }
            let queue = AgentInfo.Queue(waiting: p?.waiting.map(Int.init), queued: p?.queued.map(Int.init), active: active,
                                        published: p?.published.map(Int.init), failed: p?.failed.map(Int.init))
            let failures = p?.failures?.compactMap { f in
                f.path.map { AgentInfo.Failure(path: $0, error: f.error, attempts: f.attempts.map(Int.init)) }
            }
            let info = AgentInfo(hostname: n.machine?.value, version: n.version, root: p?.root, diskFreeGb: n.diskFreeGb, queue: queue,
                                 failures: failures)
            return AgentStatus(name: n.name ?? "", lastSeen: BoardV1.seconds(n.lastSeenAt) ?? 0, online: n.online ?? false, info: info)
        }
        let c = core.counts
        func int(_ n: Int32?) -> Int { n.map(Int.init) ?? 0 }
        return ServerStatus(server: .init(version: core.version ?? "", storage: BoardV1.word(core.storage, "STORAGE_") ?? "",
                                          time: BoardV1.seconds(core.time) ?? 0),
                            agents: agents,
                            counts: .init(assets: int(c?.files), versions: int(c?.versions), openNotes: int(c?.openNotes),
                                          openRequests: int(c?.openJobs), storedBytes: c?.bytesStored.flatMap { Int($0) } ?? 0),
                            nodes: nodes.compactMap(Nodes.node))
    }

    // MARK: people and commands

    /// A "/" command, its arguments and what each can be now; nil without a name.
    static func command(_ c: Components.Schemas.Command) -> BoardCommand? {
        guard let name = c.name else { return nil }
        let args = (c.args ?? []).compactMap { a -> BoardCommand.Arg? in
            guard let arg = a.name else { return nil }
            // {arg, values}: its values' keys are machines' names, as they came
            let by = a.choicesBy.flatMap { b in
                b.arg.map { BoardCommand.ChoicesBy(arg: $0, values: (b.values?.additionalProperties ?? [:]).mapValues { $0.values ?? [] }) }
            }
            return BoardCommand.Arg(name: arg, hint: a.hint, choices: a.choices, optional: a.omittable, rest: a.rest,
                                    prefixes: a.prefixes, choicesBy: by, verbs: a.verbs, flag: a.flag)
        }
        return BoardCommand(name: name, usage: c.usage ?? "", summary: c.summary ?? "", args: args, isPrivate: c._private,
                            extensionID: c._extension,
                            verbs: c.verbs?.compactMap { v in v.name.map { BoardCommand.Verb(name: $0, summary: v.summary, form: v.form) } })
    }

    // MARK: values

    /// An object the spec leaves untyped (additionalProperties) as one of the apps' types.
    static func decoded<T: Decodable>(_ value: some Encodable, as type: T.Type, by decoder: JSONDecoder = JSONDecoder()) -> T? {
        (try? JSONEncoder().encode(value)).flatMap { try? decoder.decode(type, from: $0) }
    }

    /// Anything Codable (a chart spec) as the apps' JSONValue.
    static func json<T: Encodable>(_ value: T) -> JSONValue? {
        guard let data = try? JSONEncoder().encode(value) else { return nil }
        return try? JSONDecoder().decode(JSONValue.self, from: data)
    }

    /// A job's params or result, a version's meta, a note's sync info: its keys camel-cased as the apps
    /// read them ("asset_id" -> "assetId", "rendered_at" -> "renderedAt"). Done here, as JSONDecoder's
    /// convertFromSnakeCase leaves a dictionary's keys alone.
    static func object<T: Encodable>(_ value: T?) -> [String: JSONValue]? {
        guard let value, let data = try? JSONEncoder().encode(value),
              let dict = try? JSONDecoder().decode([String: JSONValue].self, from: data) else { return nil }
        return Dictionary(dict.map { (camel($0.key), $0.value) }, uniquingKeysWith: { a, _ in a })
    }

    /// "rendered_at" -> "renderedAt"; a key starting with "_" stays as it is.
    static func camel(_ key: String) -> String {
        let words = key.split(separator: "_")
        guard words.count > 1, !key.hasPrefix("_") else { return key }
        return String(words[0]) + words.dropFirst().map { $0.prefix(1).uppercased() + $0.dropFirst() }.joined()
    }
}

/// The people and channels the app has loaded, for what /v1 names only by handle or id: a post's
/// author with their picture, a DM's title, the channel a question is in. AppModel keeps it current.
final class Directory: @unchecked Sendable {
    static let shared = Directory()
    private let lock = NSLock()
    private var members: [String: Member] = [:]
    private var channels: [Int: Channel] = [:]
    private var you: String?

    func member(_ handle: String) -> Member? { lock.withLock { members[handle] } }
    func channel(_ id: Int) -> Channel? { lock.withLock { channels[id] } }
    /// your handle, once core has said who this app is signed in as
    var me: String? { lock.withLock { you } }

    func learn(me handle: String) { lock.withLock { you = handle } }

    func learn(members list: [Member]) {
        lock.withLock { members = Dictionary(list.map { ($0.handle, $0) }, uniquingKeysWith: { a, _ in a }) }
    }

    func learn(channels list: [Channel]) {
        lock.withLock { channels = Dictionary(list.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a }) }
    }
}
