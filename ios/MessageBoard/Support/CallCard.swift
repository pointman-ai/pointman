import SwiftUI

// A call in the channel and while you browse (VOICE-16; docs/dev/calls.md, "The apps"; huddle's brief, 21420 [21490]):
// - the call's card, the post with `call` set that is the call's own (Call.post): live, its faces with a speaking ring,
//   how long, and Join or Open; ended, how long it was, who was in and why it ended. Core puts the transcript on the same
//   post, a folded list block that PostComponentsView draws under the card. A post shown in the call (ShowInCall, also
//   with `call` set) says so above its blocks;
// - the call bar, while you're in a call: the iPhone's tab bar accessory (the terminal's while there's no call), the
//   foot of the iPad's and the Mac's sidebar. Its faces light as each speaks, yours too; mute, hand, leave, and a tap
//   anywhere else opens the call.
// What they draw comes from CallStore through CallPlace (CallStart.swift), kept current by its `call.*` events.
// Shared with the Mac.

// MARK: - faces

/// One in a call, small: their face, a ring while they're heard, and muted or a raised hand.
struct CallFaceDot: View {
    let handle: String
    var size: CGFloat = 26
    var speaking = false
    var muted = false
    var hand = false
    /// asked in, not in yet (a starting call's agents)
    var waiting = false
    /// finishing a run before it joins (VOICE-40): a small clock on its face
    var busy = false
    /// a tap opens their profile (MB-660): not where the whole row is one button (the call bar and pill open the call)
    var opens = false

    var body: some View {
        if opens {
            RefLink(Ref.member(handle)) { face }.help("Open @\(handle)")
        } else {
            face
        }
    }

    private var face: some View {
        HandleAvatar(handle: handle, size: size)
            .opacity(waiting ? 0.45 : 1)
            .overlay {
                Circle().strokeBorder(Tone.working, lineWidth: speaking ? 2.5 : 0)
                    .shadow(color: Tone.working.opacity(speaking ? 0.6 : 0), radius: speaking ? 5 : 0)
                    .padding(-3)
            }
            .overlay(alignment: .bottomTrailing) {
                if hand {
                    badge("hand.raised.fill", Tone.warm)
                } else if muted {
                    badge("mic.slash.fill", .secondary)
                } else if busy {
                    badge("clock.fill", .secondary)
                }
            }
            .animation(.smooth(duration: 0.2), value: speaking)
            .padding(3)
            .accessibilityElement()
            .accessibilityLabel("@\(handle)\(speaking ? ", speaking" : "")\(hand ? ", hand up" : "")\(muted ? ", muted" : "")\(busy ? ", busy" : waiting ? ", joining" : "")")
    }

    private func badge(_ symbol: String, _ tint: Color) -> some View {
        Image(systemName: symbol).font(.system(size: size * 0.32, weight: .bold)).foregroundStyle(tint)
            .padding(2).background(.background, in: Circle())
            .offset(x: 3, y: 3)
    }
}

/// A call's faces in a row, overlapping a little: at most `most`, then "+3".
struct CallFaceRow: View {
    let faces: [CallLook.Member]
    var waiting: [String] = []
    /// of those, the ones finishing a run (VOICE-40): with a clock
    var busy: Set<String> = []
    var speaking: Set<String> = []
    var size: CGFloat = 26
    var most = 6
    /// each face opens its profile, and "+3" lists the rest to open (MB-660)
    var opens = false
    @Environment(\.openURL) private var openURL
    @Environment(AppModel.self) private var model: AppModel?

    var body: some View {
        let all = faces.map { ($0, false) } + waiting.filter { h in !faces.contains { $0.handle == h } }.map { (CallLook.Member(handle: $0, agent: true), true) }
        HStack(spacing: -size * 0.22) {
            ForEach(all.prefix(most), id: \.0.handle) { pair in
                CallFaceDot(handle: pair.0.handle, size: size, speaking: speaking.contains(pair.0.handle), muted: pair.0.muted,
                            hand: pair.0.hand, waiting: pair.1, busy: pair.1 && busy.contains(pair.0.handle), opens: opens)
            }
            if all.count > most {
                let more = Text("+\(all.count - most)").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                if opens {
                    Menu {
                        ForEach(all.dropFirst(most).map(\.0.handle), id: \.self) { h in
                            Button { openURL(Ref.member(h)) } label: {
                                Label("Open \(CallWords.name(h, model: model))", systemImage: "person.crop.circle")
                            }
                        }
                    } label: { more }
                    .menuStyle(.button).buttonStyle(.plain).menuIndicator(.hidden).fixedSize().clickable()
                    .padding(.leading, size * 0.3)
                } else {
                    more.padding(.leading, size * 0.3)
                }
            }
        }
    }
}

