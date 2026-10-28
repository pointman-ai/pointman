import SwiftUI

// Into a call with no command (VOICE-16; docs/dev/calls.md, "The apps"; huddle's brief, #pm-voice 21420 [21490]):
// - the Call button in every thread's header (the iPhone's and iPad's toolbar, the Mac thread's title bar), labelled, as
//   Slack's huddle button is (James didn't find the icon alone, 21260 [21397]). While the thread has a live call it says
//   Join; while you're in the thread's call it shows how long, and a tap opens the call;
// - Start a Call… on a thread row's menu (ThreadMenu), the iPhone's ⋯ menu and the Mac's Thread menu, with ⇧⌘H: one
//   toggle, as Slack's ⌘⇧H, that leaves the call you're in, else joins the thread's, else asks who to bring in;
// - who to bring in: the agents, the thread's own first, its newest ticked. On the Mac a popover under the button, by
//   keyboard (j k, space, ↩ starts, ⌥↩ starts it with just you, Esc); on the iPhone and iPad a sheet. Start goes
//   through CallStore (Support/Calls.swift), which opens the call on this device.
// The call's card in the thread and the call bar are CallCard.swift's. Shared with the Mac.

/// A call as the button, the card and the bar draw it: CallStore's CallState, in the apps' terms (handles, numbers).
struct CallLook: Hashable, Identifiable {
    enum Phase: Hashable { case starting, live, ended }

    /// One in it now, as its node reports them.
    struct Member: Hashable {
        let handle: String
        var agent = false
        var muted = false
        var hand = false
    }

    /// `call_N`
    let id: String
    let thread: Int
    var phase: Phase
    var machine: String?
    var startedAt: Date?
    var endedAt: Date?
    /// why it ended: ended, empty, error or shutdown (Call.EndReason's words); nil while it's on
    var endReason: String?
    /// who ended it for everyone (a handle), with `ended`
    var endedBy: String?
    /// who's in it now: empty once it has ended
    var members: [Member] = []
    /// everyone who was ever in it, in the order they first joined (handles): what an ended card shows
    var joined: [String] = []
    /// the agents asked in, whether or not they've joined yet (handles)
    var agents: [String] = []
    /// its card, a post in its thread
    var post: Int?
    /// who started it (a handle), and whether that's an agent (VOICE-25): an agent's call waits up to 10 minutes for a
    /// person, on its card and Needs you
    var startedBy: String? = nil
    var startedByAgent = false
    /// a person was ever in it: an agent's call nobody joined ends EMPTY with none
    var personJoined = true
    /// what's shared in it now (call-video.md, VOICE-36): whose (a handle) and what, for the live card's one line
    var sharing: [Shared] = []
    /// the agents asked in that are finishing a run, not in it yet (VOICE-40): busy, each with Force Invite
    var busy: [Busy] = []

    /// An agent asked in that's finishing a run (CallState.Wait), as the faces and the bar say it.
    struct Busy: Hashable, Identifiable {
        let handle: String
        /// `mem_N`: what Force Invite sends
        let member: String
        /// the run's thread, and where it is: "#pm-voice", "a DM"; nil while the app doesn't know
        var thread: Int?
        var place: String?
        /// its run has just ended: it's joining, with nothing left to stop
        var ending = false
        /// Force Invite went from here: its run is stopping
        var stopping = false

        var id: String { handle }
        /// Force Invite has something to stop
        var forceable: Bool { !ending && !stopping }
    }

    struct Shared: Hashable {
        let handle: String
        /// camera, screen or pane
        let kind: String
        let title: String
    }

    var isLive: Bool { phase != .ended }

    /// an agent's call with no person in it yet: it waits for one (VOICE-25), then ends
    var waiting: Bool { isLive && startedByAgent && !members.contains { !$0.agent } }

    /// the agents asked in and not in yet, each once: an agent that started it among them (its seat joins once its turn
    /// ends)
    var asked: [String] {
        var all = agents
        if startedByAgent, let startedBy, !all.contains(startedBy) { all.insert(startedBy, at: 0) }
        return all.filter { h in !members.contains { $0.handle == h } }
    }

    /// How long it was, or has been: "6:12", "1:02:40".
    func length(now: Date = Date()) -> String {
        guard let startedAt else { return "" }
        let s = max(0, Int((endedAt ?? now).timeIntervalSince(startedAt)))
        return s >= 3600 ? String(format: "%d:%02d:%02d", s / 3600, s / 60 % 60, s % 60) : String(format: "%d:%02d", s / 60, s % 60)
    }

