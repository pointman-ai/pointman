import SwiftUI

// A `blocks` pane drawn (docs/dev/panes.md, "Blocks, version 2"; MB-342): the blocks PaneBlocks.decode
// made of the node's content, in the app's own look (Tokens.swift), the same for every extension.
// Text is drawn as posts draw it, code and diffs in CodeBoxes.swift's boxes; inputs go to the node
// through `send`. What's shown early (a tab picked, a form being filled) is local to its block,
// kept until the node's content for that block changes; a `refused` snaps a picked tab back and says
// why under the block that sent it. With the node away (`enabled` false) it all greys and takes no
// input. Rings, checklists and the lists' cards and lines are Today's own looks (Today/TodayBlocks.swift),
// in panes too. In Today (`paneScrolls` false) a pane's blocks sit in Today's page, which scrolls. A pane that's one
// `waterfall` (a trace) gives it the whole pane, as it scrolls its own rows (PaneTraceView.swift).
// Shared with the Mac, iPhone and iPad.

struct PaneBlocksView: View {
    let blocks: [PaneBlock]
    /// false while the node is away: greyed, no inputs
    let enabled: Bool
    /// PaneSession's `revision`: with `refusal` set, its move is a refusal
    var revision = 0
    /// PaneSession's `refusal`: the node's reason for the last input it refused, until the next one
    var refusal: String? = nil
    /// PaneBlocks.decode's problems: blocks left out, for the extension's author
    var problems: [String] = []
    let send: (PaneInput) -> Void

    /// the block that sent the last input: a refusal is about it
    @State private var sender: String?
    @State private var refusals = 0
    /// the block waiting for the node's answer to its input, and how many answers there have been
    @State private var waiting: String?
    @State private var answers = 0
    @State private var answered: PaneRefusal?

    @Environment(\.paneScrolls) private var scrolls

    var body: some View {
        let traces = blocks.compactMap(\.compactTrace)
        Group {
            if scrolls, blocks.count == 1, problems.isEmpty, case .waterfall(let trace) = blocks[0].kind, !trace.compact {
                PaneTraceView(id: blocks[0].id, trace: trace, fills: true)      // the pane is the trace: its rows scroll, its header stays
                    .saturation(enabled ? 1 : 0)
                    .opacity(enabled ? 1 : 0.6)
            } else if scrolls, problems.isEmpty, let list = blocks.lazy.compactMap(\.traceList).first {
                // the trace navigator (EXT-70): Trace's Live pane, its compact waterfalls (or "Nothing running") then the list
                TraceNavigator(summaries: list.summaries, live: traces) { before in
                    sending(.more(block: list.id, before: PaneTime.text(before)))
                }
                .disabled(!enabled)
                .saturation(enabled ? 1 : 0)
                .opacity(enabled ? 1 : 0.6)
            } else if scrolls, !blocks.isEmpty, problems.isEmpty, traces.count == blocks.count {
                ScrollView { PaneTraceList(traces: traces).padding(Space.m) }                // the Live pane: a list of compact traces
                    .disabled(!enabled)
                    .saturation(enabled ? 1 : 0)
                    .opacity(enabled ? 1 : 0.6)
            } else if scrolls {
                ScrollView { content }
            } else {
                content
            }
        }
        .animation(.snappy(duration: 0.2), value: enabled)
        .environment(\.paneSend, sending)
        .environment(\.paneRefused, refusal.flatMap { reason in sender.map { PaneRefusal(block: $0, reason: reason, n: refusals) } })
        .environment(\.paneAnswered, answered)
        .onChange(of: revision) {
            if refusal != nil {
                refusals += 1
            } else if let block = waiting {
                // the node's content moved with no refusal: it took the input (a form clears; patchbay, 6117 [6164])
                answers += 1
                answered = PaneRefusal(block: block, reason: "", n: answers)
            }
            waiting = nil
        }
        .accessibilityIdentifier("pane-blocks")
    }

    private var content: some View {
        LazyVStack(alignment: .leading, spacing: Space.m) {
            ForEach(blocks) { PaneBlockView(block: $0) }
            if !problems.isEmpty { PaneProblems(problems: problems) }
        }
        .padding(scrolls ? Space.m : 0)
        .frame(maxWidth: .infinity, alignment: .leading)
        .disabled(!enabled)                                   // inside the scroll view: it still scrolls
        .saturation(enabled ? 1 : 0)
        .opacity(enabled ? 1 : 0.6)
    }

    /// Inputs go out only while the node is here, each noting its block for a refusal.
    private var sending: (PaneInput) -> Void {
        guard enabled else { return { _ in } }
        return { input in
            sender = input.block
            waiting = input.block
            send(input)
        }
    }
}

/// The node's reason for refusing a block's input; `n` moves with each refusal.
struct PaneRefusal: Hashable {
    let block: String
    let reason: String
    let n: Int
}

