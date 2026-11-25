import SwiftUI

// The thread pane as Tiles (Panels.swift): every panel drawn in its room from the tree, the
// dividers between them to drag, a thread dragged onto an edge splits it, and a panel picked up by its
// strip moves to the half of another it's let go on. With one panel there's
// no chrome: it's the thread pane as it always was. The panels are drawn flat, keyed by their ids,
// so splitting or closing one leaves the others' threads, scroll and drafts as they were.

struct PanelsView: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    @Environment(\.panelsReachTop) private var reachTop
    @State private var dropTarget: PanelDropTarget?
    /// a divider being dragged: its split's path and the split's share, shown in a pill
    @State private var dragging: (path: [Bool], ratio: Double)?

    private var panels: Panels { nav.panels }
    private var multi: Bool { panels.count > 1 }
    /// panels whose own sky is see-through (`app.panes.opacity`): the theme's backdrop is behind them
    private var seeThrough: Bool { multi && (model.config ?? AppConfig()).panesOpacity < 1 }
    static let gap: CGFloat = 6
    /// where the panels sit in the window's content, as AppKit has it
    @State private var origin = ContentOriginProbe()

    var body: some View {
        VStack(spacing: 0) {
            GeometryReader { geo in
                // inset by the gap with no negative size: insetBy gives CGRect.null for a room smaller than the
                // gaps (a first layout pass), whose infinite origin crashed the iPad's tiles (iobugs, thread 7376)
                let inset = multi ? Self.gap : 0
                let room = CGRect(x: inset, y: inset, width: max(0, geo.size.width - 2 * inset),
                                  height: max(0, geo.size.height - 2 * inset))
                let frames = frames(in: room)
                let lifted = panels.moving.panel
                ZStack(alignment: .topLeading) {
                    // see-through panels show the theme's backdrop, its scene with Background on, as the list beside them does
                    if seeThrough { PaneBackdrop().allowsHitTesting(false).accessibilityHidden(true) }
                    ForEach(Array(panels.tree.leaves.enumerated()), id: \.element.id) { i, p in
                        let f = frames[p.id] ?? .zero
                        let hidden = panels.zoomed != nil && panels.zoomed != p.id
                        PanelFrame(panel: p, number: i + 1, chrome: multi, focused: p.id == panels.focused)
                            .frame(width: max(0, f.width), height: max(0, f.height))
                            // its size changes at once and its place glides there: sized frame by frame under a move's
                            // spring, a thread laid its posts out again at every frame, and a page and a pane theirs, four
                            // times a drop's work on the main thread (James froze dropping Rota on a page, 1018 [10777])
                            .transaction(value: f.size) { $0.animation = nil }
                            // held by its strip: it waits, faded, for where it's let go
                            .opacity(lifted == p.id ? 0.4 : 1)
                            .offset(x: f.minX, y: f.minY)
                            .opacity(hidden ? 0 : 1)
                            .allowsHitTesting(!hidden)
                            .accessibilityHidden(hidden)
                            .environment(\.paneHidden, hidden)            // a video pane there asks for no frames
                    }
                    // outside each panel's rounded corner, the column's sky over what the panel draws square there (a
                    // thread's title bar and reply box; James, 5966 [5967] and 6216 [6442]). Drawn over the panels,
                    // not in them: rounding a thread's own title bar and reply box froze the app at launch (ec408838)
                    // Up in the window's header, a thread's posts reach the window's top, the gap over its panel too
                    // (its scroll view runs into the header's room): the sky covers that strip as well
                    if multi {
                        let outside = PanelCorners(frames: Array(frames.values), radius: Radius.card, above: reachTop ? Self.gap : 0)
                        outside
                            .fill(.clear)
                            .overlay {                          // what's behind the panels: the column's sky, or the backdrop
                                if seeThrough { PaneBackdrop() } else { SkyBackground() }
                            }
                            .mask { outside }
                            .allowsHitTesting(false)
                            .accessibilityHidden(true)
                    }
                    if multi && panels.zoomed == nil { dividers(room) }
                    if let dropTarget, let f = frames[dropTarget.panel] {
                        PanelDropHighlight(target: dropTarget, frame: f, title: title(of: dropTarget.content))
                    }
                    if multi { PanelMoveOverlay(panels: panels, frames: frames) }
                }
                .frame(width: geo.size.width, height: geo.size.height, alignment: .topLeading)
                .background(ContentOrigin(probe: origin))
                .coordinateSpace(name: "panels")
                .onDrop(of: [.pointmanThread], delegate: PanelDropDelegate(frames: frames, target: $dropTarget) { content, id, zone in
                    panels.drop(content, on: id, zone)
                })
                // the panels in the window's content, from this layout's frames and place together: the frames
                // and the place set apart left them a change behind as the panels went up into the header and down.
                // The place as AppKit has it: zoomed, SwiftUI's global frame here, in a split view's column, was off by
                // the zoom (ContentOrigin), so a click focused the panel beside the one under it
                .onGeometryChange(for: [UUID: CGRect].self) { g in
                    let global = g.frame(in: .global)
                    return frames.mapValues { $0.offsetBy(dx: global.minX, dy: global.minY) }
                } action: { atGlobal in
                    origin.report = { at in PanelKeys.frames = at.map { at in frames.mapValues { $0.offsetBy(dx: at.x, dy: at.y) } } ?? atGlobal }
                }
                .onChange(of: frames, initial: true) { _, now in
                    panels.moving.frames = now
                    // the held panel went mid-drag (a layout from core): its gesture never ends, so the drag does
                    if let held = panels.moving.panel, now[held] == nil { panels.moving.end() }
                }
                .onChange(of: room.size, initial: true) { _, size in panels.room = size }   // where a new panel goes
                // where a press picks a panel up and where it's the strip's buttons', and the bands' tooltips (PanelPickup)
                .onChange(of: multi ? (model.config ?? AppConfig()).panesBar : .hidden, initial: true) { _, now in PanelPickup.bar = now }
            }
            // several panels go up into the window's header, empty over them (James, 5827 [6509])
            .ignoresSafeArea(.container, edges: multi && reachTop ? .top : [])
            if multi { PanelStatusLine() }
        }
        .modifier(PanelsWindowTitle(title: multi ? windowTitle : nil))
        .onAppear {                                // panels kept from last time: the focused one's thread is the open one
            if multi, case .thread? = panels.focusedPanel?.content?.kind, let t = panels.focusedPanel?.content?.thread { nav.showFocused(thread: t) }
            // a call started or joined here: its panel, beside its thread (VOICE-16)
            model.calls.opener = { [nav] call in
                withAnimation(.snappy(duration: 0.2)) { nav.panels.openCall(call) }
            }
        }
        // the focused panel's thread is the Navigator's: the list, the menus and ⌘J act on it
        .onChange(of: nav.thread, initial: true) { _, thread in
            if let thread { panels.show(thread: thread) } else { panels.clearThread() }
        }
        // a terminal opened elsewhere (a machine's row, an agent's session from its thread) goes in a terminal panel, as
        // one opened in a panel does: there's no pane for it on the window's right (James, 5179 [10123]). Initial too: one
        // opened before the panels were drawn gets its panel
        .onChange(of: model.terminal?.id, initial: true) { _, id in
            guard let id = id?.uuidString else { return }
            withAnimation(.snappy(duration: 0.2)) { panels.placeTerminal(id) }
        }
        // a sign-in's page goes once its value is stored: its panel, or the page open over the thread
        .onReceive(NotificationCenter.default.publisher(for: .signInDone)) { note in
            guard let link = note.object as? String else { return }
            withAnimation(.snappy(duration: 0.2)) { panels.closePages(showing: link) }
        }
        // Sign in yourself's pane (EXT-156): beside its form's thread, as a link's pane opens, on the form's machine; gone
        // once it's saved or cancelled
        .onReceive(NotificationCenter.default.publisher(for: .signInPane)) { note in
            guard let open = note.object as? SignInPanes.Open else { return }
            withAnimation(.snappy(duration: 0.2)) {
                if let thread = open.thread ?? nav.thread {
                    panels.openPane(open.request, from: thread)
                } else {
                    let r = open.request
                    panels.open(PanelContent(kind: .pane, pane: .ext(r.ext, open: r.open, target: r.target, machine: r.machine)))
                }
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: .signInPaneDone)) { note in
            guard let request = note.object as? PaneRequest else { return }
            withAnimation(.snappy(duration: 0.2)) { panels.closePanes(showing: request) }
        }
        // a post's side thread (Reply, its line): beside its thread, opened by you, so at its newest reply marked (ThreadOpens)
        // (inside its thread's panel, which a thread just opened may not be in yet: there first, as `nav.thread` puts it)
        .onReceive(NotificationCenter.default.publisher(for: .openSideThread)) { note in
            guard let ref = note.object as? SideRef else { return }
            SideThreads.opening(ref)
            if nav.thread == ref.thread { panels.show(thread: ref.thread) }
            withAnimation(.snappy(duration: 0.2)) { panels.openSide(ref) }
        }
        // Open as Panel on a file's card: where there's room, from the focused panel
        .onReceive(NotificationCenter.default.publisher(for: .openPanel)) { note in
            guard let content = note.object as? PanelContent else { return }
            withAnimation(.snappy(duration: 0.2)) { panels.open(content) }
        }
        .overlay { if panels.showingKeys { PanelKeysCard(single: !multi).transition(.opacity) } }
        .animation(.easeOut(duration: 0.15), value: panels.showingKeys)
        .overlay(alignment: .bottom) { PendingKeys() }
        .onChange(of: panels.tree.leaves.map(\.id)) { _, now in       // a closed panel's mark goes with it (PanelEdge)
            PanelEdge.drawn = PanelEdge.drawn.filter { now.contains($0.key) }
        }
        .onChange(of: panels.focused) { _, _ in
            if case .thread? = panels.focusedPanel?.content?.kind, let t = panels.focusedPanel?.content?.thread, nav.thread != t {
                nav.showFocused(thread: t)                // a panel focused isn't an open: no mark unless something's new
            }
        }
    }

    private func frames(in room: CGRect) -> [UUID: CGRect] {
        if let z = panels.zoomed { return [z: room] }
        return panels.tree.frames(in: room, gap: Self.gap)
    }

    /// The gap between two panels: drag it to share the room differently, double-click to even it out.
    private func dividers(_ room: CGRect) -> some View {
        var lines: [(path: [Bool], axis: PanelAxis, line: CGRect, whole: CGRect)] = []
        panels.tree.layout(in: room, gap: Self.gap) { _, _ in } dividers: { lines.append(($0, $1, $2, $3)) }
        return ForEach(lines, id: \.path) { d in
            PanelDivider(axis: d.axis, line: d.line, whole: d.whole,
                         share: dragging?.path == d.path ? dragging?.ratio : nil) { ratio, done in
                panels.setRatio(at: d.path, ratio, done: done)
                dragging = done ? nil : (d.path, PanelNode.clamp(ratio))
            } even: {
                withAnimation(.snappy(duration: 0.2)) { panels.even() }
            }
        }
    }

    private var windowTitle: String {
        guard let content = panels.focusedPanel?.content else { return "New panel" }
        return title(of: content)
    }

    func title(of content: PanelContent?) -> String {
        PanelTitles.title(content, model: model)
    }
}

