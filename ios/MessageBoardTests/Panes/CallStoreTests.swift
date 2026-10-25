import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// CallStore (Support/Calls.swift; docs/dev/calls.md; VOICE-16): starting, joining, leaving, mute and hand, Show in
/// Call and the end against a stand-in core, and the `call.*` events. Nothing here touches the board, the Keychain or
/// the microphone: core is the actor below.
@MainActor
final class CallStoreTests: XCTestCase {
    static let me = "mem_1"

    func store(_ core: StandInCalls) -> (CallStore, Opened) {
        let opened = Opened()
        let store = CallStore(api: core, me: Self.me)
        store.opener = { opened.calls.append($0.id) }
        return (store, opened)
    }

    // MARK: starting

    func testStartingALiveCallJoinsItAndOpensItsPane() async throws {
        let core = StandInCalls()
        let (calls, opened) = store(core)
        let call = try await calls.start(thread: 7, agents: ["mem_16"])
        let log = await core.log
        XCTAssertEqual(log, ["start 7 mem_16", "join call_1"], "the starter joins too: core opens a pane only for someone who joined")
        XCTAssertEqual(call.id, "call_1")
        XCTAssertEqual(calls.mine?.id, "call_1")
        XCTAssertEqual(calls.live(thread: 7)?.agents, ["mem_16"])
        XCTAssertEqual(opened.calls, ["call_1"])
        XCTAssertTrue(calls.mayOpen("call_1"))
        XCTAssertNil(calls.myMember, "not in its members until its pane attaches: the node says who's in")
    }

    func testAStartingCallIsJoinedAndOpenedOnceItsNodeTakesIt() async throws {
        let core = StandInCalls(startAs: .starting)
        let (calls, opened) = store(core)
        let call = try await calls.start(thread: 7, agents: [])
        XCTAssertEqual(call.state, .starting)
        XCTAssertEqual(calls.mine?.id, "call_1", "it's this device's from the start")
        XCTAssertEqual(opened.calls, [], "no pane for a call that isn't live: core would refuse it")
        XCTAssertFalse(calls.mayOpen("call_1"))
        calls.apply("call.updated", await core.goLive(call.id))
        try await until { opened.calls == ["call_1"] }
        let log = await core.log
        XCTAssertEqual(log, ["start 7 ", "join call_1"])
        XCTAssertEqual(opened.calls, ["call_1"])
        XCTAssertTrue(calls.mayOpen("call_1"))
    }

    func testAStartThatNoNodeTookSaysSo() async throws {
        let core = StandInCalls(startAs: .starting)
        let (calls, opened) = store(core)
        var call = try await calls.start(thread: 7, agents: [])
        call.state = .ended
        call.endReason = .error
        calls.apply("call.ended", call)
        XCTAssertNil(calls.mine)
        XCTAssertNil(calls.live(thread: 7))
        XCTAssertEqual(calls.call("call_1")?.endReason, .error)
        XCTAssertEqual(calls.failure, "The call didn't start: no machine took it.")
        XCTAssertEqual(opened.calls, [])
    }

    func testStartingWhereACallIsLiveJoinsThatOne() async throws {
        let core = StandInCalls()
        await core.has(CallState(id: "call_9", thread: 7, machine: "mac-m4"), inTheWay: true)
        let (calls, opened) = store(core)
        let call = try await calls.start(thread: 7, agents: [])
        let log = await core.log
        XCTAssertEqual(log, ["start 7 ", "join call_9"], "StartCall's 409 carries the live call")
        XCTAssertEqual(call.id, "call_9")
        XCTAssertEqual(calls.mine?.id, "call_9")
        XCTAssertEqual(opened.calls, ["call_9"])
    }

    func testStartingInYourOwnCallsThreadOpensIt() async throws {
        let core = StandInCalls()
        let (calls, opened) = store(core)
        try await calls.start(thread: 7, agents: [])
        try await calls.start(thread: 7, agents: [])
        let log = await core.log
        XCTAssertEqual(log, ["start 7 ", "join call_1"])
        XCTAssertEqual(opened.calls, ["call_1", "call_1"])
    }

    // MARK: joining and leaving