    /// How long it was, in words, for an ended call's card: "14 min", "1 h 2 min", "40 s" ("14:02" read as a time of day).
    func spoken() -> String {
        guard let startedAt else { return "" }
        let s = max(0, Int((endedAt ?? Date()).timeIntervalSince(startedAt)))
        if s < 60 { return "\(s) s" }
        let m = (s + 30) / 60
        return m < 60 ? "\(m) min" : (m % 60 == 0 ? "\(m / 60) h" : "\(m / 60) h \(m % 60) min")
    }
}

/// What the button, the card and the bar ask of the calls this device knows: CallStore (callview's, Support/Calls.swift),
/// or a stand-in in tests and renders (CallPlaces.standIn).
@MainActor
protocol CallPlace: AnyObject {
    /// the thread's call while it's starting or live
    func live(thread: Int) -> CallLook?
    /// the call this device is in
    var mine: CallLook? { get }
    /// any call this device knows, live or ended, by its id; `load` asks core for one it doesn't
    func call(_ id: String) -> CallLook?
    func load(_ id: String) async
    /// asks core for the thread's live call, for a thread opened after it started
    func refresh(thread: Int) async
    /// who's talking now in mine (handles)
    var speaking: Set<String> { get }
    /// your mute and hand in mine
    var muted: Bool { get }
    var handUp: Bool { get }
    /// StartCall with these agents (member numbers), then the call opens here
    func start(thread: Int, agents: [Int]) async throws
    /// JoinCall, then the call opens here
    func join(_ call: String) async throws
    /// the call view forward
    func open()
    func leave() async
    func mute(_ on: Bool) async
    func hand(_ up: Bool) async
}

@MainActor
enum CallPlaces {
    /// the calls the views draw in a test or a render, in place of the app's
    static var standIn: (any CallPlace)?
}

extension AppModel {
    /// The calls this device knows (CallStore), or a test's stand-in.
    var callPlace: (any CallPlace)? { CallPlaces.standIn ?? CallStoreLooks(store: calls, model: self) }

    /// a member's handle from their `mem_N`, or the id where the board doesn't know them
    func handle(ofMember id: String) -> String {
        members.first { "mem_\($0.id)" == id }?.handle ?? id
    }

    /// A call's busy agents (VOICE-40), as the faces and the bar say them: each run's thread where it is, by the call's
    /// Linked else the channels this app knows; `forced` the ones Force Invite went for from here.
    func busy(_ c: CallState, forced: Set<String> = []) -> [CallLook.Busy] {
        c.busy.map { w in
            CallLook.Busy(handle: handle(ofMember: w.agent), member: w.agent, thread: w.thread, place: place(of: w),
                          ending: w.run == nil, stopping: forced.contains(w.agent))
        }
    }

    /// "#pm-voice", "a DM": where a busy agent's run is
    private func place(of w: CallState.Wait) -> String? {
        guard let thread = w.thread else { return nil }
        let channel = channels.first { $0.id == (w.channel ?? knownThread(thread)?.channel) }
        if w.dm || channel?.isDM == true { return "a DM" }
        return (w.channelName ?? channel?.name).flatMap { $0.isEmpty ? nil : "#" + $0 }
    }
}

/// CallStore through CallPlace: its CallStates with handles in place of `mem_N`, and its calls as the views make them.
/// Made at each use; what it reads of the store is observed as the store's own.
@MainActor
final class CallStoreLooks: CallPlace {
    let store: CallStore
    let model: AppModel

    init(store: CallStore, model: AppModel) {
        self.store = store
        self.model = model
    }

    func look(_ c: CallState?) -> CallLook? {
        guard let c else { return nil }
        let phase: CallLook.Phase = switch c.state {
        case .starting: .starting
        case .live: .live
        case .ended: .ended
        }
        // a member the board doesn't know counts as a person: never say "nobody joined" of someone who did
        let agent = { (id: String) in self.model.members.first { "mem_\($0.id)" == id }?.isAgent ?? false }
        return CallLook(id: c.id, thread: c.thread, phase: phase, machine: c.machine, startedAt: c.startedAt, endedAt: c.endedAt,
                        endReason: c.endReason?.rawValue, endedBy: c.endedBy.map(model.handle(ofMember:)),
                        members: c.members.map { .init(handle: model.handle(ofMember: $0.member), agent: $0.agent, muted: $0.muted, hand: $0.hand) },
                        joined: c.joined.map(model.handle(ofMember:)), agents: c.agents.map(model.handle(ofMember:)), post: c.post,
                        startedBy: c.startedBy.map(model.handle(ofMember:)), startedByAgent: c.startedBy.map(agent) ?? false,
                        personJoined: c.joined.contains { !agent($0) },
                        sharing: c.live ? (c.shares ?? []).filter(\.live).map {
                            .init(handle: model.handle(ofMember: $0.member), kind: $0.kind.rawValue, title: $0.title)
                        } : [], busy: model.busy(c, forced: store.mine?.id == c.id ? store.forced : []))
    }

