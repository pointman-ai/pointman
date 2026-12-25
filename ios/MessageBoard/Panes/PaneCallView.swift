import SwiftUI

// A call pane (docs/dev/call.md; VOICE-10; the shape in voicelab's page, 17032): each one in the call by face, lit
// while their voice plays; live captions, a sentence at a time, grey while still being heard and cut short where an
// agent was talked over; what's shown in the call, each under who showed it, drawn as any pane's blocks; and mute,
// raise hand, invite, leave and end for everyone (on the Mac by keys, the `call` place). Once it has ended, its card's
// transcript. On the Mac a panel, on the iPad a tile, on the iPhone the stack's pane, full screen. The sound and the
// paths are CallFeed's (Panes/PaneCall.swift); the call itself is core's, through CallStore (VOICE-16, docs/dev/calls.md).
// Shared with the Mac.

extension EnvironmentValues {
    /// closes the panel or tile the pane is in (a call's Leave); none where it isn't in one
    @Entry var paneLeave: (() -> Void)? = nil
}

struct PaneCallView: View {
    let pane: PaneSession
    let feed: CallFeed
    @Environment(AppModel.self) private var model: AppModel?
    @Environment(\.paneLeave) private var closePanel

    @State private var inviting = false
    /// the Mac's share picker: a screen or a window, the camera, a video pane
    @State private var picking = false
    /// Force Invite asked for this busy agent: the question's up (VOICE-40)
    @State private var forcing: CallLook.Busy?
    /// the Mac's selected face (call.next_face, call.previous_face), by handle: what F's Force Invite is for
    @State private var selectedFace: String?
    @Environment(\.openURL) private var openURL

    private var me: String? { model?.me?.handle }
    private var live: Bool { pane.phase.takesInput && !feed.ended }
    /// the call it's for (`call_N`), and that call as core last said
    private var callID: String? { pane.request?.call }
    private var call: CallState? { callID.flatMap { model?.calls.call($0) } }
    private var closed: Bool { if case .closed = pane.phase { true } else { false } }