    func testJoiningAnotherCallLeavesYoursOnceItSaysYes() async throws {
        let core = StandInCalls()
        let (calls, opened) = store(core)
        try await calls.start(thread: 7, agents: [])
        await core.has(CallState(id: "call_9", thread: 8, machine: "mac-m4"))
        await core.refuse("join")
        do {
            try await calls.join("call_9")
            XCTFail("refused")
        } catch {}
        XCTAssertEqual(calls.mine?.id, "call_1", "refused, you're still in your call")
        await core.allow("join")
        try await calls.join("call_9")
        let log = await core.log
        XCTAssertEqual(log, ["start 7 ", "join call_1", "join call_9", "join call_9", "leave call_1"])
        XCTAssertEqual(calls.mine?.id, "call_9")
        XCTAssertFalse(calls.mayOpen("call_1"))
        XCTAssertTrue(calls.mayOpen("call_9"))
        XCTAssertEqual(opened.calls, ["call_1", "call_9"])
    }

    func testLeavingGoesAtOnceWhateverCoreSays() async throws {
        let core = StandInCalls()
        let (calls, _) = store(core)
        try await calls.start(thread: 7, agents: [])
        calls.heard(speaking: ["loupe"])
        await core.refuse("leave")
        await calls.leave()
        XCTAssertNil(calls.mine)
        XCTAssertEqual(calls.speaking, [])
        XCTAssertFalse(calls.mayOpen("call_1"))
        XCTAssertEqual(calls.failure?.hasPrefix("Couldn't leave the call: "), true, calls.failure ?? "")
        XCTAssertEqual(calls.live(thread: 7)?.id, "call_1", "the call goes on without you")
    }

    func testAPaneLetGoFromElsewhereAsksNothingOfCore() async throws {
        let core = StandInCalls()
        let (calls, _) = store(core)
        try await calls.start(thread: 7, agents: [])
        calls.dropped("call_2")
        XCTAssertEqual(calls.mine?.id, "call_1", "another call's pane isn't this one")
        calls.dropped("call_1")
        XCTAssertNil(calls.mine)
        XCTAssertFalse(calls.mayOpen("call_1"))
        let log = await core.log
        XCTAssertEqual(log, ["start 7 ", "join call_1"], "no LeaveCall: you switched to another device, and may still be in it")
    }

    func testARestoredCallPanelMayNotOpenUnjoined() {
        let calls = CallStore(api: StandInCalls(), me: Self.me)
        calls.apply("call.started", CallState(id: "call_3", thread: 5, machine: "mac-m4"))
        XCTAssertEqual(calls.live(thread: 5)?.id, "call_3")
        XCTAssertNil(calls.mine)
        XCTAssertFalse(calls.mayOpen("call_3"), "only a call this device joined opens a pane: no mic unasked")
    }

    // MARK: mute and hand

    func testMuteAndHandAreHereAtOnceThenOnCore() async throws {
        let core = StandInCalls()
        let (calls, _) = store(core)
        try await calls.start(thread: 7, agents: [])
        calls.apply("call.updated", await core.attach("call_1", [.init(member: Self.me), .init(member: "mem_16", agent: true)]))
        XCTAssertNotNil(calls.myMember, "its pane attached")
        await calls.mute(true)
        XCTAssertEqual(calls.myMember?.muted, true)
        await calls.hand(true)
        XCTAssertEqual(calls.myMember?.hand, true)
        XCTAssertEqual(calls.myMember?.muted, true, "a hand leaves the mute as it is")
        let log = await core.log
        XCTAssertEqual(Array(log.suffix(2)), ["update call_1 muted true", "update call_1 hand true"])
        XCTAssertEqual(calls.live(thread: 7)?.member(Self.me)?.hand, true, "the thread's card hears it too")
    }

    func testAMuteCoreRefusesGoesBack() async throws {
        let core = StandInCalls()
        let (calls, _) = store(core)
        try await calls.start(thread: 7, agents: [])
        calls.apply("call.updated", await core.attach("call_1", [.init(member: Self.me)]))
        await core.refuse("update")
        await calls.mute(true)
        XCTAssertEqual(calls.myMember?.muted, false)
        XCTAssertEqual(calls.failure?.hasPrefix("Couldn't change that in the call: "), true, calls.failure ?? "")
    }

    func testAMuteBeforeThePaneAttachesStillGoesToCore() async throws {
        let core = StandInCalls()
        let (calls, _) = store(core)
        try await calls.start(thread: 7, agents: [])
        await calls.mute(true)
        let log = await core.log
        XCTAssertEqual(log.last, "update call_1 muted true")
        XCTAssertNil(calls.myMember)
        XCTAssertNil(calls.failure)
    }

