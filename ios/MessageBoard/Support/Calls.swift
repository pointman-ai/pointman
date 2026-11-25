import Foundation
import SwiftUI

// Calls, built in (docs/dev/calls.md; VOICE-16; James, #pm-voice 21260 [21414], [21443]): core keeps each call, its
// members and its end, and the node that hosts it carries the sound on the direct paths as before (call.md). The apps
// start one from any channel, join it from its card or the call bar, and keep it going as you browse. CallStore holds
// what this app knows: the live call in each channel, the one this device is in, and each call's members as the Call
// and the `call.*` events say. Shared with the Mac.
//
// Core's side is one small protocol (CallsAPI): BoardV1+Calls.swift is the typed client's, the tests a stand-in.

/// A call as the apps keep it (calls.proto's Call), in plain values.
struct CallState: Equatable, Identifiable, Sendable {
    /// Starting until its node takes it (ended with `error` if none does in 30 s), then live, then ended.
    enum Phase: String, Equatable, Sendable {
        case starting, live, ended
    }

    /// Why it ended: someone ended it for everyone, no person was left, its node couldn't host it, its node stopped.
    enum EndReason: String, Equatable, Sendable {
        case ended, empty, error, shutdown
    }

    /// Who's in it now, as its node reports them (calls.proto's CallMember): a person once a device of theirs has
    /// attached its call pane, an agent once its live session has joined.
    struct Member: Equatable, Identifiable, Sendable {
        /// `mem_N`
        let member: String
        var agent: Bool
        var joinedAt: Date?
        var muted: Bool
        var hand: Bool

        var id: String { member }

        init(member: String, agent: Bool = false, joinedAt: Date? = nil, muted: Bool = false, hand: Bool = false) {
            self.member = member
            self.agent = agent
            self.joinedAt = joinedAt
            self.muted = muted
            self.hand = hand
        }
    }

    /// An agent asked in that's finishing a run (calls.proto's CallWait; VOICE-39, VOICE-40): it joins the moment that
    /// run ends, or now with Force Invite. Busy, the apps say, with the run's channel.
    struct Wait: Equatable, Identifiable, Sendable {
        /// `mem_N`
        let agent: String
        /// the run it's finishing (`run_N`) and that run's channel; nil once the run has just ended and its join is on its way
        var run: String?
        var channel: Int?
        /// that thread's channel, as the call's Linked names it: what "in #pm-voice" says
        var oldChannel: Int?
        var oldChannelName: String?
        var dm = false
        var since: Date?

        var id: String { agent }

        init(agent: String, run: String? = nil, channel: Int? = nil, oldChannel: Int? = nil, oldChannelName: String? = nil,
             dm: Bool = false, since: Date? = nil) {
            self.agent = agent
            self.run = run
            self.channel = channel
            self.oldChannel = oldChannel
            self.oldChannelName = oldChannelName
            self.dm = dm
            self.since = since
        }
    }

    /// `call_N`
    let id: String
    let channel: Int
    /// the node that hosts it
    var machine: String
    var state: Phase
    var startedBy: String?
    var startedAt: Date?
    var endedAt: Date?
    var endReason: EndReason?
    /// who ended it for everyone (with `ended`)
    var endedBy: String?
    /// who's in it now; empty once it has ended
    var members: [Member]
    /// everyone who was ever in it, people and agents, in the order they first joined (`mem_N`): an ended card's
    var joined: [String]
    /// the agents asked in, joined yet or not (`mem_N`)
    var agents: [String]
    /// its card in the channel: live while the call is, then with its transcript
    var post: Int?
    /// what's shared in it (call-video.md: live ones while it's live, every one once it has ended); nil while core's
    /// client doesn't carry them (StartShare's provisional one, VOICE-32)
    var shares: [CallShare]?
    /// the agents asked in that are finishing a run, while it's live (VOICE-40): each busy until it joins
    var waiting: [Wait]

    init(id: String, channel: Int, machine: String, state: Phase = .live, startedBy: String? = nil, startedAt: Date? = nil,
         endedAt: Date? = nil, endReason: EndReason? = nil, endedBy: String? = nil, members: [Member] = [],
         joined: [String] = [], agents: [String] = [], post: Int? = nil, shares: [CallShare]? = nil, waiting: [Wait] = []) {
        self.id = id
        self.channel = channel
        self.machine = machine
        self.state = state
        self.startedBy = startedBy
        self.startedAt = startedAt
        self.endedAt = endedAt
        self.endReason = endReason
        self.endedBy = endedBy
        self.members = members
        self.joined = joined
        self.agents = agents
        self.post = post
        self.shares = shares
        self.waiting = waiting
    }

