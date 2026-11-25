import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
import UIKit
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
        let call = try await calls.start(channel: 7, agents: ["mem_16"])
        let log = await core.log
        XCTAssertEqual(log, ["start 7 mem_16", "join call_1"], "the starter joins too: core opens a pane only for someone who joined")
        XCTAssertEqual(call.id, "call_1")
        XCTAssertEqual(calls.mine?.id, "call_1")
        XCTAssertEqual(calls.live(channel: 7)?.agents, ["mem_16"])
        XCTAssertEqual(opened.calls, ["call_1"])
        XCTAssertTrue(calls.mayOpen("call_1"))
        XCTAssertNil(calls.myMember, "not in its members until its pane attaches: the node says who's in")
    }

    func testAStartingCallIsJoinedAndOpenedOnceItsNodeTakesIt() async throws {
        let core = StandInCalls(startAs: .starting)
        let (calls, opened) = store(core)
        let call = try await calls.start(channel: 7, agents: [])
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
        var call = try await calls.start(channel: 7, agents: [])
        call.state = .ended
        call.endReason = .error
        calls.apply("call.ended", call)
        XCTAssertNil(calls.mine)
        XCTAssertNil(calls.live(channel: 7))
        XCTAssertEqual(calls.call("call_1")?.endReason, .error)
        XCTAssertEqual(calls.failure, "The call didn't start: no machine took it.")
        XCTAssertEqual(opened.calls, [])
    }

    func testStartingWhereACallIsLiveJoinsThatOne() async throws {
        let core = StandInCalls()
        await core.has(CallState(id: "call_9", channel: 7, machine: "mac-m4"), inTheWay: true)
        let (calls, opened) = store(core)
        let call = try await calls.start(channel: 7, agents: [])
        let log = await core.log
        XCTAssertEqual(log, ["start 7 ", "join call_9"], "StartCall's 409 carries the live call")
        XCTAssertEqual(call.id, "call_9")
        XCTAssertEqual(calls.mine?.id, "call_9")
        XCTAssertEqual(opened.calls, ["call_9"])
    }

    func testStartingInYourOwnCallsChannelOpensIt() async throws {
        let core = StandInCalls()
        let (calls, opened) = store(core)
        try await calls.start(channel: 7, agents: [])
        try await calls.start(channel: 7, agents: [])
        let log = await core.log
        XCTAssertEqual(log, ["start 7 ", "join call_1"])
        XCTAssertEqual(opened.calls, ["call_1", "call_1"])
    }

    // MARK: joining and leaving

    func testJoiningAnotherCallLeavesYoursOnceItSaysYes() async throws {
        let core = StandInCalls()
        let (calls, opened) = store(core)
        try await calls.start(channel: 7, agents: [])
        await core.has(CallState(id: "call_9", channel: 8, machine: "mac-m4"))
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
        try await calls.start(channel: 7, agents: [])
        calls.heard(speaking: ["loupe"])
        await core.refuse("leave")
        await calls.leave()
        XCTAssertNil(calls.mine)
        XCTAssertEqual(calls.speaking, [])
        XCTAssertFalse(calls.mayOpen("call_1"))
        XCTAssertEqual(calls.failure?.hasPrefix("Couldn't leave the call: "), true, calls.failure ?? "")
        XCTAssertEqual(calls.live(channel: 7)?.id, "call_1", "the call goes on without you")
    }

    func testAPaneLetGoFromElsewhereAsksNothingOfCore() async throws {
        let core = StandInCalls()
        let (calls, _) = store(core)
        try await calls.start(channel: 7, agents: [])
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
        calls.apply("call.started", CallState(id: "call_3", channel: 5, machine: "mac-m4"))
        XCTAssertEqual(calls.live(channel: 5)?.id, "call_3")
        XCTAssertNil(calls.mine)
        XCTAssertFalse(calls.mayOpen("call_3"), "only a call this device joined opens a pane: no mic unasked")
    }

    // MARK: mute and hand

    func testMuteAndHandAreHereAtOnceThenOnCore() async throws {
        let core = StandInCalls()
        let (calls, _) = store(core)
        try await calls.start(channel: 7, agents: [])
        calls.apply("call.updated", await core.attach("call_1", [.init(member: Self.me), .init(member: "mem_16", agent: true)]))
        XCTAssertNotNil(calls.myMember, "its pane attached")
        await calls.mute(true)
        XCTAssertEqual(calls.myMember?.muted, true)
        await calls.hand(true)
        XCTAssertEqual(calls.myMember?.hand, true)
        XCTAssertEqual(calls.myMember?.muted, true, "a hand leaves the mute as it is")
        let log = await core.log
        XCTAssertEqual(Array(log.suffix(2)), ["update call_1 muted true", "update call_1 hand true"])
        XCTAssertEqual(calls.live(channel: 7)?.member(Self.me)?.hand, true, "the channel's card hears it too")
    }

    func testAMuteCoreRefusesGoesBack() async throws {
        let core = StandInCalls()
        let (calls, _) = store(core)
        try await calls.start(channel: 7, agents: [])
        calls.apply("call.updated", await core.attach("call_1", [.init(member: Self.me)]))
        await core.refuse("update")
        await calls.mute(true)
        XCTAssertEqual(calls.myMember?.muted, false)
        XCTAssertEqual(calls.failure?.hasPrefix("Couldn't change that in the call: "), true, calls.failure ?? "")
    }

    func testAMuteBeforeThePaneAttachesStillGoesToCore() async throws {
        let core = StandInCalls()
        let (calls, _) = store(core)
        try await calls.start(channel: 7, agents: [])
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
        try await calls.start(channel: 7, agents: [])
        try await calls.invite(["mem_16", "mem_17"])
        XCTAssertEqual(calls.mine?.agents, ["mem_16", "mem_17"])
        let post = try await calls.show([.init(text: .init(markdown: "Kokoro 0.1 s"))], text: "the voices")
        XCTAssertEqual(post, 501)
        try await calls.endForEveryone()
        let log = await core.log
        XCTAssertEqual(Array(log.suffix(3)), ["invite call_1 mem_16,mem_17", "show call_1 1 the voices", "end call_1"])
        XCTAssertNil(calls.mine)
        XCTAssertNil(calls.live(channel: 7))
        XCTAssertEqual(calls.call("call_1")?.endReason, .ended)
        XCTAssertEqual(calls.call("call_1")?.endedBy, Self.me)
    }

    func testNoBoardNoCall() async {
        let calls = CallStore()
        do {
            try await calls.start(channel: 7, agents: [])
            XCTFail("no board")
        } catch {
            XCTAssertEqual(error as? CallProblem, .noBoard)
        }
    }

    // MARK: what core says

    func testEventsKeepEachChannelsCallAndTheEndedOnes() {
        let calls = CallStore(api: StandInCalls(), me: Self.me)
        var call = CallState(id: "call_3", channel: 5, machine: "mac-m4", state: .starting)
        calls.apply("call.started", call)
        XCTAssertEqual(calls.live(channel: 5)?.state, .starting, "a starting call is the channel's")
        call.state = .live
        call.members = [.init(member: "mem_2")]
        call.joined = ["mem_2"]
        calls.apply("call.updated", call)
        XCTAssertEqual(calls.live(channel: 5)?.peopleIn.map(\.member), ["mem_2"])
        call.state = .ended
        call.endReason = .empty
        call.members = []
        calls.apply("call.ended", call)
        XCTAssertNil(calls.live(channel: 5))
        XCTAssertEqual(calls.ended["call_3"]?.joined, ["mem_2"], "an ended card shows who was ever in")
        XCTAssertEqual(calls.call("call_3")?.endReason, .empty)
        calls.apply("post.created", CallState(id: "call_4", channel: 6, machine: "mac-m4"))
        XCTAssertNil(calls.live(channel: 6), "only call.* events are calls'")
    }

    func testYourCallEndingLetsItGo() async throws {
        let core = StandInCalls()
        let (calls, _) = store(core)
        var call = try await calls.start(channel: 7, agents: [])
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
        await core.has(CallState(id: "call_9", channel: 8, machine: "mac-m4", state: .ended, endReason: .empty))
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

    func testAChannelsCallThatEndedUnheardGoesOnRefresh() async {
        let core = StandInCalls()
        let calls = CallStore(api: core, me: Self.me)
        calls.apply("call.started", CallState(id: "call_3", channel: 5, machine: "mac-m4"))
        await calls.refresh(channel: 5)
        XCTAssertNil(calls.live(channel: 5))
        XCTAssertEqual(calls.ended["call_3"]?.id, "call_3")
        await core.has(CallState(id: "call_4", channel: 5, machine: "mac-m4"))
        await calls.refresh(channel: 5)
        XCTAssertEqual(calls.live(channel: 5)?.id, "call_4")
    }

    func testResetForgetsTheLastBoard() async throws {
        let core = StandInCalls()
        let (calls, _) = store(core)
        try await calls.start(channel: 7, agents: [])
        calls.failure = "x"
        calls.reset(api: nil, me: "mem_2")
        XCTAssertNil(calls.mine)
        XCTAssertNil(calls.live(channel: 7))
        XCTAssertFalse(calls.mayOpen("call_1"))
        XCTAssertNil(calls.failure)
        XCTAssertEqual(calls.me, "mem_2")
    }

    func testCallStateSaysHowLong() {
        let start = Date(timeIntervalSince1970: 1_000)
        var call = CallState(id: "call_1", channel: 1, machine: "m", startedAt: start)
        XCTAssertEqual(call.length(now: start.addingTimeInterval(90)), 90)
        call.endedAt = start.addingTimeInterval(840)
        XCTAssertEqual(call.length(now: start.addingTimeInterval(9_000)), 840)
        XCTAssertTrue(call.live)
        call.state = .ended
        XCTAssertFalse(call.live)
    }

    func testCoresCallAndItsEventRead() throws {
        let typed = Components.Schemas.Call(agents: [.init("mem_16")], endReason: "END_REASON_UNSPECIFIED", id: "call_4",
                                            joined: [.init("mem_1"), .init("mem_16")], machine: .init("mac-m4"),
                                            members: [.init(agent: true, member: .init("mem_16"), muted: true)], post: .init(812),
                                            startedBy: .init("mem_1"), state: "STATE_LIVE", channel: .init(7))
        let call = try XCTUnwrap(CallState(typed))
        XCTAssertEqual(call, CallState(id: "call_4", channel: 7, machine: "mac-m4", state: .live, startedBy: "mem_1",
                                       members: [.init(member: "mem_16", agent: true, muted: true)], joined: ["mem_1", "mem_16"],
                                       agents: ["mem_16"], post: 812))
        var ended = typed
        ended.state = nil
        ended.endReason = "END_REASON_SHUTDOWN"
        XCTAssertEqual(CallState(ended)?.state, .ended, "an end reason without a state is an end")
        XCTAssertEqual(CallState(ended)?.endReason, .shutdown)
        XCTAssertNil(CallState(.init(id: "call_5")), "no channel, no call")

        let event = try XCTUnwrap(BoardEvent(.init(callUpdated: .init(call: typed), id: "evt_9"), linked: .none))
        XCTAssertEqual(event.type, "call.updated")
        XCTAssertEqual(event.channel, 7)
        XCTAssertEqual(event.call, call)
        let calls = CallStore()
        calls.apply(event.type, event.call)
        XCTAssertEqual(calls.live(channel: 7)?.id, "call_4")
    }

    // MARK: busy agents (VOICE-40)

    /// Call.waiting as the apps keep it: each busy agent's run and thread, the thread's channel by the answer's Linked; a
    /// wait with no run is one whose run has just ended. An event's Call reads the same, with its page's Linked.
    func oldTestCoresWaitingReadsWithItsThreadsChannel() throws {
        let since = Date(timeIntervalSince1970: 1_000)
        let typed = Components.Schemas.Call(agents: [.init("mem_16"), .init("mem_17"), .init("mem_18")], id: "call_4",
                                            machine: .init("mac-m4"), state: "STATE_LIVE", channel: .init(7),
                                            waiting: [.init(agent: .init("mem_16"), run: .init("run_77"), since: since, channel: .init(101)),
                                                      .init(agent: .init("mem_17"), run: .init("run_78"), since: since, channel: .init(102)),
                                                      .init(agent: .init("mem_18"), since: since)])
        let linked = Linked(.init(oldChannels: [.init(id: "ch_3", kind: "KIND_CHANNEL", name: "board-eng"),
                                             .init(id: "ch_9", kind: "KIND_DM", name: "dm-1-16")],
                                  channels: [.init(oldChannel: .init(3), id: "ch_101", title: "v1"),
                                            .init(oldChannel: .init(9), id: "ch_102", title: "a DM")]))
        let call = try XCTUnwrap(CallState(typed, linked: linked))
        XCTAssertEqual(call.waiting, [
            .init(agent: "mem_16", run: "run_77", channel: 101, oldChannel: 3, oldChannelName: "board-eng", since: since),
            .init(agent: "mem_17", run: "run_78", channel: 102, oldChannel: 9, oldChannelName: "dm-1-16", dm: true, since: since),
            .init(agent: "mem_18", since: since),
        ])
        XCTAssertEqual(CallState(typed)?.waiting.first?.oldChannelName, nil, "no Linked: the channel alone, its channel the app's")
        XCTAssertEqual(CallState(typed)?.waiting.first?.channel, 101)

        let event = try XCTUnwrap(BoardEvent(.init(callUpdated: .init(call: typed), id: "evt_9"), linked: linked))
        XCTAssertEqual(event.call?.waiting, call.waiting, "a call.updated's Call reads its busy agents with the page's Linked")

        var inNow = call
        inNow.members = [.init(member: "mem_16", agent: true)]
        XCTAssertEqual(inNow.busy.map(\.agent), ["mem_17", "mem_18"], "a face the node has wins: not busy any more")
        inNow.state = .ended
        XCTAssertEqual(inNow.busy, [], "nobody's busy in an ended call")
    }

    /// Force Invite is InviteCall with force; a plain invite isn't. The faces say the run's stopping until core stops
    /// listing it as waiting (it joined).
    func testForceInviteSendsForceAndSaysStoppingUntilItJoins() async throws {
        let core = StandInCalls()
        let (calls, _) = store(core)
        try await calls.start(channel: 7, agents: [])
        try await calls.invite(["mem_16"])
        calls.apply("call.updated", await core.busy("call_1", [.init(agent: "mem_16", run: "run_77", channel: 101)]))
        XCTAssertEqual(calls.mine?.busy.map(\.agent), ["mem_16"])
        XCTAssertEqual(calls.forced, [])
        await calls.forceInvite("mem_16")
        let log = await core.log
        XCTAssertEqual(Array(log.suffix(2)), ["invite call_1 mem_16", "invite call_1 mem_16 force"])
        XCTAssertEqual(calls.forced, ["mem_16"], "its run's stopping, as far as this device knows")
        XCTAssertNil(calls.failure)
        calls.apply("call.updated", await core.busy("call_1", [.init(agent: "mem_16", run: "run_77", channel: 101)]))
        XCTAssertEqual(calls.forced, ["mem_16"], "still waiting while its run ends")
        calls.apply("call.updated", await core.attach("call_1", [.init(member: "mem_1"), .init(member: "mem_16", agent: true)]))
        XCTAssertEqual(calls.mine?.busy, [], "in now: a face like the others, though core may list the wait a moment longer")
        XCTAssertEqual(calls.forced, [], "and nothing's stopping")

        await core.refuse("invite")
        await calls.forceInvite("mem_17")
        XCTAssertEqual(calls.failure?.hasPrefix("Couldn't bring it in: "), true, calls.failure ?? "")
        XCTAssertEqual(calls.forced, [], "refused: nothing's stopping")
    }

    /// The faces' and the bar's words for a busy agent, and the run's channel a link.
    func testBusyWordsAndTheirLink() async throws {
        let model = AppModel()
        func agent(_ id: Int, _ handle: String, _ name: String) -> Member {
            Member(id: id, handle: handle, name: name, kind: "agent", description: nil, lastSeen: nil, wake: true)
        }
        model.members = [agent(16, "loupe", "Loupe"), agent(17, "cairn", "Cairn"), agent(18, "scout", "Scout"),
                         Member(id: 9, handle: "ana", name: "Ana", kind: "human", description: nil, lastSeen: nil, wake: nil)]
        var call = CallState(id: "call_1", channel: 7, machine: "mac-m4", members: [.init(member: "mem_1")],
                             agents: ["mem_16", "mem_17", "mem_18"],
                             waiting: [.init(agent: "mem_16", run: "run_77", channel: 101, oldChannel: 3, oldChannelName: "board-eng"),
                                       .init(agent: "mem_17", run: "run_78", channel: 102, dm: true),
                                       .init(agent: "mem_18")])
        let busy = model.busy(call, forced: ["mem_17"])
        XCTAssertEqual(busy.map(\.handle), ["loupe", "cairn", "scout"])
        XCTAssertEqual(busy.map(CallWords.busy), ["Busy: finishing a run in #board-eng", "Stopping its run to join", "Joining"])
        XCTAssertEqual(busy.map(\.forceable), [true, false, false])
        XCTAssertEqual(CallWords.busy(.init(handle: "x", member: "mem_2", channel: 5)), "Busy: finishing a run", "its channel unknown")
        XCTAssertEqual(model.busy(call)[1].place, "a DM")

        let linked = CallWords.busyLinked(busy[0])
        let runs = linked.runs.compactMap { run in run.link.map { (String(linked[run.range].characters), $0) } }
        XCTAssertEqual(runs.map(\.0), ["#board-eng"])
        XCTAssertEqual(runs.first?.1, Ref.channel(101))
        let unknown = CallWords.busyLinked(.init(handle: "x", member: "mem_2", channel: 5))
        XCTAssertEqual(unknown.runs.compactMap { run in run.link.map { _ in String(unknown[run.range].characters) } }, ["a run"])

        let look = try XCTUnwrap(CallStoreLooks(store: model.calls, model: model).look(call))
        XCTAssertEqual(CallWords.busy(look, model: model), "Loupe and Cairn finishing runs", "the one joining isn't said")
        XCTAssertEqual(CallWords.line(look, [], model: model), "Loupe and Cairn finishing runs", "the bar's line: who's busy")
        call.members.append(.init(member: "mem_9", agent: false))
        let talking = try XCTUnwrap(CallStoreLooks(store: model.calls, model: model).look(call))
        XCTAssertEqual(CallWords.line(talking, ["ana"], model: model), "Ana is speaking", "someone talking comes first")
        call.waiting = []
        let none = try XCTUnwrap(CallStoreLooks(store: model.calls, model: model).look(call))
        XCTAssertNil(CallWords.busy(none, model: model))
        XCTAssertEqual(CallWords.line(none, [], model: model), "2 in the call")
    }

    /// The Mac's face keys: → and ← round the faces; F asks about the selected busy face, or the one busy face there is.
    func testTheFaceKeys() {
        let order = ["james", "loupe", "scout"]
        XCTAssertEqual(CallFaceKeys.step(order, from: nil, by: 1), "james")
        XCTAssertEqual(CallFaceKeys.step(order, from: nil, by: -1), "scout")
        XCTAssertEqual(CallFaceKeys.step(order, from: "scout", by: 1), "james")
        XCTAssertEqual(CallFaceKeys.step(order, from: "james", by: -1), "scout")
        XCTAssertEqual(CallFaceKeys.step(order, from: "gone", by: 1), "james")
        XCTAssertNil(CallFaceKeys.step([], from: "james", by: 1))

        let scout = CallLook.Busy(handle: "scout", member: "mem_18", channel: 101, place: "#board-eng")
        let cairn = CallLook.Busy(handle: "cairn", member: "mem_17", channel: 102, place: nil)
        var stopping = cairn
        stopping.stopping = true
        XCTAssertEqual(CallFaceKeys.forceTarget([scout], selected: nil), .ask(scout))
        XCTAssertEqual(CallFaceKeys.forceTarget([scout], selected: "scout"), .ask(scout))
        XCTAssertEqual(CallFaceKeys.forceTarget([scout], selected: "james"), .notBusy("james"))
        XCTAssertEqual(CallFaceKeys.forceTarget([scout, cairn], selected: nil), .pick)
        XCTAssertEqual(CallFaceKeys.forceTarget([scout, cairn], selected: "cairn"), .ask(cairn))
        XCTAssertEqual(CallFaceKeys.forceTarget([scout, stopping], selected: "cairn"), .already("cairn"))
        XCTAssertEqual(CallFaceKeys.forceTarget([stopping], selected: nil), .none)
        XCTAssertEqual(CallFaceKeys.forceTarget([], selected: "james"), .none)
    }

    #if os(iOS)
    /// The iPad's tiles (the iPhone's stack): a call opens beside its channel's tile and takes the focus; asked again, the
    /// same tile comes forward.
    func testTheTilesOpenACallBesideItsChannelOnce() throws {
        let kept = try XCTUnwrap(UserDefaults(suiteName: "call-tiles"))
        kept.removePersistentDomain(forName: "call-tiles")
        defer { kept.removePersistentDomain(forName: "call-tiles") }
        let tiles = TouchTiles(defaults: kept, key: "tiles")
        tiles.set(tiles.focused, content: .channel(7))
        let channel = tiles.focused
        let call = CallState(id: "call_1", channel: 7, machine: "mac-m4")
        tiles.openCall(call)
        XCTAssertEqual(tiles.tree.leaves.count, 2)
        let tile = try XCTUnwrap(tiles.tree.leaves.first { $0.content?.pane?.kind == "call" })
        XCTAssertEqual(tiles.focused, tile.id)
        XCTAssertEqual(tile.content?.pane?.request(), .call("call_1", machine: "mac-m4"))
        tiles.focus(channel)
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

/// VOICE-40 drawn, by day and night, as PNGs in CALL_RENDER_DIR (TEST_RUNNER_CALL_RENDER_DIR), `callbusy-*`: the call pane
/// with an agent busy finishing a run and one whose run is stopping (wide and narrow, and with something shared on its
/// stage), the invite picker, and the call bar. Drawn in a window, as the app draws them (ImageRenderer leaves a scroll
/// view's contents out). Skipped without it.
@MainActor
final class CallBusyRenderTests: XCTestCase {
    func testRenderBusyAgents() async throws {
        guard let dir = ProcessInfo.processInfo.environment["CALL_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("CALL_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let model = AppModel()
        func member(_ id: Int, _ handle: String, _ name: String, _ kind: String = "agent") -> Member {
            Member(id: id, handle: handle, name: name, kind: kind, description: nil, lastSeen: nil, wake: kind == "agent" ? true : nil)
        }
        model.me = member(9, "james", "James", "human")
        model.members = [member(9, "james", "James", "human"), member(16, "loupe", "Loupe"), member(17, "cairn", "Cairn"),
                         member(18, "scout", "Scout"), member(19, "atlas", "Atlas")]
        let core = StandInCalls()
        await core.has(CallState(id: "call_7", channel: 7, machine: "mac-m4", startedAt: Date().addingTimeInterval(-372),
                                 members: [.init(member: "mem_9"), .init(member: "mem_16", agent: true)],
                                 agents: ["mem_16", "mem_18", "mem_17"], post: 812,
                                 waiting: [.init(agent: "mem_18", run: "run_77", channel: 101, oldChannel: 3, oldChannelName: "board-eng"),
                                           .init(agent: "mem_17", run: "run_78", channel: 102, oldChannel: 4, oldChannelName: "pm-voice")]))
        model.calls.reset(api: core, me: "mem_9")
        try await model.calls.join("call_7")
        await model.calls.forceInvite("mem_17")                       // Cairn's run is stopping; Scout's still going
        let call = try XCTUnwrap(model.calls.mine)
        XCTAssertEqual(model.busy(call, forced: model.calls.forced).map(CallWords.busy),
                       ["Busy: finishing a run in #board-eng", "Stopping its run to join"])

        let talk: [[String: Any]] = [
            ["kind": "joined", "handle": "james", "role": "person"],
            ["kind": "joined", "handle": "loupe", "role": "agent"],
            ["kind": "caption", "id": "j1", "handle": "james", "text": "Scout, are you there?", "final": true],
            ["kind": "caption", "id": "l1", "handle": "loupe", "text": "Scout's finishing a run in #board-eng. Force Invite stops it.",
             "final": true],
            ["kind": "speaking", "handle": "loupe", "on": true],
        ]
        func pane(_ id: String, shared: Bool = false) -> PaneSession {
            var opened = PaneOpened(id: id, extension: "", machine: "mac-m4", state: "open", title: "Call in #board-eng")
            opened.call = VideoKey(raw: Data(0..<32), machine: "mac-m4")
            let pane = PaneSession(opened, request: .call("call_7", machine: "mac-m4"), link: nil)
            let share: [[String: Any]] = [["kind": "share", "id": "share_1", "no": 1, "handle": "loupe", "share": "pane",
                                           "title": "Kitchen camera", "on": true]]
            pane.call?.stage(talk + (shared ? share : []), since: Date().addingTimeInterval(-372))
            if shared { pane.call?.stageFrame(1, CallShareTests.screenshot(1600, 1000)) }
            return pane
        }
        let plain = pane("pane_40"), staged = pane("pane_41", shared: true)
        defer {
            plain.close()
            staged.close()
        }
        #if os(macOS)
        let app = "mac"
        #else
        let app = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        #endif
        for dark in [false, true] {
            let look = dark ? "night" : "day"
            for (size, name) in [(CGSize(width: 900, height: 560), "wide"), (CGSize(width: 390, height: 760), "narrow")] {
                try await render(dir, "\(app)-call-\(name)-\(look)", PaneView(pane: plain), model: model, size: size, dark: dark)
                try await render(dir, "\(app)-stage-\(name)-\(look)", PaneView(pane: staged), model: model, size: size, dark: dark)
            }
            try await render(dir, "\(app)-picker-\(look)", CallInvite(call: call, done: {}).frame(maxHeight: .infinity, alignment: .top),
                             model: model, size: CGSize(width: 380, height: 300), dark: dark)
            try await render(dir, "\(app)-bar-\(look)", CallBar(place: .sidebar).frame(maxHeight: .infinity, alignment: .bottom),
                             model: model, size: CGSize(width: 280, height: 240), dark: dark)
            #if os(iOS)
            try await render(dir, "\(app)-accessory-\(look)", CallBar(place: .accessory), model: model,
                             size: CGSize(width: 390, height: 64), dark: dark)
            #endif
        }
    }

    #if os(iOS)
    private func render<V: View>(_ dir: URL, _ name: String, _ view: V, model: AppModel, size: CGSize, dark: Bool) async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(origin: .zero, size: size)
        window.windowLevel = .alert + 1
        window.overrideUserInterfaceStyle = dark ? .dark : .light
        window.rootViewController = UIHostingController(rootView: view.environment(model).frame(width: size.width, height: size.height)
            .background(Color(uiColor: .systemBackground)).ignoresSafeArea())
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        try await Task.sleep(for: .milliseconds(1200))
        let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
            window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
        }
        let url = dir.appendingPathComponent("callbusy-\(name).png")
        try XCTUnwrap(image.pngData()).write(to: url)
        print("render:", url.path)
    }
    #else
    private func render<V: View>(_ dir: URL, _ name: String, _ view: V, model: AppModel, size: CGSize, dark: Bool) async throws {
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: size.width, height: size.height), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        let host = NSHostingView(rootView: view.environment(model).frame(width: size.width, height: size.height)
            .background(Color(nsColor: .windowBackgroundColor)))
        window.contentView = host
        window.orderFront(nil)
        defer { window.orderOut(nil) }
        try await Task.sleep(for: .milliseconds(1200))
        host.layoutSubtreeIfNeeded()
        let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: rep)
        let url = dir.appendingPathComponent("callbusy-\(name).png")
        try XCTUnwrap(rep.representation(using: .png, properties: [:])).write(to: url)
        print("render:", url.path)
    }
    #endif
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

    /// a call core has already; in its channel's way, StartCall there answers 409 with it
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

    func start(channel: Int, agents: [String], machine: String?) async throws -> CallState {
        try said("start", "\(channel) \(agents.joined(separator: ","))")
        if let blocking, blocking.channel == channel { throw CallAlreadyLive(call: blocking) }
        let call = CallState(id: "call_\(calls.count + 1)", channel: channel, machine: machine ?? "mac-m4", state: startAs,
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

    func invite(_ call: String, agents: [String], force: Bool) async throws -> CallState {
        try said("invite", "\(call) \(agents.joined(separator: ","))\(force ? " force" : "")")
        var c = try got(call)
        c.agents += agents.filter { !c.agents.contains($0) }
        calls[call] = c
        return c
    }

    /// core says these agents are finishing a run (Call.waiting), as its call.updated would
    func busy(_ id: String, _ waits: [CallState.Wait]) -> CallState? {
        calls[id]?.waiting = waits
        return calls[id]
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

    func list(channel: Int?, live: Bool?) async throws -> [CallState] {
        calls.values.filter { (channel == nil || $0.channel == channel) && (live == nil || $0.live == live) }
            .sorted { $0.id > $1.id }
    }
}
