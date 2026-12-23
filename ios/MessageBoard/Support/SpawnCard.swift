import SwiftUI

/// A /spawn or /despawn in a channel (by a person or an agent), drawn as a card: the agent, what it
/// is and where it runs, who spawned it, and how far along it is (spawning, waiting on its setup card, ready, failed,
/// despawned).
struct SpawnInfo: Codable, Hashable {
    let handle: String
    var type: String? = nil
    var label: String? = nil
    var machine: String? = nil
    var dir: String? = nil
    var status: String
    var by: String? = nil
    var note: String? = nil
    var task: String? = nil         // what it was spawned to do (the /spawn's lines below the command)
    /// how it is now, while it's ready (MB-1152): working, needs_you, idle, online, offline; nil from an older core
    var live: String? = nil
    /// status `setup`: a spawn from a profile waiting on its setup card (AP4; depcore, channel 7431 [13411])
    var setup: SetupWait? = nil

    struct SetupWait: Codable, Hashable {
        /// its setup approvals' ids
        let approvals: [String]?
        /// whose devices decide ("@james")
        let who: [String]?

        enum CodingKeys: String, CodingKey { case approvals, who = "for" }
    }

    /// Its state as one look everywhere (MB-1151's SPEC §2): a dot and a word. Ready with no `live` (an older core): "Ready".
    var look: SpawnLook {
        switch status {
        case "despawned": return SpawnLook(text: "Despawned", dot: .none, color: .secondary, muted: true, despawned: true)
        case "failed": return SpawnLook(text: "Couldn't start", dot: .none, color: Tone.needsYou)
        case "setup": return SpawnLook(text: setupWaiting, dot: .solid, color: Tone.needsYou)
        case "ready":
            switch live {
            case "working": return SpawnLook(text: "Working", dot: .pulse, color: Tone.working)
            case "needs_you": return SpawnLook(text: "Needs you", dot: .solid, color: Tone.needsYou)
            case "online": return SpawnLook(text: "Online", dot: .solid, color: Tone.done)
            case "idle": return SpawnLook(text: "Idle", dot: .ring, color: Tone.done)
            case "offline": return SpawnLook(text: "Offline", dot: .ring, color: .secondary, muted: true)
            default: return SpawnLook(text: "Ready", dot: .solid, color: Tone.done)
            }
        default: return SpawnLook(text: "Spawning…", dot: .pulse, color: Tone.working)
        }
    }

    /// What it runs and where: "Claude Code on mac-m4 · ~/agents/sgtm-198"
    var place: String? {
        let run = [label ?? type, machine.map { "on \($0)" }].compactMap { $0 }.joined(separator: " ")
        let out = [run.isEmpty ? nil : run, dir].compactMap { $0 }.joined(separator: " · ")
        return out.isEmpty ? nil : out
    }

    /// Its task's first line, for a roster row
    var taskLine: String? {
        task?.split(whereSeparator: \.isNewline).first.map { String($0).trimmingCharacters(in: .whitespaces) }.flatMap { $0.isEmpty ? nil : $0 }
    }

    /// "Waiting on @james" (its setup card's), short enough for the card's one line on a phone
    var setupWaiting: String {
        let who = setup?.who ?? []
        return who.isEmpty ? "Waiting for its setup" : "Waiting on \(ExtensionList.list(who))"
    }
}

extension Message {
    var spawn: SpawnInfo? {
        guard kind == "spawn", !deleted, let raw = meta["spawn"],
              let data = try? JSONEncoder().encode(raw) else { return nil }
        return try? JSONDecoder().decode(SpawnInfo.self, from: data)
    }
}

/// One line (James, 649 [4407]: "small, not a lot of vertical space"): the agent's face, "@handle ·
/// claude on mac-m4 · by @james", how far along it is, and when; a tap unfolds the task, the folder
/// and a failure's reason. The post has no header of its own (PostEntry): the line says who did it.
struct SpawnCard: View {
    @Environment(AppModel.self) private var model
    let info: SpawnInfo
    /// when it happened, at the line's end (the Mac shows it on hover instead)
    var date: Date? = nil
    @State private var open = false