    func live(thread: Int) -> CallLook? { look(store.live(thread: thread)) }
    var mine: CallLook? { look(store.mine) }
    func call(_ id: String) -> CallLook? { look(store.call(id)) }
    func load(_ id: String) async { _ = await store.load(id) }
    func refresh(thread: Int) async { await store.refresh(thread: thread) }
    var speaking: Set<String> { store.speaking }
    var muted: Bool { store.myMember?.muted ?? false }
    var handUp: Bool { store.myMember?.hand ?? false }
    func start(thread: Int, agents: [Int]) async throws { _ = try await store.start(thread: thread, agents: agents.map { "mem_\($0)" }) }
    func join(_ call: String) async throws { _ = try await store.join(call) }
    func open() { store.open() }
    func leave() async { await store.leave() }
    func mute(_ on: Bool) async { await store.mute(on) }
    func hand(_ up: Bool) async { await store.hand(up) }
}

// MARK: - who to bring in

/// The agents a call can bring in: the thread's own first (who posted in it, newest first), then the others by name.
/// Not the Mac's own (@mac), robots, or one agent's sessions apart from the thread's.
enum CallStartList {
    struct Row: Hashable, Identifiable {
        let member: Member
        /// it posted in this thread: when, last
        var here: Date?
        var id: Int { member.id }
    }

    /// StartCall takes at most this many agents (calls_service.proto)
    static let most = 8
    /// the thread's newest agents ticked as the picker opens: the old Call menu's "Call @a, @b, @c" (VOICE-10)
    static let ticked = 3

    static func rows(posts: [Message], members: [Member]) -> [Row] {
        var here: [Row] = []
        for m in posts.reversed() {
            guard let a = m.author, a.isAgent, a.handle != "mac", !m.deleted, !here.contains(where: { $0.member.id == a.id }) else { continue }
            here.append(Row(member: members.first { $0.id == a.id } ?? a, here: m.date))
        }
        let others = members
            .filter { $0.isAgent && !$0.isSession && $0.handle != "mac" && !here.map(\.member.id).contains($0.id) }
            .sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
            .map { Row(member: $0) }
        return here + others
    }

    /// "@loupe · mac-m4": an agent on any machine comes into a call (VOICE-23), so each row says where it runs
    static func subtitle(_ m: Member) -> String {
        (["@" + m.handle] + [m.machine ?? m.session?.machine].compactMap { $0 }).joined(separator: " · ")
    }

    /// The ones ticked as it opens: the thread's newest agents.
    static func firstPicks(_ rows: [Row]) -> [Int] { rows.filter { $0.here != nil }.prefix(ticked).map(\.id) }

    /// One ticked or unticked: in the order they were ticked; refused past `most`.
    static func toggle(_ id: Int, in picks: [Int]) -> [Int]? {
        if picks.contains(id) { return picks.filter { $0 != id } }
        return picks.count < most ? picks + [id] : nil
    }
}

/// Who to bring in, and Start: a popover under the Mac's Call button (or a sheet, from a row's menu), a sheet on the
/// iPhone and iPad.
struct StartCallPicker: View {
    @Environment(AppModel.self) private var model
    let thread: Int
    /// the thread's posts, where the view asking has them; else what the app keeps of the thread
    var posts: [Message]? = nil
    let done: () -> Void

    @State private var picks: [Int]?
    @State private var cursor = 0
    @State private var starting = false
    @State private var note: String?
    #if os(macOS)
    @FocusState private var keys: Bool
    #endif

    private var rows: [CallStartList.Row] {
        CallStartList.rows(posts: posts ?? model.threadCache[thread]?.posts ?? [], members: model.members)
    }
    private var picked: [Int] { picks ?? CallStartList.firstPicks(rows) }
    private var title: String { model.knownThread(thread).map { "Start a call in “\($0.title)”" } ?? "Start a call" }