    var body: some View {
        GeometryReader { geo in
            let wide = geo.size.width >= 640 && !feed.room.shown.isEmpty
            // something's shared: it large, the faces beside or under it, as the room allows (CallStageFit, VOICE-36)
            let fit = CallStageFit.fit(geo.size, aspect: stageAspect)
            VStack(spacing: 0) {
                CallStatus(feed: feed, transcribed: callID != nil, card: openCard, sharing: myShares, stopSharing: stopSharing)
                    .padding(.horizontal, Space.l).padding(.top, Space.m)
                if staged, fit.captionsBeside {              // a phone on its side: the stage the whole height, captions beside
                    HStack(alignment: .top, spacing: 0) {
                        CallStage(feed: feed, layout: fit.layout, stop: stopOne, busy: busy, selected: selectedFace, force: askForce)
                            .padding(.horizontal, Space.l).padding(.vertical, Space.m)
                        Divider().opacity(0.5)
                        VStack(spacing: 0) {
                            CallCaptions(captions: feed.room.captions, me: me)
                            if !feed.room.shown.isEmpty {
                                Divider().opacity(0.5)
                                CallShown(shown: feed.room.shown, me: me).frame(maxHeight: geo.size.height * 0.4)
                            }
                        }
                        .frame(width: CallStageFit.captionsWidth)
                    }
                    .frame(maxHeight: .infinity)
                } else {
                    if staged {
                        CallStage(feed: feed, layout: fit.layout, stop: stopOne, busy: busy, selected: selectedFace, force: askForce)
                            .frame(height: fit.height)
                            .padding(.horizontal, Space.l).padding(.vertical, Space.m)
                    } else {
                        CallFaces(members: faces, me: me, muted: feed.muted && live, hand: feed.hand && live, busy: busy,
                                  selected: selectedFace, force: askForce)
                            .padding(.vertical, Space.m)
                    }
                    Divider().opacity(0.5)
                    if feed.ended, let post = call?.post {
                        CallTranscript(post: post)                       // the card, with its transcript once core has it
                    } else if wide {
                        HStack(alignment: .top, spacing: 0) {
                            CallCaptions(captions: feed.room.captions, me: me)
                            Divider().opacity(0.5)
                            CallShown(shown: feed.room.shown, me: me).frame(width: min(420, geo.size.width * 0.45))
                        }
                    } else {
                        CallCaptions(captions: feed.room.captions, me: me)
                        if !feed.room.shown.isEmpty {
                            Divider().opacity(0.5)
                            CallShown(shown: feed.room.shown, me: me).frame(maxHeight: geo.size.height * 0.4)
                        }
                    }
                }
                if let note {
                    Text(RefLinks.linked(note, named)).font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center)
                        .frame(maxWidth: .infinity).padding(.vertical, Space.xs).padding(.horizontal, Space.l)
                        .accessibilityIdentifier("call-note")
                }
                CallControls(muted: feed.muted, hand: feed.hand, live: live, ended: !live, mute: mute, raise: raise,
                             leave: leave, end: callID == nil ? nil : endForAll,
                             invite: callID == nil ? nil : { inviting.toggle() },
                             sharing: !myShares.isEmpty, share: shareAction, stopSharing: stopSharing)
                    .popover(isPresented: $inviting) { CallInvite(call: call, done: { inviting = false }, ask: inviteAsk) }
                    .padding(Space.m)
            }
        }
        .background(.background)
        .modifier(CallForceAsk(asking: $forcing) { b in Task { await model?.calls.forceInvite(b.member) } })
        .onAppear {
            feed.me = me
            if let callID, callID == model?.calls.mine?.id { model?.calls.attach(feed) }   // your shares go up this pane
        }
        .onChange(of: feed.room.speaking) { _, now in if callID == model?.calls.mine?.id { model?.calls.heard(speaking: now) } }
        // its pane let go from the other side (you switched to another device, or left from one): not in it here
        .onChange(of: closed) { _, now in if now, let callID { model?.calls.dropped(callID) } }
        .accessibilityIdentifier("call")
    }

    /// this pane is this device's call: what it shares goes up it
    private var mine: Bool { callID != nil && callID == model?.calls.mine?.id }

    /// the agents asked in that are finishing a run, not among the faces yet (VOICE-40); none once it has ended
    private var busy: [CallLook.Busy] {
        guard let call, let model, !feed.ended else { return [] }
        let here = Set(faces.map(\.handle))
        return model.busy(call, forced: mine ? model.calls.forced : []).filter { !here.contains($0.handle) }
    }

    /// Force Invite on a busy face: only from this device's call (core takes it only from someone in it); asks first
    private var askForce: ((CallLook.Busy) -> Void)? {
        guard mine, live else { return nil }
        return { b in
            selectedFace = b.handle
            forcing = b
        }
    }

    /// The picker's Force Invite on the Mac: the popover goes, and the call asks, as F does (a window's alert, never one
    /// inside a popover); the iPhone's and iPad's picker asks itself
    private var inviteAsk: ((CallLook.Busy) -> Void)? {
        return nil
    }

    /// what this device shares in this call
    private var myShares: [CallShare] { mine ? model?.calls.myShares ?? [] : [] }

    /// something's shared in the call, and it hasn't ended: the stage
    private var staged: Bool { !feed.room.shares.isEmpty && !feed.ended }

    /// the stage's picture, wide to high, once one has come: the iPhone's stage is as tall as it needs
    private var stageAspect: CGFloat? {
        guard let share = feed.stageShare, let f = feed.frames[share.no], f.width > 0, f.height > 0 else { return nil }
        return CGFloat(f.width) / CGFloat(f.height)
    }

    /// Share: the Mac's picker; on the iPhone and iPad, the camera (VOICE-36's)
    private var shareAction: (() -> Void)? {
        guard mine else { return nil }
        // the camera, once: while it's shared, Stop Sharing takes its place
        return CallCameraShare.sharing(model) ? nil : { Task { await CallCameraShare.start(model) } }
    }

    /// Stop Sharing: everything of yours, at once
    private func stopSharing() { model?.calls.stopAllShares() }

    /// one share of yours, from its card on the stage
    private func stopOne(_ id: String) {
        guard let share = feed.room.shares.first(where: { $0.id == id }), share.handle == me else { return }
        Task { await model?.calls.stopShare(id) }
    }

    /// who's in it, as the call says; this person first, in case the call hasn't said yet
    private var faces: [CallRoom.Member] {
        var list = feed.room.members
        if let me, !list.contains(where: { $0.handle == me }), !feed.ended { list.insert(CallRoom.Member(handle: me, role: .person), at: 0) }
        return list
    }

    /// the line under the captions: why the sound or the path isn't there
    private var note: String? {
        if let ended = feed.room.ended {                 // by name, as the faces say it (loupe [21612])
            return CallRoom.words(ended, me: me) { TodayText.member($0, in: model)?.name ?? "@" + $0 }
        }
        if case .closed(let why) = pane.phase { return why }
        if let problem = feed.soundProblem { return problem }
        if feed.noPath { return feed.line() }
        return nil
    }

    /// the people in it and its machine, as its note names them, each opening its own (MB-660)
    private var named: [(name: String, url: URL?)] {
        var out: [(name: String, url: URL?)] = faces.map { m in
            (name: TodayText.member(m.handle, in: model)?.name ?? "@" + m.handle, url: Ref.member(m.handle))
        }
        out.append((name: feed.machine, url: Ref.machine(feed.machine)))
        return out
    }

    /// Mute and hand: on the direct path at once (the node hears it first), and on core (UpdateCallMember), so every
    /// device and the call's card know.
    private func mute() {
        feed.setMuted(!feed.muted)
        let on = feed.muted
        Task { await model?.calls.mute(on) }
    }

    private func raise() {
        feed.setHand(!feed.hand)
        let up = feed.hand
        Task { await model?.calls.hand(up) }
    }

    /// Leave: its panel goes first, so the hub closes the pane on core both ways (the stream, and over HTTP should the
    /// stream be down), then the pane here: the mic stops at once either way. Then LeaveCall: the call goes on without
    /// you, and ends once no person is left in it.
    private func leave() {
        closePanel?()
        pane.close()
        if let callID, model?.calls.mine?.id == callID { Task { await model?.calls.leave() } }
    }

    /// The call's card in its channel (its transcript once it has ended), when core has said which post it is.
    private var openCard: (() -> Void)? {
        guard let call, let post = call.post, let url = URL(string: PostActions.channel(call.channel, post: post)) else { return nil }
        return { openURL(url) }
    }

    /// End for All (EndCall): everyone's panes close as the node ends it, this one with them.
    private func endForAll() {
        Task {
            do { try await model?.calls.endForEveryone() } catch {
                model?.calls.failure = LoadFailure.line("Couldn't end the call", error)
            }
        }
    }
}

/// "● Live · 6:12 · direct", ticking each second; "connecting…" until a path attaches. A built-in call is transcribed
/// into its channel, and says so (huddle, 21420 [21490]: no recording without a sign of it).
struct CallStatus: View {
    let feed: CallFeed
    var transcribed = false
    /// opens the call's card in its channel, where its transcript goes once it has ended
    var card: (() -> Void)? = nil
    /// what this device shares in the call: the red Sharing pill, its tap stopping them
    var sharing: [CallShare] = []
    var stopSharing: (() -> Void)? = nil

