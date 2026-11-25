import SwiftUI
import XCTest
@testable import MessageBoard

/// What a post, the sidebar and the lists name opens it (MB-610; James, channel 2141 [18715]: "every reference item (in
/// general everywhere) should be clickable to open that referenced object"): a channel's @N opens its mentions of you,
/// the first you haven't seen and then each next one ([18716]), and each new link goes where its object is.
@MainActor
final class RefPostsTests: XCTestCase {
    private func channel(_ id: Int, mentions: Int, readThrough: Int?, oldChannel: Int = 3) -> Channel {
        Channel(id: id, oldChannelId: oldChannel, title: "Thread \(id)", author: nil, createdAt: 1, kind: "message", lastPostId: nil,
                    lastPostAt: 1, replyCount: 0, unread: mentions, mentions: mentions, preview: "", lastPost: nil, attachments: [],
                    attachmentCount: 0, sync: nil, readThrough: readThrough)
    }

    private func mention(_ id: Int, channel: Int, oldChannel: Int = 3, of who: [String] = ["james"]) -> InboxItem {
        let m = Message(id: id, oldChannelId: oldChannel, channelId: channel == id ? nil : channel, author: nil, body: "@james look",
                        kind: "message", meta: [:], createdAt: 1, editedAt: nil, deleted: false, replyCount: 0, lastReplyAt: nil,
                        attachments: [], attachmentCount: 0, reactions: [], mentions: who)
        return InboxItem(why: "mention", message: m, unread: false, channelId: channel)
    }

    // MARK: the posts behind a channel's @N

    /// core counts the posts that mention you past where you've read their channel to: those, oldest first, from the
    /// inbox; not the ones you'd read, nor another channel's, nor ones that mention someone else
    func testUnseenAreTheMentionsPastWhereYouveRead() {
        let channels = [channel(100, mentions: 2, readThrough: 120), channel(200, mentions: 1, readThrough: nil),
                       channel(300, mentions: 0, readThrough: 310), channel(400, mentions: 1, readThrough: 1, oldChannel: 4)]
        let inbox = [mention(130, channel: 100), mention(110, channel: 100), mention(125, channel: 100),     // 110 read
                     mention(200, channel: 200),                                                           // its first post
                     mention(305, channel: 300), mention(410, channel: 400, oldChannel: 4),
                     mention(140, channel: 100, of: ["loupe"])]
        let stops = MentionWalk.unseen(in: 3, channels: channels, inbox: inbox, me: "James")
        XCTAssertEqual(stops.map(\.post), [125, 130, 200])
        XCTAssertEqual(stops.first?.url.absoluteString, "pointman://thread/100?post=125")
        XCTAssertEqual(stops.last?.url.absoluteString, "pointman://thread/200?post=200")
    }

    /// as many as core counts, the newest of them; a channel whose mentions aren't in the inbox's page opens itself, at
    /// the first post you haven't read, in its place
    func testAChannelWithoutItsPostsOpensAtWhereYouStopped() {
        let channels = [channel(100, mentions: 1, readThrough: 99), channel(150, mentions: 2, readThrough: 160)]
        let stops = MentionWalk.unseen(in: 3, channels: channels, inbox: [mention(101, channel: 100), mention(120, channel: 100)],
                                       me: "james")
        XCTAssertEqual(stops.map(\.post), [120, nil])
        XCTAssertEqual(stops.last?.url.absoluteString, "pointman://thread/150")
    }

    /// the first click opens the oldest; each one after the next, the walk keeping those its open marked read; all
    /// opened, it starts over from what's unseen then; none, nothing
    func testEachClickOpensTheNext() {
        let a = MentionStop(channel: 100, post: 125, order: 125), b = MentionStop(channel: 100, post: 130, order: 130)
        let c = MentionStop(channel: 200, post: 200, order: 200)
        var walk = MentionWalk()
        let t0 = Date(timeIntervalSince1970: 1_792_000_000)
        XCTAssertEqual(walk.next(fresh: [a, b, c], now: t0), a)
        // opening channel 100 marked it read: core no longer counts 130, but it's next
        XCTAssertEqual(walk.next(fresh: [c], now: t0 + 5), b)
        // a new mention while walking falls in its place
        let d = MentionStop(channel: 100, post: 500, order: 500)
        XCTAssertEqual(walk.next(fresh: [c, d], now: t0 + 10), c)
        XCTAssertEqual(walk.next(fresh: [d], now: t0 + 15), d)
        XCTAssertEqual(walk.next(fresh: [d], now: t0 + 20), d, "all opened: from the first unseen again")
        XCTAssertNil(walk.next(fresh: [], now: t0 + 25))
        XCTAssertEqual(walk, MentionWalk())
    }

