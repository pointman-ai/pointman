import SwiftUI

// Tiles (the Mac's window, the iPad's panes) and core's layout kept as one (docs/dev/panes.md,
// "Layouts"; MB-342, MB-345, MB-290): what
// you change shows at once and is saved a moment later (a drag of a divider is one save, not fifty);
// a change from another of your apps or an agent comes as layout.updated, and the tiles glide to it,
// keeping the panels they can match. A change someone else made can be undone. With a core that has
// no layouts, the tiles stay this device's own, as before. Shared with the Mac.

/// What keeps a window's tiles: the Mac's Panels, the iPad's.
@MainActor
protocol TileTree: AnyObject {
    var tree: PanelNode { get }
    /// told after each change made here
    var changed: (() -> Void)? { get set }
    /// core's tree, the panels matched keeping their ids, with no `changed`
    func adopt(_ tree: PanelNode)
    /// told, whatever changed the tree, of the slots whose pane left it (PanelNode.panesLeft)
    var panesLeft: (([UUID]) -> Void)? { get set }
}

@MainActor
@Observable
final class LayoutSync {
    /// the last change another app or an agent made, until it's undone or dismissed: who, and the
    /// tiles before it
    private(set) var arranged: (by: String, before: PanelNode)?

    @ObservationIgnored private let panels: TileTree
    @ObservationIgnored private let model: AppModel
    @ObservationIgnored private var saving: Task<Void, Never>?
    /// what core has as this tab now, as far as this app knows: nothing to save if the tiles say the same
    @ObservationIgnored private var inCore: PaneLayout.Node?
    @ObservationIgnored private var started = false

    init(panels: TileTree, model: AppModel) {
        self.panels = panels
        self.model = model
        // a pane that leaves the tiles closes at once, a video pane's path with it (PaneHub.close)
        panels.panesLeft = { [weak model] slots in
            guard let hub = model?.paneHubFor?.hub else { return }
            for slot in slots { hub.close(slot) }
        }
    }

    private var terminal: (String) -> TerminalTarget? {
        { [model] id in model.terminals.first { $0.id.uuidString == id }?.target }
    }

    private var here: PaneLayout.Node { PanelLayoutBridge.node(panels.tree, terminal: terminal) }

    /// At launch: core's layout if it has one (the tiles kept on this Mac show meanwhile), else these
    /// tiles become it, unless `seeding` is off (a phone's lone stack, or an iPad's one empty panel,
    /// mustn't become the layout the Mac then follows).
    func start(seeding: Bool = true) async {
        guard !started, let api = model.api else { return }
        started = true
        panels.changed = { [weak self] in self?.changed() }
        // the launch's answer has it on the iPhone and iPad (AppModel.launchAnswer); the Mac asks for it
        let asked: PaneLayout?
        if AppModel.launches { asked = await model.launchAnswer()?.layout } else { asked = try? await api.paneLayout() }
        guard let l = asked else { return }
        model.paneLayout = l
        if l.version == 0 { if seeding { await save() } } else { follow(l, quietly: true) }
    }

    /// The tiles changed here: saved once they've settled.
    func changed() {
        saving?.cancel()
        saving = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(700))
            guard !Task.isCancelled else { return }
            await self?.save()
        }
    }

    func save() async {
        guard let api = model.api else { return }
        let node = here
        guard node != inCore else { return }
        var l = model.paneLayout ?? PaneLayout()
        l.front.root = node
        for _ in 0..<3 {
            guard let answer = try? await api.savePaneLayout(l) else { return }   // kept here; the next change tries again
            switch answer {
            case .saved(let saved):
                inCore = node
                model.paneLayout = saved
                return
            case .newer(let current):
                // saved first by another of your devices: what you just did here goes on top of it. By an
                // agent (an open_pane in the moment before this save): theirs shows, and Undo brings yours
                // back (shipwright, 5179 [5451]). None yet (version 0): this device has no layout of its own,
                // as when panes went per device and another device took the old one (panedev, 7235 [7416]),
                // so these tiles become it rather than an empty one emptying them
                if current.version == 0 {
                    l.version = 0
                } else if let me = model.me?.handle, current.updatedBy == me {
                    l = current
                    l.front.root = node
                } else {
                    model.paneLayout = current
                    follow(current)
                    return
                }
            }
        }
    }

    /// Core's layout moved on: the tiles glide to it. One made by someone other than you can be undone.
    func follow(_ l: PaneLayout, quietly: Bool = false) {
        let node = l.front.root
        guard node != here else {
            inCore = node
            return
        }
        // your own change on another of your devices that only picked other channels: which channel you're
        // reading stays per device (else the iPad would follow every click on the Mac)
        if !quietly, let me = model.me?.handle, l.updatedBy == me, Self.shape(node) == Self.shape(here) {
            inCore = node
            return
        }
        let before = panels.tree
        inCore = node
        withAnimation(.spring(duration: 0.35, bounce: 0.12)) {
            panels.adopt(PanelLayoutBridge.tree(node, reusing: before, terminal: terminal))
        }
        // only once you're known: before that, your own change from another app would read as someone else's
        if !quietly, let by = l.updatedBy, let me = model.me?.handle, by != me { arranged = (by, before) }
    }

    /// The tree without which channel each channel pane shows: the same layout, whatever's being read.
    static func shape(_ n: PaneLayout.Node) -> PaneLayout.Node {
        switch n {
        case .pane(let s) where s.kind == "channel":
            var raw = s.raw
            raw["channel"] = nil
            if raw["thread"] != nil { raw["thread"] = .bool(true) }     // a thread's panel, whichever post's it is
            return .pane(PaneLayout.Spec(raw))
        case .pane:
            return n
        case .split(let axis, let ratio, let children):
            return .split(axis: axis, ratio: ratio, children: children.map(shape))
        }
    }

    /// Undo: the tiles as they were before someone else's change, saved again.
    func undo() {
        guard let a = arranged else { return }
        arranged = nil
        withAnimation(.spring(duration: 0.35, bounce: 0.12)) { panels.adopt(a.before) }
        changed()
    }

    func dismiss() { arranged = nil }
}

/// "@cairn arranged your panes · Undo", for a few seconds after another app or an agent changed them.
struct ArrangedToast: View {
    let sync: LayoutSync

    var body: some View {
        if let a = sync.arranged {
            MoveToast(text: "@\(a.by) arranged your panes", tone: Tone.new, action: ("Undo", { sync.undo() })) { sync.dismiss() }
                .padding(.bottom, Space.l)
                .transition(.move(edge: .bottom).combined(with: .opacity))
                .task(id: a.by + "\(a.before.count)") {
                    try? await Task.sleep(for: .seconds(8))
                    withAnimation(.smooth) { sync.dismiss() }
                }
                .accessibilityIdentifier("arranged-toast")
        }
    }
}

extension AppModel {
    /// Shares this device's panes with your other devices that share, or gives it its own again (James,
    /// channel 7235 [7331]; off by default). Core moves it to that layout, which the tiles then show:
    /// another layout, so its version doesn't follow on from this one's. Says what went wrong, or nil.
    func sharePanes(_ on: Bool) async -> String? {
        guard let api, let device = paneLayout?.device else { return nil }
        do {
            _ = try await api.sharePanes(device: device.id, on)
            paneLayout = try await api.paneLayout()
            return nil
        } catch {
            return LoadFailure(error).message
        }
    }
}
