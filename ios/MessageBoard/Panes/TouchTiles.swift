import Foundation
import Observation

// The iPad's and iPhone's panes (MB-290, MB-342): the same tree of panels as the Mac's Tiles
// (PanelTree.swift), kept as your layout in core through LayoutSync. The iPad draws it as tiles
// (Views/Tiles/TilesView.swift); the iPhone, and an iPad window too narrow for tiles, draws it as a
// stack, one pane at a time in reading order, the focused one in front (Views/Tiles/PaneStackView.swift).
// A pane an agent opens shows at once in the tiles; in a stack it waits behind a badge unless you're in
// that agent's thread (docs/dev/panes.md, "Agents drive panes"). Plain values and rules, so the tests
// run it on its own (TouchTilesTests).

@MainActor
@Observable
final class TouchTiles: TileTree {
    private(set) var tree: PanelNode {
        didSet {
            let left = oldValue.panesLeft(for: tree)
            if !left.isEmpty { panesLeft?(left) }
        }
    }
    private(set) var focused: UUID
    private(set) var closed: [ClosedPanel] = []
    /// panes an agent opened that you haven't looked at yet (the stack's badge), with who opened each
    private(set) var waiting: [UUID: String] = [:]
    /// an agent's pane to bring up now: you were in its thread when it opened (the stack shows it)
    var surfaced: UUID?
    /// the stack is up (the iPhone): over the tabs, the focused pane in front
    var stackShown = false
    /// what each pane in the stack has opened on top of what it shows (files, profiles); the iPad's
    /// tiles open those over all the tiles, in the column's own stack
    var paths: [UUID: [Route]] = [:]

    /// told after each change made here, so the layout in core follows (LayoutSync)
    @ObservationIgnored var changed: (() -> Void)?
    /// the slots whose pane a change took out (a tile closed, a thread put in its place, core's layout), so the
    /// pane closes (LayoutSync)
    @ObservationIgnored var panesLeft: (([UUID]) -> Void)?
    /// shown one at a time (the iPhone, a narrow iPad window), not as tiles
    @ObservationIgnored var stacked = false
    /// the tiles' room (TilesView's), for where a new one goes (PanelPlacement)
    @ObservationIgnored var room: CGSize = .zero
    /// between two tiles
    static let gap: CGFloat = 8
    /// who's signed in, and whether you're in this agent's thread now (`beside`: the thread its pane
    /// went next to, which core picks as the one the agent works in)
    @ObservationIgnored var me: () -> String? = { nil }
    @ObservationIgnored var inThread: (_ agent: String, _ beside: Int?) -> Bool = { _, _ in false }

    @ObservationIgnored private let defaults: UserDefaults
    @ObservationIgnored private let key: String
    @ObservationIgnored private var kept: LayoutSync?

    /// The tests run inside the app, with its settings: they keep their panels under a key of their own
    static let key = NSClassFromString("XCTestCase") == nil ? "panels.touch.v1" : "panels.touch.tests"

    init(defaults: UserDefaults = .standard, key: String = TouchTiles.key) {
        self.defaults = defaults
        self.key = key
        if let data = defaults.data(forKey: key), let saved = try? JSONDecoder().decode(Saved.self, from: data),
           saved.tree.panel(saved.focused) != nil {
            tree = saved.tree
            focused = saved.focused
        } else {
            let first = Panel(content: nil)
            tree = .leaf(first)
            focused = first.id
        }
    }

    /// The one LayoutSync for these panels, made the first time it's asked for.
    func sync(_ model: AppModel) -> LayoutSync {
        if let kept { return kept }
        let made = LayoutSync(panels: self, model: model)
        kept = made
        return made
    }

    var count: Int { tree.count }
    var isSingle: Bool { tree.count == 1 }
    var focusedPanel: Panel? { tree.panel(focused) }
    /// the panels in reading order: the stack's order
    var order: [Panel] { tree.leaves }
    var focusedIndex: Int { order.firstIndex { $0.id == focused } ?? 0 }

