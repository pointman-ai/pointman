import Foundation
import Observation
import SwiftUI

// The iPad's and iPhone's panes (MB-290, MB-342): the same tree of panels as the Mac's Tiles
// (PanelTree.swift), kept as your layout in core through LayoutSync. The iPad draws it as tiles
// (Views/Tiles/TilesView.swift); the iPhone, and an iPad window too narrow for tiles, draws it as a
// stack, one pane at a time in reading order, the focused one in front (Views/Tiles/PaneStackView.swift).
// A pane an agent opens shows at once in the tiles; in a stack it waits behind a badge unless you're in
// that agent's channel (docs/dev/panes.md, "Agents drive panes"). Plain values and rules, so the tests
// run it on its own (TouchTilesTests).

@MainActor
@Observable
final class TouchTiles: TileTree {
    private(set) var tree: PanelNode {
        didSet {
            let left = oldValue.panesLeft(for: tree)
            if !left.isEmpty { panesLeft?(left) }
            threads.keep(in: tree)                  // a tile on another channel closes the thread in it
        }
    }
    private(set) var focused: UUID
    /// threads open inside their channel's tile, and which half has the keys (James, channel 649 [18017]); never on
    /// the iPhone, whose threads are pushed in
    private(set) var threads = InPanelThreads()
    private(set) var closed: [ClosedPanel] = []
    /// panes an agent opened that you haven't looked at yet (the stack's badge), with who opened each
    private(set) var waiting: [UUID: String] = [:]
    /// an agent's pane to bring up now: you were in its channel when it opened (the stack shows it)
    var surfaced: UUID?
    /// the stack is up (the iPhone): over the tabs, the focused pane in front
    var stackShown = false
    /// one tile filling the tiles' room (Full screen in its menu, as the Mac's ⇧⌘↩); the others keep their places
    private(set) var zoomed: UUID?
    /// what each pane in the stack has opened on top of what it shows (files, profiles); the iPad's
    /// tiles open those over all the tiles, in the column's own stack
    var paths: [UUID: [Route]] = [:]

    /// the Channels pane's list, kept while a channel or a thread is open in its place (MB-1249)
    var channelsList = ChannelsPane.List.channels

    /// told after each change made here, so the layout in core follows (LayoutSync)
    @ObservationIgnored var changed: (() -> Void)?
    /// the slots whose pane a change took out (a tile closed, a channel put in its place, core's layout), so the
    /// pane closes (LayoutSync)
    @ObservationIgnored var panesLeft: (([UUID]) -> Void)?
    /// shown one at a time (the iPhone, a narrow iPad window), not as tiles
    @ObservationIgnored var stacked = false
    /// the tiles' room (TilesView's), for where a new one goes (PanelPlacement)
    @ObservationIgnored var room: CGSize = .zero
    /// One Rail's (OneRailView, MB-1150): the size every pane shows at, whatever its share of the tree
    @ObservationIgnored var slot: CGSize?
    /// One Rail's own way with the panel keys (OneRailView, MB-1150): true when it took the key. Its panes stand one
    /// over the other whatever the tree's shape, so focus, swap and resize go by what's on screen, not by the tree.
    @ObservationIgnored var railKeys: ((String) -> Bool)?
    /// the Duo: a call here has its pod, and its pane is the action view (CallPod.swift, VOICE-62)
    var callPodded = false
    /// this device is in this call, and it's on
    @ObservationIgnored var callOn: ((String) -> Bool)?
    /// the rail's: the action view gives its place to another pane
    @ObservationIgnored var railAway: ((UUID) -> Void)?
    /// between two tiles
    static let gap: CGFloat = 8
    /// who's signed in, and whether you're in this agent's channel now (`beside`: the channel its pane
    /// went next to, which core picks as the one the agent works in)
    @ObservationIgnored var me: () -> String? = { nil }
    @ObservationIgnored var inChannel: (_ agent: String, _ beside: Int?) -> Bool = { _, _ in false }

    @ObservationIgnored private let defaults: UserDefaults
    @ObservationIgnored private let key: String
    @ObservationIgnored private var kept: LayoutSync?

