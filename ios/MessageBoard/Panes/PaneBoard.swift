import SwiftUI

// A `board` pane (panes.md, "Boards"; MB-342): a tracker's board, translated by its extension into
// core's item fields, drawn by the same kanban as core's projects (KanbanView, ProjectBoard.swift).
// Its gestures go to the node as inputs (move, rank, open); a moved card goes to its new place at
// once and settles where the node's patch puts it, or springs back with the tool's reason.
// Shared with the Mac.

/// A board pane's content: `{project, states, items, groups}`, its items as core's cards.
struct PaneBoard: Hashable {
    struct Project: Hashable {
        var key: String?
        var title: String?
        /// the tool the board lives in (`linear`)
        var leadingTool: String?
    }

    /// One of the tool's own states, and the category it maps onto.
    struct State: Hashable {
        let name: String
        let category: String
    }

    var project: Project
    /// in the tool's order
    var states: [State]
    /// in the node's order, each id once; the item's `url` is its first link
    var items: [BoardV1.Item]
    /// sprints and milestones, as the node sent them
    var groups: JSONValue?

    init?(_ json: JSONValue) {
        guard let o = Self.object(json) else { return nil }
        let p = Self.object(o["project"]) ?? [:]
        project = Project(key: p["key"]?.string, title: p["title"]?.string, leadingTool: p["leading_tool"]?.string)
        let states: [State] = Self.array(o["states"]).compactMap { s in
            guard let name = Self.object(s)?["name"]?.string, let category = Self.object(s)?["category"]?.string else { return nil }
            return State(name: name, category: category)
        }
        self.states = states
        groups = o["groups"]
        var seen = Set<String>()
        items = Self.array(o["items"]).compactMap { v in
            guard let i = Self.object(v), let id = i["id"]?.string, !seen.contains(id) else { return nil }
            // a card needs a column: its category, else its state's
            let state = i["state"]?.string
            guard let category = i["category"]?.string ?? states.first(where: { $0.name == state })?.category else { return nil }
            seen.insert(id)
            return BoardV1.Item(category: category, createdAt: "", id: id, kind: i["kind"]?.string ?? "task",
                                level: i["level"]?.string ?? "task", links: i["url"]?.string.map { [$0] },
                                owner: i["owner"]?.string, parent: i["parent"]?.string, priority: i["priority"]?.string,
                                project: p["key"]?.string, rank: i["rank"]?.string ?? "", ready: true, ref: i["ref"]?.string,
                                revision: 0, sprint: i["sprint"]?.string,
                                state: state ?? ProjectColumn(rawValue: category)?.title ?? category,
                                target: i["target"]?.string, title: i["title"]?.string ?? "", updatedAt: "")
        }
    }

    private static func object(_ v: JSONValue?) -> [String: JSONValue]? {
        if case .object(let o) = v { return o }
        return nil
    }

    private static func array(_ v: JSONValue?) -> [JSONValue] {
        if case .array(let a) = v { return a }
        return []
    }
}

/// A board pane as the kanban's source: the node's content, with the moves made here shown early
/// until the node answers. Its cards, columns and order are worked out once per change.
@MainActor @Observable
final class PaneBoardSource: BoardSource {
    let pane: PaneSession
    /// how long a move shows early with no answer from the node, before it goes back
    @ObservationIgnored var patience: Duration = .seconds(10)

    /// A card moved here that the node hasn't answered yet: where it shows meanwhile.
    struct Early: Equatable {
        /// the state it went to, and that state's category
        var state: String?
        var category: String?
        /// put just before this card
        var before: String?
        /// the node's card when it was moved: the node changing it is its answer
        let was: BoardV1.Item
        /// which move, for its wait
        let move: Int
    }

    /// moves on with every move made here, and when one's wait runs out (what's early is kept apart,
    /// so working it out as the node answers doesn't draw again)
    private var version = 0
    @ObservationIgnored private var early: [String: Early] = [:]
    @ObservationIgnored private var moves = 0
    @ObservationIgnored private var seen = Seen(revision: -1, live: false)
    @ObservationIgnored private var decoded: (revision: Int, board: PaneBoard)?
    @ObservationIgnored private var laid: (key: Seen, version: Int, lanes: [ProjectColumn: [BoardV1.Item]])?

    private struct Seen: Equatable {
        let revision: Int
        let live: Bool
    }

    init(_ pane: PaneSession) {
        self.pane = pane
    }

    /// The node's board as it last sent it (a content that doesn't read leaves the last one that did).
    var board: PaneBoard? {
        let revision = pane.revision
        if let decoded, decoded.revision == revision { return decoded.board }
        guard let content = pane.content, let board = PaneBoard(content) else { return decoded?.board }
        decoded = (revision, board)
        return board
    }

