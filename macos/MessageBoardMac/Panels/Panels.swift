import Foundation
import Observation
import SwiftUI
import UniformTypeIdentifiers

/// The main window's panels (Tiles): its tree, the focused panel, a zoomed one, what was closed
/// (⇧⌘T) and the saved layouts (⌃1–9). Kept between launches. The focused panel's thread is the
/// Navigator's `thread`, so the list, the menus and ⌘J act on it as they did on the one thread.
@MainActor
@Observable
final class Panels: TileTree {
    private(set) var tree: PanelNode {
        didSet {
            let left = oldValue.panesLeft(for: tree)
            if !left.isEmpty { panesLeft?(left) }
            sides.keep(in: tree)                  // a panel on another thread closes the side thread in it
            if tree.count != count { count = tree.count }
        }
    }
    private(set) var focused: UUID
    /// side threads open inside their thread's panel, and which half has the keys (James, thread 649 [18017])
    private(set) var sides = InPanelSides()
    /// one panel filling the window (⇧⌘↩); the others keep their places
    var zoomed: UUID?
    /// ⌘ held a moment: every panel key shows over the panels
    var showingKeys = false
    /// a panel being dragged by its strip, and the half it would take (its own object, so only what
    /// draws the drag follows the pointer)
    let moving = PanelMove()
    private(set) var closed: [ClosedPanel] = []
    private(set) var layouts: [SavedLayout]
    /// the saved layout in use, by its index
    private(set) var current: Int?
    /// the thread panel focused last: where a thread picked in the list opens while another kind is focused
    private var lastThread: UUID?
    /// each page panel's web view, made when it's first drawn (its address is in the tree)
    @ObservationIgnored private var webPages: [UUID: OpenPage] = [:]

    /// told after each change, so the layout in core follows (LayoutSync)
    @ObservationIgnored var changed: (() -> Void)?
    /// the slots whose pane a change took out (a panel closed, a thread put in its place, another layout), so
    /// the pane closes (LayoutSync)
    @ObservationIgnored var panesLeft: (([UUID]) -> Void)?
    /// the panels' room (PanelsView's), for where a new one goes (PanelPlacement)
    @ObservationIgnored var room: CGSize = .zero

    /// The tests run inside the app, with its settings: they keep their panels under a key of their own
    static let key = NSClassFromString("XCTestCase") == nil ? "panels.window.v1" : "panels.window.tests"

    init() {
        if let data = UserDefaults.standard.data(forKey: Self.key),
           let saved = try? JSONDecoder().decode(Saved.self, from: data), saved.tree.panel(saved.focused) != nil {
            tree = saved.tree
            focused = saved.focused
            layouts = saved.layouts.isEmpty ? [SavedLayout.chat] : saved.layouts
            current = saved.current.flatMap { $0 < saved.layouts.count ? $0 : nil }
            sides = saved.sides ?? InPanelSides()
            sides.keep(in: tree)
        } else {
            let first = Panel(content: nil)
            tree = .leaf(first)
            focused = first.id
            layouts = [SavedLayout.chat]
            current = 0
        }
        lastThread = tree.leaves.first { $0.content?.isMainThread == true }?.id
        isSingle = tree.count == 1
        count = tree.count
    }

    /// how many panels: kept as isSingle is, so the split view (its panels up in the header) isn't evaluated again for
    /// each thread picked (VEL-2)
    private(set) var count = 1
    /// one panel: kept, not worked out from `tree`, since the Panels menu reads it (a menu that read the tree was
    /// rebuilt on every thread picked, which made clicks slow; 1018 [4469])
    private(set) var isSingle = true
    var focusedPanel: Panel? { tree.panel(focused) }
    /// The side thread with the keys: the focused panel's, a side thread's own panel or the side half of a thread's.
    var focusedSide: SideRef? {
        if let c = focusedPanel?.content, let thread = c.thread, let root = c.root { return SideRef(thread: thread, root: root) }
        return sides.onSide(focused) ? sides.side(in: focused) : nil
    }
    /// What the `several` keys go by: more than one panel, or one whose side thread has the keys (⌘W closes it)
    var several: Bool { !isSingle || sides.onSide(focused) }
    /// the window has drifted from the saved layout it's on (an amber dot on its name)
    var edited: Bool { current.map { layouts[$0].tree.shape != tree.shape } ?? false }

    // MARK: focus and threads

