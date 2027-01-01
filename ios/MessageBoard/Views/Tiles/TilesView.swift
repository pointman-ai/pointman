import SwiftUI

// The iPad's right-hand column as tiles (MB-290; the Mac's PanelsView.swift is the model): every panel
// drawn in its room from the tree, keyed by its id, so splitting or closing one leaves the others'
// channels, scroll and drafts as they were. With several, each has a strip: its number (hold and drag it
// to move the panel), what it is, split, a menu and close; a file or profile opened from one opens over
// them all, as it did over the channel. Dividers take a 44 pt touch. Opening, closing and moving glide on
// a spring. With one panel it's the column as it always was, plus a split button in its bar. (A stack
// in each panel would want a bar each, but in the split view's column every stack's buttons go up into
// the column's one bar.)

struct TilesView: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    /// a divider being dragged: its split's path and the split's share, shown in a pill
    @State private var dragging: (path: [Bool], ratio: Double)?
    /// a panel being moved by its number: which, and where the finger is
    @State private var moving: (panel: UUID, at: CGPoint)?
    /// a tile pinched, lifted by two fingers, or holding the ring (TileGestures.swift)
    @State private var hands = TileHands()

    static let gap = TouchTiles.gap
    static let spring = Animation.spring(duration: 0.35, bounce: 0.12)

    var body: some View {
        let multi = tiles.count > 1
        GeometryReader { geo in
            let room = Self.room(geo.size, multi: multi)
            let frames = tiles.tree.frames(in: room, gap: Self.gap)
            ZStack(alignment: .topLeading) {
                ForEach(Array(tiles.tree.leaves.enumerated()), id: \.element.id) { i, p in
                    // full screen: that one fills the room; the others keep their size, unseen, so nothing reloads
                    let f = tiles.zoomed == p.id ? room : frames[p.id] ?? .zero
                    let hidden = tiles.zoomed != nil && tiles.zoomed != p.id
                    let pinched = hands.pinch?.panel == p.id
                    let lifted = hands.lift?.panel == p.id
                    TilePanel(panel: p, number: i + 1, chrome: multi, focused: p.id == tiles.focused,
                              narrow: f.width < 360, moving: $moving, frame: f, frames: frames, hands: hands)
                        .frame(width: max(0, f.width), height: max(0, f.height))
                        // pinched: smaller under the fingers, and fainter the nearer it is to closing
                        .scaleEffect(hands.scale(p.id), anchor: hands.anchor(p.id))
                        .opacity(pinched ? 0.35 + 0.65 * hands.scale(p.id) : 1)
                        .shadow(color: .black.opacity(lifted ? 0.3 : 0), radius: lifted ? 18 : 0, y: lifted ? 8 : 0)
                        .offset(x: f.minX + hands.offset(p.id).width, y: f.minY + hands.offset(p.id).height)
                        .scaleEffect(moving?.panel == p.id && !lifted ? 0.96 : 1)
                        .opacity(moving?.panel == p.id ? 0.7 : lifted ? 0.9 : 1)
                        .zIndex(lifted || pinched ? 1 : 0)
                        .opacity(hidden ? 0 : 1)
                        .allowsHitTesting(!hidden)
                        .accessibilityHidden(hidden)
                        .transition(.scale(scale: 0.94).combined(with: .opacity))
                }
                if multi && tiles.zoomed == nil { dividers(room) }
                if let target = moveTarget(frames), let f = frames[target.panel] {
                    TileDropHighlight(zone: target.zone, frame: f)
                        .zIndex(2)
                }
                if let ring = hands.ring {
                    TileRingView(items: ring.items, lit: ring.lit)
                        .position(ring.center)
                        .allowsHitTesting(false)
                        .transition(.scale(scale: 0.6).combined(with: .opacity))
                        .zIndex(3)
                }
            }
            .frame(width: geo.size.width, height: geo.size.height, alignment: .topLeading)
            .coordinateSpace(name: "tiles")
            .onChange(of: room.size, initial: true) { _, size in tiles.room = size }   // where a new tile goes
        }
        .background { TileKeys() }
        // a post's thread (Reply, its line): a tile beside its channel, opened by you, so at its newest reply marked
        .onReceive(NotificationCenter.default.publisher(for: .openThread)) { note in
            guard let ref = note.object as? ThreadRef else { return }
            Threads.opening(ref)
            withAnimation(Self.spring) { tiles.openThread(ref) }
        }
        .background {
            if multi {
                // see-through panels (`app.panes.opacity`) show the theme's backdrop, its scene with Background on
                if (model.config ?? AppConfig()).panesOpacity < 1 { PaneBackdrop().ignoresSafeArea() } else { SkyBackground() }
            }
        }
        // several panels each have a strip; one is the column as it always was, its bar with a split button
        .toolbar(multi ? .hidden : .automatic, for: .navigationBar)
        .toolbar { if !multi { ToolbarItem(placement: .topBarTrailing) { TileSplitButton() } } }
        .animation(.snappy(duration: 0.2), value: moving?.panel)
        .animation(TilesView.spring, value: tiles.zoomed)
        .tileHaptics(hands)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("tiles")
    }

    /// Where the tiles go in a column `size`: inside a gap round them when there are several. Never
    /// CGRect.null: insetBy gives that for a column smaller than the gaps (as on a first layout pass), its
    /// origin is infinite, and the tiles' offsets and clips took it, so CALayer threw "position contains
    /// NaN" and the iPad app crashed at launch (iobugs, channel 7376).
    static func room(_ size: CGSize, multi: Bool) -> CGRect {
        let inset = multi ? gap : 0
        return CGRect(x: inset, y: inset, width: max(0, size.width - 2 * inset), height: max(0, size.height - 2 * inset))
    }

    /// The panel and zone under a panel being moved (by its number, or by two fingers), if it's over another.
    private func moveTarget(_ frames: [UUID: CGRect]) -> (panel: UUID, zone: PanelDropZone)? {
        guard let mover = hands.lift.map({ (panel: $0.panel, at: $0.at) }) ?? moving else { return nil }
        return TilePanel.target(mover.at, moving: mover.panel, frames)
    }

    /// The gap between two panels: drag it to share the room differently, double-tap to even it out.
    private func dividers(_ room: CGRect) -> some View {
        var lines: [(path: [Bool], axis: PanelAxis, line: CGRect, whole: CGRect)] = []
        tiles.tree.layout(in: room, gap: Self.gap) { _, _ in } dividers: { lines.append(($0, $1, $2, $3)) }
        return ForEach(lines, id: \.path) { d in
            TileDivider(axis: d.axis, line: d.line, whole: d.whole,
                        share: dragging?.path == d.path ? dragging?.ratio : nil) { ratio, done in
                tiles.setRatio(at: d.path, ratio, done: done)
                dragging = done ? nil : (d.path, PanelNode.clamp(ratio))
            } even: {
                withAnimation(Self.spring) { tiles.even() }
            }
        }
    }
}