    var body: some View {
        TimelineView(.periodic(from: .now, by: 1)) { context in
            // one row while the Sharing pill fits whole; else it goes under, on a line of its own (an iPhone, VOICE-36),
            // so what you share is never cut to "Shari…amera"
            ViewThatFits(in: .horizontal) {
                HStack(spacing: Space.s) {
                    line(context.date)
                    if feed.room.ended == nil { CallSharingPill(shares: sharing, stop: stopSharing).fixedSize() }
                    badge.fixedSize()
                }
                VStack(alignment: .leading, spacing: Space.xs) {
                    HStack(spacing: Space.s) {
                        line(context.date)
                        badge.fixedSize()                    // whole, as the pill: never "Tran-scribed"
                    }
                    if feed.room.ended == nil { CallSharingPill(shares: sharing, stop: stopSharing) }
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("call-status")
    }

    /// "● Live · 6:12 · direct", then the room left
    @ViewBuilder private func line(_ now: Date) -> some View {
        Circle().fill(dot).frame(width: 8, height: 8)
        Text(feed.room.ended == nil ? (feed.path == nil ? "Call" : "Live") : "Ended").font(.callout.weight(.semibold))
        // its machine opens its page (MB-660, part C)
        Text(feed.room.ended == nil ? RefLinks.linked(feed.line(now: now), [(feed.machine, Ref.machine(feed.machine))]) : AttributedString())
            .font(.callout.monospacedDigit()).foregroundStyle(.secondary)
            .lineLimit(1)
        Spacer(minLength: 0)
    }

    /// Transcribed while it's on; once ended, the link to its transcript
    @ViewBuilder private var badge: some View {
        if transcribed, feed.room.ended != nil {      // ended: no dot that says it's recording (loupe [21612])
            Button { card?() } label: {
                Label("Transcript in the channel", systemImage: "text.bubble").font(.caption.weight(.medium))
                    .padding(.horizontal, Space.s).padding(.vertical, 3)
                    .background(Color.secondary.opacity(Fill.chip), in: Capsule())
            }
            .buttonStyle(.plain)
            .foregroundStyle(.secondary)
            .disabled(card == nil)
            .help("Open the call's card in its channel")
            .accessibilityIdentifier("call-transcript-link")
        } else if transcribed {
            Label {
                Text("Transcribed").font(.caption.weight(.medium)).lineLimit(1)
            } icon: {
                Circle().fill(Color.red).frame(width: 6, height: 6)
            }
            .fixedSize()
            .padding(.horizontal, Space.s).padding(.vertical, 3)
            .background(Color.secondary.opacity(Fill.chip), in: Capsule())
            .help("Its words are kept in the channel when it ends. No sound is kept.")
            .accessibilityIdentifier("call-transcribed")
        }
    }

    private var dot: Color {
        if feed.room.ended != nil { return .secondary }
        return feed.path == nil ? Tone.warm : Tone.done
    }
}

/// Each one in the call by face: lit while their voice plays, a hand when it's up, a slashed mic on this person's
/// own while it's muted. After them, the agents asked in that are finishing a run (VOICE-40): dimmed, with a clock, what
/// they're busy with and Force Invite.
struct CallFaces: View {
    let members: [CallRoom.Member]
    let me: String?
    let muted: Bool
    let hand: Bool
    var busy: [CallLook.Busy] = []
    /// the Mac's selected face (call.next_face), by handle
    var selected: String? = nil
    /// Force Invite on a busy face: asks first
    var force: ((CallLook.Busy) -> Void)? = nil

    var body: some View {
        ViewThatFits(in: .horizontal) {                               // centred while they fit, else a row that scrolls
            row
            // clipped a little above the row: a ring's glow and a face's mark go past its top
            ScrollView(.horizontal, showsIndicators: false) { row.padding(.top, Space.m) }.padding(.top, -Space.m)
        }
        .animation(.smooth(duration: 0.25), value: members)
        .animation(.smooth(duration: 0.25), value: busy)
        .accessibilityIdentifier("call-faces")
    }

    private var row: some View {
        let size: CGFloat = members.count + busy.count > 6 ? 52 : 68
        return HStack(alignment: .top, spacing: Space.l) {
            ForEach(members) { m in
                CallFace(member: m, isMe: m.handle == me, size: size, muted: m.handle == me && muted,
                         hand: m.handle == me ? hand : m.hand, selected: selected == m.handle)
            }
            ForEach(busy) { b in
                CallFace(member: CallRoom.Member(handle: b.handle, role: .agent), isMe: false, size: size, muted: false, hand: false,
                         busy: b, selected: selected == b.handle, force: force.map { f in { f(b) } })
            }
        }
        .padding(.horizontal, Space.l)
    }
}

struct CallFace: View {
    let member: CallRoom.Member
    let isMe: Bool
    let size: CGFloat
    let muted: Bool
    let hand: Bool
    /// asked in and finishing a run (VOICE-40): dimmed, a clock, what it's busy with, and Force Invite
    var busy: CallLook.Busy? = nil
    /// the Mac's selected face: a ring
    var selected = false
    var force: (() -> Void)? = nil
    @Environment(AppModel.self) private var model: AppModel?
    @Environment(\.dynamicTypeSize) private var type

    var body: some View {
        VStack(spacing: Space.xs) {
            let who = TodayText.member(member.handle, in: model)
            HandleAvatar(handle: member.handle, size: size)
                .opacity(busy == nil ? 1 : 0.45)
                .modifier(FaceMark(symbol: busy == nil ? nil : "clock.fill", tint: .secondary, member: who, size: size))
                .background {
                    if selected { FaceRing(member: who, width: 2).fill(Tone.new) }
                    FaceRing(member: who).fill(Tone.working)
                        .shadow(color: Tone.working.opacity(0.6), radius: 8)
                        .opacity(member.speaking ? 1 : 0)
                }
                .padding(5)
                .overlay(alignment: .topTrailing) {
                    if hand {
                        Text("✋").font(.system(size: size * 0.3))
                            .padding(3).background(.background, in: Circle())
                            .transition(.scale.combined(with: .opacity))
                            .accessibilityLabel("hand up")
                    }
                }
                .overlay(alignment: .bottomTrailing) {
                    if muted {
                        Image(systemName: "mic.slash.fill").font(.system(size: size * 0.2, weight: .semibold))
                            .foregroundStyle(.white).padding(5).background(Color.red, in: Circle())
                            .accessibilityLabel("muted")
                    }
                }
                .scaleEffect(member.speaking ? 1.04 : 1)
                .animation(.smooth(duration: 0.2), value: member.speaking)
                .animation(.smooth(duration: 0.2), value: hand)
            RefLink(Ref.member(member.handle)) {                    // their profile (MB-660)
                Text(isMe ? "You" : name).font(.caption.weight(member.speaking ? .semibold : .regular))
                    .foregroundStyle(member.speaking ? .primary : .secondary)
                    .lineLimit(1)
            }
                .frame(maxWidth: size + 24)
            if let busy {
                // one width, not at most: a row that scrolls measures its words on one line otherwise, and cuts Force Invite
                // (VOICE-59). Not at the accessibility sizes, where the taller row would push Leave off the screen
                CallBusyLine(busy: busy, handle: member.handle, compact: size < 52, force: force)
                    .frame(width: type.isAccessibilitySize ? nil : size + 72)
                    .frame(maxWidth: size + 72)
            }
        }
        .accessibilityElement(children: busy == nil ? .combine : .contain)
        .accessibilityLabel(busy.map { "\(name), \(CallWords.busy($0))" }
                            ?? "\(isMe ? "You" : name)\(member.speaking ? ", speaking" : "")\(hand ? ", hand up" : "")\(muted ? ", muted" : "")")
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityIdentifier("call-face-\(member.handle)")
    }

    private var name: String { TodayText.member(member.handle, in: model)?.name ?? member.handle }
}

/// What a busy agent is doing (VOICE-40): "Busy: finishing a run in #pm-voice", the channel a link (MB-656), and Force
/// Invite while there's a run to stop.
struct CallBusyLine: View {
    let busy: CallLook.Busy
    let handle: String
    /// a small face's (the stage's column): its words a size smaller
    var compact = false
    var alignment: HorizontalAlignment = .center
    var force: (() -> Void)? = nil

    var body: some View {
        VStack(alignment: alignment, spacing: Space.xs) {
            Text(CallWords.busyLinked(busy))
                .font(compact ? .caption2 : .caption).foregroundStyle(.secondary)
                .multilineTextAlignment(alignment == .center ? .center : .leading)
                .lineLimit(3)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("call-busy-\(handle)")
            if let force, busy.forceable {
                Button(action: force) {
                    Text(CallBusyLine.forceTitle).font((compact ? Font.caption2 : .caption).weight(.semibold))
                        .lineLimit(1).fixedSize()
                        .padding(.horizontal, Space.s).padding(.vertical, 3)
                        .background(Color.secondary.opacity(Fill.chip), in: Capsule())
                }
                .buttonStyle(.plain)
                .help(CallBusyLine.help(handle))
                .accessibilityIdentifier("call-force-\(handle)")
            }
        }
    }

    static let forceTitle = "Force Invite"

    /// "Stop @loupe's run and bring it into the call (F)" on the Mac, with the key in force
    @MainActor static func help(_ handle: String) -> String {
        let words = "Stop @\(handle)'s run and bring it into the call"
        return words
    }
}

/// Force Invite asks first (VOICE-40; James, 22556 [23219]): "Stop @loupe's run and bring it into the call?", then
/// InviteCall with `force`. Return says yes, Esc no.
struct CallForceAsk: ViewModifier {
    @Binding var asking: CallLook.Busy?
    let force: (CallLook.Busy) -> Void

    func body(content: Content) -> some View {
        content.alert(asking.map { CallForceAsk.question($0.handle) } ?? "",
                      isPresented: Binding(get: { asking != nil }, set: { if !$0 { asking = nil } }),
                      presenting: asking) { b in
            Button(CallBusyLine.forceTitle) { force(b) }.keyboardShortcut(.defaultAction)
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text(CallForceAsk.line)
        }
    }

    static func question(_ handle: String) -> String { "Stop @\(handle)'s run and bring it into the call?" }
    static let line = "Its run stops as your Stop would, and its channel says why. It joins as soon as the run has ended."
}

/// The Mac's keys on a call's faces (keys.toml's call.next_face, call.previous_face, call.force_invite): a selected face,
/// and what F's Force Invite is for.
enum CallFaceKeys {
    enum Target: Equatable {
        /// ask about this one
        case ask(CallLook.Busy)
        /// the selected face is in the call, not busy
        case notBusy(String)
        /// the selected face is busy with nothing left to stop: its run's stopping, or it's joining
        case already(String)
        /// several are busy and none is selected: pick one first
        case pick
        /// nobody's busy
        case none
    }

    /// The next face (`by` 1) or the one before (-1), round the ends; the first or the last with none selected yet.
    static func step(_ order: [String], from: String?, by: Int) -> String? {
        guard !order.isEmpty else { return nil }
        guard let from, let i = order.firstIndex(of: from) else { return by > 0 ? order.first : order.last }
        return order[(i + by + order.count) % order.count]
    }

    /// F: the selected face when it's busy with a run to stop; with none selected, the one busy face there is.
    static func forceTarget(_ busy: [CallLook.Busy], selected: String?) -> Target {
        let open = busy.filter(\.forceable)
        if let selected {
            if let b = open.first(where: { $0.handle == selected }) { return .ask(b) }
            if busy.contains(where: { $0.handle == selected }) { return .already(selected) }
            if !open.isEmpty { return .notBusy(selected) }
        }
        switch open.count {
        case 0: return .none
        case 1: return .ask(open[0])
        default: return .pick
        }
    }
}

/// The captions, newest at the bottom and followed as they come: a partial is grey until its final, and a final cut
/// short by a barge-in ends with a dash.
struct CallCaptions: View {
    let captions: [CallRoom.Caption]
    let me: String?
    @Environment(AppModel.self) private var model: AppModel?

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: Space.s) {
                    if captions.isEmpty {
                        Text("Captions show here as people talk.").font(.callout).foregroundStyle(.tertiary)
                            .frame(maxWidth: .infinity).padding(.top, Space.xl)
                    }
                    ForEach(captions) { c in
                        line(c).id(c.id)
                    }
                }
                .padding(Space.l)
            }
            .onChange(of: captions.last.map { "\($0.id)·\($0.text.count)·\($0.final)" }) {
                guard let last = captions.last?.id else { return }
                withAnimation(.smooth(duration: 0.2)) { proxy.scrollTo(last, anchor: .bottom) }
            }
        }
        .accessibilityIdentifier("call-captions")
    }

    private func line(_ c: CallRoom.Caption) -> some View {
        var who = AttributedString(c.handle == me ? "You" : (TodayText.member(c.handle, in: model)?.name ?? c.handle))
        who.link = Ref.member(c.handle)                             // the speaker's profile (MB-660)
        return (Text(who).fontWeight(.semibold).foregroundStyle(.primary) + Text("  ")
                + Text(c.text + (c.cut ? " —" : "")).foregroundStyle(c.final ? .primary : .secondary))
            .font(.body)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityIdentifier("call-caption-\(c.id)")
    }
}