    /// A panel focused; `side`, a click or a key in one half of a split one: the keys to its side thread or its thread.
    func focus(_ id: UUID, side: Bool) {
        guard tree.panel(id) != nil else { return }
        if sides.side(in: id) != nil, sides.onSide(id) != side {
            sides.setKeys(id, side: side)
            if id == focused { persist(quietly: true) }
        }
        focus(id)
    }

    func focus(_ id: UUID) {
        guard tree.panel(id) != nil, id != focused else { return }
        focused = id
        if tree.panel(id)?.content?.isMainThread == true { lastThread = id }
        if zoomed != nil { zoomed = id }
        persist()
    }

    /// A thread picked in the list, Inbox, a link or ⌘K: where it's open already, that panel;
    /// else the focused panel if it holds a thread (or nothing yet), else the thread panel used last.
    func show(thread id: Int) {
        if focusedPanel?.content?.root != nil, focusedPanel?.content?.thread == id { return }   // its side thread's panel
        if let there = tree.leaves.first(where: { $0.content?.isThread(id) == true }) {
            focus(there.id)
            return
        }
        let content = focusedPanel?.content
        let target = content == nil || content?.isMainThread == true ? focused
            : lastThread.flatMap { tree.panel($0) != nil ? $0 : nil } ?? focused
        tree.set(target, content: .thread(id))
        focus(target)
        lastThread = target
        persist()
    }

    /// A project's board or the Roadmap, picked in the sidebar (James, thread 2141 [15646], [16126]), as a thread picked
    /// in the list goes: the panel showing it focused, else in the focused panel's place while that holds a thread, a
    /// project or nothing yet, else in the thread panel used last.
    func show(board content: PanelContent) {
        if let there = tree.leaves.first(where: { $0.content == content }) {
            focus(there.id)
            return
        }
        let now = focusedPanel?.content
        let target = now == nil || now?.isMainThread == true || now?.kind == .project ? focused
            : lastThread.flatMap { tree.panel($0) != nil ? $0 : nil } ?? focused
        tree.set(target, content: content)
        focus(target)
        persist()
    }

    /// The thread went away (a channel opened with none picked): with one panel, it's empty again.
    func clearThread() {
        guard isSingle, focusedPanel?.content?.kind == .thread else { return }
        tree.set(focused, content: nil)
        persist()
    }

    func set(_ id: UUID, content: PanelContent?) {
        tree.set(id, content: content)
        if content?.isMainThread == true { lastThread = id }
        persist()
    }

    // MARK: side threads

    /// A post's side thread (docs/dev/replies.md), beside its thread inside the thread's own panel, which splits (James,
    /// thread 649 [18017]): in place of the side thread there, with the keys. One moved to a panel of its own stays there,
    /// focused; with no panel on the thread, a panel of its own as before. It takes the focus.
    func openSide(_ ref: SideRef) {
        let content = PanelContent.side(ref.thread, root: ref.root)
        if let there = tree.leaves.first(where: { $0.content == content }) {
            if zoomed != nil { zoomed = there.id }
            focus(there.id)
            return
        }
        let main = focusedPanel?.content?.isThread(ref.thread) == true ? focusedPanel : tree.leaves.first { $0.content?.isThread(ref.thread) == true }
        guard let main else { return openPanel(ref) }
        sides.show(ref, in: main.id)
        if zoomed != nil { zoomed = main.id }
        if focused != main.id { focused = main.id; lastThread = main.id }
        persist()
    }

    /// The focused panel's side thread (`panels.side_out`, its header's button) to a panel of its own, as side threads
    /// opened before (James, thread 649 [18017]): it stays open when its thread's panel moves on. False with none.
    @discardableResult func moveSideOut(_ id: UUID? = nil) -> Bool {
        let id = id ?? focused
        guard let ref = sides.side(in: id) else { return false }
        sides.close(id)
        openPanel(ref, from: id)
        return true
    }

    /// The side thread inside a panel closed (its ✕, ⌘W while it has the keys): the thread has the panel again.
    @discardableResult func closeSide(_ id: UUID? = nil) -> Bool {
        guard sides.close(id ?? focused) else { return false }
        persist()
        return true
    }