    /// a walk left alone for a quarter of an hour starts over
    func testAWalkLeftAloneStartsOver() {
        let a = MentionStop(channel: 100, post: 125, order: 125), b = MentionStop(channel: 100, post: 130, order: 130)
        var walk = MentionWalk()
        let t0 = Date(timeIntervalSince1970: 1_792_000_000)
        XCTAssertEqual(walk.next(fresh: [a, b], now: t0), a)
        XCTAssertEqual(walk.next(fresh: [a, b], now: t0 + MentionWalk.lasts + 1), a)
    }

    /// from a core without the list (before MB-611), the badge and the Mac's @ key ask core for the channel's threads and
    /// your inbox, and open the first mention you haven't seen, then the next; with none left, they say so
    func testTheBadgeOpensTheFirstMentionThenTheNext() async throws {
        let api = API(baseURL: URL(string: "https://mentions-\(UUID().uuidString).example")!, token: "mb_test")
        let model = AppModel(api: api)
        let asked = Locked<[String]>([])
        let read = Locked(false)
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            asked.withLock { $0.append("\(method) \(path.split(separator: "?").first ?? "")") }
            if path.hasSuffix("/me") {
                return (200, Data(#"{"me": {"id": "mem_1", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
            }
            if path.contains("/threads?"), path.contains("channel=ch_4") { return (200, Data("{}".utf8)) }
            if path.contains("/threads?"), path.contains("channel=ch_3") {
                let first: [String: Any] = read.withLock { $0 } ? ["mentions": 0, "readThrough": Typed.id("post", 131)]
                                                                : ["mentions": 2, "readThrough": Typed.id("post", 120)]
                return (200, Typed.json(["threads": [Typed.channel(100, title: "Relay", replies: 40, extra: first),
                                                     Typed.channel(200, title: "Ship", extra: ["mentions": 1])],
                                         "linked": Typed.linked()]))
            }
            if path.contains("/inbox") {
                let posts = [(200, 200), (130, 100), (125, 100), (110, 100)]
                let items: [[String: Any]] = posts.map { id, channel in
                    ["why": "WHY_MENTION", "post": Typed.post(id, channel: channel, text: "@james look", at: "2026-10-23T03:00:00Z")]
                }
                // who each mentions: the refs core found in its words, beside it
                let activity: [[String: Any]] = posts.map { id, _ in
                    ["post": Typed.id("post", id), "refs": [["start": 0, "end": 6, "object": ["member": Typed.id("mem", 1)]]]]
                }
                return (200, Typed.json(["items": items, "activity": activity, "linked": Typed.linked(
                    channels: [Typed.channelSummary(100, title: "Relay"), Typed.channelSummary(200, title: "Ship")])]))
            }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        model.me = try API.decoder.decode(Member.self, from: Data(#"{"id": 1, "handle": "james", "name": "James", "kind": "person"}"#.utf8))
        model.oldChannels = [try API.decoder.decode(oldChannel.self, from: JSONSerialization.data(withJSONObject: [
            "id": 3, "name": "board-eng", "kind": "channel", "created_at": 1, "unread": 2, "last_read": 0, "mentions": 3, "title": "board-eng"]))]

        let first = await model.nextMention(in: 3)
        XCTAssertEqual(first?.absoluteString, "pointman://thread/100?post=125")
        XCTAssertTrue(Set(asked.withLock { $0 }).isSuperset(of: ["GET \(Typed.path("/threads"))", "GET \(Typed.path("/inbox"))"]),
                      "\(asked.withLock { $0 })")
        read.withLock { $0 = true }               // opening it read channel 100 to its end: core counts only 200 now
        let second = await model.nextMention(in: 3)
        XCTAssertEqual(second?.absoluteString, "pointman://thread/100?post=130", "the next, though core no longer counts it")
        let third = await model.nextMention(in: 3)
        XCTAssertEqual(third?.absoluteString, "pointman://thread/200?post=200")
        XCTAssertEqual(AppModel.route(for: try XCTUnwrap(second)), .channel(100, focus: 130))
        XCTAssertNil(model.notice)
        // a channel row's @N: the channel's own, from its own walk
        let inChannel = await model.nextMention(in: 3, channel: 200)
        XCTAssertEqual(inChannel?.absoluteString, "pointman://thread/200?post=200")

        model.oldChannels = [try API.decoder.decode(oldChannel.self, from: JSONSerialization.data(withJSONObject: [
            "id": 4, "name": "pm-cli", "kind": "channel", "created_at": 1, "unread": 0, "last_read": 0, "mentions": 0, "title": "pm-cli"]))]
        let none = await model.nextMention(in: 4)
        XCTAssertNil(none)
        XCTAssertEqual(model.notice, "No mentions of you left in #pm-cli")
    }

    /// with core's list of them (MB-611), the badge opens those, in core's order, and asks for nothing else
    func testTheBadgeOpensCoresMentions() async throws {
        let api = API(baseURL: URL(string: "https://mentions-\(UUID().uuidString).example")!, token: "mb_test")
        let model = AppModel(api: api)
        let asked = Locked<[String]>([])
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            asked.withLock { $0.append("\(method) \(path)") }
            if path.hasSuffix("/me") {
                return (200, Data(#"{"me": {"id": "mem_1", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
            }
            if path.contains("/channels/ch_3/mentions") {           // core's list, one channel's with channel= as core does
                let items: [[String: Any]] = [["post": Typed.id("post", 1601), "thread": Typed.id("thr", 160)],
                                              ["post": Typed.id("post", 1700), "thread": Typed.id("thr", 170), "sideOf": Typed.id("post", 1650)]]
                return (200, Typed.json(["unreadMentions": items.filter {
                    !path.contains("thread=thr_170") || ($0["thread"] as? [String: Any])?["id"] as? String == "thr_170"
                }]))
            }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        model.me = try API.decoder.decode(Member.self, from: Data(#"{"id": 1, "handle": "james", "name": "James", "kind": "person"}"#.utf8))
        let first = await model.nextMention(in: 3), second = await model.nextMention(in: 3)
        XCTAssertEqual(first?.absoluteString, "pointman://thread/160?post=1601")
        XCTAssertEqual(second?.absoluteString, "pointman://thread/170?post=1700", "a side thread's post, which its link finds there")
        let calls = asked.withLock { $0 }.filter { !$0.hasSuffix("/me") }
        XCTAssertTrue(calls.allSatisfy { $0.contains("/channels/ch_3/mentions") }, "\(calls)")
        let inChannel = await model.nextMention(in: 3, channel: 170)
        XCTAssertEqual(inChannel?.absoluteString, "pointman://thread/170?post=1700")
        XCTAssertTrue(asked.withLock { $0 }.contains { $0.contains("/channels/ch_3/mentions") && $0.contains("thread=thr_170") })
        XCTAssertNil(model.notice)
    }

    // MARK: each new link's URL

    /// "@shipwright" in a post: bold, and their profile; not an email's "@", a link's, or one in a word
    func testAnAtNameInAPostOpensTheirProfile() {
        XCTAssertEqual(MentionLinks.linkify("@shipwright can you look? cc @Loupe", known: { _ in true }),
                       "[**@shipwright**](pointman://member/shipwright) can you look? cc [**@Loupe**](pointman://member/loupe)")
        XCTAssertEqual(MentionLinks.linkify("mail james@example.com or see https://x.com/@james", known: { _ in true }),
                       "mail james@example.com or see https://x.com/@james")
        // someone the app doesn't know (the @N badge, @here): bold words, as before
        XCTAssertEqual(MentionLinks.linkify("the sidebar's @N, cc @loupe", known: { $0 == "loupe" }),
                       "the sidebar's **@N**, cc [**@loupe**](pointman://member/loupe)")
        XCTAssertEqual(MentionLinks.linkify("in [see @james's question](pointman://thread/40) and `@james` as typed", known: { _ in true }),
                       "in [see **@james**'s question](pointman://thread/40) and `@james` as typed")
        // a handle as shown its agent chose (MB-948): linked whole, in any case; a display name nobody chose stays words
        let shown = [(name: "Atlas [Grokbot]", handle: "atlas-grokbot")]
        XCTAssertEqual(MentionLinks.linkify("ask @atlas [grokbot] to check", known: { _ in true }, shown: shown),
                       #"ask [**@atlas \[grokbot\]**](pointman://member/atlas-grokbot) to check"#)
        XCTAssertEqual(MentionLinks.linkify("cc @James Briggs", known: { _ in true }, shown: shown),
                       "cc [**@James**](pointman://member/james) Briggs")
        XCTAssertEqual(MentionLinks.linkify("[see @Atlas [Grokbot] here](pointman://thread/4)", known: { _ in true }, shown: shown),
                       #"[see **@Atlas \[Grokbot\]** here](pointman://thread/4)"#, "inside a link: only bold")
        let text = MessageText.attributed("@loupe the relay is up", me: "james", person: { $0 == "loupe" })
        let linked = text.runs.compactMap { run in run.link.map { (String(text[run.range].characters), $0.absoluteString) } }
        XCTAssertEqual(linked.first?.0, "@loupe")
        XCTAssertEqual(linked.first?.1, "pointman://member/loupe")
        XCTAssertEqual(AppModel.route(for: Ref.member("loupe")), .profile("loupe"))
    }

    /// a channel's status line: the agent's name, and each one it's waiting for, open their profiles (core sends their
    /// handles with the names)
    func testAStatusLinesPeopleOpenTheirProfiles() throws {
        let out = try BoardV1.decode(Components.Schemas.StatusLine.self, from: Typed.json([
            "member": Typed.id("mem", 6), "state": "STATE_WAITING", "since": "2026-10-23T03:00:00Z",
            "waitingOn": [Typed.id("mem", 7), Typed.id("mem", 8)]]))
        let people = try BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json(Typed.linked(members: [
            Typed.member(6, "loupe"), Typed.member(7, "refcards", name: "Ref Cards"), Typed.member(8, "refposts", name: "Ref Posts")])))
        let line = try XCTUnwrap(V1Models.statusLine(out, linked: Linked(people)))
        XCTAssertEqual(line.waitingOn, ["Ref Cards", "Ref Posts"])
        XCTAssertEqual(line.waitingOnHandles, ["refcards", "refposts"])
        let text = line.linked(now: line.since + 60)
        let links = text.runs.compactMap { run in run.link.map { (String(text[run.range].characters), $0.absoluteString) } }
        XCTAssertEqual(links.map { $0.0 }, ["Loupe", "Ref Cards", "Ref Posts"])
        XCTAssertEqual(links.map { $0.1 }, ["pointman://member/loupe", "pointman://member/refcards", "pointman://member/refposts"])
    }

    /// a card's line: each person named in it opens their profile, you and those without a handle staying words
    func testACardsPeopleOpenTheirProfiles() {
        let text = PeopleLinks.linked("Ruby chose 2 · 06:28, after you", [("Ruby", "ruby"), ("you", nil)])
        let links = text.runs.compactMap { run in run.link.map { (String(text[run.range].characters), $0.absoluteString) } }
        XCTAssertEqual(links.map { $0.0 }, ["Ruby"])
        XCTAssertEqual(links.map { $0.1 }, ["pointman://member/ruby"])
    }

    /// a machine's link (pointman://machine/<name>, MB-660) opens its page, and reads as its name in a post; node/<name>
    /// went, with no alias (channel 22629 [22754])
    func testAMachinesLinkOpensItsMachine() {
        let url = URL(string: "pointman://machine/mac-m4")!
        XCTAssertEqual(AppModel.route(for: url), .machine("mac-m4"))
        XCTAssertEqual(BoardLinks.label(url.absoluteString), "mac-m4")
        XCTAssertNil(AppModel.route(for: URL(string: "pointman://node/mac-m4")!))
        let model = AppModel()
        XCTAssertEqual(model.machine(ofNode: "mac-m4"), "mac-m4")
    }

    /// a Needs you record's node and agent as core names them (MB-611), else as its id says
    func testARecordsNodeAndAgentAreCores() throws {
        func record(_ json: String) throws -> NeedRecord? {
            V1Models.needRecord(try BoardV1.decode(Components.Schemas.NeedRecord.self, from: Data(json.utf8)),
                                linked: Linked(try BoardV1.decode(Components.Schemas.Linked.self,
                                                                  from: Typed.json(Typed.linked(members: [Typed.member(9, "irohnix")])))))
        }
        let named = try XCTUnwrap(record(#"{"id": "core/approvals/7", "state": "STATE_BLOCKED", "version": "1", "updatedAt": "2026-10-23T03:00:00Z", "node": {"id": "nixos"}, "agent": {"id": "mem_9"}}"#))
        XCTAssertEqual(named.machine, "nixos")
        XCTAssertEqual(named.agent, "irohnix")
        let older = try XCTUnwrap(record(#"{"id": "mac-m4/sessions/refposts/1", "state": "STATE_BLOCKED", "version": "1", "updatedAt": "2026-10-23T03:00:00Z"}"#))
        XCTAssertEqual(older.machine, "mac-m4")
        XCTAssertEqual(older.agent, "refposts")
    }

    /// an agent at work opens the channel it's in at the post that started it; one in no channel, its profile
    func testAnAgentAtWorkOpensWhereItIs() {
        func run(channel: Int?, trigger: Int?) -> AgentRun {
            AgentRun(id: 1, handle: "Shipwright", name: "Shipwright", oldChannelId: 3, channelId: channel, triggerMessageId: trigger,
                     status: "running", sessionId: nil, startedAt: 1, finishedAt: nil, costUsd: nil, error: nil, summary: nil,
                     activity: "Running the tests", steps: 3)
        }
        XCTAssertEqual(WorkingNowSheet.route(run(channel: 649, trigger: 18722)), .channel(649, focus: 18722))
        XCTAssertEqual(WorkingNowSheet.route(run(channel: nil, trigger: nil)), .profile("shipwright"))
    }

    /// a search hit in a thread opens beside its channel at the post, not its channel's main stream
    func testASearchHitInASideChannelOpensThere() {
        func post(_ id: Int, thread: Int?) -> Message {
            var m = Message(id: id, oldChannelId: 3, channelId: 649, author: nil, body: "relay", kind: "message", meta: [:], createdAt: 1,
                            editedAt: nil, deleted: false, replyCount: 0, lastReplyAt: nil, attachments: [], attachmentCount: 0,
                            reactions: [], mentions: [])
            m.inThread = thread
            return m
        }
        let thread = SearchHit(channel: 649, title: "UI/UX", oldChannelId: 3, post: post(18731, thread: 18722), matches: 1)
        XCTAssertEqual(thread.jump, PostJump(channel: 649, post: 18731, root: 18722))
        XCTAssertEqual(SearchHit(channel: 649, title: "UI/UX", oldChannelId: 3, post: post(18715, thread: nil), matches: 1).jump,
                       PostJump(channel: 649, post: 18715))
        XCTAssertNil(SearchHit(channel: 649, title: "UI/UX", oldChannelId: 3, post: nil, matches: 1).jump)
    }

    // MARK: a post's tasks (MB-618)

    /// a typed post as core sends it: `about` the tasks it's about, its own first, then those its words name (MB-618),
    /// each with its summary in Linked
    private func post(item: Int?, items: [Int]) throws -> Message {
        let about = (item.map { [$0] } ?? []) + items.filter { $0 != item }
        let summaries: [[String: Any]] = about.map { n in
            ["id": "task_\(n)", "ref": "MB-\(n)", "title": "Task \(n)",
             "state": ["name": n == 612 ? "Done" : "In progress", "category": n == 612 ? "CATEGORY_DONE" : "CATEGORY_ACTIVE"]]
        }
        var extra: [String: Any] = ["tasks": about.map { Typed.id("task", $0) }]
        if let item { extra["item"] = ["task": Typed.id("task", item)] }     // its own, first in `tasks` too
        let p = Typed.post(19164, channel: 2141, author: 2, text: "MB-611 and MB-612", extra: extra)
        let l = Typed.linked(channels: [Typed.channelSummary(2141, title: "Projects UI design")], tasks: summaries)
        return try XCTUnwrap(V1Models.message(try BoardV1.decode(V1Models.TypedPost.self, from: Typed.json(p)), activity: nil,
                                              linked: Linked(try BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json(l)))))
    }

    /// three tasks: a chip each, in core's order (its task_id's, then those its text names), none behind "+N"
    func testThreeTasksAreThreeChips() throws {
        let m = try post(item: 610, items: [610, 611, 612])
        let chips = PostTask.chips(on: m, channelTask: nil)
        XCTAssertEqual(chips.map(\.ref), ["MB-610", "MB-611", "MB-612"])
        let split = PostChips.split(chips)
        XCTAssertEqual(split.shown.map(\.ref), ["MB-610", "MB-611", "MB-612"])
        XCTAssertTrue(split.more.isEmpty)
        XCTAssertEqual(split.shown.map(\.isDone), [false, false, true], "a done one is drawn dimmed")
        XCTAssertEqual(split.shown.compactMap(\.link).map(\.absoluteString),
                       ["pointman://item/MB-610", "pointman://item/MB-611", "pointman://item/MB-612"])
    }

    /// five: four chips at most and "+1"; on a line that holds three, "+2" with the last two; never none
    func testFiveTasksAreAtMostFourChipsAndTheRestMore() throws {
        let chips = PostTask.chips(on: try post(item: nil, items: [611, 612, 613, 614, 615]), channelTask: nil)
        let wide = PostChips.split(chips)
        XCTAssertEqual(wide.shown.map(\.ref), ["MB-611", "MB-612", "MB-613", "MB-614"])
        XCTAssertEqual(wide.more.map(\.ref), ["MB-615"])
        let narrow = PostChips.split(chips, fitting: 3)
        XCTAssertEqual(narrow.shown.map(\.ref), ["MB-611", "MB-612", "MB-613"])
        XCTAssertEqual(narrow.more.map(\.ref), ["MB-614", "MB-615"])
        XCTAssertEqual(PostChips.split(chips, fitting: 0).shown.map(\.ref), ["MB-611"], "one chip, however narrow")
        XCTAssertEqual(PostTaskChip.fullWords(chips[1]), "MB-612 · Done · Task 612", "the state in words, for its help and the popover")
    }

    /// none: no chips
    func testATaskFreePostHasNoChips() throws {
        let m = try post(item: nil, items: [])
        XCTAssertTrue(m.tasks.isEmpty)
        XCTAssertTrue(PostTask.chips(on: m, channelTask: nil).isEmpty)
    }

    /// a reply in its own task's channel leaves that task off, and keeps the others it names
    func testAReplyLeavesItsChannelsTaskOff() throws {
        let own = try post(item: 610, items: [])
        XCTAssertEqual(PostTask.chips(on: own, channelTask: nil).map(\.ref), ["MB-610"])
        XCTAssertTrue(PostTask.chips(on: own, channelTask: "item_610").isEmpty, "a reply about its thread's own task")
        let named = try post(item: 610, items: [610, 611])
        XCTAssertEqual(PostTask.chips(on: named, channelTask: "item_610").map(\.ref), ["MB-611"], "its thread's task off, the named one on")
    }

    // MARK: renders

    /// Needs you on the iPhone (its rows open their posts; a record's agent its profile) and a channel's posts (the poster
    /// opens their profile, the chip its task, the quote the post it answers, an @name its profile), light and dark, as the
    /// simulator draws them. PNGs in REFPOSTS_RENDER_DIR (TEST_RUNNER_REFPOSTS_RENDER_DIR), else tmp.
    func testRenderNeedsYouAndAPost() async throws {
        let dir = ProcessInfo.processInfo.environment["REFPOSTS_RENDER_DIR"].map { URL(fileURLWithPath: $0) }
            ?? FileManager.default.temporaryDirectory
        let now = Date().timeIntervalSince1970
        let model = AppModel()
        func member(_ id: Int, _ handle: String, _ name: String, kind: String = "agent") throws -> Member {
            try API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: ["id": id, "handle": handle, "name": name, "kind": kind]))
        }
        let james = try member(9, "james", "James", kind: "human"), loupe = try member(6, "loupe", "Loupe")
        let shipwright = try member(3, "shipwright", "Shipwright")
        model.me = james
        model.members = [james, loupe, shipwright]
        Directory.shared.learn(members: model.members)
        func message(_ id: Int, by: Member, _ body: String, ago: Double) -> Message {
            Message(id: id, oldChannelId: 3, channelId: 2141, author: by, body: body, kind: "message", meta: [:], createdAt: now - ago,
                    editedAt: nil, deleted: false, replyCount: 0, lastReplyAt: nil, attachments: [], attachmentCount: 0,
                    reactions: [], mentions: [])
        }
        let ask = message(18722, by: loupe, "@james the sidebar's @N now opens your mentions: can you look before I ship it?", ago: 900)
        let needs = [NeedsYouItem(kind: "question", message: ask, channel: ChannelRef(id: 2141, title: "Projects UI design"),
                                  oldChannel: oldChannelBrief(id: 3, name: "mb-projects", kind: "channel"))]
        let record = NeedRecord(id: "mac-m4/sessions/refposts/1", state: "blocked", kind: "permission", app: "claude-code",
                                title: "Run xcodebuild", msg: "refposts asks to run the iOS tests under the heavy lock.",
                                version: 1, updatedAt: now - 300)
        var reply = message(18725, by: james, "Looking now. Does @refcards's picker open from a sheet too?", ago: 600)
        reply.replyTo = 18722
        reply.replyQuote = ReplyQuote(id: 18722, handle: "loupe", name: "Loupe", text: ask.body)
        var chip = message(18731, by: shipwright, "MB-611's shape is in: each count says which posts it counts.", ago: 120)
        chip.task = PostTask(id: "item_611", ref: "MB-611", title: "Every reference carries its object", state: "In progress",
                             category: "active")
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        func shoot<V: View>(_ name: String, _ view: V) async throws {
            for scheme in [ColorScheme.light, .dark] {
                let window = UIWindow(windowScene: scene)
                window.windowLevel = .alert + 1
                window.overrideUserInterfaceStyle = scheme == .dark ? .dark : .light
                window.rootViewController = UIHostingController(rootView: view.environment(model))
                window.makeKeyAndVisible()
                try await Task.sleep(for: .seconds(1))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                window.isHidden = true
                let url = dir.appendingPathComponent("\(name)-\(scheme == .dark ? "dark" : "light").png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
        try await shoot("refposts-needs-you", NavigationStack {
            List {
                Section("Needs you") {
                    ForEach(needs) { NeedsYouRow(item: $0) }
                    NeedsRecordRow(record: record) { _ in }
                }
            }
            .navigationTitle("Inbox")
        })
        try await shoot("refposts-post", NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    MessageRow(message: ask, inChannel: true)
                    MessageRow(message: reply, inChannel: true, quote: reply.replyQuote)
                    MessageRow(message: chip, inChannel: true)
                    ChannelStatusLines(lines: [StatusLine(handle: "loupe", name: "Loupe", state: "waiting", since: now - 1800,
                                                         waitingOn: ["Ref Cards", "Ref Posts"], waitingOnHandles: ["refcards", "refposts"])])
                }
            }
            .navigationTitle("Projects UI design")
            .navigationBarTitleDisplayMode(.inline)
        })
        // a post naming two tasks (MB-618), one of them done, and one naming five: as many as the line holds, then "+N"
        var two = message(19164, by: loupe, "MB-618's apps half: the chips for MB-611 and MB-612, as core's items list them.", ago: 300)
        two.items = [PostTask(id: "item_618", ref: "MB-618", title: "A post is about every task it names", state: "In progress", category: "active"),
                     PostTask(id: "item_611", ref: "MB-611", title: "Every reference carries its object", state: "In review", category: "review"),
                     PostTask(id: "item_612", ref: "MB-612", title: "Node stalls on a Documents prompt", state: "Done", category: "done")]
        var five = message(19166, by: shipwright, "Released with MB-611, MB-612, MB-615, MB-616 and MB-617.", ago: 60)
        five.items = [611, 612, 615, 616, 617].map {
            PostTask(id: "item_\($0)", ref: "MB-\($0)", title: "Task \($0)", state: "In progress", category: "active")
        }
        try await shoot("refposts-tasks", NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    MessageRow(message: two, inChannel: true)
                    MessageRow(message: five, inChannel: true)
                }
            }
            .navigationTitle("Projects UI design")
            .navigationBarTitleDisplayMode(.inline)
        })
    }
}

/// What a post links outside Pointman (EXT-83; James, channel 6914 [21132]): a chip each, after its tasks' in one row,
/// titled as its pill would be when an extension knows the link (a Spacesheep page), else by its host and path; and
/// robots (James, [21169]: @board, @mac, an extension's own account such as @spacesheep) marked and listed apart.
@MainActor
final class PostLinkChipsTests: XCTestCase {
    private let spacesheep = ExtensionLinks.Rule(ext: "spacesheep", name: "Spacesheep", kind: "page",
                                                 match: "https://spacesheep.dev/@{owner}/{space}", show: ["title"])
    private let page = "https://spacesheep.dev/@james/ext-83-plan?comment=c_12"

    /// A post from @spacesheep as core sends it: two tasks, its page, and a link that isn't https (which it never sends).
    private func typed() throws -> Message {
        let tasks: [[String: Any]] = [83, 618].map { n in
            ["id": "task_\(n)", "ref": n == 83 ? "EXT-83" : "MB-618", "title": "Task \(n)",
             "state": ["name": "In progress", "category": "CATEGORY_ACTIVE"]]
        }
        let p = Typed.post(21200, channel: 6914, author: 7, text: "A comment on EXT-83's plan", extra: [
            "tasks": [Typed.id("task", 83), Typed.id("task", 618)],
            "links": [page, "http://example.com/plain"]])
        let l = Typed.linked(members: [Typed.james, Typed.member(7, "spacesheep", name: "Spacesheep", kind: "robot")],
                             channels: [Typed.channelSummary(6914, title: "spacesheep ext")], tasks: tasks)
        return try XCTUnwrap(V1Models.message(try BoardV1.decode(V1Models.TypedPost.self, from: Typed.json(p)), activity: nil,
                                              linked: Linked(try BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json(l)))))
    }

    /// its tasks from `tasks`, its https links from `links`, and its author a robot
    func testAPostsTasksAndLinks() throws {
        let m = try typed()
        XCTAssertEqual(m.items?.map(\.ref), ["EXT-83", "MB-618"])
        XCTAssertEqual(m.links, [page], "only https links")
        XCTAssertEqual(m.author?.isRobot, true)
        XCTAssertEqual(m.author?.isAgent, false)
        XCTAssertEqual(PostChip.on(m, channelTask: nil).map(\.id), ["task item_83", "task item_618", "link \(page)"],
                       "the links after the tasks, in one row")
        let split = PostChips.split(PostChip.on(m, channelTask: nil), fitting: 2)
        XCTAssertEqual(split.more.map(\.id), ["link \(page)"], "past what the line holds, behind +N as a task would be")
        var gone = Message(id: m.id, oldChannelId: m.oldChannelId, channelId: m.channelId, author: m.author, body: "", kind: m.kind, meta: [:],
                       createdAt: m.createdAt, editedAt: nil, deleted: true, replyCount: 0, lastReplyAt: nil, attachments: [],
                       attachmentCount: 0, reactions: [], mentions: [])
        gone.links = m.links
        XCTAssertTrue(PostChip.on(gone, channelTask: nil).isEmpty, "none on a deleted post")
    }

    /// a Spacesheep page says what its pill says; any other link its host and path
    func testALinkChipsTitle() {
        let known = PostLinkChip.label(page, rules: [spacesheep])
        XCTAssertEqual(known.title, "ext-83-plan")
        XCTAssertEqual(known.ext?.name, "Spacesheep")
        XCTAssertNil(PostLinkChip.label(page, rules: []).ext, "no node runs Spacesheep: a plain link")
        XCTAssertEqual(PostLinkChip.label(page, rules: []).title, "spacesheep.dev/@james/ext-83-plan")
        XCTAssertEqual(PostLinkChip.place("https://example.com/"), "example.com")
        XCTAssertEqual(PostLinkChip.place("https://example.com/docs/setup/?a=1#b"), "example.com/docs/setup")
        XCTAssertEqual(PostLinkChip.place("https://developer.apple.com/documentation/swiftui/viewthatfits"),
                       "developer.apple.com/documentation/swift…", "at most 40 characters")
    }

    /// a robot from ListMembers: its kind and the extension it's the account of
    func testARobotMember() throws {
        var robot = Typed.member(7, "spacesheep", name: "Spacesheep", kind: "robot")
        robot["extension"] = ["id": "spacesheep"]
        let m = V1Models.member(try BoardV1.decode(Components.Schemas.Member.self, from: Typed.json(robot)))
        XCTAssertTrue(m.isRobot)
        XCTAssertFalse(m.isAgent)
        XCTAssertEqual(m.extensionId, "spacesheep")
        XCTAssertEqual(RobotMark.words(m), "Robot · the spacesheep extension's own account")
        let board = V1Models.member(try BoardV1.decode(Components.Schemas.Member.self,
                                                       from: Typed.json(Typed.member(8, "board", name: "Board", kind: "robot"))))
        XCTAssertNil(board.extensionId)
    }

    /// the @ picker: people and agents first, as many as eight, then robots, at most three
    func testThePickerListsRobotsApart() {
        func c(_ n: Int, _ kind: String) -> MentionCandidate {
            MentionCandidate(id: n, handle: "m\(n)", name: "M\(n)", kind: kind, description: nil, lastSeen: nil, wake: nil,
                             status: nil, active: false, lastInChannel: nil, oldLastInChannel: nil, lastActive: nil)
        }
        let list = [c(1, "robot"), c(2, "agent"), c(3, "person"), c(4, "robot")] + (5...14).map { c($0, "agent") }
            + [c(15, "robot"), c(16, "robot")]
        let apart = MentionCandidate.apart(list)
        XCTAssertEqual(apart.map(\.id), [2, 3, 5, 6, 7, 8, 9, 10, 1, 4, 15])
    }

    /// A channel with @spacesheep's post (two task chips and its page's chip, BOT by its name), a person's with a plain
    /// link, and the @ picker with a robot under Robots, light and dark. PNGs in REFPOSTS_RENDER_DIR, else tmp.
    func testRenderLinkChipsAndARobot() async throws {
        let dir = ProcessInfo.processInfo.environment["REFPOSTS_RENDER_DIR"].map { URL(fileURLWithPath: $0) }
            ?? FileManager.default.temporaryDirectory
        let kept = ExtensionLinks.rules
        ExtensionLinks.rules = [spacesheep]               // as the extensions list says (never `learn`: it saves them)
        defer { ExtensionLinks.rules = kept }
        let now = Date().timeIntervalSince1970
        let model = AppModel()
        let james = Member(id: 1, handle: "james", name: "James", kind: "person", description: nil, lastSeen: now, wake: nil)
        let bot = Member(id: 7, handle: "spacesheep", name: "Spacesheep", kind: "robot", description: "Spacesheep pages",
                         lastSeen: now, wake: nil, extensionId: "spacesheep")
        let shipwright = Member(id: 3, handle: "shipwright", name: "Shipwright", kind: "agent", description: nil, lastSeen: now,
                                wake: true)
        model.me = james
        model.members = [james, bot, shipwright]
        Directory.shared.learn(members: model.members)
        func message(_ id: Int, by: Member, _ body: String, ago: Double) -> Message {
            Message(id: id, oldChannelId: 3, channelId: 6914, author: by, body: body, kind: "message", meta: [:], createdAt: now - ago,
                    editedAt: nil, deleted: false, replyCount: 0, lastReplyAt: nil, attachments: [], attachmentCount: 0,
                    reactions: [], mentions: [])
        }
        var comment = message(21200, by: bot, "James commented on **EXT-83 plan**: “Can a chip say the page's title?”", ago: 240)
        comment.items = [PostTask(id: "item_83", ref: "EXT-83", title: "Extensions post as their own account", state: "In progress",
                                  category: "active"),
                         PostTask(id: "item_618", ref: "MB-618", title: "A post is about every task it names", state: "Done",
                                  category: "done")]
        comment.links = [page]
        var plain = message(21201, by: james, "The chip for a page no extension knows: its host and path.", ago: 60)
        plain.links = ["https://developer.apple.com/documentation/swiftui/viewthatfits"]
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        for scheme in [ColorScheme.light, .dark] {
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = scheme == .dark ? .dark : .light
            window.rootViewController = UIHostingController(rootView: NavigationStack {
                VStack(alignment: .leading, spacing: 0) {
                    MessageRow(message: comment, inChannel: true)
                    MessageRow(message: plain, inChannel: true)
                    Spacer()
                    MentionSuggestions(text: .constant("@s")).padding(.horizontal)
                }
                .navigationTitle("spacesheep ext")
                .navigationBarTitleDisplayMode(.inline)
            }.environment(model))
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(1))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            let url = dir.appendingPathComponent("linkchips-post-\(scheme == .dark ? "dark" : "light").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }
}
