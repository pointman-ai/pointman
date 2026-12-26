import SwiftUI
import UniformTypeIdentifiers

// One Rail (MB-1150, James's pick in https://spacesheep.dev/@james/mb-1150-duo-panes): the right half of a phone
// with columns (iPhone Duo's open screen) as one pane, or two stacked half and half, with a 96 pt rail of the open
// panes down the right edge. The panes are the tiles' (TouchTiles.tree), each drawn as its tile is (TilePanel) with
// its strip, menu and close; which group each sits in and which one shows is this phone's own (RailState). The iPad
// and a phone in tabs keep the tiles and the stack.
//
// The rail: with two panes a Top group beside the top pane and a Bottom group from the bottom pane's top edge; with
// one, one list. Its icons start below what iOS draws at the top of this edge, and follow it: the time and status ring,
// longer while music plays (MB-1202).
// A tap shows that pane in its group's slot; a hold gives its menu (Move to Top or Bottom with two panes, and Close), and a drag moves it
// to the other group. Each group scrolls on its own, an icon at a time, and its icons shrink and fade towards an end
// with more beyond. The foot key switches between one pane and two (⌘\).

struct OneRailView: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    @State private var rail: RailState
    @State private var hands = TileHands()
    /// a pane being dragged over a group or a pane: the group it would join
    @State private var target: RailState.Group?
    /// a still's pane held over a group: drawn lifted there, as iOS draws a dragged icon under the finger
    private let lifted: UUID?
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
    static let icon: CGFloat = 44
    static let iconGap: CGFloat = 4
    /// the icons' fade towards an end with more beyond: over this far, down to these
    static let fadeOver: CGFloat = 120
    static let leastScale: CGFloat = 0.4
    static let leastOpacity: CGFloat = 0.2

    /// `moving`: a still's (RenderTests), a pane held over a group
    init(defaults: UserDefaults = .standard, state: RailState? = nil, moving: (panel: UUID, to: RailState.Group)? = nil) {
        self.defaults = defaults
        _rail = State(initialValue: state ?? RailState.load(defaults))
        _target = State(initialValue: moving?.to)
        lifted = moving?.panel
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
                // with two panes the Bottom group starts where the bottom pane does (mid-room while a group is empty)
                OneRail(rail: $rail, target: $target, lifted: lifted, split: rail.two ? (slots.count > 1 ? slots[1].minY : room.midY) : nil)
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
            // a pane dragged over a group in the rail: the pane it would show in
            if let target, let slot = Self.slot(of: target, rail, slots: slots) {
                RailDropTarget()
                    .frame(width: slot.width, height: slot.height)
                    .offset(x: slot.minX, y: slot.minY)
                    .zIndex(3)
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

    static func slot(of group: RailState.Group, _ rail: RailState, slots: [CGRect]) -> CGRect? {
        guard slots.count > 1 else { return slots.first }
        return group == .bottom ? slots[1] : slots[0]
    }
}

/// What a pane's icon carries when it's dragged: its id, as text only this app reads.
enum RailDrag {
    static let prefix = "pointman-pane:"
    static func payload(_ id: UUID) -> String { prefix + id.uuidString }
    static func panel(_ s: String) -> UUID? { s.hasPrefix(prefix) ? UUID(uuidString: String(s.dropFirst(prefix.count))) : nil }
}

/// The rail: the groups' icons and the foot key, on the pane strip's bar with a hairline at its left.
private struct OneRail: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    @Binding var rail: RailState
    @Binding var target: RailState.Group?
    let lifted: UUID?
    /// with two panes, where the bottom one starts (the rail's own space is the screen's): the Bottom group's top
    let split: CGFloat?

    var body: some View {
        GeometryReader { geo in
            let clear = OneRailView.statusClear(geo)
            column(clear: clear, tight: geo.size.height - clear < 500).animation(TilesView.spring, value: clear)
        }
    }

    /// tight: a call and two groups leave no room for the groups' labels (music playing), only for an icon each
    @ViewBuilder private func column(clear: CGFloat, tight: Bool) -> some View {
        let call = tiles.podCall(model)
        VStack(spacing: 0) {
            if let call {
                SideCallPod(panel: call.panel, pane: call.pane, feed: call.feed, open: rail.visible.contains(call.panel), compact: split != nil)
                    .padding(.top, clear).padding(.bottom, Space.s)
            }
            if let split {
                RailGroup(title: "Top", ids: rail.top, group: .top, rail: $rail, target: $target, lifted: lifted, labelled: call == nil || !tight)
                    .padding(.top, call == nil ? clear : 0)
                    .frame(height: call == nil ? max(clear, split) : nil, alignment: .top)
                Rectangle().fill(Color.primary.opacity(0.12)).frame(height: 1)
                RailGroup(title: "Bottom", ids: rail.bottom, group: .bottom, rail: $rail, target: $target, lifted: lifted, labelled: call == nil || !tight)
                    .padding(.top, 2)
                    .frame(maxHeight: .infinity, alignment: .top)
            } else {
                RailGroup(title: nil, ids: rail.top + rail.bottom, group: nil,
                          rail: $rail, target: $target, lifted: lifted)
                    .padding(.top, call == nil ? clear : 0)
                    .frame(maxHeight: .infinity, alignment: .top)
            }
            add
            foot
                .padding(.bottom, 10)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        // the pane strip's surface, as its own layer: `.background(.bar)` would make the shown tiles' fills vibrant
        .background { Rectangle().fill(.bar) }
        .overlay(alignment: .leading) { Rectangle().fill(Color.primary.opacity(0.12)).frame(width: 1) }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Panes")
        .accessibilityIdentifier("one-rail-bar")
    }

    /// New pane (MB-1188): the left page's + had it. Its key, New Panel's (⌘D), heads the menu. No channel: those open
    /// on the left.
    private var add: some View {
        Menu {
            Section(Keys.shared.menuKey("panels.new").map { "New Pane  \($0.symbol)" } ?? "New Pane") { NewPaneItems(channels: false) }
        } label: {
            Image(systemName: "plus")
                .font(.system(size: 20))
                .foregroundStyle(.secondary)
                .frame(width: OneRailView.icon, height: OneRailView.icon)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("New pane")
        .accessibilityIdentifier("rail-new-pane")
    }

    /// One pane or two: it shows what it switches to.
    private var foot: some View {
        let toTwo = !rail.two
        return Button {
            withAnimation(TilesView.spring) { rail.toggle(focused: tiles.focused) }
        } label: {
            Image(systemName: toTwo ? "rectangle.split.1x2" : "rectangle")
                .font(.system(size: 20))
                .foregroundStyle(.secondary)
                .frame(width: OneRailView.icon, height: OneRailView.icon)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(toTwo ? "Show two panes" : "Show one pane")
        .accessibilityIdentifier("one-rail-foot")
    }
}

/// One group's icons, or the one list: scrolls on its own, an icon at a time, and fades at an end with more beyond.
private struct RailGroup: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    /// nil: the one list (one pane), no label
    let title: String?
    let ids: [UUID]
    /// the group a drop here joins (nil: the one list, where a drop only shows it)
    let group: RailState.Group?
    @Binding var rail: RailState
    @Binding var target: RailState.Group?
    let lifted: UUID?
    var labelled = true
    @State private var scroll = RailScroll()

    var body: some View {
        let targeted = group != nil && target == group
        VStack(spacing: 0) {
            if labelled, let title {
                Text(title.uppercased())
                    .font(.system(size: 10, weight: .semibold))
                    .tracking(0.8)
                    .foregroundStyle(.secondary)
                    .padding(.top, 8).padding(.bottom, 4)
                    .accessibilityHidden(true)
            }
            if targeted {                                       // where it lands: the group's start
                Capsule().fill(Tone.working).frame(width: 40, height: 3).padding(.vertical, 2)
                    .transition(.opacity)
            }
            ScrollViewReader { proxy in
                ScrollView(.vertical) {
                    LazyVStack(spacing: OneRailView.iconGap) {
                        ForEach(Array(ids.enumerated()), id: \.element) { i, id in
                            if let panel = tiles.tree.panel(id) {
                                // the shown one stays whole wherever it is, and in view
                                RailIcon(panel: panel, number: (tiles.order.firstIndex { $0.id == id } ?? 0) + 1,
                                         shown: shown(id), group: title == nil ? nil : rail.group(of: id),
                                         fade: shown(id) ? (1, 1) : scroll.fade(i), rail: $rail)
                            }
                        }
                    }
                    .scrollTargetLayout()
                    .frame(maxWidth: .infinity)
                }
                .onChange(of: ids.first(where: shown), initial: true) { _, id in
                    if let id { withAnimation(.snappy) { proxy.scrollTo(id, anchor: .center) } }
                }
            }
            .scrollTargetBehavior(.viewAligned)
            .scrollIndicators(.hidden)
            .scrollBounceBehavior(.basedOnSize)
            .onScrollGeometryChange(for: RailScroll.self) { g in
                RailScroll(offset: g.contentOffset.y + g.contentInsets.top, viewport: g.containerSize.height,
                           content: g.contentSize.height)
            } action: { _, now in scroll = now }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(title.map { "\($0) panes" } ?? "Panes")
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .contentShape(Rectangle())
        .overlay(alignment: .topLeading) {
            // to the rail's left, over the pane it would show in
            if targeted, let title {
                Text("Drop under \(title) to show it there")
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(Color(uiColor: .systemBackground))
                    .padding(.horizontal, Space.m).padding(.vertical, 6)
                    .background(Capsule().fill(Color.primary))
                    .fixedSize()
                    .frame(width: 0, alignment: .trailing)
                    .offset(x: -Space.l, y: 2)
                    .allowsHitTesting(false)
            }
        }
        .overlay(alignment: .top) {
            if targeted, let lifted, let panel = tiles.tree.panel(lifted) {
                RailTile(symbol: panel.content?.symbol ?? "plus.square.dashed", shown: true, fresh: false)
                    .frame(width: 48, height: 48)
                    .rotationEffect(.degrees(-4))
                    .shadow(color: .black.opacity(0.3), radius: 14, y: 8)
                    .offset(x: 18, y: 30)
                    .allowsHitTesting(false)
            }
        }
        .dropDestination(for: String.self) { items, _ in
            defer { target = nil }
            guard let group, let id = items.first.flatMap(RailDrag.panel), rail.group(of: id) != group else { return false }
            withAnimation(TilesView.spring) { rail.move(id, to: group) }
            tiles.focus(id)
            return true
        } isTargeted: { on in
            guard let group else { return }
            withAnimation(.snappy(duration: 0.15)) { if on { target = group } else if target == group { target = nil } }
        }
    }

    private func shown(_ id: UUID) -> Bool {
        rail.two ? rail.visible.contains(id) : rail.single == id
    }
}

/// How far a group has scrolled, for its icons' fade.
struct RailScroll: Equatable {
    var offset: CGFloat = 0
    var viewport: CGFloat = 0
    var content: CGFloat = 0

    /// Icon `i`'s scale and opacity: smaller and fainter within `fadeOver` of an end that has more beyond it.
    func fade(_ i: Int) -> (scale: CGFloat, opacity: CGFloat) {
        guard viewport > 0, content > viewport + 0.5 else { return (1, 1) }      // not laid out yet, or all of it shows
        let step = OneRailView.icon + OneRailView.iconGap
        let top = CGFloat(i) * step - offset                       // its top edge, from the viewport's
        let bottom = viewport - (top + OneRailView.icon)           // its bottom edge, from the viewport's
        var t: CGFloat = 1
        if offset > 0.5 { t = min(t, max(0, top) / OneRailView.fadeOver) }
        if offset + viewport < content - 0.5 { t = min(t, max(0, bottom) / OneRailView.fadeOver) }
        t = min(1, max(0, t))
        return (OneRailView.leastScale + (1 - OneRailView.leastScale) * t,
                OneRailView.leastOpacity + (1 - OneRailView.leastOpacity) * t)
    }
}

/// A pane's icon: its kind's symbol, a filled tile while it shows, the accent dot while it has something new.
private struct RailIcon: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    let panel: Panel
    let number: Int
    let shown: Bool
    /// the group it's in, with two panes (nil: the one list)
    let group: RailState.Group?
    let fade: (scale: CGFloat, opacity: CGFloat)
    @Binding var rail: RailState

    /// the call's in the pod, and this is its action view
    private var action: Bool { tiles.isAction(panel) }
    private var title: String { tiles.title(panel, model: model) }
    private var symbol: String { tiles.symbol(panel) }
    /// an agent opened it and you haven't looked yet, or its channel has posts you haven't read
    private var fresh: Bool {
        if tiles.waiting[panel.id] != nil { return true }
        if action { return !shown && model.paneHub?.session(panel.id)?.call?.freshAction == true }
        guard let c = panel.content, c.kind == .channel, c.root == nil, let t = c.channel else { return false }
        return (model.channels.first { $0.id == t }?.unread ?? 0) > 0
    }

    /// its call is going on (VOICE-56): the phone pulses green
    private var live: Bool { !action && panel.content?.call.flatMap { model.calls.call($0) }?.live ?? false }

    var body: some View {
        Button {
            withAnimation(TilesView.spring) { rail.show(panel.id) }
            tiles.focus(panel.id)
        } label: {
            RailTile(symbol: symbol, shown: shown, fresh: fresh, live: live)
                .scaleEffect(fade.scale)
                .opacity(fade.opacity)
                .frame(width: OneRailView.icon, height: OneRailView.icon)
                .contentShape(RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
        }
        .buttonStyle(.plain)
        .frame(width: OneRailView.icon, height: OneRailView.icon)
        .contextMenu {
            // the one list has no groups: only Close
            if group == .bottom {
                Button { withAnimation(TilesView.spring) { rail.move(panel.id, to: .top) }; tiles.focus(panel.id) } label: {
                    Label("Move to Top", systemImage: "arrow.up.square")
                }
            }
            if group == .top {
                Button { withAnimation(TilesView.spring) { rail.move(panel.id, to: .bottom) }; tiles.focus(panel.id) } label: {
                    Label("Move to Bottom", systemImage: "arrow.down.square")
                }
            }
            if tiles.count > 1 {
                if group != nil { Divider() }
                Button(role: .destructive) { withAnimation(TilesView.spring) { tiles.close(panel.id) } } label: {
                    Label("Close Pane", systemImage: "xmark")
                }
            }
        } preview: {
            HStack(spacing: Space.s) {
                Image(systemName: symbol).foregroundStyle(.secondary)
                Text(title).font(.subheadline.weight(.semibold)).lineLimit(1)
            }
            .padding(.horizontal, Space.m).padding(.vertical, Space.s)
            .frame(minWidth: 200, alignment: .leading)
        }
        .draggable(RailDrag.payload(panel.id)) {
            RailTile(symbol: symbol, shown: true, fresh: false).frame(width: 48, height: 48)
        }
        .accessibilityLabel(label)
        .accessibilityAddTraits(shown ? .isSelected : [])
        .accessibilityValue([live ? "Live" : nil, fresh ? "New" : nil].compactMap { $0 }.joined(separator: ", "))
        .accessibilityHint(hint)
        .accessibilityActions {
            if group == .bottom {
                Button("Move to Top") { rail.move(panel.id, to: .top); tiles.focus(panel.id) }
            }
            if group == .top {
                Button("Move to Bottom") { rail.move(panel.id, to: .bottom); tiles.focus(panel.id) }
            }
        }
        .accessibilityIdentifier("rail-icon-\(number)")
    }

    /// the one list has no groups, so no move
    private var hint: String {
        switch group {
        case .top?: "Shows it. Hold for Move to Bottom."
        case .bottom?: "Shows it. Hold for Move to Top."
        case nil: "Shows it."
        }
    }

    private var label: String {
        switch group {
        case .top?: "\(title) in the top pane"
        case .bottom?: "\(title) in the bottom pane"
        case nil: title
        }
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

/// A pane a dragged icon would show in: the tiles' own drop look, so a drop reads the same in both (the rail's pill
/// says where it goes).
private struct RailDropTarget: View {
    var body: some View {
        TileDropLook().allowsHitTesting(false)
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