    /// A side thread in a panel of its own: the side panel its thread has open already (on this root now), else a new
    /// panel by the thread (`from`) where there's room. It takes the focus.
    private func openPanel(_ ref: SideRef, from id: UUID? = nil) {
        let content = PanelContent.side(ref.thread, root: ref.root)
        if let there = tree.leaves.first(where: { $0.content?.root != nil && $0.content?.thread == ref.thread }) {
            if there.content != content { tree.set(there.id, content: content) }
            if zoomed != nil { zoomed = nil }
            focused = there.id
            persist()
            return
        }
        open(content, from: id ?? tree.leaves.first { $0.content?.isThread(ref.thread) == true }?.id)
    }

    // MARK: terminals

    /// A terminal opened outside its panels (a machine's row, an agent's session from its thread): an
    /// empty terminal panel takes it, else a new one where there's room (PanelPlacement; James, 4841 [4843]). It
    /// takes the focus, as any panel you open does (James, 649 [6610]).
    func placeTerminal(_ session: String) {
        guard !tree.leaves.contains(where: { $0.content?.session == session }) else { return }
        if let empty = tree.leaves.first(where: { $0.content?.kind == .terminal && $0.content?.session == nil }) {
            set(empty.id, content: PanelContent(kind: .terminal, session: session))
            focus(empty.id)
            return
        }
        open(PanelContent(kind: .terminal, session: session))
    }

    // MARK: pages

    /// A page from a link in a thread (James, 649 [4330]): in a new panel by the thread where there's room,
    /// or in the page panel that thread opened before (the new page in it). The page takes the focus (James,
    /// 649 [6610]: it stayed on the thread), as a panel opened any other way does. A sign-in's page is
    /// named for its extension (SignInPages).
    func openPage(_ url: URL, from thread: Int?) {
        let content = PanelContent(kind: .page, thread: thread, title: SignInPages.title(for: url.absoluteString),
                                   url: url.absoluteString)
        if let there = tree.leaves.first(where: { $0.content?.kind == .page && $0.content?.thread == thread }) {
            tree.set(there.id, content: content)
            webPages[there.id]?.show(url)
            if zoomed != nil { zoomed = nil }
            focus(there.id)
            persist()
            return
        }
        open(content, from: thread.flatMap { thread in tree.leaves.first { $0.content?.isThread(thread) == true }?.id })
    }

    // MARK: profiles, task cards, files

    /// A profile, a task's card, a file or a post's attachments (MB-737; James, thread 649 [27860]: no full-screen pages):
    /// the panel already showing it takes the focus, else a new one beside the one with the keys, or where there's room.
    /// It takes the focus.
    func show(_ content: PanelContent) {
        if let there = tree.leaves.first(where: { $0.content?.shows(content) == true }) {
            tree.set(there.id, content: content)       // a file at another place in it
            if zoomed != nil { zoomed = nil }
            focus(there.id)
            persist()
            return
        }
        open(content)
    }

    /// A sign-in's page, once its value is stored (James, Rota thread 8028): each page panel showing that
    /// link closes, as ⌘W would.
    func closePages(showing link: String) {
        for leaf in tree.leaves where leaf.content?.kind == .page && leaf.content?.url == link { close(leaf.id) }
    }

    /// Sign in yourself's pane, once it's saved or cancelled (EXT-156): each panel showing it closes, as ⌘W would, which
    /// ends its session on the machine.
    func closePanes(showing request: PaneRequest) {
        for leaf in tree.leaves where leaf.content?.kind == .pane {
            guard let raw = leaf.content?.pane?.raw, raw["extension"]?.string == request.ext, raw["open"]?.string == request.open,
                  raw["target"] == request.target else { continue }
            close(leaf.id)
        }
    }

    /// A page panel's web view: the same one while the panel stays, so it keeps its place.
    func webPage(_ panel: Panel) -> OpenPage? {
        if let open = webPages[panel.id] { return open }
        guard let address = panel.content?.url, let url = URL(string: address) else { return nil }
        let open = OpenPage(url: url)
        webPages[panel.id] = open
        return open
    }

    // MARK: extensions' panes

    /// An extension's pane for a link, beside the thread: the thread's pane of that extension takes it,
    /// else a new panel by it, where there's room.
    func openPane(_ request: PaneRequest, from thread: Int) {
        let content = PanelContent(kind: .pane, thread: thread,
                                   pane: .ext(request.ext, open: request.open, target: request.target, machine: request.machine))
        if let there = tree.leaves.first(where: { $0.content?.kind == .pane && $0.content?.thread == thread
                                                  && $0.content?.pane?.raw["extension"]?.string == request.ext }) {
            tree.set(there.id, content: content)
            if zoomed != nil { zoomed = nil }
            focus(there.id)
            persist()
            return
        }
        open(content, from: tree.leaves.first { $0.content?.isThread(thread) == true }?.id)
    }

