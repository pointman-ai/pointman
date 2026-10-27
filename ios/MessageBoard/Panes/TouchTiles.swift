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
            sides.keep(in: tree)                  // a tile on another thread closes the side thread in it
        }
    }
    private(set) var focused: UUID
    /// side threads open inside their thread's tile, and which half has the keys (James, thread 649 [18017]); never on
    /// the iPhone, whose side threads are pushed in
    private(set) var sides = InPanelSides()
    private(set) var closed: [ClosedPanel] = []
    /// panes an agent opened that you haven't looked at yet (the stack's badge), with who opened each
    private(set) var waiting: [UUID: String] = [:]
    /// an agent's pane to bring up now: you were in its thread when it opened (the stack shows it)
    var surfaced: UUID?
    /// the stack is up (the iPhone): over the tabs, the focused pane in front
    var stackShown = false
    /// one tile filling the tiles' room (Full screen in its menu, as the Mac's ⇧⌘↩); the others keep their places
    private(set) var zoomed: UUID?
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
            sides = saved.sides ?? InPanelSides()
            sides.keep(in: tree)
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
    /// The side thread with the keys: the focused tile's, a side thread's own or the side half of a thread's.
    var focusedSide: SideRef? {
        if let c = focusedPanel?.content, let thread = c.thread, let root = c.root { return SideRef(thread: thread, root: root) }
        return sides.onSide(focused) ? sides.side(in: focused) : nil
    }
    /// the panels in reading order: the stack's order
    var order: [Panel] { tree.leaves }
    var focusedIndex: Int { order.firstIndex { $0.id == focused } ?? 0 }

    // MARK: focus and threads

    /// A tile focused by a touch in one half of a split one: the keys to its side thread (`side`) or its thread.
    func focus(_ id: UUID, side: Bool) {
        guard tree.panel(id) != nil else { return }
        if sides.side(in: id) != nil, sides.onSide(id) != side {
            sides.setKeys(id, side: side)
            persist(quietly: true)
        }
        focus(id)
    }

    func focus(_ id: UUID) {
        guard tree.panel(id) != nil else { return }
        if waiting[id] != nil { waiting[id] = nil }
        guard id != focused else { return }
        take(id)
        if zoomed != nil { zoomed = id }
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
    /// A jump's thread (PostJump; James, thread 649 [14218]): as `show(thread:)`, every time, the same jump again too
    /// (its tile may have closed since); from its own side thread's tile (its root's line, a link to a post in the
    /// thread) the thread's tile, or a new one beside.
    func show(jump: PostJump) {
        if let inPanel = focusedSide, focusedPanel?.content?.isThread(jump.thread) == true, jump.root != inPanel.root {
            focus(focused, side: false)            // from the side half of its thread's tile: the thread's half
            return
        }
        if let side = focusedPanel?.content, side.root != nil, side.thread == jump.thread, jump.root != side.root {
            if let main = tree.leaves.first(where: { $0.content?.isThread(jump.thread) == true }) { focus(main.id) }
            else { open(.thread(jump.thread), from: focused) }
            return
        }
        show(thread: jump.thread)
    }

    func show(thread id: Int) {
        if focusedPanel?.content?.root != nil, focusedPanel?.content?.thread == id { return }   // its side thread's tile
        if let there = tree.leaves.first(where: { $0.content?.isThread(id) == true }) {
            focus(there.id)
            return
        }
        let content = focusedPanel?.content
        let target = content == nil || content?.isMainThread == true ? focused
            : tree.leaves.first { $0.content?.isMainThread == true }?.id ?? focused
        tree.set(target, content: .thread(id))
        paths[target] = nil
        if target != focused { take(target) }
        persist()
    }

    /// A project's board or the Roadmap, picked in the iPad's Projects (James, thread 2141 [15646], [16126]), as a thread
    /// picked in a list goes: the tile showing it, else in the focused tile while it holds a thread, a project or nothing
    /// yet, else in the first thread tile, else the focused one.
    func show(board content: PanelContent) {
        if let there = tree.leaves.first(where: { $0.content == content }) {
            focus(there.id)
            return
        }
        let now = focusedPanel?.content
        let target = now == nil || now?.isMainThread == true || now?.kind == .project ? focused
            : tree.leaves.first { $0.content?.isMainThread == true }?.id ?? focused
        tree.set(target, content: content)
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

    /// A post's side thread (docs/dev/replies.md), beside its thread inside the thread's own tile, which splits, as on the
    /// Mac (James, thread 649 [18017]): in place of the side thread there, with the keys. One moved to a tile of its own
    /// stays there, focused; with no tile on the thread, a tile of its own. In a stack (the iPhone, a narrow window) a
    /// pane of its own as before, the stack up on it.
    func openSide(_ ref: SideRef) {
        let content = PanelContent.side(ref.thread, root: ref.root)
        let main = focusedPanel?.content?.isThread(ref.thread) == true ? focusedPanel : tree.leaves.first { $0.content?.isThread(ref.thread) == true }
        if stacked {
            openPanel(ref)
            stackShown = true
        } else if let there = tree.leaves.first(where: { $0.content == content }) {
            focus(there.id)
        } else if let main {
            sides.show(ref, in: main.id)
            if zoomed != nil { zoomed = main.id }
            take(main.id)
            persist()
        } else {
            openPanel(ref)
        }
    }

    /// The focused tile's side thread (`panels.side_out`, its header's button) to a tile of its own, as side threads
    /// opened before (James, thread 649 [18017]): it stays open when its thread's tile moves on. False with none.
    @discardableResult func moveSideOut(_ id: UUID? = nil) -> Bool {
        let id = id ?? focused
        guard let ref = sides.side(in: id) else { return false }
        sides.close(id)
        openPanel(ref, from: id)
        return true
    }

    /// The side thread inside a tile closed (its ✕, ⌘W while it has the keys): the thread has the tile again.
    @discardableResult func closeSide(_ id: UUID? = nil) -> Bool {
        guard sides.close(id ?? focused) else { return false }
        persist()
        return true
    }

    /// A side thread in a tile of its own: the side tile its thread has open already (on this root now), else a new tile
    /// by the thread (`from`) where there's room. It takes the focus.
    private func openPanel(_ ref: SideRef, from id: UUID? = nil) {
        let content = PanelContent.side(ref.thread, root: ref.root)
        if let there = tree.leaves.first(where: { $0.content?.root != nil && $0.content?.thread == ref.thread }) {
            if there.content != content { set(there.id, content: content) }
            focus(there.id)
        } else {
            open(content, from: id ?? tree.leaves.first { $0.content?.isThread(ref.thread) == true }?.id)
        }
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

    /// The extensions manager (James, thread 9921 [12540]) on `listing`'s page (`publisher/id`: a
    /// pointman://extensions link), else Browse: the Extensions tile there is takes it, else a new one, in front (on
    /// the iPhone the stack comes up on it).
    func openExtensions(_ listing: String?) {
        if let listing { MarketplaceLinks.shared.ask(listing) }
        if let there = tree.leaves.first(where: { $0.content?.kind == .extensions }) {
            if listing != nil { set(there.id, content: PanelContent(kind: .extensions, listing: listing)) }
            focus(there.id)
        } else {
            newPane(PanelContent(kind: .extensions, listing: listing))
        }
        if stacked { stackShown = true }
    }

    /// Inbox, Needs you, Machines or Telemetry (James, thread 5179 [12954]): the Inbox tile showing it, brought forward,
    /// else a new one where there's room, in front (on the iPhone the stack comes up on it).
    func openList(_ list: PanelList) {
        if let there = tree.leaves.first(where: { $0.content?.shownList == list }) {
            focus(there.id)
        } else {
            newPane(.list(list))
        }
        if stacked { stackShown = true }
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

    /// This device's call (VOICE-16): the tile showing it takes the focus, else a new one beside its thread's tile, or
    /// where there's room; on the iPhone the stack comes up on it, full screen.
    func openCall(_ call: CallState) {
        if let there = tree.leaves.first(where: { $0.content?.pane?.raw["call"]?.string == call.id }) {
            focus(there.id)
        } else {
            open(PanelContent(kind: .pane, pane: .call(call)), from: tree.leaves.first { $0.content?.isThread(call.thread) == true }?.id)
        }
        if stacked { stackShown = true }
    }

    // MARK: splitting, closing, moving

    /// A tile opened with no side named (⌘D's New Panel, the "+" menu, a page): where PanelPlacement finds it the most room,
    /// from the focused tile (or `from`), as on the Mac. It takes the focus.
    func open(_ content: PanelContent?, from id: UUID? = nil) {
        let from = id.flatMap { tree.panel($0) != nil ? $0 : nil } ?? focused
        let place = PanelPlacement.place(content?.kind, from: from, in: tree, room: room, gap: Self.gap)
        split(place.panel, place.axis, before: false, content: content)
    }

    /// A kind picked on the ring a hold and a drag open on a tile (James, 12433 [12440]): a new tile of it beside
    /// that one, on its longer side where it fits (PanelPlacement), or that tile itself while it's asking what goes
    /// in it. On the iPhone the stack comes up on it.
    func open(_ content: PanelContent, beside id: UUID) {
        if let held = tree.panel(id), held.content == nil {
            set(id, content: content)
            focus(id)
        } else {
            open(content, from: id)
        }
        if stacked { stackShown = true }
    }

    /// Full screen, and back: the tile fills the tiles' room and takes the focus. One tile has nothing to fill.
    func toggleZoom(_ id: UUID? = nil) {
        let id = id ?? focused
        guard !isSingle, tree.panel(id) != nil else { zoomed = nil; return }
        zoomed = zoomed == id ? nil : id
        focus(id)
    }

    /// ⌘D, ⇧⌘D: a new panel beside the focused one (right, or below), asking what goes in it unless
    /// told; it takes the focus.
    func split(_ axis: PanelAxis, content: PanelContent? = nil) {
        split(focused, axis, before: false, content: content)
    }

    func split(_ id: UUID, _ axis: PanelAxis, before: Bool, content: PanelContent?) {
        let new = Panel(content: content)
        guard tree.split(id, axis, with: new, before: before) else { return }
        zoomed = nil
        take(new.id)
        persist()
    }

    /// ⌘W: the panel goes, and the one beside it grows into its room. The last one stays. The side thread inside the
    /// focused tile goes first while it has the keys.
    func close(_ id: UUID? = nil) {
        if id == nil, sides.onSide(focused) {
            closeSide()
            return
        }
        let id = id ?? focused
        let neighbours = PanelDirection.allCases.compactMap { tree.neighbour(of: id, $0) }
        let index = order.firstIndex { $0.id == id }
        guard let gone = tree.close(id) else { return }
        closed.append(gone)
        if closed.count > 20 { closed.removeFirst() }
        paths[id] = nil
        waiting[id] = nil
        if zoomed == id || tree.count == 1 { zoomed = nil }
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
        zoomed = nil
        take(last.panel.id)
        persist()
    }

    var canReopen: Bool { !closed.isEmpty }

    /// ⌥⌘ and an arrow. False when there's no panel that way. In a split tile, first to its other half that way (James,
    /// thread 649 [18017]); from a half, a tile beside takes the keys at its near half.
    @discardableResult
    func moveFocus(_ d: PanelDirection) -> Bool {
        if sides.side(in: focused) != nil, SideSplit.across(d, onSide: sides.onSide(focused), axis: sideAxis(focused)) {
            focus(focused, side: !sides.onSide(focused))
            return true
        }
        guard let next = tree.neighbour(of: focused, d) else { return false }
        if sides.side(in: next) != nil { sides.setKeys(next, side: d.axis == sideAxis(next) && !d.forward) }
        focus(next)
        return true
    }

    /// How a tile's side thread sits in it now: beside its thread, or under it in a narrow tile (SideSplit).
    func sideAxis(_ id: UUID) -> PanelAxis {
        let all = CGRect(origin: .zero, size: room)
        let frame = zoomed == id ? all : tree.frames(in: all, gap: Self.gap)[id] ?? all
        return SideSplit.axis(frame.size)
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
        zoomed = nil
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
        if let z = zoomed, tree.panel(z) == nil || tree.count == 1 { zoomed = nil }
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
        /// none in what was saved before side threads opened inside tiles
        var sides: InPanelSides? = nil
    }

    private func persist(quietly: Bool = false) {
        if !quietly { changed?() }
        if let data = try? JSONEncoder().encode(Saved(tree: tree, focused: focused, sides: sides)) { defaults.set(data, forKey: key) }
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
        #if os(iOS)
        // the iPad's sidebar, Today's rings and ⌘1/⌘3: the lists as tiles (James, thread 5179 [12954])
        model.openTile = { [weak self] tab in
            switch tab {
            case .needsYou: self?.openList(.needsYou)
            case .inbox: self?.openList(.inbox)
            case .mac: self?.openList(.machines)
            case .pinned: self?.openList(.pinned)
            case .workflows: self?.openList(.workflows)
            case .extensions: self?.openExtensions(nil)
            case .today, .board, .projects: break
            }
        }
        model.showBoard = { [weak self] board in self?.show(board: board) }      // the iPad's Projects (2141 [15646])
        model.openExtension = { [weak self] page in self?.openExtensions(page) }   // pointman://extension/ID (MB-660)
        #endif
        inThread = { [weak self, weak model] agent, beside in
            guard let self, let model else { return false }
            let viewing: Int?
            if self.stackShown {
                viewing = self.focusedPanel?.content?.kind == .thread ? self.focusedPanel?.content?.thread : nil
            } else {
                #if os(iOS)
                viewing = model.paths[model.listSheet ?? model.tab]?.last?.threadID      // a list's sheet is in front
                #else
                viewing = model.paths[model.tab]?.last?.threadID
                #endif
            }
            return Self.inAgentsThread(agent, beside: beside, viewing: viewing, present: viewing.flatMap { model.threadPresent[$0] } ?? [])
        }
    }
}

/// What fingers on a tile mean (James, thread 12433 [12440]): two pinching in close it, two moving together move
/// it, one held a moment and then dragged opens the ring of kinds (TileRing), and one held still is left to the
/// menu that's there (a post's, a terminal's selection, the tile's own). The recognizer
/// (Views/Tiles/TileGestures.swift) asks these as the fingers move; a scroll is a move before the hold.
enum TileGesture: Equatable {
    case pinch, move, ring

    /// how long one finger holds before a drag opens the ring
    static let hold: TimeInterval = 0.3
    /// how far it may drift while holding: further, sooner, and it's a scroll
    static let drift: CGFloat = 10
    /// how far it goes after the hold to open the ring
    static let ringAfter: CGFloat = 12
    /// how far two fingers go, closer, apart or together, before it's a pinch, a zoom or a move
    static let twoAfter: CGFloat = 16
    /// a pinch let go below this scale closes the tile; above, it springs back
    static let closeBelow: CGFloat = 0.66
    /// the least a pinched tile is drawn at
    static let least: CGFloat = 0.25

    enum Verdict: Equatable {
        /// it could still be either: wait for more
        case waiting
        /// not the tiles': leave it to what's under the fingers
        case fails
        case begins(TileGesture)
    }

    /// One finger, down `held` seconds and `moved` points from where it landed.
    static func one(held: TimeInterval, moved: CGFloat) -> Verdict {
        if held < hold { return moved > drift ? .fails : .waiting }
        return moved >= ringAfter ? .begins(.ring) : .waiting
    }

    /// Two fingers, `spread` apart now and `spread0` when the second landed, their middle `travel` points from where
    /// it was then. Closer is a pinch, further apart a zoom (what's under them, not the tile's), and together
    /// across a move: whichever leads once one passes `twoAfter`.
    static func two(spread0: CGFloat, spread: CGFloat, travel: CGFloat) -> Verdict {
        let closer = spread0 - spread
        if -closer > twoAfter && -closer > travel { return .fails }
        if closer > twoAfter && closer > travel { return .begins(.pinch) }
        if travel > twoAfter && travel >= abs(closer) { return .begins(.move) }
        return .waiting
    }

    /// The scale a pinched tile is drawn at: the fingers' spread now over at the start, never larger.
    static func scale(spread0: CGFloat, spread: CGFloat) -> CGFloat {
        guard spread0 > 0 else { return 1 }
        return min(1, max(least, spread / spread0))
    }

    /// Whether a pinch let go at `scale` closes the tile.
    static func closes(_ scale: CGFloat) -> Bool { scale < closeBelow }
}

/// The ring a hold and a drag open on a tile (James, 12433 [12440]): what a new tile can show, round the finger,
/// the first at the top and on clockwise. The slice the finger points to lights; let go on it and a tile of it
/// opens beside the held one; in the hub, nothing.
enum TileRing {
    struct Item: Hashable, Identifiable {
        let id: String
        let title: String
        let symbol: String
        let content: PanelContent
    }

    /// at most this many slices: the rest are in "What goes here?"
    static let most = 8
    static let radius: CGFloat = 120
    /// let go within this of the middle: nothing opens
    static let hub: CGFloat = 40

    /// The app's own kinds, then the extensions' panes a node runs now (as "What goes here?" lists them), up to `most`.
    static func items(kinds: [PanelKind], menu: [ExtensionPanes.MenuPane]) -> [Item] {
        let own = kinds.map { Item(id: "kind:\($0.rawValue)", title: $0.title, symbol: $0.symbol, content: PanelContent(kind: $0)) }
        let panes = menu.map { Item(id: "menu:\($0.id)", title: $0.title, symbol: PanelKind.pane.symbol,
                                    content: PanelContent(kind: .pane, pane: $0.spec)) }
        return Array((own + panes).prefix(most))
    }

    /// The slice of `count` the finger points to from the middle, `dx` right and `dy` down; nil in the hub.
    static func slice(dx: CGFloat, dy: CGFloat, count: Int) -> Int? {
        guard count > 0, (dx * dx + dy * dy).squareRoot() > hub else { return nil }
        let width = 2 * Double.pi / Double(count)
        // from the top, clockwise on screen (y runs down), the first slice centred on the top
        var a = atan2(Double(dy), Double(dx)) + .pi / 2 + width / 2
        a = a.truncatingRemainder(dividingBy: 2 * .pi)
        if a < 0 { a += 2 * .pi }
        return min(count - 1, Int(a / width))
    }

    /// The middle of slice `i` of `count`: radians clockwise from the right (screen angles), the first at the top.
    static func angle(_ i: Int, of count: Int) -> Double {
        -Double.pi / 2 + Double(i) * 2 * Double.pi / Double(max(1, count))
    }
}

extension Route {
    /// the thread it opens, if it's a thread
    var threadID: Int? {
        if case .thread(let id, _) = self { return id }
        return nil
    }
}