/// With several panels the window's title is the focused one's; with one, the thread sets its own.
private struct PanelsWindowTitle: ViewModifier {
    let title: String?

    func body(content: Content) -> some View {
        if let title { content.navigationTitle(title) } else { content }
    }
}

enum PanelTitles {
    @MainActor
    static func title(_ content: PanelContent?, model: AppModel) -> String {
        guard let content else { return "New panel" }
        switch content.kind {
        case .thread where content.root != nil: return model.sideTitle(thread: content.thread ?? 0, root: content.root ?? 0)
        case .thread: return content.thread.map { model.knownThread($0)?.title ?? "Thread \($0)" } ?? "Thread"
        case .file, .artifact: return content.title ?? content.asset.map { "\(content.kind.title) \($0)" } ?? content.kind.title
        case .profile: return content.handle.map { h in model.members.first(where: { $0.handle == h })?.name ?? "@\(h)" } ?? content.kind.title
        case .item: return content.item ?? content.kind.title
        case .terminal:
            let open = content.session.flatMap { id in model.terminals.first { $0.id.uuidString == id } }?.target
            // a shell that starts a program says which (EXT-16): the app signs what the layout says, opening or not
            if let t = open ?? PanelLayoutBridge.terminalTarget(content.pane), let command = t.command {
                return "\(command) · \(MachineNames.shared.name(t.machine))"
            }
            return open.map { "Terminal · \($0.machine)" } ?? content.kind.title
        case .page: return content.title ?? content.url.flatMap { URL(string: $0)?.host() } ?? content.kind.title
        case .pane: return paneTitle(content, model: model)
        case .project:
            if content.roadmap == true { return content.label }
            return content.project.map { model.connectedProjects.shown($0)?.name ?? $0 } ?? content.kind.title
        default: return content.kind.title
        }
    }

    /// A panel's name on its strip and under the pointer as it's moved: an Inbox panel's list by its own name (Pinned,
    /// Workflows, Needs you: they all said Inbox; MB-654). The window's title keeps `title`'s.
    @MainActor
    static func label(_ content: PanelContent?, model: AppModel) -> String {
        if let content, content.kind == .inbox { return content.label }
        return title(content, model: model)
    }

    /// an extension's pane: its title from its node once open, else the extension's name
    @MainActor
    private static func paneTitle(_ content: PanelContent, model: AppModel) -> String {
        let open = model.paneHub?.panes.values.first { $0.request == content.pane?.request() }
        let call = content.pane?.kind == "call" ? "Call" : nil              // a call's, not yet open here (VOICE-16)
        return open?.title ?? call ?? content.pane?.raw["extension"]?.string?.capitalized ?? content.kind.title
    }

    /// What a panel names besides itself, where it has no header of its own (MB-660): a terminal's machine; a pane's
    /// machine, who opened it and its extension; a project board's project. A thread's header says its own.
    @MainActor
    static func refs(_ content: PanelContent?, model: AppModel) -> [RefTarget] {
        guard let content else { return [] }
        var out: [RefTarget] = []
        switch content.kind {
        case .terminal:
            if let s = content.session.flatMap({ id in model.terminals.first { $0.id.uuidString == id } }) {
                out.append(RefTarget(model.look(machine: s.target.machine), Ref.machine(s.target.machine)))
            }
        case .pane:
            let open = model.paneHub?.panes.values.first { $0.request == content.pane?.request() }
            if let by = open?.openedBy, by != model.me?.handle { out.append(.member(by)) }
            if let m = open?.machine, !m.isEmpty { out.append(RefTarget(model.look(machine: m), Ref.machine(m))) }
            if let ext = content.pane?.raw["extension"]?.string, !ext.isEmpty { out.append(RefTarget(model.look(extension: ext), Ref.ext(ext))) }
        case .project:
            if let key = content.project, content.roadmap != true {
                out.append(RefTarget(model.connectedProjects.shown(key)?.name ?? key, Ref.project(key), symbol: "folder"))
            }
        default:
            break
        }
        return out
    }