    // MARK: inviting, showing, ending

    func testInviteShowAndEndNeedACall() async throws {
        let core = StandInCalls()
        let (calls, _) = store(core)
        let acts: [() async throws -> Void] = [
            { try await calls.invite(["mem_16"]) }, { _ = try await calls.show([.init(text: .init(markdown: "x"))]) }, { try await calls.endForEveryone() },
        ]
        for act in acts {
            do {
                try await act()
                XCTFail("not in a call")
            } catch {
                XCTAssertEqual(error as? CallProblem, .notInCall)
            }
        }
        let log = await core.log
        XCTAssertEqual(log, [])
    }

    func testInviteShowAndEndForEveryone() async throws {
        let core = StandInCalls()
        let (calls, _) = store(core)
        try await calls.start(thread: 7, agents: [])
        try await calls.invite(["mem_16", "mem_17"])
        XCTAssertEqual(calls.mine?.agents, ["mem_16", "mem_17"])
        let post = try await calls.show([.init(text: .init(markdown: "Kokoro 0.1 s"))], text: "the voices")
        XCTAssertEqual(post, 501)
        try await calls.endForEveryone()
        let log = await core.log
        XCTAssertEqual(Array(log.suffix(3)), ["invite call_1 mem_16,mem_17", "show call_1 1 the voices", "end call_1"])
        XCTAssertNil(calls.mine)
        XCTAssertNil(calls.live(thread: 7))
        XCTAssertEqual(calls.call("call_1")?.endReason, .ended)
        XCTAssertEqual(calls.call("call_1")?.endedBy, Self.me)
    }

    func testNoBoardNoCall() async {
        let calls = CallStore()
        do {
            try await calls.start(thread: 7, agents: [])
            XCTFail("no board")
        } catch {
            XCTAssertEqual(error as? CallProblem, .noBoard)
        }
    }

    // MARK: what core says

    func testEventsKeepEachThreadsCallAndTheEndedOnes() {
        let calls = CallStore(api: StandInCalls(), me: Self.me)
        var call = CallState(id: "call_3", thread: 5, machine: "mac-m4", state: .starting)
        calls.apply("call.started", call)
        XCTAssertEqual(calls.live(thread: 5)?.state, .starting, "a starting call is the thread's")
        call.state = .live
        call.members = [.init(member: "mem_2")]
        call.joined = ["mem_2"]
        calls.apply("call.updated", call)
        XCTAssertEqual(calls.live(thread: 5)?.peopleIn.map(\.member), ["mem_2"])
        call.state = .ended
        call.endReason = .empty
        call.members = []
        calls.apply("call.ended", call)
        XCTAssertNil(calls.live(thread: 5))
        XCTAssertEqual(calls.ended["call_3"]?.joined, ["mem_2"], "an ended card shows who was ever in")
        XCTAssertEqual(calls.call("call_3")?.endReason, .empty)
        calls.apply("post.created", CallState(id: "call_4", thread: 6, machine: "mac-m4"))
        XCTAssertNil(calls.live(thread: 6), "only call.* events are calls'")
    }

    func testYourCallEndingLetsItGo() async throws {
        let core = StandInCalls()
        let (calls, _) = store(core)
        var call = try await calls.start(thread: 7, agents: [])
        calls.heard(speaking: ["loupe"])
        XCTAssertEqual(calls.speaking, ["loupe"])
        call.state = .ended
        call.endReason = .shutdown
        calls.apply("call.ended", call)
        XCTAssertNil(calls.mine)
        XCTAssertEqual(calls.speaking, [])
        XCTAssertFalse(calls.mayOpen("call_1"))
        XCTAssertNil(calls.failure, "a live call's end is the call view's to say, not a failure")
    }

    func testLoadAsksCoreOnceForACallItHasntSeen() async throws {
        let core = StandInCalls()
        await core.has(CallState(id: "call_9", thread: 8, machine: "mac-m4", state: .ended, endReason: .empty))
        let calls = CallStore(api: core, me: Self.me)
        await core.refuse("get")
        let failed = await calls.load("call_9")
        XCTAssertNil(failed)
        await core.allow("get")
        let first = await calls.load("call_9")
        let again = await calls.load("call_9")
        XCTAssertEqual(first?.endReason, .empty)
        XCTAssertEqual(again, first)
        let log = await core.log
        XCTAssertEqual(log, ["get call_9", "get call_9"], "refused, it's asked again; answered, never")
        XCTAssertEqual(calls.ended["call_9"]?.id, "call_9")
    }