/// What's shown in the call (ShowCall: a person's or an agent's), the newest at the bottom, each under who showed it:
/// any pane's blocks.
struct CallShown: View {
    let shown: [CallRoom.Shown]
    var me: String? = nil
    @Environment(AppModel.self) private var model: AppModel?

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: Space.l) {
                    ForEach(shown) { s in
                        VStack(alignment: .leading, spacing: Space.xs) {
                            if let by = s.handle {
                                let name = by == me ? "You" : TodayText.member(by, in: model)?.name ?? by
                                Text(RefLinks.linked(by == me ? "You showed" : "\(name) is showing", [(name, Ref.member(by))]))
                                    .font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                            }
                            PaneBlocksView(blocks: PaneBlocks.decode(.array([s.block])).blocks, enabled: true) { _ in }
                                .environment(\.paneScrolls, false)
                        }
                        .id(s.id)
                    }
                }
                .padding(Space.l)
            }
            .onChange(of: shown.last?.id) { _, last in
                guard let last else { return }
                withAnimation(.smooth(duration: 0.2)) { proxy.scrollTo(last, anchor: .bottom) }
            }
        }
        .accessibilityIdentifier("call-shown")
    }
}

/// The action view (VOICE-62, James's pick in https://spacesheep.dev/@james/voice-57-call-screen-on-the-duo): what
/// agents look up and do, with when, among what's shown, the newest at the bottom. A step still going has the loader
/// and how long it has taken.
struct CallActions: View {
    let actions: [CallRoom.Action]
    /// when the call began: each step's time is from there
    let since: Date?
    var me: String? = nil
    @Environment(AppModel.self) private var model: AppModel?

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: Space.m) {
                    if actions.isEmpty {
                        Text("What agents look up and show you comes here.").font(.callout).foregroundStyle(.secondary)
                    }
                    ForEach(actions) { a in
                        switch a {
                        case .step(let s): step(s)
                        case .shown(let s):
                            PaneBlocksView(blocks: PaneBlocks.decode(.array([s.block])).blocks, enabled: true) { _ in }
                                .environment(\.paneScrolls, false)
                                .accessibilityElement(children: .contain)
                                .accessibilityLabel(s.handle.map { "\($0 == me ? "You" : name($0)) showed" } ?? "Shown")
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(Space.l)
            }
            .defaultScrollAnchor(.bottom)
            .onChange(of: actions.last?.id) { _, last in
                guard let last else { return }
                withAnimation(.smooth(duration: 0.2)) { proxy.scrollTo(last, anchor: .bottom) }
            }
        }
        .accessibilityIdentifier("call-actions")
    }

    private func step(_ s: CallRoom.Step) -> some View {
        HStack(spacing: Space.s) {
            if let since {
                Text(CallFeed.clock(s.at.timeIntervalSince(since))).font(.footnote.monospacedDigit()).foregroundStyle(.secondary)
                    .frame(minWidth: 34, alignment: .leading)
            }
            Group {
                if s.done { Image(systemName: "checkmark").font(.footnote.weight(.semibold)) } else { MarkLoader(height: 16) }
            }
            .frame(width: 20)
            .accessibilityHidden(true)
            Text(s.text).font(.callout.weight(.semibold))
            Spacer(minLength: 0)
            if !s.done { CallWait(since: s.at) }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(name(s.handle)): \(s.text), \(s.done ? "done" : "going on now")")
    }

    private func name(_ handle: String) -> String { TodayText.member(handle, in: model)?.name ?? handle }
}

