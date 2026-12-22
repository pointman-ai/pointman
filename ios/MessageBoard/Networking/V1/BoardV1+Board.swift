import Foundation
import OpenAPIRuntime

// The board on API v1: channels, groups, threads, posts, what's waiting on you, runs, jobs, secrets,
// machines, files and notes, auto-sync, people and you. Each call gives core's own shapes; API.swift turns them into the
// apps' models through V1Models. Ids are /v1's (`ch_868`, `grp_3`, `post_1803`). Shared with the Mac.
// The conversation's calls are typed (TYPES-11): protobuf's JSON through `client`, given back as the apps' own models.

extension BoardV1 {

    // MARK: channels (MB-822, docs/dev/flatter-board.md)

    /// Your channels and DMs (those you're in), every page: the sidebar wants them all. `group`: one of your groups' only
    /// (`grp_3`), in your order. `archived`: only the archived ones (true), only the open ones (false), or both (nil).
    func channels(in ws: String, group: String? = nil, archived: Bool? = nil) async throws -> [Channel] {
        try await Self.everyPage { after in
            switch try await client.listChannels(path: .init(workspace_id: ws),
                                                 query: .init(after: after, limit: Self.most, group: group, archived: archived)) {
            case .ok(let ok):
                let page = try ok.body.json, linked = Linked(page.linked)
                return ((page.channels ?? []).compactMap { V1Models.channel($0, linked: linked) }, page.page?.next)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
    }

    /// The workspace's channels you're not in, newest first, with `query`'s words in their name or topic when given: a
    /// page at a time (`after`: the last page's `next`).
    func browse(_ query: String?, in ws: String, after: String? = nil, limit: Int = 50) async throws -> (items: [Channel], next: String?) {
        let body = Components.Schemas.BrowseChannelsRequest(page: .init(after: after, limit: Int32(limit)), query: query)
        switch try await client.browseChannels(path: .init(workspace_id: ws), body: .json(body)) {
        case .ok(let ok):
            let page = try ok.body.json, linked = Linked(page.linked)
            return ((page.channels ?? []).compactMap { V1Models.channel($0, linked: linked) }, page.page?.next)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// One channel, with your unread and where you've read it to.
    func channel(_ ch: String, in ws: String) async throws -> Channel {
        let got = try await typedChannel(ch, in: ws, posts: nil, pins: false)
        return try Self.channel(got.channel, got.linked)
    }

    /// Makes a channel, with its first post when there's something to say: you're in it. `key` makes a retry safe: core
    /// answers it once.
    func newChannel(_ name: String, topic: String? = nil, item: String? = nil, text: String = "", files: [String] = [], in ws: String,
                    key: String = UUID().uuidString) async throws -> Channel {
        let blocks = Self.blocks(text: text, files: files)
        let body = Components.Schemas.CreateChannelRequest(blocks: blocks.isEmpty ? nil : blocks, item: item.map { .init($0) }, name: name,
                                                           requestId: key, topic: topic)
        switch try await client.createChannel(path: .init(workspace_id: ws), body: .json(body)) {
        case .created(let created): return try Self.channel(created.body.json.channel, created.body.json.linked)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Renames a channel for everyone (its maker, or the workspace's owners and admins).
    func renameChannel(_ ch: String, in ws: String, to name: String) async throws -> Channel {
        let body = Components.Schemas.UpdateChannelRequest(channel: .init(ch), name: name, updateMask: "name")
        switch try await client.updateChannel(path: .init(workspace_id: ws, channel_id: ch), body: .json(body)) {
        case .ok(let ok): return try Self.channel(ok.body.json.channel, ok.body.json.linked)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Archives a channel (MB-638): readable, but core takes nothing more in it until it's restored. A person's.
    func archiveChannel(_ ch: String, in ws: String) async throws -> Channel {
        switch try await client.archiveChannel(path: .init(workspace_id: ws, channel_id: ch), body: .json(.init(channel: .init(ch)))) {
        case .ok(let ok): return try Self.channel(ok.body.json.channel, ok.body.json.linked)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Brings an archived channel back, open for posts again.
    func restoreChannel(_ ch: String, in ws: String) async throws -> Channel {
        switch try await client.restoreChannel(path: .init(workspace_id: ws, channel_id: ch), body: .json(.init(channel: .init(ch)))) {
        case .ok(let ok): return try Self.channel(ok.body.json.channel, ok.body.json.linked)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// You're in it from now: it's in your sidebar.
    func joinChannel(_ ch: String, in ws: String) async throws -> Channel {
        switch try await client.joinChannel(path: .init(workspace_id: ws, channel_id: ch), body: .json(.init(channel: .init(ch)))) {
        case .ok(let ok): return try Self.channel(ok.body.json.channel, ok.body.json.linked)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// You're out of it until you post in it or join it again. A DM can't be left.
    func leaveChannel(_ ch: String, in ws: String) async throws {
        switch try await client.leaveChannel(path: .init(workspace_id: ws, channel_id: ch), body: .json(.init(channel: .init(ch)))) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Who's in a channel, every page.
    func channelMembers(_ ch: String, in ws: String) async throws -> [Member] {
        try await Self.everyPage { after in
            switch try await client.listChannelMembers(path: .init(workspace_id: ws, channel_id: ch), query: .init(after: after, limit: Self.most)) {
            case .ok(let ok):
                let page = try ok.body.json, linked = Linked(page.linked)
                return ((page.members ?? []).compactMap { linked.member($0.member).map(V1Models.member) }, page.page?.next)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
    }

    /// The DM with these people, made the first time: one per set of people.
    func openDM(with handles: [String], in ws: String) async throws -> Channel {
        let body = Components.Schemas.OpenDmRequest(members: handles.map { .init($0) })
        switch try await client.openDm(path: .init(workspace_id: ws), body: .json(body)) {
        case .ok(let ok): return try Self.channel(ok.body.json.channel, ok.body.json.linked)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    private static func channel(_ c: Components.Schemas.Channel?, _ linked: Components.Schemas.Linked?) throws -> Channel {
        guard let c, let channel = V1Models.channel(c, linked: Linked(linked)) else { throw unread("channel") }
        return channel
    }

    // MARK: your groups (people only)

    /// Your groups, in your order.
    func groups(in ws: String) async throws -> [ChannelGroup] {
        switch try await client.listGroups(path: .init(workspace_id: ws)) {
        case .ok(let ok): return (try ok.body.json.groups ?? []).compactMap(V1Models.group)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func newGroup(_ name: String, in ws: String) async throws -> ChannelGroup {
        switch try await client.createGroup(path: .init(workspace_id: ws), body: .json(.init(name: name))) {
        case .created(let made): return try made.body.json.group.flatMap(V1Models.group).orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A group's name, whether it's folded, or its place: only what's given. `after`: the group it goes after, or nil
    /// inside (`.some(nil)`) to be first.
    func editGroup(_ group: String, in ws: String, name: String? = nil, folded: Bool? = nil, after: String?? = nil) async throws -> ChannelGroup {
        let mask = [name.map { _ in "name" }, folded.map { _ in "folded" }, after.map { _ in "after" }].compactMap { $0 }
        let body = Components.Schemas.UpdateGroupRequest(after: (after ?? nil).map { .init($0) }, folded: folded, group: .init(group), name: name,
                                                         updateMask: mask.joined(separator: ","))
        switch try await client.updateGroup(path: .init(workspace_id: ws, group_id: group), body: .json(body)) {
        case .ok(let ok): return try ok.body.json.group.flatMap(V1Models.group).orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Takes a group away: its channels are left in none.
    func deleteGroup(_ group: String, in ws: String) async throws {
        switch try await client.deleteGroup(path: .init(workspace_id: ws, group_id: group)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Puts a channel in one of your groups (nil: in none), after another channel there (nil: first). The group it's in now.
    func moveChannel(_ ch: String, to group: String?, after: String? = nil, in ws: String) async throws -> ChannelGroup? {
        let body = Components.Schemas.MoveChannelRequest(after: after.map { .init($0) }, channel: .init(ch), group: group.map { .init($0) })
        switch try await client.moveChannel(path: .init(workspace_id: ws, channel_id: ch), body: .json(body)) {
        case .ok(let ok): return try ok.body.json.group.flatMap(V1Models.group)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: reading

    /// Your unread posts that @mention you in a channel and its threads, oldest first: the ones its `mentions`
    /// counts (MB-611), a page at a time.
    func mentions(in ch: String, ws: String, after: String? = nil,
                  limit: Int = 200) async throws -> (items: [Components.Schemas.UnreadMention], next: String?) {
        switch try await client.listUnreadMentions(path: .init(workspace_id: ws, channel_id: ch),
                                                   query: .init(after: after, limit: Int32(limit))) {
        case .ok(let ok):
            let page = try ok.body.json
            return (page.unreadMentions ?? [], page.page?.next)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Marks a channel read up to a post, or all of it.
    func readChannel(_ ch: String, in ws: String, through post: String? = nil) async throws {
        let body = Components.Schemas.UpdateChannelReadStateRequest(channel: .init(ch), readThrough: post.map { .init($0) })
        switch try await client.updateChannelReadState(path: .init(workspace_id: ws, channel_id: ch), body: .json(body)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Marks a thread (its first post) read up to a reply, or all of it.
    func readThread(_ root: String, in ws: String, through reply: String? = nil) async throws {
        let body = Components.Schemas.UpdateThreadReadStateRequest(post: .init(root), through: reply.map { .init($0) })
        switch try await client.updateThreadReadState(path: .init(workspace_id: ws, post_id: root), body: .json(body)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A post's blocks as the apps write one: its words as a text block, then its files as a Files block.
    static func blocks(text: String, files: [String]) -> [Components.Schemas.Block] {
        var blocks: [Components.Schemas.Block] = []
        if !text.isEmpty { blocks.append(.init(text: .init(markdown: text))) }
        if !files.isEmpty { blocks.append(.init(files: .init(files: files.map { .init(file: .init($0)) }))) }
        return blocks
    }

    /// An answer core gave that the apps couldn't read as one of theirs (its ids aren't ones they follow).
    static func unread(_ what: String) -> Failure {
        Failure(status: 502, code: "bad_answer", message: "Core's answer had no \(what) this app can show.")
    }

    // MARK: posts

    /// A post in a channel, with files by id. `key` makes a retry safe: core answers it once. `answer`: the post it
    /// answers and the thread it goes in (docs/dev/replies.md); none, a plain post in the channel.
    func post(in ch: String, ws: String, text: String, files: [String], answer: PostAnswer? = nil,
              key: String = UUID().uuidString) async throws -> Message {
        let thread = answer?.inThread
        let body = Components.Schemas.CreatePostRequest(alsoInChannel: answer?.alsoInChannel == true ? true : nil,
                                                        blocks: Self.blocks(text: text, files: files),
                                                        channel: thread == nil ? .init(ch) : nil, inThread: thread.map { .init($0) },
                                                        replyTo: answer?.replyTo.map { .init($0) }, requestId: key)
        switch try await client.createPost(path: .init(workspace_id: ws), body: .json(body)) {
        case .created(let created): return try Self.message(created.body.json.post, nil, created.body.json.linked)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A page of a channel's posts (its own, and replies shown in it): oldest first after `after`; or (`newest`) newest
    /// first, before `after`.
    func posts(_ ch: String, in ws: String, after: String?, newest: Bool = false, limit: Int = 200) async throws -> (items: [Message], next: String?) {
        let query = Operations.ListPosts.Input.Query(channel: ch, after: after, limit: Int32(limit), order: newest ? "ORDER_NEWEST" : nil)
        switch try await client.listPosts(path: .init(workspace_id: ws), query: query) {
        case .ok(let ok):
            let page = try ok.body.json
            return (V1Models.messages(page.posts ?? [], activity: page.activity, linked: Linked(page.linked)), page.page?.next)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A thread's posts: its first, then its replies in time order, a page at a time.
    func threadPosts(_ root: String, in ws: String, after: String? = nil, limit: Int = 200) async throws -> (items: [Message], next: String?) {
        switch try await client.listPosts(path: .init(workspace_id: ws), query: .init(inThread: root, after: after, limit: Int32(limit))) {
        case .ok(let ok):
            let page = try ok.body.json
            return (V1Models.messages(page.posts ?? [], activity: page.activity, linked: Linked(page.linked)), page.page?.next)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A post's thread: its replies' count, who replied, your unread and your follow; nil before its first reply.
    func thread(_ root: String, in ws: String) async throws -> ThreadInfo? {
        switch try await client.getThread(path: .init(workspace_id: ws, post_id: root)) {
        case .ok(let ok):
            let got = try ok.body.json
            return got.thread.flatMap { V1Models.thread($0, linked: Linked(got.linked)) }
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Follow a post's thread, or stop (`on: false`).
    func follow(_ post: String, in ws: String, on: Bool) async throws {
        if on {
            switch try await client.createFollow(path: .init(workspace_id: ws), body: .json(.init(post: .init(post)))) {
            case .created: return
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
        switch try await client.deleteFollow(path: .init(workspace_id: ws, post_id: post)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The threads you follow: unread first, then the rest (`unread`: only those with unread replies).
    func follows(in ws: String, unread: Bool = false) async throws -> [ThreadFollow] {
        switch try await client.listFollows(path: .init(workspace_id: ws), query: .init(unread: unread ? true : nil)) {
        case .ok(let ok):
            let got = try ok.body.json
            let linked = Linked(got.linked)
            return (got.follows ?? []).compactMap { V1Models.follow($0, linked: linked) }
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// An extension's button on its post (MB-276): runs its command as you; the post comes back running.
    func tapAction(_ post: String, n: Int, in ws: String) async throws -> Message {
        let body = Components.Schemas.TapActionRequest(action: Int32(n), post: .init(post))
        switch try await client.tapAction(path: .init(workspace_id: ws, post_id: post, action: "\(n)"), body: .json(body)) {
        case .ok(let ok): return try Self.message(ok.body.json.post, nil, ok.body.json.linked)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A post's words changed: its first text block replaced (or put first), its other blocks kept as they are.
    func edit(_ post: String, in ws: String, text: String) async throws -> Message {
        let got: Components.Schemas.GetPostResponse
        switch try await client.getPost(path: .init(workspace_id: ws, post_id: post)) {
        case .ok(let ok): got = try ok.body.json
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
        var blocks = got.post?.blocks ?? []
        if let i = blocks.firstIndex(where: { $0.text != nil && $0.text?.heading == nil }), i == 0 {
            blocks[0].text?.markdown = text
        } else {
            blocks.insert(.init(text: .init(markdown: text)), at: 0)
        }
        switch try await client.updatePost(path: .init(workspace_id: ws, post_id: post), body: .json(.init(blocks: blocks, post: .init(post)))) {
        case .ok(let ok): return try Self.message(ok.body.json.post, got.activity, ok.body.json.linked)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A post given a task it's about (MB-536), `own` making it the post's own task: the post, with its tasks.
    func linkPost(_ post: String, to task: String, own: Bool? = nil, in ws: String) async throws -> Message {
        let body = Components.Schemas.LinkPostRequest(own: own, post: .init(id: post), task: .init(name: task))
        switch try await client.linkPost(path: .init(workspace_id: ws, post_id: post), body: .json(body)) {
        case .ok(let ok):
            let got = try ok.body.json
            return try Self.message(got.post, nil, got.linked)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A task taken off a post it was given: the post, with its tasks. A task its words name is a 409 (edit the post instead).
    func unlinkPost(_ post: String, from task: String, in ws: String) async throws -> Message {
        let body = Components.Schemas.UnlinkPostRequest(post: .init(id: post), task: .init(name: task))
        switch try await client.unlinkPost(path: .init(workspace_id: ws, post_id: post), body: .json(body)) {
        case .ok(let ok):
            let got = try ok.body.json
            return try Self.message(got.post, nil, got.linked)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The tasks a post most likely belongs to, best first, each with core's reason (MB-536).
    func suggestTasks(_ post: String, limit: Int? = nil, in ws: String) async throws -> [TaskSuggestion] {
        let body = Components.Schemas.SuggestTasksRequest(limit: limit.map(Int32.init), post: .init(id: post))
        switch try await client.suggestTasks(path: .init(workspace_id: ws), body: .json(body)) {
        case .ok(let ok):
            let got = try ok.body.json
            let linked = Linked(got.linked)
            return (got.suggestions ?? []).compactMap { s in
                linked.task(s.task).map { TaskSuggestion(task: V1Models.task($0), score: s.score ?? 0, why: s.why ?? "") }
            }
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func delete(_ post: String, in ws: String) async throws {
        switch try await client.deletePost(path: .init(workspace_id: ws, post_id: post)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Your reaction on a post, on or off.
    func react(_ post: String, in ws: String, emoji: String, on: Bool) async throws {
        if on {
            switch try await client.createReaction(path: .init(workspace_id: ws, post_id: post), body: .json(.init(emoji: emoji, post: .init(post)))) {
            case .created: return
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
        switch try await client.deleteReaction(path: .init(workspace_id: ws, post_id: post, emoji: emoji)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Answers a decision with an option (from 1), or in your own words: your reply, and the decision now.
    func answer(_ post: String, in ws: String, choice: Int?, text: String?) async throws -> AnswerResult {
        let body = Components.Schemas.AnswerDecisionRequest(choice: choice.map(Int32.init), decision: .init(post), text: text)
        switch try await client.answerDecision(path: .init(workspace_id: ws, decision_id: post), body: .json(body)) {
        case .ok(let ok):
            let got = try ok.body.json
            let linked = Linked(got.linked)
            return AnswerResult(reply: try Self.message(got.reply, nil, got.linked), decision: got.ask.flatMap { V1Models.decision($0, linked: linked) })
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Marks a decision as already made in the conversation (no reply is posted): the option it
    /// came to (from 1), or what was decided in words. The decision as it is now.
    func settle(_ post: String, in ws: String, choice: Int?, text: String?) async throws -> Decision {
        let body = Components.Schemas.SettleDecisionRequest(choice: choice.map(Int32.init), decision: .init(post), text: text)
        switch try await client.settleDecision(path: .init(workspace_id: ws, decision_id: post), body: .json(body)) {
        case .ok(let ok):
            let got = try ok.body.json
            guard let decision = got.ask.flatMap({ V1Models.decision($0, linked: Linked(got.linked)) }) else { throw Self.unread("decision") }
            return decision
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A post as the apps draw it, from a typed answer.
    static func message(_ p: Components.Schemas.Post?, _ activity: Components.Schemas.PostActivity?,
                        _ linked: Components.Schemas.Linked?) throws -> Message {
        guard let p, let m = V1Models.message(p, activity: activity, linked: Linked(linked)) else { throw unread("post") }
        return m
    }

    // MARK: what's for you

    /// Mentions, DMs and replies in your threads, newest first, and how many are unread.
    func inbox(in ws: String, after: String? = nil, limit: Int = 100) async throws -> (page: InboxPage, next: String?) {
        switch try await client.listInbox(path: .init(workspace_id: ws), query: .init(after: after, limit: Int32(limit))) {
        case .ok(let ok):
            let got = try ok.body.json
            return (V1Models.inbox(got), got.page?.next)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Decisions for you and agents' questions you haven't answered, newest first.
    func needsYou(in ws: String) async throws -> [NeedsYouItem] {
        switch try await client.listNeedsYou(path: .init(workspace_id: ws)) {
        case .ok(let ok):
            let got = try ok.body.json
            let linked = Linked(got.linked)
            let around = V1Models.activities(got.activity)
            return (got.items ?? []).compactMap { V1Models.needsYou($0, linked: linked, activity: around) }
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// What's been asked of you (MB-849), oldest first: agents' questions and requests that @mention you, and posts that
    /// name you, that you haven't answered in their channel or cleared.
    func asked(in ws: String) async throws -> [NeedsYouItem] {
        switch try await client.listAsked(path: .init(workspace_id: ws)) {
        case .ok(let ok):
            let got = try ok.body.json
            let linked = Linked(got.linked)
            let around = V1Models.activities(got.activity)
            return (got.items ?? []).compactMap { V1Models.asked($0, linked: linked, activity: around) }
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Takes a post off Needs you: you dealt with it (`complete`), or took it off without acting (`dismissed`). Core
    /// keeps which (MB-616).
    func done(_ post: String, reason: NeedsAct? = nil, in ws: String) async throws {
        let body = Components.Schemas.ClearNeedsYouRequest(post: .init(post), reason: reason == .dismissed ? "REASON_DISMISSED" : "REASON_COMPLETE")
        switch try await client.clearNeedsYou(path: .init(workspace_id: ws), body: .json(body)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The records waiting on you, newest first: blocked and error ones, and done ones you haven't seen at their
    /// version (docs/dev/needs-you.md).
    func needsRecords(in ws: String) async throws -> [NeedRecord] {
        switch try await client.listNeedRecords(path: .init(workspace_id: ws)) {
        case .ok(let ok):
            let got = try ok.body.json
            let linked = Linked(got.linked)
            return (got.needRecords ?? []).compactMap { V1Models.needRecord($0, linked: linked) }
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// You've seen this version of a record: a done one leaves your Needs you until it changes.
    func recordSeen(_ id: String, version: Int, in ws: String) async throws {
        let body = Components.Schemas.AcknowledgeNeedRecordRequest(record: .init(id), version: "\(version)")
        switch try await client.acknowledgeNeedRecord(path: .init(workspace_id: ws), body: .json(body)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Takes a record off your Needs you without acting, whatever its state: hidden from you until it changes past
    /// this version (MB-616).
    func recordDismiss(_ id: String, version: Int, in ws: String) async throws {
        let body = Components.Schemas.DismissNeedRecordRequest(record: .init(id), version: "\(version)")
        switch try await client.dismissNeedRecord(path: .init(workspace_id: ws), body: .json(body)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Posts, channels, files and tasks that match, best first: the workspace's, or one channel's (`ch_12`).
    func search(_ q: String, channel: String? = nil, in ws: String, limit: Int? = nil) async throws -> SearchResults {
        let body = Components.Schemas.SearchPostsRequest(channel: channel.map { .init($0) }, limit: limit.map(Int32.init), query: q)
        switch try await client.searchPosts(path: .init(workspace_id: ws), body: .json(body)) {
        case .ok(let ok): return V1Models.search(try ok.body.json)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Who'd answer a mention now, those most recently in this channel first.
    func available(in ws: String, channel: String? = nil) async throws -> [MentionCandidate] {
        try await Self.everyPage { after in
            switch try await client.listAvailable(path: .init(workspace_id: ws),
                                                  query: .init(channel: channel, after: after, limit: Self.most)) {
            case .ok(let ok):
                let got = try ok.body.json, linked = Linked(got.linked)
                return ((got.available ?? []).compactMap { V1Models.candidate($0, linked: linked) }, got.page?.next)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
    }

    // MARK: agents' runs and machines' jobs

    /// The newest runs (`limit` of them), only those going on (`active`), or a channel's.
    func runs(in ws: String, active: Bool? = nil, channel: String? = nil, limit: Int = 30) async throws -> [AgentRun] {
        let query = Operations.ListRuns.Input.Query(active: active, channel: channel, limit: Int32(limit))
        switch try await client.listRuns(path: .init(workspace_id: ws), query: query) {
        case .ok(let ok):
            let got = try ok.body.json, linked = Linked(got.linked)
            return (got.runs ?? []).compactMap { V1Models.run($0, linked: linked) }
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func stop(_ run: String, in ws: String) async throws -> AgentRun {
        switch try await client.stopRun(path: .init(workspace_id: ws, run_id: run), body: .json(.init(run: .init(run)))) {
        case .ok(let ok):
            let got = try ok.body.json
            return try got.run.flatMap { V1Models.run($0, linked: Linked(got.linked)) }.orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// What a run has been doing, oldest first: each change in its activity, with when.
    func runActivity(_ run: String, in ws: String) async throws -> [RunStep] {
        try await Self.everyPage { after in
            switch try await client.listRunActivity(path: .init(workspace_id: ws, run_id: run), query: .init(after: after, limit: Self.most)) {
            case .ok(let ok):
                let got = try ok.body.json
                let steps = (got.activity ?? []).compactMap { a -> RunStep? in
                    guard let at = BoardV1.seconds(a.at) else { return nil }
                    return RunStep(at: at, activity: a.activity ?? "", steps: a.steps.map(Int.init))
                }
                return (steps, got.page?.next)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
    }

    /// The newest jobs, `status`'s only (`queued`, `running`…; `open` is queued or running).
    func jobs(in ws: String, status: String? = nil, limit: Int = 100) async throws -> [ReviewRequest] {
        let query = Operations.ListJobs.Input.Query(open: status == "open" ? true : nil,
                                                    state: status.flatMap { $0 == "open" ? nil : BoardV1.enumValue($0, "STATE_") },
                                                    limit: Int32(limit))
        switch try await client.listJobs(path: .init(workspace_id: ws), query: query) {
        case .ok(let ok):
            let got = try ok.body.json, linked = Linked(got.linked)
            return (got.jobs ?? []).compactMap { V1Models.job($0, linked: linked) }
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A job's params as CreateJob takes them (jobs.proto's JobParams, core's typed/jobparams.py): a built-in kind's in
    /// its own member, and any other kind's (an extension's command, Resolve's renders) whole in `extension`. Of the
    /// built-in kinds the apps ask for publish, whose channel and thread (its first post) are ids, and rescan.
    static func jobParams(_ kind: String, _ params: [String: JSONValue]) throws -> Components.Schemas.JobParams {
        var fields = params, member = "extension"
        switch kind {
        case "publish":
            member = kind
            for (key, typed, prefix) in [("channel_id", "channel", "ch"), ("in_thread", "inThread", "post")] {
                if let n = fields.removeValue(forKey: key)?.int { fields[typed] = .object(["id": .string("\(prefix)_\(n)")]) }
            }
        case "rescan":
            member = kind
        default:
            break
        }
        return try decode(Components.Schemas.JobParams.self, from: JSONEncoder().encode(JSONValue.object([member: .object(fields)])))
    }

    /// Asks a machine for work (a render, a still, an extension's command). `key` makes a retry the same job.
    func newJob(_ kind: String, params: [String: JSONValue], machine: String? = nil, in ws: String,
                key: String = UUID().uuidString) async throws -> ReviewRequest {
        let job = Components.Schemas.Job(kind: kind, machine: machine.map { .init($0) }, params: try Self.jobParams(kind, params))
        switch try await client.createJob(path: .init(workspace_id: ws), body: .json(.init(job: job, requestId: key))) {
        case .created(let created):
            let got = try created.body.json
            return try got.job.flatMap { V1Models.job($0, linked: Linked(got.linked)) }.orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func cancel(_ job: String, in ws: String) async throws -> ReviewRequest {
        switch try await client.cancelJob(path: .init(workspace_id: ws, job_id: job), body: .json(.init(job: .init(job)))) {
        case .ok(let ok):
            let got = try ok.body.json
            return try got.job.flatMap { V1Models.job($0, linked: Linked(got.linked)) }.orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: secrets and machines' keys

    func secrets(in ws: String) async throws -> [VaultItem] {
        try await Self.everyPage { after in
            switch try await client.listSecrets(path: .init(workspace_id: ws), query: .init(after: after, limit: Self.most)) {
            case .ok(let ok):
                let got = try ok.body.json, linked = Linked(got.linked)
                return ((got.secrets ?? []).compactMap { V1Models.secret($0, linked: linked) }, got.page?.next)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
    }

    /// One secret with its versions and every use (never its value).
    func secret(_ name: String, in ws: String) async throws -> VaultItem {
        switch try await client.getSecret(path: .init(workspace_id: ws, secret_id: name), query: .init(logLimit: 200)) {
        case .ok(let ok):
            let got = try ok.body.json
            return try got.secret.flatMap { V1Models.secret($0, linked: Linked(got.linked)) }.orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Revokes a secret everywhere; gives the machines it was saved on.
    func revoke(_ name: String, in ws: String) async throws -> [String] {
        switch try await client.revokeSecret(path: .init(workspace_id: ws, secret_id: name), body: .json(.init(secret: .init(name)))) {
        case .ok(let ok): return try ok.body.json.saved ?? []
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func removeAccess(to name: String, from handle: String, in ws: String) async throws -> VaultItem {
        let body = Components.Schemas.UpdateSecretRequest(accessRemove: [.init(handle)], secret: .init(name))
        switch try await client.updateSecret(path: .init(workspace_id: ws, secret_id: name), body: .json(body)) {
        case .ok(let ok):
            let got = try ok.body.json
            return try got.secret.flatMap { V1Models.secret($0, linked: Linked(got.linked)) }.orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func machineKeys(in ws: String) async throws -> [MachineKey] {
        try await Self.everyPage { after in
            switch try await client.listMachines(path: .init(workspace_id: ws), query: .init(after: after, limit: Self.most)) {
            case .ok(let ok):
                let got = try ok.body.json, linked = Linked(got.linked)
                return ((got.machines ?? []).compactMap { V1Models.machineKey($0, linked: linked) }, got.page?.next)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
    }

    /// Approves a machine's key, by the fingerprint the person compared.
    func approve(_ machine: String, fingerprint: String, in ws: String) async throws -> MachineKey {
        let body = Components.Schemas.ApproveMachineRequest(fingerprint: fingerprint, machine: .init(machine))
        switch try await client.approveMachine(path: .init(workspace_id: ws, machine_id: machine), body: .json(body)) {
        case .ok(let ok):
            let got = try ok.body.json
            return try got.machine.flatMap { V1Models.machineKey($0, linked: Linked(got.linked)) }.orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func reject(_ machine: String, in ws: String) async throws {
        switch try await client.rejectMachine(path: .init(workspace_id: ws, machine_id: machine), body: .json(.init(machine: .init(machine)))) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: files and notes

    /// A file with every version and each version's renditions; who published each, in `linked`.
    func file(_ id: String, in ws: String) async throws -> (file: Components.Schemas.File, linked: Linked) {
        switch try await client.getFile(path: .init(workspace_id: ws, file_id: id)) {
        case .ok(let ok):
            let got = try ok.body.json
            return (got.file ?? .init(), Linked(got.linked))
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A file from bytes already uploaded: one rendition per uploaded file (the image, its thumb…). `key` makes a retry
    /// safe: core makes it once.
    func newFile(_ name: String, kind: String, renditions: [Components.Schemas.NewRendition], in ws: String,
                 key: String = UUID().uuidString) async throws -> Components.Schemas.File {
        let body = Components.Schemas.CreateFileRequest(kind: BoardV1.enumValue(kind, "FILE_KIND_"), name: name, renditions: renditions,
                                                        requestId: key)
        switch try await client.createFile(path: .init(workspace_id: ws), body: .json(body)) {
        case .created(let created): return try created.body.json.file ?? .init()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A file's notes, every page, their authors in `linked`.
    func notes(on file: String, in ws: String) async throws -> (notes: [Components.Schemas.Note], linked: Linked) {
        var linked: [Components.Schemas.Linked] = []
        let notes = try await every { (after: String?) -> ([Components.Schemas.Note], String?) in
            switch try await client.listNotes(path: .init(workspace_id: ws), query: .init(file: file, after: after, limit: 500)) {
            case .ok(let ok):
                let page = try ok.body.json
                if let l = page.linked { linked.append(l) }
                return (page.notes ?? [], page.page?.next)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
        return (notes, Linked(merging: linked))
    }

    /// A note on a file (at a time, a place, on a version), its author in `linked`.
    func newNote(on file: String, in ws: String, text: String, timecode: Double?, version: String?, x: Double?,
                 y: Double?) async throws -> (note: Components.Schemas.Note, linked: Linked) {
        let body = Components.Schemas.CreateNoteRequest(file: .init(file), text: text, timecode: timecode.map { BoardV1.duration($0) },
                                                        version: version.map { .init($0) }, x: x, y: y)
        switch try await client.createNote(path: .init(workspace_id: ws), body: .json(body)) {
        case .created(let created):
            let got = try created.body.json
            return (got.note ?? .init(), Linked(got.linked))
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A note's words or whether it's resolved: only what's given.
    func editNote(_ note: String, in ws: String, text: String?, resolved: Bool?) async throws -> (note: Components.Schemas.Note, linked: Linked) {
        let body = Components.Schemas.UpdateNoteRequest(note: .init(note), resolved: resolved, text: text)
        switch try await client.updateNote(path: .init(workspace_id: ws, note_id: note), body: .json(body)) {
        case .ok(let ok):
            let got = try ok.body.json
            return (got.note ?? .init(), Linked(got.linked))
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func deleteNote(_ note: String, in ws: String) async throws {
        switch try await client.deleteNote(path: .init(workspace_id: ws, note_id: note)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The posts a file is on that you can see, newest first, each with its channel's title.
    func filePosts(_ file: String, in ws: String) async throws -> [Message] {
        try await Self.everyPage { after in
            switch try await client.listFilePosts(path: .init(workspace_id: ws, file_id: file), query: .init(after: after, limit: Self.most)) {
            case .ok(let ok):
                let page = try ok.body.json, found = page.filePosts ?? []
                // each post's channel as the page gives it, beside what it links
                let linked = Linked(merging: [page.linked ?? .init(), .init(channels: found.compactMap(\.channel))])
                let posts = found.compactMap { f -> Message? in
                    guard var m = f.post.flatMap({ V1Models.message($0, activity: nil, linked: linked) }) else { return nil }
                    m.channelTitle = V1Models.brief(f.post?.channel, linked: linked)?.title
                    return m
                }
                return (posts, page.page?.next)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
    }

    /// Deletes a file, its versions and notes, and its place in posts (its uploader, owners, admins).
    func deleteFile(_ file: String, in ws: String) async throws {
        switch try await client.deleteFile(path: .init(workspace_id: ws, file_id: file)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: auto-sync and a machine's folders

    /// A folder of the machine's watched tree (from the file list its node last sent): folders first.
    func folder(_ path: String, in ws: String) async throws -> Components.Schemas.Folder {
        switch try await client.getFolder(path: .init(workspace_id: ws), query: .init(path: path)) {
        case .ok(let ok): return try ok.body.json.folder ?? .init()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// What's synced, into channels you can see (every page), their channels and who made them in `linked`.
    func syncs(in ws: String) async throws -> (syncs: [Components.Schemas.Sync], linked: Linked) {
        var linked: [Components.Schemas.Linked] = []
        let syncs = try await every { (after: String?) -> ([Components.Schemas.Sync], String?) in
            switch try await client.listSyncs(path: .init(workspace_id: ws), query: .init(after: after, limit: 500)) {
            case .ok(let ok):
                let page = try ok.body.json
                if let l = page.linked { linked.append(l) }
                return (page.syncs ?? [], page.page?.next)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
        return (syncs, Linked(merging: linked))
    }

    /// Publishes a folder or file into a channel (`ch_7`) whenever it changes, or into a thread there (`post_9`, its first).
    func newSync(path: String, channel: String, inThread: String? = nil, includeExisting: Bool,
                 in ws: String) async throws -> (sync: Components.Schemas.Sync, linked: Linked) {
        let body = Components.Schemas.CreateSyncRequest(channel: .init(channel), inThread: inThread.map { .init($0) },
                                                        includeExisting: includeExisting, path: path)
        switch try await client.createSync(path: .init(workspace_id: ws), body: .json(body)) {
        case .created(let created):
            let got = try created.body.json
            return (got.sync ?? .init(), Linked(got.linked))
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Stops syncing (what it published stays).
    func deleteSync(_ sync: String, in ws: String) async throws {
        switch try await client.deleteSync(path: .init(workspace_id: ws, sync_id: sync)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: people, posts, reading

    /// People and agents in the workspace, people first: role, picture, description, here now or not.
    func members(in ws: String) async throws -> (members: [Components.Schemas.Member], linked: Linked) {
        var out: [Components.Schemas.Member] = [], linked: [Components.Schemas.Linked] = [], after: String?
        repeat {
            switch try await client.listMembers(path: .init(workspace_id: ws), query: .init(after: after, limit: 200)) {
            case .ok(let ok):
                let page = try ok.body.json
                out += page.members ?? []
                if let l = page.linked { linked.append(l) }
                after = page.page?.next
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        } while after != nil && out.count < 5000
        return (out, Linked(merging: linked))
    }

    /// Someone's profile and their posts you can see, newest first, a page at a time.
    func profile(_ handle: String, in ws: String, after: String? = nil, limit: Int = 30) async throws -> MemberProfile {
        switch try await client.getProfile(path: .init(workspace_id: ws, member_id: handle), query: .init(after: after, limit: Int32(limit))) {
        case .ok(let ok): return try V1Models.profile(ok.body.json).orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// One post, with its channel's title.
    func post(_ post: String, in ws: String) async throws -> Message {
        switch try await client.getPost(path: .init(workspace_id: ws, post_id: post)) {
        case .ok(let ok):
            let got = try ok.body.json
            var m = try Self.message(got.post, got.activity, got.linked)
            m.channelTitle = V1Models.brief(got.post?.channel, linked: Linked(got.linked))?.title
            return m
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// You've seen your inbox up to this post; gives how many are unread now.
    func inboxSeen(through post: String, in ws: String) async throws -> Int {
        switch try await client.updateInboxReadState(path: .init(workspace_id: ws), body: .json(.init(through: .init(post)))) {
        case .ok(let ok): return Int(try ok.body.json.readState?.unread ?? 0)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The workspace's agents (not their sessions) and their settings: whether a node wakes each.
    func agents(in ws: String) async throws -> [Agent] {
        try await Self.everyPage { after in
            switch try await client.listAgents(path: .init(workspace_id: ws), query: .init(after: after, limit: Self.most)) {
            case .ok(let ok):
                let got = try ok.body.json, linked = Linked(got.linked)
                return ((got.agents ?? []).compactMap { Agent($0, linked: linked) }, got.page?.next)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
    }

    /// What typing "/" in a composer offers: each command and its arguments' choices now.
    func commands(in ws: String) async throws -> [BoardCommand] {
        switch try await client.listCommands(path: .init(workspace_id: ws)) {
        case .ok(let ok): return (try ok.body.json.commands ?? []).compactMap(V1Models.command)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A private command (`private` in the "/" menu: /member, /token, /secrets…), run as you and never posted:
    /// its answer, in markdown, for you only (it can hold a new token or a pairing link). `channel`: the one it's
    /// typed in (and `inThread`, its thread there by its first post), where one that acts there (/secrets allow) posts its note.
    func runCommand(_ text: String, channel: Int? = nil, inThread: Int? = nil, in ws: String) async throws -> String {
        let (command, args) = Self.command(text)
        let body = Components.Schemas.RunCommandRequest(args: args.isEmpty ? nil : args, channel: channel.map { .init($0) }, command: command,
                                                        inThread: inThread.map { .init($0) })
        switch try await client.runCommand(path: .init(workspace_id: ws, command: command), body: .json(body)) {
        case .ok(let ok): return try ok.body.json.reply ?? ""
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// An extension's form verb typed in a channel or thread (`/gdrive add aurelio`, MB-1190): core posts its card there at
    /// once, in progress, and answers it; the form passes it on (`post`) when it starts the sign-in or stores the key, and
    /// core moves the card from then on. A core from before it refuses the verb (`Open /gdrive add in the app…`): nil.
    func runFormCommand(_ text: String, channel: Int, inThread: Int? = nil, in ws: String) async throws -> Int? {
        let (command, args) = Self.command(text)
        let body = Components.Schemas.RunCommandRequest(args: args.isEmpty ? nil : args, channel: .init(channel), command: command,
                                                        inThread: inThread.map { .init($0) })
        switch try await client.runCommand(path: .init(workspace_id: ws, command: command), body: .json(body)) {
        case .ok(let ok):
            guard let post = try ok.body.json.post?.number else { return nil }
            return post
        case .undocumented(let status, let payload):
            let failure = await Failure(status, payload)
            if Self.formRefused(failure.message) { return nil }
            throw failure
        }
    }

    /// Core's words before MB-1190 for a form verb run as a command: the app opens the form without a card.
    static func formRefused(_ words: String) -> Bool {
        words.contains("in the app to fill in")
    }

    /// Stops a command you ran, by its card (MB-1190): a form's is Cancelled and its sign-in stopped; one still running
    /// has its job cancelled. One that's ended already is left as it is.
    func cancelCommand(post: Int, in ws: String) async throws {
        let body = Components.Schemas.CancelCommandRequest(post: .init(post))
        switch try await client.cancelCommand(path: .init(workspace_id: ws), body: .json(body)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// "/secrets allow GH_TOKEN @scene" as its command and the rest: ("secrets", "allow GH_TOKEN @scene").
    static func command(_ text: String) -> (command: String, args: String) {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let words = (t.hasPrefix("/") ? t.dropFirst() : t[...]).split(separator: " ", maxSplits: 1, omittingEmptySubsequences: true)
        return (words.first.map(String.init) ?? "", words.count > 1 ? words[1].trimmingCharacters(in: .whitespaces) : "")
    }

    // MARK: core and integrations

    /// Core's version, where it keeps files and its database, and this workspace's counts.
    func status(in ws: String) async throws -> Components.Schemas.WorkspaceStatus {
        switch try await client.getWorkspaceStatus(path: .init(workspace_id: ws)) {
        case .ok(let ok): return try ok.body.json.workspaceStatus.orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The workspace as core has it now (GetWorkspace): your role in it, and how many days it keeps its agents' runs'
    /// words (`traceDays`, 0 for good: MB-680).
    func workspaceSettings(_ ws: String) async throws -> Components.Schemas.Workspace {
        switch try await client.getWorkspace(path: .init(workspace_id: ws)) {
        case .ok(let ok): return try ok.body.json.workspace.orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Keeps the workspace's agents' runs' words for `days` (0: for good), its owners' and admins' to change
    /// (UpdateWorkspace, MB-680). Core changes only what's given, so 0 goes as itself.
    func setTraceDays(_ days: Int, in ws: String) async throws -> Components.Schemas.Workspace {
        let body = Components.Schemas.UpdateWorkspaceRequest(changes: .init(traceDays: Int32(days)))
        switch try await client.updateWorkspace(path: .init(workspace_id: ws), body: .json(body)) {
        case .ok(let ok): return try ok.body.json.workspace.orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Starts an extension's own sign-in (MB-237): GitHub's App, or an MCP server's, yours, once for every node it's
    /// on (thread 10562 [10785]) unless `nodes` names some, and a form's (`form`, its item `label`): core seals the
    /// token to each, and to a node that joins later. Core waits up to 20 s for the link, so call it on
    /// `BoardV1.following(_:)`. `start`: the https page a form's Sign in yourself opens at (EXT-156).
    /// `post`: the card of the command that opened the form (MB-1190), which core moves as the sign-in goes.
    func signIn(_ ext: String, nodes: [String]? = nil, form: String? = nil, label: String? = nil, start: String? = nil,
                post: Int? = nil, in ws: String) async throws -> ExtensionSignIn.State {
        let body = Components.Schemas.CreateSignInRequest(_extension: .init(ext), form: form, label: label, nodes: nodes?.map { .init($0) },
                                                          post: post.map { .init($0) }, start: start)
        switch try await client.createSignIn(path: .init(workspace_id: ws), body: .json(body)) {
        case .created(let made): return try ExtensionSignIn.State(made.body.json.signIn).orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A sign-in as it is now.
    func signInState(_ id: String, in ws: String) async throws -> ExtensionSignIn.State {
        switch try await client.getSignIn(path: .init(workspace_id: ws, signIn_id: id)) {
        case .ok(let ok): return try ExtensionSignIn.State(ok.body.json.signIn).orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The code the sign-in's page showed, for the node to finish with.
    func answerSignIn(_ id: String, code: String, in ws: String) async throws -> ExtensionSignIn.State {
        let body = Components.Schemas.AnswerSignInRequest(code: code, signIn: .init(id))
        switch try await client.answerSignIn(path: .init(workspace_id: ws, signIn_id: id), body: .json(body)) {
        case .ok(let ok): return try ExtensionSignIn.State(ok.body.json.signIn).orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Finishes a sign-in that came back by redirect (MB-820): the one-time token core's callback page gave this device.
    /// Core finishes it only for the sign-in's own person, and answers once its node is done (or after about 25 s).
    func finishSignIn(token: String, in ws: String) async throws -> ExtensionSignIn.State {
        let body = Components.Schemas.FinishSignInRequest(token: token)
        switch try await client.finishSignIn(path: .init(workspace_id: ws), body: .json(body)) {
        case .ok(let ok): return try ExtensionSignIn.State(ok.body.json.signIn).orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Whether a go link's hash is one of your own waiting sign-ins (MB-832): false for core's one 404 (someone else's,
    /// used, expired or unknown, never said which).
    func checkSignIn(hash: String, in ws: String) async throws -> Bool {
        switch try await client.checkSignIn(path: .init(workspace_id: ws), body: .json(.init(hash: hash))) {
        case .ok: return true
        case .undocumented(404, _): return false
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: you

    /// Changes your name, handle or description: only what's given. You as you are now.
    @discardableResult
    func editMe(name: String? = nil, handle: String? = nil, description: String? = nil) async throws -> Components.Schemas.Me {
        let mask = [("name", name), ("handle", handle), ("description", description)].filter { $0.1 != nil }.map(\.0)
        let body = Components.Schemas.UpdateMeRequest(changes: .init(description: description, handle: handle, name: name),
                                                      updateMask: mask.joined(separator: ","))
        switch try await client.updateMe(body: .json(body)) {
        case .ok(let ok): return try ok.body.json.me ?? .init()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Your picture, from a photo: core keeps a 512 px square. Gives its link.
    @discardableResult
    func setAvatar(_ image: Data) async throws -> String? {
        switch try await client.updateAvatar(body: .json(.init(changes: .init(image: image.base64EncodedString())))) {
        case .ok(let ok): return try ok.body.json.avatar?.url
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Takes your picture away: your initials show instead.
    func removeAvatar() async throws {
        switch try await client.deleteAvatar() {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// This phone's APNs token, so core can notify you (`environment`: `production` or `development`); gives whether
    /// core can send pushes now.
    func registerPush(token: String, deviceName: String?, environment: String, topic: String?) async throws -> Bool {
        let push = Components.Schemas.PushToken(deviceName: deviceName, environment: BoardV1.enumValue(environment, "ENVIRONMENT_"),
                                                token: token, topic: topic)
        switch try await client.createPushToken(body: .json(.init(pushToken: push))) {
        case .created(let created): return try created.body.json.enabled ?? false
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: pins (MB-624, Support/PostPins.swift)

    /// Your pinned posts, the newest pin first (ListPostPins): a page, and its `next` for the one after (nil: that's all).
    func pins(in ws: String, after: String? = nil, limit: Int? = nil) async throws -> (items: [PostPin], next: String?) {
        switch try await client.listPostPins(path: .init(workspace_id: ws), query: .init(after: after, limit: limit.map(Int32.init))) {
        case .ok(let ok):
            let page = try ok.body.json
            let linked = Linked(page.linked)
            return ((page.postPins ?? []).compactMap { PostPin($0, linked: linked) }, page.page?.next)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Pins a post, with its thread when `withThread` (pinned already: only `withThread` changes); the pin as core has it.
    func pin(_ post: String, withThread: Bool, in ws: String) async throws -> PostPin? {
        switch try await client.pinPost(path: .init(workspace_id: ws, post_id: post), body: .json(.init(post: .init(post), withThread: withThread))) {
        case .ok(let ok):
            let got = try ok.body.json
            return got.pin.flatMap { PostPin($0, linked: Linked(got.linked)) }
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Unpins it: a 404 of core's own if it wasn't pinned.
    func unpin(_ post: String, in ws: String) async throws {
        switch try await client.unpinPost(path: .init(workspace_id: ws, post_id: post), body: .json(.init(post: .init(post)))) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }
}

extension BoardV1.Failure {
    /// Core said the request wasn't one it could take (422), in words for people.
    static func invalid(_ message: String) -> Self { .init(status: 422, code: "invalid_request", message: message) }
}