extension EnvironmentValues {
    /// where a pane's blocks send what's done in them (PaneBlocksView)
    @Entry var paneSend: (PaneInput) -> Void = { _ in }
    @Entry var paneRefused: PaneRefusal? = nil
    /// the node took a block's last input (its content moved with no refusal): `reason` is empty
    @Entry var paneAnswered: PaneRefusal? = nil
    /// a pane's blocks scroll by themselves; in Today they're part of its page
    @Entry var paneScrolls = true
    /// moves to put the typing in a checklist's add field (Today's New Todo)
    @Entry var checklistAdd = 0
    /// the extension and machine whose pane this is: a `credential` block opens that extension's form there
    @Entry var paneSource: PaneSource? = nil
    /// blocks in a post (PostComponents), not a pane: a table too wide for it scrolls sideways
    @Entry var paneInPost = false
    /// the post they're in: z on it opens its folded files (PostFolds, MB-685)
    @Entry var panePost: Int? = nil
}

struct PaneSource: Hashable {
    let ext: String
    let machine: String?
}

/// A `credential` block: an extension's credentials form (its manifest's `[[credentials]]`, MB-154), opened
/// in place in the pane (James, 12 Oct: one block any extension can use, so rota's accounts pane keeps its
/// own setup). Sign in when the form can, or paste a value; it's sealed on this device as /rota add's is. Once
/// it's in the vault the pane hears `tap` with the block's id and "added", so the extension can look again.
struct PaneCredential: View {
    @Environment(AppModel.self) private var model
    @Environment(\.paneSend) private var send
    @Environment(\.paneSource) private var source
    let id: String
    let form: String
    let title: String?
    let label: String?
    @State private var draft: SecretDraft?

    /// this extension's form, on the pane's machine if it has it
    private var found: ExtensionForm? {
        guard let source else { return nil }
        let theirs = model.extensionForms.filter { $0.ext == source.ext && $0.form.id == form }
        return theirs.first { $0.machine == source.machine } ?? theirs.first
    }

    /// "For linear on mac-m4": the extension and its machine each opening its page; no machine, no "on"
    static func whose(_ source: PaneSource) -> AttributedString {
        var names: [(name: String, url: URL?)] = [(name: source.ext, url: Ref.ext(source.ext))]
        if let machine = source.machine { names.append((name: machine, url: Ref.machine(machine))) }
        return RefLinks.linked(source.machine.map { "For \(source.ext) on \($0)" } ?? "For \(source.ext)", names)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: Space.xs) {
            if let f = found {
                if draft == nil {
                    Button {
                        var d = SecretDraft(form: f)
                        if let label, CredentialForm.validLabel(label) { d.label = label }
                        draft = d
                    } label: {
                        Label(title ?? "Add a \(f.form.title)", systemImage: "person.badge.key")
                    }
                    .inkButton()
                    .accessibilityIdentifier("pane-credential-\(id)")
                }
            } else {
                PaneEmpty(title: title ?? "Can't add one here yet",
                          note: "\(source?.machine ?? "Its machine") hasn't said what \(source?.ext ?? "the extension") needs yet.")
            }
            if let source {                                  // whose form it is, and where: each opens its page (MB-660)
                Text(Self.whose(source))
                    .font(.caption).foregroundStyle(.secondary)
            }
        }
        .secretForm($draft, onStored: { send(.tap(block: id, value: .string("added"))) })
    }
}

/// One block, and the node's reason when it refused this block's last input.
struct PaneBlockView: View {
    let block: PaneBlock
    @Environment(\.paneSend) private var send
    @Environment(\.paneRefused) private var refused
    @Environment(\.paneInPost) private var inPost

