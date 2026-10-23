import Foundation
import OpenAPIRuntime

// The board on API v1: channels, threads, posts, what's waiting on you, runs, jobs, secrets,
// machines, files and notes, auto-sync, people and you. Each call gives core's own shapes; API.swift turns them into the
// apps' models through V1Models. Ids are /v1's (`ch_3`, `thr_868`, `post_1803`). Shared with the Mac.

extension BoardV1 {
    typealias Channel = Components.Schemas.ChannelOut
    typealias Thread = Components.Schemas.ThreadOut
    typealias Pin = Components.Schemas.PinOut
    typealias Answered = Components.Schemas.AnswerResult
    typealias Inbox = Components.Schemas.InboxPage
    typealias NeedsYou = Components.Schemas.NeedsYouItem
    typealias NeedRecord = Components.Schemas.NeedRecordOut
    typealias Found = Components.Schemas.SearchOut
    typealias Run = Components.Schemas.RunOut
    typealias Job = Components.Schemas.JobOut
    typealias Secret = Components.Schemas.SecretOut
    typealias MachineKey = Components.Schemas.MachineKeyOut
    typealias File = Components.Schemas.FileOut
    typealias Note = Components.Schemas.NoteOut
    typealias Available = Components.Schemas.AvailableOut
    typealias PostInThread = Components.Schemas.PostInThread
    typealias SyncItem = Components.Schemas.SyncItemOut
    typealias MemberOut = Components.Schemas.MemberOut
    typealias Profile = Components.Schemas.ProfileOut
    typealias Command = Components.Schemas.CommandOut

    // MARK: channels and threads