    /// the agent (a despawned one is no longer listed: its handle still gives its colour and initials)
    private var member: Member {
        model.members.first { $0.handle == info.handle }
            ?? Member(id: 0, handle: info.handle, name: info.handle, kind: "agent", description: nil,
                      lastSeen: nil, wake: nil)
    }

    private var despawned: Bool { info.status == "despawned" }

    private var state: (text: String, icon: String, color: Color) {
        switch info.status {
        case "ready": return ("Ready", "checkmark.circle.fill", .green)
        case "failed": return ("Couldn't start", "exclamationmark.triangle.fill", .orange)
        case "despawned": return ("Despawned", "moon.zzz.fill", .secondary)
        case "setup": return (info.setupWaiting, "person.badge.clock", Tone.warm)
        default: return ("Spawning…", "hourglass", .accentColor)
        }
    }

    private var task: String? { info.task.flatMap { $0.isEmpty || despawned ? nil : $0 } }
    private var note: String? { info.note.flatMap { $0.isEmpty ? nil : $0 } }
    private var folds: Bool { task != nil || note != nil || info.dir != nil }

    var body: some View {
        VStack(alignment: .leading, spacing: Space.xs) {
            if folds {
                Button {
                    withAnimation(.snappy(duration: 0.2)) { open.toggle() }
                } label: {
                    line
                }
                .buttonStyle(.plain)
                .accessibilityHint(open ? "Folds the task away" : "Shows what it was spawned to do")
            } else {
                line                                         // nothing to fold: its links still take their taps (MB-660)
            }
            if info.status == "failed", let note {
                Text(note).font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
            }
            if open { details.transition(.opacity) }
        }
        .padding(.horizontal, Space.s).padding(.vertical, 5)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        .frame(maxWidth: 560, alignment: .leading)
        .accessibilityIdentifier("spawn-\(info.handle)")
    }

    /// The handle and the state keep their room; what it runs, then who did it, give way first.
    private var line: some View {
        HStack(spacing: 6) {
            RefLink(Ref.member(info.handle)) {      // the agent, and who spawned it: their profiles (MB-610)
                HStack(spacing: 6) {
                    Avatar(member: member, size: 18).opacity(despawned ? 0.5 : 1)
                    Text("@\(info.handle)").fontWeight(.semibold).lineLimit(1)
                }
            }
            .layoutPriority(3)
            if let kind = info.label ?? info.type {
                dot
                Text(kind).foregroundStyle(.secondary).lineLimit(1).layoutPriority(1)
            }
            if let machine = info.machine {                  // where it runs, with its state (MB-660)
                if info.label ?? info.type == nil { dot }
                Text("on").foregroundStyle(.secondary).lineLimit(1)
                RefChip(model.look(machine: machine), url: Ref.machine(machine), small: true).layoutPriority(1)
            }
            dot
            // the people its setup waits on open their profiles (MB-660)
            (Text(Image(systemName: state.icon)) + Text(PeopleLinks.linked(" " + state.text,
                                                                           (info.setup?.who ?? []).map { ($0, String($0.drop { $0 == "@" })) })))
                .foregroundStyle(state.color).lineLimit(1).layoutPriority(3)
            if let by = info.by {
                RefLink(Ref.member(by)) { Text("by @\(by)").foregroundStyle(.tertiary).lineLimit(1) }
            }
            Spacer(minLength: 0)
            if let date {
                Text(Fmt.time(date)).font(.mono(.caption2)).foregroundStyle(.tertiary).fixedSize().layoutPriority(2)
            }
            if folds {
                Image(systemName: "chevron.right").font(.caption2.weight(.semibold)).foregroundStyle(.tertiary)
                    .rotationEffect(.degrees(open ? 90 : 0))
            }
        }
        .font(.callout)
        .contentShape(Rectangle())
    }

    private var dot: some View { Text("·").foregroundStyle(.tertiary) }