/// One panel: with several, a strip on top (its number, what it is, split, more and close: its bar) and
/// a ring while it has the focus; alone, just what it shows, under the column's own bar. The bar follows
/// `app.panes.bar` (James, 4841 [5719]): on top; over the panel's top while it has the focus or the
/// pointer (a touch has no hover), so what's under keeps its size; or not at all. One Rail (OneRailView, MB-1150) draws
/// these too, flush and square, one or two at a time: there its strip keeps its menu and close, but nothing moves the
/// tree's panels round (the rail's groups are the phone's own).
struct TilePanel: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    /// One Rail's: how many panes are on screen (nil: the tiles)
    @Environment(\.railShown) private var railShown
    let panel: Panel
    let number: Int
    let chrome: Bool
    let focused: Bool
    /// too narrow for every button on its strip: split is in its menu
    let narrow: Bool
    @Binding var moving: (panel: UUID, at: CGPoint)?
    /// its own room, and every panel's, in the tiles' space
    let frame: CGRect
    let frames: [UUID: CGRect]
    let hands: TileHands
    @State private var hovering = false

    /// One Rail: on every pane but where you've hidden it (Hover would name only the focused one of two; hidden, the
    /// rail still names each, and its icon's menu closes it)
    private var bar: AppConfig.Bar {
        guard chrome else { return .hidden }
        let set = (model.config ?? AppConfig()).panesBar
        return railShown != nil && set != .hidden ? .always : set
    }
    /// a page among several, without the focus: covered (Safari's touches never reach the app)
    private var covered: Bool { chrome && !focused && panel.content?.kind == .page }
    /// how much of its own sky it draws (`app.panes.opacity`; alone, it has none of its own)
    private var opacity: Double { chrome ? (model.config ?? AppConfig()).panesOpacity : 1 }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: railShown == nil ? Radius.card : 0, style: .continuous)
        VStack(spacing: 0) {
            if bar == .always { strip }
            TileContent(panel: panel, focused: focused, splits: true)
                // exactly its room, however wide what's in it wants to be: a terminal's opener in a narrow panel
                // spread over its neighbours (James's Duo, MB-1149). What doesn't fit is cut at its edge.
                .frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity)
                // a workflow's instructions on top (FLOW-4), under where a hover bar shows (the strip's 48 points)
                .paneInstructions(panel, top: bar == .hover ? 48 : 0) { [tiles, id = panel.id] in
                    if let c = tiles.tree.panel(id)?.content { tiles.set(id, content: c.withoutInstructions) }
                }
                // held still on blank space: its own menu (a post's, a terminal's and a page's holds are theirs)
                .tileMenu(TileMenuItems.offered(panel)) {
                    TileMenuItems(panel: panel, number: number, closes: chrome)
                } preview: {
                    TileMenuPreview(number: number, mark: tiles.mark(panel, size: 20),
                                    title: TileTitles.title(panel.content, model: model))
                }
                // a page without the focus: a cover takes its touches, as Safari's own process gets them and the app
                // never would (loupe, 12433 [12568]). A tap on it focuses the tile, and the gestures below work on it;
                // with the focus, it goes and the page gets every touch.
                .overlay {
                    if covered {
                        // drawn, however faintly: touches over nothing drawn of the app's go to Safari's process
                        Color.black.opacity(0.02)
                            .onTapGesture { tiles.focus(panel.id) }
                            .accessibilityHidden(true)
                    }
                }
                // two fingers pinch it closed or move it; a hold and a drag opens the ring (not on its strip: that's the
                // number's). A finger down focuses it, a video's or a terminal's too, which SwiftUI's gestures never see;
                // on a page's cover only a tap does, so the cover stays under a pinch's second finger
                .gesture(TileTouches(space: .named("tiles"), allows: allows, touched: { if !focused && !covered { tiles.focus(panel.id) } }) { e in
                    hands.handle(e, panel: panel.id, frame: frame,
                                 items: { TileRing.items(kinds: TileChooser.kinds, menu: ExtensionPanes.menu) },
                                 close: { tiles.close(panel.id) },
                                 open: { tiles.open($0, beside: panel.id) },
                                 drop: { at in
                                     if let (id, zone) = Self.target(at, moving: panel.id, frames) { tiles.move(panel.id, onto: id, zone) }
                                 })
                })
        }
        .overlay(alignment: .top) {
            if bar == .hover && (focused || hovering || moving?.panel == panel.id) { strip.transition(.opacity) }
        }
        .onHover { inside in withAnimation(.easeOut(duration: 0.12)) { hovering = inside } }
        .animation(.easeOut(duration: 0.12), value: focused)
        .environment(\.paneSky, opacity < 1 ? opacity : nil)       // what's in it leaves out its own sky
        .environment(\.paneControlInHeader, bar != .hidden)         // a screen pane's Control is on its strip
        .transformEnvironment(\.vignette) { if chrome { $0 = .off } }   // a panel floats on the vignette as it is
        .background { if chrome { PaneSky(opacity: opacity) } }
        .clipShape(shape)
        .overlay {
            // One Rail: a hairline parts its panes, and the ring shows which of two has the keys
            if chrome && (railShown == nil || focused && railShown! > 1) {
                shape.strokeBorder(focused ? AnyShapeStyle(Tone.working) : AnyShapeStyle(Color.primary.opacity(0.12)),
                                   lineWidth: focused ? 2 : 1)
                    .allowsHitTesting(false)
            }
        }
        // a touch anywhere in it focuses it first, so what it opens opens from here
        .simultaneousGesture(DragGesture(minimumDistance: 0).onChanged { _ in
            if !focused && !covered { tiles.focus(panel.id) }
        })
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("tile-\(number)")
    }

    /// Its kind and name: hold it for the panel's menu.
    private var name: some View {
        HStack(spacing: Space.xs) {
            tiles.mark(panel, size: 20).foregroundStyle(.secondary)
            VStack(alignment: .leading, spacing: 0) {
                Text(tiles.title(panel, model: model)).font(.subheadline.weight(.semibold)).lineLimit(1)
                if !tiles.isAction(panel), let sub = TileTitles.subtitle(panel.content, model: model) {
                    Text(sub).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            Spacer(minLength: Space.xs)
        }
        .frame(maxHeight: .infinity)
        .contentShape(Rectangle())
        .tileMenu(true) {
            TileMenuItems(panel: panel, number: number, closes: chrome)
        } preview: {
            TileMenuPreview(number: number, mark: tiles.mark(panel, size: 20),
                            title: TileTitles.title(panel.content, model: model))
        }
        .accessibilityIdentifier("tile-name-\(number)")
    }

    private var strip: some View {
        HStack(spacing: Space.xs) {
            if railShown == nil { handle }        // One Rail moves panes by its icons: no number to drag
            if railShown != nil, panel.content?.kind == .channel, panel.content?.channel != nil {       // back to its list (MB-1249)
                Button {
                    tiles.focus(panel.id)
                    withAnimation(.snappy(duration: 0.2)) { tiles.set(panel.id, content: PanelContent(kind: .channel)) }
                } label: { Image(systemName: "chevron.backward").frame(width: 40, height: 44).contentShape(Rectangle()) }
                    .foregroundStyle(.secondary)
                    .padding(.leading, -Space.m)
                    .hoverEffect(.highlight)
                    .accessibilityLabel("Channels")
                    .accessibilityIdentifier("tile-channels-\(number)")
            }
            // held, its name: the panel's menu, whatever it shows; a terminal's and a page's own holds are theirs (MB-1147).
            // Under 200 points there's no room for it: its number, menu and close stay (MB-1149)
            if frame.width >= 200 { name }
            Spacer(minLength: 0)
            // an agent's session: read-only until its keys are taken, here on its bar (James, 5179 [10123])
            if let session = TerminalTile.session(panel, in: model), TerminalKeysButton.offered(session) {
                TerminalKeysButton(session: session, compact: narrow).controlSize(.small).font(.smallControl)
            }
            // a screen pane: Control, its Mac's pointer and keys from here (EXT-60)
            if let pane = model.shownPane(panel), pane.control != nil { PaneControlSwitch(pane: pane, compact: narrow) }
            Group {
                if !narrow && railShown == nil {
                    Button { split(.h) } label: { Image(systemName: "rectangle.split.2x1").frame(width: 40, height: 44) }
                        .accessibilityLabel("Split right")
                        .accessibilityIdentifier("tile-split-\(number)")
                }
                TileMenu(panel: panel, number: number)
                Button { withAnimation(TilesView.spring) { tiles.close(panel.id) } } label: {
                    Image(systemName: "xmark").frame(width: 40, height: 44)
                }
                .accessibilityLabel("Close panel \(number)")
                .accessibilityIdentifier("tile-close-\(number)")
            }
            .foregroundStyle(.secondary)
        }
        .padding(.leading, railShown == nil ? Space.xs : Space.m).padding(.trailing, Space.xs)
        .frame(width: frame.width, height: 48, alignment: .leading)   // too narrow even so: cut on the right
        .background(.bar)
        .overlay(alignment: .bottom) { Divider() }
        .contentShape(Rectangle())
        .onTapGesture { tiles.focus(panel.id) }
    }

    /// Its number: hold it and drag onto another panel to move it there.
    private var handle: some View {
        Text("\(number)")
            .font(.caption.monospacedDigit().weight(.bold))
            .foregroundStyle(focused ? Tone.ink : .secondary)
            .frame(minWidth: 26, minHeight: 26)
            .background(RoundedRectangle(cornerRadius: 6, style: .continuous)
                .fill(focused ? AnyShapeStyle(Tone.working) : AnyShapeStyle(Color.primary.opacity(0.08))))
            .frame(width: 44, height: 44)
            .contentShape(Rectangle())
            .gesture(LongPressGesture(minimumDuration: 0.25)
                .sequenced(before: DragGesture(minimumDistance: 0, coordinateSpace: .named("tiles")))
                .onChanged { value in
                    if case .second(true, let drag?) = value { moving = (panel.id, drag.location) }
                }
                .onEnded { value in
                    defer { moving = nil }
                    guard case .second(true, let drag?) = value, let (id, zone) = Self.target(drag.location, moving: panel.id, frames) else { return }
                    withAnimation(TilesView.spring) { tiles.move(panel.id, onto: id, zone) }
                })
            .sensoryFeedback(.impact(weight: .medium), trigger: moving?.panel == panel.id)
            .accessibilityLabel("Panel \(number)")
            .accessibilityHint("Hold and drag onto another panel to move it")
            .accessibilityIdentifier("tile-handle-\(number)")
    }

    private func split(_ axis: PanelAxis) {
        tiles.focus(panel.id)
        withAnimation(TilesView.spring) { tiles.split(axis) }
    }

    /// What its fingers may do now: one tile can't close or move, and a full-screen one has nowhere to go.
    private func allows(_ g: TileGesture) -> Bool {
        if model.shownPane(panel)?.control?.on == true { return false }     // its fingers are the Mac's (EXT-60)
        switch g {
        case .pinch: return tiles.count > 1
        case .move: return tiles.count > 1 && tiles.zoomed == nil && railShown == nil
        case .ring: return true
        }
    }

    /// The panel and zone at `at` (the tiles' space) for a panel being moved, if it's over another one.
    static func target(_ at: CGPoint, moving: UUID, _ frames: [UUID: CGRect]) -> (panel: UUID, zone: PanelDropZone)? {
        guard let (id, f) = frames.first(where: { $0.key != moving && $0.value.contains(at) }) else { return nil }
        return (id, PanelDropZone.at(CGPoint(x: at.x - f.minX, y: at.y - f.minY), in: f.size))
    }
}

/// A panel's menu: split it, show something else in it, even out, full screen; a channel's link.
private struct TileMenu: View {
    let panel: Panel
    let number: Int

    var body: some View {
        Menu {
            TileMenuItems(panel: panel, number: number, closes: false)   // its strip has ✕
        } label: {
            Image(systemName: "ellipsis").frame(width: 40, height: 44)
        }
        .accessibilityLabel("More for panel \(number)")
        .accessibilityIdentifier("tile-menu-\(number)")
    }
}

/// What a panel's menu has: its strip's ⋯, and a hold on its blank space (with Close there, as there's no ✕ under a
/// finger; James, 12433 [12440]).
private struct TileMenuItems: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    @Environment(\.railShown) private var railShown
    let panel: Panel
    let number: Int
    let closes: Bool

    /// Whether a hold on its blank space opens it: a terminal's hold selects, and a page is Safari's own.
    static func offered(_ panel: Panel) -> Bool {
        switch panel.content?.kind {
        case .terminal?, .page?: false
        default: true
        }
    }

    var body: some View {
        let named = TileTitles.refs(panel.content, model: model)
        if !named.isEmpty {                     // what its strip names: the channel, who opened it, its machine (MB-660)
            RefMenuItems(named)
            Divider()
        }
        if case .channel? = panel.content?.kind, let t = panel.content?.channel {
            Button {
                UIPasteboard.general.string = PostActions.channel(t)
                model.notice = "Copied the channel's link"
            } label: { Label("Copy Link", systemImage: "link") }
            Divider()
        }
        Button { split(.h) } label: { Label("Split Right", systemImage: "rectangle.split.2x1") }
        Button { split(.v) } label: { Label("Split Down", systemImage: "rectangle.split.1x2") }
        Menu("Show Here") {
            ForEach(TileChooser.contents, id: \.self) { content in
                Button { tiles.set(panel.id, content: content) } label: { Label(TileChooser.label(content), systemImage: content.symbol) }
            }
        }
        if railShown == nil {        // One Rail shows each pane whole: nothing to even out or fill
            Button { withAnimation(TilesView.spring) { tiles.even() } } label: { Label("Even Out", systemImage: "equal.square") }
        }
        if tiles.canReopen {
            Button { withAnimation(TilesView.spring) { tiles.reopen() } } label: { Label("Reopen Closed Panel", systemImage: "arrow.uturn.backward") }
        }
        if !tiles.isSingle {
            if railShown == nil {
                let full = tiles.zoomed == panel.id
                Button { withAnimation(TilesView.spring) { tiles.toggleZoom(panel.id) } } label: {
                    Label(full ? "Exit Full Screen" : "Full Screen",
                          systemImage: full ? "arrow.down.right.and.arrow.up.left" : "arrow.up.left.and.arrow.down.right")
                }
            }
            if closes {
                Divider()
                Button(role: .destructive) { withAnimation(TilesView.spring) { tiles.close(panel.id) } } label: {
                    Label("Close Panel", systemImage: "xmark")
                }
            }
        }
    }

    private func split(_ axis: PanelAxis) {
        tiles.focus(panel.id)
        withAnimation(TilesView.spring) { tiles.split(axis) }
    }
}

