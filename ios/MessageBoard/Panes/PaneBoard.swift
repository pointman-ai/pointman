import SwiftUI

// A `board` pane (panes.md, "Boards"; MB-342): a tracker's board, translated by its extension into
// core's item fields, drawn by the same kanban as core's projects (KanbanView, ProjectBoard.swift).
// Its gestures go to the node as inputs (move, rank, open); a moved card goes to its new place at
// once and settles where the node's edit puts it, or springs back with the tool's reason.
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

    /// Someone in the tool (its `groups.people`): an item's `owner` is a `handle`.
    struct Person: Hashable, Identifiable {
        let handle: String
        let name: String
        /// an https URL
        let avatar: URL?
        var id: String { handle }

        var initials: String {
            let words = name.split(separator: " ").prefix(2)
            return words.compactMap(\.first).map(String.init).joined().uppercased()
        }
    }

    /// One of the tool's labels, with its colour (`#rrggbb`).
    struct Label: Hashable, Identifiable {
        let name: String
        let color: String?
        var id: String { name }
    }

    struct Sprint: Hashable, Identifiable {
        let id: String
        let name: String
    }

    /// A comment on a card (an `open`'s answer).
    struct Comment: Hashable {
        let author: String?
        let body: String
        let at: String?
    }

    /// What the board says about a card beyond core's item fields, with what an `open` adds.
    struct Detail: Hashable {
        var labels: [String] = []
        var estimate: Double?
        var createdAt: String?
        var updatedAt: String?
        /// markdown; nil until the card's been opened
        var body: String?
        var comments: [Comment]?
        var children: [String] = []
        var url: URL?
    }

    var project: Project
    /// in the tool's order
    var states: [State]
    /// in the node's order, each id once; the item's `url` is its first link
    var items: [BoardV1.Item]
    /// sprints and milestones, as the node sent them
    var groups: JSONValue?
    var people: [Person] = []
    var labels: [Label] = []
    var sprints: [Sprint] = []
    /// each item's own extras, by id
    var details: [String: Detail] = [:]
    /// each item as the node sent it, by id: what an edit is checked against
    var raw: [String: [String: JSONValue]] = [:]

    func person(_ handle: String?) -> Person? {
        guard let handle else { return nil }
        return people.first { $0.handle == handle }
    }

    init?(_ json: JSONValue) {
        guard let o = Self.object(json) else { return nil }
        let p = Self.object(o["project"]) ?? [:]
        project = Project(key: p["key"]?.string, title: p["title"]?.string, leadingTool: p["leading_tool"]?.string)
        let g = Self.object(o["groups"]) ?? [:]
        people = Self.array(g["people"]).compactMap { v in
            guard let x = Self.object(v), let handle = x["handle"]?.string else { return nil }
            return Person(handle: handle, name: x["name"]?.string ?? handle,
                          avatar: x["avatar"]?.string.flatMap(URL.init(string:)).flatMap { $0.scheme == "https" ? $0 : nil })
        }
        labels = Self.array(g["labels"]).compactMap { v in
            guard let x = Self.object(v), let name = x["name"]?.string else { return nil }
            return Label(name: name, color: x["color"]?.string)
        }
        sprints = Self.array(g["sprints"]).compactMap { v in
            guard let x = Self.object(v), let id = x["id"]?.string ?? x["id"]?.int.map(String.init) else { return nil }
            return Sprint(id: id, name: x["name"]?.string ?? id)
        }
        var details: [String: Detail] = [:]
        for v in Self.array(o["items"]) {
            guard let i = Self.object(v), let id = i["id"]?.string else { continue }
            raw[id] = i
            details[id] = Detail(labels: Self.array(i["labels"]).compactMap(\.string), estimate: i["estimate"]?.double,
                                 createdAt: i["created_at"]?.string, updatedAt: i["updated_at"]?.string,
                                 body: i["body"]?.string,
                                 comments: i["comments"].map { c in Self.array(c).compactMap { v in
                                     guard let x = Self.object(v), let body = x["body"]?.string else { return nil }
                                     return Comment(author: x["author"]?.string, body: body, at: x["at"]?.string)
                                 } },
                                 children: Self.array(i["children"]).compactMap(\.string),
                                 url: i["url"]?.string.flatMap(URL.init(string:)))
        }
        self.details = details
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
            return BoardV1.Item(id: id, level: i["level"]?.string ?? "task", kind: i["kind"]?.string ?? "task",
                                title: i["title"]?.string ?? "", state: state ?? ProjectColumn(rawValue: category)?.title ?? category,
                                category: category, ref: i["ref"]?.string, rank: i["rank"]?.string ?? "", ready: true,
                                priority: i["priority"]?.string, target: i["target"]?.string,
                                ownerRef: i["owner"]?.string.map(ItemRef.init), parentRef: i["parent"]?.string.map(ItemRef.init),
                                projectRef: p["key"]?.string.map(ItemRef.init), sprintRef: i["sprint"]?.string.map(ItemRef.init),
                                linkRefs: i["url"]?.string.map { [ItemRef($0)] } ?? [])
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

    func cards(in column: ProjectColumn) -> [BoardV1.Item] {
        settle()
        return addingCards(in: column) + (lanes[column] ?? [])
    }

    func targets(for item: BoardV1.Item) -> [BoardTarget] {
        (board?.states ?? []).filter { $0.name != item.state }.map { BoardTarget(title: $0.name, to: $0.name) }
    }

    func state(of item: BoardV1.Item) -> String? {
        if item.id.hasPrefix("adding:") { return "Adding…" }
        let column = ProjectColumn(rawValue: item.category)?.title ?? ""
        return item.state.caseInsensitiveCompare(column) == .orderedSame ? nil : item.state
    }

    func link(for item: BoardV1.Item) -> (title: String, url: URL)? {
        guard let url = item.linkStrings.first.flatMap(URL.init(string:)) else { return nil }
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

    /// the card shown in full (its detail comes as an edit putting it again); nil: none
    var opened: String?

    func open(_ id: String) {
        opened = id
        pane.send(.open(item: id))
    }

    func person(_ handle: String) -> PaneBoard.Person? { board?.person(handle) }

    var canCreate: Bool { takesInput }

    // MARK: edits, comments and new cards (patchbay, 5179 [6065]): each goes to the tool, shows here at
    // once, and settles as the tool answers (or goes, with its reason)

    /// a field sent and not yet answered, by card and field
    @ObservationIgnored private var sent: [String: [String: (value: JSONValue, at: Int)]] = [:]
    /// comments sent and not yet back, by card
    @ObservationIgnored private var saying: [String: [(body: String, at: Int)]] = [:]
    /// cards asked for and not yet on the board
    @ObservationIgnored private var adding: [(title: String, category: String, known: Set<String>, at: Int)] = []
    @ObservationIgnored private var asked = 0

    /// A card's field as it shows: what was just sent, else the node's.
    func field(_ id: String, _ name: String) -> JSONValue? {
        _ = version
        settle()
        if let s = sent[id]?[name] { return s.value }
        return board?.raw[id]?[name]
    }

    /// Changes one of a card's fields in the tool (`edit`).
    func edit(_ id: String, _ name: String, _ value: JSONValue) {
        guard takesInput, board?.raw[id] != nil, field(id, name) != value else { return }
        asked += 1
        sent[id, default: [:]][name] = (value, asked)
        pane.send(.edit(item: id, fields: [name: value]))
        changed(asked)
    }

    /// comments sent from here that the node hasn't shown yet
    func saying(on id: String) -> [String] {
        _ = version
        settle()
        return saying[id]?.map(\.body) ?? []
    }

    func comment(_ id: String, _ body: String) {
        let text = body.trimmingCharacters(in: .whitespacesAndNewlines)
        guard takesInput, !text.isEmpty else { return }
        asked += 1
        saying[id, default: []].append((text, asked))
        pane.send(.comment(item: id, body: text))
        changed(asked)
    }

    /// A new card in a column: the first of the tool's states that maps onto it.
    func create(_ title: String, in column: ProjectColumn) {
        let text = title.trimmingCharacters(in: .whitespacesAndNewlines)
        guard takesInput, !text.isEmpty, let board else { return }
        let state = board.states.first { $0.category == column.rawValue }?.name
        asked += 1
        adding.append((text, column.rawValue, Set(board.items.map(\.id)), asked))
        var fields: [String: JSONValue] = ["title": .string(text)]
        if let state { fields["state"] = .string(state) }
        pane.send(.create(fields: fields))
        changed(asked)
    }

    /// cards on their way, as placeholders in their column
    private func addingCards(in column: ProjectColumn) -> [BoardV1.Item] {
        adding.filter { $0.category == column.rawValue }.map { a in
            BoardV1.Item(id: "adding:\(a.at)", level: "task", kind: "task", title: a.title, state: "Adding…", category: a.category,
                         ready: true)
        }
    }

    private func changed(_ at: Int) {
        version += 1
        let patience = patience
        Task { [weak self] in
            try? await Task.sleep(for: patience * 2)
            self?.giveUp(at)
        }
    }

    /// The tool never answered: what was sent then shows as the node has it.
    private func giveUp(_ at: Int) {
        var any = false
        for (id, fields) in sent {
            for (name, s) in fields where s.at <= at { sent[id]?[name] = nil; any = true }
        }
        for (id, list) in saying where list.contains(where: { $0.at <= at }) { saying[id] = list.filter { $0.at > at }; any = true }
        if adding.contains(where: { $0.at <= at }) { adding.removeAll { $0.at <= at }; any = true }
        if any { withAnimation(Self.motion) { version += 1 } }
    }

    /// What the node said since: a field it now has as sent is settled; a comment it shows is in; a new
    /// card it has is on the board. A refusal takes everything sent back (it can't say which).
    private var settledAt = Seen(revision: -1, live: false)
    private func settle() {
        let now = Seen(revision: pane.revision, live: pane.phase.takesInput)
        guard now != settledAt else { return }
        defer { settledAt = now }
        if !now.live || pane.refusal != nil {
            sent = [:]; saying = [:]; adding = []
            return
        }
        guard let board else { return }
        for (id, fields) in sent {
            for (name, s) in fields where board.raw[id]?[name] == s.value { sent[id]?[name] = nil }
        }
        for (id, list) in saying {
            let shown = Set((board.details[id]?.comments ?? []).map(\.body))
            saying[id] = list.filter { !shown.contains($0.body) }
        }
        adding.removeAll { a in board.items.contains { !a.known.contains($0.id) && $0.title == a.title } }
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
    /// New card: in this column
    @State private var newIn: ProjectColumn?

    /// the card open in full, as `.sheet(item:)` wants it
    private struct Opened: Identifiable { let id: String }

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

    /// the machine the away pill says is asleep (nil: the pane's open, closed, or its machine isn't known)
    private var asleep: String? {
        if case .away = pane.phase { return pane.machine }
        return nil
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
                #if os(macOS)
                HStack(spacing: 0) {
                    kanban
                    if let id = source.opened {                     // the card beside the board, as a project's is
                        Rectangle().fill(.separator).frame(width: 1)
                        PaneCardView(source: source, id: id) { withAnimation(.snappy(duration: 0.2)) { source.opened = nil } }
                            .id(id)
                            .frame(minWidth: 340, idealWidth: 420, maxWidth: 520)
                            .transition(.move(edge: .trailing).combined(with: .opacity))
                    }
                }
                .animation(.snappy(duration: 0.2), value: source.opened)
                #else
                kanban
                    .sheet(item: Binding(get: { source.opened.map(Opened.init) }, set: { source.opened = $0?.id })) { o in
                        NavigationStack {
                            PaneCardView(source: source, id: o.id) { source.opened = nil }
                                .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { source.opened = nil } } }
                        }
                    }
                #endif
            } else {
                LoadingView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            if let away {
                let pill = Label(away, systemImage: "moon.zzz")
                    .font(.subheadline.weight(.medium))
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, Space.m).padding(.vertical, 6)
                    .background(.regularMaterial, in: Capsule())
                if let machine = asleep {                       // the machine it names opens (MB-660)
                    RefLink(Ref.machine(machine)) { pill }
                        #if os(macOS)
                        .help("Open \(MachineNames.shared.name(machine))")
                        #endif
                        .padding(.vertical, Space.xs)
                        .transition(.opacity)
                        .accessibilityIdentifier("pane-board-away")
                } else {
                    pill
                        .padding(.vertical, Space.xs)
                        .transition(.opacity)
                        .accessibilityIdentifier("pane-board-away")
                }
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
        // the node's changes (an edit, a set, a refusal's snap-back) move cards rather than redraw them
        .animation(PaneBoardSource.motion, value: pane.revision)
        .animation(.easeInOut(duration: 0.25), value: away)
        .animation(.snappy(duration: 0.25), value: refused?.revision)
        .onChange(of: pane.refusal) { _, now in
            if let now { refused = (now, pane.revision) }
        }
        .task { await openAtWork() }
        .sheet(item: $newIn) { column in
            PaneNewCard(source: source, column: column) { newIn = nil }
        }
    }

    private var kanban: some View {
        KanbanView(source: source, wide: wide, page: $page, onNew: { newIn = $0 })
            .padding(.top, Space.s)                         // in a pane, with no bar above it
            .saturation(away == nil ? 1 : 0)
            .opacity(away == nil ? 1 : 0.55)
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