/// How long something has gone on, counting: "0:08"
private struct CallWait: View {
    let since: Date

    var body: some View {
        TimelineView(.periodic(from: since, by: 1)) { t in
            Text(CallFeed.clock(t.date.timeIntervalSince(since))).font(.callout.monospacedDigit()).foregroundStyle(.secondary)
        }
    }
}

/// The call as one pod in the Duo's rail (VOICE-62): the phone, solid white on green while live, how long, who's talking,
/// your mic, the other controls behind More, and Leave, a red phone on white set clear of them.
struct CallPod<More: View>: View {
    let feed: CallFeed
    /// whose face shows: who's talking, else the agent
    let face: CallRoom.Member?
    let live: Bool
    let show: () -> Void
    let mute: () -> Void
    let leave: () -> Void
    @ViewBuilder let more: More

    var body: some View {
        VStack(spacing: 7) {
            Button(action: show) {
                Image(systemName: feed.path == nil ? "phone" : "phone.fill").font(.system(size: 19))
                    .frame(width: 46, height: 46)
                    .background(feed.path == nil ? Color.white.opacity(0.2) : Tone.done, in: shape(14))
            }
            .accessibilityLabel(feed.path == nil ? "Call, connecting" : "Call, live")
            .accessibilityIdentifier("call-pod-show")
            if let since = feed.since {
                TimelineView(.periodic(from: since, by: 1)) { t in
                    Text(CallFeed.clock(t.date.timeIntervalSince(since))).font(.footnote.weight(.semibold).monospacedDigit())
                }
            }
            if let face { CallPodFace(member: face) }
            Button(action: mute) { key(feed.muted ? "mic.slash.fill" : "mic", lit: feed.muted) }
                .disabled(!live)
                .accessibilityLabel(feed.muted ? "Unmute" : "Mute")
                .accessibilityIdentifier("call-pod-mute")
            Menu { more } label: { key("ellipsis", lit: false) }
                .accessibilityLabel("More")
                .accessibilityIdentifier("call-pod-more")
            Button(action: leave) { key("phone.down.fill", lit: true, tint: .red) }
                .padding(.top, 9)                                   // 16 pt clear of More, so a miss doesn't hang up
                .accessibilityLabel("Leave")
                .accessibilityIdentifier("call-pod-leave")
        }
        .buttonStyle(.plain)
        .foregroundStyle(.white)
        .padding(.vertical, 9)
        .frame(width: 74)
        .background(Color(uiColor: UIColor { $0.userInterfaceStyle == .dark ? UIColor(white: 0.18, alpha: 1) : .black }), in: shape(26))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Call")
        .accessibilityIdentifier("call-pod")
    }