/// What a hold on a panel's blank space lifts above its menu: the panel's number, kind and title, not the whole
/// panel. Plain values: a menu's preview is drawn outside the app's environment (reading AppModel there crashed).
private struct TileMenuPreview: View {
    let number: Int
    let mark: PaneMark
    let title: String

    var body: some View {
        HStack(spacing: Space.s) {
            Text("\(number)")
                .font(.caption.monospacedDigit().weight(.bold))
                .foregroundStyle(Tone.ink)
                .frame(minWidth: 26, minHeight: 26)
                .background(RoundedRectangle(cornerRadius: 6, style: .continuous).fill(Tone.working))
            mark.foregroundStyle(.secondary)
            Text(title).font(.subheadline.weight(.semibold)).lineLimit(1)
        }
        .padding(.horizontal, Space.m).padding(.vertical, Space.s)
        .frame(minWidth: 220, alignment: .leading)
    }
}

/// With one panel: the column's bar gets a way to split it.
struct TileSplitButton: View {
    @Environment(TouchTiles.self) private var tiles

    var body: some View {
        Menu {
            Button { withAnimation(TilesView.spring) { tiles.split(.h) } } label: { Label("Split Right", systemImage: "rectangle.split.2x1") }
            Button { withAnimation(TilesView.spring) { tiles.split(.v) } } label: { Label("Split Down", systemImage: "rectangle.split.1x2") }
            if tiles.canReopen {
                Button { withAnimation(TilesView.spring) { tiles.reopen() } } label: { Label("Reopen Closed Panel", systemImage: "arrow.uturn.backward") }
            }
        } label: {
            Image(systemName: "rectangle.split.2x1")
        } primaryAction: {
            withAnimation(TilesView.spring) { tiles.split(.h) }
        }
        .accessibilityLabel("Split")
        .accessibilityIdentifier("tile-split")
    }
}