    var body: some View {
        VStack(alignment: .leading, spacing: Space.xs) {
            content
            if let refused, refused.block == block.id {
                Label(refused.reason, systemImage: "exclamationmark.triangle.fill")
                    .font(.caption).foregroundStyle(Tone.needsYou)
                    .accessibilityIdentifier("pane-refused-\(block.id)")
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    @ViewBuilder private var content: some View {
        switch block.kind {
        case .stack(let children, let axis, let gap):
            if block.isRingRow {
                PaneRingRow(rings: children, gap: gap.map { CGFloat($0) } ?? Space.l)    // Today's rings
            } else {
                PaneStack(children: children, axis: axis, gap: gap.map { CGFloat($0) } ?? Space.m)
            }
        case .tabs(let tabs, let selected):
            PaneTabs(id: block.id, tabs: tabs, selected: selected)
        case .text(let markdown):
            PaneMarkdown(text: markdown)
        case .heading(let text, let level, let subtitle):
            PaneHeading(text: text, level: level, subtitle: subtitle)
        case .stat(let label, let value, let delta, let tone):
            PaneStat(label: label, value: value, delta: delta, tone: tone)
        case .meter(let label, let value, let max, let tone, let note):
            PaneMeter(label: label, value: value, max: max, tone: tone, note: note)
        case .table(let columns, let rows, let tap):
            PostTable(table: MarkdownTable(header: columns.map(\.title), align: columns.map(\.cellAlign), rows: rows.map(\.cells)),
                      tap: tap ? { send(.tap(block: block.id, value: .string(rows[$0].id))) } : nil, scrolls: inPost)
        case .list(let items, let tap, let more, let limit, let style, let page):
            switch style {
            case .rows: PaneList(id: block.id, items: items, tap: tap, more: more, limit: limit, page: page)
            case .cards: PaneCardList(id: block.id, items: items, tap: tap, limit: limit)       // Today's Waiting on you
            case .lines: PaneLines(id: block.id, items: items, tap: tap, limit: limit)       // Today's Done today
            }
        case .ring(let ring):
            PaneRing(ring: ring)
        case .checklist(let checklist):
            PaneChecklist(id: block.id, checklist: checklist)
        case .chart(let spec):
            ChartCard(spec: spec)
        case .code(let code):
            PaneCode(code: code)
        case .diff(let files, _):
            PaneDiff(files: files)
        case .image(let file, let alt, let width):
            PaneImage(file: file, alt: alt, width: width.map { CGFloat($0) })
        case .timeline(let events):
            PaneTimeline(events: events)
        case .actions(let buttons):
            PaneActions(id: block.id, buttons: buttons)
        case .form(let fields, let submit):
            PaneForm(id: block.id, fields: fields, submit: submit)
        case .credential(let form, let title, let label):
            PaneCredential(id: block.id, form: form, title: title, label: label)
        case .empty(let title, let note):
            PaneEmpty(title: title, note: note)
        case .waterfall(let trace):
            PaneTraceView(id: block.id, trace: trace)
        case .traces(let summaries):
            TraceNavigator(summaries: summaries, live: []) { before in send(.more(block: block.id, before: PaneTime.text(before))) }
                .frame(minHeight: 420)
        case .unknown(let type):
            PaneEmpty(title: "Can't show this yet", note: "This app doesn't know “\(type)” blocks. An update may.")
        }
    }
}

extension PaneTone {
    var color: Color {
        switch self {
        case .needsYou: Tone.needsYou
        case .working: Tone.working
        case .warm: Tone.warm
        case .done: Tone.done
        case .highlight: Tone.highlight
        case .quiet: Color.secondary
        }
    }
}

private extension PaneBlock.Column {
    var cellAlign: MarkdownTable.Align {
        switch align?.lowercased() {
        case "center", "centre": .center
        case "trailing", "right", "end": .trailing
        default: .leading
        }
    }
}

/// A block's card: the theme's surface, its edge, the control radius (as code's boxes are).
private struct PaneCard: ViewModifier {
    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
        content
            .background(LookSurface(), in: shape)
            .overlay(shape.strokeBorder(LookEdge()))
            .clipShape(shape)
    }
}

/// Markdown as a post draws it: its text, tables and fenced code (PostSegments).
private struct PaneMarkdown: View {
    let text: String

    var body: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            ForEach(Array(PostSegments.split(text).enumerated()), id: \.offset) { _, part in
                switch part {
                case .text(let t): MessageText(text: t)
                case .table(let table): PostTable(table: table, rows: nil)
                case .code(let code): PostCode(code: code, lines: nil)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

// MARK: - containers

private struct PaneStack: View {
    let children: [PaneBlock]
    let axis: PaneBlock.Axis
    let gap: CGFloat

    var body: some View {
        if axis == .h, children.allSatisfy(\.isStat) {
            EvenRows(narrowest: PaneStat.narrowest, spacing: gap) {   // tiles side by side, wrapping where they don't fit
                ForEach(children) { PaneBlockView(block: $0) }
            }
        } else if axis == .h {
            ViewThatFits(in: .horizontal) {                     // a row where it fits, else a column
                HStack(alignment: .top, spacing: gap) {
                    ForEach(children) { PaneBlockView(block: $0) }
                }
                column
            }
        } else {
            column
        }
    }

    private var column: some View {
        VStack(alignment: .leading, spacing: gap) {
            ForEach(children) { PaneBlockView(block: $0) }
        }
    }
}

private extension PaneBlock {
    var isStat: Bool { if case .stat = kind { true } else { false } }
    /// a compact `waterfall`'s id and trace (EXT-55's Live pane is a list of them)
    var compactTrace: (id: String, trace: PaneTrace)? {
        if case .waterfall(let t) = kind, t.compact { (id, t) } else { nil }
    }
}

/// Tiles of one width in rows: as many to a row as fit at `narrowest` or wider, each stretched to fill it, and the rest
/// on the rows under (three stats across a phone's post, two and one on a narrower one; James, channel 649 [16405]).
struct EvenRows: Layout {
    let narrowest: CGFloat
    let spacing: CGFloat

    /// how many to a row, and each one's width, in `width`
    func columns(_ count: Int, in width: CGFloat?) -> (n: Int, width: CGFloat) {
        guard count > 0 else { return (1, 0) }
        guard let width, width.isFinite else { return (count, narrowest) }
        let n = max(1, min(count, Int(((width + spacing) / (narrowest + spacing)).rounded(.down))))
        return (n, max(0, (width - spacing * CGFloat(n - 1)) / CGFloat(n)))
    }

    private func heights(_ subviews: Subviews, n: Int, width: CGFloat) -> [CGFloat] {
        stride(from: 0, to: subviews.count, by: n).map { start in
            subviews[start..<min(start + n, subviews.count)].map { $0.sizeThatFits(ProposedViewSize(width: width, height: nil)).height }.max() ?? 0
        }
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let (n, w) = columns(subviews.count, in: proposal.width)
        let rows = heights(subviews, n: n, width: w)
        return CGSize(width: proposal.width.flatMap { $0.isFinite ? $0 : nil } ?? (w * CGFloat(n) + spacing * CGFloat(max(n - 1, 0))),
                      height: rows.reduce(0, +) + spacing * CGFloat(max(rows.count - 1, 0)))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let (n, w) = columns(subviews.count, in: bounds.width)
        var y = bounds.minY
        for (r, h) in heights(subviews, n: n, width: w).enumerated() {
            for c in 0..<n where r * n + c < subviews.count {
                subviews[r * n + c].place(at: CGPoint(x: bounds.minX + CGFloat(c) * (w + spacing), y: y), anchor: .topLeading,
                                          proposal: ProposedViewSize(width: w, height: h))
            }
            y += h + spacing
        }
    }
}

/// Tabs: picking one shows it at once and sends `select`; the node's `selected` wins once it changes,
/// and a refusal puts the node's back.
private struct PaneTabs: View {
    let id: String
    let tabs: [PaneBlock.Tab]
    let selected: String?
    @Environment(\.paneSend) private var send
    @Environment(\.paneRefused) private var refused

    /// the node's part of this block when a tab was picked here: the pick holds while that's unchanged
    private struct Basis: Equatable {
        let selected: String?
        let tabs: [String]
    }
    @State private var picked: (tab: String, basis: Basis)?

    var body: some View {
        let basis = Basis(selected: selected, tabs: tabs.map(\.id))
        let shown = (picked?.basis == basis ? picked?.tab : nil) ?? selected ?? tabs.first?.id
        VStack(alignment: .leading, spacing: Space.m) {
            ScrollView(.horizontal) {
                HStack(spacing: Space.l) {
                    ForEach(tabs) { tab in
                        let on = tab.id == shown
                        Button {
                            guard !on else { return }
                            picked = (tab.id, basis)
                            send(.select(block: id, value: tab.id))
                        } label: {
                            Text(tab.title).font(.callout.weight(on ? .semibold : .regular))
                                .padding(.vertical, Space.xs)
                                .overlay(alignment: .bottom) {
                                    if on { Rectangle().fill(Tone.working).frame(height: 2).offset(y: Space.xs) }
                                }
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .foregroundStyle(on ? .primary : .secondary)
                        .accessibilityAddTraits(on ? .isSelected : [])
                        .accessibilityIdentifier("pane-tab-\(id)-\(tab.id)")
                    }
                }
                .padding(.bottom, Space.xs)
            }
            .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
            .overlay(alignment: .bottom) { Divider() }
            if let tab = tabs.first(where: { $0.id == shown }) {
                VStack(alignment: .leading, spacing: Space.m) {
                    ForEach(tab.children) { PaneBlockView(block: $0) }
                }
                .id(tab.id)
            }
        }
        .onChange(of: refused) { _, r in if r?.block == id { picked = nil } }
    }
}

// MARK: - text and numbers

private struct PaneHeading: View {
    let text: String
    let level: Int
    let subtitle: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(text)
                .font(level == 1 ? .title2.weight(.bold) : level == 2 ? .title3.weight(.semibold) : .headline)
                .accessibilityAddTraits(.isHeader)
            if let subtitle {
                Text(subtitle).font(.subheadline).foregroundStyle(.secondary)
            }
        }
        .textSelection(.enabled)
    }
}

/// A tile: its label, its value large, and what changed in its tone. The trace's tiles too (PaneTraceView).
struct PaneStat: View {
    /// the narrowest a tile gets: a row of them wraps below it (EvenRows)
    static let narrowest: CGFloat = 96

    let label: String
    let value: String
    let delta: String?
    let tone: PaneTone?

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label).font(.caption).foregroundStyle(.secondary).lineLimit(1)
            Text(value).font(.title2.weight(.semibold)).monospacedDigit()
                .lineLimit(1).minimumScaleFactor(0.6)
            if let delta {
                Text(delta).font(.caption.weight(.medium)).monospacedDigit().foregroundStyle(tone?.color ?? .secondary)
            }
        }
        .padding(Space.m)
        .frame(minWidth: Self.narrowest, maxWidth: .infinity, alignment: .leading)
        .statusCard(tone?.color ?? Color.secondary, quiet: tone == nil || tone == .quiet)
        .accessibilityElement(children: .combine)
    }
}

/// A bar, as rota draws an account's 5 hours: its label, how full, and a note.
private struct PaneMeter: View {
    let label: String
    let value: Double
    let max: Double
    let tone: PaneTone?
    let note: String?