    // MARK: calls

    /// This device's call (VOICE-16): the panel showing it takes the focus, else a new one beside its thread's panel,
    /// or where there's room.
    func openCall(_ call: CallState) {
        if let there = tree.leaves.first(where: { $0.content?.pane?.raw["call"]?.string == call.id }) {
            if zoomed != nil { zoomed = nil }
            focus(there.id)
            return
        }
        open(PanelContent(kind: .pane, pane: .call(call)), from: tree.leaves.first { $0.content?.isThread(call.thread) == true }?.id)
    }

    // MARK: the extensions manager

    /// The extensions manager (James, thread 9921 [12540]), on `listing`'s page (`publisher/id`: a
    /// pointman://extensions link), else Browse: the Extensions panel there is takes it, else a new one where there's
    /// room. It takes the focus.
    func openExtensions(_ listing: String?) {
        if let listing { MarketplaceLinks.shared.ask(listing) }
        if let there = tree.leaves.first(where: { $0.content?.kind == .extensions }) {
            if listing != nil { tree.set(there.id, content: PanelContent(kind: .extensions, listing: listing)) }
            if zoomed != nil { zoomed = nil }
            focus(there.id)
            persist()
            return
        }
        open(PanelContent(kind: .extensions, listing: listing))
    }

    /// An Inbox panel showing `list` (James, thread 5179 [12954]): the one showing it takes the focus, else a new one
    /// where there's room.
    func openList(_ list: PanelList) {
        if let there = tree.leaves.first(where: { $0.content?.shownList == list }) {
            if zoomed != nil { zoomed = nil }
            focus(there.id)
            persist()
            return
        }
        open(.list(list))
    }

    // MARK: splitting, closing, moving

    /// A panel opened with no side named (⌘D's New Panel, a terminal, a page, an extension's pane, Open in a
    /// Panel): where PanelPlacement finds it the most room, from `id` (the focused panel unless told), asking what
    /// goes in it unless told. It takes the focus.
    func open(_ content: PanelContent?, from id: UUID? = nil) {
        let place = PanelPlacement.place(content?.kind, from: id ?? focused, in: tree, room: room, gap: PanelsView.gap)
        split(place.panel, place.axis, before: false, content: content)
    }

    /// A new panel beside the focused one (right, or below), asking what goes in it unless told; it takes the focus.
    func split(_ axis: PanelAxis, content: PanelContent? = nil) {
        split(focused, axis, before: false, content: content)
    }

    func split(_ id: UUID, _ axis: PanelAxis, before: Bool, content: PanelContent?) {
        zoomed = nil
        let new = Panel(content: content)
        guard tree.split(id, axis, with: new, before: before) else { return }
        focused = new.id
        if content?.isMainThread == true { lastThread = new.id }
        persist()
    }

    /// Something dropped on a panel: an edge splits it that way, the middle opens it there.
    func drop(_ content: PanelContent, on id: UUID, _ zone: PanelDropZone) {
        if content.kind == .thread, let there = tree.leaves.first(where: { $0.content == content }), zone == .middle {
            focus(there.id)
            return
        }
        switch zone {
        case .middle:
            set(id, content: content)
            focus(id)
        case .edge(let d):
            split(id, d.axis, before: !d.forward, content: content)
        }
    }

    /// ⌘W: the panel goes, and the one beside it grows into the room. The last one stays. The side thread inside the
    /// focused panel goes first while it has the keys.
    func close(_ id: UUID? = nil) {
        if id == nil, sides.onSide(focused) {
            closeSide()
            return
        }
        let id = id ?? focused
        let neighbours = PanelDirection.allCases.compactMap { tree.neighbour(of: id, $0) }
        guard let gone = tree.close(id) else { return }
        webPages[id] = nil
        closed.append(gone)
        if closed.count > 20 { closed.removeFirst() }
        if zoomed == id { zoomed = nil }
        if focused == id { focused = gone.beside.flatMap { tree.panel($0) != nil ? $0 : nil } ?? neighbours.first ?? tree.leaves[0].id }
        persist()
    }

    /// ⇧⌘T: the last panel closed, back where it was.
    func reopen() {
        guard let last = closed.popLast() else { return }
        zoomed = nil
        tree.reopen(last, fallback: focused)
        focused = last.panel.id
        persist()
    }