/// The words for a call: "loupe is speaking", "James, loupe and cairn", "ended by James".
enum CallWords {
    /// "@loupe" as the board names them: their name, "You" for you
    @MainActor static func name(_ handle: String, model: AppModel?) -> String {
        if handle == model?.me?.handle { return "You" }
        return TodayText.member(handle, in: model)?.name ?? "@" + handle
    }

    /// "James, loupe and cairn"
    @MainActor static func names(_ handles: [String], model: AppModel?) -> String {
        let names = handles.map { name($0, model: model) }
        guard names.count > 1 else { return names.first ?? "" }
        return names.dropLast().joined(separator: ", ") + " and " + names[names.count - 1]
    }

    /// who's talking now, else how many are in
    @MainActor static func speaking(_ call: CallLook, _ speaking: Set<String>, model: AppModel?) -> String {
        let talking = call.members.map(\.handle).filter { speaking.contains($0) }
        if let first = talking.first {
            return talking.count == 1 ? "\(name(first, model: model)) \(first == model?.me?.handle ? "are" : "is") speaking" : "\(names(talking, model: model)) are speaking"
        }
        return call.members.count == 1 ? "1 in the call" : "\(call.members.count) in the call"
    }

    /// an agent's call with nobody in it yet: "Loupe is waiting for someone to join, up to 10 min"
    @MainActor static func waiting(_ call: CallLook, model: AppModel?) -> String {
        let who = call.startedBy.map { name($0, model: model) } ?? "The agent"
        return "\(who) is waiting for someone to join, up to 10 min"
    }

    /// a busy agent under its face and in the invite picker (VOICE-40): "Busy: finishing a run in #pm-voice"; once Force
    /// Invite went, "Stopping its run to join"; its run just ended, "Joining"
    static func busy(_ b: CallLook.Busy) -> String {
        if b.ending { return "Joining" }
        if b.stopping { return "Stopping its run to join" }
        return "Busy: finishing a run" + (b.place.map { " in \($0)" } ?? "")
    }

    /// The same, the run's channel a link (MB-656): its place, else "a run".
    static func busyLinked(_ b: CallLook.Busy) -> AttributedString {
        let words = busy(b)
        guard let channel = b.channel, !b.ending else { return AttributedString(words) }
        return RefLinks.linked(words, [(b.place ?? "a run", Ref.channel(channel))])
    }

    /// the call bar's (VOICE-40): "Loupe finishing a run", "Loupe and Cairn finishing runs"; nil with nobody busy
    @MainActor static func busy(_ call: CallLook, model: AppModel?) -> String? {
        let finishing = call.busy.filter { !$0.ending }.map(\.handle)
        guard !finishing.isEmpty else { return nil }
        return "\(names(finishing, model: model)) finishing \(finishing.count == 1 ? "a run" : "runs")"
    }

    /// The bar's one line: who's talking; else who's busy; else how many are in.
    @MainActor static func line(_ call: CallLook, _ speaking: Set<String>, model: AppModel?) -> String {
        if call.members.contains(where: { speaking.contains($0.handle) }) { return Self.speaking(call, speaking, model: model) }
        return busy(call, model: model) ?? Self.speaking(call, speaking, model: model)
    }

    /// A line of these words with each person in it a link to their profile (MB-660); you stay words.
    @MainActor static func linked(_ line: String, _ handles: [String], model: AppModel?) -> AttributedString {
        PeopleLinks.linked(line, handles.map { (name($0, model: model), $0 == model?.me?.handle ? nil : $0) })
    }

    /// a live call's shares, said without a picture (loupe, 22556 [22705]): "Sharing: James's screen", "Sharing: your
    /// camera and Loupe's video"; an ended card's spans are core's own
    @MainActor static func sharing(_ call: CallLook, model: AppModel?) -> String {
        let each = call.sharing.map { s -> String in
            let what = switch s.kind { case "camera": "camera"; case "screen": "screen"; default: "video" }
            return s.handle == model?.me?.handle ? "your \(what)" : "\(name(s.handle, model: model))'s \(what)"
        }
        guard let last = each.last else { return "" }
        return "Sharing: " + (each.count == 1 ? last : each.dropLast().joined(separator: ", ") + " and " + last)
    }