    /// what shows early, by card (for tests)
    var shownEarly: [String: Early] {
        _ = version
        sync()
        return early
    }

    // MARK: BoardSource

    /// Each column a state maps onto, and any with cards; Triage only while something's in it.
    var columns: [ProjectColumn] {
        let mapped = Set(board?.states.map(\.category) ?? [])
        return ProjectColumn.allCases.filter { c in
            if c == .triage { return !cards(in: .triage).isEmpty }
            return mapped.isEmpty || mapped.contains(c.rawValue) || !cards(in: c).isEmpty
        }
    }

    func cards(in column: ProjectColumn) -> [BoardV1.Item] { lanes[column] ?? [] }

    func targets(for item: BoardV1.Item) -> [BoardTarget] {
        (board?.states ?? []).filter { $0.name != item.state }.map { BoardTarget(title: $0.name, to: $0.name) }
    }

    func state(of item: BoardV1.Item) -> String? {
        let column = ProjectColumn(rawValue: item.category)?.title ?? ""
        return item.state.caseInsensitiveCompare(column) == .orderedSame ? nil : item.state
    }

    func link(for item: BoardV1.Item) -> (title: String, url: URL)? {
        guard let url = item.links?.first.flatMap(URL.init(string:)) else { return nil }
        return ("Open in \(Self.toolName(board?.project.leadingTool))", url)
    }

    var takesInput: Bool { pane.phase.takesInput }

    var motion: Animation? { Self.motion }

    /// a card's glide to its new place, and its spring back
    static let motion = Animation.spring(duration: 0.4, bounce: 0.2)

    /// A drop on a column moves the card to that category's first state; on a card, it also goes just
    /// before that one.
    func drop(_ id: String, on column: ProjectColumn, before other: String?) -> Bool {
        guard takesInput, id != other, let board, let node = board.items.first(where: { $0.id == id }) else { return false }
        sync()
        let shown = early[id].flatMap(\.category) ?? node.category
        var inputs: [PaneInput] = []
        var e = Early(state: early[id]?.state, category: early[id]?.category, before: nil, was: node, move: moves + 1)
        if shown != column.rawValue {
            guard let state = board.states.first(where: { $0.category == column.rawValue }) else { return false }
            inputs.append(.move(item: id, to: state.name))
            e.state = state.name
            e.category = state.category
        }
        if let other {
            inputs.append(.rank(item: id, before: other))
            e.before = other
        }
        guard !inputs.isEmpty else { return false }                 // dropped where it already is
        inputs.forEach(pane.send)
        show(id, e)
        return true
    }

    /// "Move to" one of the tool's states, by name.
    func move(_ id: String, to target: BoardTarget) {
        guard takesInput, let board, let node = board.items.first(where: { $0.id == id }),
              let state = board.states.first(where: { $0.name == target.to }) else { return }
        sync()
        pane.send(.move(item: id, to: state.name))
        show(id, Early(state: state.name, category: state.category, before: nil, was: node, move: moves + 1))
    }

    func open(_ id: String) {
        pane.send(.open(item: id))
    }

    // MARK: early moves

    private func show(_ id: String, _ e: Early) {
        moves = e.move
        early[id] = e
        version += 1
        let patience = patience
        Task { [weak self] in
            try? await Task.sleep(for: patience)
            self?.expire(id, move: e.move)
        }
    }

    /// The node never answered that move: it goes back.
    private func expire(_ id: String, move: Int) {
        guard early[id]?.move == move else { return }
        early[id] = nil
        withAnimation(Self.motion) { version += 1 }
    }