    func testAThreadsCallThatEndedUnheardGoesOnRefresh() async {
        let core = StandInCalls()
        let calls = CallStore(api: core, me: Self.me)
        calls.apply("call.started", CallState(id: "call_3", thread: 5, machine: "mac-m4"))
        await calls.refresh(thread: 5)
        XCTAssertNil(calls.live(thread: 5))
        XCTAssertEqual(calls.ended["call_3"]?.id, "call_3")
        await core.has(CallState(id: "call_4", thread: 5, machine: "mac-m4"))
        await calls.refresh(thread: 5)
        XCTAssertEqual(calls.live(thread: 5)?.id, "call_4")
    }

    func testResetForgetsTheLastBoard() async throws {
        let core = StandInCalls()
        let (calls, _) = store(core)
        try await calls.start(thread: 7, agents: [])
        calls.failure = "x"
        calls.reset(api: nil, me: "mem_2")
        XCTAssertNil(calls.mine)
        XCTAssertNil(calls.live(thread: 7))
        XCTAssertFalse(calls.mayOpen("call_1"))
        XCTAssertNil(calls.failure)
        XCTAssertEqual(calls.me, "mem_2")
    }

    func testCallStateSaysHowLong() {
        let start = Date(timeIntervalSince1970: 1_000)
        var call = CallState(id: "call_1", thread: 1, machine: "m", startedAt: start)
        XCTAssertEqual(call.length(now: start.addingTimeInterval(90)), 90)
        call.endedAt = start.addingTimeInterval(840)
        XCTAssertEqual(call.length(now: start.addingTimeInterval(9_000)), 840)
        XCTAssertTrue(call.live)
        call.state = .ended
        XCTAssertFalse(call.live)
    }

    func testCoresCallAndItsEventRead() throws {
        let typed = Components.Schemas.Call(agents: [.init("mem_16")], endReason: "END_REASON_UNSPECIFIED", id: .init("call_4"),
                                            joined: [.init("mem_1"), .init("mem_16")], machine: .init("mac-m4"),
                                            members: [.init(agent: true, member: .init("mem_16"), muted: true)], post: .init(812),
                                            startedBy: .init("mem_1"), state: "STATE_LIVE", thread: .init(7))
        let call = try XCTUnwrap(CallState(typed))
        XCTAssertEqual(call, CallState(id: "call_4", thread: 7, machine: "mac-m4", state: .live, startedBy: "mem_1",
                                       members: [.init(member: "mem_16", agent: true, muted: true)], joined: ["mem_1", "mem_16"],
                                       agents: ["mem_16"], post: 812))
        var ended = typed
        ended.state = nil
        ended.endReason = "END_REASON_SHUTDOWN"
        XCTAssertEqual(CallState(ended)?.state, .ended, "an end reason without a state is an end")
        XCTAssertEqual(CallState(ended)?.endReason, .shutdown)
        XCTAssertNil(CallState(.init(id: .init("call_5"))), "no thread, no call")

        let event = try XCTUnwrap(BoardEvent(.init(callUpdated: .init(call: typed), id: .init("evt_9")), linked: .none))
        XCTAssertEqual(event.type, "call.updated")
        XCTAssertEqual(event.thread, 7)
        XCTAssertEqual(event.call, call)
        let calls = CallStore()
        calls.apply(event.type, event.call)
        XCTAssertEqual(calls.live(thread: 7)?.id, "call_4")
    }

    #if os(iOS)
    /// The iPad's tiles (the iPhone's stack): a call opens beside its thread's tile and takes the focus; asked again, the
    /// same tile comes forward.
    func testTheTilesOpenACallBesideItsThreadOnce() throws {
        let kept = try XCTUnwrap(UserDefaults(suiteName: "call-tiles"))
        kept.removePersistentDomain(forName: "call-tiles")
        defer { kept.removePersistentDomain(forName: "call-tiles") }
        let tiles = TouchTiles(defaults: kept, key: "tiles")
        tiles.set(tiles.focused, content: .thread(7))
        let thread = tiles.focused
        let call = CallState(id: "call_1", thread: 7, machine: "mac-m4")
        tiles.openCall(call)
        XCTAssertEqual(tiles.tree.leaves.count, 2)
        let tile = try XCTUnwrap(tiles.tree.leaves.first { $0.content?.pane?.kind == "call" })
        XCTAssertEqual(tiles.focused, tile.id)
        XCTAssertEqual(tile.content?.pane?.request(), .call("call_1", machine: "mac-m4"))
        tiles.focus(thread)
        tiles.openCall(call)
        XCTAssertEqual(tiles.tree.leaves.count, 2, "asked again: the same tile")
        XCTAssertEqual(tiles.focused, tile.id)
    }
    #endif