    /// What the strip's subtitle names, when it names one thing (MB-660): a thread's channel, an agent that opened a
    /// pane, the machine a pane or terminal is on.
    @MainActor
    static func subtitleLink(_ content: PanelContent?, model: AppModel) -> URL? {
        guard let content else { return nil }
        switch content.kind {
        case .thread:
            guard let t = content.thread, let channel = model.knownThread(t)?.channel else { return nil }
            return Ref.channel(channel)
        case .terminal:
            guard let s = content.session.flatMap({ id in model.terminals.first { $0.id.uuidString == id } }),
                  case .away = s.phase else { return nil }
            return Ref.machine(s.target.machine)
        case .pane:
            let open = model.paneHub?.panes.values.first { $0.request == content.pane?.request() }
            if let by = open?.openedBy, by != model.me?.handle { return Ref.member(by) }
            if open?.video != nil || open?.call != nil { return nil }
            return open?.machine.map { Ref.machine($0) }
        default: return nil
        }
    }

    @MainActor
    static func subtitle(_ content: PanelContent?, model: AppModel) -> String? {
        guard let content else { return nil }
        switch content.kind {
        case .thread:
            guard let t = content.thread, let channel = model.knownThread(t)?.channel else { return nil }
            return model.channels.first { $0.id == channel }.map { $0.isDM ? $0.title : "#\($0.name ?? $0.title)" }
        case .accounts: return "rota"
        case .artifact: return "artifact"
        case .project: return content.project.flatMap { model.connectedProjects.subtitle($0) }
        case .terminal:
            // what the live box said, now the box is gone (James, 4841 [5719]): the path its frames take
            // (this Mac, home or via core; thread 6653), a session's keys, the connection
            guard let s = content.session.flatMap({ id in model.terminals.first { $0.id.uuidString == id } }) else { return nil }
            switch s.phase {
            case .connecting, .opening: return "connecting…"
            case .away: return "\(MachineNames.shared.name(s.target.machine)) is away · waiting for it"
            case .closed: return "closed"
            case .live:
                return [s.path.label, s.target.kind == .session ? (s.keysOn ? "you have the keys" : "read-only") : nil,
                        s.lost > 0 ? "some output was lost" : nil, s.reconnected > 0 ? "reconnected" : nil]
                    .compactMap { $0 }.joined(separator: " · ")
            }
        case .pane:
            // an agent's pane says who opened it (panes.md, "Agents drive panes")
            let open = model.paneHub?.panes.values.first { $0.request == content.pane?.request() }
            if let by = open?.openedBy, by != model.me?.handle { return "opened by @\(by)" }
            if let video = open?.video { return video.line }        // direct or via relay, fps, age (docs/dev/video.md)
            if let call = open?.call { return call.line() }         // how long, direct or via relay (docs/dev/call.md)
            return open?.machine
        default: return nil
        }
    }
}

/// One panel: with several, a strip on top (its number, what it is, split and close: its bar) and a
/// ring while it has the focus; alone, just what it shows. The bar follows `app.panes.bar` (James, 4841
/// [5719]): on top; over the panel's top while the pointer's near it, in a band the bar's height and a
/// little more (so what's under keeps its size, and a terminal you type in keeps its top rows; loupe,
/// 5179 [5771]); or not at all.
/// The panel's edge: the one mark of where the keys are (MB-736). The focused panel is marked only while the sidebar and
/// the thread list don't have the keys, so no two things are marked. A stroke only, in a view of its own: a move
/// redraws this, not the panel (no layout).
struct PanelEdge: View {
    @Environment(Navigator.self) private var nav
    let id: UUID
    let shape: RoundedRectangle
    let focused: Bool
    /// a window of one panel: no edge of its own, only the mark while it has the keys
    var lone = false
    /// What each panel's edge shows now (the keys-smoke reads it: exactly one is true). Set only as the mark changes: one
    /// panel to several and back rebuilds every panel's views (PanelsWindowTitle), and kept on appear and disappear as
    /// well, the entry missed a mark that showed, just after a split and a close (the Air, 31 Oct). PanelsView drops a
    /// closed panel's.
    @MainActor static var drawn: [UUID: Bool] = [:]

    var body: some View {
        let marked = focused && nav.keysIn == nil
        // the keys' mark is the chrome, as the tint is (MB-803; loupe, thread 31543 [32515])
        shape.strokeBorder(marked ? AnyShapeStyle(.tint) : lone ? AnyShapeStyle(Color.clear) : AnyShapeStyle(LookEdge()),
                           lineWidth: marked ? 1.5 : 1)
            .padding(lone ? 2 : 0)
            .allowsHitTesting(false)
            .onChange(of: marked, initial: true) { _, now in Self.drawn[id] = now }
    }
}