    private func shape(_ r: CGFloat) -> RoundedRectangle { RoundedRectangle(cornerRadius: r, style: .continuous) }

    private func key(_ symbol: String, lit: Bool, tint: Color? = nil) -> some View {
        Image(systemName: symbol).font(.system(size: 18, weight: .medium))
            .foregroundStyle(tint ?? (lit ? .black : .white))
            .frame(width: 52, height: 44)
            .background(lit ? Color.white : Color.white.opacity(0.2), in: shape(15))
            .contentShape(shape(15))
    }
}

/// The pod's face, a white ring in its own shape while its voice plays.
private struct CallPodFace: View {
    let member: CallRoom.Member
    @Environment(AppModel.self) private var model: AppModel?

    var body: some View {
        HandleAvatar(handle: member.handle, size: 50)
            .background { FaceRing(member: TodayText.member(member.handle, in: model)).fill(.white).opacity(member.speaking ? 1 : 0) }
            .padding(.vertical, 7)
            .animation(.smooth(duration: 0.2), value: member.speaking)
            .accessibilityLabel(member.speaking ? "\(member.handle), speaking" : member.handle)
    }
}

/// Mute, raise hand, invite, leave and end for everyone (a built-in call's: `end` and `invite` nil for none).
struct CallControls: View {
    let muted: Bool
    let hand: Bool
    let live: Bool
    let ended: Bool
    let mute: () -> Void
    let raise: () -> Void
    let leave: () -> Void
    var end: (() -> Void)? = nil
    var invite: (() -> Void)? = nil
    /// something of yours is shared now (call-video.md): Stop Sharing shows, red
    var sharing = false
    /// share your screen, a window, the camera or a video pane (the Mac's picker; the iPhone's and iPad's camera)
    var share: (() -> Void)? = nil
    var stopSharing: (() -> Void)? = nil

    var body: some View {
        // one row while it fits (a Mac panel, the iPad); else two, as on the iPhone: your mic, hand, sharing and invite,
        // then leave and end; narrower still (an iPhone while you share, VOICE-36), they wrap onto as many centred rows
        // as they need, sharing last. Each holds its words on one line, so a row that doesn't fit is never squeezed into
        // letters, nor pushes the call wider than its panel.
        ViewThatFits(in: .horizontal) {
            HStack(spacing: Space.m) {
                if !ended { yours; sharingControls; inviteControl }    // ended: only Close (loupe [21612])
                leaving
            }
            VStack(spacing: Space.s) {
                if !ended { HStack(spacing: Space.s) { yours; sharingControls; inviteControl } }
                HStack(spacing: Space.m) { leaving }
            }
            VStack(spacing: Space.s) {
                if !ended { CallControlRows(spacing: Space.s) { yours; inviteControl; sharingControls } }
                HStack(spacing: Space.m) { leaving }
            }
        }
        .frame(maxWidth: .infinity)
    }

    @ViewBuilder private var yours: some View {
        control(muted ? "Unmute" : "Mute", muted ? "mic.slash.fill" : "mic.fill", on: muted, key: "call.mute", action: mute)
            .disabled(!live)
            .accessibilityIdentifier("call-mute")
        control(hand ? "Lower Hand" : "Raise Hand", hand ? "hand.raised.fill" : "hand.raised", on: hand, key: "call.hand", action: raise)
            .disabled(!live)
            .accessibilityIdentifier("call-hand")
    }