    private var details: some View {
        VStack(alignment: .leading, spacing: Space.xs) {
            if let note, info.status != "failed" {
                Text(note).font(.caption).foregroundStyle(info.status == "failed" ? Tone.warm : .secondary)
            }
            if let task {                                    // its refs, @names, posts and links open (MB-660)
                Text(RefText.attributed(task)).font(.caption).textSelection(.enabled)
            }
            if let dir = info.dir {
                Text(dir).font(.mono(.caption)).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
            }
        }
        .padding(.leading, 24)                               // under the handle, past the face
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// An agent's live state as the roster, its thread and the Mac draw it: an 8 pt dot and a 13 pt word.
struct SpawnLook: Equatable {
    enum Dot { case solid, pulse, ring, none }
    let text: String
    let dot: Dot
    let color: Color
    /// despawned or offline: the word muted
    var muted = false
    /// despawned: its word regular, not semibold, and its row's face at 50 % (a flag, so rewording can't change it)
    var despawned = false
}

struct SpawnLiveBadge: View {
    let look: SpawnLook
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var dim = false
    private var pulses: Bool { look.dot == .pulse && !reduceMotion }

    var body: some View {
        HStack(spacing: 5) {
            switch look.dot {
            case .solid, .pulse:
                Circle().fill(look.color).frame(width: 8, height: 8)
                    // its opacity's animation alone: `withAnimation`, endless, takes whatever else moves in its update with it (MB-1199)
                    .animation(pulses ? .easeInOut(duration: 0.9).repeatForever(autoreverses: true) : nil) {
                        $0.opacity(pulses && dim ? 0.35 : 1)
                    }
                    // on its dot, not on appearing: a row that turns Working on screen starts pulsing, and one that stops, stops
                    .onChange(of: pulses, initial: true) { _, now in dim = now }
            case .ring: Circle().strokeBorder(look.color, lineWidth: 2).frame(width: 8, height: 8)
            case .none: EmptyView()
            }
            Text(look.text).font(.footnote.weight(look.despawned ? .regular : .semibold))
                .foregroundStyle(look.muted ? AnyShapeStyle(.secondary) : AnyShapeStyle(look.color))
        }
    }
}

/// A run of spawn posts drawn as one roster (MB-1151's SPEC §2): drawn by the apps, not stored.
enum SpawnRoster {
    /// rows shown folded, and a page's when unfolded
    static let folded = 3
    static let page = 10

    /// A top-level spawn post starts a roster (one alone is a roster of one).
    static func starts(_ m: Message) -> Bool { m.spawn != nil && m.inThread == nil }

    /// `m` joins the roster ending in `last`: a top-level spawn by the same author within 10 min.
    static func joins(_ m: Message, after last: Message) -> Bool {
        starts(m) && m.author?.id == last.author?.id && m.createdAt - last.createdAt <= 600
    }

    /// "spawned an agent", "spawned two agents" … "spawned nine agents", "spawned 10 agents"
    static func header(_ n: Int) -> String {
        let words = ["two", "three", "four", "five", "six", "seven", "eight", "nine"]
        return n <= 1 ? "spawned an agent" : n <= 9 ? "spawned \(words[n - 2]) agents" : "spawned \(n) agents"
    }

    /// What every agent runs and where, when they all share it; nil: each row says its own.
    static func shared(_ infos: [SpawnInfo]) -> String? {
        let places = Set(infos.map(\.place))
        return places.count == 1 ? places.first ?? nil : nil
    }

    /// A row's second line: its own place when the header has none, else its task's first line.
    static func second(_ info: SpawnInfo, shared: String?) -> (text: String, task: Bool)? {
        if shared == nil, let place = info.place { return (place, false) }
        return info.taskLine.map { ($0, true) }
    }

    static func replies(_ n: Int) -> String? { n == 0 ? nil : n == 1 ? "1 reply" : "\(n) replies" }

    /// What VoiceOver reads for a row: "gtmcontent, Working, 4 replies"
    static func spoken(_ info: SpawnInfo, replies n: Int) -> String {
        [info.handle, info.look.text, replies(n)].compactMap { $0 }.joined(separator: ", ")
    }

    /// The rows shown: folded, the first 3; unfolded, page `p` (from 0) of 10. A List block with `page` (EXT-231) pages
    /// its own way: folded to its `limit`, pages of its `page`.
    static func shown(_ count: Int, open: Bool, page p: Int, folded: Int = folded, size: Int = page) -> Range<Int> {
        guard open else { return 0..<min(count, folded) }
        let start = min(max(0, p), pages(count, size: size) - 1) * size
        return start..<min(count, start + size)
    }

    static func pages(_ count: Int, size: Int = page) -> Int { max(1, (count + size - 1) / size) }

    /// "1–10 of 24"
    static func range(_ r: Range<Int>, of count: Int) -> String { "\(r.lowerBound + 1)–\(r.upperBound) of \(count)" }
}

/// The roster under its author's line ("James  14:02  spawned six agents"): what they share, then a row per agent
/// with its live state and replies; a row opens that agent's thread.
struct SpawnRosterView: View {
    let posts: [Message]
    let onOpen: (Message) -> Void
    @State private var open = false
    @State private var page = 0
    /// a render's: the roster opens unfolded at this page
    @Environment(\.spawnRosterPage) private var startPage

    private var infos: [SpawnInfo] { posts.compactMap(\.spawn) }

    var body: some View {
        let shared = SpawnRoster.shared(infos)
        let shown = SpawnRoster.shown(posts.count, open: open, page: page)
        VStack(alignment: .leading, spacing: Space.xs) {
            if let shared { Text(shared).font(.footnote).foregroundStyle(.secondary) }
            VStack(spacing: 0) {
                ForEach(Array(posts[shown].enumerated()), id: \.element.id) { i, m in
                    if i > 0 { Divider().padding(.leading, 48) }
                    if let info = m.spawn {
                        SpawnRow(info: info, replies: m.thread?.count ?? 0, second: SpawnRoster.second(info, shared: shared)) { onOpen(m) }
                    }
                }
            }
            .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
            RosterPager(count: posts.count, open: $open, page: $page)
        }
        .frame(maxWidth: 560, alignment: .leading)
        .accessibilityIdentifier("spawn-roster")
        .onAppear { if let startPage { open = true; page = startPage } }
    }
}

/// Under a roster, or a List block with `page` (EXT-231): folded, "Show 21 more"; unfolded, "‹ Previous 10",
/// "1–10 of 24", "Next 10 ›" and "Show fewer". Nothing when every row shows folded. The one pager both draw.
struct RosterPager: View {
    let count: Int
    var folded = SpawnRoster.folded
    var size = SpawnRoster.page
    @Binding var open: Bool
    /// from 0
    @Binding var page: Int

    var body: some View {
        if count > folded { foot(SpawnRoster.shown(count, open: open, page: page, folded: folded, size: size)) }
    }

    /// "Show 21 more"; unfolded, the pages and "Show fewer"
    @ViewBuilder private func foot(_ shown: Range<Int>) -> some View {
        if !open {
            button("Show \(count - folded) more") { open = true; page = 0 }
        } else {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: Space.m) { pager(shown); Spacer(minLength: 0); fewer }
                VStack(alignment: .leading, spacing: 0) { pager(shown); fewer }
            }
        }
    }