private struct PanelFrame: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    let panel: Panel
    let number: Int
    let chrome: Bool
    let focused: Bool
    /// the pointer's in the band at the panel's top, where a hover bar shows
    @State private var nearTop = false
    static let band: CGFloat = 42

    private var bar: AppConfig.Bar { chrome ? (model.config ?? AppConfig()).panesBar : .hidden }
    /// a panel waiting for what goes in it (What goes here?): its bar always shows, unless bars are turned off, and its
    /// empty sky picks it up. With the bar shown on hover it had none: hover and the top band's drag only reach what
    /// draws something, and its top is empty, so it couldn't be moved by the mouse at all (James, 1018 [9759])
    private var empty: Bool { chrome && panel.content == nil }
    /// how much of its own sky it draws (`app.panes.opacity`; alone, it has none of its own)
    private var opacity: Double { chrome ? (model.config ?? AppConfig()).panesOpacity : 1 }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.card, style: .continuous)
        let stripped = bar == .always || (empty && bar == .hover)
        PanelBody(panel: panel, focused: focused)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            // a workflow's instructions on top (FLOW-4), under where a hover bar shows (the strip's 30 points)
            .paneInstructions(panel, top: bar == .hover ? 30 : 0) { [panels = nav.panels, id = panel.id] in
                if let c = panels.tree.panel(id)?.content { panels.set(id, content: c.withoutInstructions) }
            }
            .background {
                if empty { Color.clear.contentShape(Rectangle()).gesture(moveDrag()) }   // behind its picker
            }
            .padding(.top, stripped ? 30 : 0)
            // the strip over the body's top, not stacked above it: up in the window's header, the body's scroll views
            // reach up under the toolbar, over a strip stacked above them, and took its presses, its buttons' too (MB-645)
            .overlay(alignment: .top) { if stripped { strip } }
            .overlay(alignment: .top) {
                // kept while it's held, as the pointer leaves the panel mid-drag (panedrag's PanelMove)
                if bar == .hover && !empty && (nearTop || nav.panels.moving.panel == panel.id) { strip.transition(.opacity) }
            }
            .onContinuousHover { phase in
                guard bar == .hover else { return }
                let near: Bool
                switch phase {
                case .active(let at): near = at.y < Self.band
                case .ended: near = false
                }
                if near != nearTop { withAnimation(.easeOut(duration: 0.12)) { nearTop = near } }
                if near { PanelPickup.near.insert(panel.id) } else { PanelPickup.near.remove(panel.id) }
            }
            // what a panel with no header of its own names (a terminal's machine, a pane's), for ⌥⌘L (MB-660)
            .refTargets(PanelTitles.label(panel.content, model: model), PanelTitles.refs(panel.content, model: model), level: .header)
            .environment(\.panelFocused, focused)
            .environment(\.inPanel, chrome)
            .environment(\.panelBar, bar)
            .environment(\.paneControlInHeader, bar != .hidden)          // a screen pane's Control is on its strip
            .environment(\.paneSky, opacity < 1 ? opacity : nil)
            .transformEnvironment(\.vignette) { if chrome { $0 = .off } }   // a panel floats on the vignette as it is
            // the panel's sky is rounded, not what's in it: a clipShape around selectable text (its AppKit
            // selection overlay) loops SwiftUI's layout and froze the Mac (7 Oct, 42ad238; again 8 Oct 14:35,
            // under every thread, since Tiles clipped even a lone panel to a rectangle)
            // takes clicks only inside the panel's own shape: what it draws past it (a glow) is clipped from view but
            // not from clicks, and a panel drawn later covered its left neighbour's edge with one (1018 [6952])
            .background { if chrome { PaneSky(opacity: opacity).clipShape(shape).contentShape(shape) } }
            .overlay { PanelEdge(id: panel.id, shape: shape, focused: focused, lone: !chrome) }
            // its strip, or with the strip turned off the band where it would be (James, 5966 [6043]), picks it up:
            // PanelPickup (PanelKeys.swift), from the press itself, whatever the panel shows; it's told where the
            // strip's buttons are in this space (MB-645)
            .coordinateSpace(.named("panel"))
    }

    private var strip: some View {
        let panels = nav.panels
        return HStack(spacing: Space.s) {
            Text("\(number)")
                .font(.caption2.monospacedDigit().weight(.semibold))
                .foregroundStyle(focused ? Tone.ink : .secondary)
                .frame(minWidth: 16, minHeight: 16)
                .background(RoundedRectangle(cornerRadius: 4).fill(focused ? AnyShapeStyle(Tone.working) : AnyShapeStyle(Color.primary.opacity(0.08))))
            Image(systemName: panel.content?.symbol ?? "plus.square.dashed").foregroundStyle(.secondary)
            Text(PanelTitles.label(panel.content, model: model)).font(.callout.weight(.semibold)).lineLimit(1)
                .help("Drag to move this panel")
            if let sub = PanelTitles.subtitle(panel.content, model: model) {
                let words = Text(sub).font(.callout).foregroundStyle(.secondary).lineLimit(1)
                // what it names opens (MB-660): a thread's channel, who opened a pane, the machine it's on
                if let link = PanelTitles.subtitleLink(panel.content, model: model) {
                    RefLink(link) { words }.help("Open \(sub)")
                } else {
                    words
                }
            }
            Spacer(minLength: Space.s)
            // its buttons and menu take their own presses: PanelPickup leaves them be
            HStack(spacing: Space.s) { controls(panels) }
                .background {
                    GeometryReader { g in
                        let at = g.frame(in: .named("panel")), id = panel.id
                        Color.clear
                            .onAppear { PanelPickup.controls[id] = at }
                            .onChange(of: at) { _, now in PanelPickup.controls[id] = now }
                    }
                }
        }
        .padding(.horizontal, Space.s).frame(height: 30)
        .background(SkyEdge.topEdge, in: UnevenRoundedRectangle(topLeadingRadius: Radius.card, topTrailingRadius: Radius.card,
                                                                 style: .continuous))   // the panel's top corners, as nothing clips it
        .overlay(alignment: .bottom) { Divider() }
        .contentShape(Rectangle())
        .onTapGesture { panels.focus(panel.id) }
    }

    /// The strip's buttons: Control, Take over, split, the menu and close.
    @ViewBuilder
    private func controls(_ panels: Panels) -> some View {
        // a screen pane: Control, its Mac's pointer and keys from here (EXT-60)
        if let pane = model.shownPane(panel), pane.control != nil { PaneControlSwitch(pane: pane) }
        Group {
            // an agent's session: Take over and Give back (James, 5179 [10123])
            if panel.content?.kind == .terminal,
               let s = panel.content?.session.flatMap({ id in model.terminals.first { $0.id.uuidString == id } }), s.outsideApp == nil {
                TerminalKeysButton(session: s).foregroundStyle(.tint)
            }
            Button { panels.focus(panel.id); panels.split(.h) } label: { Image(systemName: "rectangle.split.2x1") }
                .help(Keys.shared.hint("Split right", "panels.split_right"))
            Button { panels.focus(panel.id); panels.split(.v) } label: { Image(systemName: "rectangle.split.1x2") }
                .help(Keys.shared.hint("Split down", "panels.split_down"))
            Menu {
                if case .thread? = panel.content?.kind, let t = panel.content?.thread {
                    Button("Copy Link") {
                        Pasteboard.copy(PostActions.thread(t))
                        model.notice = "Copied the thread's link"
                    }
                    // Archive or Unarchive, once it's known which (MB-638)
                    ArchiveItem(thread: t, channel: nil, archived: model.archives.knows(t) ? model.archives.state(of: t) != nil : nil)
                    Divider()
                }
                if panel.content?.kind == .terminal,
                   let s = panel.content?.session.flatMap({ id in model.terminals.first { $0.id.uuidString == id } }),
                   s.driver != nil || s.canHandOver {
                    TerminalHandOverItems(session: s, agents: model.handOverAgents(thread: nav.thread))   // thread 7347
                    Divider()
                }
                // a project's board (not the Roadmap): archived, or back from it (MB-537)
                if panel.content?.kind == .project, panel.content?.roadmap != true, let key = panel.content?.project {
                    if model.canRestore(key) {
                        Button("Restore Project") { Task { await model.restoreProject(key) } }
                    } else {
                        Button("Archive Project…") { model.askArchive(key) }.disabled(!model.canArchive(key))
                    }
                    Divider()
                }
                Menu("Show Here") {
                    ForEach(PanelKind.allCases.filter { ![.file, .artifact, .page, .pane, .profile, .item, .attachments].contains($0) }) { kind in
                        Button { panels.set(panel.id, content: PanelChooser.content(kind, nav: nav)) } label: {
                            Label(kind.title, systemImage: kind.symbol)
                        }
                    }
                }
                Button(panels.zoomed == panel.id ? "Unzoom" : "Zoom") { panels.focus(panel.id); panels.toggleZoom() }
                Button("Even Out") { withAnimation(.snappy(duration: 0.2)) { panels.even() } }
            } label: { Image(systemName: "ellipsis") }
            .menuStyle(.button).menuIndicator(.hidden)
            Button { withAnimation(.snappy(duration: 0.2)) { panels.close(panel.id) } } label: { Image(systemName: "xmark") }
                .help(Keys.shared.hint("Close the panel", "panels.close"))
        }
        .buttonStyle(.plain).foregroundStyle(.secondary).hoverTarget()
    }

    /// An empty panel's sky picks it up too, below its band: the drag that moves the panel to the half of another it's
    /// let go on (its strip and band are PanelPickup's).
    private func moveDrag() -> some Gesture {
        let panels = nav.panels, id = panel.id
        return DragGesture(minimumDistance: 4, coordinateSpace: .named("panels"))
            .onChanged { v in
                guard panels.zoomed == nil else { return }
                panels.moving.drag(id, from: v.startLocation, to: v.location)
            }
            .onEnded { _ in
                // a drag that picked nothing up (it started below the band) ends nothing; one Esc stopped still ends
                guard panels.moving.panel == id || panels.moving.stopped else { return }
                panels.letGo(id)
            }
    }
}

extension Panels {
    /// The panel held by its strip let go: it springs to the half it's over, or stays where it was.
    func letGo(_ id: UUID) {
        guard let landing = moving.landing else {
            withAnimation(.snappy(duration: 0.2)) { moving.end() }
            return
        }
        withAnimation(.spring(duration: 0.32, bounce: 0.12)) {
            move(id, onto: landing.panel, landing.side)
            moving.end()
        }
    }
}

