import SwiftUI

// The call on the iPhone Duo (VOICE-62; James's pick, Side Call, in
// https://spacesheep.dev/@james/voice-57-call-screen-on-the-duo): a pod in the strip down the right edge, one line of
// captions, and its pane as the action view, which only the person opens. ✕ on that pane puts it away; Leave leaves.

/// What you can do in a call, the same from its pane and its pod.
@MainActor
struct CallMoves {
    let pane: PaneSession
    let feed: CallFeed
    let model: AppModel?
    /// closes the panel or tile the pane is in
    var close: (() -> Void)? = nil

    private var callID: String? { pane.request?.call }
    /// it's this device's call: what it shares goes up it
    var mine: Bool { callID != nil && callID == model?.calls.mine?.id }
    /// what this device shares in it
    var shares: [CallShare] { mine ? model?.calls.myShares ?? [] : [] }

    /// Mute and hand: on the direct path at once (the node hears it first), and on core (UpdateCallMember), so every
    /// device and the call's card know.
    func mute() {
        feed.setMuted(!feed.muted)
        let on = feed.muted
        Task { await model?.calls.mute(on) }
    }

    func raise() {
        feed.setHand(!feed.hand)
        let up = feed.hand
        Task { await model?.calls.hand(up) }
    }

    /// Leave: its panel goes first, so the hub closes the pane on core both ways (the stream, and over HTTP should the
    /// stream be down), then the pane here: the mic stops at once either way. Then LeaveCall: the call goes on without
    /// you, and ends once no person is left in it.
    func leave() {
        let mine = mine
        close?()
        pane.close()
        if mine { Task { await model?.calls.leave() } }
    }

    /// End for All (EndCall): everyone's panes close as the node ends it, this one with them.
    func endForAll() {
        Task {
            do { try await model?.calls.endForEveryone() } catch {
                model?.calls.failure = LoadFailure.line("Couldn't end the call", error)
            }
        }
    }

    /// Share: the camera (VOICE-36's), once: while it's shared, Stop Sharing takes its place
    var share: (() -> Void)? {
        guard mine, !CallCameraShare.sharing(model) else { return nil }
        return { Task { await CallCameraShare.start(model) } }
    }

    /// Stop Sharing: everything of yours, at once
    func stopSharing() { model?.calls.stopAllShares() }
}

extension TouchTiles {
    /// This pane is this device's live call, and the call has its pod: the pane is the action view.
    func isAction(_ panel: Panel) -> Bool { callPodded && panel.content?.call.map { callOn?($0) ?? false } ?? false }

    func title(_ panel: Panel, model: AppModel) -> String {
        isAction(panel) ? CallActions.title : TileTitles.title(panel.content, model: model)
    }

    func symbol(_ panel: Panel) -> String { isAction(panel) ? CallActions.symbol : panel.content?.symbol ?? "plus.square.dashed" }

    /// Its icon: its extension's logo, else its symbol.
    func mark(_ panel: Panel, size: CGFloat) -> PaneMark {
        PaneMark(ext: isAction(panel) ? nil : panel.content?.ext, symbol: symbol(panel), size: size)
    }

    /// The call in the pod: its pane, once it's open.
    func podCall(_ model: AppModel) -> (panel: UUID, pane: PaneSession, feed: CallFeed)? {
        for p in order where isAction(p) {
            guard let pane = model.paneHub?.session(p.id), let feed = pane.call, !feed.ended else { continue }
            if case .closed = pane.phase { continue }
            return (p.id, pane, feed)
        }
        return nil
    }
}

extension CallRoom {
    /// Whose face the pod shows: another who's talking, you while you talk or are muted, else the agent.
    func podFace(me: String?, muted: Bool) -> Member? {
        members.first { $0.speaking && $0.handle != me } ?? members.first { $0.handle == me && ($0.speaking || muted) }
            ?? members.first { $0.role == .agent } ?? members.first { $0.handle != me }
    }