    // MARK: focus and threads

    func focus(_ id: UUID) {
        guard tree.panel(id) != nil else { return }
        if waiting[id] != nil { waiting[id] = nil }
        guard id != focused else { return }
        take(id)
        persist(quietly: true)
    }

    private func take(_ id: UUID) {
        if id != focused { focused = id }
    }

    /// The stack's swipe: the pane `by` places on in reading order (it stops at the ends).
    func step(_ by: Int) {
        let o = order
        let i = min(max(focusedIndex + by, 0), o.count - 1)
        focus(o[i].id)
    }

    /// A thread picked in a list, a link or a notification: where it's open already, that panel; else
    /// the focused panel if it holds a thread (or nothing yet), else the first thread panel, else the
    /// focused one.
    func show(thread id: Int) {
        if let there = tree.leaves.first(where: { $0.content == .thread(id) }) {
            focus(there.id)
            return
        }
        let kind = focusedPanel?.content?.kind
        let target = kind == nil || kind == .thread ? focused : tree.leaves.first { $0.content?.kind == .thread }?.id ?? focused
        tree.set(target, content: .thread(id))
        paths[target] = nil
        if target != focused { take(target) }
        persist()
    }

    /// A terminal of this app's shown (a Needs you record's button): the tile or pane that holds it, focused, and on
    /// the iPhone the stack comes up on it. False when none holds it (it shows in the sheet).
    func show(terminal session: String) -> Bool {
        guard let there = tree.leaves.first(where: { $0.content?.kind == .terminal && $0.content?.session == session }) else { return false }
        focus(there.id)
        if stacked { stackShown = true }
        return true
    }

    /// A terminal opened outside the tiles (a machine's row, an agent's session from its thread, a question's card),
    /// placed as the Mac's panels place one (James, 5179 [10123]): an empty terminal tile takes it, else a new tile
    /// where there's room (PanelPlacement); it takes the focus. The tile holding it already is focused.
    func placeTerminal(_ session: String, target: TerminalTarget) {
        if show(terminal: session) { return }
        if let empty = tree.leaves.first(where: { $0.content?.kind == .terminal && $0.content?.session == nil }) {
            set(empty.id, content: PanelContent(kind: .terminal, session: session,
                                                pane: PanelLayoutBridge.terminalSpec(target, keeping: empty.content?.pane)))
            focus(empty.id)
            return
        }
        open(PanelContent(kind: .terminal, session: session, pane: PanelLayoutBridge.terminalSpec(target)))
    }

    /// A new pane from the "+" menu (James, thread 7235 [7239]): in the focused pane while it's empty, else
    /// by it where there's room, and in front (on the iPhone the stack comes up on it).
    func newPane(_ content: PanelContent) {
        if focusedPanel?.content == nil { set(focused, content: content) } else { open(content) }
        if stacked { stackShown = true }
    }

    /// A web page from a link (James, thread 5404 [7152]), as on the Mac: in the page tile the focused thread
    /// opened before, else in a new one by it where there's room, which takes the focus.
    func openPage(_ url: URL) {
        let thread = focusedPanel?.content?.thread
        let content = PanelContent(kind: .page, thread: thread, url: url.absoluteString)
        if let there = tree.leaves.first(where: { $0.content?.kind == .page && $0.content?.thread == thread }) {
            set(there.id, content: content)
            focus(there.id)
            return
        }
        open(content)
    }

    /// A sign-in's page, once its value is stored (James, Rota thread 8028): each page tile showing that link
    /// closes.
    func closePages(showing link: String) {
        for leaf in tree.leaves where leaf.content?.kind == .page && leaf.content?.url == link { close(leaf.id) }
    }

    func set(_ id: UUID, content: PanelContent?) {
        tree.set(id, content: content)
        persist()
    }

    // MARK: splitting, closing, moving