/// A divider: drag it, double-tap to even out. 44 pt to touch, a hairline to see.
private struct TileDivider: View {
    let axis: PanelAxis
    let line: CGRect
    let whole: CGRect
    let share: Double?
    let changed: (Double, Bool) -> Void
    let even: () -> Void

    var body: some View {
        let touch: CGFloat = 44
        let hit = axis == .h ? line.insetBy(dx: -(touch - line.width) / 2, dy: 0) : line.insetBy(dx: 0, dy: -(touch - line.height) / 2)
        ZStack {
            Capsule()
                .fill(share != nil ? AnyShapeStyle(Tone.working) : AnyShapeStyle(Color.primary.opacity(0.25)))
                .frame(width: axis == .h ? 4 : 36, height: axis == .h ? 36 : 4)
                .scaleEffect(share != nil ? 1.3 : 1)
                .animation(.spring(duration: 0.25, bounce: 0.3), value: share != nil)
        }
        .frame(width: hit.width, height: hit.height)
        .contentShape(Rectangle())
        .offset(x: hit.minX, y: hit.minY)
        .gesture(DragGesture(minimumDistance: 1, coordinateSpace: .named("tiles"))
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
        .sensoryFeedback(.selection, trigger: share == nil)
        .accessibilityElement()
        .accessibilityLabel(axis == .h ? "Divider between side-by-side panels" : "Divider between stacked panels")
        .accessibilityHint("Drag to resize, double-tap to even out")
        .accessibilityIdentifier("tile-divider")
    }

    private func ratio(_ p: CGPoint) -> Double {
        axis == .h ? Double((p.x - whole.minX) / max(1, whole.width)) : Double((p.y - whole.minY) / max(1, whole.height))
    }
}

/// How a drop target looks, on the tiles and in One Rail's panes: a tinted card with a dashed edge.
struct TileDropLook: View {
    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.card, style: .continuous)
        shape.fill(Tone.working.opacity(Fill.chip))
            .overlay(shape.strokeBorder(Tone.working, style: StrokeStyle(lineWidth: 2, dash: [6, 4])))
    }
}

