import SwiftUI

// One pane, whatever its format (docs/dev/panes.md; MB-342). It draws at once from what core kept,
// and the node's live content fades in over it; edits change only what they name, and a refused
// input springs back with the node's reason. While the node is away, or this app's stream is, the
// content stays, greyed, with how old it is. Shared with the Mac.

struct PaneView: View {
    @Environment(\.paneLeave) private var leave
    let pane: PaneSession
    /// this app's stream is up (else what shows may be behind)
    var connected = true
    /// still opening after `slowAfter`: it says so, with Close
    @State private var slow = false
    static let slowAfter: Duration = .seconds(20)

    /// Why it never opened, when it was refused before it showed anything (MB-686: a kept Screen pane asking for
    /// `view`, which Screen had renamed `live`, said "Opening screen…" for days): nil while it's opening, or once it
    /// has content, which a later close leaves showing, greyed, with why under it.
    static func failure(_ pane: PaneSession) -> String? {
        guard case .closed(let why) = pane.phase else { return nil }
        let shows = pane.format != nil && (pane.format != .page || pane.pagePath != nil)
        return shows ? nil : why
    }

    private var live: Bool { pane.phase.takesInput && connected }
    private var dim: Bool {
        if case .away = pane.phase { return true }
        return !connected && pane.phase != .opening && !pane.direct              // video's and calls' frames never go through core
    }