    /// The caption bar's one line.
    enum Line: Equatable {
        case caption(Caption)
        case step(Step)
        case muted
    }

    /// Someone else's words while they talk, then what's being looked up, then that you're muted, else the last words.
    func line(me: String?, muted: Bool) -> Line? {
        let last = captions.last
        if let last, last.handle != me, members.contains(where: { $0.handle == last.handle && $0.speaking }) { return .caption(last) }
        if let step = steps.last(where: { !$0.done }) { return .step(step) }
        return muted ? .muted : last.map(Line.caption)
    }
}

/// The pod with everything behind it.
struct SideCallPod: View {
    let panel: UUID
    let pane: PaneSession
    let feed: CallFeed
    /// the action view is on screen
    let open: Bool
    /// on the open Duo's black edge (MB-1222)
    var edge = false
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    @State private var inviting = false

    var body: some View {
        let moves = CallMoves(pane: pane, feed: feed, model: model, close: { [tiles, panel] in
            withAnimation(.snappy(duration: 0.2)) { tiles.close(panel, leaving: true) }
        })
        let me = model.me?.handle
        let live = pane.phase.takesInput
        CallPod(feed: feed, face: feed.room.podFace(me: me, muted: feed.muted), live: live, open: open, edge: edge,
                stopSharing: moves.shares.isEmpty ? nil : { moves.stopSharing() },
                show: { withAnimation(TilesView.spring) { if open { tiles.putAway(panel) } else { tiles.showAction(panel) } } },
                mute: moves.mute, leave: moves.leave) {
            Section("Transcribed into its channel") {
                Button(action: moves.raise) { Label(feed.hand ? "Lower Hand" : "Raise Hand", systemImage: "hand.raised") }
                if let share = moves.share { Button(action: share) { Label("Share Camera", systemImage: "video") } }
                Button { inviting = true } label: { Label("Invite", systemImage: "person.badge.plus") }
            }
            .disabled(!live)
            Button(role: .destructive, action: moves.endForAll) { Label("End for All", systemImage: "phone.down") }
        }
        .popover(isPresented: $inviting) {
            CallInvite(call: pane.request?.call.flatMap { model.calls.call($0) }, done: { inviting = false })
        }
        .onChange(of: open ? feed.room.actions.last?.id : nil, initial: true) { _, id in if let id { feed.seenAction = id } }
    }
}

/// The call as one pod (VOICE-62): the phone, solid white on green while live, how long (its red dot: it's being
/// transcribed), who's talking, your mic, the other controls behind More, and Leave, a red phone on white set clear of them.
struct CallPod<More: View>: View {
    let feed: CallFeed
    /// whose face shows: who's talking, else the agent
    let face: CallRoom.Member?
    let live: Bool
    /// the action view shows now
    let open: Bool
    /// on a black edge: no box of its own, and the face in the phone's place
    var edge = false
    /// you share something: a red key in the face's place stops it (on the edge, under the time)
    var stopSharing: (() -> Void)? = nil
    let show: () -> Void
    let mute: () -> Void
    let leave: () -> Void
    @ViewBuilder let more: More

