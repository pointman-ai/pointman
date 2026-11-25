import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Into a call with no command (VOICE-16; docs/dev/calls.md, "The apps"; huddle's brief, 21420 [21490]): the picker's
/// agents (the channel's own first, its newest ticked, at most 8), the Call button's three states, the one toggle (⇧⌘H,
/// Start a Call…) leaving, joining or asking, a row's menu item, the card's and the bar's words; and, with
/// CALL_RENDER_DIR set, the button, picker, card and bar drawn by day and by night. Against a stand-in for CallStore.
/// Compiled into the Mac's tests too.
@MainActor
final class CallStartTests: XCTestCase {
    override func tearDown() async throws {
        CallPlaces.standIn = nil
        CallStartAsks.shared.asked = nil
    }

    /// VOICE-38: a call's sound that can't start with echo cancelling starts once more without it (Bluetooth earbuds as
    /// both the microphone and the speaker: -10875 at the engine); any other failed step, or no microphone, ends it.
    func testTheSoundStartsOnceMoreWithoutEchoCancellingWhenThatFailed() {
        struct Failed: Error, Equatable { let code: Int }
        /// one start: the steps `failing` names fail on the try with that echo cancelling; what was asked, in order
        func start(mic: Bool = true, failing: [Bool: String]) -> (asked: [String], failure: (step: String, error: Error)?) {
            var asked: [String] = []
            let failure = CallSoundStart.tried(mic: mic, build: { echo, step in
                asked.append("build echo \(echo)")
                for s in [CallSoundStart.echoCancelling, "the speaker", "the microphone", CallSoundStart.engine] {
                    step = s
                    if failing[echo] == s { throw Failed(code: echo ? -10875 : -1) }
                }
            }, unbuild: { asked.append("unbuild") }, retrying: { step, error in asked.append("retrying after \(step) \((error as? Failed)?.code ?? 0)") })
            return (asked, failure)
        }

        // it starts: one build, nothing else
        var r = start(failing: [:])
        XCTAssertEqual(r.asked, ["build echo true"])
        XCTAssertNil(r.failure)

        // the engine won't start with echo cancelling on (the earbuds): taken down, built again without it, and it starts
        r = start(failing: [true: CallSoundStart.engine])
        XCTAssertEqual(r.asked, ["build echo true", "retrying after the sound engine -10875", "unbuild", "build echo false"])
        XCTAssertNil(r.failure)

        // turning echo cancelling on fails: the same
        r = start(failing: [true: CallSoundStart.echoCancelling])
        XCTAssertEqual(r.asked, ["build echo true", "retrying after echo cancelling -10875", "unbuild", "build echo false"])
        XCTAssertNil(r.failure)

        // it fails without echo cancelling too: once more only, and the second failure is the one said
        r = start(failing: [true: CallSoundStart.engine, false: CallSoundStart.engine])
        XCTAssertEqual(r.asked, ["build echo true", "retrying after the sound engine -10875", "unbuild", "build echo false"])
        XCTAssertEqual(r.failure?.step, CallSoundStart.engine)
        XCTAssertEqual(r.failure?.error as? Failed, Failed(code: -1))

        // the speaker or the microphone failing isn't echo cancelling's doing: not tried again
        for step in ["the speaker", "the microphone"] {
            r = start(failing: [true: step])
            XCTAssertEqual(r.asked, ["build echo true"], step)
            XCTAssertEqual(r.failure?.step, step)
            XCTAssertEqual(r.failure?.error as? Failed, Failed(code: -10875))
        }

        // no microphone (refused): echo cancelling was never on, so a failed engine is said as it is
        r = start(mic: false, failing: [true: CallSoundStart.engine])
        XCTAssertEqual(r.asked, ["build echo true"])
        XCTAssertEqual(r.failure?.step, CallSoundStart.engine)
    }

    static func member(_ id: Int, _ handle: String, _ name: String, _ kind: String = "agent", session: Bool = false) -> Member {
        var m = Member(id: id, handle: handle, name: name, kind: kind, description: nil, lastSeen: nil, wake: nil)
        if session { m.session = MemberSession(status: "idle", open: true, cwd: "~/Documents", machine: "mac-m4", seen: nil, parent: "loupe") }
        return m
    }

    static func post(_ id: Int, by author: Member, at: Double = 100, deleted: Bool = false) -> Message {
        Message(id: id, oldChannelId: 29, channelId: 21420, author: author, body: "words", kind: "message", meta: [:], createdAt: at,
                editedAt: nil, deleted: deleted, replyCount: 0, lastReplyAt: nil, attachments: [], attachmentCount: 0, reactions: [],
                mentions: [])
    }

    static let james = member(9, "james", "James", "human")
    static let loupe = on(member(16, "loupe", "Loupe"), "mac-m4")
    static let cairn = on(member(17, "cairn", "Cairn"), "mac-m4")
    static let voicelab = on(member(18, "voicelab", "Voicelab"), "nixos")
    static let shipwright = on(member(19, "shipwright", "Shipwright"), "jamess-macbook-air")

    /// an agent on its machine (VOICE-23: any machine's agent comes into a call)
    static func on(_ m: Member, _ machine: String) -> Member {
        var m = m
        m.machine = machine
        return m
    }
    static let mac = member(20, "mac", "Mac", "robot")
    static let helper = member(21, "callview", "callview", session: true)
    static let board = member(22, "board", "Board", "robot")

    static func model() -> AppModel {
        let model = AppModel()
        model.me = james
        model.members = [james, loupe, cairn, voicelab, shipwright, mac, helper, board]
        return model
    }

    // MARK: who to bring in

    func testTheChannelsAgentsComeFirstNewestFirstThenTheOthersByName() {
        let posts = [Self.post(1, by: Self.cairn, at: 10), Self.post(2, by: Self.james, at: 20), Self.post(3, by: Self.loupe, at: 30),
                     Self.post(4, by: Self.cairn, at: 40), Self.post(5, by: Self.mac, at: 50), Self.post(6, by: Self.voicelab, at: 60, deleted: true),
                     Self.post(7, by: Self.helper, at: 70)]
        let rows = CallStartList.rows(posts: posts, members: Self.model().members)
        // the channel's: a helper's session that posted here too; not people, robots, @mac or a deleted post's author
        XCTAssertEqual(rows.map(\.member.handle), ["callview", "cairn", "loupe", "shipwright", "voicelab"])
        XCTAssertEqual(rows.map { $0.here != nil }, [true, true, true, false, false])
        XCTAssertEqual(rows[1].here, Date(timeIntervalSince1970: 40))           // when it last posted here
        // the channel's newest three ticked as it opens
        XCTAssertEqual(CallStartList.firstPicks(rows), [21, 17, 16])
        // a channel no agent has posted in: none ticked, every agent there by name (no sessions)
        let none = CallStartList.rows(posts: [Self.post(1, by: Self.james)], members: Self.model().members)
        XCTAssertEqual(none.map(\.member.handle), ["cairn", "loupe", "shipwright", "voicelab"])
        XCTAssertEqual(CallStartList.firstPicks(none), [])
    }

    func testPicksAreTickedInOrderAndStopAtEight() {
        XCTAssertEqual(CallStartList.toggle(16, in: []), [16])
        XCTAssertEqual(CallStartList.toggle(17, in: [16]), [16, 17])
        XCTAssertEqual(CallStartList.toggle(16, in: [16, 17]), [17])
        let eight = Array(1...8)
        XCTAssertNil(CallStartList.toggle(9, in: eight))                     // StartCall takes at most 8 (calls_service.proto)
        XCTAssertEqual(CallStartList.toggle(3, in: eight), [1, 2, 4, 5, 6, 7, 8])
    }

    // MARK: the button and the toggle

    func testTheButtonSaysCallJoinOrInTheCall() {
        let calls = CallsStandIn()
        XCTAssertEqual(CallButtonState(channel: 21420, calls: nil), .start)
        XCTAssertEqual(CallButtonState(channel: 21420, calls: calls), .start)
        calls.add(CallsStandIn.live("call_3", channel: 21420))
        XCTAssertEqual(CallButtonState(channel: 21420, calls: calls), .join("call_3"))
        XCTAssertEqual(CallButtonState(channel: 21420, calls: calls).title, "Join")
        XCTAssertEqual(CallButtonState(channel: 17032, calls: calls), .start)  // another channel's call
        calls.mineId = "call_3"
        guard case .open(let mine) = CallButtonState(channel: 21420, calls: calls) else { return XCTFail("not in it") }
        XCTAssertEqual(mine.id, "call_3")
        XCTAssertEqual(CallButtonState(channel: 21420, calls: calls).title, "In the Call")
        calls.calls["call_3"]?.phase = .starting                            // its node hasn't taken it yet: still this device's
        guard case .open(let starting) = CallButtonState(channel: 21420, calls: calls) else { return XCTFail("not mine while starting") }
        XCTAssertEqual(starting.phase, .starting)
        calls.calls["call_3"]?.phase = .live
        // an ended call is no call: Call again
        calls.calls["call_3"]?.phase = .ended
        calls.mineId = nil
        XCTAssertEqual(CallButtonState(channel: 21420, calls: calls), .start)
    }

    func testTheToggleLeavesJoinsOrAsks() async throws {
        let model = Self.model()
        let calls = CallsStandIn()
        CallPlaces.standIn = calls
        var asked = 0
        // no call here: the picker
        XCTAssertEqual(CallToggle.title(channel: 21420, calls: calls), "Start a Call…")
        CallToggle.run(channel: 21420, model: model) { asked += 1 }
        XCTAssertEqual(asked, 1)
        // no channel open, no call: nothing
        CallToggle.run(channel: nil, model: model) { asked += 1 }
        XCTAssertEqual(asked, 1)
        // a live call here: join it
        calls.add(CallsStandIn.live("call_3", channel: 21420))
        XCTAssertEqual(CallToggle.title(channel: 21420, calls: calls), "Join the Call")
        CallToggle.run(channel: 21420, model: model) { asked += 1 }
        try await until { calls.asked == ["join call_3"] }
        XCTAssertEqual(calls.mineId, "call_3")
        // in it: leave, from any channel or none
        XCTAssertEqual(CallToggle.title(channel: nil, calls: calls), "Leave the Call")
        CallToggle.run(channel: nil, model: model) { asked += 1 }
        try await until { calls.asked.last == "leave" }
        XCTAssertNil(calls.mineId)
        XCTAssertEqual(asked, 1)
        // a join core refuses: said, as LoadFailure says it
        calls.fails = Refused()
        CallToggle.run(channel: 21420, model: model) { asked += 1 }
        try await until { model.notice?.hasPrefix("Couldn't join the call") == true }
    }

    /// CallStore's calls as the views see them: handles for `mem_N`, its phase and end in words.
    func testTheStoresCallsInHandles() {
        let model = Self.model()
        var call = CallState(id: "call_5", channel: 21420, machine: "mac-m4", state: .live, startedBy: "mem_9", startedAt: Date(),
                             members: [.init(member: "mem_9"), .init(member: "mem_16", agent: true, muted: true, hand: true)],
                             joined: ["mem_9", "mem_16"], agents: ["mem_16", "mem_17", "mem_99"], post: 900)
        model.calls.take(call)
        let live = model.callPlace?.live(channel: 21420)
        XCTAssertEqual(live?.id, "call_5")
        XCTAssertEqual(live?.phase, .live)
        XCTAssertEqual(live?.members, [.init(handle: "james"), .init(handle: "loupe", agent: true, muted: true, hand: true)])
        XCTAssertEqual(live?.agents, ["loupe", "cairn", "mem_99"])            // one the board doesn't know keeps its id
        XCTAssertEqual(live?.post, 900)
        XCTAssertEqual(CallButtonState(channel: 21420, calls: model.callPlace), .join("call_5"))
        call.state = .ended
        call.endReason = .ended
        call.endedBy = "mem_9"
        call.members = []
        model.calls.take(call)
        XCTAssertNil(model.callPlace?.live(channel: 21420))
        let ended = model.callPlace?.call("call_5")
        XCTAssertEqual(ended?.phase, .ended)
        XCTAssertEqual(ended?.endReason, "ended")
        XCTAssertEqual(ended?.endedBy, "james")
        XCTAssertEqual(ended?.joined, ["james", "loupe"])
        XCTAssertEqual(CallButtonState(channel: 21420, calls: model.callPlace), .start)
    }

    func testARowsMenuAsksForThePickerOnTheRoot() async throws {
        let model = Self.model()
        let calls = CallsStandIn()
        CallPlaces.standIn = calls
        CallStartAsks.shared.ask(21420, model: model)
        XCTAssertEqual(CallStartAsks.shared.asked?.channel, 21420)
        CallStartAsks.shared.asked = nil
        calls.add(CallsStandIn.live("call_4", channel: 1018))
        CallStartAsks.shared.ask(1018, model: model)                       // a live call: joined, no picker
        XCTAssertNil(CallStartAsks.shared.asked)
        try await until { calls.asked == ["join call_4"] }
    }

    // MARK: words

    // MARK: VOICE-29: agents from any machine, calls an agent starts

    /// Every agent on any machine is offered, each with where it runs (VOICE-23); the typed Member says it.
    func testThePickerSaysEachAgentsMachine() throws {
        let rows = CallStartList.rows(posts: [Self.post(1, by: Self.voicelab, at: 10)], members: Self.model().members)
        XCTAssertEqual(rows.map(\.member.handle), ["voicelab", "cairn", "loupe", "shipwright"])       // none left out
        XCTAssertEqual(rows.map { CallStartList.subtitle($0.member) },
                       ["@voicelab · nixos", "@cairn · mac-m4", "@loupe · mac-m4", "@shipwright · jamess-macbook-air"])
        XCTAssertEqual(CallStartList.subtitle(Self.helper), "@callview · mac-m4")                       // a session: its own
        XCTAssertEqual(CallStartList.subtitle(Self.member(30, "nomad", "Nomad")), "@nomad")             // nowhere said
        let typed = try BoardV1.decode(Components.Schemas.Member.self, from: Data(#"""
            {"id": "mem_18", "handle": "voicelab", "name": "Voicelab", "kind": "KIND_AGENT", "machine": {"name": "nixos"}}
            """#.utf8))
        XCTAssertEqual(V1Models.member(typed).machine, "nixos")
    }

    /// An agent that began as a session and was registered since (@boardsmith: core still gives it its session) is an
    /// agent: in the picker, its wake read from the registry. A session that isn't registered stays out (MB-687; James,
    /// 21258 [24048]: "boardsmith didn't appear in the list of agents").
    func testARegisteredAgentWithASessionIsOffered() throws {
        func typed(_ id: Int, _ handle: String) throws -> Components.Schemas.Member {
            try BoardV1.decode(Components.Schemas.Member.self, from: Data(#"""
                {"id": "mem_\#(id)", "handle": "\#(handle)", "name": "\#(handle)", "kind": "KIND_AGENT",
                 "machine": {"name": "mac-m4"}, "session": {"machine": {"name": "mac-m4"}, "folder": "/Users/jamesbriggs/Documents/message-board",
                 "open": true, "parent": {"id": "mem_3"}, "agent": {"id": "mem_\#(id)"}}}
                """#.utf8))
        }
        let registry = ["boardsmith": BoardV1.Agent(id: "mem_44", handle: "boardsmith", name: "Boardsmith", wakes: true)]
        let boardsmith = V1Models.member(try typed(44, "boardsmith"), agents: registry)
        let stray = V1Models.member(try typed(45, "claude-7f3a"), agents: registry)
        XCTAssertFalse(boardsmith.isSession, "registered: an agent")
        XCTAssertEqual(boardsmith.wake, true, "its wake from the registry")
        XCTAssertTrue(stray.isSession, "not registered: a session of its own")
        XCTAssertEqual(CallStartList.rows(posts: [], members: [boardsmith, stray]).map(\.member.handle), ["boardsmith"])
        XCTAssertNil(V1Models.member(try typed(46, "nobody"), agents: nil).registered, "no registry, nothing known: not said")
    }

    /// An agent's call: waiting for a person while none is in it, the agent's face among those asked; ended with nobody
    /// having come, "nobody joined" (VOICE-25).
    func testAnAgentsCallWaitsThenSaysNobodyJoined() {
        let model = Self.model()
        var call = CallState(id: "call_8", channel: 21420, machine: "mac-m4", state: .live, startedBy: "mem_16", startedAt: Date(),
                             members: [], joined: [], agents: ["mem_17"], post: 950)
        model.calls.take(call)
        var look = try! XCTUnwrap(model.callPlace?.live(channel: 21420))
        XCTAssertEqual(look.startedBy, "loupe")
        XCTAssertTrue(look.startedByAgent)
        XCTAssertTrue(look.waiting)
        XCTAssertEqual(look.asked, ["loupe", "cairn"])                       // the starter's seat joins once its turn ends
        XCTAssertEqual(CallWords.waiting(look, model: model), "Loupe is waiting for someone to join, up to 10 min")
        XCTAssertEqual(CallButtonState(channel: 21420, calls: model.callPlace), .join("call_8"))
        // the agent's in, and still no person: waiting
        call.members = [.init(member: "mem_16", agent: true)]
        call.joined = ["mem_16"]
        model.calls.take(call)
        look = try! XCTUnwrap(model.callPlace?.live(channel: 21420))
        XCTAssertTrue(look.waiting)
        XCTAssertEqual(look.asked, ["cairn"])
        // a person came: not waiting any more
        call.members.append(.init(member: "mem_9"))
        call.joined.append("mem_9")
        model.calls.take(call)
        XCTAssertFalse(try! XCTUnwrap(model.callPlace?.live(channel: 21420)).waiting)
        // ended EMPTY with no person ever in: nobody joined; with one who left: everyone left
        call.state = .ended
        call.endReason = .empty
        call.members = []
        call.joined = ["mem_16"]
        model.calls.take(call)
        var ended = try! XCTUnwrap(model.callPlace?.call("call_8"))
        XCTAssertFalse(ended.personJoined)
        XCTAssertEqual(CallWords.ended(ended, model: model), "nobody joined")
        call.joined = ["mem_16", "mem_9"]
        model.calls.take(call)
        ended = try! XCTUnwrap(model.callPlace?.call("call_8"))
        XCTAssertEqual(CallWords.ended(ended, model: model), "everyone left")
        // a person's own call is never "waiting"
        let mine = CallState(id: "call_9", channel: 17032, machine: "mac-m4", state: .live, startedBy: "mem_9", members: [], post: 960)
        model.calls.take(mine)
        XCTAssertFalse(try! XCTUnwrap(model.callPlace?.live(channel: 17032)).waiting)
    }

    /// An agent's call on Needs you (core's `core/calls/call_N` record): its Join joins the call, as well as opening its
    /// card; any other record's button only opens.
    func testAnAgentsCallOnNeedsYouJoins() {
        let call = NeedRecord(id: "core/calls/call_8", state: "blocked", title: "@loupe started a call in “v1”",
                              action: NeedAction(label: "Join", open: "pointman://thread/21420?post=950"), version: 1, updatedAt: 0)
        XCTAssertEqual(call.call, "call_8")
        XCTAssertEqual(call.button?.label, "Join")
        XCTAssertNil(NeedRecord(id: "mac-m4/sessions/loupe/1", state: "blocked", version: 1, updatedAt: 0).call)
        // said as a call, calm, not blocked in red: core raises it as blocked, having no other state for it (loupe [22238])
        XCTAssertEqual(call.stateLabel, "Call")
        XCTAssertEqual(NeedsRecordRow.symbol(call), "phone.fill")
        XCTAssertEqual(NeedsRecordRow.tint(call), Tone.done)
        XCTAssertEqual(Banners.content(for: call).title, "@loupe started a call in “v1”")
        let blocked = NeedRecord(id: "mac-m4/sessions/loupe/1", state: "blocked", version: 1, updatedAt: 0)
        XCTAssertEqual(blocked.stateLabel, "Blocked")
        XCTAssertEqual(NeedsRecordRow.symbol(blocked), "pause.circle.fill")
        XCTAssertEqual(NeedsRecordRow.tint(blocked), Tone.needsYou)
        XCTAssertNil(NeedRecord(id: "core/calls", state: "blocked", version: 1, updatedAt: 0).call)
    }

    func testTheCardsAndTheBarsWords() {
        let model = Self.model()
        var call = CallsStandIn.live("call_3", channel: 21420)
        call.startedAt = Date(timeIntervalSince1970: 1000)
        XCTAssertEqual(call.length(now: Date(timeIntervalSince1970: 1372)), "6:12")
        XCTAssertEqual(call.length(now: Date(timeIntervalSince1970: 1000 + 3760)), "1:02:40")
        // an ended one's card says it in words
        call.endedAt = Date(timeIntervalSince1970: 1000 + 842)
        XCTAssertEqual(call.spoken(), "14 min")
        call.endedAt = Date(timeIntervalSince1970: 1000 + 3760)
        XCTAssertEqual(call.spoken(), "1 h 3 min")
        call.endedAt = Date(timeIntervalSince1970: 1000 + 40)
        XCTAssertEqual(call.spoken(), "40 s")
        call.endedAt = nil
        XCTAssertEqual(CallWords.speaking(call, ["loupe"], model: model), "Loupe is speaking")
        XCTAssertEqual(CallWords.speaking(call, ["james"], model: model), "You are speaking")
        XCTAssertEqual(CallWords.speaking(call, ["loupe", "cairn"], model: model), "Loupe and Cairn are speaking")
        XCTAssertEqual(CallWords.speaking(call, [], model: model), "3 in the call")
        XCTAssertEqual(CallWords.names(["james", "loupe", "cairn"], model: model), "You, Loupe and Cairn")
        XCTAssertEqual(CallWords.names(["nobody"], model: model), "@nobody")
        call.phase = .ended
        call.endReason = "ended"
        call.endedBy = "james"
        XCTAssertEqual(CallWords.ended(call, model: model), "ended by you")
        call.endedBy = "loupe"
        XCTAssertEqual(CallWords.ended(call, model: model), "ended by Loupe")
        call.endReason = "empty"
        XCTAssertEqual(CallWords.ended(call, model: model), "everyone left")
        call.endReason = "error"
        call.joined = []                                                    // nobody ever in: no machine took it
        XCTAssertEqual(CallWords.ended(call, model: model), "couldn't start on mac-m4")
        call.joined = ["james"]
        XCTAssertEqual(CallWords.ended(call, model: model), "stopped: mac-m4 couldn't keep it")
        call.endReason = "shutdown"
        XCTAssertEqual(CallWords.ended(call, model: model), "mac-m4 went offline")     // VOICE-48: which machine
        call.machine = nil
        XCTAssertEqual(CallWords.ended(call, model: model), "its machine went offline")
    }

    func testTheCardIsTheCallsOwnPostAndAShownPostSaysSo() {
        let model = Self.model()
        let calls = CallsStandIn()
        CallPlaces.standIn = calls
        var call = CallsStandIn.live("call_3", channel: 21420)
        call.post = 900
        calls.add(call)
        XCTAssertEqual(model.callPlace?.call("call_3")?.post, 900)        // the card: post_900; post_901 was shown in it
        XCTAssertNil(model.callPlace?.call("call_9"))                      // not known yet: the card asks core (load)
    }

    private func until(_ done: @escaping () -> Bool, _ line: UInt = #line) async throws {
        for _ in 0..<100 where !done() { try await Task.sleep(for: .milliseconds(20)) }
        XCTAssertTrue(done(), "never", line: line)
    }

    // MARK: renders

    /// The button, the picker, the card (live, ended) and the bar, by day and by night, as PNGs in CALL_RENDER_DIR
    /// (TEST_RUNNER_CALL_RENDER_DIR on the iPhone), `callstart-*`. Skipped without it.
    func testRenderTheWayIn() async throws {
        guard let dir = ProcessInfo.processInfo.environment["CALL_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("CALL_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let model = Self.model()
        model.oldChannels = [try API.decoder.decode(oldChannel.self, from: JSONSerialization.data(withJSONObject: [
            "id": 29, "name": "pm-voice", "kind": "channel", "created_at": 1, "unread": 0, "last_read": 0, "mentions": 0, "title": "pm-voice"]))]
        let posts = [Self.post(1, by: Self.loupe, at: Date().timeIntervalSince1970 - 420), Self.post(2, by: Self.cairn, at: Date().timeIntervalSince1970 - 300),
                     Self.post(3, by: Self.voicelab, at: Date().timeIntervalSince1970 - 360)]
        let channel = try API.decoder.decode(Channel.self, from: JSONSerialization.data(withJSONObject: [
            "id": 21420, "channel_id": 29, "title": "v1", "created_at": 1, "kind": "message", "last_post_at": 100, "reply_count": 9,
            "unread": 0, "mentions": 0, "preview": "", "attachments": [], "attachment_count": 0]))
        model.channelCache[21420] = ChannelDetail(channel: channel, posts: posts)
        let calls = CallsStandIn()
        CallPlaces.standIn = calls
        var live = CallsStandIn.live("call_3", channel: 21420)
        live.post = 900
        live.startedAt = Date().addingTimeInterval(-372)
        live.machine = "mac-m4"
        live.members[2].hand = true
        calls.add(live)
        var ended = CallsStandIn.live("call_2", channel: 21420)
        ended.phase = .ended
        ended.post = 800
        ended.startedAt = Date().addingTimeInterval(-3600)
        ended.endedAt = Date().addingTimeInterval(-3600 + 842)
        ended.endReason = "ended"
        ended.endedBy = "james"
        ended.members = []
        ended.joined = ["james", "loupe", "cairn"]
        calls.add(ended)
        calls.speaking = ["loupe"]
        var card = Self.post(900, by: Self.james)
        card.call = "call_3"
        var endedCard = Self.post(800, by: Self.james)
        endedCard.call = "call_2"
        // its transcript as core adds it to the card (calls.py's transcript): a lines list, `speaker: words`, the first 12
        // shown, then "Show all"
        let said = [("loupe", "Kokoro, by a long way. I've put both voices on screen, with Orpheus beside them."),
                    ("james", "And does it sound as good on the phone?"), ("cairn", "On AirPods, yes. On the speaker it's thinner."),
                    ("loupe", "First audio is 0.1 s for Kokoro, 0.2 for Orpheus."), ("james", "Kokoro then. Cairn, can you file it?"),
                    ("cairn", "Filed as VOICE-18, under the engine."), ("james", "Thanks. Anything else before we stop?"),
                    ("loupe", "Only the barge-in timing: 0.24 s, inside Spark's rule."), ("cairn", "That's fine for tonight."),
                    ("james", "Good."), ("loupe", "I'll post the bench in the thread."), ("cairn", "And I'll review it."),
                    ("james", "Talk tomorrow."), ("loupe", "Bye."), ("cairn", "Bye.")]
        let lines = said.enumerated().map { i, line -> String in
            let at = ISO8601DateFormatter().string(from: Date().addingTimeInterval(-3600 + Double(i) * 50))
            let name = Self.model().members.first { $0.handle == line.0 }?.name ?? line.0
            return #"{"id": "cap_\#(i)", "title": "\#(name): \#(line.1)", "avatar": "\#(line.0)", "at": "\#(at)"}"#
        }
        let transcript = PostComponents(PaneFixture.json(
            #"[{"type": "list", "id": "transcript", "style": "lines", "limit": 12, "items": [\#(lines.joined(separator: ", "))]}]"#))
        XCTAssertEqual(transcript.problems, [])
        // the ended card as a channel draws its post: the card, then its own blocks (MessageViews)
        let endedPost = VStack(alignment: .leading, spacing: Space.s) {
            CallCard(message: endedCard, call: "call_2")
            PostComponentsView(components: transcript)
        }
        // an agent's call (VOICE-25): waiting for a person, then ended with nobody having come; and its line on Needs you
        var waiting = CallsStandIn.live("call_5", channel: 21421)
        waiting.members = []
        waiting.joined = []
        waiting.agents = ["cairn"]
        waiting.startedBy = "loupe"
        waiting.startedByAgent = true
        waiting.startedAt = Date().addingTimeInterval(-42)
        waiting.post = 950
        calls.add(waiting)
        var nobody = CallsStandIn.live("call_6", channel: 21422)
        nobody.members = []
        nobody.agents = ["cairn"]
        nobody.startedBy = "loupe"
        nobody.startedByAgent = true
        nobody.phase = .ended
        nobody.endReason = "empty"
        nobody.joined = ["loupe"]
        nobody.personJoined = false
        nobody.startedAt = Date().addingTimeInterval(-1200)
        nobody.endedAt = Date().addingTimeInterval(-600)
        nobody.post = 951
        calls.add(nobody)
        var waitingCard = Self.post(950, by: Self.loupe)
        waitingCard.call = "call_5"
        var nobodyCard = Self.post(951, by: Self.loupe)
        nobodyCard.call = "call_6"
        func agentPost(_ m: Message) -> some View {               // as a channel draws it: core's words, then the card
            VStack(alignment: .leading, spacing: Space.s) {
                HStack(spacing: Space.s) {
                    Avatar(member: Self.loupe, size: 28)
                    Text("Loupe").font(.subheadline.weight(.semibold))
                    Text("AGENT").font(.caption2.weight(.semibold)).foregroundStyle(.secondary)
                }
                Text("📞 Loupe started a call")
                CallCard(message: m, call: m.call ?? "")
            }
            .frame(maxHeight: .infinity, alignment: .top)
        }
        let needsRow = NeedsRecordRow(record: NeedRecord(id: "core/calls/call_5", state: "blocked", title: "@loupe started a call in “v1”",
                                                         msg: "Join it from its card in the thread.",
                                                         action: NeedAction(label: "Join", open: "pointman://thread/21421?post=950"),
                                                         version: 1, updatedAt: Date().timeIntervalSince1970 - 42)) { _ in }
        let picking = Binding.constant(false)
        let shots: [(String, CGSize, AnyView)] = [
            ("button-call", CGSize(width: 220, height: 80), AnyView(CallButton(channel: 17032, posts: posts, picking: picking).buttonStyle(.bordered))),
            ("button-join", CGSize(width: 220, height: 80), AnyView(CallButton(channel: 21420, posts: posts, picking: picking).buttonStyle(.bordered))),
            ("picker", CGSize(width: 420, height: 520), AnyView(StartCallPicker(channel: 17032, posts: posts) {})),
            ("card-live", CGSize(width: 480, height: 220), AnyView(CallCard(message: card, call: "call_3"))),
            ("card-ended", CGSize(width: 480, height: 640), AnyView(endedPost.frame(maxHeight: .infinity, alignment: .top))),
            ("bar-sidebar", CGSize(width: 280, height: 240), AnyView(VStack { Spacer(); CallBar(place: .sidebar) })),
            ("agent-waiting", CGSize(width: 480, height: 300), AnyView(agentPost(waitingCard))),
            ("agent-nobody", CGSize(width: 480, height: 220), AnyView(agentPost(nobodyCard))),
            ("agent-needs", CGSize(width: 440, height: 150), AnyView(needsRow.frame(maxHeight: .infinity, alignment: .top))),
        ]
        for dark in [false, true] {
            calls.mineId = nil
            for (name, size, view) in shots {
                if name.hasPrefix("bar") || name == "button-join" { calls.mineId = name == "button-join" ? nil : "call_3" }
                try await render(dir, "callstart-\(name)-\(dark ? "night" : "day")", view.environment(model), size: size, dark: dark)
            }
            calls.mineId = "call_3"
            try await render(dir, "callstart-button-in-call-\(dark ? "night" : "day")",
                             CallButton(channel: 21420, posts: posts, picking: picking).buttonStyle(.bordered).environment(model),
                             size: CGSize(width: 260, height: 80), dark: dark)
            #if os(iOS)
            try await render(dir, "callstart-bar-accessory-\(dark ? "night" : "day")", CallBar(place: .accessory).environment(model),
                             size: CGSize(width: 390, height: 64), dark: dark)
            #else
            try await render(dir, "callstart-bar-pill-\(dark ? "night" : "day")", CallBar(place: .pill).environment(model),
                             size: CGSize(width: 220, height: 50), dark: dark)
            #endif
        }
    }

    #if os(iOS)
    private func render<V: View>(_ dir: URL, _ name: String, _ view: V, size: CGSize, dark: Bool) async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(origin: .zero, size: size)
        window.windowLevel = .alert + 1
        window.overrideUserInterfaceStyle = dark ? .dark : .light
        window.rootViewController = UIHostingController(rootView: view.padding(Space.m).frame(width: size.width, height: size.height)
            .background(Color(uiColor: .systemBackground)).ignoresSafeArea())     // the window's own insets drew it under its edge
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        try await Task.sleep(for: .milliseconds(700))
        let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
            window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
        }
        let url = dir.appendingPathComponent("iphone-\(name).png")
        try XCTUnwrap(image.pngData()).write(to: url)
        print("render:", url.path)
    }
    #else
    private func render<V: View>(_ dir: URL, _ name: String, _ view: V, size: CGSize, dark: Bool) async throws {
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: size.width, height: size.height), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        let host = NSHostingView(rootView: view.padding(Space.m).frame(width: size.width, height: size.height)
            .background(Color(nsColor: .windowBackgroundColor)))
        window.contentView = host
        window.orderFront(nil)
        defer { window.orderOut(nil) }
        try await Task.sleep(for: .milliseconds(700))
        host.layoutSubtreeIfNeeded()
        let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: rep)
        let url = dir.appendingPathComponent("mac-\(name).png")
        try XCTUnwrap(rep.representation(using: .png, properties: [:])).write(to: url)
        print("render:", url.path)
    }
    #endif
}

/// Core saying no to a join.
private struct Refused: LocalizedError {
    var errorDescription: String? { "You can't see that thread" }
}

/// CallStore as the views see it, kept here: what's asked of it, in order.
@MainActor @Observable
final class CallsStandIn: CallPlace {
    var calls: [String: CallLook] = [:]
    var mineId: String?
    var speaking: Set<String> = []
    var muted = false
    var handUp = false
    var asked: [String] = []
    /// what a start or a join throws, as core refusing it
    var fails: Error?

    static func live(_ id: String, channel: Int) -> CallLook {
        CallLook(id: id, channel: channel, phase: .live, machine: "mac-m4", startedAt: Date(), endedAt: nil, endReason: nil, endedBy: nil,
                 members: [.init(handle: "james"), .init(handle: "loupe", agent: true), .init(handle: "cairn", agent: true)],
                 joined: ["james", "loupe", "cairn"], agents: ["loupe", "cairn"], post: nil)
    }

    func add(_ call: CallLook) { calls[call.id] = call }

    func live(channel: Int) -> CallLook? { calls.values.first { $0.channel == channel && $0.isLive } }
    var mine: CallLook? { mineId.flatMap { calls[$0] } }
    func call(_ id: String) -> CallLook? { calls[id] }
    func load(_ id: String) async { asked.append("load \(id)") }
    func refresh(channel: Int) async { asked.append("refresh \(channel)") }

    func start(channel: Int, agents: [Int]) async throws {
        asked.append("start \(channel) \(agents)")
        if let fails { throw fails }
        let id = "call_\(calls.count + 1)"
        calls[id] = Self.live(id, channel: channel)
        mineId = id
    }

    func join(_ call: String) async throws {
        asked.append("join \(call)")
        if let fails { throw fails }
        mineId = call
    }

    func open() { asked.append("open") }
    func leave() async { asked.append("leave"); mineId = nil }
    func mute(_ on: Bool) async { asked.append("mute \(on)"); muted = on }
    func hand(_ up: Bool) async { asked.append("hand \(up)"); handUp = up }
}
