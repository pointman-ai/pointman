import SwiftUI

// One Rail (MB-1150, James's pick in https://spacesheep.dev/@james/mb-1150-duo-panes): the right half of a phone
// with columns (iPhone Duo's open screen) as one pane, or two stacked half and half, with a 96 pt rail of the open
// panes down the right edge. The panes are the tiles' (TouchTiles.tree), each drawn as its tile is (TilePanel) with
// its strip, menu and close; which group each sits in and which one shows is this phone's own (RailState). The iPad
// and a phone in tabs keep the tiles and the stack.
//
// The rail (MB-1222, James's pick in https://spacesheep.dev/@james/duo-sidebar): a black edge beside the page, holding
// the call you're in and one key at your thumb, which shows the one or two panes on screen. The key opens every pane by
// name (OpenPanes): a name shows where you are, the button beside it shows it below, and the list's top goes back to one
// pane. What's on the edge starts below what iOS draws at its top, and follows it: longer while music plays (MB-1202).
// ⌘\ switches between one pane and two.

struct OneRailView: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    @State private var rail: RailState
    @State private var hands = TileHands()
    private let defaults: UserDefaults
    /// the window's height, the keyboard's room in it too (MB-1163)
    @State private var whole: CGFloat = 0

    /// Only a phone shows the columns as One Rail: the iPad keeps its tiles.
    static var applies: Bool { UIDevice.current.userInterfaceIdiom == .phone }

    static let width: CGFloat = 96
    /// where the icons start when iOS doesn't say what it covers (before 27.1): below its time and status ring
    static let statusClear: CGFloat = 116
    /// where the icons start: below what iOS covers at the top of the rail, which grows while music plays (MB-1202)
    static func statusClear(_ rail: GeometryProxy, before: CGFloat = statusClear) -> CGFloat {
        #if compiler(>=6.4)                         // Xcode 27's SDK: GitHub's app tests build with 26.6, which hasn't the call
        if #available(iOS 27.1, *) {
            return statusClear(covered: rail.reservedRegions(kind: .occlusion).map(\.frame), in: rail.size, before: before)
        }
        #endif
        return before
    }
    /// the lowest edge of the regions over the rail's top half (another at its foot leaves the icons be)
    static func statusClear(covered: [CGRect], in rail: CGSize, before: CGFloat = statusClear) -> CGFloat {
        covered.filter { $0.minX < rail.width && $0.maxX > 0 && $0.minY < rail.height / 2 && $0.maxY > 0 }
            .map(\.maxY).max() ?? before
    }
    /// the icon of a tile on a black edge (the closed Duo's action view)
    static let icon: CGFloat = 44
    /// the page's corners where it meets the edge
    static let corner: CGFloat = 34

    init(defaults: UserDefaults = .standard, state: RailState? = nil) {
        self.defaults = defaults
        _rail = State(initialValue: state ?? RailState.load(defaults))
    }

    var body: some View {
        GeometryReader { geo in
            let inset = geo.safeAreaInsets
            // the keyboard shortens `geo` and is in its bottom inset as well: count it once (MB-1163; James, its thread
            // went up too far in full screen, a 79 pt pane for 374 pt of room over the keyboard)
            let below = max(0, inset.bottom - max(0, whole - geo.size.height))
            let call = tiles.podCall(model)
            let captions = call == nil ? 0 : CallCaptionBar.height          // under the panes, never over one
            let room = CGRect(x: 0, y: inset.top, width: max(0, geo.size.width - Self.width),
                              height: max(0, geo.size.height - inset.top - below - captions))
            let slots = Self.slots(rail, in: room)
            HStack(spacing: 0) {
                VStack(spacing: 0) {
                    panes(room: room, slots: slots)
                    if let call { CallCaptionBar(feed: call.feed) }
                }
                .frame(width: room.width)
                .frame(maxHeight: .infinity, alignment: .top)
                .overlay { PageCorners().fill(.black, style: FillStyle(eoFill: true)).allowsHitTesting(false) }
                OneRail(rail: $rail)
                    .frame(width: Self.width)
            }
            .onChange(of: [room.width, room.height, slots[0].height], initial: true) { _, _ in
                tiles.room = room.size                               // where a new pane goes in the tree
                tiles.slot = slots[0].size                           // how a thread sits beside its channel
            }
        }
        .ignoresSafeArea(.container, edges: [.top, .bottom, .trailing])
        .background { Color.clear.onGeometryChange(for: CGFloat.self) { $0.size.height } action: { whole = $0 }.ignoresSafeArea() }
        .background { TileKeys() }
        .background { RailKey { withAnimation(TilesView.spring) { rail.toggle(focused: tiles.focused) } } }
        .background {
            if (model.config ?? AppConfig()).panesOpacity < 1 { PaneBackdrop().ignoresSafeArea() } else { SkyBackground() }
        }
        // a post's thread (Reply, its line), as the tiles open it
        .onReceive(NotificationCenter.default.publisher(for: .openThread)) { note in
            guard let ref = note.object as? ThreadRef else { return }
            Threads.opening(ref)
            withAnimation(TilesView.spring) { tiles.openThread(ref) }
        }
        // the panes open and closed anywhere (here, the Mac, an agent): the groups follow, and the focused one shows
        .onChange(of: tiles.tree.leaves.map(\.id), initial: true) { _, ids in
            rail.reconcile(ids, quiet: Set(tiles.order.filter(tiles.isAction).map(\.id)))
            rail.show(tiles.focused)
        }
        .onChange(of: tiles.focused) { _, id in withAnimation(TilesView.spring) { rail.show(id) } }
        .onChange(of: rail) { _, now in now.save(defaults) }
        .onAppear {
            tiles.railKeys = { railKey($0) }
            tiles.railAway = { putAway($0) }
        }
        .onDisappear {
            tiles.railKeys = nil
            tiles.railAway = nil
        }
        .toolbar(.hidden, for: .navigationBar)
        .tileHaptics(hands)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("one-rail")
    }

    /// A panel key, as the panes on screen stand: ⌥⌘↑ and ↓ go between the top pane and the bottom one, ⌥⌘→ and ← step
    /// through the focused pane's group in the rail's order (the next shows in its slot), ⌃⇧⌘↑ and ↓ swap the two on
    /// screen. A pane's thread beside its channel is crossed as in the tiles. The halves don't resize. False: the tiles'.
    private func railKey(_ id: String) -> Bool {
        guard let d = PanelDirection(action: id) else { return false }
        let f = tiles.focused
        if id.hasPrefix("panels.focus_") {
            if tiles.crossesSide(d) { return false }        // to its thread's other half, unless the thread fills it
            if let next = rail.neighbour(of: f, d) ?? rail.stepInGroup(f, d) {
                tiles.focus(next, thread: tiles.sideFills(next) || tiles.threads.onThread(next))   // a thread filling it: there
            }
            return true
        }
        if id.hasPrefix("panels.swap_") {
            rail.swapShown(f, d)
            return true
        }
        return id.hasPrefix("panels.resize_")
    }

    /// The action view goes from sight; with nothing else to show, a new pane.
    private func putAway(_ id: UUID) {
        if let to = rail.putAway(id) { tiles.focus(to) } else { tiles.open(nil) }
    }

    /// Every pane, each at its group's slot, so none reloads when it shows: the shown ones on top, the rest unseen.
    private func panes(room: CGRect, slots: [CGRect]) -> some View {
        let shown = rail.visible
        return ZStack(alignment: .topLeading) {
            ForEach(Array(tiles.tree.leaves.enumerated()), id: \.element.id) { i, p in
                let at = shown.firstIndex(of: p.id)
                let f = at.map { slots[$0] } ?? Self.hiddenSlot(p.id, rail, slots: slots, room: room)
                TilePanel(panel: p, number: i + 1, chrome: true, focused: p.id == tiles.focused,
                          narrow: f.width < 360, moving: .constant(nil), frame: f, frames: [:], hands: hands)
                    .frame(width: max(0, f.width), height: max(0, f.height))
                    .scaleEffect(hands.scale(p.id), anchor: hands.anchor(p.id))
                    .opacity(hands.pinch?.panel == p.id ? 0.35 + 0.65 * hands.scale(p.id) : 1)
                    .offset(x: f.minX, y: f.minY)
                    .opacity(at == nil ? 0 : 1)
                    .allowsHitTesting(at != nil)
                    .accessibilityHidden(at == nil)
                    .zIndex(at == nil ? 0 : 1)
            }
            if shown.count > 1 {                          // the hairline between the two
                Rectangle().fill(Color.primary.opacity(0.12))
                    .frame(width: room.width, height: 1)
                    .offset(y: slots[1].minY - 0.5)
                    .allowsHitTesting(false)
                    .zIndex(2)
            }
            if let ring = hands.ring {
                TileRingView(items: ring.items, lit: ring.lit)
                    .position(ring.center)
                    .allowsHitTesting(false)
                    .zIndex(4)
            }
        }
        .environment(\.railShown, shown.count)
        .frame(width: room.width, height: room.maxY, alignment: .topLeading)
        .clipped()
        .coordinateSpace(name: "tiles")
    }

    /// The slots on screen, top first: the room whole, or its halves.
    static func slots(_ rail: RailState, in room: CGRect) -> [CGRect] {
        if rail.visible.count < 2 { return [room] }
        let half = (room.height / 2).rounded()
        return [CGRect(x: room.minX, y: room.minY, width: room.width, height: half),
                CGRect(x: room.minX, y: room.minY + half, width: room.width, height: room.height - half)]
    }

    /// Where a pane not on screen waits: at its group's slot, so it shows at the size it has.
    static func hiddenSlot(_ id: UUID, _ rail: RailState, slots: [CGRect], room: CGRect) -> CGRect {
        guard slots.count > 1 else { return slots.first ?? room }
        return rail.group(of: id) == .bottom ? slots[1] : slots[0]
    }

}