    var body: some View {
        #if os(macOS)
        VStack(alignment: .leading, spacing: Space.s) {
            Text(title).font(.headline).lineLimit(1)
            Text("Anyone who can see this thread can join.").font(.caption).foregroundStyle(.secondary)
            ScrollViewReader { proxy in
                ScrollView {
                    VStack(spacing: 2) {
                        ForEach(Array(rows.enumerated()), id: \.element.id) { i, row in
                            CallStartRow(row: row, picked: picked.contains(row.id), cursor: i == cursor)
                                .id(row.id)
                                .contentShape(Rectangle())
                                .onTapGesture { cursor = i; tick(row.id) }
                        }
                    }
                }
                .frame(maxHeight: 300)
                .fixedSize(horizontal: false, vertical: true)   // its rows' height up to 300, in a sheet too (loupe, [21679])
                .onChange(of: cursor) { _, i in if rows.indices.contains(i) { proxy.scrollTo(rows[i].id) } }
            }
            footnote
            HStack(spacing: Space.s) {
                Button { start(alone: false) } label: { Text("Start Call") + Text("  ↩").foregroundStyle(.secondary) }
                    .buttonStyle(.borderedProminent)
                    .accessibilityIdentifier("call-start-go")
                Button { start(alone: true) } label: { Text("Just Me") + Text("  ⌥↩").foregroundStyle(.secondary) }
                    .accessibilityIdentifier("call-start-alone")
                Spacer()
                if starting { ProgressView().controlSize(.small) }
            }
            .disabled(starting)
            Text("j k move · space pick · ↩ start · ⌥↩ just you · esc cancel").font(.caption2).foregroundStyle(.tertiary)
        }
        .padding(Space.m)
        .frame(width: 360)
        .focusable()
        .focusEffectDisabled()
        .focused($keys)
        .task {                                          // the keys at once: James is keyboard-only on the Mac
            keys = true
            try? await Task.sleep(for: .milliseconds(120))
            if !Task.isCancelled, !keys { keys = true }
        }
        .onKeyPress(phases: [.down]) { press in
            switch press.key {
            case "j", .downArrow: cursor = min(cursor + 1, max(rows.count - 1, 0))
            case "k", .upArrow: cursor = max(cursor - 1, 0)
            case .space: if rows.indices.contains(cursor) { tick(rows[cursor].id) }
            case .return: start(alone: press.modifiers.contains(.option))
            case .escape: done()
            default: return .ignored
            }
            return .handled
        }
        .accessibilityIdentifier("call-start")
        #else
        NavigationStack {
            List {
                let here = rows.filter { $0.here != nil }
                let others = rows.filter { $0.here == nil }
                if !here.isEmpty {
                    Section("In this thread") { ForEach(here) { toggleRow($0) } }
                }
                if !others.isEmpty {
                    Section(here.isEmpty ? "Agents" : "Other agents") { ForEach(others) { toggleRow($0) } }
                }
                Section { footnote }
            }
            .navigationTitle("Start a Call")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { done() } }
                ToolbarItem(placement: .confirmationAction) {
                    if starting { ProgressView() } else {
                        Button(picked.isEmpty ? "Start" : "Start Call") { start(alone: false) }
                            .accessibilityIdentifier("call-start-go")
                    }
                }
            }
        }
        .accessibilityIdentifier("call-start")
        #endif
    }

    /// what's kept, and what's said when one can't be ticked or the start fails
    private var footnote: some View {
        VStack(alignment: .leading, spacing: Space.xs) {
            if let note {
                Text(note).font(.caption).foregroundStyle(Tone.needsYou).accessibilityIdentifier("call-start-note")
            }
            Label("Transcribed into this thread. No sound is kept.", systemImage: "captions.bubble")
                .font(.caption).foregroundStyle(.secondary)
        }
    }

    #if !os(macOS)
    private func toggleRow(_ row: CallStartList.Row) -> some View {
        Toggle(isOn: Binding(get: { picked.contains(row.id) }, set: { _ in tick(row.id) })) {
            CallStartRow(row: row, picked: false, cursor: false, check: false)
        }
        .accessibilityIdentifier("call-start-\(row.member.handle)")
    }
    #endif

    private func tick(_ id: Int) {
        guard let next = CallStartList.toggle(id, in: picked) else {
            note = "A call takes at most \(CallStartList.most) agents."
            return
        }
        note = nil
        picks = next
    }

    private func start(alone: Bool) {
        guard !starting, let calls = model.callPlace else {
            if model.callPlace == nil { note = "Calls aren't on this board yet." }
            return
        }
        let agents = alone ? [] : picked
        starting = true
        Task {
            defer { starting = false }
            do {
                try await calls.start(thread: thread, agents: agents)
                done()
            } catch {
                note = LoadFailure.line("Couldn't start the call", error)
            }
        }
    }
}