    var body: some View {
        VStack(spacing: 7) {
            Button(action: show) {
                if edge, feed.path != nil, let face {
                    CallPodFace(member: face, rest: 0.3)
                } else {
                    Image(systemName: feed.path == nil ? "phone" : "phone.fill").font(.system(size: 19))
                        .frame(width: 46, height: 46)
                        .background(feed.path == nil ? Color.white.opacity(0.2) : Tone.done, in: shape(14))
                        .contentShape(shape(14))
                }
            }
            .hoverEffect(.highlight)
            .accessibilityLabel(feed.path == nil ? "Call, connecting" : "Call, live")
            .accessibilityHint(open ? "Hides the action view" : "Shows the action view")
            .accessibilityIdentifier("call-pod-show")
            if let since = feed.since {
                TimelineView(.periodic(from: since, by: 1)) { t in
                    HStack(spacing: 4) {
                        Circle().fill(.red).frame(width: 6, height: 6)
                        Text(CallFeed.clock(t.date.timeIntervalSince(since))).font(.system(size: 13, weight: .semibold).monospacedDigit())
                    }
                }
                .accessibilityElement(children: .combine)
                .accessibilityValue("Transcribed into its channel")
            }
            if let stopSharing {
                Button(action: stopSharing) { key("video.slash.fill", fill: .red) }
                    .accessibilityLabel("Stop Sharing")
                    .accessibilityIdentifier("call-pod-stop-sharing")
            } else if !edge, let face {
                CallPodFace(member: face)
            }
            Button(action: mute) { key(feed.muted ? "mic.slash.fill" : "mic", tint: feed.muted ? .black : .white, fill: feed.muted ? .white : nil) }
                .disabled(!live)
                .accessibilityLabel(feed.muted ? "Unmute" : "Mute")
                .accessibilityIdentifier("call-pod-mute")
            Menu { more } label: { key("ellipsis") }
                .accessibilityLabel("More")
                .accessibilityIdentifier("call-pod-more")
            Button(action: leave) { key("phone.down.fill", tint: .red, fill: .white) }
                .padding(.top, 9)                                   // 16 pt clear of More, so a miss doesn't hang up
                .accessibilityLabel("Leave")
                .accessibilityIdentifier("call-pod-leave")
        }
        .buttonStyle(PodPress())
        .foregroundStyle(.white)
        .padding(.vertical, 9)
        .frame(width: 74)
        .background(Color(uiColor: UIColor { $0.userInterfaceStyle == .dark ? UIColor(white: 0.18, alpha: 1) : .black }).opacity(edge ? 0 : 1), in: shape(26))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Call")
        .accessibilityIdentifier("call-pod")
    }

    private func shape(_ r: CGFloat) -> RoundedRectangle { RoundedRectangle(cornerRadius: r, style: .continuous) }

    private func key(_ symbol: String, tint: Color = .white, fill: Color? = nil) -> some View {
        Image(systemName: symbol).font(.system(size: 18, weight: .medium))
            .foregroundStyle(tint)
            .frame(width: 52, height: 44)
            .background(fill ?? .white.opacity(edge ? 0 : 0.2), in: shape(15))
            .contentShape(shape(15))
            .hoverEffect(.highlight)
    }
}

/// A pod key, or the edge's, held down: smaller and dimmed.
struct PodPress: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .opacity(configuration.isPressed ? 0.6 : 1)
            .scaleEffect(configuration.isPressed ? 0.92 : 1)
            .animation(.easeOut(duration: 0.08), value: configuration.isPressed)
    }
}

/// The pod's face, a white ring in its own shape while its voice plays.
private struct CallPodFace: View {
    let member: CallRoom.Member
    /// the ring's opacity while it's quiet: a dark face shows on a black edge
    var rest = 0.0
    @Environment(AppModel.self) private var model: AppModel?

    var body: some View {
        let who = TodayText.member(member.handle, in: model)
        HandleAvatar(handle: member.handle, size: 50)
            .background { FaceRing(member: who).fill(.white).opacity(member.speaking ? 1 : rest) }
            .padding(.vertical, 7)
            .animation(.smooth(duration: 0.2), value: member.speaking)
            .accessibilityLabel((who?.name ?? member.handle) + (member.speaking ? ", speaking" : ""))
    }
}

/// The call's words in one bar under the panes: always the same height, so nothing above it moves as people talk.
struct CallCaptionBar: View {
    let feed: CallFeed
    @Environment(AppModel.self) private var model
    static let height: CGFloat = 100