    @ViewBuilder private func pager(_ shown: Range<Int>) -> some View {
        if count > size {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: Space.m) { pagerParts(shown) }
                VStack(alignment: .leading, spacing: 0) { pagerParts(shown) }
            }
        }
    }

    @ViewBuilder private func pagerParts(_ shown: Range<Int>) -> some View {
        button("‹ Previous \(size)") { page -= 1 }.disabled(page == 0)
        Text(SpawnRoster.range(shown, of: count)).font(.footnote.monospacedDigit()).foregroundStyle(.secondary)
        button("Next \(size) ›") { page += 1 }.disabled(page >= SpawnRoster.pages(count, size: size) - 1)
    }

    private var fewer: some View { button("Show fewer") { open = false; page = 0 } }

    private func button(_ title: String, _ action: @escaping () -> Void) -> some View {
        Button(title) { withAnimation(.snappy(duration: 0.2)) { action() } }
            .font(.footnote.weight(.semibold)).frame(minHeight: 44)
    }
}

extension EnvironmentValues {
    /// renders only: rosters, and List blocks with `page`, open unfolded at this page
    @Entry var spawnRosterPage: Int? = nil
}

/// One agent in a roster, 44 pt tall at least. Every row has the same two lines, so a roster scans down its columns:
/// @handle on the left and the live state on the right, then the second line on the left and the replies and › on the
/// right. At the accessibility sizes its parts stack, and only the task line is cut.
struct SpawnRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dynamicTypeSize) private var typeSize
    let info: SpawnInfo
    let replies: Int
    let second: (text: String, task: Bool)?
    let onOpen: () -> Void

    private var member: Member {
        model.members.first { $0.handle == info.handle }
            ?? Member(id: 0, handle: info.handle, name: info.handle, kind: "agent", description: nil, lastSeen: nil, wake: nil)
    }

    var body: some View {
        let look = info.look
        let big = typeSize.isAccessibilitySize
        let despawned = look.despawned
        Button(action: onOpen) {
            // the largest sizes: the face over the rest, so the words have the row's width
            let layout = big ? AnyLayout(VStackLayout(alignment: .leading, spacing: Space.xs)) : AnyLayout(HStackLayout(alignment: .top, spacing: 10))
            layout {
                Avatar(member: member, size: 28).opacity(despawned ? 0.5 : 1)
                Group {
                    if big { stacked(look) } else { lines(look) }
                }
                .foregroundStyle(despawned ? AnyShapeStyle(.secondary) : AnyShapeStyle(.primary))
            }
            .padding(.horizontal, Space.m).padding(.vertical, 6)
            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(SpawnRoster.spoken(info, replies: replies))
        .accessibilityHint("Opens its thread")
        .accessibilityAddTraits(.isButton)
        .accessibilityIdentifier("spawn-row-\(info.handle)")
    }

    /// Below the accessibility sizes, one shape for every row: the handle has line 1 to itself beside the state, and the
    /// second line is cut to one beside the replies and ›. The state and replies keep their room (`fixedSize`).
    private func lines(_ look: SpawnLook) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            HStack(spacing: Space.s) {
                handle
                Spacer(minLength: Space.s)
                SpawnLiveBadge(look: look).fixedSize()
            }
            HStack(spacing: Space.s) {
                if let second { Text(second.text).font(.footnote).foregroundStyle(.secondary).lineLimit(1) }
                Spacer(minLength: Space.s)
                HStack(spacing: Space.s) {
                    if let words = SpawnRoster.replies(replies) { Text(words).font(.footnote).foregroundStyle(.secondary) }
                    Image(systemName: "chevron.right").font(.caption2.weight(.semibold)).foregroundStyle(.tertiary)
                }
                .fixedSize()
            }
        }
    }

    /// The accessibility sizes: the handle, its state, its replies and the second line each on their own line
    private func stacked(_ look: SpawnLook) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            handle
            SpawnLiveBadge(look: look)
            if let words = SpawnRoster.replies(replies) { Text(words).font(.footnote).foregroundStyle(.secondary) }
            if let second {
                Text(second.text).font(.footnote).foregroundStyle(.secondary).lineLimit(second.task ? 1 : nil)
            }
        }
    }

    /// a handle longer than the row shrinks rather than break mid-word
    private var handle: some View { Text("@\(info.handle)").fontWeight(.semibold).lineLimit(1).minimumScaleFactor(0.5) }
}