    /// not ended: starting or live
    var live: Bool { state != .ended }

    func member(_ id: String?) -> Member? { id.flatMap { id in members.first { $0.member == id } } }

    /// The agents busy finishing a run, not in it yet: core stops listing one as it joins, and a face the node already
    /// has wins.
    var busy: [Wait] { live ? waiting.filter { w in !members.contains { $0.member == w.agent } } : [] }

    /// the people in it now, then the agents
    var peopleIn: [Member] { members.filter { !$0.agent } }
    var agentsIn: [Member] { members.filter(\.agent) }

    /// how long it went on (or has so far)
    func length(now: Date = Date()) -> TimeInterval? {
        startedAt.map { max(0, (endedAt ?? now).timeIntervalSince($0)) }
    }
}

/// What CallStore asks of core's CallService: the typed client in the apps (BoardCalls), a stand-in in tests.
protocol CallsAPI: Sendable {
    /// StartCall: a call in `channel` with these agents (`mem_N`), on `machine` or core's pick. A channel with a live
    /// call already throws CallAlreadyLive with it.
    func start(channel: Int, agents: [String], machine: String?) async throws -> CallState
    func join(_ call: String) async throws -> CallState
    func leave(_ call: String) async throws -> CallState
    /// UpdateCallMember: your own (`member`) mute and hand; nil leaves one as it is
    func update(_ call: String, member: String, muted: Bool?, hand: Bool?) async throws -> CallState
    /// InviteCall. A busy agent joins once its run ends; with `force` (VOICE-40) core stops that run as your Stop would,
    /// says why in its channel, and brings it in then.
    func invite(_ call: String, agents: [String], force: Bool) async throws -> CallState
    /// ShowCall: what's shown (a post's, a task's or a file's blocks, anything a post holds) and its words in the
    /// channel, answered with the post it made there
    func show(_ call: String, blocks: [Components.Schemas.Block], text: String?) async throws -> Int
    /// EndCall: for everyone
    func end(_ call: String) async throws -> CallState
    func get(_ call: String) async throws -> CallState
    func list(channel: Int?, live: Bool?) async throws -> [CallState]
    /// StartShare (call-video.md): your camera, a screen or a video pane you have open, shared in a call you're in.
    /// A second of a kind throws (409). Stand-ins that don't share get CallShares.swift's, which refuses.
    func startShare(_ call: String, kind: CallShare.Kind, title: String, pane: String?) async throws -> CallShare
    /// StopShare: one of yours ends
    func stopShare(_ call: String, share: String) async throws -> CallState
}

/// StartCall's 409: the channel has a live call already, this one.
struct CallAlreadyLive: Error, Equatable {
    let call: CallState
}

/// A call can't go ahead from here: what to say.
struct CallProblem: LocalizedError, Equatable {
    let words: String
    init(_ words: String) { self.words = words }
    var errorDescription: String? { words }

    static let noBoard = CallProblem("Sign in to a board to make calls.")
    static let notInCall = CallProblem("You're not in a call.")
}