/// What a panel shows.
private struct PanelBody: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    @Environment(\.inPanel) private var inPanel
    let panel: Panel
    let focused: Bool

    /// The navigator's ask that the focused panel take the keys (`panelListFocus`, `extensionsSearch`): the focused
    /// panel's alone, so one in another panel doesn't take them too.
    private func asked(_ flag: ReferenceWritableKeyPath<Navigator, Bool>) -> Binding<Bool>? {
        guard focused else { return nil }
        return Binding(get: { [nav] in nav[keyPath: flag] }, set: { [nav] in nav[keyPath: flag] = $0 })
    }

    var body: some View {
        switch panel.content?.kind {
        case nil:
            if inPanel {
                PanelChooser(panel: panel)
            } else {
                ContentUnavailableView("No thread selected", systemImage: "bubble.left.and.bubble.right",
                                       description: Text(Keys.shared.symbols("new.thread").isEmpty ? "Pick a thread, or start one."
                                                         : "Pick a thread, or start one with \(Keys.shared.symbols("new.thread"))."))
                    .frame(maxWidth: .infinity, maxHeight: .infinity)   // the whole pane: the sky behind it (1018 [2856])
            }
        case .thread?:
            if let thread = panel.content?.thread, let root = panel.content?.root {
                SideThreadView(thread: thread, root: root).id(root)        // a side thread (Support/SideThread.swift)
            } else if let thread = panel.content?.thread {
                // a side thread opened from it, beside it in the panel (James, thread 649 [18017]); each half's reply box
                // and posts take the keys only while that half has them
                let panels = nav.panels, id = panel.id
                let side = panels.sides.side(in: id)
                let onSide = panels.sides.onSide(id)
                SideSplitView(side: side,
                              moveOut: { withAnimation(.snappy(duration: 0.2)) { _ = panels.moveSideOut(id) } },
                              close: { withAnimation(.snappy(duration: 0.2)) { _ = panels.closeSide(id) } }) {
                    // what the app has of it, in the first frame (MB-309)
                    ThreadView(threadId: thread, focus: focused ? nav.focus : nil, cached: model.threadCache[thread], me: model.me?.id).id(thread)
                    .environment(\.panelFocused, focused && !onSide)
                }
                .environment(\.panelFocused, focused && onSide)
                .modifier(ThreadMenuAbove())                // the More menu stays in the toolbar from thread to thread (VEL-2)
            } else {
                ContentUnavailableView("Pick a thread", systemImage: "bubble.left",
                                       description: Text("A thread picked in the list opens here."))
            }
        case .inbox?:
            // the inbox, or what the sidebar opened in it (James, thread 5179 [12954]): Needs you, Machines, Telemetry
            switch panel.content?.shownList ?? .inbox {
            case .inbox: InboxListView(asked: asked(\.panelListFocus)).paneBackdrop(.sky)
            case .needsYou: NeedsYouListView(asked: asked(\.panelListFocus)).paneBackdrop(.sky)
            case .machines: MachinesListView().paneBackdrop(.sky)
            case .usage: TelemetryView().paneBackdrop(.sky)
            case .pinned: PinnedListView(asked: asked(\.panelListFocus)).paneBackdrop(.sky)
            case .workflows: MacWorkflows(asked: asked(\.panelListFocus)).paneBackdrop(.sky)    // FLOW-6
            }
        case .extensions?:
            // the extensions manager (James, thread 9921 [12540]), on its page for a link's `listing`; ⇧⌘X types in its search
            ExtensionsManager(start: panel.content?.listing, focusWhen: focused, askSearch: asked(\.extensionsSearch),
                              opened: { [panels = nav.panels, id = panel.id] page in
                                  panels.set(id, content: PanelContent(kind: .extensions, listing: page))
                              })
                .paneBackdrop(.sky)
        case .file?:
            if let asset = panel.content?.asset {
                if let thread = panel.content?.thread {          // swipe through the files of its thread
                    AssetPager(threadId: thread, assetId: asset, version: panel.content?.version, seek: panel.content?.seek,
                               known: model.threadMedia[thread] ?? [])
                } else {
                    AssetDetailView(assetId: asset, initialSeek: panel.content?.seek, initialVersion: panel.content?.version)
                }
            }
        case .profile?:
            if let handle = panel.content?.handle {
                NavigationStack { ProfileView(handle: handle) }.id(handle).paneBackdrop(.sky)    // its own pushes (How it runs) stay in the panel
            }
        case .item?:
            if let id = panel.content?.item { ProjectItemView(id: id).id(id).paneBackdrop(.sky) }
        case .attachments?:
            if let message = panel.content?.message { MessageAttachmentsView(messageId: message).id(message).paneBackdrop(.sky) }
        case .artifact?:
            if let asset = panel.content?.asset { ArtifactPanel(asset: asset) }
        case .accounts?:
            // rota's own pane (P5), and only that (James, 5179 [5635]); it closes when it leaves the panels (Panels' panesLeft)
            ExtensionPane(slot: panel.id, request: .accounts(source: panel.content?.source))
        case .terminal?:
            TerminalPanel(panel: panel)
        case .page?:
            // Add to Chat puts what's picked in the thread the page was opened from; a page with none (a
            // layout's, or a GitHub pane saved before github 0.6.0: James, Github thread 8446) in the open one
            if let open = nav.panels.webPage(panel) {
                PagePane(thread: panel.content?.thread ?? nav.thread ?? 0, open: open, inPanel: true, title: panel.content?.title)
                    .id(ObjectIdentifier(open))             // its own web view and delegate, per page
            }
        case .pane?:
            PanePanel(panel: panel)
        case .project?:
            // a connected project's board: core's own, or an extension's board pane (MB-377); loading on the panel's sky
            // as the rest are, never the window's grey (James, 2141 [15646]); its cards take the keys as it's entered
            ProjectPane(slot: panel.id, key: panel.content?.project, roadmap: panel.content?.roadmap == true,
                        isGone: { [panels = nav.panels, id = panel.id, now = panel.content] in panels.tree.panel(id)?.content != now },
                        pick: { [panels = nav.panels, id = panel.id] key in
                            withAnimation(.snappy(duration: 0.2)) { panels.set(id, content: PanelContent(kind: .project, project: key)) }
                        },
                        back: { [panels = nav.panels, id = panel.id] in
                            withAnimation(.snappy(duration: 0.2)) { panels.set(id, content: nil) }
                        },
                        focusWhen: focused)
                .id(panel.content?.board)
                .environment(\.boardKeys, asked(\.boardFocus))
                .paneBackdrop(.sky)
        }
    }
}

/// A new panel: what goes in it, by keyboard (KeyPicker; James, 5179 [5994]): type to find it, ↑/↓ and
/// Return, or its number (1 a thread, 2 a project … 7 Inbox, 8 Extensions, then the extensions' menu panes); Esc closes
/// the panel. A click works too.
private struct PanelChooser: View {
    @Environment(Navigator.self) private var nav
    let panel: Panel

    private static let kinds: [PanelKind] = [.thread, .project, .accounts, .terminal, .file, .artifact, .inbox, .extensions]