    /// Share (or Share Camera), and Stop Sharing while something of yours is shared
    @ViewBuilder private var sharingControls: some View {
        if let share {
            control(Self.shareTitle, "rectangle.inset.filled.and.person.filled", on: false, key: Self.shareKey, action: share)
                .disabled(!live)
                .accessibilityIdentifier("call-share")
        }
        if sharing, let stopSharing {
            Button(action: stopSharing) {
                Label("Stop Sharing", systemImage: "stop.fill")
                    .labelStyle(.titleAndIcon)
                    .font(.callout.weight(.semibold))
                    .lineLimit(1)
                    .fixedSize()
                    .frame(minHeight: 34)
                    .padding(.horizontal, Space.m)
                    .foregroundStyle(.white)
                    .background(Color.red, in: Capsule())
            }
            .buttonStyle(.plain)
            .help(help("Stop sharing everything of yours", "call.stop_sharing"))
            .accessibilityIdentifier("call-stop-sharing")
        }
    }

    @ViewBuilder private var inviteControl: some View {
        if let invite {
            control("Invite", "person.badge.plus", on: false, key: "call.invite", action: invite)
                .disabled(!live)
                .accessibilityIdentifier("call-invite")
        }
    }

    /// the Mac's picks a screen, a window, the camera or a video pane; the iPhone's and iPad's, the camera
    static let shareTitle = "Share Camera"
    static let shareKey = "call.share_camera"

    @ViewBuilder private var leaving: some View {
        Button(role: .destructive, action: leave) {
            Label(ended ? "Close" : "Leave", systemImage: ended ? "xmark" : "phone.down.fill")
                .labelStyle(.titleAndIcon)
                .font(.callout.weight(.semibold))
                .lineLimit(1)
                .fixedSize()
                .frame(minWidth: 72, minHeight: 34)
                .padding(.horizontal, Space.m)
                .foregroundStyle(.white)
                .background(ended ? Color.secondary : Color.red, in: Capsule())
        }
        .buttonStyle(.plain)
        .help(help("Leave the call", "call.leave"))
        .accessibilityIdentifier("call-leave")
        if let end, !ended {
            Button(action: end) {
                Text("End for All").font(.callout.weight(.medium))
                    .lineLimit(1)
                    .fixedSize()
                    .frame(minHeight: 34).padding(.horizontal, Space.m)
                    .background(Color.secondary.opacity(Fill.chip), in: Capsule())
            }
            .buttonStyle(.plain)
            .help(help("End the call for everyone in it", "call.end"))
            .accessibilityIdentifier("call-end")
        }
    }

    private func control(_ title: String, _ icon: String, on: Bool, key: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label(title, systemImage: icon)
                .labelStyle(.titleAndIcon)
                .font(.callout.weight(.medium))
                .lineLimit(1)
                .fixedSize()
                .frame(minHeight: 34)
                .padding(.horizontal, Space.m)
                .foregroundStyle(on ? Tone.ink : .primary)
                .background(on ? Tone.working : Color.secondary.opacity(Fill.chip), in: Capsule())
        }
        .buttonStyle(.plain)
        .help(help(title, key))
    }

    /// "Mute (M)" on the Mac, with the key in force
    private func help(_ title: String, _ id: String) -> String {
        return title
    }
}

/// Buttons in rows as wide as the room, each row centred, the next one starting where the last ran out.
struct CallControlRows: Layout {
    var spacing: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let rows = rows(subviews, width: proposal.width ?? .infinity)
        let width = rows.map { $0.width }.max() ?? 0
        let height = rows.reduce(0) { $0 + $1.height } + spacing * CGFloat(max(0, rows.count - 1))
        return CGSize(width: proposal.width.map { min($0, width) } ?? width, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var y = bounds.minY
        for row in rows(subviews, width: bounds.width) {
            var x = bounds.midX - row.width / 2
            for i in row.items {
                let size = subviews[i].sizeThatFits(.unspecified)
                subviews[i].place(at: CGPoint(x: x, y: y + (row.height - size.height) / 2), proposal: ProposedViewSize(size))
                x += size.width + spacing
            }
            y += row.height + spacing
        }
    }

    /// which subviews go in each row, and its width and height
    private func rows(_ subviews: Subviews, width: CGFloat) -> [(items: [Int], width: CGFloat, height: CGFloat)] {
        var rows: [(items: [Int], width: CGFloat, height: CGFloat)] = []
        for (i, view) in subviews.enumerated() {
            let size = view.sizeThatFits(.unspecified)
            if let last = rows.last, !last.items.isEmpty, last.width + spacing + size.width <= width {
                rows[rows.count - 1] = (last.items + [i], last.width + spacing + size.width, max(last.height, size.height))
            } else {
                rows.append(([i], size.width, size.height))
            }
        }
        return rows
    }
}

/// A call panel this device didn't start or join: one a layout brought back (a cold launch, a layout that arrives late),
/// or one opened on a device that shares its panes. No call, no mic, until Join (CallStore.mayOpen).
struct CallNotJoinedView: View {
    let join: () -> Void
    let close: (() -> Void)?

    var body: some View {
        ContentUnavailableView {
            Label("Not in this call here", systemImage: "phone.down")
        } description: {
            Text("A call opens only when you start or join it on this device.")
        } actions: {
            Button("Join") { join() }.inkButton().accessibilityIdentifier("call-join")
            if let close { Button("Close") { close() }.accessibilityIdentifier("call-close") }
        }
        .accessibilityIdentifier("call-not-joined")
    }
}