/// The calls this app knows: each channel's live one, the one this device is in, and the ended ones it has seen this
/// run (for their cards). Kept as core says, from what each call answers and the `call.*` events (calls.md, "Events").
@MainActor @Observable final class CallStore {
    /// the live (or starting) call in each channel
    private(set) var liveByChannel: [Int: CallState] = [:]
    /// calls that ended while this app watched, by id: a card shows how long, who was in, the transcript
    private(set) var ended: [String: CallState] = [:]
    /// this device's call: started or joined here, not left, not ended. Its own member comes only once its pane has
    /// attached (members come from the node), so this is what says you're in it here.
    private(set) var mine: CallState?
    /// the handles talking now in this device's call, as its direct path says (CallFeed's `speaking` events)
    private(set) var speaking: Set<String> = []
    /// the last thing that didn't go through, in words
    var failure: String?
    /// what this device shares in its call now, in the order each started: the Sharing pill's (CallShares.swift keeps it)
    var myShares: [CallShare] = []
    /// each of those shares' camera, screen or pane, by share id: stopped every way a share can end
    @ObservationIgnored var shareSources: [String: CallShareSource] = [:]
    /// this device's call's pane, while it's open: where shared frames go up (PaneCallView sets it)
    @ObservationIgnored weak var feed: CallFeed?
    /// the shares of this device's call core has said were live: one of yours it stops listing has ended
    @ObservationIgnored var sharesSeen: Set<String> = []
    /// brings this device's call view forward (opening its pane where there's none): the Mac's panels, the iPad's
    /// tiles, the iPhone's stack set it
    @ObservationIgnored var opener: ((CallState) -> Void)?
    /// who's signed in (`mem_N`): their own member's mute and hand
    @ObservationIgnored var me: String?
    /// core's side; nil before a board is signed in to
    @ObservationIgnored var api: CallsAPI?
    /// the calls this device started or joined in this run: only these open a call pane here. A call panel a saved
    /// layout brings back joins nothing by itself, so no mic goes on unasked (loupe, 17032 [20398]); its Join does.
    @ObservationIgnored private(set) var joinedHere: Set<String> = []
    /// the calls asked of core by id (load), so a channel's old cards ask once each
    @ObservationIgnored private var asked: Set<String> = []
    /// the busy agents (`mem_N`) Force Invite was sent for from here, in this device's call: their faces say the run's
    /// stopping until they join (core lists them as waiting till then)
    private(set) var forced: Set<String> = []

    init(api: CallsAPI? = nil, me: String? = nil) {
        self.api = api
        self.me = me
    }

    // MARK: what's known

    /// The live (or starting) call in a channel, if there is one.
    func live(channel: Int) -> CallState? { liveByChannel[channel] }

    /// A call by id, live or ended, as last heard.
    func call(_ id: String) -> CallState? {
        if mine?.id == id { return mine }
        return liveByChannel.values.first { $0.id == id } ?? ended[id]
    }

    /// A call by id for its card, live or ended: as last heard, else from core (GetCall) once a run. Nil when core
    /// can't say; asked again next time.
    func load(_ id: String) async -> CallState? {
        if let known = call(id) { return known }
        guard api != nil, !asked.contains(id) else { return nil }
        asked.insert(id)
        do { return try await refresh(id) } catch {
            asked.remove(id)
            return nil
        }
    }

    /// this person's own member in this device's call, once its pane has attached
    var myMember: CallState.Member? { mine?.member(me) }

    /// Whether this device may open the call's pane now: it started or joined the call here, and its node has taken
    /// it (core refuses a pane for a call that isn't live).
    func mayOpen(_ call: String) -> Bool { joinedHere.contains(call) && self.call(call)?.state == .live }

    // MARK: acts

    /// StartCall, then the call is this device's: once its node takes it, it's joined (JoinCall: core opens a call's
    /// pane only for someone who joined, shipwright [21504]) and its pane opens. A channel with a live call already
    /// (409) joins that one instead; in a call elsewhere, that one's left once this one has started.
    @discardableResult
    func start(channel: Int, agents: [String], machine: String? = nil) async throws -> CallState {
        let api = try needAPI()
        if let mine, mine.channel == channel {
            open()
            return mine
        }
        let started: CallState
        do {
            started = try await api.start(channel: channel, agents: agents, machine: machine)
        } catch let already as CallAlreadyLive {
            take(already.call)
            return try await join(already.call.id)
        }
        if let mine, mine.id != started.id { await leave() }
        take(started)
        joined(started)
        guard started.state == .live else { return started }        // starting: joined once it's live (take)
        return try await joinStarted(started.id)
    }

    /// JoinCall: core checks the call is live and that you can see its channel; then it's this device's call, and its
    /// pane opens here. In another, that one's left once this one has said yes.
    @discardableResult
    func join(_ call: String) async throws -> CallState {
        if let mine, mine.id == call {
            open()
            return mine
        }
        let joined = try await needAPI().join(call)
        if let mine, mine.id != call { await leave() }
        take(joined)
        self.joined(joined)
        open()
        return joined
    }

    /// JoinCall for the call this device started, once it's live, then its pane opens. Refused, it isn't this
    /// device's after all.
    @discardableResult
    private func joinStarted(_ call: String) async throws -> CallState {
        do {
            let joined = try await needAPI().join(call)
            guard mine?.id == call else { return joined }                // left meanwhile
            take(joined)
            open()
            return joined
        } catch {
            if mine?.id == call { letGo(call) }
            throw error
        }
    }