    var body: some View {
        KeyPicker(title: "What goes here?", prompt: "Find what goes here", rows: rows, numbered: true,
                  focusWhen: nav.panels.focused == panel.id,
                  pick: { r, _ in choose(r) },
                  back: { [panels = nav.panels, id = panel.id] in
                      withAnimation(.snappy(duration: 0.2)) { panels.close(id) }
                  },
                  numbersIn: panel.id)
            .padding(Space.xl)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    /// the app's own kinds, Inbox's lists beside it (Needs you, Machines, Telemetry: James, thread 5179 [12954]), then
    /// extensions' panes that open by hand (opens "menu") where a node runs them
    private var rows: [KeyPick] {
        Self.kinds.flatMap { kind -> [KeyPick] in
            guard kind == .inbox else { return [KeyPick(id: "kind:\(kind.rawValue)", title: kind.title, mark: .symbol(kind.symbol), unavailable: unavailable(kind))] }
            return PanelList.allCases.map { KeyPick(id: "list:\($0.rawValue)", title: $0.title, mark: .symbol($0.symbol)) }
        }
            + ExtensionPanes.menu.map { KeyPick(id: "menu:\($0.id)", title: $0.title, detail: $0.ext, mark: .symbol(PanelKind.pane.symbol)) }
    }

    /// files and artifacts come from their cards (Open as Panel), or dragged. A terminal can go in as many
    /// panels as you open, each its own session (James, 1018 [10056])
    private func unavailable(_ kind: PanelKind) -> String? {
        switch kind {
        case .file, .artifact: "from a post's file"
        default: nil
        }
    }

    private func choose(_ r: KeyPick) {
        if let list = PanelList.allCases.first(where: { "list:\($0.rawValue)" == r.id }) {
            nav.panels.set(panel.id, content: .list(list))
        } else if let kind = Self.kinds.first(where: { "kind:\($0.rawValue)" == r.id }) {
            nav.panels.set(panel.id, content: Self.content(kind, nav: nav))
        } else if let pick = ExtensionPanes.menu.first(where: { "menu:\($0.id)" == r.id }) {
            nav.panels.set(panel.id, content: PanelContent(kind: .pane, pane: pick.spec))
        }
    }

    static func content(_ kind: PanelKind, nav: Navigator) -> PanelContent {
        // a thread panel starts empty: the next thread picked in the list opens in it, as it has the focus
        PanelContent(kind: kind)
    }
}

/// A divider: drag it (the cursor says which way), double-click to even out.
private struct PanelDivider: View {
    let axis: PanelAxis
    let line: CGRect
    let whole: CGRect
    let share: Double?
    let changed: (Double, Bool) -> Void
    let even: () -> Void
    @State private var hovering = false

    var body: some View {
        let grab: CGFloat = 4
        let hit = axis == .h ? line.insetBy(dx: -grab, dy: 0) : line.insetBy(dx: 0, dy: -grab)
        Rectangle()
            .fill(Tone.working.opacity(hovering || share != nil ? 0.5 : 0))
            .frame(width: axis == .h ? 2 : line.width, height: axis == .h ? line.height : 2)
            .frame(width: hit.width, height: hit.height)
            .contentShape(Rectangle())
            .offset(x: hit.minX, y: hit.minY)
            .onHover { inside in
                hovering = inside
                if inside { (axis == .h ? NSCursor.resizeLeftRight : NSCursor.resizeUpDown).push() } else { NSCursor.pop() }
            }
            .gesture(DragGesture(minimumDistance: 1, coordinateSpace: .named("panels"))
                .onChanged { changed(ratio($0.location), false) }
                .onEnded { changed(ratio($0.location), true) })
            .simultaneousGesture(TapGesture(count: 2).onEnded { even() })
            .overlay(alignment: .topLeading) {
                if let share {
                    let a = Int((share * 100).rounded())
                    Label("\(a) : \(100 - a)", systemImage: axis == .h ? "arrow.left.and.right" : "arrow.up.and.down")
                        .font(.caption.monospacedDigit().weight(.semibold))
                        .padding(.horizontal, Space.s).padding(.vertical, Space.xs)
                        .background(.regularMaterial, in: Capsule())
                        .fixedSize()
                        .offset(x: hit.minX + (axis == .h ? -30 : hit.width / 2 - 40), y: hit.minY + (axis == .h ? hit.height / 2 - 12 : -14))
                        .allowsHitTesting(false)
                }
            }
    }

    private func ratio(_ p: CGPoint) -> Double {
        axis == .h ? Double((p.x - whole.minX) / max(1, whole.width)) : Double((p.y - whole.minY) / max(1, whole.height))
    }
}

// MARK: - dropping a thread on a panel

struct PanelDropTarget: Equatable {
    let panel: UUID
    let zone: PanelDropZone
    var content: PanelContent? = nil
}

private struct PanelDropDelegate: DropDelegate {
    let frames: [UUID: CGRect]
    @Binding var target: PanelDropTarget?
    let drop: (PanelContent, UUID, PanelDropZone) -> Void

    func validateDrop(info: DropInfo) -> Bool { info.hasItemsConforming(to: [.pointmanThread]) }

    func dropUpdated(info: DropInfo) -> DropProposal? {
        target = hit(info.location)
        return DropProposal(operation: .copy)
    }

    func dropExited(info: DropInfo) { target = nil }

    func performDrop(info: DropInfo) -> Bool {
        defer { target = nil }
        guard let at = hit(info.location) else { return false }
        PanelDrag.thread(from: info.itemProviders(for: [.pointmanThread])) { id in
            ThreadOpens.shared.ask(thread: id)              // opened by you: at its newest post, marked
            withAnimation(.snappy(duration: 0.2)) { drop(.thread(id), at.panel, at.zone) }
        }
        return true
    }

    private func hit(_ p: CGPoint) -> PanelDropTarget? {
        guard let (id, f) = frames.first(where: { $0.value.contains(p) }) else { return nil }
        return PanelDropTarget(panel: id, zone: PanelDropZone.at(CGPoint(x: p.x - f.minX, y: p.y - f.minY), in: f.size))
    }
}

/// Where a drop lands: the half that lights up for an edge, the whole panel for the middle.
private struct PanelDropHighlight: View {
    let target: PanelDropTarget
    let frame: CGRect
    let title: String
    /// a panel being moved there: its title and symbol, in place of what the drop would do
    var moved: (title: String, symbol: String)? = nil

    var body: some View {
        let r = rect
        let shape = RoundedRectangle(cornerRadius: Radius.card, style: .continuous)
        shape.fill(Tone.working.opacity(Fill.chip))
            .overlay(shape.strokeBorder(Tone.working, style: StrokeStyle(lineWidth: 2, dash: [6, 4])))
            .overlay {
                Label(moved?.title ?? label, systemImage: moved?.symbol ?? icon)
                    .lineLimit(1)
                    .font(.callout.weight(.semibold))
                    .padding(.horizontal, Space.m).padding(.vertical, Space.s)
                    .background(.regularMaterial, in: Capsule())
            }
            .frame(width: r.width, height: r.height)
            .offset(x: r.minX, y: r.minY)
            .allowsHitTesting(false)
            .animation(.snappy(duration: 0.15), value: target)
    }

    private var rect: CGRect {
        switch target.zone {
        case .middle: return frame
        case .edge(.left): return CGRect(x: frame.minX, y: frame.minY, width: frame.width / 2, height: frame.height)
        case .edge(.right): return CGRect(x: frame.midX, y: frame.minY, width: frame.width / 2, height: frame.height)
        case .edge(.up): return CGRect(x: frame.minX, y: frame.minY, width: frame.width, height: frame.height / 2)
        case .edge(.down): return CGRect(x: frame.minX, y: frame.midY, width: frame.width, height: frame.height / 2)
        }
    }

    private var label: String {
        switch target.zone {
        case .middle: "Open here"
        case .edge(.left): "Split left"
        case .edge(.right): "Split right"
        case .edge(.up): "Split up"
        case .edge(.down): "Split down"
        }
    }

    private var icon: String {
        switch target.zone {
        case .middle: "rectangle.inset.filled"
        case .edge(.left), .edge(.right): "rectangle.split.2x1"
        case .edge: "rectangle.split.1x2"
        }
    }
}

// MARK: - moving a panel by its strip

/// A panel being dragged by its strip (James, 5179 [5647]): where it was picked up, where the pointer is,
/// and the half of the panel under it that it would take. Kept apart from Panels' tree, so the pointer
/// moving redraws only the drag's own overlay.
@MainActor
@Observable
final class PanelMove {
    /// the panel held
    private(set) var panel: UUID?
    /// the pointer, in the panels' space
    private(set) var at: CGPoint = .zero
    /// where on the panel's strip it was picked up, so the strip stays under the pointer
    private(set) var grip: CGSize = .zero
    /// the panel under the pointer, and the half it would take there
    private(set) var target: PanelDropTarget?
    /// each panel's room, from PanelsView
    @ObservationIgnored var frames: [UUID: CGRect] = [:]
    /// esc: the rest of this drag does nothing
    @ObservationIgnored private var cancelled = false
    /// Esc stopped the drag under way: its end still has to come (end())
    var stopped: Bool { cancelled }
    @ObservationIgnored private var grabbing = false

