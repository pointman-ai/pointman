import Foundation

// API v1's shapes as the apps' own models (Message, Attachment, ForumThread…), so a screen can move
// onto /v1 without its views changing (docs/dev/apps.md, section 12). Ids become numbers through
// BoardV1.number while the rest of the apps keep /api's integer ids. Files keep their renditions'
// content hashes, so the image cache and the file pager work the same either way. Shared with the Mac.

enum V1Models {
    typealias File = Components.Schemas.AttachedFileOut
    typealias Thread = Components.Schemas.ThreadOut

    /// A post as the apps draw it; nil if its ids aren't ones the apps can follow. A thread's first
    /// post carries the thread's title and reply count, as /api has them.
    static func message(_ p: BoardV1.Post, members: [Member], thread t: Thread? = nil) -> Message? {
        guard let id = BoardV1.number(p.id), let thread = BoardV1.number(p.thread),
              let channel = BoardV1.number(p.channel), let at = BoardV1.seconds(p.createdAt) else { return nil }
        var meta: [String: JSONValue] = [:]
        if let chart = p.chart, let value = json(chart) { meta["chart"] = value }
        let first = id == thread
        var m = Message(id: id, channelId: channel, threadId: first ? nil : thread,
                        author: member(p.author, members: members), body: p.text, kind: p.kind ?? "message",
                        meta: meta, createdAt: at, editedAt: BoardV1.seconds(p.editedAt), deleted: false,
                        replyCount: first ? t?.replies ?? 0 : 0, lastReplyAt: first ? BoardV1.seconds(t?.lastPostAt) : nil,
                        attachments: (p.files ?? []).compactMap { attachment($0, at: at) },
                        attachmentCount: p.files?.count ?? 0,
                        reactions: (p.reactions ?? []).map { Reaction(emoji: $0.emoji, count: $0.count, handles: $0.by, mine: $0.mine) },
                        mentions: p.mentions ?? [])
        m.machine = p.machine
        m.decision = decision(p.decision, members: members)
        if first { m.title = t?.title }
        return m
    }

    /// The member the app knows (with its picture), else one made from the post's author.
    static func member(_ a: Components.Schemas.AuthorOut, members: [Member]) -> Member {
        members.first { $0.handle == a.handle }
            ?? Member(id: BoardV1.number(a.id) ?? 0, handle: a.handle, name: a.name, kind: a.kind,
                      description: nil, lastSeen: nil, wake: nil)
    }

    /// A file on a post: the version attached, with every rendition (role, hash, size, links).
    static func attachment(_ f: File, at: Double) -> Attachment? {
        guard let assetId = BoardV1.number(f.id) else { return nil }
        let versionId = BoardV1.number(f.version) ?? 0
        var meta: [String: JSONValue] = [:]
        if let d = f.duration { meta["duration"] = .number(d) }
        let files = (f.renditions ?? []).map { r in
            FileRef(role: r.role, name: r.name, path: nil, mime: r.mime, size: r.size, width: r.width,
                    height: r.height, duration: r.duration, sha256: r.sha256, url: r.url, streamUrl: r.streamUrl)
        }
        let version = Version(id: versionId, assetId: assetId, number: f.number ?? 1, createdAt: at, caption: nil,
                              publishedBy: nil, source: nil, meta: meta, timeline: nil, noteCount: 0, files: files,
                              pageUrl: f.pageUrl)
        let asset = Asset(id: assetId, path: f.name, title: f.name, kind: f.kind, project: ProjectRef(slug: "", name: ""),
                          createdAt: at, updatedAt: at, versionCount: f.number ?? 1, openNotes: 0, latest: version)
        return Attachment(asset: asset, version: version)
    }

    /// A file in a thread's media list: the post it's on, and a note's timecode.
    static func media(_ f: Components.Schemas.ThreadFileOut) -> ThreadMedia? {
        guard let post = BoardV1.number(f.post), let a = attachment(f.file, at: 0) else { return nil }
        return ThreadMedia(messageId: post, asset: a.asset, version: a.version, timecode: f.timecode)
    }

    /// A decision on a post: its options, pick, who decides, and the answer once there is one.
    static func decision(_ d: Components.Schemas.DecisionOut?, members: [Member]) -> Decision? {
        guard let d else { return nil }
        let answer = d.answer.map { a in
            DecisionAnswer(memberId: members.first { $0.handle == a.by }?.id, handle: a.by, choice: a.choice,
                           text: a.text, at: BoardV1.seconds(a.at), messageId: BoardV1.number(a.post))
        }
        return Decision(options: d.options, pick: d.pick, for: d._for.compactMap(BoardV1.number), asker: d.asker,
                        status: d.status, answer: answer)
    }

    /// A thread as the apps list and open it.
    static func thread(_ t: Thread, members: [Member]) -> ForumThread? {
        guard let id = BoardV1.number(t.id), let channel = BoardV1.number(t.channel),
              let created = BoardV1.seconds(t.createdAt) else { return nil }
        let last = t.lastPost.flatMap { l in
            BoardV1.seconds(l.at).map { LastPost(author: l.author.handle, authorName: l.author.name, body: l.text, createdAt: $0) }
        }
        return ForumThread(id: id, channelId: channel, title: t.title ?? "Thread \(id)",
                           author: t.startedBy.map { member($0, members: members) }, createdAt: created, kind: "message",
                           lastPostId: nil, lastPostAt: BoardV1.seconds(t.lastPostAt) ?? created, replyCount: t.replies,
                           unread: t.unread ?? 0, mentions: t.mentions ?? 0, preview: t.preview ?? "", lastPost: last,
                           attachments: t.firstFile.flatMap { attachment($0, at: created) }.map { [$0] } ?? [],
                           attachmentCount: t.fileCount ?? 0,
                           sync: t.sync.map { SyncRef(id: 0, path: $0.path, paused: $0.paused) })
    }

    /// A thread and its posts, as the thread screen shows them.
    static func detail(_ t: Thread, posts: [BoardV1.Post], members: [Member]) -> ThreadDetail? {
        guard let thread = thread(t, members: members) else { return nil }
        return ThreadDetail(thread: thread, posts: posts.compactMap { message($0, members: members, thread: t) })
    }

    /// Anything Codable (a chart spec) as the apps' JSONValue.
    private static func json<T: Encodable>(_ value: T) -> JSONValue? {
        guard let data = try? JSONEncoder().encode(value) else { return nil }
        return try? JSONDecoder().decode(JSONValue.self, from: data)
    }
}