/// Where a moved panel lands: the half that lights up for an edge, the whole panel for a swap.
private struct TileDropHighlight: View {
    let zone: PanelDropZone
    let frame: CGRect

    var body: some View {
        let r = rect
        TileDropLook()
            .overlay {
                Label(label, systemImage: zone == .middle ? "arrow.left.arrow.right" : "rectangle.split.2x1")
                    .font(.callout.weight(.semibold))
                    .padding(.horizontal, Space.m).padding(.vertical, Space.s)
                    .background(.regularMaterial, in: Capsule())
            }
            .frame(width: r.width, height: r.height)
            .offset(x: r.minX, y: r.minY)
            .allowsHitTesting(false)
            .animation(.snappy(duration: 0.15), value: zone)
    }

    private var rect: CGRect {
        switch zone {
        case .middle: frame
        case .edge(.left): CGRect(x: frame.minX, y: frame.minY, width: frame.width / 2, height: frame.height)
        case .edge(.right): CGRect(x: frame.midX, y: frame.minY, width: frame.width / 2, height: frame.height)
        case .edge(.up): CGRect(x: frame.minX, y: frame.minY, width: frame.width, height: frame.height / 2)
        case .edge(.down): CGRect(x: frame.minX, y: frame.midY, width: frame.width, height: frame.height / 2)
        }
    }