    var body: some View {
        let line = feed.room.line(me: model.me?.handle, muted: feed.muted)
        HStack(spacing: Space.m) {
            if let who = handle(line) { HandleAvatar(handle: who, size: 40).accessibilityHidden(true) }
            switch line {
            case .caption(let c)?:
                let words = Text(c.text + (c.cut ? " —" : "")).foregroundStyle(c.final ? .primary : .secondary)
                    .fixedSize(horizontal: false, vertical: true)
                ViewThatFits(in: .vertical) {
                    words
                    Text(" ").lineLimit(3, reservesSpace: true).frame(maxWidth: .infinity)      // its last three lines
                        .overlay(alignment: .bottomLeading) { words }.clipped()
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("\(name(c.handle)): \(c.text)")
            case .step(let s)?:
                VStack(alignment: .leading, spacing: Space.xs) {
                    Text(s.text).lineLimit(2)
                    HStack(spacing: Space.s) {
                        MarkLoader(height: 16).accessibilityHidden(true)
                        CallWait(since: s.at)
                    }
                }
            case .muted?:
                Label("You're muted", systemImage: "mic.slash.fill")
            case nil:
                Text(feed.path == nil ? feed.line() : "Captions show here as people talk.").foregroundStyle(.secondary).lineLimit(3)
            }
            Spacer(minLength: 0)
        }
        .font(.callout.weight(.semibold))
        .dynamicTypeSize(...DynamicTypeSize.xLarge)                 // three lines fit its height
        .padding(.horizontal, Space.l).padding(.vertical, Space.s)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        .background(Color(uiColor: .secondarySystemBackground), in: RoundedRectangle(cornerRadius: 24, style: .continuous))
        .padding(.horizontal, Space.m).padding(.vertical, Space.s)
        .frame(height: Self.height)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("call-caption-bar")
    }

    private func handle(_ line: CallRoom.Line?) -> String? {
        switch line {
        case .caption(let c)?: c.handle
        case .step(let s)?: s.handle
        case .muted?: model.me?.handle
        case nil: nil
        }
    }

    private func name(_ handle: String) -> String { TodayText.member(handle, in: model)?.name ?? handle }
}

/// The closed Duo's right edge while you're in a call: the pod, and the action view's icon under it.
struct CallStrip: View {
    let panel: UUID
    let pane: PaneSession
    let feed: CallFeed
    @Environment(TouchTiles.self) private var tiles

    /// where the pod starts when iOS doesn't say what it covers there (before 27.1): its camera, time and status ring
    static let statusClear: CGFloat = 178
    /// iOS's own strip, a safe area inset down the right edge
    static let width: CGFloat = 84

    /// The Duo by its size, closed (466×678) and open (951×669) alike, so folding it mid-call never drops the pod. Not
    /// closed on its side: that's too low for the pod.
    static func fits(_ size: CGSize) -> Bool {
        OneRailView.applies && min(size.width, size.height) >= 460 && (size.height > size.width || size.width >= 900)
    }

    var body: some View {
        GeometryReader { geo in
            let clear = OneRailView.statusClear(geo, before: Self.statusClear)
            column(clear: clear).animation(TilesView.spring, value: clear)
        }
        .frame(width: Self.width)
        .ignoresSafeArea(edges: .top)
        .background { Rectangle().fill(.bar).ignoresSafeArea() }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("call-strip")
    }

    @ViewBuilder private func column(clear: CGFloat) -> some View {
        let open = tiles.front == .pane(panel)
        VStack(spacing: Space.m) {
            SideCallPod(panel: panel, pane: pane, feed: feed, open: open)
            Button { withAnimation(TilesView.spring) { if open { tiles.putAway(panel) } else { tiles.showAction(panel) } } } label: {
                RailTile(symbol: CallActions.symbol, shown: open, fresh: !open && feed.freshAction)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Action view")
            .accessibilityValue(!open && feed.freshAction ? "New" : "")
            .accessibilityAddTraits(open ? .isSelected : [])
            .accessibilityIdentifier("call-strip-actions")
        }
        .padding(.top, clear)
        .frame(width: Self.width)
        .frame(maxHeight: .infinity, alignment: .top)
    }
}