    func channels(in ws: String) async throws -> [Channel] {
        switch try await client.listChannels(path: .init(ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a workspace's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func newChannel(_ name: String, topic: String?, in ws: String) async throws -> Channel {
        switch try await client.newChannel(path: .init(ws: ws), body: .json(.init(name: name, topic: topic))) {
        case .created(let created): return try created.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that name.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Renames a channel for everyone (owners and admins, or whoever made it; James, thread 649 [11146]).
    func renameChannel(_ ch: String, in ws: String, to name: String) async throws -> Channel {
        switch try await client.editChannel(path: .init(ch: ch, ws: ws), body: .json(.init(name: name))) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that name.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Hides a channel and its threads from everyone; core keeps them, so `restoreChannel` undoes it.
    func deleteChannel(_ ch: String, in ws: String) async throws {
        switch try await client.deleteChannel(path: .init(ch: ch, ws: ws)) {
        case .noContent: return
        case .unprocessableContent: throw Failure.invalid("That isn't a channel's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func restoreChannel(_ ch: String, in ws: String) async throws -> Channel {
        switch try await client.restoreChannel(path: .init(ch: ch, ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a channel's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The DM with these people, made the first time.
    func openDM(with handles: [String], in ws: String) async throws -> Channel {
        switch try await client.openDm(path: .init(ws: ws), body: .json(.init(with: handles))) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't find who that DM is with.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A channel's threads, latest activity first, a page at a time (`after`: the last page's `next`).
    func threads(_ ch: String, in ws: String, after: String? = nil, limit: Int = 30) async throws -> (items: [Thread], next: String?) {
        switch try await client.listThreads(path: .init(ch: ch, ws: ws), query: .init(after: after, limit: limit)) {
        case .ok(let ok):
            let page = try ok.body.json
            return (page.items, page.next)
        case .unprocessableContent: throw Failure.invalid("Core couldn't read the cursor.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Your unread posts that @mention you in a channel (or one of its threads), oldest first: the ones its `mentions`
    /// counts (MB-611), a page at a time.
    func mentions(in ch: String, thread: String? = nil, ws: String, after: String? = nil,
                  limit: Int = 200) async throws -> (items: [Components.Schemas.MentionOut], next: String?) {
        switch try await client.channelMentions(path: .init(ch: ch, ws: ws), query: .init(thread: thread, after: after, limit: limit)) {
        case .ok(let ok):
            let page = try ok.body.json
            return (page.items, page.next)
        case .unprocessableContent: throw Failure.invalid("Core couldn't read the cursor.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Starts a thread with its first post. `key` makes a retry safe: core answers it once.
    func newThread(in ch: String, ws: String, title: String, text: String, files: [String], key: String = UUID().uuidString) async throws -> Thread {
        switch try await client.newThread(path: .init(ch: ch, ws: ws), headers: .init(idempotencyKey: key),
                                          body: .json(.init(files: files, text: text, title: title))) {
        case .created(let created): return try created.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that thread.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func renameThread(_ thr: String, in ws: String, to title: String) async throws -> Thread {
        switch try await client.renameThread(path: .init(thr: thr, ws: ws), body: .json(.init(title: title))) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that title.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The links pinned to a thread's title bar (`/pin`).
    func pins(_ thr: String, in ws: String) async throws -> [Pin] {
        switch try await client.listPins(path: .init(thr: thr, ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a thread's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Marks a thread read up to a post, or all of it.
    func read(_ thr: String, in ws: String, through post: String? = nil) async throws {
        switch try await client.readThread(path: .init(thr: thr, ws: ws), body: .json(.init(through: post))) {
        case .noContent: return
        case .unprocessableContent: throw Failure.invalid("That isn't a post in this thread.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: posts

    /// A reply in a thread, with files by id. `key` makes a retry safe: core answers it once. `answer`: the
    /// post it answers and the side thread it goes in (docs/dev/replies.md); none, a plain post.
    func reply(in thr: String, ws: String, text: String, files: [String], answer: PostAnswer? = nil,
               key: String = UUID().uuidString) async throws -> Post {
        let body = Components.Schemas.NewPost(alsoInThread: answer?.alsoInThread == true ? true : nil, files: files,
                                              replyTo: answer?.replyTo.map { "post_\($0)" },
                                              sideOf: answer?.sideOf.map { "post_\($0)" }, text: text)
        switch try await client.reply(path: .init(thr: thr, ws: ws), headers: .init(idempotencyKey: key), body: .json(body)) {
        case .created(let created): return try created.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that post.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A side thread's posts (`?side_of=`): its root first, then its replies in time order, a page at a time.
    func sidePosts(_ thr: String, root: String, in ws: String, after: String? = nil, limit: Int = 200) async throws -> (items: [Post], next: String?) {
        switch try await client.listPosts(path: .init(thr: thr, ws: ws), query: .init(after: after, limit: limit, sideOf: root)) {
        case .ok(let ok):
            let page = try ok.body.json
            return (page.items, page.next)
        case .unprocessableContent: throw Failure.invalid("That isn't a post in this thread's main stream.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Follow a post's side thread, or stop (`on: false`).
    func follow(_ post: String, in ws: String, on: Bool) async throws {
        if on {
            switch try await client.followPost(path: .init(post: post, ws: ws)) {
            case .ok: return
            case .unprocessableContent: throw Failure.invalid("That post can't have a side thread.")
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
        switch try await client.unfollowPost(path: .init(post: post, ws: ws)) {
        case .noContent: return
        case .unprocessableContent: throw Failure.invalid("That isn't a post's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Done with a side thread you follow (it's read, too), until something new comes.
    func followDone(_ post: String, in ws: String) async throws {
        switch try await client.followDone(path: .init(post: post, ws: ws)) {
        case .noContent: return
        case .unprocessableContent: throw Failure.invalid("You don't follow that side thread.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The side threads you follow: unread first, then the rest (`unread`: only those with unread replies).
    func follows(in ws: String, unread: Bool = false) async throws -> [Components.Schemas.SideFollowOut] {
        switch try await client.listSideFollows(path: .init(ws: ws), query: .init(unread: unread ? true : nil)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a workspace's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// An extension's button on its post (MB-276): runs its command as you; the post comes back running.
    func tapAction(_ post: String, n: Int, in ws: String) async throws -> Post {
        switch try await client.tapAction(path: .init(post: post, n: n, ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That button doesn't run anything now.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func edit(_ post: String, in ws: String, text: String) async throws -> Post {
        switch try await client.editPost(path: .init(post: post, ws: ws), body: .json(.init(text: text))) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that edit.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func delete(_ post: String, in ws: String) async throws {
        switch try await client.deletePost(path: .init(post: post, ws: ws)) {
        case .noContent: return
        case .unprocessableContent: throw Failure.invalid("That isn't a post's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Your reaction on a post, on or off.
    func react(_ post: String, in ws: String, emoji: String, on: Bool) async throws {
        if on {
            switch try await client.addReaction(path: .init(post: post, emoji: emoji, ws: ws)) {
            case .noContent: return
            case .unprocessableContent: throw Failure.invalid("Core couldn't take that reaction.")
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
        switch try await client.removeReaction(path: .init(post: post, emoji: emoji, ws: ws)) {
        case .noContent: return
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that reaction.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Answers a decision with an option (from 1), or in your own words.
    func answer(_ post: String, in ws: String, choice: Int?, text: String?) async throws -> Answered {
        switch try await client.answerDecision(path: .init(post: post, ws: ws), body: .json(.init(choice: choice, text: text))) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that answer.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Marks a decision as already made in the conversation (no reply is posted): the option it
    /// came to (from 1), or what was decided in words. The decision as it is now.
    func settle(_ post: String, in ws: String, choice: Int?, text: String?) async throws -> Components.Schemas.DecisionOut {
        switch try await client.settleDecision(path: .init(post: post, ws: ws), body: .json(.init(choice: choice, text: text))) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: what's for you

    /// Mentions, DMs and replies in your threads, newest first, and how many are unread.
    func inbox(in ws: String, after: String? = nil, limit: Int = 100) async throws -> Inbox {
        switch try await client.listInbox(path: .init(ws: ws), query: .init(after: after, limit: limit)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't read the cursor.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Decisions for you and agents' questions you haven't answered, newest first.
    func needsYou(in ws: String) async throws -> [NeedsYou] {
        switch try await client.listNeedsYou(path: .init(ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a workspace's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Takes a post off Needs you: you dealt with it (`complete`, as core takes no reason), or took it off without
    /// acting (`dismissed`). Core keeps which (MB-616).
    func done(_ post: String, reason: NeedsAct? = nil, in ws: String) async throws {
        let body = reason.map { Operations.DoneNeedsYou.Input.Body.json(.init(reason: $0 == .dismissed ? .dismissed : .complete)) }
        switch try await client.doneNeedsYou(path: .init(post: post, ws: ws), body: body) {
        case .noContent: return
        case .unprocessableContent: throw Failure.invalid("That isn't a post's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The records waiting on you, newest first: blocked and error ones, and done ones you haven't seen at their
    /// version (docs/dev/needs-you.md).
    func needsRecords(in ws: String) async throws -> [NeedRecord] {
        switch try await client.myRecords(path: .init(ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a workspace's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// You've seen this version of a record: a done one leaves your Needs you until it changes. Its id has slashes,
    /// which go as %2F, so it stays one part of the path.
    func recordSeen(_ id: String, version: Int, in ws: String) async throws {
        switch try await client.recordSeen(path: .init(rid: id, ws: ws), body: .json(.init(version: version))) {
        case .noContent: return
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that version.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Takes a record off your Needs you without acting, whatever its state: hidden from you until it changes past
    /// this version (MB-616). Its id goes as one part of the path, as seen's does.
    func recordDismiss(_ id: String, version: Int, in ws: String) async throws {
        switch try await client.recordDismiss(path: .init(rid: id, ws: ws), body: .json(.init(version: version))) {
        case .noContent: return
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that version.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Posts, threads, files and tasks that match, best first.
    func search(_ q: String, in ws: String, limit: Int? = nil) async throws -> Found {
        switch try await client.search(path: .init(ws: ws), query: .init(q: q, limit: limit)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't search for that.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Who'd answer a mention now, those most recently in this thread or channel first.
    func available(in ws: String, thread: String? = nil, channel: String? = nil) async throws -> [Available] {
        switch try await client.listAvailable(path: .init(ws: ws), query: .init(thread: thread, channel: channel)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a thread or a channel.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: agents' runs and machines' jobs

    func runs(in ws: String, active: Bool? = nil, channel: String? = nil, limit: Int = 30) async throws -> [Run] {
        switch try await client.listRuns(path: .init(ws: ws), query: .init(active: active, channel: channel, limit: limit)) {
        case .ok(let ok): return try ok.body.json.items
        case .unprocessableContent: throw Failure.invalid("Core couldn't read that.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func stop(_ run: String, in ws: String) async throws -> Run {
        switch try await client.stopRun(path: .init(run: run, ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a run's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// What a run has been doing, oldest first: each change in its activity, with when.
    func runActivity(_ run: String, in ws: String) async throws -> [Components.Schemas.RunActivityOut] {
        switch try await client.runActivity(path: .init(run: run, ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a run's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func jobs(in ws: String, status: String? = nil, limit: Int = 100) async throws -> [Job] {
        switch try await client.listJobs(path: .init(ws: ws), query: .init(status: status, limit: limit)) {
        case .ok(let ok): return try ok.body.json.items
        case .unprocessableContent: throw Failure.invalid("Core couldn't read that.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Asks a machine for work (a render, a still, an extension's command).
    func newJob(_ kind: String, params: [String: JSONValue], machine: String? = nil, in ws: String,
                key: String = UUID().uuidString) async throws -> Job {
        // the params' keys go as /api sent them: snake case ("channel_id")
        let container = try JSONDecoder().decode(OpenAPIObjectContainer.self, from: API.encoder.encode(params))
        let body = Components.Schemas.NewJob(kind: kind, machine: machine,
                                             params: params.isEmpty ? nil : .init(additionalProperties: container))
        switch try await client.newJob(path: .init(ws: ws), headers: .init(idempotencyKey: key), body: .json(body)) {
        case .created(let created): return try created.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that job.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func cancel(_ job: String, in ws: String) async throws -> Job {
        switch try await client.cancelJob(path: .init(job: job, ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a job's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: secrets and machines' keys

    func secrets(in ws: String) async throws -> [Secret] {
        switch try await client.listSecrets(path: .init(ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a workspace's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// One secret with its versions and every use (never its value).
    func secret(_ name: String, in ws: String) async throws -> Secret {
        switch try await client.getSecret(path: .init(name: name, ws: ws), query: .init(log: 200)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a secret's name.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Revokes a secret everywhere; gives the machines it was saved on.
    func revoke(_ name: String, in ws: String) async throws -> [String] {
        switch try await client.revokeSecret(path: .init(name: name, ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a secret's name.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func removeAccess(to name: String, from handle: String, in ws: String) async throws -> Secret {
        switch try await client.removeAccess(path: .init(name: name, handle: handle, ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't find that.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func machineKeys(in ws: String) async throws -> [MachineKey] {
        switch try await client.listMachines(path: .init(ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a workspace's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Approves a machine's key, by the fingerprint the person compared.
    func approve(_ machine: String, fingerprint: String, in ws: String) async throws -> MachineKey {
        switch try await client.approveMachine(path: .init(machine: machine, ws: ws), body: .json(.init(fingerprint: fingerprint))) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that fingerprint.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func reject(_ machine: String, in ws: String) async throws {
        switch try await client.rejectMachine(path: .init(machine: machine, ws: ws)) {
        case .noContent: return
        case .unprocessableContent: throw Failure.invalid("That isn't a machine.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: files and notes

    /// A file with every version and each version's renditions.
    func file(_ id: String, in ws: String) async throws -> File {
        switch try await client.getFile(path: .init(file: id, ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a file's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A file from bytes already uploaded: one rendition per uploaded file (the image, its thumb…).
    func newFile(_ name: String, kind: String, renditions: [Components.Schemas.NewRendition], in ws: String,
                 key: String = UUID().uuidString) async throws -> File {
        switch try await client.newFile(path: .init(ws: ws), headers: .init(idempotencyKey: key),
                                        body: .json(.init(kind: kind, name: name, renditions: renditions))) {
        case .created(let created): return try created.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that file.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func notes(on file: String, in ws: String) async throws -> [Note] {
        switch try await client.listNotes(path: .init(file: file, ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a file's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func newNote(on file: String, in ws: String, _ note: Components.Schemas.NewNote) async throws -> Note {
        switch try await client.newNote(path: .init(file: file, ws: ws), body: .json(note)) {
        case .created(let created): return try created.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that note.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func editNote(_ note: String, in ws: String, _ changes: Components.Schemas.NoteChanges) async throws -> Note {
        switch try await client.editNote(path: .init(note: note, ws: ws), body: .json(changes)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that change.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func deleteNote(_ note: String, in ws: String) async throws {
        switch try await client.deleteNote(path: .init(note: note, ws: ws)) {
        case .noContent: return
        case .unprocessableContent: throw Failure.invalid("That isn't a note's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The posts a file is on that you can see, newest first, each with its thread.
    func filePosts(_ file: String, in ws: String) async throws -> [PostInThread] {
        switch try await client.filePosts(path: .init(file: file, ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a file's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Deletes a file, its versions and notes, and its place in posts (its uploader, owners, admins).
    func deleteFile(_ file: String, in ws: String) async throws {
        switch try await client.deleteFile(path: .init(file: file, ws: ws)) {
        case .noContent: return
        case .unprocessableContent: throw Failure.invalid("That isn't a file's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: auto-sync and a machine's folders

    /// A folder of the machine's watched tree (from the file list its node last sent): folders first.
    func folder(_ path: String, in ws: String) async throws -> Components.Schemas.FolderOut {
        switch try await client.browse(path: .init(ws: ws), query: .init(path: path)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't read that folder's path.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// What's synced, into threads you can see.
    func syncs(in ws: String) async throws -> [SyncItem] {
        switch try await client.listSyncs(path: .init(ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a workspace's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Publishes a folder or file into a thread whenever it changes: a thread, or a new one in a channel.
    func newSync(_ sync: Components.Schemas.NewSync, in ws: String) async throws -> SyncItem {
        switch try await client.newSync(path: .init(ws: ws), body: .json(sync)) {
        case .created(let created): return try created.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that sync.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Stops syncing (what it published stays).
    func deleteSync(_ sync: String, in ws: String) async throws {
        switch try await client.deleteSync(path: .init(sync: sync, ws: ws)) {
        case .noContent: return
        case .unprocessableContent: throw Failure.invalid("That isn't a sync's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: people, posts, reading

    /// People and agents in the workspace, people first: role, picture, description, here now or not.
    func members(in ws: String) async throws -> [MemberOut] {
        switch try await client.listMembers(path: .init(ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a workspace's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The workspace's agents (not their sessions) and their settings: whether a node wakes each.
    func agents(in ws: String) async throws -> [Agent] {
        switch try await client.listAgents(path: .init(ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a workspace's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Someone's profile and their posts you can see, newest first, a page at a time.
    func profile(_ handle: String, in ws: String, after: String? = nil, limit: Int = 30) async throws -> Profile {
        switch try await client.getProfile(path: .init(handle: handle, ws: ws), query: .init(after: after, limit: limit)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't read the cursor.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// One post, with its thread.
    func post(_ post: String, in ws: String) async throws -> PostInThread {
        switch try await client.getPost(path: .init(post: post, ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a post's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Marks a channel's threads read: those started up to `thread`, or all of them.
    func readChannel(_ ch: String, in ws: String, through thread: String? = nil) async throws {
        switch try await client.readChannel(path: .init(ch: ch, ws: ws), body: .json(.init(through: thread))) {
        case .noContent: return
        case .unprocessableContent: throw Failure.invalid("That isn't a thread in this channel.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// You've seen your inbox up to this post; gives how many are unread now.
    func inboxSeen(through post: String, in ws: String) async throws -> Int {
        switch try await client.inboxSeen(path: .init(ws: ws), body: .json(.init(through: post))) {
        case .ok(let ok): return try ok.body.json.unread
        case .unprocessableContent: throw Failure.invalid("That isn't a post's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// What typing "/" in a composer offers: each command and its arguments' choices now.
    func commands(in ws: String) async throws -> [Command] {
        switch try await client.listCommands(path: .init(ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a workspace's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A private command (`private` in the "/" menu: /member, /token, /secrets…), run as you and never posted:
    /// its answer, in markdown, for you only (it can hold a new token or a pairing link). `thread`: the one it's
    /// typed in, where one that acts in a thread (/secrets allow) posts its note.
    func runCommand(_ text: String, thread: Int? = nil, in ws: String) async throws -> String {
        let body = Components.Schemas.CommandRun(text: text, thread: thread.map { .init(value2: "thr_\($0)") })
        switch try await client.runCommand(path: .init(ws: ws), body: .json(body)) {
        case .ok(let ok): return try ok.body.json.reply
        case .unprocessableContent: throw Failure.invalid("That isn't a command.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: core and integrations

    /// Core's version, where it keeps files and its database, and this workspace's counts.
    func status(in ws: String) async throws -> Components.Schemas.StatusOut {
        switch try await client.status(path: .init(ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a workspace's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Starts an extension's own sign-in (MB-237): GitHub's App, or an MCP server's, yours, once for every node
    /// it's on (thread 10562 [10785]): core seals the token to each, and to a node that joins later. Core waits
    /// up to 20 s for the link, so call it on `BoardV1.following(_:)`.
    func signIn(_ ext: String, in ws: String) async throws -> Components.Schemas.ExtensionSignInOut {
        switch try await client.startSignIn(path: .init(ext: ext, ws: ws), body: .json(.init(nodes: .init(value1: .all)))) {
        case .created(let made): return try made.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that machine.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: you

    /// Changes your name, handle or description: only what's given.
    func editMe(_ changes: Components.Schemas.MeChanges) async throws -> Me {
        switch try await client.editMe(body: .json(changes)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Your picture, from a photo: core keeps a 512 px square.
    func setAvatar(_ image: Data) async throws -> Me {
        switch try await client.setAvatar(body: .image_Ast_(HTTPBody(image))) {
        case .ok(let ok): return try ok.body.json
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Takes your picture away: your initials show instead.
    func removeAvatar() async throws -> Me {
        switch try await client.removeAvatar() {
        case .ok(let ok): return try ok.body.json
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// This phone's APNs token, so core can notify you; gives whether core can send pushes now.
    func registerPush(_ device: Components.Schemas.PushDevice) async throws -> Bool {
        switch try await client.registerPush(body: .json(device)) {
        case .ok(let ok): return try ok.body.json.enabled
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that device token.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    // MARK: pins (MB-624, Support/PostPins.swift)

    /// Your pinned posts, the newest pin first: a page, and its `next` for the one after (nil: that's all).
    func pins(in ws: String, after: String? = nil, limit: Int? = nil) async throws -> Components.Schemas.PagePostPinOut {
        switch try await client.listPostPins(path: .init(ws: ws), query: .init(after: after, limit: limit)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't list your pins.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Pins a post, with its side thread when `side` (pinned already: only `side` changes); the pin as core has it.
    func pin(_ post: String, side: Bool, in ws: String) async throws -> Components.Schemas.PostPinOut {
        switch try await client.pinPost(path: .init(post: post, ws: ws), body: .json(.init(side: side))) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a post's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Unpins it: a 404 of core's own if it wasn't pinned.
    func unpin(_ post: String, in ws: String) async throws {
        switch try await client.unpinPost(path: .init(post: post, ws: ws)) {
        case .noContent: return
        case .unprocessableContent: throw Failure.invalid("That isn't a post's id.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }
}

extension BoardV1.Failure {
    /// Core said the request wasn't one it could take (422), in words for people.
    static func invalid(_ message: String) -> Self { .init(status: 422, code: "invalid_request", message: message) }
}