/// What's left of the page's box outside its rounded right corners.
private struct PageCorners: Shape {
    func path(in rect: CGRect) -> Path {
        var p = Path(rect)
        p.addPath(UnevenRoundedRectangle(bottomTrailingRadius: OneRailView.corner, topTrailingRadius: OneRailView.corner, style: .continuous).path(in: rect))
        return p
    }
}

/// The edge: black by day and by night, the call at its top and the panes' key at its foot.
private struct OneRail: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    @Binding var rail: RailState
    @State private var listing = false

    var body: some View {
        GeometryReader { geo in
            let clear = OneRailView.statusClear(geo)
            VStack(spacing: 0) {
                if let call = tiles.podCall(model) {
                    SideCallPod(panel: call.panel, pane: call.pane, feed: call.feed, open: rail.visible.contains(call.panel), edge: true)
                        .padding(.top, clear)
                }
                Spacer(minLength: 0)
                key.padding(.bottom, Space.l)
            }
            .frame(maxWidth: .infinity)
            .animation(TilesView.spring, value: clear)
        }
        .background(.black)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Panes")
        .accessibilityIdentifier("one-rail-bar")
    }

    /// What's on screen, top first; its dot: a pane that isn't has something new.
    private var key: some View {
        let shown = rail.visible.compactMap(tiles.tree.panel)
        let fresh = tiles.tree.leaves.contains { !rail.visible.contains($0.id) && tiles.fresh($0, model: model) }
        return Button { listing = true } label: {
            VStack(spacing: 7) {
                ForEach(Array(shown.enumerated()), id: \.element.id) { i, p in
                    if i > 0 { Rectangle().fill(.black.opacity(0.25)).frame(width: 24, height: 1.5) }
                    Image(systemName: tiles.symbol(p)).font(.system(size: 20, weight: .medium)).frame(height: 24)
                }
            }
            .foregroundStyle(.black)
            .frame(width: 64, height: shown.count > 1 ? 88 : 64)
            .background(.white, in: RoundedRectangle(cornerRadius: 21, style: .continuous))
            .overlay(alignment: .topTrailing) {
                if fresh { Circle().fill(.white).stroke(.black, lineWidth: 3).frame(width: 16, height: 16).offset(x: 3, y: -3) }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(PodPress())
        .hoverEffect(.lift)
        .accessibilityLabel("Panes")
        .accessibilityValue(shown.map { tiles.title($0, model: model) }.joined(separator: ", ") + (fresh ? ", new in another" : ""))
        .accessibilityHint("Lists every pane")
        .accessibilityIdentifier("rail-panes")
        .popover(isPresented: $listing, arrowEdge: .trailing) {
            OpenPanes(rail: $rail).presentationCompactAdaptation(.popover)
        }
    }
}

/// Every open pane by name, from the edge's key: a name shows it where you are, the button beside it below what's there;
/// a hold closes it. A new one from its foot.
struct OpenPanes: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    @Environment(\.dismiss) private var dismiss
    @Binding var rail: RailState

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: Space.xs) {
                Text("Panes").font(.footnote.weight(.semibold)).foregroundStyle(.secondary)
                Spacer()
                if rail.visible.count > 1 { side("rectangle", "Show one pane", "one-rail-foot") { rail.toggle(focused: tiles.focused) } }
            }
            .frame(minHeight: OneRailView.icon)
            .padding(.leading, Space.m)
            ScrollViewReader { proxy in
                ScrollView {
                    VStack(spacing: 0) {
                        ForEach(Array(tiles.tree.leaves.enumerated()), id: \.element.id) { i, p in row(p, i + 1) }
                    }
                }
                .scrollBounceBehavior(.basedOnSize)
                .onAppear { proxy.scrollTo(tiles.focused) }
            }
            Menu {
                NewPaneItems(channels: false)               // channels open on the left (MB-1187)
            } label: {
                HStack(spacing: Space.m) {
                    Image(systemName: "plus").frame(width: 24)
                    Text("New Pane")
                    Spacer()
                    if let key = Keys.shared.menuKey("panels.new") { Text(key.symbol).foregroundStyle(.secondary) }
                }
                .modifier(Line())
            }
            .accessibilityLabel("New pane")
            .accessibilityIdentifier("rail-new-pane")
        }
        .buttonStyle(.plain)
        .padding(Space.s)
        .frame(width: 340)
        .presentationBackground(.regularMaterial)               // the pane under it doesn't show through its words
        .onChange(of: tiles.tree.leaves.map(\.content)) { was, now in if now.count >= was.count { dismiss() } }    // New Pane's
    }

    private func row(_ p: Panel, _ n: Int) -> some View {
        let at = rail.visible.firstIndex(of: p.id), title = tiles.title(p, model: model)
        let fresh = at == nil && tiles.fresh(p, model: model)
        let place = at.map { rail.visible.count < 2 ? "Showing" : $0 == 0 ? "Top" : "Bottom" }
        return HStack(spacing: Space.xs) {
            Button { go(p.id) { rail.pick(p.id, focused: tiles.focused) } } label: {
                HStack(spacing: Space.m) {
                    Image(systemName: tiles.symbol(p)).frame(width: 24)
                    Text(title).lineLimit(2).multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
                    if let place { Text(place).font(.footnote).foregroundStyle(.secondary) }
                    if fresh { Circle().fill(Tone.new).frame(width: 8, height: 8) }
                }
                .fontWeight(p.id == tiles.focused ? .semibold : .regular)
                .modifier(Line(on: p.id == tiles.focused))
            }
            .contextMenu {
                if tiles.count > 1 {
                    Button("Close Pane", systemImage: "xmark", role: .destructive) { withAnimation(TilesView.spring) { tiles.close(p.id) } }
                }
            }
            .accessibilityLabel(title)
            .accessibilityValue([place, fresh ? "New" : nil].compactMap { $0 }.joined(separator: ", "))
            .accessibilityAddTraits(at == nil ? [] : .isSelected)
            .accessibilityIdentifier("pane-row-\(n)")
            if tiles.count > 1 {
                side("rectangle.split.1x2", "Show \(title) below", "pane-below-\(n)") { go(p.id) { rail.below(p.id) } }
            }
        }
    }

    private func go(_ id: UUID, _ change: () -> Void) {
        withAnimation(TilesView.spring) { change() }
        tiles.focus(id)
        dismiss()
    }

    private func side(_ symbol: String, _ label: String, _ id: String, _ act: @escaping () -> Void) -> some View {
        Button { withAnimation(TilesView.spring) { act() }; dismiss() } label: {
            Image(systemName: symbol).foregroundStyle(.secondary)
                .frame(width: OneRailView.icon, height: OneRailView.icon).contentShape(Rectangle())
        }
        .hoverEffect(.highlight)
        .accessibilityLabel(label)
        .accessibilityIdentifier(id)
    }

    private struct Line: ViewModifier {
        var on = false
        func body(content: Content) -> some View {
            let shape = RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
            content.padding(.horizontal, Space.m).frame(maxWidth: .infinity, minHeight: OneRailView.icon, alignment: .leading)
                .background { if on { shape.fill(.quaternary) } }
                .contentShape(shape)
                .hoverEffect(.highlight)
        }
    }
}