/// A spawn card on top of its own thread, under "James  spawned @gtmcontent  14:02": what it runs and where, then its
/// task to 3 lines with "Full task".
struct SpawnThreadRoot: View {
    let info: SpawnInfo
    @State private var full = false

    private var place: String? {
        let out = [info.label ?? info.type, info.machine, info.dir].compactMap { $0 }.joined(separator: " · ")
        return out.isEmpty ? nil : out
    }

    var body: some View {
        VStack(alignment: .leading, spacing: Space.xs) {
            if let place { Text(place).font(.footnote).foregroundStyle(.secondary) }
            if let task = info.task, !task.isEmpty {
                Text(RefText.attributed(task)).font(.callout).lineLimit(full ? nil : 3).textSelection(.enabled)
                if task.count > 160 || task.split(whereSeparator: \.isNewline).count > 3 {
                    Button(full ? "Hide task" : "Full task") { withAnimation(.snappy(duration: 0.2)) { full.toggle() } }
                        .font(.footnote.weight(.semibold)).frame(minHeight: 44)
                }
            }
            if info.status == "failed", let note = info.note, !note.isEmpty {
                Text(note).font(.callout).foregroundStyle(Tone.needsYou).textSelection(.enabled)
            }
        }
        .accessibilityIdentifier("spawn-root-\(info.handle)")
    }
}