    /// why it ended, as the card says it: its machine by name, so a call that died with it says which (VOICE-48:
    /// James's calls while mac-m4 slept said only "its machine stopped")
    @MainActor static func ended(_ call: CallLook, model: AppModel?) -> String {
        let machine = call.machine ?? "its machine"
        return switch call.endReason {
        case "ended": call.endedBy.map { $0 == model?.me?.handle ? "ended by you" : "ended by \(name($0, model: model))" } ?? "ended"
        case "empty": call.personJoined ? "everyone left" : "nobody joined"     // an agent's call nobody came to (VOICE-25)
        case "error": call.joined.isEmpty ? "couldn't start on \(machine)" : "stopped: \(machine) couldn't keep it"
        case "shutdown": "\(machine) went offline"
        default: "ended"
        }
    }
}

// MARK: - the card

/// A post with `call` set: the call's own card, or something shown in the call.
struct CallCard: View {
    @Environment(AppModel.self) private var model
    let message: Message
    let call: String

    var body: some View {
        Group {
            if let look = model.callPlace?.call(call) {
                if look.post == message.id { card(look) } else { shown }
            }
        }
        .task(id: call) { await model.callPlace?.load(call) }
    }

    /// a post shown in the call: says so, over its blocks
    private var shown: some View {
        RefLink(Ref.call(call)) {                     // the call: its view where you're in it, else its card (MB-660)
            Label("Shown in the call", systemImage: "phone").font(.caption).foregroundStyle(.secondary)
        }
        .help("Open the call")
        .accessibilityIdentifier("call-shown")
    }

    private func card(_ look: CallLook) -> some View {
        let calls = model.callPlace
        let mine = calls?.mine?.id == look.id
        return VStack(alignment: .leading, spacing: Space.s) {
            TimelineView(.periodic(from: .now, by: 1)) { context in
                HStack(spacing: Space.s) {
                    switch look.phase {
                    case .live:
                        Text("LIVE").font(.caption2.weight(.heavy)).foregroundStyle(Tone.ink)
                            .padding(.horizontal, 5).padding(.vertical, 2)
                            .background(Tone.done, in: RoundedRectangle(cornerRadius: Radius.chip))
                        Text("Call").font(.subheadline.weight(.semibold))
                        Text(look.length(now: context.date)).font(.subheadline.monospacedDigit()).foregroundStyle(.secondary)
                    case .starting:
                        Image(systemName: "phone").foregroundStyle(.secondary)
                        Text("Starting…").font(.subheadline.weight(.semibold))
                    case .ended:
                        Image(systemName: "phone").foregroundStyle(.secondary)
                        Text("Call ended").font(.subheadline.weight(.semibold))
                        Text(CallWords.linked("· \(look.spoken()) · \(CallWords.ended(look, model: model))", [look.endedBy].compactMap { $0 },
                                              model: model))
                            .font(.subheadline).foregroundStyle(.secondary)
                    }
                    if look.phase != .ended, let machine = look.machine {   // its machine, with its state (MB-660)
                        Text("on").font(.caption).foregroundStyle(.secondary)
                        RefChip(model.look(machine: machine), url: Ref.machine(machine), small: true)
                    }
                }
                .lineLimit(1)
            }
            if look.phase == .ended {
                if !look.joined.isEmpty {
                    HStack(spacing: Space.s) {
                        CallFaceRow(faces: look.joined.map { CallLook.Member(handle: $0) }, size: 22, opens: true)
                        Text(CallWords.linked("\(CallWords.names(look.joined, model: model)) \(look.joined.count == 1 && look.joined[0] != model.me?.handle ? "was" : "were") in",
                                              look.joined, model: model))
                            .font(.caption).foregroundStyle(.secondary).lineLimit(2)
                    }
                }
            } else {
                HStack(spacing: Space.s) {
                    CallFaceRow(faces: look.members, waiting: look.asked, busy: Set(look.busy.map(\.handle)),
                                speaking: mine ? calls?.speaking ?? [] : [], opens: true)
                    if look.waiting {                                   // an agent's call, no person in it yet (VOICE-25)
                        Text(CallWords.linked(CallWords.waiting(look, model: model), [look.startedBy].compactMap { $0 }, model: model))
                            .font(.caption).foregroundStyle(.secondary).lineLimit(2)
                            .accessibilityIdentifier("call-card-waiting")
                    } else if !look.members.isEmpty {
                        Text(CallWords.linked(CallWords.speaking(look, mine ? calls?.speaking ?? [] : [], model: model),
                                              look.members.map(\.handle), model: model))
                            .font(.caption).foregroundStyle(.secondary).lineLimit(1)
                    }
                }
                if look.phase == .live, !look.sharing.isEmpty {
                    Label(CallWords.sharing(look, model: model), systemImage: "rectangle.inset.filled.on.rectangle")
                        .font(.caption).foregroundStyle(.secondary).lineLimit(2)
                        .accessibilityIdentifier("call-card-sharing")
                }
                if mine {
                    Button { calls?.open() } label: { Label("Open", systemImage: "arrow.up.left.and.arrow.down.right") }
                        .help(help("Open the call", "go.call"))
                        .accessibilityIdentifier("call-card-open")
                } else if look.phase == .live {
                    Button { CallToggle.join(look.id, model: model) } label: { Label("Join", systemImage: "phone.fill") }
                        .buttonStyle(.borderedProminent).tint(Tone.done)    // a live call's Join, green (loupe, 21420 [21512])
                        .help(help("Join the call", "thread.start_call"))
                        .accessibilityIdentifier("call-card-join")
                }
            }
        }
        .padding(Space.m)
        .frame(maxWidth: 420, alignment: .leading)
        .background(Tone.done.opacity(look.isLive ? Fill.card : 0), in: RoundedRectangle(cornerRadius: Radius.card))
        .background(Color.secondary.opacity(look.isLive ? 0 : Fill.card), in: RoundedRectangle(cornerRadius: Radius.card))
        .overlay(RoundedRectangle(cornerRadius: Radius.card).strokeBorder((look.isLive ? Tone.done : .secondary).opacity(Fill.edge)))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(look.isLive ? "call-card-live" : "call-card-ended")
    }