    var canReopen: Bool { !closed.isEmpty }

    /// ⌘⌥ and an arrow. False when there's no panel that way (the key does what it did before). In a split panel, first
    /// to its other half that way (James, thread 649 [18017]); from a half, a panel beside takes the keys at its near half.
    @discardableResult
    func moveFocus(_ d: PanelDirection) -> Bool {
        if sides.side(in: focused) != nil, SideSplit.across(d, onSide: sides.onSide(focused), axis: sideAxis(focused)) {
            focus(focused, side: !sides.onSide(focused))
            return true
        }
        guard zoomed == nil, let next = tree.neighbour(of: focused, d) else { return false }
        if sides.side(in: next) != nil { sides.setKeys(next, side: d.axis == sideAxis(next) && !d.forward) }
        focus(next)
        return true
    }

    /// ⌘[ and ⌘]: the panel before or after the focused one, round from the last to the first, through a split one's
    /// thread then its side thread. A zoomed window shows that one zoomed instead.
    func focusNext(forward: Bool) {
        if sides.side(in: focused) != nil, sides.onSide(focused) != forward {
            focus(focused, side: forward)
            return
        }
        guard let next = tree.panel(after: focused, forward: forward) else { return }
        if sides.side(in: next) != nil { sides.setKeys(next, side: !forward) }
        focus(next)
    }

    /// How a panel's side thread sits in it now: beside its thread, or under it in a narrow panel (SideSplit).
    func sideAxis(_ id: UUID) -> PanelAxis {
        let all = CGRect(origin: .zero, size: room)
        let frame = zoomed == id ? all : tree.frames(in: all, gap: PanelsView.gap)[id] ?? all
        return SideSplit.axis(frame.size)
    }

    /// ⌃⇧⌘ and an arrow: the focused panel changes places with the one that way, and keeps the focus.
    @discardableResult
    func swap(_ d: PanelDirection) -> Bool {
        guard zoomed == nil, let other = tree.neighbour(of: focused, d) else { return false }
        tree.swap(focused, other)
        persist()
        return true
    }

    /// A panel dragged by its strip and let go on another's half (James, 5179 [5647]): it takes that half,
    /// its old slot closes, and it has the focus.
    func move(_ id: UUID, onto target: UUID, _ side: PanelDirection) {
        zoomed = nil
        guard tree.move(id, onto: target, side) else { return }
        focused = id
        if tree.panel(id)?.content?.isMainThread == true { lastThread = id }
        persist()
    }

    /// ⌃⌘ (or ⌥⇧⌘) and an arrow: the divider nearest the focused panel that way moves a step toward it.
    func resize(_ d: PanelDirection) {
        tree.resize(focused, d)
        persist()
    }

    /// A divider dragged, or (`done`) let go.
    func setRatio(at path: [Bool], _ ratio: Double, done: Bool = false) {
        tree.setRatio(at: path, ratio)
        if done { persist() }
    }

    /// ⌃⌘= (or ⌥⌘=), or a double-click on a divider: every panel an even share.
    func even() {
        tree.even()
        persist()
    }

    /// ⇧⌘↩: the focused panel fills the window, and back.
    func toggleZoom() {
        guard !isSingle else { return }
        zoomed = zoomed == nil ? focused : nil
    }

    // MARK: saved layouts

    /// ⇧⌘S: the window as it is, under this name (in a free slot, or over the one in use).
    func save(as name: String, replacing index: Int? = nil) {
        let layout = SavedLayout(name: name, tree: tree)
        if let index, index < layouts.count {
            layouts[index] = layout
            current = index
        } else if layouts.count < 9 {
            layouts.append(layout)
            current = layouts.count - 1
        }
        persist()
    }

    /// ⌃1–9: a saved layout. The panels it had come back as they were saved.
    func use(_ index: Int) {
        guard index < layouts.count else { return }
        let was = focusedPanel?.content?.thread
        zoomed = nil
        tree = layouts[index].tree
        current = index
        focused = tree.leaves.first { $0.content?.kind == .thread }?.id ?? tree.leaves[0].id
        // a panel saved empty (Chat's one) keeps the thread you were on
        if let was, let p = focusedPanel, p.content == nil || (p.content?.kind == .thread && p.content?.thread == nil) {
            tree.set(focused, content: .thread(was))
        }
        lastThread = tree.leaves.first { $0.content?.isMainThread == true }?.id
        persist()
    }