    private var label: String {
        switch zone {
        case .middle: "Swap"
        case .edge(.left): "Move left"
        case .edge(.right): "Move right"
        case .edge(.up): "Move up"
        case .edge(.down): "Move down"
        }
    }
}

/// The Panels menu: the actions keys.toml has for the iPad, each with your first one-press key for it
/// (Keys.swift), as on the Mac; their other one-press keys are TileKeys'. Sequences (⌃W then v) are the
/// Mac's: the iPad has no monitor to wait for their next press. In the iPad's menu bar, and only while the
/// tiles show.
struct PanelCommands: Commands {
    let model: AppModel
    let tiles: TouchTiles

    var body: some Commands {
        CommandMenu("Panels") {
            item("New Panel", "panels.new")
            item("Split Right", "panels.split_right")
            item("Split Down", "panels.split_down")
            item("Close Panel", "panels.close").disabled(!model.columns || tiles.isSingle && !tiles.threads.onThread(tiles.focused))
            item("Reopen Closed Panel", "panels.reopen")
            item("Move Thread to a Panel", "panels.side_out")
                .disabled(!model.columns || tiles.threads.thread(in: tiles.focused) == nil)
            item("Even Out", "panels.even")
            Divider()
            arrows("Focus", "panels.focus_")
            Divider()
            arrows("Swap", "panels.swap_")
            Divider()
            arrows("Resize", "panels.resize_")
        }
    }