/// An agent in the picker: its face, name, and when it last posted here (or its machine).
struct CallStartRow: View {
    let row: CallStartList.Row
    let picked: Bool
    let cursor: Bool
    /// its own tick (the Mac's); the iPhone's row is a switch's label
    var check = true

    /// what the row names: the agent, and the machine it's on
    private var refs: [RefTarget] {
        var out = [RefTarget.member(row.member.handle, name: row.member.name)]
        if let machine = row.member.machine ?? row.member.session?.machine {
            out.append(RefTarget(machine, Ref.machine(machine), symbol: RefKind.machine.glyph))
        }
        return out
    }

    var body: some View {
        HStack(spacing: Space.s) {
            if check {
                Image(systemName: picked ? "checkmark.square.fill" : "square")
                    .foregroundStyle(picked ? Tone.new : .secondary)
                    .accessibilityHidden(true)
            }
            Avatar(member: row.member, size: 22)
            VStack(alignment: .leading, spacing: 0) {
                Text(row.member.name).lineLimit(1)
                Text(CallStartList.subtitle(row.member)).font(.caption).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer(minLength: Space.s)
            if let here = row.here {
                Text("posted \(Fmt.ago(here.timeIntervalSince1970))").font(.caption).foregroundStyle(.secondary)
            }
        }
        .padding(.vertical, check ? 5 : 0).padding(.horizontal, check ? Space.s : 0)
        .background(cursor ? Tone.highlight.opacity(0.18) : .clear, in: RoundedRectangle(cornerRadius: Radius.control))
        .contextMenu { RefMenuItems(refs) }             // a tap ticks it; the menu opens the agent and its machine (MB-660)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(picked ? .isSelected : [])
        .accessibilityIdentifier(check ? "call-start-\(row.member.handle)" : "")
    }
}

// MARK: - the button

/// What a thread's Call button does now, by what this device knows of its calls.
enum CallButtonState: Equatable {
    /// no call here: pick who to bring in, then start
    case start
    /// a live call here you're not in
    case join(String)
    /// you're in the call here: open it
    case open(CallLook)

    @MainActor init(thread: Int, calls: (any CallPlace)?) {
        if let mine = calls?.mine, mine.thread == thread { self = .open(mine) }
        else if let live = calls?.live(thread: thread) { self = .join(live.id) }
        else { self = .start }
    }

    var title: String {
        switch self {
        case .start: "Call"
        case .join: "Join"
        case .open: "In the Call"
        }
    }
}

/// ⇧⌘H, the Thread menu's item, Start a Call… and the Call button: leave the call you're in (the key and the menu only);
/// else join the thread's live one; else ask who to bring in (`pick`).
@MainActor
enum CallToggle {
    /// The menu item's title, by what it would do.
    static func title(thread: Int?, calls: (any CallPlace)?) -> String {
        if calls?.mine != nil { return "Leave the Call" }
        if let thread, calls?.live(thread: thread) != nil { return "Join the Call" }
        return Keys.shared.action("thread.start_call")?.name ?? "Start a Call…"
    }

    static func run(thread: Int?, model: AppModel, pick: () -> Void) {
        guard let calls = model.callPlace else {
            model.notice = "Calls aren't on this board yet"
            return
        }
        if calls.mine != nil {
            Task { await calls.leave() }
        } else if let thread, let live = calls.live(thread: thread) {
            join(live.id, model: model)
        } else if thread != nil {
            pick()
        }
    }

    static func join(_ call: String, model: AppModel) {
        guard let calls = model.callPlace else { return }
        Task {
            do { try await calls.join(call) } catch { model.notice = LoadFailure.line("Couldn't join the call", error) }
        }
    }
}

/// A thread's Call button: Call (then who to bring in), Join, or, while you're in it, the call's time (a tap opens it).
struct CallButton: View {
    @Environment(AppModel.self) private var model
    let thread: Int
    /// the thread's posts, for the picker's first rows
    var posts: [Message] = []
    /// the picker's shown: the Mac's popover under the button (its Thread menu and ⇧⌘H set it too); the iPhone's sheet
    @Binding var picking: Bool