    /// This device's call view, forward (its pane opened where there's none), once its node has taken the call.
    func open() {
        guard let mine, mine.state == .live else { return }
        opener?(mine)
    }

    /// LeaveCall. The call goes from here at once whatever core answers: leaving never waits on the network.
    func leave() async {
        guard let mine else { return }
        letGo(mine.id)
        guard let api else { return }
        do { take(try await api.leave(mine.id)) } catch { failure = LoadFailure.line("Couldn't leave the call", error) }
    }

    /// This device's call pane was let go from the other side: you switched to another device ("Switch here"), or
    /// left from one. The call isn't this device's any more, and nothing's asked of core: you may still be in it.
    func dropped(_ call: String) {
        guard mine?.id == call else { return }
        letGo(call)
    }

    /// Your mute, here at once and then on core (UpdateCallMember), so every device and the host know. The direct
    /// path hears it too (CallFeed.setMuted).
    func mute(_ on: Bool) async { await updateMe(muted: on, hand: nil) }

    /// Your hand, the same way.
    func hand(_ up: Bool) async { await updateMe(muted: nil, hand: up) }

    /// Who's talking now in this device's call, as its direct path last said (the call view hands it on).
    func heard(speaking handles: [String]) {
        let now = Set(handles)
        if now != speaking { speaking = now }
    }

    private func updateMe(muted: Bool?, hand: Bool?) async {
        guard var call = mine, let me else { return }
        let before = call
        if let i = call.members.firstIndex(where: { $0.member == me }) {   // not attached yet: core's answer says
            if let muted { call.members[i].muted = muted }
            if let hand { call.members[i].hand = hand }
            put(call)
        }
        guard let api else { return }
        do { take(try await api.update(call.id, member: me, muted: muted, hand: hand)) } catch {
            if self.mine?.id == before.id { put(before) }               // core said no: back as it was
            failure = LoadFailure.line("Couldn't change that in the call", error)
        }
    }

    /// InviteCall: agents into this device's call. One finishing a run waits for it to end (busy), unless `force`: Force
    /// Invite stops that run and brings it in (VOICE-40; James, 22556 [23219]). Answered with the call as core has it.
    @discardableResult
    func invite(_ agents: [String], force: Bool = false) async throws -> CallState {
        guard let mine else { throw CallProblem.notInCall }
        let call = try await needAPI().invite(mine.id, agents: agents, force: force)
        if force, self.mine?.id == call.id { forced.formUnion(agents) }
        take(call)
        return call
    }

    /// Force Invite (VOICE-40): one busy agent's run stopped, and it brought into this device's call once that has ended.
    func forceInvite(_ agent: String) async {
        do { try await invite([agent], force: true) } catch {
            failure = LoadFailure.line("Couldn't bring it in", error)
        }
    }

    /// ShowCall: blocks shown in this device's call, under your face, and posted in its channel with their words
    /// (core writes a line naming you when there are none); answered with that post.
    @discardableResult
    func show(_ blocks: [Components.Schemas.Block], text: String? = nil) async throws -> Int {
        guard let mine else { throw CallProblem.notInCall }
        return try await needAPI().show(mine.id, blocks: blocks, text: text)
    }

    /// EndCall: for everyone.
    func endForEveryone() async throws {
        guard let mine else { throw CallProblem.notInCall }
        take(try await needAPI().end(mine.id))
    }

    /// GetCall: one call as core has it now (an ended call's card, from before this run).
    @discardableResult
    func refresh(_ call: String) async throws -> CallState {
        let got = try await needAPI().get(call)
        take(got)
        return got
    }

    /// ListCalls: a channel's live call as core has it (a channel opened before any event about it came).
    func refresh(channel: Int) async {
        guard let api else { return }
        do {
            let calls = try await api.list(channel: channel, live: true)
            if let call = calls.first(where: \.live) { take(call) } else if let gone = liveByChannel[channel] {
                liveByChannel[channel] = nil                               // it ended while no event reached here
                ended[gone.id] = gone
            }
        } catch {
            failure = LoadFailure.line("Couldn't load the thread's call", error)
        }
    }

    // MARK: what core says