    @ViewBuilder
    private func arrows(_ what: String, _ prefix: String) -> some View {
        item("\(what) Left", prefix + "left")
        item("\(what) Right", prefix + "right")
        item("\(what) Up", prefix + "up")
        item("\(what) Down", prefix + "down")
    }

    private func item(_ title: String, _ id: String) -> some View {
        Button(title) { TileKeys.run(id, model: model, tiles: tiles) }.keys(id)
    }
}

/// The iPad's one-press panel keys after each action's menu key (a menu item takes one): any you add.
/// Buttons with nothing to see, behind the tiles.
struct TileKeys: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles

    var body: some View {
        ZStack {
            ForEach(Array(Self.extra(Keys.shared).enumerated()), id: \.offset) { _, extra in
                Button("") { Self.run(extra.id, model: model, tiles: tiles) }
                    .keyboardShortcut(extra.key.shortcut)
            }
        }
        .frame(width: 0, height: 0)
        .opacity(0)
        .accessibilityHidden(true)
    }

    /// Every one-press key of the iPad's panel actions but the one its menu item has.
    static func extra(_ keys: Keys) -> [(id: String, key: KeyStroke)] {
        keys.actions(on: "ipad").flatMap { a in
            keys.keys(a.id).compactMap(\.single).filter { $0 != keys.menuKey(a.id) }.map { (a.id, $0) }
        }
    }

    static func run(_ id: String, model: AppModel, tiles: TouchTiles) {
        guard model.columns else { return }
        withAnimation(TilesView.spring) {
            if tiles.railKeys?(id) == true { return }
            switch id {
            case "panels.new": tiles.open(nil)
            case "panels.split_right": tiles.split(.h)
            case "panels.split_down": tiles.split(.v)
            case "panels.close": tiles.close()
            case "panels.reopen": tiles.reopen()
            case "panels.side_out": tiles.moveThreadOut()
            case "panels.even": tiles.even()
            default:
                guard let d = PanelDirection(action: id) else { return }
                if id.hasPrefix("panels.focus_") { _ = tiles.moveFocus(d) }
                else if id.hasPrefix("panels.swap_") { _ = tiles.swap(d) }
                else if id.hasPrefix("panels.resize_") { tiles.resize(d) }
            }
        }
    }
}

extension EnvironmentValues {
    /// One Rail's panes (OneRailView, MB-1150): how many are on screen; nil in the tiles
    @Entry var railShown: Int? = nil
    /// The Channels pane's: a row in it opens in that pane, not on the left page (MB-1249)
    @Entry var opensInPane: ((Route) -> Void)? = nil
}