    private func help(_ words: String, _ id: String) -> String {
        #if os(macOS)
        if let key = Keys.shared.keys(id).first?.symbol { return "\(words) (\(key))" }
        #endif
        return words
    }
}

// MARK: - the call bar

/// The call you're in, as you browse: the iPhone's tab bar accessory, the foot of the iPad's and the Mac's sidebar, and
/// a pill in the Mac's toolbar while ⌘B hides the sidebar.
struct CallBar: View {
    enum Place { case sidebar, accessory, pill }

    @Environment(AppModel.self) private var model
    let place: Place

    /// there's a call to show
    @MainActor static func showing(_ model: AppModel) -> Bool { model.callPlace?.mine != nil }

    var body: some View {
        if let calls = model.callPlace, let call = calls.mine {
            switch place {
            case .sidebar: sidebar(call, calls)
            case .accessory: accessory(call, calls)
            case .pill: pill(call, calls)
            }
        }
    }

    /// "v1 · #pm-voice"
    private func title(_ call: CallLook) -> String {
        guard let place = model.knownChannel(call.channel) else { return "Call" }
        let oldChannel = model.oldChannels.first { $0.id == place.oldChannel }.flatMap(\.name)
        return oldChannel.map { "\(place.title) · #\($0)" } ?? place.title
    }