    /// A Call as core has it now: an answer, or a `call.started`, `call.updated` or `call.ended` event's (each
    /// carries the Call). Live, it's its channel's; ended, it moves to `ended`, and this device's goes. The call this
    /// device started is joined once its node takes it.
    func take(_ call: CallState) {
        if call.live {
            liveByChannel[call.channel] = call
            ended[call.id] = nil
        } else {
            if liveByChannel[call.channel]?.id == call.id { liveByChannel[call.channel] = nil }
            ended[call.id] = call
        }
        guard let was = mine, was.id == call.id else { return }
        if call.live {
            mine = call
            if let shares = call.shares { sharesEnded(keeping: shares) }
            let busy = Set(call.busy.map(\.agent))
            if !forced.isSubset(of: busy) { forced.formIntersection(busy) }    // in now, or its wait gone: no longer stopping
            if was.state == .starting, call.state == .live {
                Task {
                    do { try await joinStarted(call.id) } catch {
                        failure = LoadFailure.line("Couldn't join the call", error)
                    }
                }
            }
        } else {
            letGo(call.id)
            if was.state == .starting, call.endReason == .error { failure = "The call didn't start: no machine took it." }
        }
    }

    /// An event of the EventsService's stream: `call.started`, `call.updated`, `call.ended`; anything else isn't one.
    func apply(_ kind: String, _ call: CallState?) {
        guard kind.hasPrefix("call."), let call else { return }
        take(call)
    }

    /// Another board signed in to: nothing of the last one's stays.
    func reset(api: CallsAPI?, me: String?) {
        self.api = api
        self.me = me
        liveByChannel = [:]
        ended = [:]
        if let mine { stopSharing(mine.id) }
        mine = nil
        speaking = []
        joinedHere = []
        asked = []
        forced = []
        failure = nil
    }

    private func joined(_ call: CallState) {
        mine = call
        joinedHere.insert(call.id)
    }

    private func letGo(_ call: String) {
        stopSharing(call)                                               // leaving, ended, switched: nothing goes on showing
        mine = nil
        speaking = []
        forced = []
        joinedHere.remove(call)
    }

    /// this device's call changed here: in `mine` and its channel's
    private func put(_ call: CallState) {
        mine = call
        if call.live { liveByChannel[call.channel] = call }
    }

    func needAPI() throws -> CallsAPI {
        guard let api else { throw CallProblem.noBoard }
        return api
    }
}

// MARK: Show in Call

/// What Show in Call shows (ShowCall's blocks): a post's words and its files, a task's card as its ref and title (core
/// links the ref), a file.
enum CallShow {
    static func post(_ m: Message) -> [Components.Schemas.Block] {
        BoardV1.blocks(text: m.body, files: m.attachments.map { "file_\($0.asset.id)" })
    }

    static func task(ref: String, title: String) -> [Components.Schemas.Block] {
        [.init(text: .init(markdown: "**\(ref)** \(title)"))]
    }

    static func file(_ asset: Int) -> [Components.Schemas.Block] { BoardV1.blocks(text: "", files: ["file_\(asset)"]) }
}

extension AppModel {
    /// Show in Call: shown under your face in your call, and posted in its channel.
    func showInCall(_ blocks: [Components.Schemas.Block]) {
        guard calls.mine != nil else {
            notice = "You're not in a call"
            return
        }
        Task {
            do {
                try await calls.show(blocks)
                notice = "Shown in the call"
            } catch {
                calls.failure = LoadFailure.line("Couldn't show it in the call", error)
            }
        }
    }
}

/// Show in Call on a menu (a post's, a task card's, a file's): only while this device is in a call.
struct ShowInCallItem: View {
    @Environment(AppModel.self) private var model
    let blocks: () -> [Components.Schemas.Block]

    var body: some View {
        if model.calls.mine != nil {
            Button { model.showInCall(blocks()) } label: { Label(Self.title, systemImage: "rectangle.inset.filled.and.person.filled") }
                .accessibilityIdentifier("show-in-call")
        }
    }

    #if os(macOS)
    static let title = "Show in Call"
    #else
    static let title = "Show in call"
    #endif
}

/// The Mac's key on a selected post (keys.toml's post.show_in_call, C): shown in your call. True: it was the key.
enum ShowInCallKeys {
    @MainActor static func press(_ id: String, _ m: Message, model: AppModel) -> Bool {
        guard id == "post.show_in_call" else { return false }
        if m.deleted { model.notice = "A deleted post can't be shown" } else { model.showInCall(CallShow.post(m)) }
        return true
    }
}