    // MARK: helpers

    final class Opened {
        var calls: [String] = []
    }

    func until(_ done: () async -> Bool, file: StaticString = #filePath, line: UInt = #line) async throws {
        for _ in 0..<200 {
            if await done() { return }
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTFail("never came", file: file, line: line)
    }
}

/// Core's CallService as the store needs it: calls numbered from 1, each answer the call as it is after.
actor StandInCalls: CallsAPI {
    struct Refused: LocalizedError {
        var errorDescription: String? { "Not allowed." }
    }

    private(set) var log: [String] = []
    private var calls: [String: CallState] = [:]
    private var refused: Set<String> = []
    private let startAs: CallState.Phase

    init(startAs: CallState.Phase = .live) {
        self.startAs = startAs
    }

    /// a call core has already; in its thread's way, StartCall there answers 409 with it
    func has(_ call: CallState, inTheWay: Bool = false) {
        calls[call.id] = call
        if inTheWay { blocking = call }
    }

    private var blocking: CallState?

    /// its node took it
    func goLive(_ id: String) -> CallState? {
        calls[id]?.state = .live
        return calls[id]
    }

    /// its node says who's in it now (UpdateCallState)
    func attach(_ id: String, _ members: [CallState.Member]) -> CallState? {
        calls[id]?.members = members
        calls[id]?.joined = members.map(\.member)
        return calls[id]
    }

    func refuse(_ verb: String) { refused.insert(verb) }
    func allow(_ verb: String) { refused.remove(verb) }

    private func said(_ verb: String, _ words: String) throws {
        log.append("\(verb) \(words)")
        if refused.contains(verb) { throw Refused() }
    }

    private func got(_ id: String) throws -> CallState {
        guard let call = calls[id] else { throw Refused() }
        return call
    }

    func start(thread: Int, agents: [String], machine: String?) async throws -> CallState {
        try said("start", "\(thread) \(agents.joined(separator: ","))")
        if let blocking, blocking.thread == thread { throw CallAlreadyLive(call: blocking) }
        let call = CallState(id: "call_\(calls.count + 1)", thread: thread, machine: machine ?? "mac-m4", state: startAs,
                             startedBy: CallStoreTests.me, startedAt: Date(), agents: agents, post: 500)
        calls[call.id] = call
        return call
    }

    func join(_ call: String) async throws -> CallState {
        try said("join", call)
        return try got(call)
    }

    func leave(_ call: String) async throws -> CallState {
        try said("leave", call)
        return try got(call)
    }

    func update(_ call: String, member: String, muted: Bool?, hand: Bool?) async throws -> CallState {
        try said("update", "\(call)\(muted.map { " muted \($0)" } ?? "")\(hand.map { " hand \($0)" } ?? "")")
        var c = try got(call)
        if let i = c.members.firstIndex(where: { $0.member == member }) {
            if let muted { c.members[i].muted = muted }
            if let hand { c.members[i].hand = hand }
        }
        calls[call] = c
        return c
    }

    func invite(_ call: String, agents: [String]) async throws -> CallState {
        try said("invite", "\(call) \(agents.joined(separator: ","))")
        var c = try got(call)
        c.agents += agents
        calls[call] = c
        return c
    }

    func show(_ call: String, blocks: [Components.Schemas.Block], text: String?) async throws -> Int {
        try said("show", "\(call) \(blocks.count) \(text ?? "")")
        _ = try got(call)
        return 501
    }

    func end(_ call: String) async throws -> CallState {
        try said("end", call)
        var c = try got(call)
        c.state = .ended
        c.endReason = .ended
        c.endedBy = CallStoreTests.me
        c.endedAt = Date()
        c.members = []
        calls[call] = c
        return c
    }

    func get(_ call: String) async throws -> CallState {
        try said("get", call)
        return try got(call)
    }

    func list(thread: Int?, live: Bool?) async throws -> [CallState] {
        calls.values.filter { (thread == nil || $0.thread == thread) && (live == nil || $0.live == live) }
            .sorted { $0.id > $1.id }
    }
}