    var body: some View {
        let part = Swift.min(Swift.max(value / max, 0), 1)
        let color = tone?.color ?? Tone.working
        VStack(alignment: .leading, spacing: Space.xs) {
            HStack(alignment: .firstTextBaseline) {
                Text(label).font(.callout)
                Spacer(minLength: Space.s)
                Text("\(Int((part * 100).rounded()))%").font(.caption.monospacedDigit().weight(.medium)).foregroundStyle(color)
            }
            DotProgress(value: part, tone: color, meter: true)    // dots, not a bar (brand v1): a level
            if let note {
                Text(note).font(.caption).foregroundStyle(.secondary)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(label): \(Int((part * 100).rounded())) percent" + (note.map { ", \($0)" } ?? ""))
    }
}

// MARK: - rows

/// Rows: an icon or a face, a title and subtitle, a badge (or how long ago). A tap opens a row's `link`,
/// else with `tap` sends `tap`; what a row offers (`swipe`) is in its context menu, and its first is a
/// swipe on iOS. With `limit`, the first so many and "Show all N"; with `limit` and `page` too, the spawn roster's
/// pager instead (EXT-231): "Show N more", then pages of `page` with Previous and Next; with `more`, reaching the end
/// sends `scroll_end`, once for each length the list has.
private struct PaneList: View {
    let id: String
    let items: [PaneBlock.Item]
    let tap: Bool
    let more: Bool
    var limit: Int? = nil
    var page: Int? = nil
    @Environment(\.paneSend) private var send
    @Environment(\.openURL) private var openURL
    @Environment(\.isEnabled) private var enabled
    /// how many items there were when it last asked for more
    @State private var askedAt: Int?
    @State private var all = false
    /// paged (`page`): unfolded, and which page, from 0
    @State private var open = false
    @State private var at = 0
    /// a render's: a paged list opens unfolded at this page
    @Environment(\.spawnRosterPage) private var startPage

    /// `limit` and `page`, when it pages as a roster does (never with `more`, which loads as it scrolls)
    private var paged: (folded: Int, size: Int)? {
        guard let limit, let page, !more else { return nil }
        return (limit, page)
    }

    var body: some View {
        let shown = if let paged {
            Array(items[SpawnRoster.shown(items.count, open: open, page: at, folded: paged.folded, size: paged.size)])
        } else {
            all || more ? items : Array(items.prefix(limit ?? items.count))
        }
        VStack(alignment: .leading, spacing: Space.s) {
            LazyVStack(alignment: .leading, spacing: 0) {
                ForEach(shown) { item in
                    Group {
                        if item.link != nil || tap {
                            Button { open(item) } label: { row(item) }
                                .buttonStyle(.plain)
                        } else {
                            row(item)
                        }
                    }
                    .overlay(alignment: .bottom) { if item.id != shown.last?.id || more { Divider().padding(.leading, Space.m) } }
                    .contextMenu {
                        ForEach(enabled ? item.swipe : []) { a in
                            Button { send(.swipe(block: id, item: item.id, action: a.id)) } label: { Label(a.title, systemImage: TodayText.symbol(a.id)) }
                        }
                        RefMenuItems(Self.refs(item))                 // what its words name, and whose face it is (MB-660)
                    }
                    .modifier(SwipeToDone(on: enabled && !item.swipe.isEmpty, tint: item.swipe.first?.tone?.color ?? Tone.done,
                                          symbol: TodayText.symbol(item.swipe.first?.id ?? "")) {
                        if let first = item.swipe.first { send(.swipe(block: id, item: item.id, action: first.id)) }
                    })
                    .accessibilityIdentifier("pane-row-\(id)-\(item.id)")
                }
                if more {
                    MarkLoader().controlSize(.small)
                        .frame(maxWidth: .infinity).padding(Space.s)
                        .onAppear {
                            guard enabled, askedAt != items.count else { return }
                            askedAt = items.count
                            send(.scrollEnd(block: id))
                        }
                }
                if items.isEmpty && !more {
                    Text("Nothing here.").font(.callout).foregroundStyle(.secondary).padding(Space.m)
                }
            }
            .modifier(PaneCard())
            if let paged {
                RosterPager(count: items.count, folded: paged.folded, size: paged.size, open: $open, page: $at)
            } else if let limit, !more, items.count > limit {
                ShowAll(count: items.count, all: $all)
            }
        }
        .onAppear { if paged != nil, let startPage { open = true; at = startPage } }
    }

    private func open(_ item: PaneBlock.Item) {
        if let link = item.link.flatMap(URL.init(string:)) { openURL(link) }
        else if tap { send(.tap(block: id, value: .string(item.id))) }
    }

    /// What a row names, for its menu: its face's profile, then the links in its title and subtitle.
    @MainActor static func refs(_ item: PaneBlock.Item) -> [RefTarget] {
        (item.avatar.map { [RefTarget.member($0)] } ?? [])
            + RefTargets.links(in: RefText.attributed(item.title + (item.subtitle.map { "\n" + $0 } ?? "")))
    }

    private func row(_ item: PaneBlock.Item) -> some View {
        HStack(spacing: Space.m) {
            if let icon = item.icon {
                Image(systemName: icon).foregroundStyle(item.tone?.color ?? .secondary).frame(width: 20)
            } else if let face = item.avatar {
                RefLink(Ref.member(face)) { HandleAvatar(handle: face, size: 28) }   // their profile (MB-660)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(RefText.attributed(item.title)).font(.body).lineLimit(2)        // its refs and links (MB-660)
                if let subtitle = item.subtitle {
                    Text(RefText.attributed(subtitle)).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                }
                if let note = item.note {
                    Text(note).font(.caption).foregroundStyle(.tertiary).lineLimit(1)
                }
            }
            Spacer(minLength: Space.s)
            if let badge = item.badge {
                let color = item.tone?.color ?? .secondary
                Text(badge).font(.caption2.weight(.semibold).monospacedDigit()).foregroundStyle(color)
                    .padding(.horizontal, 6).padding(.vertical, 2)
                    .background(color.opacity(Fill.chip), in: Capsule())
            } else if let at = TodayText.date(item.at) {
                Text(Fmt.ago(at.timeIntervalSince1970)).font(.mono(.caption)).foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, Space.m).padding(.vertical, Space.s)
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
}

// MARK: - code, diffs, images, timelines

/// Code as a post's fenced code, or, with a path or lines to show, in a file's box (CodeBoxes.swift):
/// numbered from `start`, the lines picked out, a long file shown around them.
private struct PaneCode: View {
    let code: PaneBlock.Code

    var body: some View {
        if code.isFile {
            CodeFileBox(file: CodeFile(path: code.path ?? "", text: code.text, language: code.language, start: code.start),
                        lines: code.lines)
        } else {
            PostCode(code: CodeBlock(language: code.language, lines: code.text.components(separatedBy: "\n")))
        }
    }
}

/// Changed files, one after another, each in its box (CodeBoxes.swift): a long one starts folded (in a post, one
/// over 20 lines: MB-685), and a tap on any header folds or opens it (kept while the files are the same). z on its
/// post opens every folded one, or folds them again.
private struct PaneDiff: View {
    @Environment(\.paneInPost) private var inPost
    @Environment(\.panePost) private var post
    let files: [PaneBlock.DiffFile]
    @State private var flipped: (paths: [String], set: Set<String>)?

    var body: some View {
        let paths = files.map(\.path)
        let flips = flipped?.paths == paths ? flipped?.set ?? [] : []
        let opened = PostFolds.shared.isOpen(post)
        LazyVStack(alignment: .leading, spacing: Space.m) {
            ForEach(files) { f in
                CodeDiffBox(file: CodeFileDiff(path: f.path, previousPath: f.previousPath, status: f.status,
                                               additions: f.additions, deletions: f.deletions, patch: f.patch),
                            lines: f.lines,
                            folded: (UnifiedDiff.folds(f.lines.count, inPost: inPost) && !opened) != flips.contains(f.path)) {
                    var now = flips
                    if now.contains(f.path) { now.remove(f.path) } else { now.insert(f.path) }
                    withAnimation(.snappy(duration: 0.2)) { flipped = (paths, now) }
                }
            }
        }
        .onChange(of: opened) { flipped = nil }
    }
}

/// An image: a file on the board (`asset_12`, `file_12`) drawn as posts draw theirs, or a web image.
private struct PaneImage: View {
    /// a board file's number (`asset_12`, `file_12`, `12`); nil for a web image
    static func boardFile(_ file: String) -> Int? {
        Int(file.split(separator: "_").last.map(String.init) ?? file)
    }

    @Environment(AppModel.self) private var model: AppModel?
    let file: String
    let alt: String?
    let width: CGFloat?
    @State private var ref: FileRef?
    @State private var failed = false

    var body: some View {
        Group {
            if let url = Self.web(file) {
                AsyncImage(url: url) { phase in
                    switch phase {
                    case .success(let image): image.resizable().scaledToFit()
                    case .failure: missing
                    default: loading
                    }
                }
            } else if let ref = ref ?? Self.known[file] {
                let image = RemoteImage(file: ref, maxPixel: (width ?? 640) * 2, contentMode: .fit)
                    .aspectRatio(ref.aspect, contentMode: .fit)
                if let n = Self.boardFile(file) {            // the file, as a post's opens (MB-660)
                    RefLink(Ref.asset(n)) { image }
                } else {
                    image
                }
            } else if failed {
                missing
            } else {
                loading
            }
        }
        .frame(maxWidth: width ?? .infinity, alignment: .leading)
        .clipShape(RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(alt ?? "Image")
        .accessibilityAddTraits(.isImage)
        .task(id: file) { await load() }
    }

    private var loading: some View {
        Rectangle().fill(.quaternary).aspectRatio(16 / 9, contentMode: .fit)
            .overlay { MarkLoader().controlSize(.small) }
    }

    private var missing: some View {
        Label(alt ?? "The image didn't load", systemImage: "photo")
            .font(.caption).foregroundStyle(.secondary)
            .frame(maxWidth: .infinity, minHeight: 60)
            .background(.quaternary, in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
    }

    /// the files found so far, by the block's `file`, so a pane drawn again doesn't ask again
    @MainActor private static var known: [String: FileRef] = [:]

    private func load() async {
        guard Self.web(file) == nil, Self.known[file] == nil else { return }
        guard let n = Self.number(file), let api = model?.api else { failed = true; return }
        do {
            let version = try await api.asset(n).latest
            guard let found = version?.file("image") ?? version?.file("preview") ?? version?.thumb else { failed = true; return }
            Self.known[file] = found
            ref = found
        } catch {
            failed = true
        }
    }

    /// `asset_12`, `file_12` or `12`: the board's file 12.
    static func number(_ s: String) -> Int? {
        let digits = s.hasPrefix("asset_") ? s.dropFirst(6) : s.hasPrefix("file_") ? s.dropFirst(5) : Substring(s)
        return Int(digits)
    }

    /// An image on the web: http or https only.
    static func web(_ s: String) -> URL? {
        guard let url = URL(string: s), url.scheme == "https" || url.scheme == "http", url.host != nil else { return nil }
        return url
    }
}

/// A conversation: each event's who, what and when, and its words as a comment card (its byline on
/// the track's fill, as GitHub draws a comment).
private struct PaneTimeline: View {
    let events: [PaneBlock.Event]

    var body: some View {
        LazyVStack(alignment: .leading, spacing: Space.m) {
            ForEach(events) { e in
                if let words = e.markdown, !words.isEmpty {
                    VStack(alignment: .leading, spacing: 0) {
                        byline(e)
                            .padding(.horizontal, Space.s).padding(.vertical, 6)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(LookTrack())
                        PaneMarkdown(text: words).padding(Space.m)
                    }
                    .modifier(PaneCard())
                } else {
                    byline(e).padding(.horizontal, Space.s)
                }
            }
        }
    }

    private func byline(_ e: PaneBlock.Event) -> some View {
        let look = Self.look(e.kind)
        let who = e.who.map { Text($0).fontWeight(.semibold) + Text(" ") } ?? Text("")
        return HStack(spacing: Space.s) {
            Image(systemName: look.icon).foregroundStyle(look.tone?.color ?? .secondary)
            (who + Text(look.words).foregroundStyle(.secondary)).lineLimit(1)
            if let when = TodayText.date(e.at) {
                Text(Fmt.ago(when.timeIntervalSince1970)).foregroundStyle(.secondary)
                    .help(when.formatted(date: .abbreviated, time: .shortened))
            }
            Spacer(minLength: 0)
        }
        .font(.callout)
        .accessibilityElement(children: .combine)
    }

    /// An event's icon, tone and words by its kind; a kind it doesn't know is said as it is.
    static func look(_ kind: String?) -> (icon: String, tone: PaneTone?, words: String) {
        let kind = kind?.lowercased() ?? "comment"
        return switch kind {
        case "comment", "commented": ("text.bubble", nil, "commented")
        case "review", "reviewed": ("eye.circle", nil, "reviewed")
        case "approved", "approve": ("checkmark.circle.fill", .done, "approved")
        case "changes_requested": ("plusminus.circle.fill", .needsYou, "requested changes")
        case "commit", "pushed": ("smallcircle.filled.circle", nil, "pushed a commit")
        case "ci", "check", "checks": ("gearshape", nil, "ran checks")
        case "passed", "success": ("checkmark.circle", .done, "checks passed")
        case "failed", "failure": ("xmark.circle.fill", .needsYou, "checks failed")
        case "merged": ("arrow.triangle.merge", .working, "merged")
        case "closed": ("xmark.circle", nil, "closed")
        case "opened", "reopened": ("circle.circle", .done, kind)
        default: ("circle", nil, kind.replacingOccurrences(of: "_", with: " "))
        }
    }
}

// MARK: - inputs

/// Buttons (at most 6): a tap sends `tap` with the button's id, after its `confirm` is answered.
private struct PaneActions: View {
    let id: String
    let buttons: [PaneBlock.Button]
    @Environment(\.paneSend) private var send
    @State private var asking: PaneBlock.Button?

    var body: some View {
        FlowRow(spacing: Space.s) {
            ForEach(buttons) { b in
                Button(b.title) {
                    if b.confirm != nil { asking = b } else { send(.tap(block: id, value: .string(b.id))) }
                }
                .buttonStyle(.bordered)
                .tint(b.tone?.color)
                .accessibilityIdentifier("pane-button-\(id)-\(b.id)")
            }
        }
        .confirmationDialog(asking?.confirm ?? "", isPresented: Binding(get: { asking != nil }, set: { if !$0 { asking = nil } }),
                            titleVisibility: .visible) {
            if let asking {
                Button(asking.title, role: asking.tone == .needsYou ? .destructive : nil) {
                    send(.tap(block: id, value: .string(asking.id)))
                }
            }
            Button("Cancel", role: .cancel) {}
        }
    }
}

/// A form: what's typed stays here until the node changes the form; Submit sends every field's value
/// by its id. A `secret-ref` is a vault item's name, picked from the vault, never a secret.
private struct PaneForm: View {
    let id: String
    let fields: [PaneBlock.Field]
    let submit: String?
    @Environment(\.paneSend) private var send
    @Environment(\.paneAnswered) private var answered
    @Environment(\.paneRefused) private var refused
    @State private var edits: (basis: [PaneBlock.Field], values: [String: JSONValue])?
    /// submitted, and the node hasn't answered yet: taken, what was typed goes; refused, it stays to fix
    @State private var submitted = false

    var body: some View {
        VStack(alignment: .leading, spacing: Space.m) {
            ForEach(fields) { field in
                switch field.kind {
                case .toggle:
                    Toggle(field.label ?? field.id, isOn: Binding(get: { value(field)?.bool ?? false }, set: { set(field, .bool($0)) }))
                case .select:
                    Picker(field.label ?? field.id, selection: text(field)) {
                        if !field.choices.contains(where: { $0.value == text(field).wrappedValue }) {
                            Text("Choose…").tag(text(field).wrappedValue)
                        }
                        ForEach(field.choices, id: \.value) { Text($0.title).tag($0.value) }
                    }
                    .pickerStyle(.menu)
                case .secretRef:
                    PaneVaultPicker(label: field.label ?? field.id, names: field.choices.map(\.value), name: text(field))
                case .text, .number:
                    VStack(alignment: .leading, spacing: Space.xs) {
                        if let label = field.label { Text(label).font(.caption).foregroundStyle(.secondary) }
                        TextField(field.label ?? field.id, text: text(field))
                            .textFieldStyle(.roundedBorder)
                            .keyboardType(field.kind == .number ? .decimalPad : .default)
                        if field.kind == .number, !Self.isNumber(text(field).wrappedValue) {
                            Text("A number").font(.caption).foregroundStyle(Tone.needsYou)
                        }
                    }
                }
            }
            HStack {
                Spacer()
                Button(submit ?? "Submit") {
                    submitted = true
                    send(.submit(block: id, values: values))
                }
                    .inkButton()
                    .disabled(!fits)
                    .accessibilityIdentifier("pane-submit-\(id)")
            }
        }
        .padding(Space.m)
        .modifier(PaneCard())
        .onChange(of: answered) { _, a in
            guard submitted, a?.block == id else { return }
            submitted = false
            edits = nil                                         // taken: the box is empty for the next one
        }
        .onChange(of: refused) { _, r in if r?.block == id { submitted = false } }
    }

    private func value(_ f: PaneBlock.Field) -> JSONValue? {
        (edits?.basis == fields ? edits?.values[f.id] : nil) ?? f.value
    }

    private func set(_ f: PaneBlock.Field, _ v: JSONValue) {
        var values = edits?.basis == fields ? edits?.values ?? [:] : [:]
        values[f.id] = v
        edits = (fields, values)
    }

    /// A field as text: what's typed, or the node's value (a number as written).
    private func text(_ f: PaneBlock.Field) -> Binding<String> {
        Binding(get: {
            switch value(f) {
            case .string(let s): s
            case .number(let n): n == n.rounded() && abs(n) < 1e15 ? String(Int(n)) : String(n)
            default: ""
            }
        }, set: { set(f, .string($0)) })
    }

    private static func isNumber(_ s: String) -> Bool {
        let t = s.trimmingCharacters(in: .whitespaces)
        return t.isEmpty || Double(t) != nil
    }

    private var fits: Bool {
        fields.allSatisfy { $0.kind != .number || Self.isNumber(text($0).wrappedValue) }
    }

    /// Every field's value as its kind sends it: text, a choice's or vault item's name, true or false,
    /// a number; null where nothing's chosen.
    private var values: [String: JSONValue] {
        var out: [String: JSONValue] = [:]
        for f in fields {
            let s = text(f).wrappedValue
            switch f.kind {
            case .text: out[f.id] = .string(s)
            case .select, .secretRef: out[f.id] = s.isEmpty ? .null : .string(s)
            case .toggle: out[f.id] = .bool(value(f)?.bool ?? false)
            case .number: out[f.id] = Double(s.trimmingCharacters(in: .whitespaces)).map(JSONValue.number) ?? .null
            }
        }
        return out
    }
}

/// A `secret-ref` field: the vault's items by name (or the names the field offers), one picked. The
/// value never reaches the app; the node uses the item by its name.
private struct PaneVaultPicker: View {
    @Environment(AppModel.self) private var model: AppModel?
    let label: String
    /// the field's own choices; else the vault's items
    let names: [String]
    @Binding var name: String
    @State private var vault: [String] = []

    var body: some View {
        let options = names.isEmpty ? vault : names
        Picker(selection: $name) {
            if !options.contains(name) { Text(name.isEmpty ? "Choose…" : name).tag(name) }
            ForEach(options, id: \.self) { Text($0).tag($0) }
        } label: {
            Label(label, systemImage: "lock.fill")
        }
        .pickerStyle(.menu)
        .task {
            guard names.isEmpty, let api = model?.api, let items = try? await api.vault() else { return }
            vault = items.filter { $0.revokedAt == nil && !$0.expired }.map(\.name).sorted()
        }
    }
}

// MARK: - placeholders

private struct PaneEmpty: View {
    let title: String?
    let note: String?

    var body: some View {
        VStack(spacing: Space.xs) {
            Image(systemName: "tray").font(.title2).foregroundStyle(.tertiary)
            if let title { Text(title).font(.headline) }
            if let note { Text(note).font(.callout).foregroundStyle(.secondary).multilineTextAlignment(.center) }
        }
        .frame(maxWidth: .infinity)
        .padding(Space.l)
        .accessibilityElement(children: .combine)
    }
}

/// "2 blocks couldn't be shown", and why on a tap: for the extension's author.
struct PaneProblems: View {
    let problems: [String]
    @State private var open = false

    var body: some View {
        VStack(alignment: .leading, spacing: Space.xs) {
            Button {
                withAnimation(.snappy(duration: 0.2)) { open.toggle() }
            } label: {
                Label("\(problems.count) block\(problems.count == 1 ? "" : "s") couldn't be shown",
                      systemImage: open ? "chevron.down" : "chevron.right")
            }
            .buttonStyle(.plain)
            if open {
                ForEach(Array(problems.enumerated()), id: \.offset) { _, p in
                    Text(p).font(.mono(.caption)).textSelection(.enabled)
                }
            }
        }
        .font(.caption).foregroundStyle(.tertiary)
        .accessibilityIdentifier("pane-problems")
    }
}