    func deleteLayout(_ index: Int) {
        guard index < layouts.count, layouts.count > 1 else { return }
        layouts.remove(at: index)
        if current == index { current = nil } else if let c = current, c > index { current = c - 1 }
        persist()
    }

    // MARK: kept between launches

    private struct Saved: Codable {
        let tree: PanelNode
        let focused: UUID
        let layouts: [SavedLayout]
        let current: Int?
        /// none in what was saved before side threads opened inside panels
        var sides: InPanelSides? = nil
    }

    /// Core's layout moved on (another of your apps, an agent): its tree, with the panels the bridge
    /// matched keeping their ids. Focus stays where it was if that panel's still there.
    func adopt(_ new: PanelNode) {
        guard new != tree else { return }
        tree = new
        if tree.panel(focused) == nil { focused = tree.leaves.first { $0.content?.kind == .thread }?.id ?? tree.leaves[0].id }
        if let z = zoomed, tree.panel(z) == nil { zoomed = nil }
        lastThread = tree.leaves.first { $0.content?.isMainThread == true }?.id
        persist(quietly: true)
    }

    private func persist(quietly: Bool = false) {
        if !quietly { changed?() }
        if (tree.count == 1) != isSingle { isSingle = tree.count == 1 }
        let saved = Saved(tree: tree, focused: focused, layouts: layouts, current: current, sides: sides)
        if let data = try? JSONEncoder().encode(saved) { UserDefaults.standard.set(data, forKey: Self.key) }
    }
}

/// A layout kept under a name: its tree and what's in each panel. Its picture is drawn from the tree.
struct SavedLayout: Codable, Hashable, Identifiable {
    var id = UUID()
    var name: String
    var tree: PanelNode

    /// the one there always is: one chat panel, the app as it was
    static var chat: SavedLayout { SavedLayout(name: "Chat", tree: .leaf(Panel(content: nil))) }
}

/// A thread being dragged (from a list, Inbox or a post) onto a panel. Its own type, so the reply
/// box and the thread's file drop don't take it.
extension UTType {
    static let pointmanThread = UTType(exportedAs: "ai.aurelio.messageboard.thread")
}

enum PanelDrag {
    /// For a list row's `.itemProvider`: the thread, as only a panel takes it.
    static func thread(_ id: Int) -> NSItemProvider {
        let provider = NSItemProvider()
        provider.registerDataRepresentation(forTypeIdentifier: UTType.pointmanThread.identifier, visibility: .ownProcess) { done in
            done(Data(String(id).utf8), nil)
            return nil
        }
        provider.suggestedName = "Thread \(id)"
        return provider
    }

    /// The thread in a drop, once it's read.
    static func thread(from providers: [NSItemProvider], _ done: @escaping @MainActor (Int) -> Void) {
        guard let p = providers.first(where: { $0.hasItemConformingToTypeIdentifier(UTType.pointmanThread.identifier) }) else { return }
        _ = p.loadDataRepresentation(forTypeIdentifier: UTType.pointmanThread.identifier) { data, _ in
            guard let data, let id = Int(String(decoding: data, as: UTF8.self)) else { return }
            Task { @MainActor in done(id) }
        }
    }
}

extension EnvironmentValues {
    /// This view is in the focused panel (always, with one panel): its reply box may take the keys.
    @Entry var panelFocused = true
    /// This view is one of several panels: its thread's title is on the panel's strip, not the window's.
    @Entry var inPanel = false
    /// how the panel's strip shows (`app.panes.bar`): `.always` is a strip above it, the rest leave it the panel's top
    @Entry var panelBar: AppConfig.Bar = .hidden
    /// several panels may go up into the window's header: nothing of the window's is over them there
    /// (the traffic lights are over the sidebar or the list, no terminal banner sits under the header)
    @Entry var panelsReachTop = false
}

extension View {
    /// The window's title, unless this is one of several panels (whose strip has it).
    func windowTitle(_ title: String, subtitle: String = "") -> some View { modifier(WindowTitle(title: title, subtitle: subtitle)) }
}

private struct WindowTitle: ViewModifier {
    @Environment(\.inPanel) private var inPanel
    let title: String?
    let subtitle: String

    func body(content: Content) -> some View {
        if inPanel || title == nil { content } else { content.navigationTitle(title ?? "").navigationSubtitle(subtitle) }
    }
}
