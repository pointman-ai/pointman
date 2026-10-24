import SwiftUI

// A call pane (docs/dev/call.md; VOICE-10; the shape in voicelab's page, 17032): each one in the call by face, lit
// while their voice plays; live captions, a sentence at a time, grey while still being heard and cut short where an
// agent was talked over; what an agent shows mid-call, drawn as any pane's blocks; and mute, raise hand and leave
// (on the Mac by keys, the `call` place). On the Mac a panel, on the iPad a tile, on the iPhone the stack's pane, full
// screen. The sound and the paths are CallFeed's (Panes/PaneCall.swift). Shared with the Mac.

extension EnvironmentValues {
    /// closes the panel or tile the pane is in (a call's Leave); none where it isn't in one
    @Entry var paneLeave: (() -> Void)? = nil
}

struct PaneCallView: View {
    let pane: PaneSession
    let feed: CallFeed
    @Environment(AppModel.self) private var model: AppModel?
    @Environment(\.paneLeave) private var closePanel
    #if os(macOS)
    @Environment(\.panelFocused) private var panelFocused
    @Environment(\.isEnabled) private var isEnabled
    @FocusState private var keys: Bool
    #endif

    private var me: String? { model?.me?.handle }
    private var live: Bool { pane.phase.takesInput && !feed.ended }

    var body: some View {
        GeometryReader { geo in
            let wide = geo.size.width >= 640 && !feed.room.shown.isEmpty
            VStack(spacing: 0) {
                CallStatus(feed: feed)
                    .padding(.horizontal, Space.l).padding(.top, Space.m)
                CallFaces(members: faces, me: me, muted: feed.muted && live, hand: feed.hand && live)
                    .padding(.vertical, Space.m)
                Divider().opacity(0.5)
                if wide {
                    HStack(alignment: .top, spacing: 0) {
                        CallCaptions(captions: feed.room.captions, me: me)
                        Divider().opacity(0.5)
                        CallShown(shown: feed.room.shown).frame(width: min(420, geo.size.width * 0.45))
                    }
                } else {
                    CallCaptions(captions: feed.room.captions, me: me)
                    if !feed.room.shown.isEmpty {
                        Divider().opacity(0.5)
                        CallShown(shown: feed.room.shown).frame(maxHeight: geo.size.height * 0.4)
                    }
                }
                if let note {
                    Text(note).font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center)
                        .frame(maxWidth: .infinity).padding(.vertical, Space.xs).padding(.horizontal, Space.l)
                        .accessibilityIdentifier("call-note")
                }
                CallControls(muted: feed.muted, hand: feed.hand, live: live, ended: !live,
                             mute: { feed.setMuted(!feed.muted) }, raise: { feed.setHand(!feed.hand) }, leave: leave)
                    .padding(Space.m)
            }
        }
        .background(.background)
        .onAppear { feed.me = me }
        #if os(macOS)
        .focusable()
        .focusEffectDisabled()
        .focused($keys)
        .task(id: panelFocused && isEnabled) {        // the keys while its panel has the focus, none after (as a trace's)
            let want = panelFocused && isEnabled
            keys = want
            guard want else { return }
            try? await Task.sleep(for: .milliseconds(120))          // a view just drawn can miss the first ask
            if !Task.isCancelled, !keys { keys = true }
        }
        .onKeyPress(phases: [.down]) { _ in
            switch Keys.shared.pressed(in: "call") {
            case .act("call.mute"): if live { feed.setMuted(!feed.muted) }
            case .act("call.hand"): if live { feed.setHand(!feed.hand) }
            case .act("call.leave"): leave()
            case .hold: return .handled
            default: return .ignored
            }
            return .handled
        }
        #endif
        .accessibilityIdentifier("call")
    }

    /// who's in it, as the call says; this person first, in case the call hasn't said yet
    private var faces: [CallRoom.Member] {
        var list = feed.room.members
        if let me, !list.contains(where: { $0.handle == me }), !feed.ended { list.insert(CallRoom.Member(handle: me, role: .person), at: 0) }
        return list
    }

    /// the line under the captions: why the sound or the path isn't there
    private var note: String? {
        if let ended = feed.room.ended { return CallRoom.words(ended, me: me) }
        if case .closed(let why) = pane.phase { return why }
        if let problem = feed.soundProblem { return problem }
        if feed.noPath { return feed.line() }
        return nil
    }

    /// Leave: its panel goes first, so the hub closes the pane on core both ways (the stream, and over HTTP should the
    /// stream be down), then the pane here: the mic stops at once either way.
    private func leave() {
        closePanel?()
        pane.close()
    }
}