    func drag(_ id: UUID, from start: CGPoint, to point: CGPoint) {
        guard !cancelled else { return }
        if panel != id {
            let origin = frames[id]?.origin ?? start
            grip = CGSize(width: start.x - origin.x, height: start.y - origin.y)
            at = point
            if !grabbing { NSCursor.closedHand.push(); grabbing = true }
            withAnimation(.snappy(duration: 0.18)) { panel = id }
        }
        at = point
        let next = frames.first { $0.key != id && $0.value.contains(point) }.map { hit in
            let f = hit.value
            return PanelDropTarget(panel: hit.key, zone: .edge(PanelDropZone.half(at: CGPoint(x: point.x - f.minX, y: point.y - f.minY), in: f.size)))
        }
        if next != target { target = next }
    }

    /// Where a drop now would put it: the panel and the half.
    var landing: (panel: UUID, side: PanelDirection)? {
        guard !cancelled, let t = target, case .edge(let side) = t.zone else { return nil }
        return (t.panel, side)
    }

    func cancel() {
        cancelled = true
        letGo()
    }

    /// The drag's over (dropped, or let go where nothing takes it).
    func end() {
        cancelled = false
        letGo()
    }

    private func letGo() {
        if grabbing { NSCursor.pop(); grabbing = false }
        panel = nil
        target = nil
    }
}

/// Over the panels while one's being moved: the half it would take, lit, and its strip under the pointer.
private struct PanelMoveOverlay: View {
    @Environment(AppModel.self) private var model
    let panels: Panels
    let frames: [UUID: CGRect]

    var body: some View {
        let m = panels.moving
        if let id = m.panel, let p = panels.tree.panel(id), let from = frames[id] {
            let title = PanelTitles.label(p.content, model: model)
            let symbol = p.content?.symbol ?? "plus.square.dashed"
            let width = min(from.width, 300)
            ZStack(alignment: .topLeading) {
                if let t = m.target, let f = frames[t.panel] {
                    PanelDropHighlight(target: t, frame: f, title: title, moved: (title, symbol))
                        .transition(.opacity)
                }
                HStack(spacing: Space.s) {
                    Image(systemName: symbol).foregroundStyle(.secondary)
                    Text(title).font(.callout.weight(.semibold)).lineLimit(1)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, Space.s).frame(width: width, height: 30)
                .background(.regularMaterial, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: Radius.card, style: .continuous).strokeBorder(Tone.working, lineWidth: 1.5))
                .shadow(color: .black.opacity(0.25), radius: 12, y: 6)
                .offset(x: m.at.x - min(m.grip.width, width - 24), y: m.at.y - m.grip.height)
                .transition(.opacity.combined(with: .scale(scale: 0.95)))
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
        }
    }
}

// MARK: - the status line

/// Under the panels: the saved layouts, each with a picture of its panels (⌃1–9), and the keys.
private struct PanelStatusLine: View {
    @Environment(Navigator.self) private var nav
    @State private var saving = false
    @State private var name = ""

    var body: some View {
        let panels = nav.panels
        HStack(spacing: Space.s) {
            ForEach(Array(panels.layouts.enumerated()), id: \.element.id) { i, layout in
                let on = panels.current == i
                Button { withAnimation(.snappy(duration: 0.2)) { panels.use(i) } } label: {
                    HStack(spacing: 5) {
                        LayoutPicture(tree: on ? panels.tree : layout.tree, on: on).frame(width: 18, height: 12)
                        Text("\(i + 1)").foregroundStyle(.secondary).monospacedDigit()
                        Text(layout.name)
                        if on && panels.edited {
                            Circle().fill(Tone.warm).frame(width: 6, height: 6).help(Keys.shared.symbols("panels.save_layout").isEmpty ? "Changed since it was saved"
                                  : "Changed since it was saved: \(Keys.shared.symbols("panels.save_layout")) keeps it")
                        }
                    }
                    .font(.caption.weight(on ? .semibold : .regular))
                    .fixedSize()                          // its name whole: the hints give way first
                    .padding(.horizontal, Space.s).frame(height: 22)
                    .background(RoundedRectangle(cornerRadius: Radius.chip).fill(on ? Tone.working.opacity(Fill.chip) : .clear))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help(Keys.shared.hint(layout.name, "panels.layout_\(i + 1)"))
                .contextMenu {
                    Button("Save the Window Here") { panels.save(as: layout.name, replacing: i) }
                    if panels.layouts.count > 1 { Button("Delete", role: .destructive) { panels.deleteLayout(i) } }
                }
            }
            Button { name = ""; saving = true } label: { Image(systemName: "plus") }
                .buttonStyle(.plain).foregroundStyle(.secondary).hoverTarget(22)
                .help(Keys.shared.hint("Save this layout", "panels.save_layout"))
                .popover(isPresented: $saving) { SaveLayoutPopover(name: $name, saving: $saving) }
            Spacer(minLength: Space.s)
            // as many of the hints as fit, each whole: squeezed (150% in a narrow window) they broke mid-word, "ar-/row…",
            // and their keys over two lines, "⌘/W"
            ViewThatFits(in: .horizontal) {
                hints(all: true)
                hints(all: false)
                Color.clear.frame(width: 0, height: 0)
            }
            .font(.caption)
        }
        .padding(.horizontal, Space.m).frame(height: 30)
        .onReceive(NotificationCenter.default.publisher(for: .saveLayout)) { _ in name = ""; saving = true }
    }

    /// The layout's unsaved changes and the key that saves them, then (`all`) the panels' keys, on one line.
    private func hints(all: Bool) -> some View {
        let keys = Keys.shared, panels = nav.panels
        return HStack(spacing: Space.s) {
            if PaneInstructionsHidden.shared.shown(panels.focusedPanel) != nil {     // the focused panel's instructions (FLOW-4)
                KeyHint(keys: keys.keys("instructions.done").first?.symbol, what: "done")
                KeyHint(keys: keys.keys("instructions.hide").first?.symbol, what: "hide instructions")
            }
            if panels.edited, let c = panels.current {
                Text("\(panels.layouts[c].name) has changes").foregroundStyle(.secondary)
                KeyHint(keys: keys.keys("panels.save_layout").first?.symbol, what: "save them")
            }
            if all {
                KeyHint(keys: keys.keys("panels.new").first?.symbol, what: "new panel")
                KeyHint(keys: Keys.runs["panels.focus_left"].flatMap(keys.modifiers), what: "arrows move")
                KeyHint(keys: keys.keys("panels.close").first?.symbol, what: "close")
            }
        }
        .lineLimit(1)
        .fixedSize()
    }
}

private struct KeyHint: View {
    /// nil: no key does it now, so there's no hint
    let keys: String?
    let what: String

    var body: some View {
        if let keys { hint(keys) }
    }

    private func hint(_ keys: String) -> some View {
        HStack(spacing: 4) {
            Text(keys).font(.caption2.weight(.semibold)).padding(.horizontal, 4).padding(.vertical, 1)
                .background(RoundedRectangle(cornerRadius: 4).fill(Color.primary.opacity(0.08)))
            Text(what).foregroundStyle(.secondary)
        }
    }
}

/// ⇧⌘S: a name, then it's saved in the next free slot (or over the one in use).
private struct SaveLayoutPopover: View {
    @Environment(Navigator.self) private var nav
    @Binding var name: String
    @Binding var saving: Bool