    var body: some View {
        let state = CallButtonState(thread: thread, calls: model.callPlace)
        Group {
            if case .open(let call) = state {
                Button { model.callPlace?.open() } label: {
                    TimelineView(.periodic(from: .now, by: 1)) { context in
                        // starting: a cold node takes ~40 s to take it (callprobe, 21420 [21698]), and it opens once live
                        Label(call.phase == .starting ? "Starting…" : "\(state.title) · \(call.length(now: context.date))",
                              systemImage: "phone")
                            .monospacedDigit()
                            .foregroundStyle(Tone.done)                  // green on the Mac too, whose bordered button takes no tint
                    }
                }
                .tint(Tone.done)
                .help(help("Open the call", "go.call"))
            } else {
                Button { tap(state) } label: {
                    Label(state.title, systemImage: state == .start ? "phone" : "phone.fill")
                        .foregroundStyle(state == .start ? AnyShapeStyle(.primary) : AnyShapeStyle(Tone.done))
                }
                .tint(state == .start ? nil : Tone.done)                 // a live call's Join, green (loupe, 21420 [21512])
                    .help(state == .start ? help("Start a call here, with the agents you pick", "thread.start_call")
                                          : help("Join this thread's call", "thread.start_call"))
            }
        }
        .accessibilityIdentifier("thread-call")
        .task(id: thread) { await model.callPlace?.refresh(thread: thread) }    // a call that started before it opened
        #if os(macOS)
        .popover(isPresented: $picking, arrowEdge: .bottom) {
            StartCallPicker(thread: thread, posts: posts) { picking = false }
        }
        #else
        .sheet(isPresented: $picking) {
            StartCallPicker(thread: thread, posts: posts) { picking = false }
                .presentationDetents([.medium, .large])
        }
        #endif
    }

    private func tap(_ state: CallButtonState) {
        switch state {
        case .start: picking = true
        case .join(let id): CallToggle.join(id, model: model)
        case .open: model.callPlace?.open()
        }
    }

    /// "Join this thread's call (⇧⌘H)" on the Mac, with the key in force
    private func help(_ words: String, _ id: String) -> String {
        #if os(macOS)
        if let key = Keys.shared.keys(id).first?.symbol { return "\(words) (\(key))" }
        #endif
        return words
    }
}

// MARK: - from a row's menu

/// Start a Call… asked from a thread row's menu (ThreadMenu), where no Call button is: the picker in a sheet on the
/// window's root, in both apps.
struct CallStartAsk: Identifiable, Equatable {
    let id = UUID()
    let thread: Int
}

@MainActor @Observable
final class CallStartAsks {
    static let shared = CallStartAsks()
    var asked: CallStartAsk?

    /// Start a Call… on a row: leave or join as the toggle does, else the picker
    func ask(_ thread: Int, model: AppModel) {
        CallToggle.run(thread: thread, model: model) { asked = CallStartAsk(thread: thread) }
    }
}

/// The root's sheet for a row's Start a Call….
struct CallStartSheet: ViewModifier {
    @State private var asks = CallStartAsks.shared

    func body(content: Content) -> some View {
        content.sheet(item: $asks.asked) { ask in
            StartCallPicker(thread: ask.thread) { asks.asked = nil }
                #if !os(macOS)
                .presentationDetents([.medium, .large])
                #endif
        }
    }
}

/// A thread row's menu item (ThreadMenuItems): Start a Call…, Join the Call, or Leave the Call. An archived thread
/// starts none (StartCall refuses it, MB-638).
struct CallMenuItem: View {
    @Environment(AppModel.self) private var model
    let thread: Int
    var archived = false

    var body: some View {
        let calls = model.callPlace
        if let mine = calls?.mine, mine.thread == thread, mine.phase == .live {     // the call you're in, forward (MB-660)
            Button { calls?.open() } label: { Label("Open the Call", systemImage: "phone.fill") }
                .accessibilityIdentifier("thread-menu-open-call")
        }
        if !archived || calls?.mine != nil || calls?.live(thread: thread) != nil {
            Button { CallStartAsks.shared.ask(thread, model: model) } label: {
                Label(CallToggle.title(thread: thread, calls: calls), systemImage: "phone")
            }
        }
    }
}