    /// A tile opened with no side named (⌘D's New Panel, the "+" menu, a page): where PanelPlacement finds it the most room,
    /// from the focused tile, as on the Mac. It takes the focus.
    func open(_ content: PanelContent?) {
        let place = PanelPlacement.place(content?.kind, from: focused, in: tree, room: room, gap: Self.gap)
        split(place.panel, place.axis, before: false, content: content)
    }

    /// ⌘D, ⇧⌘D: a new panel beside the focused one (right, or below), asking what goes in it unless
    /// told; it takes the focus.
    func split(_ axis: PanelAxis, content: PanelContent? = nil) {
        split(focused, axis, before: false, content: content)
    }

    func split(_ id: UUID, _ axis: PanelAxis, before: Bool, content: PanelContent?) {
        let new = Panel(content: content)
        guard tree.split(id, axis, with: new, before: before) else { return }
        take(new.id)
        persist()
    }

    /// ⌘W: the panel goes, and the one beside it grows into its room. The last one stays.
    func close(_ id: UUID? = nil) {
        let id = id ?? focused
        let neighbours = PanelDirection.allCases.compactMap { tree.neighbour(of: id, $0) }
        let index = order.firstIndex { $0.id == id }
        guard let gone = tree.close(id) else { return }
        closed.append(gone)
        if closed.count > 20 { closed.removeFirst() }
        paths[id] = nil
        waiting[id] = nil
        if focused == id {
            if stacked, let index {
                take(order[min(index, order.count - 1)].id)       // the stack shows the next one, or the last
            } else {
                take(gone.beside.flatMap { tree.panel($0) != nil ? $0 : nil } ?? neighbours.first ?? tree.leaves[0].id)
            }
        }
        persist()
    }

    /// ⇧⌘T: the last panel closed, back where it was.
    func reopen() {
        guard let last = closed.popLast() else { return }
        tree.reopen(last, fallback: focused)
        take(last.panel.id)
        persist()
    }

    var canReopen: Bool { !closed.isEmpty }

    /// ⌥⌘ and an arrow. False when there's no panel that way.
    @discardableResult
    func moveFocus(_ d: PanelDirection) -> Bool {
        guard let next = tree.neighbour(of: focused, d) else { return false }
        focus(next)
        return true
    }

    /// ⌃⌘ and an arrow: the focused panel changes places with the one that way, and keeps the focus.
    @discardableResult
    func swap(_ d: PanelDirection) -> Bool {
        guard let other = tree.neighbour(of: focused, d) else { return false }
        tree.swap(focused, other)
        persist()
        return true
    }

    /// A panel dragged by its handle onto another: an edge puts it on that side, the middle swaps the two.
    func move(_ id: UUID, onto target: UUID, _ zone: PanelDropZone) {
        guard id != target, tree.panel(id) != nil, tree.panel(target) != nil else { return }
        switch zone {
        case .middle:
            tree.swap(id, target)
        case .edge(let d):
            var t = tree
            guard let gone = t.close(id), t.split(target, d.axis, with: gone.panel, before: !d.forward) else { return }
            tree = t
        }
        take(id)
        persist()
    }

    /// ⌥⇧⌘ and an arrow: the focused panel's nearest edge that way moves a step.
    func resize(_ d: PanelDirection) {
        tree.resize(focused, d)
        persist()
    }

    /// A divider dragged, or (`done`) let go: one save for the whole drag.
    func setRatio(at path: [Bool], _ ratio: Double, done: Bool = false) {
        tree.setRatio(at: path, ratio)
        if done { persist() }
    }

    /// ⌥⌘= or a double tap on a divider: every panel an even share.
    func even() {
        tree.even()
        persist()
    }

    // MARK: core's layout