    /// What the node said since last looked. A refusal takes back every move shown early (it can't
    /// say which input it refused), and so does the node going away; a card the node changed shows
    /// where the node put it.
    private func sync() {
        let now = Seen(revision: pane.revision, live: pane.phase.takesInput)
        guard now != seen else { return }
        defer { seen = now }
        guard !early.isEmpty else { return }
        if !now.live || pane.refusal != nil {
            early = [:]
            return
        }
        guard let board else { return }
        let nodes = Dictionary(board.items.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        for (id, e) in early {
            guard let node = nodes[id] else { early[id] = nil; continue }
            var e = e
            if node.state != e.was.state || node.category != e.was.category { e.state = nil; e.category = nil }
            if node.rank != e.was.rank { e.before = nil }
            early[id] = e.category == nil && e.before == nil ? nil : e
        }
    }

    /// Each column's cards: tasks by category and then rank, with what's early in its place.
    private var lanes: [ProjectColumn: [BoardV1.Item]] {
        let version = version
        sync()
        if let laid, laid.key == seen, laid.version == version { return laid.lanes }
        var lanes: [ProjectColumn: [(rank: String, at: Int, item: BoardV1.Item)]] = [:]
        for (at, node) in (board?.items ?? []).enumerated() where node.level == "task" {
            var item = node
            if let e = early[item.id], let state = e.state, let category = e.category {
                item.state = state
                item.category = category
            }
            guard let column = ProjectColumn(rawValue: item.category) else { continue }    // dropped, or unknown
            lanes[column, default: []].append((item.rank, at, item))
        }
        var out: [ProjectColumn: [BoardV1.Item]] = [:]
        for (column, cards) in lanes {
            var list = cards.sorted { ($0.rank, $0.at) < ($1.rank, $1.at) }.map(\.item)
            for (id, e) in early.sorted(by: { $0.value.move < $1.value.move }) {
                guard let other = e.before, let from = list.firstIndex(where: { $0.id == id }),
                      list.contains(where: { $0.id == other }) else { continue }
                let card = list.remove(at: from)
                list.insert(card, at: list.firstIndex { $0.id == other }!)
            }
            out[column] = list
        }
        laid = (seen, version, out)
        return out
    }

    static func toolName(_ tool: String?) -> String {
        switch tool?.lowercased() {
        case nil, "": "its tool"
        case "github": "GitHub"
        case "gitlab": "GitLab"
        case let t?: t.prefix(1).uppercased() + t.dropFirst()
        }
    }
}

/// A board pane on screen: core's kanban on the node's board. With the node away it's greyed, still
/// there to read, and says since when.
struct PaneBoardView: View {
    let pane: PaneSession

    var body: some View {
        PaneKanban(pane: pane).id(pane.id)
    }

    /// "as of 13:05 · mac-m4 is asleep" (a day before today names the day).
    static func away(asOf: Date?, machine: String?, now: Date = Date()) -> String {
        let who = "\(machine ?? "Its machine") is asleep"
        guard let asOf else { return who }
        let when = Calendar.current.isDate(asOf, inSameDayAs: now)
            ? Fmt.time(asOf)
            : asOf.formatted(.dateTime.day().month(.abbreviated).hour().minute())
        return "as of \(when) · \(who)"
    }
}

private struct PaneKanban: View {
    #if os(iOS)
    @Environment(\.horizontalSizeClass) private var sizeClass
    #endif
    @State private var source: PaneBoardSource
    @State private var page: ProjectColumn? = .todo
    /// the node's reason for the last move it refused, keyed so a second one shows anew
    @State private var refused: (text: String, revision: Int)?

    init(pane: PaneSession) {
        _source = State(initialValue: PaneBoardSource(pane))
    }

    private var pane: PaneSession { source.pane }

    private var wide: Bool {
        #if os(iOS)
        sizeClass == .regular
        #else
        true
        #endif
    }

    /// what the board shows while the node isn't there (nil: it is)
    private var away: String? {
        switch pane.phase {
        case .opening, .live: nil
        case .away(let asOf): PaneBoardView.away(asOf: asOf ?? pane.asOf, machine: pane.machine)
        case .closed(let why): why
        }
    }

    var body: some View {
        Group {
            if source.board != nil {
                KanbanView(source: source, wide: wide, page: $page)
                    .padding(.top, Space.s)                         // in a pane, with no bar above it
                    .saturation(away == nil ? 1 : 0)
                    .opacity(away == nil ? 1 : 0.55)
            } else {
                LoadingView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            if let away {
                Label(away, systemImage: "moon.zzz")
                    .font(.subheadline.weight(.medium))
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, Space.m).padding(.vertical, 6)
                    .background(.regularMaterial, in: Capsule())
                    .padding(.vertical, Space.xs)
                    .transition(.opacity)
                    .accessibilityIdentifier("pane-board-away")
            }
        }
        .overlay(alignment: .bottom) {
            if let refused {
                MoveToast(text: refused.text, tone: Tone.needsYou, action: nil) {
                    if self.refused?.revision == refused.revision { self.refused = nil }
                }
                .id(refused.revision)
            }
        }
        // the node's changes (a patch, a set, a refusal's snap-back) move cards rather than redraw them
        .animation(PaneBoardSource.motion, value: pane.revision)
        .animation(.easeInOut(duration: 0.25), value: away)
        .animation(.snappy(duration: 0.25), value: refused?.revision)
        .onChange(of: pane.refusal) { _, now in
            if let now { refused = (now, pane.revision) }
        }
        .task { await openAtWork() }
    }

    /// On the iPhone, open where the work is. The pager only follows a change of `page` once it's
    /// laid out, so it's set a beat later (as ProjectBoardView does).
    private func openAtWork() async {
        guard !wide, source.board != nil else { return }
        let start = source.atWork
        page = nil
        try? await Task.sleep(for: .milliseconds(80))
        page = start
    }
}