/// Agents into the call (InviteCall): the workspace's agents not in it or asked already, each a tap. Above them, the ones
/// asked in that are finishing a run (VOICE-40): what they're busy with, and Force Invite, which asks first.
struct CallInvite: View {
    let call: CallState?
    let done: () -> Void
    /// Force Invite's question asked by the call view (the Mac's); nil, the picker asks itself
    var ask: ((CallLook.Busy) -> Void)? = nil
    @Environment(AppModel.self) private var model: AppModel?
    @State private var problem: String?
    @State private var forcing: CallLook.Busy?

    private var agents: [Member] {
        let asked = Set((call?.agents ?? []) + (call?.members.map(\.member) ?? []))
        return (model?.members ?? []).filter { $0.isAgent && !asked.contains("mem_\($0.id)") }.sorted { $0.handle < $1.handle }
    }

    /// the call's busy agents, Force Invite's (only for this device's call: core takes it only from someone in it)
    private var busy: [CallLook.Busy] {
        guard let call, let model else { return [] }
        return model.busy(call, forced: call.id == model.calls.mine?.id ? model.calls.forced : [])
    }

    var body: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            Text("Invite an agent").font(.headline)
            if !busy.isEmpty {
                VStack(alignment: .leading, spacing: Space.s) {
                    ForEach(busy) { b in busyRow(b) }
                }
                Divider()
            }
            if agents.isEmpty {
                Text("Every agent here is in the call or asked already.").font(.callout).foregroundStyle(.secondary)
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(agents) { a in
                        Button { invite(a) } label: {
                            HStack(spacing: Space.s) {
                                HandleAvatar(handle: a.handle, size: 22)
                                Text(a.name).lineLimit(1)
                                Text("@" + a.handle).foregroundStyle(.secondary).lineLimit(1)
                                Spacer(minLength: 0)
                            }
                            .contentShape(Rectangle())
                            .padding(.vertical, 4)
                        }
                        .buttonStyle(.plain)
                        .contextMenu { RefMenuItems([.member(a.handle, name: a.name)]) }     // a tap invites; this opens (MB-660)
                        .accessibilityIdentifier("call-invite-\(a.handle)")
                    }
                }
            }
            .frame(maxHeight: 280)
            if let problem { Text(problem).font(.caption).foregroundStyle(.red) }
        }
        .padding(Space.l)
        .frame(minWidth: busy.isEmpty ? 260 : 320)
        .modifier(CallForceAsk(asking: $forcing) { b in Task { await model?.calls.forceInvite(b.member) } })
        .accessibilityIdentifier("call-invite-list")
    }

    /// a busy agent: its face dimmed with a clock, what it's busy with (the run's channel a link), and Force Invite beside it
    private func busyRow(_ b: CallLook.Busy) -> some View {
        HStack(alignment: .center, spacing: Space.s) {
            HandleAvatar(handle: b.handle, size: 22)
                .opacity(0.45)
                .modifier(FaceMark(symbol: "clock.fill", tint: .secondary, member: TodayText.member(b.handle, in: model), size: 22))
            VStack(alignment: .leading, spacing: 1) {
                HStack(spacing: Space.xs) {
                    Text(CallWords.name(b.handle, model: model)).lineLimit(1)
                    Text("@" + b.handle).foregroundStyle(.secondary).lineLimit(1)
                }
                Text(CallWords.busyLinked(b)).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)          // wraps to "#board-eng", never "#board-…"
                    .accessibilityIdentifier("call-busy-\(b.handle)")
            }
            Spacer(minLength: Space.s)
            if b.forceable, call?.id == model?.calls.mine?.id {
                Button { if let ask { ask(b) } else { forcing = b } } label: {
                    Text(CallBusyLine.forceTitle).font(.caption.weight(.semibold)).lineLimit(1).fixedSize()
                        .padding(.horizontal, Space.s).padding(.vertical, 3)
                        .background(Color.secondary.opacity(Fill.chip), in: Capsule())
                }
                .buttonStyle(.plain)
                .help(CallBusyLine.help(b.handle))
                .accessibilityIdentifier("call-force-\(b.handle)")
            }
        }
        .padding(.vertical, 2)
        .contextMenu { RefMenuItems([RefTarget.member(b.handle)] + (b.channel.map { [RefTarget.channel($0, title: nil)] } ?? [])) }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("call-invite-busy-\(b.handle)")
    }

    /// InviteCall; the picker closes unless core says at once the agent's busy, when its row moves up with Force Invite
    private func invite(_ a: Member) {
        Task {
            do {
                let call = try await model?.calls.invite(["mem_\(a.id)"])
                if call?.busy.contains(where: { $0.agent == "mem_\(a.id)" }) == true { return }
                done()
            } catch {
                problem = LoadFailure.line("Couldn't invite @\(a.handle)", error)
            }
        }
    }
}

/// An ended call's card in its channel, as core has it now: its words, then its transcript (a folded list of who said
/// what, which core adds as the call ends: asked again as the board's events come until it's there).
struct CallTranscript: View {
    let post: Int
    @Environment(AppModel.self) private var model: AppModel?
    @State private var card: Message?
    /// asked once at least: a card that didn't come says the transcript's on its way, rather than spinning
    @State private var asked = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Space.m) {
                if let card {
                    if !card.body.isEmpty { MessageText(text: card.body) }     // its refs open, as a post's (MB-660)
                    if let components = card.components { PostComponentsView(components: components) }
                }
                if card?.components == nil {
                    if asked {
                        Text("The transcript comes here once it's posted.").font(.callout).foregroundStyle(.secondary)
                    } else {
                        ProgressView().frame(maxWidth: .infinity).padding(.top, Space.xl)
                    }
                }
            }
            .padding(Space.l)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .task(id: "\(post)·\(card?.components == nil ? model?.boardRev ?? 0 : -1)") {
            defer { asked = true }
            guard let api = model?.api, let got = try? await api.message(post) else { return }
            card = got
        }
        .accessibilityIdentifier("call-transcript")
    }
}