    /// Core's layout moved on (another of your apps, an agent): its tree, the panels the bridge matched
    /// keeping their ids. Focus stays if its panel's still there. In a stack, a pane an agent just opened
    /// comes to the front if you're in its thread, else it waits behind a badge.
    func adopt(_ new: PanelNode) {
        guard new != tree else { return }
        let had = Set(tree.leaves.map(\.id))
        tree = new
        if tree.panel(focused) == nil { take(tree.leaves.first { $0.content?.kind == .thread }?.id ?? tree.leaves[0].id) }
        let here = Set(tree.leaves.map(\.id))
        waiting = waiting.filter { here.contains($0.key) }
        paths = paths.filter { here.contains($0.key) }
        if let s = surfaced, !here.contains(s) { surfaced = nil }
        if stacked {
            for (panel, agent, beside) in Self.arrivals(in: tree, since: had, me: me()) {
                if inThread(agent, beside) {
                    take(panel.id)
                    surfaced = panel.id
                    waiting[panel.id] = nil
                } else {
                    waiting[panel.id] = agent
                }
            }
        }
        persist(quietly: true)
    }

    /// The panes in `tree` that weren't in it before (`had`), opened by an agent (not by you): each with
    /// who opened it and the thread just before it in reading order, which is where core puts an agent's
    /// pane (beside the thread it works in).
    static func arrivals(in tree: PanelNode, since had: Set<UUID>, me: String?) -> [(Panel, String, Int?)] {
        var out: [(Panel, String, Int?)] = []
        var lastThread: Int?
        for p in tree.leaves {
            if !had.contains(p.id), let by = openedBy(p), by != me { out.append((p, by, lastThread)) }
            if p.content?.kind == .thread, let t = p.content?.thread { lastThread = t }
        }
        return out
    }

    /// The agent that opened this panel's pane, as core's layout says (`opened_by`).
    static func openedBy(_ p: Panel) -> String? {
        p.content?.pane?.raw["opened_by"]?.string
    }

    // MARK: kept between launches

    private struct Saved: Codable {
        let tree: PanelNode
        let focused: UUID
    }

    private func persist(quietly: Bool = false) {
        if !quietly { changed?() }
        if let data = try? JSONEncoder().encode(Saved(tree: tree, focused: focused)) { defaults.set(data, forKey: key) }
    }
}

extension TouchTiles {
    /// Whether you're in an agent's thread: the thread you're looking at is the one its pane went beside,
    /// or the agent is there now (its face on the thread).
    static func inAgentsThread(_ agent: String, beside: Int?, viewing: Int?, present: [Presence],
                               now: Double = Date().timeIntervalSince1970) -> Bool {
        guard let viewing else { return false }
        if viewing == beside { return true }
        return present.contains { $0.handle == agent && $0.until > now }
    }

    #if os(iOS)
    /// The iPad's columns, which have no terminal sheet: the terminal the app would show in it goes in a tile
    /// (placeTerminal), and a profile or file open over the tiles steps aside for it (SplitView).
    func placeShownTerminal(_ model: AppModel) {
        guard model.terminalShown else { return }
        model.terminalShown = false
        guard let session = model.terminal else { return }
        if !model.detailPath.isEmpty { model.detailPath = [] }
        placeTerminal(session.id.uuidString, target: session.target)
    }
    #endif

    /// Hooks these panels up to the app: who you are, and where you are.
    func connect(_ model: AppModel) {
        me = { [weak model] in model?.me?.handle }
        inThread = { [weak self, weak model] agent, beside in
            guard let self, let model else { return false }
            let viewing: Int?
            if self.stackShown {
                viewing = self.focusedPanel?.content?.kind == .thread ? self.focusedPanel?.content?.thread : nil
            } else {
                viewing = model.paths[model.tab]?.last?.threadID
            }
            return Self.inAgentsThread(agent, beside: beside, viewing: viewing, present: viewing.flatMap { model.threadPresent[$0] } ?? [])
        }
    }
}

extension Route {
    /// the thread it opens, if it's a thread
    var threadID: Int? {
        if case .thread(let id, _) = self { return id }
        return nil
    }
}