    var body: some View {
        VStack(spacing: 0) {
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                // blocks grey themselves (they still scroll); the rest is greyed here
                .saturation(dim && pane.format != .blocks ? 0 : 1)
                .opacity(dim && pane.format != .blocks ? 0.6 : 1)
                .allowsHitTesting(live || pane.format == .blocks)
            if let note {
                Text(RefLinks.linked(note, pane.machine.map { [($0, Ref.machine($0))] } ?? []))   // its machine opens (MB-660)
                    .font(.caption).foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 6)
                    .background(.bar)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
                    .accessibilityIdentifier("pane-note")
            }
        }
        .animation(.smooth(duration: 0.25), value: dim)
        .animation(.smooth(duration: 0.25), value: note)
        .accessibilityIdentifier("pane")
    }

    @ViewBuilder private var content: some View {
        if let why = Self.failure(pane) {
            failed(why)
        } else {
            formatted
        }
    }

    @ViewBuilder private var formatted: some View {
        switch pane.format {
        case .page?:
            if let path = pane.pagePath { PanePageView(pane: pane, path: path) }
            else { opening }
        case .blocks?:
            if !pane.members.isEmpty {
                PaneGroupView(lead: pane, enabled: live)                    // opened on every machine (EXT-65)
                    .environment(\.paneSource, PaneSource(ext: pane.ext, machine: pane.machine))
            } else {
                let decoded = PaneBlocks.decode(pane.content ?? .array([]))
                PaneBlocksView(blocks: decoded.blocks, enabled: live, revision: pane.revision, refusal: pane.refusal,
                               problems: decoded.problems) { pane.send($0) }
                    .environment(\.paneSource, PaneSource(ext: pane.ext, machine: pane.machine))
                    // an edit changes what it names in place: rows slide, values move, nothing flashes
                    .animation(.snappy(duration: 0.22), value: pane.revision)
            }
        case .board?:
            PaneBoardView(pane: pane)                                  // the projects board, fed by the pane
        case .terminal?:
            ContentUnavailableView("Terminals open as their own panels", systemImage: "apple.terminal")
        case .video?:
            if let feed = pane.video { PaneVideoView(pane: pane, feed: feed) }         // its frames come to its opener only
            else { ExtensionPane.line("This video was opened on another device.") }
        case .call?:
            if let feed = pane.call { PaneCallView(pane: pane, feed: feed) }           // its sound is its opener's only
            else { ExtensionPane.line("This call was joined on another device.") }
        case nil:
            opening
        }
    }

    private var opening: some View {
        VStack(spacing: 8) {
            MarkLoader()
            Text(pane.title.map(AttributedString.init) ?? RefLinks.linked("Opening \(pane.ext)…", [(pane.ext, Ref.ext(pane.ext))]))
                .font(.callout).foregroundStyle(.secondary)
            if slow {                                   // its node hasn't answered: say so, and let it go (MB-686)
                Text("\(pane.machine ?? "Its machine") hasn't opened it yet.").font(.caption).foregroundStyle(.secondary)
                if let leave { Button("Close Panel", action: leave).buttonStyle(.bordered).accessibilityIdentifier("pane-close") }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .transition(.opacity)
        .task(id: pane.id) {
            slow = false
            try? await Task.sleep(for: Self.slowAfter)
            if !Task.isCancelled, pane.phase == .opening { withAnimation(.smooth(duration: 0.25)) { slow = true } }
        }
    }

    /// Refused before it showed anything: why, and Close, whether or not its panel has a bar (MB-686).
    private func failed(_ why: String) -> some View {
        ContentUnavailableView {
            Label("Couldn't open \(pane.title ?? pane.ext)", systemImage: "exclamationmark.triangle")
        } description: {
            Text(why)
        } actions: {
            if let leave { Button("Close Panel", action: leave).buttonStyle(.bordered).accessibilityIdentifier("pane-close") }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .transition(.opacity)
        .accessibilityIdentifier("pane-failed")
    }

    /// what the footer says: how old the content is and why, a refusal, or nothing
    private var note: String? {
        // blocks say a refusal under the block that sent it; the board snaps the card back with its own
        if let refusal = pane.refusal, pane.format == .page { return refusal }
        switch pane.phase {
        case .away(let at):
            let when = at.map { $0.formatted(date: .omitted, time: .shortened) } ?? "a while ago"
            return "As of \(when) · \(pane.machine ?? "its machine") is away"
        case .closed(let why):
            return Self.failure(pane) == nil ? why : nil          // a pane that never opened says it in its middle
        default:
            if !connected, !pane.direct { return "Reconnecting…" }
            if pane.stale { return "Catching up…" }
            return nil
        }
    }
}

extension PaneSession {
    /// its frames go on a direct path only, never through core (video, a call)
    var direct: Bool { format == .video || format == .call }
}

/// A pane opened on every machine that runs its extension (`machines = "all"`; EXT-65, James 17979 [18763]: "I would
/// expect traces to show me all activity across all nodes") as one view. Traces merge (PaneTrace.merged and .live): a
/// channel's waterfall from every machine, and one Live list. Anything else shows each machine's blocks in turn, under
/// its name. Each machine's edits keep its part current, and an input goes back to the pane it came from, with that
/// pane's own ids (loupe [18774]). Shared with the Mac.
struct PaneGroupView: View {
    @Environment(AppModel.self) private var model: AppModel?
    let lead: PaneSession
    /// the lead's node is here and the stream is up
    let enabled: Bool

    /// one machine's pane and its blocks
    private struct Read {
        let pane: PaneSession
        let blocks: [PaneBlock]
    }

    /// one machine's `traces` list, its block's id, and its pane
    private struct List {
        let pane: PaneSession
        let id: String
        let summaries: PaneTraceSummaries
    }

    /// one machine's trace, and its pane
    private struct Source {
        let part: PaneTrace.Part
        let pane: PaneSession
    }

    var body: some View {
        let panes = [lead] + lead.members
        let read = panes.map { Read(pane: $0, blocks: PaneBlocks.decode($0.content ?? .array([])).blocks) }
        let sources = read.flatMap { r in
            r.blocks.compactMap { b -> Source? in
                guard case .waterfall(let t) = b.kind else { return nil }
                return Source(part: PaneTrace.Part(machine: r.pane.machine ?? t.machine ?? r.pane.id, block: b.id, trace: t), pane: r.pane)
            }
        }
        let whole = sources.filter { !$0.part.trace.compact }
        let lists = read.flatMap { r in
            r.blocks.compactMap { b -> List? in b.traceList.map { List(pane: r.pane, id: $0.id, summaries: $0.summaries) } }
        }
        Group {
            if !lists.isEmpty {
                // the trace navigator (EXT-70): every machine's traces as one list, and older ones asked of each
                TraceNavigator(summaries: .merged(lists.map { $0.summaries }), live: PaneTrace.live(sources.map(\.part))) { before in
                    for l in lists { l.pane.send(.more(block: l.id, before: PaneTime.text(before))) }
                }
                .disabled(!enabled)
            } else if !whole.isEmpty, let trace = PaneTrace.merged(whole.map(\.part)) {
                PaneTraceView(id: "group", trace: trace, fills: true)      // a channel's waterfall, every machine's agents
                    .environment(\.paneSend, route(whole))
            } else if read.allSatisfy({ $0.pane.content == nil }) {
                MarkLoader().frame(maxWidth: .infinity, maxHeight: .infinity)   // no machine has answered yet
            } else if !sources.isEmpty {
                ScrollView { PaneTraceList(traces: PaneTrace.live(sources.map(\.part))).padding(Space.m) }   // one Live list
                    .disabled(!enabled)
            } else if read.allSatisfy({ $0.blocks.allSatisfy(\.isEmpty) }) {
                ScrollView {                                            // nothing on any of them: one placeholder
                    PaneBlockView(block: Self.nothing(read.flatMap(\.blocks), machines: panes.compactMap(\.machine)))
                        .padding(Space.m)
                }
            } else {
                ScrollView {
                    VStack(alignment: .leading, spacing: Space.l) {
                        ForEach(read.indices, id: \.self) { i in                // an away machine's pane has no id
                            let r = read[i]
                            VStack(alignment: .leading, spacing: Space.s) {
                                if let machine = r.pane.machine {                   // its machine, online or not (MB-660)
                                    RefChip(model?.look(machine: machine) ?? RefLook(.machine, machine), url: Ref.machine(machine), small: true)
                                } else {
                                    Label("A machine", systemImage: "desktopcomputer")
                                        .font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                                }
                                PaneBlocksView(blocks: r.blocks, enabled: enabled && r.pane.phase.takesInput, revision: r.pane.revision,
                                               refusal: r.pane.refusal) { [pane = r.pane] in pane.send($0) }
                                    .environment(\.paneScrolls, false)
                            }
                        }
                    }
                    .padding(Space.m)
                }
            }
        }
        .saturation(enabled ? 1 : 0)
        .opacity(enabled ? 1 : 0.6)
        .refTargets("This pane's machines", panes.compactMap(\.machine).map { RefTarget($0, Ref.machine($0), symbol: RefKind.machine.glyph) },
                    level: .header)                     // ⌥⌘L on the Mac (MB-660)
        .accessibilityIdentifier("pane-group")
    }

    /// An input from the merged trace, back to the machine its span came from, with its own block and span ids.
    private func route(_ sources: [Source]) -> (PaneInput) -> Void {
        guard enabled else { return { _ in } }
        return { input in
            guard case .openSpan(_, let span) = input, let home = PaneTrace.home(of: span, in: sources.map(\.part)),
                  let source = sources.first(where: { $0.part.machine == home.part.machine }) else { return }
            source.pane.send(.openSpan(block: home.part.block, span: home.span))
        }
    }

    /// Every machine's placeholder as one: the first one's title, and which machines were looked at.
    static func nothing(_ blocks: [PaneBlock], machines: [String]) -> PaneBlock {
        var title: String?
        for case .empty(let t, _) in blocks.map(\.kind) where t != nil { title = t; break }
        let names = machines.sorted()
        let note = names.isEmpty ? nil : "Looked on " + (names.count == 1 ? names[0]
            : names.dropLast().joined(separator: ", ") + " and " + names[names.count - 1]) + "."
        return PaneBlock(id: "group-empty", type: "empty", kind: .empty(title: title ?? "Nothing here", note: note))
    }
}

private extension PaneBlock {
    var isEmpty: Bool { if case .empty = kind { true } else { false } }
}