extension TouchTiles {
    /// An agent opened it and you haven't looked yet, its call has something new to show, or its channel has posts you
    /// haven't read.
    func fresh(_ panel: Panel, model: AppModel) -> Bool {
        if waiting[panel.id] != nil { return true }
        if isAction(panel) { return model.paneHub?.session(panel.id)?.call?.freshAction == true }
        guard let c = panel.content, c.kind == .channel, c.root == nil, let t = c.channel else { return false }
        return (model.channels.first { $0.id == t }?.unread ?? 0) > 0
    }
}

/// The icon's face: a filled tile while its pane shows. A live call's pulses green: the tile's fill while it shows, else
/// its phone; under Reduce Motion a steady green.
struct RailTile: View {
    let symbol: String
    let shown: Bool
    let fresh: Bool
    var live = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var dim = false
    private var pulses: Bool { live && !reduceMotion }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
        pulsing(Image(systemName: symbol), !shown)
            .font(.system(size: 19, weight: .regular))
            .foregroundStyle(shown ? Color(uiColor: .systemBackground) : live ? Tone.done : Color.secondary)
            .frame(width: OneRailView.icon, height: OneRailView.icon)
            .background {
                if shown {
                    shape.fill(Color.primary)                          // under the green, so the phone reads as it dims
                    if live { pulsing(shape.fill(Tone.done), true) }
                }
            }
            .onChange(of: pulses, initial: true) { _, now in dim = now }
            .overlay(alignment: .topTrailing) {
                if fresh {
                    Circle().fill(Tone.new).frame(width: 8, height: 8).padding(7)
                }
            }
    }

    /// its opacity's animation alone, as SpawnLiveBadge's (MB-1199)
    private func pulsing(_ view: some View, _ on: Bool) -> some View {
        view.animation(pulses && on ? .easeInOut(duration: 0.9).repeatForever(autoreverses: true) : nil) {
            $0.opacity(pulses && on && dim ? 0.45 : 1)
        }
    }
}

/// ⌘\ from a keyboard: one pane or two, as the foot key.
private struct RailKey: View {
    let toggle: () -> Void

    var body: some View {
        Button("") { toggle() }
            .keyboardShortcut("\\", modifiers: .command)
            .frame(width: 0, height: 0)
            .opacity(0)
            .accessibilityHidden(true)
    }
}