    private func sidebar(_ call: CallLook, _ calls: any CallPlace) -> some View {
        VStack(alignment: .leading, spacing: Space.s) {
            Button { calls.open() } label: {
                VStack(alignment: .leading, spacing: Space.s) {
                    TimelineView(.periodic(from: .now, by: 1)) { context in
                        HStack(spacing: Space.s) {
                            LiveDot(live: call.phase == .live)
                            Text(title(call)).font(.subheadline.weight(.semibold)).lineLimit(1)
                            Spacer(minLength: Space.xs)
                            Text(call.length(now: context.date)).font(.mono(.caption)).foregroundStyle(.secondary)
                        }
                    }
                    Text(call.phase == .starting ? "Starting…" : CallWords.speaking(call, calls.speaking, model: model))
                        .font(.caption).foregroundStyle(.secondary).lineLimit(1)
                    if let busy = CallWords.busy(call, model: model) {         // who's finishing a run first (VOICE-40)
                        Label(busy, systemImage: "clock").font(.caption).foregroundStyle(.secondary).lineLimit(1)
                            .accessibilityIdentifier("call-bar-busy")
                    }
                    CallFaceRow(faces: call.members, waiting: call.asked, busy: Set(call.busy.map(\.handle)), speaking: calls.speaking,
                                size: 24, most: 5)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(help("Open the call", "go.call"))
            .accessibilityIdentifier("call-bar-open")
            // what you share, while you do (call-video.md, "Privacy"): its tap stops it
            CallSharingPill(shares: model.calls.myShares, stop: { model.calls.stopAllShares() })
            controls(calls, large: true)
        }
        .padding(Space.m)
        .background(Tone.done.opacity(Fill.card), in: RoundedRectangle(cornerRadius: Radius.card))
        .overlay(RoundedRectangle(cornerRadius: Radius.card).strokeBorder(Tone.done.opacity(Fill.edge)))
        .padding(Space.s)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("call-bar")
    }

    private func accessory(_ call: CallLook, _ calls: any CallPlace) -> some View {
        HStack(spacing: Space.s) {
            Button { calls.open() } label: {
                HStack(spacing: Space.s) {
                    CallFaceRow(faces: call.members, speaking: calls.speaking, size: 22, most: 3)
                    VStack(alignment: .leading, spacing: 0) {
                        Text(title(call)).font(.subheadline.weight(.semibold)).lineLimit(1)
                        if model.calls.myShares.isEmpty {
                            TimelineView(.periodic(from: .now, by: 1)) { context in
                                // only the parts it has: a call not started yet has no length, so no "· " before who's in it
                                // who's talking, else who's finishing a run (VOICE-40), else how many are in
                                Text([call.length(now: context.date), CallWords.line(call, calls.speaking, model: model)]
                                    .filter { !$0.isEmpty }.joined(separator: " · "))
                                    .font(.caption.monospacedDigit()).foregroundStyle(.secondary).lineLimit(1)
                            }
                        } else {                                       // what you share, while you do (call-video.md, "Privacy")
                            Label { Text(CallSharingPill.words(model.calls.myShares)) } icon: { Circle().fill(Color.red).frame(width: 6, height: 6) }
                                .font(.caption.weight(.semibold)).foregroundStyle(Color.red).lineLimit(1)
                                .accessibilityIdentifier("call-sharing")
                        }
                    }
                    Spacer(minLength: Space.xs)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityHint("Opens the call")
            .accessibilityIdentifier("call-bar-open")
            controls(calls, large: false)
        }
        .padding(.horizontal, Space.m)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("call-bar")
    }

    /// the Mac's toolbar, with the sidebar hidden: its faces and time (a click opens it), then leave
    private func pill(_ call: CallLook, _ calls: any CallPlace) -> some View {
        HStack(spacing: Space.xs) {
            Button { calls.open() } label: {
                HStack(spacing: Space.xs) {
                    CallFaceRow(faces: call.members, speaking: calls.speaking, size: 18, most: 3)
                    TimelineView(.periodic(from: .now, by: 1)) { context in
                        Text(call.length(now: context.date)).font(.callout.monospacedDigit())
                    }
                }
            }
            .help(help("Open the call", "go.call"))
            .accessibilityIdentifier("call-bar-open")
            if !model.calls.myShares.isEmpty {                 // sharing: a red dot that stops it, its words on hover
                Button { model.calls.stopAllShares() } label: {
                    Image(systemName: "rectangle.inset.filled.on.rectangle").foregroundStyle(Color.red)
                }
                .help("\(CallSharingPill.words(model.calls.myShares)): click to stop")
                .accessibilityLabel(CallSharingPill.words(model.calls.myShares))
                .accessibilityIdentifier("call-sharing")
            }
            Button { Task { await calls.leave() } } label: { Image(systemName: "phone.down.fill") }
                .foregroundStyle(Tone.needsYou)
                .help(help("Leave the call", "thread.start_call"))
                .accessibilityLabel("Leave")
                .accessibilityIdentifier("call-bar-leave")
        }
        .accessibilityIdentifier("call-bar")
    }

    /// mute, hand and leave; the sidebar's in a row of four with Open. On the iPhone and iPad, the camera first: Share
    /// Camera, and Stop Sharing (red) while it's shared (VOICE-36)
    private func controls(_ calls: any CallPlace, large: Bool) -> some View {
        HStack(spacing: Space.s) {
            #if os(iOS)
            if calls.mine?.phase == .live { camera(wide: large) }
            #endif
            control(calls.muted ? "Unmute" : "Mute", calls.muted ? "mic.slash.fill" : "mic.fill", on: calls.muted, wide: large, id: "call-bar-mute") {
                Task { await calls.mute(!calls.muted) }
            }
            if large {
                control(calls.handUp ? "Lower Hand" : "Raise Hand", "hand.raised.fill", on: calls.handUp, wide: true, id: "call-bar-hand") {
                    Task { await calls.hand(!calls.handUp) }
                }
            }
            Button(role: .destructive) { Task { await calls.leave() } } label: {
                #if os(macOS)
                // red always, as the iPhone's and the pill's: a prominent button on the Mac goes grey by day in a window
                // that isn't key (loupe, 21420 [21679])
                Image(systemName: "phone.down.fill").foregroundStyle(Tone.alertInk)
                    .frame(maxWidth: large ? .infinity : nil).padding(.vertical, 5).padding(.horizontal, Space.s)
                    .background(Tone.needsYou, in: RoundedRectangle(cornerRadius: Radius.control))
                    .contentShape(Rectangle())
                #else
                Image(systemName: "phone.down.fill").frame(maxWidth: large ? .infinity : nil)
                #endif
            }
            #if os(macOS)
            .buttonStyle(.plain)
            #else
            .buttonStyle(.borderedProminent).tint(Tone.needsYou)
            #endif
            .help(help("Leave the call", "thread.start_call"))
            .accessibilityLabel("Leave")
            .accessibilityIdentifier("call-bar-leave")
        }
        .controlSize(large ? .regular : .small)
    }

    #if os(iOS)
    /// Share Camera, or Stop Sharing while your camera's shared: red then, as the pill is
    private func camera(wide: Bool) -> some View {
        let on = CallCameraShare.sharing(model)
        let title = on ? "Stop Sharing" : "Share Camera"
        return Button { CallCameraShare.toggle(model) } label: {
            Image(systemName: on ? "video.slash.fill" : "video.fill").frame(maxWidth: wide ? .infinity : nil)
        }
        .buttonStyle(.bordered)
        .tint(on ? Color.red : nil)
        .help(title)
        .accessibilityLabel(title)
        .accessibilityIdentifier(on ? "call-bar-stop-sharing" : "call-bar-camera")
    }
    #endif

    /// one of the bar's buttons: in a row of equal ones at the sidebar's foot (`wide`), its own size in the accessory
    private func control(_ title: String, _ symbol: String, on: Bool, wide: Bool, id: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol).frame(maxWidth: wide ? .infinity : nil)
        }
        .buttonStyle(.bordered)
        .tint(on ? Tone.warm : nil)
        .help(title)
        .accessibilityLabel(title)
        .accessibilityAddTraits(on ? .isSelected : [])
        .accessibilityIdentifier(id)
    }

    private func help(_ words: String, _ id: String) -> String {
        #if os(macOS)
        if let key = Keys.shared.keys(id).first?.symbol { return "\(words) (\(key))" }
        #endif
        return words
    }
}

/// One of a post's `lines` list, said in full and wrapped: its face, "Loupe: words" with the speaker's name bold, and
/// the time. A call's transcript on its card is one, as core adds it at the end (calls.md, "The transcript").
struct PostLine: View {
    let face: Member?
    let title: String
    let at: Date?

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Space.s) {
            Group {
                if let face {                                // who said it opens their profile (MB-660)
                    RefLink(Ref.member(face.handle)) { Avatar(member: face, size: 20) }
                } else {
                    Avatar(member: face, size: 20)
                }
            }
            .alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] + 4 }
            words.font(.subheadline).fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: Space.s)
            if let at {
                Text(at.formatted(date: .omitted, time: .shortened))
                    .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
            }
        }
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }

    /// "**Loupe:** Kokoro, by a long way." where the line starts with a name and a colon
    private var words: Text {
        guard let colon = title.range(of: ": "), title.distance(from: title.startIndex, to: colon.lowerBound) <= 40 else {
            return Text(title)
        }
        let who = String(title[..<colon.upperBound])
        return Text(face.map { RefLinks.linked(who, [(String(who.dropLast(2)), Ref.member($0.handle))]) } ?? AttributedString(who))
            .fontWeight(.semibold) + Text(title[colon.upperBound...])
    }
}

extension View {
    /// The call bar at the foot of a sidebar (the iPad's, the Mac's), while you're in a call.
    func callBarFoot() -> some View {
        safeAreaInset(edge: .bottom, spacing: 0) { CallBar(place: .sidebar) }
    }
}