    var body: some View {
        let panels = nav.panels
        VStack(alignment: .leading, spacing: Space.m) {
            Text("Save layout").font(.headline)
            Text("Keeps where each panel sits, its size and what's in it.").font(.callout).foregroundStyle(.secondary)
            LayoutPicture(tree: panels.tree, on: true).frame(width: 220, height: 130)
            TextField("Name", text: $name).textFieldStyle(.roundedBorder)
                .onSubmit(save)
            HStack {
                if let c = panels.current, panels.layouts.count > c {
                    Button("Update \(panels.layouts[c].name)") { panels.save(as: panels.layouts[c].name, replacing: c); saving = false }
                }
                Spacer()
                Button("Cancel") { saving = false }.keyboardShortcut(.cancelAction)
                Button(panels.layouts.count < 9 ? saveTitle(panels.layouts.count + 1) : "Nine saved already", action: save)
                    .keyboardShortcut(.defaultAction)
                    .disabled(name.trimmingCharacters(in: .whitespaces).isEmpty || panels.layouts.count >= 9)
            }
        }
        .padding(Space.l)
        .frame(width: 300)
    }

    /// "Save as ⌃3": the key it'll open with
    private func saveTitle(_ n: Int) -> String {
        let key = Keys.shared.keys("panels.layout_\(n)").first?.symbol
        return key.map { "Save as \($0)" } ?? "Save"
    }

    private func save() {
        let n = name.trimmingCharacters(in: .whitespaces)
        guard !n.isEmpty, nav.panels.layouts.count < 9 else { return }
        nav.panels.save(as: n)
        saving = false
    }
}

/// A layout's picture, drawn from its tree: a box per panel, the thread ones a little stronger.
struct LayoutPicture: View {
    let tree: PanelNode
    var on = false

    var body: some View {
        GeometryReader { geo in
            let gap: CGFloat = max(1, min(geo.size.width, geo.size.height) / 14)
            let frames = tree.frames(in: CGRect(origin: .zero, size: geo.size), gap: gap)
            ZStack(alignment: .topLeading) {
                ForEach(tree.leaves) { p in
                    let f = frames[p.id] ?? .zero
                    RoundedRectangle(cornerRadius: max(1, gap), style: .continuous)
                        .fill((on ? Tone.working : Color.secondary).opacity(p.content?.kind == .thread ? 0.75 : 0.4))
                        .frame(width: f.width, height: f.height)
                        .offset(x: f.minX, y: f.minY)
                }
            }
        }
        .accessibilityHidden(true)
    }
}

extension Notification.Name {
    /// ⇧⌘S: the status line asks for the new layout's name
    static let saveLayout = Notification.Name("mb.saveLayout")
    /// object: a PanelContent to open in a new panel (Open as Panel)
    static let openPanel = Notification.Name("mb.openPanel")
}

/// A key of several presses waiting for its next (⌃W, then h): what's been pressed, for its second.
private struct PendingKeys: View {
    var body: some View {
        if let pending = Keys.shared.pending {
            Text(pending.steps.map(\.symbol).joined(separator: " ") + " …")
                .font(.mono(.callout).weight(.semibold))
                .padding(.horizontal, Space.m).padding(.vertical, Space.xs)
                .background(.regularMaterial, in: Capsule())
                .overlay(Capsule().strokeBorder(LookEdge()))
                .shadow(color: .black.opacity(0.15), radius: 6, y: 2)
                .padding(.bottom, 40)
                .allowsHitTesting(false)
                .transition(.opacity)
                .accessibilityLabel("Waiting for the next key")
        }
    }
}

/// While ⌘ is held: every panel key (asset 1392's last section). With one panel, the ones that make more.
private struct PanelKeysCard: View {
    /// the window has one panel: only the keys that split it, bring one back or open a layout
    var single = false

    /// The keys in force, each action's first with what it does (one that has none isn't there): the rest,
    /// Neovim's ⌃W ones among them, are in Keyboard Shortcuts.
    private static func columns(single: Bool) -> [[(String, String)]] {
        let keys = Keys.shared
        func one(_ what: String, _ id: String) -> (String, String)? {
            keys.keys(id).first.map { (what, $0.symbol) }
        }
        func arrows(_ what: String, _ first: String) -> (String, String)? {
            guard let run = Keys.runs[first] else { return nil }
            if let mods = keys.modifiers(run) { return (what, "\(mods) ←↑↓→") }
            let each = run.members.compactMap { keys.keys($0.id).first?.symbol }
            return each.isEmpty ? nil : (what, each.joined(separator: " "))
        }
        let layouts: (String, String)? = Keys.runs["panels.layout_1"].flatMap(keys.label).map { ("Open layout", $0) }
        let around = ["panels.focus_previous", "panels.focus_next"].compactMap { keys.keys($0).first?.symbol }
        let sidebar = one("Sidebar", "view.sidebar")
        if single {
            return [[one("New panel", "panels.new"), one("Split right", "panels.split_right"), one("Split down", "panels.split_down"),
                     sidebar].compactMap { $0 },
                    [one("Reopen", "panels.reopen"), layouts].compactMap { $0 }]
        }
        return [
            [one("New panel", "panels.new"), one("Split right", "panels.split_right"), one("Split down", "panels.split_down"),
             one("Zoom panel", "panels.zoom"),
             one("Close panel", "panels.close"), one("Reopen", "panels.reopen")].compactMap { $0 },
            [arrows("Move focus", "panels.focus_left"), around.isEmpty ? nil : ("Previous, next", around.joined(separator: " ")),
             arrows("Resize", "panels.resize_left"), one("Even out", "panels.even"), arrows("Swap panel", "panels.swap_left")].compactMap { $0 },
            [("Move panel", "drag title"), one("Save layout", "panels.save_layout"), layouts, sidebar].compactMap { $0 },
        ]
    }

    var body: some View {
        VStack(alignment: .leading, spacing: Space.m) {
            Text("Panel keys").font(.headline)
            HStack(alignment: .top, spacing: Space.xl) {
                ForEach(Array(Self.columns(single: single).enumerated()), id: \.offset) { _, column in
                    VStack(alignment: .leading, spacing: Space.s) {
                        ForEach(column, id: \.0) { what, keys in
                            HStack(spacing: Space.m) {
                                Text(what)
                                Spacer(minLength: Space.m)
                                Text(keys).font(.mono(.callout)).foregroundStyle(.secondary)
                            }
                            .frame(width: 200)
                        }
                    }
                }
            }
            if single {
                Text("Or drag a thread from the list onto an edge of this one.").font(.caption).foregroundStyle(.secondary)
            }
            let all = Keys.shared.symbols("view.shortcuts")
            Text(all.isEmpty ? "Their other keys are in Keyboard Shortcuts." : "Their other keys are in Keyboard Shortcuts (\(all)).")
                .font(.caption).foregroundStyle(.secondary)
        }
        .padding(Space.l)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: Radius.card, style: .continuous).strokeBorder(LookEdge()))
        .shadow(radius: 20, y: 6)
        .allowsHitTesting(false)
        .accessibilityElement(children: .combine)
    }
}

/// What's outside each panel's rounded corners and inside its square: the four corner pieces of every frame,
/// and, with `above`, the strip between the top and each panel in the top row.
struct PanelCorners: Shape {
    let frames: [CGRect]
    let radius: CGFloat
    var above: CGFloat = 0

    func path(in rect: CGRect) -> Path {
        var path = Path()
        for f in frames where f.width > 2 * radius && f.height > 2 * radius {
            let square = Path(f)
            let rounded = Path(roundedRect: f, cornerRadius: radius, style: .continuous)
            path.addPath(square.subtracting(rounded))
            if above > 0 && f.minY - rect.minY <= above + 0.5 {
                path.addRect(CGRect(x: f.minX, y: rect.minY, width: f.width, height: f.minY - rect.minY))
            }
        }
        return path
    }
}