/// "● Live · 6:12 · direct", ticking each second; "connecting…" until a path attaches.
struct CallStatus: View {
    let feed: CallFeed

    var body: some View {
        TimelineView(.periodic(from: .now, by: 1)) { context in
            HStack(spacing: Space.s) {
                Circle().fill(dot).frame(width: 8, height: 8)
                Text(feed.room.ended == nil ? (feed.path == nil ? "Call" : "Live") : "Ended").font(.callout.weight(.semibold))
                Text(feed.room.ended == nil ? feed.line(now: context.date) : "")
                    .font(.callout.monospacedDigit()).foregroundStyle(.secondary)
                Spacer(minLength: 0)
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("call-status")
    }

    private var dot: Color {
        if feed.room.ended != nil { return .secondary }
        return feed.path == nil ? Tone.warm : Tone.done
    }
}

/// Each one in the call by face: lit while their voice plays, a hand when it's up, a slashed mic on this person's
/// own while it's muted.
struct CallFaces: View {
    let members: [CallRoom.Member]
    let me: String?
    let muted: Bool
    let hand: Bool

    var body: some View {
        ViewThatFits(in: .horizontal) {                               // centred while they fit, else a row that scrolls
            row
            ScrollView(.horizontal, showsIndicators: false) { row }
        }
        .animation(.smooth(duration: 0.25), value: members)
        .accessibilityIdentifier("call-faces")
    }

    private var row: some View {
        let size: CGFloat = members.count > 6 ? 52 : 68
        return HStack(alignment: .top, spacing: Space.l) {
            ForEach(members) { m in
                CallFace(member: m, isMe: m.handle == me, size: size, muted: m.handle == me && muted,
                         hand: m.handle == me ? hand : m.hand)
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
    @Environment(AppModel.self) private var model: AppModel?

    var body: some View {
        VStack(spacing: Space.xs) {
            HandleAvatar(handle: member.handle, size: size)
                .padding(4)
                .overlay {
                    Circle().strokeBorder(Tone.working, lineWidth: member.speaking ? 3 : 0)
                        .shadow(color: Tone.working.opacity(member.speaking ? 0.6 : 0), radius: member.speaking ? 8 : 0)
                }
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
            Text(isMe ? "You" : name).font(.caption.weight(member.speaking ? .semibold : .regular))
                .foregroundStyle(member.speaking ? .primary : .secondary)
                .lineLimit(1)
                .frame(maxWidth: size + 24)
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(isMe ? "You" : name)\(member.speaking ? ", speaking" : "")\(hand ? ", hand up" : "")\(muted ? ", muted" : "")")
        .accessibilityIdentifier("call-face-\(member.handle)")
    }

    private var name: String { TodayText.member(member.handle, in: model)?.name ?? member.handle }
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
        let who = c.handle == me ? "You" : (TodayText.member(c.handle, in: model)?.name ?? c.handle)
        return (Text(who).fontWeight(.semibold).foregroundStyle(.primary) + Text("  ")
                + Text(c.text + (c.cut ? " —" : "")).foregroundStyle(c.final ? .primary : .secondary))
            .font(.body)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityIdentifier("call-caption-\(c.id)")
    }
}

/// What the agents showed mid-call, the newest at the bottom, each under who showed it: any pane's blocks.
struct CallShown: View {
    let shown: [CallRoom.Shown]
    @Environment(AppModel.self) private var model: AppModel?

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: Space.l) {
                    ForEach(shown) { s in
                        VStack(alignment: .leading, spacing: Space.xs) {
                            if let by = s.handle {
                                Text("\(TodayText.member(by, in: model)?.name ?? by) is showing").font(.caption.weight(.semibold))
                                    .foregroundStyle(.secondary)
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

/// Mute, raise hand and leave.
struct CallControls: View {
    let muted: Bool
    let hand: Bool
    let live: Bool
    let ended: Bool
    let mute: () -> Void
    let raise: () -> Void
    let leave: () -> Void

    var body: some View {
        HStack(spacing: Space.m) {
            control(muted ? "Unmute" : "Mute", muted ? "mic.slash.fill" : "mic.fill", on: muted, key: "call.mute", action: mute)
                .disabled(!live)
                .accessibilityIdentifier("call-mute")
            control(hand ? "Lower Hand" : "Raise Hand", hand ? "hand.raised.fill" : "hand.raised", on: hand, key: "call.hand", action: raise)
                .disabled(!live)
                .accessibilityIdentifier("call-hand")
            Button(role: .destructive, action: leave) {
                Label(ended ? "Close" : "Leave", systemImage: ended ? "xmark" : "phone.down.fill")
                    .labelStyle(.titleAndIcon)
                    .font(.callout.weight(.semibold))
                    .frame(minWidth: 72, minHeight: 34)
                    .padding(.horizontal, Space.m)
                    .foregroundStyle(.white)
                    .background(ended ? Color.secondary : Color.red, in: Capsule())
            }
            .buttonStyle(.plain)
            .help(help("Leave the call", "call.leave"))
            .accessibilityIdentifier("call-leave")
        }
        .frame(maxWidth: .infinity)
    }

    private func control(_ title: String, _ icon: String, on: Bool, key: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label(title, systemImage: icon)
                .labelStyle(.titleAndIcon)
                .font(.callout.weight(.medium))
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
        #if os(macOS)
        if let key = Keys.shared.keys(id).first?.symbol { return "\(title) (\(key))" }
        #endif
        return title
    }
}

/// A thread's Call button (VOICE-10): the agents who've posted in it, newest first, each one tap from a call. A tap runs
/// `/voice call @them` in the thread, whose answer opens the call beside it on this device (docs/dev/panes.md, "A
/// command's answer opens one"). Several, or one who hasn't posted here: the reply box gets `/voice call @`.
struct CallMenu: View {
    let agents: [String]
    let call: (String) -> Void
    let several: () -> Void
    @Environment(AppModel.self) private var model: AppModel?

    var body: some View {
        Menu {
            ForEach(agents, id: \.self) { handle in
                Button { CallAsk.arm(); call(Self.command([handle])) } label: {
                    Label("Call \(TodayText.member(handle, in: model)?.name ?? "@" + handle)", systemImage: "phone")
                }
            }
            if agents.count > 1 {
                Button { CallAsk.arm(); call(Self.command(Array(agents.prefix(3)))) } label: {
                    Label("Call " + agents.prefix(3).map { "@" + $0 }.joined(separator: ", "), systemImage: "phone.badge.plus")
                }
            }
            if !agents.isEmpty { Divider() }
            Button { several() } label: { Label(agents.isEmpty ? "Call Agents…" : "Call Others…", systemImage: "at") }
        } label: {
            Label("Call", systemImage: "phone")
        }
        .help("Call agents by voice in this thread")
        .accessibilityIdentifier("thread-call")
    }

    /// "/voice call @loupe @cairn"
    static func command(_ handles: [String]) -> String {
        (["/voice call"] + handles.map { "@" + $0 }).joined(separator: " ")
    }

    /// The agents who've posted in these, newest first, each once (at most 6), not the Mac's own.
    static func agents(in posts: [Message]) -> [String] {
        var seen: [String] = []
        for m in posts.reversed() {
            guard let a = m.author, a.isAgent, a.handle != "mac", !m.deleted, !seen.contains(a.handle) else { continue }
            seen.append(a.handle)
            if seen.count == 6 { break }
        }
        return seen
    }
}

/// A call panel this device didn't ask to open: one a layout brought back (a cold launch, a layout that arrives late),
/// or one opened on a device that shares its panes. No call, no mic, until Join (CallAsk).
struct CallNotJoinedView: View {
    let join: () -> Void
    let close: (() -> Void)?

    var body: some View {
        ContentUnavailableView {
            Label("Not in this call here", systemImage: "phone.down")
        } description: {
            Text("A call opens only when you start or join it on this device.")
        } actions: {
            Button("Join") { join() }.buttonStyle(.borderedProminent).accessibilityIdentifier("call-join")
            if let close { Button("Close") { close() }.accessibilityIdentifier("call-close") }
        }
        .accessibilityIdentifier("call-not-joined")
    }
}