    /// v2: its panels name channels (v1's, an app from before the flatter board's, stays as it was). The tests run inside the
    /// app, with its settings: they keep their panels under a key of their own
    static let key = NSClassFromString("XCTestCase") == nil ? "panels.touch.v2" : "panels.touch.tests"

    init(defaults: UserDefaults = .standard, key: String = TouchTiles.key) {
        self.defaults = defaults
        self.key = key
        if let data = defaults.data(forKey: key), let saved = try? JSONDecoder().decode(Saved.self, from: data),
           saved.tree.panel(saved.focused) != nil {
            tree = saved.tree
            focused = saved.focused
            threads = saved.threads ?? InPanelThreads()
            threads.keep(in: tree)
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
    /// The thread with the keys: the focused tile's, a thread's own or the side half of a channel's.
    var focusedThread: ThreadRef? {
        if let c = focusedPanel?.content, let channel = c.channel, let root = c.root { return ThreadRef(channel: channel, root: root) }
        return threads.onThread(focused) ? threads.thread(in: focused) : nil
    }
    /// the panels in reading order: the stack's order
    var order: [Panel] { tree.leaves }
    var focusedIndex: Int { order.firstIndex { $0.id == focused } ?? 0 }

    // MARK: focus and channels

    /// A tile focused by a touch in one half of a split one: the keys to its thread (`side`) or its channel.
    func focus(_ id: UUID, thread: Bool) {
        guard tree.panel(id) != nil else { return }
        if threads.thread(in: id) != nil, threads.onThread(id) != thread {
            threads.setKeys(id, thread: thread)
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

    /// A channel picked in a list, a link or a notification: where it's open already, that panel; else
    /// the focused panel if it holds a channel (or nothing yet), else the first channel panel, else the
    /// focused one.
    /// A jump's channel (PostJump; James, channel 649 [14218]): as `show(channel:)`, every time, the same jump again too
    /// (its tile may have closed since); from its own thread's tile (its root's line, a link to a post in the
    /// channel) the channel's tile, or a new one beside.
    func show(jump: PostJump) {
        if let inPanel = focusedThread, focusedPanel?.content?.isChannel(jump.channel) == true, jump.root != inPanel.root {
            focus(focused, thread: false)            // from the side half of its channel's tile: the channel's half
            return
        }
        if let thread = focusedPanel?.content, thread.root != nil, thread.channel == jump.channel, jump.root != thread.root {
            if let main = tree.leaves.first(where: { $0.content?.isChannel(jump.channel) == true }) { focus(main.id) }
            else { open(.channel(jump.channel), from: focused) }
            return
        }
        show(channel: jump.channel)
    }

    func show(channel id: Int) {
        if focusedPanel?.content?.root != nil, focusedPanel?.content?.channel == id { return }   // its thread's tile
        if let there = tree.leaves.first(where: { $0.content?.isChannel(id) == true }) {
            focus(there.id)
            return
        }
        let content = focusedPanel?.content
        let target = content == nil || content?.isMainThread == true ? focused
            : tree.leaves.first { $0.content?.isMainThread == true }?.id ?? focused
        tree.set(target, content: .channel(id))
        paths[target] = nil
        if target != focused { take(target) }
        persist()
    }

    /// A project's board or the Roadmap, picked in the iPad's Projects (James, channel 2141 [15646], [16126]), as a channel
    /// picked in a list goes: the tile showing it, else in the focused tile while it holds a channel, a project or nothing
    /// yet, else in the first channel tile, else the focused one.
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

    /// A terminal opened outside the tiles (a machine's row, an agent's session from its channel, a question's card),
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

    /// A new pane from the "+" menu (James, channel 7235 [7239]): in the focused pane while it's empty, else
    /// by it where there's room, and in front (on the iPhone the stack comes up on it).
    func newPane(_ content: PanelContent) {
        if focusedPanel?.content == nil { set(focused, content: content) } else { open(content) }
        if stacked { stackShown = true }
    }

    /// A post's thread (docs/dev/replies.md), beside its channel inside the channel's own tile, which splits, as on the
    /// Mac (James, channel 649 [18017]): in place of the thread there, with the keys. One moved to a tile of its own
    /// stays there, focused; with no tile on the channel, a tile of its own. In a stack (the iPhone, a narrow window) a
    /// pane of its own as before, the stack up on it.
    func openThread(_ ref: ThreadRef) {
        let content = PanelContent.thread(ref.channel, root: ref.root)
        let main = focusedPanel?.content?.isChannel(ref.channel) == true ? focusedPanel : tree.leaves.first { $0.content?.isChannel(ref.channel) == true }
        if stacked {
            openPanel(ref)
            stackShown = true
        } else if let there = tree.leaves.first(where: { $0.content == content }) {
            focus(there.id)
        } else if let main {
            threads.show(ref, in: main.id)
            if zoomed != nil { zoomed = main.id }
            take(main.id)
            persist()
        } else {
            openPanel(ref)
        }
    }

    /// The focused tile's thread (`panels.side_out`, its header's button) to a tile of its own, as threads
    /// opened before (James, channel 649 [18017]): it stays open when its channel's tile moves on. False with none.
    @discardableResult func moveThreadOut(_ id: UUID? = nil) -> Bool {
        let id = id ?? focused
        guard let ref = threads.thread(in: id) else { return false }
        threads.close(id)
        openPanel(ref, from: id)
        return true
    }

    /// The thread inside a tile closed (its ✕, ⌘W while it has the keys): the channel has the tile again.
    @discardableResult func closeThread(_ id: UUID? = nil) -> Bool {
        guard threads.close(id ?? focused) else { return false }
        persist()
        return true
    }

    /// A thread in a tile of its own: the side tile its channel has open already (on this root now), else a new tile
    /// by the channel (`from`) where there's room. It takes the focus.
    private func openPanel(_ ref: ThreadRef, from id: UUID? = nil) {
        let content = PanelContent.thread(ref.channel, root: ref.root)
        if let there = tree.leaves.first(where: { $0.content?.root != nil && $0.content?.channel == ref.channel }) {
            if there.content != content { set(there.id, content: content) }
            focus(there.id)
        } else {
            open(content, from: id ?? tree.leaves.first { $0.content?.isChannel(ref.channel) == true }?.id)
        }
    }

    /// A web page from a link (James, channel 5404 [7152]), as on the Mac: in the page tile the focused channel
    /// opened before, else in a new one by it where there's room, which takes the focus.
    func openPage(_ url: URL) {
        let channel = focusedPanel?.content?.channel
        let content = PanelContent(kind: .page, channel: channel, url: url.absoluteString)
        if let there = tree.leaves.first(where: { $0.content?.kind == .page && $0.content?.channel == channel }) {
            set(there.id, content: content)
            focus(there.id)
            return
        }
        open(content)
    }

    /// The extensions manager (James, channel 9921 [12540]) on `listing`'s page (`publisher/id`: a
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

    /// Inbox, Needs you, Machines or Telemetry (James, channel 5179 [12954]): the Inbox tile showing it, brought forward,
    /// else a new one where there's room, in front (on the iPhone the stack comes up on it).
    func openList(_ list: PanelList) {
        if let there = tree.leaves.first(where: { $0.content?.shownList == list }) {
            focus(there.id)
        } else {
            newPane(.list(list))
        }
        if stacked { stackShown = true }
    }

    /// A sign-in's page, once its value is stored (James, Rota channel 8028): each page tile showing that link
    /// closes.
    func closePages(showing link: String) {
        for leaf in tree.leaves where leaf.content?.kind == .page && leaf.content?.url == link { close(leaf.id) }
    }

    func set(_ id: UUID, content: PanelContent?) {
        tree.set(id, content: content)
        persist()
    }

    /// This device's call (VOICE-16): the tile showing it takes the focus, else a new one beside its channel's tile, or
    /// where there's room; on the iPhone the stack comes up on it, full screen.
    func openCall(_ call: CallState) {
        if let there = tree.leaves.first(where: { $0.content?.pane?.raw["call"]?.string == call.id }) {
            focus(there.id)
        } else {
            // the Duo's pod comes up by itself; its action view never does (James, 125019)
            let was = focused
            defer { if callPodded { focus(was) } }
            open(PanelContent(kind: .pane, pane: .call(call)), from: tree.leaves.first { $0.content?.isChannel(call.channel) == true }?.id)
            if callPodded { return }
        }
        if stacked { stackShown = true }
    }

    /// The action view, from the pod or its icon.
    func showAction(_ id: UUID) {
        focus(id)
        if stacked { stackShown = true }
    }

    /// The action view goes from sight; the call goes on.
    func putAway(_ id: UUID) {
        if stacked { stackShown = false } else { railAway?(id) }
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

    /// ⌘W: the panel goes, and the one beside it grows into its room. The last one stays. The thread inside the
    /// focused tile goes first while it has the keys.
    ///
    /// The action view is only put away: the call's pane goes when you leave the call (`leaving`).
    func close(_ id: UUID? = nil, leaving: Bool = false) {
        if id == nil, threads.onThread(focused) {
            closeThread()
            return
        }
        let id = id ?? focused
        if !leaving, let panel = tree.panel(id), isAction(panel) { return putAway(id) }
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
    /// channel 649 [18017]); from a half, a tile beside takes the keys at its near half.
    @discardableResult
    func moveFocus(_ d: PanelDirection) -> Bool {
        if crossesSide(d) {
            focus(focused, thread: !threads.onThread(focused))
            return true
        }
        guard let next = tree.neighbour(of: focused, d) else { return false }
        if threads.thread(in: next) != nil {
            threads.setKeys(next, thread: sideFills(next) || (d.axis == sideAxis(next) && !d.forward))
        }
        focus(next)
        return true
    }

    /// Whether ⌥⌘ and an arrow go from the focused tile's half to its other half: not when its thread fills it.
    func crossesSide(_ d: PanelDirection) -> Bool {
        threads.thread(in: focused) != nil && !sideFills(focused)
            && ThreadSplit.across(d, onThread: threads.onThread(focused), axis: sideAxis(focused))
    }

    /// How a tile's thread sits in it now: beside its channel, or under it in a narrow tile (SideSplit).
    func sideAxis(_ id: UUID) -> PanelAxis { ThreadSplit.axis(sideSize(id)) }

    /// Whether a tile's thread fills it, over its channel (ThreadSplit.fills), as its ThreadSplitView last laid it out.
    func sideFills(_ id: UUID) -> Bool { threads.thread(in: id) != nil && filling.contains(id) }
    /// the tiles whose thread fills them, as ThreadSplitView lays them out
    @ObservationIgnored var filling: Set<UUID> = []

    private func sideSize(_ id: UUID) -> CGSize {
        if let slot { return slot }
        let all = CGRect(origin: .zero, size: room)
        return (zoomed == id ? all : tree.frames(in: all, gap: Self.gap)[id] ?? all).size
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
    /// comes to the front if you're in its channel, else it waits behind a badge.
    func adopt(_ new: PanelNode) {
        guard new != tree else { return }
        let had = Set(tree.leaves.map(\.id))
        tree = new
        if tree.panel(focused) == nil { take(tree.leaves.first { $0.content?.kind == .channel }?.id ?? tree.leaves[0].id) }
        if let z = zoomed, tree.panel(z) == nil || tree.count == 1 { zoomed = nil }
        let here = Set(tree.leaves.map(\.id))
        waiting = waiting.filter { here.contains($0.key) }
        paths = paths.filter { here.contains($0.key) }
        if let s = surfaced, !here.contains(s) { surfaced = nil }
        if stacked {
            for (panel, agent, beside) in Self.arrivals(in: tree, since: had, me: me()) {
                if inChannel(agent, beside) {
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
    /// who opened it and the channel just before it in reading order, which is where core puts an agent's
    /// pane (beside the channel it works in).
    static func arrivals(in tree: PanelNode, since had: Set<UUID>, me: String?) -> [(Panel, String, Int?)] {
        var out: [(Panel, String, Int?)] = []
        var lastChannel: Int?
        for p in tree.leaves {
            if !had.contains(p.id), let by = openedBy(p), by != me { out.append((p, by, lastChannel)) }
            if p.content?.kind == .channel, let t = p.content?.channel { lastChannel = t }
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
        /// none in what was saved before threads opened inside tiles
        var threads: InPanelThreads? = nil
    }

    private func persist(quietly: Bool = false) {
        if !quietly { changed?() }
        if let data = try? JSONEncoder().encode(Saved(tree: tree, focused: focused, threads: threads)) { defaults.set(data, forKey: key) }
    }
}

extension TouchTiles {
    /// Whether you're in an agent's channel: the channel you're looking at is the one its pane went beside,
    /// or the agent is there now (its face on the channel).
    static func inAgentsChannel(_ agent: String, beside: Int?, viewing: Int?, present: [Presence],
                               now: Double = Date().timeIntervalSince1970) -> Bool {
        guard let viewing else { return false }
        if viewing == beside { return true }
        return present.contains { $0.handle == agent && $0.until > now }
    }

    /// The iPad's columns, which have no terminal sheet: the terminal the app would show in it goes in a tile
    /// (placeTerminal), and a profile or file open over the tiles steps aside for it (SplitView).
    func placeShownTerminal(_ model: AppModel) {
        guard model.terminalShown else { return }
        model.terminalShown = false
        guard let session = model.terminal else { return }
        if !model.detailPath.isEmpty { model.detailPath = [] }
        placeTerminal(session.id.uuidString, target: session.target)
    }

    /// Hooks these panels up to the app: who you are, and where you are.
    func connect(_ model: AppModel) {
        me = { [weak model] in model?.me?.handle }
        // the iPad's sidebar, Today's rings and ⌘1/⌘3: the lists as tiles (James, channel 5179 [12954])
        model.openTile = { [weak self] tab in
            switch tab {
            case .needsYou: self?.openList(.needsYou)
            case .inbox: self?.openList(.inbox)
            case .mac: self?.openList(.machines)
            case .pinned: self?.openList(.pinned)
            case .workflows: self?.openList(.workflows)
            case .extensions: self?.openExtensions(nil)
            case .today, .board, .projects, .threads, .you: break
            }
        }
        model.showBoard = { [weak self] board in self?.show(board: board) }      // the iPad's Projects (2141 [15646])
        model.paneThread = { [weak self] in                                       // a fold to the tabs keeps it (MB-1164)
            guard let self else { return nil }
            if let c = focusedPanel?.content, let channel = c.channel, let root = c.root { return ThreadRef(channel: channel, root: root) }
            return threads.thread(in: focused)
        }
        model.frontPanePath = { [weak self] in                                   // the iPhone's pane in front (MB-1165)
            guard let self, self.stacked, self.stackShown else { return nil }
            let id = self.focused
            return Binding(get: { self.paths[id] ?? [] }, set: { self.paths[id] = $0 })
        }
        model.hideFrontPanes = { [weak self] in self?.stackShown = false }    // a link's other tab in front (MB-1165)
        model.openExtension = { [weak self] page in self?.openExtensions(page) }   // pointman://extension/ID (MB-660)
        inChannel = { [weak self, weak model] agent, beside in
            guard let self, let model else { return false }
            let viewing: Int?
            if self.stackShown {
                viewing = self.focusedPanel?.content?.kind == .channel ? self.focusedPanel?.content?.channel : nil
            } else {
                viewing = model.paths[model.listSheet ?? model.tab]?.last?.channelID      // a list's sheet is in front
            }
            return Self.inAgentsChannel(agent, beside: beside, viewing: viewing, present: viewing.flatMap { model.channelPresent[$0] } ?? [])
        }
    }
}

/// What fingers on a tile mean (James, channel 12433 [12440]): two pinching in close it, two moving together move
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
    /// the channel it opens, if it's a channel
    var channelID: Int? {
        if case .channel(let id, _) = self { return id }
        return nil
    }
}
